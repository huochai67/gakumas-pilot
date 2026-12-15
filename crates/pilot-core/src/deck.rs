//! Translate one pre-click reward snapshot. Never ingest the player's action,
//! a previous suggestion, a settled score, or any future game RNG.
mod exam;

use crate::{PilotError, PilotResult};
use engine_core::{b, data, s, tail, Cell, Master, OpenDrink, OpenItem, OpenSupportCard, R};
use engine_deck::{Context, Day, Mean};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

const SAMPLES: usize = 144;
const SEED: u64 = 257761;
const BUDGET: Duration = Duration::from_millis(8700);

// No Master or game session is retained here, only worker threads.
static SOLVER: LazyLock<R<Mean>> = LazyLock::new(|| {
    Mean::new(std::thread::available_parallelism().map_or(1, |n| n.get().min(12)))
});

#[derive(Deserialize)]
struct Request {
    state: State,
    offer: Offer,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Offer {
    active: bool,
    select_status: String,
    rewards: Vec<Reward>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reward {
    index: usize,
    resource_type: String,
    card_id: String,
    card_upgrade_count: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    produce_id: String,
    idol_card_id: String,
    step_number: u32,
    stamina: i32,
    max_stamina: i32,
    before_audition_refresh_recovery_permil: i32,
    vocal: i32,
    dance: i32,
    visual: i32,
    drinks: Vec<OpenDrink>,
    deck_context: Inventory,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Inventory {
    cards: Vec<Held>,
    items: Vec<OpenItem>,
    support_cards: Vec<OpenSupportCard>,
    remaining: BTreeMap<u32, Vec<String>>,
    errors: Vec<String>,
    forecast: Forecast,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Forecast {
    producer_level: u32,
    excluded_card_ids: Vec<String>,
    disabled_card_ids: Vec<String>,
    memory_cards: Vec<Memory>,
    final_exam: exam::Target,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Form {
    id: String,
    upgrade_count: u32,
    customize_count: u32,
    customize_grow_effect_ids: Vec<String>,
}

impl Form {
    fn card(self) -> R<Cell> {
        let mut card = data!({"id": self.id, "upgradeCount":self.upgrade_count});
        if self.customize_count > 0 || !self.customize_grow_effect_ids.is_empty() {
            if self.customize_count == 0 || self.customize_grow_effect_ids.is_empty() {
                return Err(format!("unresolved skill customization: {card}"));
            }
            card["customizeCount"] = data!(self.customize_count);
            card["customizeGrowEffectIds"] = data!(self.customize_grow_effect_ids);
        }
        Ok(card)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Held {
    number: u32,
    origin_type: String,
    deleted: bool,
    #[serde(flatten)]
    form: Form,
}

#[derive(Deserialize)]
struct Memory {
    slot: u32,
    phase: String,
    valid: bool,
    #[serde(flatten)]
    form: Form,
}

fn itinerary(today: u32, remaining: &BTreeMap<u32, Vec<String>>) -> R<Vec<Day>> {
    let mut days = Vec::new();
    for (_, options) in
        remaining.range((std::ops::Bound::Excluded(today), std::ops::Bound::Unbounded))
    {
        let has = |tag: &str| options.iter().any(|s| s.ends_with(tag));
        if has("AuditionFinal|exam") {
            return Ok(days);
        }
        let day = if has("AuditionMid1|exam") {
            Day::Midterm
        } else if has("Sp|lesson") {
            Day::SpLesson
        } else if has("|lesson") {
            Day::Lesson
        } else if has("|shop") {
            Day::Shop
        } else if has("|event") || has("|outing") {
            Day::Event
        } else {
            continue;
        };
        days.push(day);
    }
    Err("no upcoming final on the visible schedule".into())
}

fn grants(mut memories: Vec<Memory>, held: &[Held], opening: bool, midterm: bool) -> R<Vec<Cell>> {
    // HIF can deliver a nominal midterm skill early. Match one physical copy
    // per slot, including a deleted receipt; purchases never count as gifts.
    let mut received: Vec<_> = held
        .iter()
        .filter(|c| c.origin_type == "MemoryAbility")
        .map(|c| &c.form.id)
        .collect();
    memories.sort_by_key(|m| m.phase != "ProduceStart");
    let mut slots = HashSet::new();
    let mut due = Vec::new();
    for m in memories {
        if !slots.insert(m.slot) {
            return Err("duplicate memory slot".into());
        }
        if !m.valid {
            continue;
        }
        if let Some(i) = received.iter().position(|&id| id == &m.form.id) {
            received.swap_remove(i);
        } else if (opening && m.phase == "ProduceStart") || (midterm && m.phase == "EndAuditionMid")
        {
            due.push(m.form.card()?);
        }
    }
    Ok(due)
}

fn context(master: &Master, mut state: State, offer: &Offer) -> R<Context> {
    if !offer.active || offer.select_status != "None" || offer.rewards.is_empty() {
        return Err("expected a fresh reward menu".into());
    }
    let mut indices = HashSet::new();
    let mut candidates = Vec::with_capacity(offer.rewards.len());
    for r in &offer.rewards {
        if r.resource_type != "ProduceCard" || r.index == 0 || !indices.insert(r.index) {
            return Err("expected unambiguous skill reward slots".into());
        }
        candidates.push(data!({"id":r.card_id.as_str(),"upgradeCount":r.card_upgrade_count}));
    }
    let dc = &state.deck_context;
    if !dc.errors.is_empty() || dc.cards.is_empty() || dc.forecast.producer_level == 0 {
        return Err(format!("incomplete inventory or forecast: {:?}", dc.errors));
    }
    let future = itinerary(state.step_number, &dc.remaining)?;
    let exam = exam::project(master, &mut state)?;
    let Inventory {
        mut cards,
        forecast,
        ..
    } = state.deck_context;
    let guaranteed_cards = grants(
        forecast.memory_cards,
        &cards,
        state.step_number == 0,
        future.iter().any(|d| matches!(d, Day::Midterm)),
    )?;
    cards.sort_unstable_by_key(|c| c.number);
    if cards.windows(2).any(|w| w[0].number == w[1].number) {
        return Err("duplicate physical card number".into());
    }
    let mut deck = Vec::with_capacity(cards.len());
    for c in cards.into_iter().filter(|c| !c.deleted) {
        // Some native starter rows lack searchTag. Origin is essential:
        // a replacement or an N-rarity trouble card is not a free removal.
        if state.produce_id != "produce-006" && c.origin_type == "Produce" {
            let row = master.card(&c.form.id, c.form.upgrade_count as i32);
            if tail(s(&row["rarity"])) == "N" && b(&row["isInitialDeckProduceCard"]) {
                continue;
            }
        }
        deck.push(c.form.card()?);
    }
    Ok(Context {
        produce_id: state.produce_id,
        exam,
        deck,
        guaranteed_cards,
        candidates,
        future,
        producer_level: forecast.producer_level,
        blocked: forecast
            .disabled_card_ids
            .into_iter()
            .chain(forecast.excluded_card_ids)
            .collect(),
    })
}

pub(crate) fn choose(master: Arc<Master>, request: Value, start: Instant) -> PilotResult<Value> {
    if let Some(message) = request
        .pointer("/state/deckContext/forecast/error")
        .and_then(Value::as_str)
    {
        return Err(PilotError::Solver(format!("deck forecast: {message}")));
    }
    let Request { state, offer } = serde_json::from_value(request).map_err(|e| {
        PilotError::Solver(format!("invalid deck snapshot (check bridge version): {e}"))
    })?;
    let ctx = context(&master, state, &offer).map_err(PilotError::Solver)?;
    let solver = SOLVER.as_ref().map_err(|e| PilotError::Solver(e.clone()))?;
    let decision = solver
        .choose(master, ctx, SAMPLES, SEED, start + BUDGET)
        .map_err(PilotError::Solver)?;
    let chosen = &offer.rewards[decision.choice];
    let scores: Vec<_> = offer.rewards.iter().zip(decision.means).zip(decision.guaranteed)
        .map(|((card, mean), guaranteed)| json!({"index":card.index,"mean":mean,"guaranteed":guaranteed})).collect();
    Ok(
        json!({"index":chosen.index,"cardId":chosen.card_id,"upgradeCount":chosen.card_upgrade_count,
        "samples":decision.samples,"scores":scores,"elapsedMs":start.elapsed().as_millis(),
        "futureSlots":decision.future_slots,"eligibleFamilies":decision.eligible_families}),
    )
}

#[cfg(test)]
mod tests;
