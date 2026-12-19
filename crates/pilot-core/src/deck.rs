//! Translate pre-click produce snapshots and offline memory-loadout requests
//! into `engine-deck` v2 decisions. Never ingest a player's action, a previous
//! suggestion, a settled score, or any future game RNG.
mod exam;

use crate::{PilotError, PilotResult};
use engine_core::{arr, b, data, refs, s, tail, Cell, Master, OpenDrink, OpenItem, OpenSupportCard, R};
use engine_deck::{
    Candidate, CompletionMode, Day, Decision, DecisionRequest, DeckSolver, Mutation, Objective,
    RerollConfig, ScheduleWeights, SolveConfig, WorldEvalMode,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

const SAMPLES: usize = 144;
const MIN_SAMPLES: usize = 24;
const Z_ELIM: f64 = 2.2;
const SEED: u64 = 257761;
const BUDGET: Duration = Duration::from_millis(8700);

// No Master or game session is retained here, only worker threads.
static SOLVER: LazyLock<R<DeckSolver>> = LazyLock::new(|| {
    DeckSolver::new(std::thread::available_parallelism().map_or(1, |n| n.get().min(12)))
});

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SolveOptions {
    max_samples: Option<usize>,
    min_samples: Option<usize>,
    batch_size: Option<usize>,
    z_elim: Option<f64>,
    seed: Option<u64>,
    objective: Option<Objective>,
    completion: Option<CompletionMode>,
    evaluator: Option<WorldEvalMode>,
}

impl SolveOptions {
    fn into_config(self, produce_id: &str) -> SolveConfig {
        let max_samples = self.max_samples.unwrap_or(SAMPLES);
        let min_samples = self.min_samples.unwrap_or(MIN_SAMPLES).min(max_samples);
        SolveConfig {
            max_samples,
            min_samples,
            batch_size: self.batch_size.unwrap_or(0),
            z_elim: self.z_elim.unwrap_or(Z_ELIM),
            seed: self.seed.unwrap_or(SEED),
            objective: self
                .objective
                .unwrap_or_else(|| exam::default_objective(produce_id)),
            completion: self.completion.unwrap_or(CompletionMode::ConditionedV2),
            evaluator: self.evaluator.unwrap_or(WorldEvalMode::Balanced),
        }
    }
}

#[derive(Deserialize)]
struct Request {
    state: State,
    offer: Offer,
    #[serde(default)]
    options: SolveOptions,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Offer {
    active: bool,
    select_status: String,
    rewards: Vec<Reward>,
    #[serde(default)]
    skip_visible: bool,
    #[serde(default)]
    skip_ready: Option<bool>,
    #[serde(default)]
    reroll_enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reward {
    index: usize,
    resource_type: String,
    card_id: String,
    #[serde(default)]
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
    #[serde(default)]
    before_audition_refresh_recovery_permil: i32,
    vocal: i32,
    dance: i32,
    visual: i32,
    #[serde(default)]
    vocal_growth_rate_permil: i32,
    #[serde(default)]
    dance_growth_rate_permil: i32,
    #[serde(default)]
    visual_growth_rate_permil: i32,
    #[serde(default)]
    vocal_limit: i32,
    #[serde(default)]
    dance_limit: i32,
    #[serde(default)]
    visual_limit: i32,
    #[serde(default)]
    produce_card_remain_select_reroll_count: Option<u32>,
    #[serde(default)]
    drinks: Vec<OpenDrink>,
    deck_context: Inventory,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Inventory {
    cards: Vec<Held>,
    #[serde(default)]
    items: Vec<OpenItem>,
    #[serde(default)]
    support_cards: Vec<OpenSupportCard>,
    remaining: BTreeMap<u32, Vec<String>>,
    #[serde(default)]
    errors: Vec<String>,
    forecast: Forecast,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Forecast {
    producer_level: u32,
    #[serde(default)]
    excluded_card_ids: Vec<String>,
    #[serde(default)]
    disabled_card_ids: Vec<String>,
    #[serde(default)]
    memory_cards: Vec<Memory>,
    final_exam: exam::Target,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Form {
    id: String,
    #[serde(default)]
    upgrade_count: u32,
    #[serde(default)]
    customize_count: u32,
    #[serde(default)]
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

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Held {
    number: u32,
    #[serde(default)]
    origin_type: String,
    #[serde(default)]
    deleted: bool,
    #[serde(flatten)]
    form: Form,
}

#[derive(Clone, Deserialize)]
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

/// Only NIA / Qualifier / HIF (`produce-004/005/007/008`) auto-remove native
/// starter cards before the final exam. Regular/Pro/Master (`produce-001..003`)
/// and Legend (`produce-006`) retain starters unless explicitly deleted.
fn scenario_strips_starters(produce_id: &str) -> bool {
    matches!(
        produce_id,
        "produce-004" | "produce-005" | "produce-007" | "produce-008"
    )
}

fn is_untagged_native_starter(master: &Master, produce_id: &str, c: &Held) -> bool {
    if !scenario_strips_starters(produce_id) || c.origin_type != "Produce" {
        return false;
    }
    let row = master.card(&c.form.id, c.form.upgrade_count as i32);
    s(&row["searchTag"]) != "starter"
        && tail(s(&row["rarity"])) == "N"
        && b(&row["isInitialDeckProduceCard"])
}

fn future_spend_days(today: u32, remaining: &BTreeMap<u32, Vec<String>>) -> usize {
    let mut count = 0usize;
    for (_, options) in
        remaining.range((std::ops::Bound::Excluded(today), std::ops::Bound::Unbounded))
    {
        if options.iter().any(|s| s.ends_with("AuditionFinal|exam")) {
            return count;
        }
        if options
            .iter()
            .any(|s| s.ends_with("|shop") || s.ends_with("|customize"))
        {
            count += 1;
        }
    }
    count
}

fn build_reroll_config(
    offer_reroll_enabled: bool,
    offer_size: usize,
    remaining_rerolls: Option<u32>,
    allow_skip: bool,
) -> Option<RerollConfig> {
    if !offer_reroll_enabled || remaining_rerolls == Some(0) {
        return None;
    }
    Some(RerollConfig {
        enabled: true,
        offer_size: offer_size.max(1),
        remaining_charges: remaining_rerolls.unwrap_or(1) as usize,
        remaining_rerolls,
        allow_skip,
        upgraded_rate: None,
        z_margin: 0.5,
    })
}

struct PreparedState {
    produce_id: String,
    exam: Cell,
    schedule_weights: ScheduleWeights,
    projected_stats: exam::ProjectedStats,
    deck: Vec<Cell>,
    deck_meta: Vec<Held>,
    pruned_native_starters: Vec<Held>,
    guaranteed_cards: Vec<Cell>,
    future: Vec<Day>,
    future_spend_days: usize,
    producer_level: u32,
    blocked: HashSet<String>,
    reroll_charges: Option<u32>,
}

fn prepare_state(master: &Master, mut state: State) -> R<PreparedState> {
    let dc = &state.deck_context;
    if !dc.errors.is_empty() || dc.cards.is_empty() || dc.forecast.producer_level == 0 {
        return Err(format!("incomplete inventory or forecast: {:?}", dc.errors));
    }
    let future = itinerary(state.step_number, &dc.remaining)?;
    let spend_days = future_spend_days(state.step_number, &dc.remaining);
    let (exam, schedule_weights, projected_stats) = exam::project(master, &mut state, &future)?;
    let reroll_charges = state.produce_card_remain_select_reroll_count;
    let produce_id = state.produce_id;
    let step_number = state.step_number;
    let Inventory {
        mut cards,
        forecast,
        ..
    } = state.deck_context;
    let guaranteed_cards = grants(
        forecast.memory_cards,
        &cards,
        step_number == 0,
        future.iter().any(|d| matches!(d, Day::Midterm)),
    )?;
    cards.sort_unstable_by_key(|c| c.number);
    if cards.windows(2).any(|w| w[0].number == w[1].number) {
        return Err("duplicate physical card number".into());
    }
    let mut deck = Vec::with_capacity(cards.len());
    let mut deck_meta = Vec::with_capacity(cards.len());
    let mut pruned_native_starters = Vec::new();
    for c in cards.into_iter().filter(|c| !c.deleted) {
        // Tagged starters (`searchTag == "starter"`) stay in `req.deck` so
        // pre-pruning `deck_index` mutations work and `engine-deck` prunes them
        // consistently. Only untagged native starters on auto-strip scenarios
        // are omitted here.
        if is_untagged_native_starter(master, &produce_id, &c) {
            pruned_native_starters.push(c);
            continue;
        }
        let cell = c.form.clone().card()?;
        deck.push(cell);
        deck_meta.push(c);
    }
    Ok(PreparedState {
        produce_id,
        exam,
        schedule_weights,
        projected_stats,
        deck,
        deck_meta,
        pruned_native_starters,
        guaranteed_cards,
        future,
        future_spend_days: spend_days,
        producer_level: forecast.producer_level,
        blocked: forecast
            .disabled_card_ids
            .into_iter()
            .chain(forecast.excluded_card_ids)
            .collect(),
        reroll_charges,
    })
}

fn check_forecast_error(request: &Value) -> PilotResult<()> {
    if let Some(message) = request
        .pointer("/state/deckContext/forecast/error")
        .and_then(Value::as_str)
    {
        return Err(PilotError::Solver(format!("deck forecast: {message}")));
    }
    Ok(())
}

fn projected_stats_json(p: exam::ProjectedStats) -> Value {
    json!({
        "vocal": p.vocal,
        "dance": p.dance,
        "visual": p.visual,
        "maxStamina": p.max_stamina,
        "stamina": p.stamina,
    })
}

fn arm_score_json(arm: &engine_deck::ArmStats) -> Value {
    json!({
        "mean": arm.utility,
        "utility": arm.utility,
        "rawMean": arm.raw_mean,
        "rawStd": arm.raw_std,
        "deltaVsBest": arm.delta_vs_best,
        "pairedSe": arm.paired_se_vs_best,
        "samples": arm.samples,
        "eliminatedAt": arm.eliminated_at,
        "guaranteed": arm.guaranteed_applied,
    })
}

fn run_reward_decision(
    master: Arc<Master>,
    state: State,
    offer: Offer,
    options: SolveOptions,
    start: Instant,
) -> PilotResult<Value> {
    if !offer.active || offer.select_status != "None" || offer.rewards.is_empty() {
        return Err(PilotError::Solver("expected a fresh reward menu".into()));
    }
    let mut indices = HashSet::new();
    let mut candidates = Vec::with_capacity(offer.rewards.len() + 1);
    for r in &offer.rewards {
        if r.resource_type != "ProduceCard" || r.index == 0 || !indices.insert(r.index) {
            return Err(PilotError::Solver(
                "expected unambiguous skill reward slots".into(),
            ));
        }
        let card = data!({"id": r.card_id.as_str(), "upgradeCount": r.card_upgrade_count});
        candidates.push(Candidate::new(Mutation::Add { card }));
    }

    let prepared = prepare_state(&master, state).map_err(PilotError::Solver)?;

    let include_skip = offer.skip_visible && offer.skip_ready != Some(false);
    let skip_arm_idx = if include_skip {
        let idx = candidates.len();
        candidates.push(Candidate::new(Mutation::Skip));
        Some(idx)
    } else {
        None
    };

    let reroll = build_reroll_config(
        offer.reroll_enabled,
        offer.rewards.len(),
        prepared.reroll_charges,
        include_skip,
    );

    let solve_cfg = options.into_config(&prepared.produce_id);
    let req = DecisionRequest {
        produce_id: prepared.produce_id,
        exam: prepared.exam,
        deck: prepared.deck,
        guaranteed_cards: prepared.guaranteed_cards,
        candidates,
        producer_level: prepared.producer_level,
        blocked: prepared.blocked,
        future: prepared.future,
        schedule_weights: Some(prepared.schedule_weights),
        reroll,
    };

    let solver = SOLVER.as_ref().map_err(|e| PilotError::Solver(e.clone()))?;
    let decision = solver
        .decide(master, req, solve_cfg, start + BUDGET)
        .map_err(PilotError::Solver)?;

    Ok(format_reward_decision(
        &offer,
        skip_arm_idx,
        prepared.projected_stats,
        &decision,
        start,
    ))
}

fn format_reward_decision(
    offer: &Offer,
    skip_arm_idx: Option<usize>,
    projected: exam::ProjectedStats,
    decision: &Decision,
    start: Instant,
) -> Value {
    let reroll_rec = decision.reroll.as_ref().is_some_and(|r| r.recommend);
    let best_is_skip = skip_arm_idx == Some(decision.choice);
    let action = if reroll_rec {
        "reroll"
    } else if best_is_skip {
        "skip"
    } else {
        "take"
    };

    let best_card_arm = if best_is_skip {
        (0..offer.rewards.len())
            .max_by(|&a, &b| {
                let aa = &decision.arms[a];
                let bb = &decision.arms[b];
                aa.utility
                    .total_cmp(&bb.utility)
                    .then_with(|| aa.raw_mean.total_cmp(&bb.raw_mean))
            })
            .unwrap_or(0)
    } else {
        decision.choice
    };

    let (chosen_index, card_id, upgrade_count) = if action == "skip" {
        (0usize, String::new(), 0u32)
    } else {
        let r = &offer.rewards[best_card_arm];
        (r.index, r.card_id.clone(), r.card_upgrade_count)
    };

    let scores: Vec<Value> = offer
        .rewards
        .iter()
        .enumerate()
        .map(|(i, card)| {
            let mut row = arm_score_json(&decision.arms[i]);
            row["index"] = json!(card.index);
            row
        })
        .collect();

    let skip_info = skip_arm_idx.map(|idx| arm_score_json(&decision.arms[idx]));

    json!({
        "action": action,
        "index": chosen_index,
        "cardId": card_id,
        "upgradeCount": upgrade_count,
        "samples": decision.samples,
        "scores": scores,
        "skip": skip_info,
        "reroll": decision.reroll,
        "earlyStopped": decision.early_stopped,
        "eliminatedArms": decision.eliminated_arms,
        "totalWorldEvals": decision.total_world_evals,
        "elapsedMs": start.elapsed().as_millis(),
        "futureSlots": decision.future_slots,
        "eligibleFamilies": decision.eligible_families,
        "projectedStats": projected_stats_json(projected),
    })
}

pub(crate) fn choose(master: Arc<Master>, request: Value, start: Instant) -> PilotResult<Value> {
    check_forecast_error(&request)?;
    let Request {
        state,
        offer,
        options,
    } = serde_json::from_value(request).map_err(|e| {
        PilotError::Solver(format!("invalid deck snapshot (check bridge version): {e}"))
    })?;
    run_reward_decision(master, state, offer, options, start)
}

// ---------------------------------------------------------------------------
// Unified deck mutation solver (`upgrade`, `delete`, `change`, `customize`, `shop`, `reward`)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverlayCard {
    id: String,
    #[serde(default)]
    upgrade_count: u32,
    #[serde(default)]
    restricted: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelectOverlay {
    #[serde(default)]
    active: bool,
    #[serde(default = "default_one")]
    min: usize,
    #[serde(default)]
    cards: Vec<OverlayCard>,
}

fn default_one() -> usize {
    1
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelectorMutationRequest {
    state: State,
    overlay: SelectOverlay,
    #[serde(default)]
    allow_skip: bool,
    #[serde(default)]
    options: SolveOptions,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomizeOptionInput {
    index: usize,
    #[serde(default)]
    customize_count: Option<u32>,
    #[serde(default)]
    customize_path: Option<u32>,
    #[serde(default)]
    customize_grow_effect_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomizeMutationRequest {
    state: State,
    #[serde(default)]
    card_number: Option<u32>,
    #[serde(default)]
    card: Option<Form>,
    #[serde(default)]
    customize_options: Vec<CustomizeOptionInput>,
    #[serde(default)]
    allow_skip: bool,
    #[serde(default)]
    options: SolveOptions,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShopItem {
    index: usize,
    #[serde(default)]
    resource_type: String,
    #[serde(default)]
    resource_id: String,
    #[serde(default)]
    upgrade_count: u32,
    #[serde(default)]
    price: i32,
    #[serde(default)]
    purchased: bool,
    #[serde(default)]
    locked: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShopSnapshot {
    #[serde(default)]
    produce_point: i32,
    #[serde(default)]
    items: Vec<ShopItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShopMutationRequest {
    state: State,
    shop: ShopSnapshot,
    #[serde(default = "default_reserve_pp")]
    reserve_pp: i32,
    #[serde(default)]
    pp_penalty_per_point: Option<f64>,
    #[serde(default)]
    include_services: bool,
    #[serde(default)]
    options: SolveOptions,
}

fn default_reserve_pp() -> i32 {
    40
}

fn find_deck_index(
    meta: &[Held],
    id: &str,
    upgrade_count: u32,
    used_indices: &HashSet<usize>,
) -> Option<usize> {
    // Prefer an uncustomized matching copy not already claimed by another overlay slot.
    meta.iter()
        .enumerate()
        .filter(|(i, c)| {
            !used_indices.contains(i) && c.form.id == id && c.form.upgrade_count == upgrade_count
        })
        .min_by_key(|(_, c)| (c.form.customize_count, c.number))
        .map(|(i, _)| i)
        .or_else(|| {
            meta.iter()
                .enumerate()
                .find(|(_, c)| c.form.id == id && c.form.upgrade_count == upgrade_count)
                .map(|(i, _)| i)
        })
}

fn matches_pruned_starter(pruned: &[Held], id: &str, upgrade_count: u32) -> bool {
    pruned
        .iter()
        .any(|c| c.form.id == id && c.form.upgrade_count == upgrade_count)
}

fn run_selector_mutation(
    master: Arc<Master>,
    kind: &str,
    req_val: Value,
    start: Instant,
) -> PilotResult<Value> {
    let req: SelectorMutationRequest = serde_json::from_value(req_val)
        .map_err(|e| PilotError::Solver(format!("invalid {kind} mutation request: {e}")))?;
    if !req.overlay.active || req.overlay.cards.is_empty() {
        return Err(PilotError::Solver(format!(
            "inactive or empty {kind} card selector overlay"
        )));
    }
    let prepared = prepare_state(&master, req.state).map_err(PilotError::Solver)?;
    let min_picks = req.overlay.min.max(1);

    struct Group {
        overlay_indices: Vec<usize>,
        card_id: String,
        upgrade_count: u32,
        deck_index: Option<usize>,
        mutation: Mutation,
    }

    let mut groups: Vec<Group> = Vec::new();
    let mut key_to_group: HashMap<(String, u32, Option<u32>, Vec<String>), usize> = HashMap::new();
    let mut claimed_deck = HashSet::new();

    for (ov_idx, card) in req.overlay.cards.iter().enumerate() {
        if card.restricted {
            continue;
        }
        if kind == "upgrade" {
            if card.upgrade_count > 0
                || master.card_can_upgrade(&card.id, card.upgrade_count as i32) != Some(true)
            {
                continue;
            }
        }
        let deck_idx = find_deck_index(
            &prepared.deck_meta,
            &card.id,
            card.upgrade_count,
            &claimed_deck,
        );
        let (mutation, eq_key) = if let Some(di) = deck_idx {
            claimed_deck.insert(di);
            let held = &prepared.deck_meta[di];
            let m = match kind {
                "upgrade" => Mutation::Upgrade { deck_index: di },
                "delete" => Mutation::Delete { deck_index: di },
                "change" => Mutation::Replace {
                    deck_index: di,
                    replacement: None,
                },
                _ => unreachable!(),
            };
            (
                m,
                (
                    held.form.id.clone(),
                    held.form.upgrade_count,
                    Some(held.form.customize_count),
                    held.form.customize_grow_effect_ids.clone(),
                ),
            )
        } else if matches_pruned_starter(
            &prepared.pruned_native_starters,
            &card.id,
            card.upgrade_count,
        ) && kind != "change"
        {
            // Mutating an auto-pruned native starter leaves the final-exam deck unchanged.
            (
                Mutation::Skip,
                (card.id.clone(), card.upgrade_count, None, Vec::new()),
            )
        } else {
            continue;
        };

        if let Some(&gidx) = key_to_group.get(&eq_key) {
            groups[gidx].overlay_indices.push(ov_idx);
        } else {
            let gidx = groups.len();
            key_to_group.insert(eq_key, gidx);
            groups.push(Group {
                overlay_indices: vec![ov_idx],
                card_id: card.id.clone(),
                upgrade_count: card.upgrade_count,
                deck_index: deck_idx,
                mutation,
            });
        }
    }

    let total_selectable: usize = groups.iter().map(|g| g.overlay_indices.len()).sum();
    if total_selectable < min_picks {
        return Err(PilotError::Solver(format!(
            "fewer than {min_picks} mappable {kind} candidates in deck"
        )));
    }

    let mut candidates: Vec<Candidate> = groups
        .iter()
        .map(|g| Candidate::new(g.mutation.clone()))
        .collect();
    let skip_arm_idx = if req.allow_skip && kind == "delete" {
        let idx = candidates.len();
        candidates.push(Candidate::new(Mutation::Skip));
        Some(idx)
    } else {
        None
    };

    let mut solve_cfg = req.options.into_config(&prepared.produce_id);
    if min_picks > 1 {
        // Multi-pick needs accurate top-K ordering; disable early elimination.
        solve_cfg.z_elim = 0.0;
        solve_cfg.max_samples = solve_cfg.max_samples.min(72);
        solve_cfg.min_samples = solve_cfg.max_samples;
    }

    let dec_req = DecisionRequest {
        produce_id: prepared.produce_id,
        exam: prepared.exam,
        deck: prepared.deck,
        guaranteed_cards: prepared.guaranteed_cards,
        candidates,
        producer_level: prepared.producer_level,
        blocked: prepared.blocked,
        future: prepared.future,
        schedule_weights: Some(prepared.schedule_weights),
        reroll: None,
    };

    let solver = SOLVER.as_ref().map_err(|e| PilotError::Solver(e.clone()))?;
    let decision = solver
        .decide(master, dec_req, solve_cfg, start + BUDGET)
        .map_err(PilotError::Solver)?;

    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by(|&a, &b| {
        let aa = &decision.arms[a];
        let bb = &decision.arms[b];
        bb.utility
            .total_cmp(&aa.utility)
            .then_with(|| bb.raw_mean.total_cmp(&aa.raw_mean))
            .then_with(|| groups[a].overlay_indices[0].cmp(&groups[b].overlay_indices[0]))
    });

    let skip_won = skip_arm_idx == Some(decision.choice);
    let mut picked_indices = Vec::with_capacity(min_picks);
    if !skip_won {
        for &gidx in &order {
            for &ov_idx in &groups[gidx].overlay_indices {
                picked_indices.push(ov_idx);
                if picked_indices.len() == min_picks {
                    break;
                }
            }
            if picked_indices.len() == min_picks {
                break;
            }
        }
    }

    let rankings: Vec<Value> = order
        .iter()
        .map(|&gidx| {
            let g = &groups[gidx];
            let mut row = arm_score_json(&decision.arms[gidx]);
            row["index"] = json!(g.overlay_indices[0]);
            row["indices"] = json!(g.overlay_indices);
            row["cardId"] = json!(g.card_id);
            row["upgradeCount"] = json!(g.upgrade_count);
            row["deckIndex"] = json!(g.deck_index);
            row
        })
        .collect();

    let best_group = &groups[order[0]];
    Ok(json!({
        "kind": kind,
        "action": if skip_won { "skip" } else { "select" },
        "index": if skip_won { Value::Null } else { json!(picked_indices[0]) },
        "indices": picked_indices,
        "cardId": if skip_won { "" } else { best_group.card_id.as_str() },
        "upgradeCount": if skip_won { 0 } else { best_group.upgrade_count },
        "rankings": rankings,
        "skip": skip_arm_idx.map(|i| arm_score_json(&decision.arms[i])),
        "samples": decision.samples,
        "earlyStopped": decision.early_stopped,
        "eliminatedArms": decision.eliminated_arms,
        "elapsedMs": start.elapsed().as_millis(),
    }))
}

fn enumerate_master_customize_options(
    master: &Master,
    deck_index: usize,
    held: &Held,
) -> Vec<(usize, Mutation)> {
    let id = &held.form.id;
    let up = held.form.upgrade_count as i32;
    let existing_count = held.form.customize_count;
    let existing_grows = &held.form.customize_grow_effect_ids;
    let paths = refs(&master.card(id, up)["produceCardCustomizeIds"], "id");
    let mut out = Vec::new();
    for opt_idx in 0..paths.len() {
        let mut resolved = None;
        for step_cost in [1u32, 2u32] {
            if existing_count + step_cost > 3 {
                continue;
            }
            let info = master.customization(id, up, step_cost as i32, Some(opt_idx as i32));
            if !b(&info["ambiguous"]) {
                let grows: Vec<String> = arr(&info["candidates"])
                    .iter()
                    .filter_map(|c| {
                        let gid = s(&c["growEffectId"]);
                        (!gid.is_empty() && !master.grow(gid).is_null()).then(|| gid.to_owned())
                    })
                    .collect();
                if !grows.is_empty() {
                    resolved = Some((step_cost, grows));
                    break;
                }
            }
        }
        let Some((step_cost, step_grows)) = resolved else {
            continue;
        };
        let mutation = if existing_count == 0 && existing_grows.is_empty() {
            Mutation::Customize {
                deck_index,
                customize_count: step_cost,
                customize_path: Some(opt_idx as u32),
                customize_grow_effect_ids: Vec::new(),
            }
        } else {
            let mut combined = existing_grows.clone();
            combined.extend(step_grows);
            Mutation::Customize {
                deck_index,
                customize_count: existing_count + step_cost,
                customize_path: None,
                customize_grow_effect_ids: combined,
            }
        };
        out.push((opt_idx, mutation));
    }
    out
}

fn run_customize_mutation(
    master: Arc<Master>,
    req_val: Value,
    start: Instant,
) -> PilotResult<Value> {
    let req: CustomizeMutationRequest = serde_json::from_value(req_val)
        .map_err(|e| PilotError::Solver(format!("invalid customize mutation request: {e}")))?;
    let prepared = prepare_state(&master, req.state).map_err(PilotError::Solver)?;

    let deck_index = if let Some(num) = req.card_number {
        prepared
            .deck_meta
            .iter()
            .position(|c| c.number == num)
            .ok_or_else(|| PilotError::Solver(format!("card number {num} not found in deck")))?
    } else if let Some(form) = &req.card {
        prepared
            .deck_meta
            .iter()
            .position(|c| {
                c.form.id == form.id
                    && c.form.upgrade_count == form.upgrade_count
                    && c.form.customize_count == form.customize_count
            })
            .ok_or_else(|| PilotError::Solver("target customize card not found in deck".into()))?
    } else {
        return Err(PilotError::Solver(
            "customize request requires cardNumber or card".into(),
        ));
    };

    let held = &prepared.deck_meta[deck_index];
    let mut recipe_arms: Vec<(usize, Mutation)> = Vec::new();
    if !req.customize_options.is_empty() {
        for opt in req.customize_options {
            let count = opt
                .customize_count
                .unwrap_or(held.form.customize_count + 1);
            let m = if !opt.customize_grow_effect_ids.is_empty() {
                Mutation::Customize {
                    deck_index,
                    customize_count: count,
                    customize_path: None,
                    customize_grow_effect_ids: opt.customize_grow_effect_ids,
                }
            } else {
                Mutation::Customize {
                    deck_index,
                    customize_count: count,
                    customize_path: Some(opt.customize_path.unwrap_or(opt.index as u32)),
                    customize_grow_effect_ids: Vec::new(),
                }
            };
            recipe_arms.push((opt.index, m));
        }
    } else {
        recipe_arms = enumerate_master_customize_options(&master, deck_index, held);
    }

    if recipe_arms.is_empty() {
        return Err(PilotError::Solver(format!(
            "no legal customize recipes for {}#{}",
            held.form.id, held.form.upgrade_count
        )));
    }

    let mut candidates: Vec<Candidate> = recipe_arms
        .iter()
        .map(|(_, m)| Candidate::new(m.clone()))
        .collect();
    let skip_arm_idx = if req.allow_skip {
        let idx = candidates.len();
        candidates.push(Candidate::new(Mutation::Skip));
        Some(idx)
    } else {
        None
    };

    let solve_cfg = req.options.into_config(&prepared.produce_id);
    let dec_req = DecisionRequest {
        produce_id: prepared.produce_id,
        exam: prepared.exam,
        deck: prepared.deck,
        guaranteed_cards: prepared.guaranteed_cards,
        candidates,
        producer_level: prepared.producer_level,
        blocked: prepared.blocked,
        future: prepared.future,
        schedule_weights: Some(prepared.schedule_weights),
        reroll: None,
    };

    let solver = SOLVER.as_ref().map_err(|e| PilotError::Solver(e.clone()))?;
    let decision = solver
        .decide(master, dec_req, solve_cfg, start + BUDGET)
        .map_err(PilotError::Solver)?;

    let skip_won = skip_arm_idx == Some(decision.choice);
    let mut order: Vec<usize> = (0..recipe_arms.len()).collect();
    order.sort_by(|&a, &b| {
        let aa = &decision.arms[a];
        let bb = &decision.arms[b];
        bb.utility
            .total_cmp(&aa.utility)
            .then_with(|| bb.raw_mean.total_cmp(&aa.raw_mean))
            .then_with(|| recipe_arms[a].0.cmp(&recipe_arms[b].0))
    });

    let rankings: Vec<Value> = order
        .iter()
        .map(|&idx| {
            let mut row = arm_score_json(&decision.arms[idx]);
            row["customizeIndex"] = json!(recipe_arms[idx].0);
            row
        })
        .collect();

    Ok(json!({
        "kind": "customize",
        "action": if skip_won { "skip" } else { "customize" },
        "customizeIndex": if skip_won { -1 } else { recipe_arms[order[0]].0 as i64 },
        "cardNumber": held.number,
        "cardId": held.form.id,
        "upgradeCount": held.form.upgrade_count,
        "rankings": rankings,
        "skip": skip_arm_idx.map(|i| arm_score_json(&decision.arms[i])),
        "samples": decision.samples,
        "earlyStopped": decision.early_stopped,
        "eliminatedArms": decision.eliminated_arms,
        "elapsedMs": start.elapsed().as_millis(),
    }))
}

fn default_pp_penalty(objective: &Objective) -> f64 {
    match objective {
        Objective::RatingCurve { .. } => 0.15,
        Objective::RiskAdjusted { curve: Some(_), .. } => 0.15,
        _ => 10.0,
    }
}

/// Dynamic shop PP reserve and opportunity-cost penalty.
/// On the last shop/customize before Final Exam (`future_spend_days == 0`),
/// leftover PP has zero value so both reserve and opportunity penalty drop to 0.
fn dynamic_shop_economics(
    objective: &Objective,
    produce_point: i32,
    base_reserve_pp: i32,
    future_spend_days: usize,
    explicit_pp_penalty: Option<f64>,
) -> (i32, f64) {
    let base_reserve = base_reserve_pp.max(0);
    if future_spend_days == 0 {
        return (0, explicit_pp_penalty.unwrap_or(0.0));
    }
    let effective_reserve = if future_spend_days == 1 && produce_point >= 300 {
        base_reserve / 2
    } else {
        base_reserve
    };
    let effective_penalty = explicit_pp_penalty.unwrap_or_else(|| {
        let base = default_pp_penalty(objective);
        let scale = if future_spend_days == 1 {
            if produce_point >= 350 { 0.25 } else { 0.5 }
        } else if produce_point >= 400 {
            0.3
        } else if produce_point >= 250 {
            0.6
        } else {
            1.0
        };
        base * scale
    });
    (effective_reserve, effective_penalty)
}

fn card_rarity_rank(master: &Master, id: &str, up: u32) -> u8 {
    match tail(s(&master.card(id, up as i32)["rarity"])) {
        "Legend" => 5,
        "Ssr" => 4,
        "Sr" => 3,
        "R" => 2,
        "N" => 1,
        _ => 0,
    }
}

fn run_shop_mutation(master: Arc<Master>, req_val: Value, start: Instant) -> PilotResult<Value> {
    let req: ShopMutationRequest = serde_json::from_value(req_val)
        .map_err(|e| PilotError::Solver(format!("invalid shop mutation request: {e}")))?;
    let prepared = prepare_state(&master, req.state).map_err(PilotError::Solver)?;
    let solve_cfg = req.options.into_config(&prepared.produce_id);
    let (effective_reserve, pp_weight) = dynamic_shop_economics(
        &solve_cfg.objective,
        req.shop.produce_point,
        req.reserve_pp,
        prepared.future_spend_days,
        req.pp_penalty_per_point,
    );
    let budget = req.shop.produce_point - effective_reserve;

    // Collect already-held unique card IDs so we never submit an illegal noDeckDuplication add.
    let held_unique: HashSet<&str> = prepared
        .deck_meta
        .iter()
        .filter(|c| b(&master.card(&c.form.id, 0)["noDeckDuplication"]))
        .map(|c| c.form.id.as_str())
        .collect();

    struct ShopCand {
        shop_index: usize,
        resource_type: String,
        resource_id: String,
        upgrade_count: u32,
        price: i32,
        target_deck_index: Option<usize>,
        candidate: Candidate,
    }

    let mut shop_cands: Vec<ShopCand> = Vec::new();
    for item in &req.shop.items {
        if item.purchased || item.locked || item.price <= 0 || item.price > budget {
            continue;
        }
        let offset = -(f64::from(item.price) * pp_weight);
        let rt = item.resource_type.as_str();
        if rt.contains("ProduceCard") && !rt.contains("Upgrade") && !rt.contains("Delete") {
            if item.resource_id.is_empty()
                || master
                    .card(&item.resource_id, item.upgrade_count as i32)
                    .is_null()
            {
                continue;
            }
            if held_unique.contains(item.resource_id.as_str()) {
                continue;
            }
            let card =
                data!({"id": item.resource_id.as_str(), "upgradeCount": item.upgrade_count});
            shop_cands.push(ShopCand {
                shop_index: item.index,
                resource_type: item.resource_type.clone(),
                resource_id: item.resource_id.clone(),
                upgrade_count: item.upgrade_count,
                price: item.price,
                target_deck_index: None,
                candidate: Candidate::with_offset(Mutation::Add { card }, offset),
            });
        } else if req.include_services && rt.contains("Upgrade") {
            // Prioritize up to 8 distinct highest-rarity upgradeable cards to keep shop solving fast.
            let mut seen = HashSet::new();
            let mut targets: Vec<(u8, usize, &Held)> = Vec::new();
            for (di, c) in prepared.deck_meta.iter().enumerate() {
                if c.form.upgrade_count == 0
                    && master.card_can_upgrade(&c.form.id, 0) == Some(true)
                    && seen.insert(c.form.id.as_str())
                {
                    let row = master.card(&c.form.id, 0);
                    if tail(s(&row["category"])) == "Trouble" {
                        continue;
                    }
                    let rank = card_rarity_rank(&master, &c.form.id, 0);
                    targets.push((rank, di, c));
                }
            }
            targets.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            for (_, di, c) in targets.into_iter().take(8) {
                shop_cands.push(ShopCand {
                    shop_index: item.index,
                    resource_type: item.resource_type.clone(),
                    resource_id: c.form.id.clone(),
                    upgrade_count: 0,
                    price: item.price,
                    target_deck_index: Some(di),
                    candidate: Candidate::with_offset(Mutation::Upgrade { deck_index: di }, offset),
                });
            }
        } else if req.include_services && rt.contains("Delete") {
            // Prioritize up to 8 distinct weakest/trouble/low-rarity deletable cards.
            let mut seen = HashSet::new();
            let mut targets: Vec<(u8, u32, usize, &Held)> = Vec::new();
            for (di, c) in prepared.deck_meta.iter().enumerate() {
                if seen.insert((c.form.id.as_str(), c.form.upgrade_count)) {
                    let row = master.card(&c.form.id, c.form.upgrade_count as i32);
                    let is_trouble = tail(s(&row["category"])) == "Trouble";
                    let is_starter = s(&row["searchTag"]) == "starter";
                    if is_starter && scenario_strips_starters(&prepared.produce_id) {
                        // Auto-pruned starters on NIA/HIF have zero delete value at final exam.
                        continue;
                    }
                    let prio = if is_trouble {
                        0
                    } else {
                        card_rarity_rank(&master, &c.form.id, c.form.upgrade_count) + 1
                    };
                    targets.push((prio, c.form.upgrade_count, di, c));
                }
            }
            targets.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
            for (_, _, di, c) in targets.into_iter().take(8) {
                shop_cands.push(ShopCand {
                    shop_index: item.index,
                    resource_type: item.resource_type.clone(),
                    resource_id: c.form.id.clone(),
                    upgrade_count: c.form.upgrade_count,
                    price: item.price,
                    target_deck_index: Some(di),
                    candidate: Candidate::with_offset(Mutation::Delete { deck_index: di }, offset),
                });
            }
        }
    }

    if shop_cands.is_empty() {
        return Ok(json!({
            "kind": "shop",
            "action": "skip",
            "index": Value::Null,
            "resourceType": "",
            "resourceId": "",
            "upgradeCount": 0,
            "price": 0,
            "effectiveReservePP": effective_reserve,
            "ppPenaltyPerPoint": pp_weight,
            "futureSpendDays": prepared.future_spend_days,
            "rankings": [],
            "samples": 0,
            "earlyStopped": false,
            "eliminatedArms": 0,
            "elapsedMs": start.elapsed().as_millis(),
        }));
    }

    // Keep total arms within engine-deck's 64-arm limit (1 Skip + up to 63 options).
    shop_cands.truncate(63);

    let mut candidates = Vec::with_capacity(shop_cands.len() + 1);
    candidates.push(Candidate::new(Mutation::Skip));
    for sc in &shop_cands {
        candidates.push(sc.candidate.clone());
    }

    let dec_req = DecisionRequest {
        produce_id: prepared.produce_id,
        exam: prepared.exam,
        deck: prepared.deck,
        guaranteed_cards: prepared.guaranteed_cards,
        candidates,
        producer_level: prepared.producer_level,
        blocked: prepared.blocked,
        future: prepared.future,
        schedule_weights: Some(prepared.schedule_weights),
        reroll: None,
    };

    let solver = SOLVER.as_ref().map_err(|e| PilotError::Solver(e.clone()))?;
    let decision = solver
        .decide(master, dec_req, solve_cfg, start + BUDGET)
        .map_err(PilotError::Solver)?;

    let skip_won = decision.choice == 0;
    let mut order: Vec<usize> = (0..shop_cands.len()).collect();
    order.sort_by(|&a, &b| {
        let aa = &decision.arms[a + 1];
        let bb = &decision.arms[b + 1];
        bb.utility
            .total_cmp(&aa.utility)
            .then_with(|| bb.raw_mean.total_cmp(&aa.raw_mean))
            .then_with(|| shop_cands[a].shop_index.cmp(&shop_cands[b].shop_index))
    });

    // Keep the highest-utility entry per distinct shop slot index so service
    // slots (CardUpgrade / CardDelete) appear once with their best target card.
    let mut seen_slots = HashSet::new();
    let rankings: Vec<Value> = order
        .iter()
        .filter(|&&idx| seen_slots.insert(shop_cands[idx].shop_index))
        .map(|&idx| {
            let sc = &shop_cands[idx];
            let mut row = arm_score_json(&decision.arms[idx + 1]);
            row["index"] = json!(sc.shop_index);
            row["resourceType"] = json!(sc.resource_type);
            row["resourceId"] = json!(sc.resource_id);
            row["upgradeCount"] = json!(sc.upgrade_count);
            row["price"] = json!(sc.price);
            row["targetDeckIndex"] = json!(sc.target_deck_index);
            row
        })
        .collect();

    if skip_won {
        Ok(json!({
            "kind": "shop",
            "action": "skip",
            "index": Value::Null,
            "resourceType": "",
            "resourceId": "",
            "upgradeCount": 0,
            "price": 0,
            "targetDeckIndex": Value::Null,
            "effectiveReservePP": effective_reserve,
            "ppPenaltyPerPoint": pp_weight,
            "futureSpendDays": prepared.future_spend_days,
            "rankings": rankings,
            "skip": arm_score_json(&decision.arms[0]),
            "samples": decision.samples,
            "earlyStopped": decision.early_stopped,
            "eliminatedArms": decision.eliminated_arms,
            "elapsedMs": start.elapsed().as_millis(),
        }))
    } else {
        let chosen = &shop_cands[decision.choice - 1];
        Ok(json!({
            "kind": "shop",
            "action": "buy",
            "index": chosen.shop_index,
            "resourceType": chosen.resource_type,
            "resourceId": chosen.resource_id,
            "upgradeCount": chosen.upgrade_count,
            "price": chosen.price,
            "targetDeckIndex": chosen.target_deck_index,
            "effectiveReservePP": effective_reserve,
            "ppPenaltyPerPoint": pp_weight,
            "futureSpendDays": prepared.future_spend_days,
            "rankings": rankings,
            "skip": arm_score_json(&decision.arms[0]),
            "samples": decision.samples,
            "earlyStopped": decision.early_stopped,
            "eliminatedArms": decision.eliminated_arms,
            "elapsedMs": start.elapsed().as_millis(),
        }))
    }
}

pub(crate) fn choose_mutation(
    master: Arc<Master>,
    request: Value,
    start: Instant,
) -> PilotResult<Value> {
    check_forecast_error(&request)?;
    let kind = request
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("reward")
        .to_owned();
    match kind.as_str() {
        "reward" => choose(master, request, start),
        "upgrade" | "delete" | "change" => run_selector_mutation(master, &kind, request, start),
        "customize" => run_customize_mutation(master, request, start),
        "shop" => run_shop_mutation(master, request, start),
        other => Err(PilotError::Solver(format!(
            "unsupported deck mutation kind: {other}"
        ))),
    }
}

// ---------------------------------------------------------------------------
// Upstream Memory Loadout Evaluator (offline-testable)
// ---------------------------------------------------------------------------

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StatBlock {
    #[serde(default)]
    vocal: i32,
    #[serde(default)]
    dance: i32,
    #[serde(default)]
    visual: i32,
    #[serde(default)]
    max_stamina: i32,
    #[serde(default)]
    stamina: Option<i32>,
    #[serde(default)]
    vocal_growth_rate_permil: i32,
    #[serde(default)]
    dance_growth_rate_permil: i32,
    #[serde(default)]
    visual_growth_rate_permil: i32,
    #[serde(default)]
    vocal_limit: i32,
    #[serde(default)]
    dance_limit: i32,
    #[serde(default)]
    visual_limit: i32,
    #[serde(default = "default_pre_exam_recovery")]
    before_audition_refresh_recovery_permil: i32,
}

fn default_pre_exam_recovery() -> i32 {
    500
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryCardSpec {
    #[serde(default = "default_produce_start")]
    phase: String,
    #[serde(flatten)]
    form: Form,
}

fn default_produce_start() -> String {
    "ProduceStart".into()
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryLoadoutInput {
    #[serde(default)]
    id: String,
    #[serde(default)]
    memory_ids: Vec<String>,
    #[serde(default)]
    conflict_keys: Vec<String>,
    #[serde(default)]
    memory_cards: Vec<MemoryCardSpec>,
    #[serde(default)]
    stat_bonus: StatBlock,
    #[serde(default)]
    items: Vec<OpenItem>,
    #[serde(default)]
    extra_rating_bonus: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryEvaluationRequest {
    produce_id: String,
    idol_card_id: String,
    #[serde(default = "default_producer_level")]
    producer_level: u32,
    #[serde(default)]
    base_stats: StatBlock,
    final_exam: exam::Target,
    #[serde(default)]
    base_deck: Vec<Form>,
    #[serde(default)]
    items: Vec<OpenItem>,
    #[serde(default)]
    support_cards: Vec<OpenSupportCard>,
    #[serde(default)]
    drinks: Vec<OpenDrink>,
    #[serde(default)]
    future: Option<Vec<Day>>,
    #[serde(default)]
    blocked: Vec<String>,
    #[serde(default = "default_max_memories")]
    max_memories: usize,
    #[serde(default)]
    rating_weight: Option<f64>,
    #[serde(default)]
    options: SolveOptions,
    loadouts: Vec<MemoryLoadoutInput>,
}

fn default_producer_level() -> u32 {
    60
}

fn default_max_memories() -> usize {
    4
}

fn default_full_run_future(produce_id: &str) -> Vec<Day> {
    match produce_id {
        "produce-001" | "produce-002" | "produce-003" => vec![
            Day::Lesson,
            Day::SpLesson,
            Day::Event,
            Day::SpLesson,
            Day::Shop,
            Day::Midterm,
            Day::SpLesson,
            Day::Lesson,
            Day::Event,
            Day::Shop,
        ],
        "produce-006" => vec![
            Day::SpLesson,
            Day::Lesson,
            Day::Event,
            Day::SpLesson,
            Day::Shop,
            Day::Midterm,
            Day::SpLesson,
            Day::SpLesson,
            Day::Event,
            Day::Shop,
            Day::Lesson,
        ],
        _ => vec![
            Day::SpLesson,
            Day::Lesson,
            Day::Event,
            Day::SpLesson,
            Day::Shop,
            Day::Midterm,
            Day::SpLesson,
            Day::Lesson,
            Day::Event,
            Day::Shop,
        ],
    }
}

fn validate_loadout_conflicts(
    master: &Master,
    base_deck: &[Cell],
    loadout: &MemoryLoadoutInput,
    max_memories: usize,
) -> Result<(), String> {
    if loadout.memory_ids.len() > max_memories {
        return Err(format!(
            "loadout has {} memories, exceeding limit {max_memories}",
            loadout.memory_ids.len()
        ));
    }
    if loadout.memory_cards.len() > max_memories {
        return Err(format!(
            "loadout has {} memory cards, exceeding limit {max_memories}",
            loadout.memory_cards.len()
        ));
    }
    let mut seen_ids = HashSet::new();
    for id in &loadout.memory_ids {
        if !id.is_empty() && !seen_ids.insert(id.as_str()) {
            return Err(format!("duplicate memoryId: {id}"));
        }
    }
    let mut seen_keys = HashSet::new();
    for key in &loadout.conflict_keys {
        if !key.is_empty() && !seen_keys.insert(key.as_str()) {
            return Err(format!("duplicate conflictKey: {key}"));
        }
    }
    let mut unique_cards: HashSet<String> = HashSet::new();
    for card in base_deck {
        let id = s(&card["id"]);
        if b(&master.card(id, 0)["noDeckDuplication"]) {
            unique_cards.insert(id.to_owned());
        }
    }
    for mc in &loadout.memory_cards {
        if mc.phase == "ProduceStart" {
            let row = master.card(&mc.form.id, mc.form.upgrade_count as i32);
            if row.is_null() {
                return Err(format!(
                    "unknown memory skill card {}#{}",
                    mc.form.id, mc.form.upgrade_count
                ));
            }
            if b(&master.card(&mc.form.id, 0)["noDeckDuplication"])
                && !unique_cards.insert(mc.form.id.clone())
            {
                return Err(format!(
                    "duplicate unique ProduceStart skill card: {}",
                    mc.form.id
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn evaluate_memory_loadouts(
    master: Arc<Master>,
    request: Value,
    start: Instant,
) -> PilotResult<Value> {
    let req: MemoryEvaluationRequest = serde_json::from_value(request)
        .map_err(|e| PilotError::Solver(format!("invalid memory evaluation request: {e}")))?;
    if req.loadouts.is_empty() {
        return Err(PilotError::Solver(
            "evaluate_memory_loadouts requires at least one loadout".into(),
        ));
    }
    if req.loadouts.len() > 64 {
        return Err(PilotError::Solver(
            "evaluate_memory_loadouts supports at most 64 candidate loadouts".into(),
        ));
    }

    let future = req
        .future
        .unwrap_or_else(|| default_full_run_future(&req.produce_id));
    let has_midterm = future.iter().any(|d| matches!(d, Day::Midterm));

    let mut base_deck = Vec::with_capacity(req.base_deck.len());
    for form in req.base_deck {
        base_deck.push(form.card().map_err(PilotError::Solver)?);
    }

    let base_max_stamina = req.base_stats.max_stamina.max(20);
    let base_stamina = req.base_stats.stamina.unwrap_or(base_max_stamina);
    let limits = [
        req.base_stats.vocal_limit,
        req.base_stats.dance_limit,
        req.base_stats.visual_limit,
    ];
    let base_projected = exam::project_final_stats(
        &req.produce_id,
        [
            req.base_stats.vocal,
            req.base_stats.dance,
            req.base_stats.visual,
        ],
        [
            req.base_stats.vocal_growth_rate_permil,
            req.base_stats.dance_growth_rate_permil,
            req.base_stats.visual_growth_rate_permil,
        ],
        limits,
        base_stamina,
        base_max_stamina,
        req.base_stats.before_audition_refresh_recovery_permil,
        &req.final_exam,
        &future,
    );

    let (base_exam, schedule_weights) = exam::build_exam_cell(
        &master,
        &req.produce_id,
        &req.idol_card_id,
        &req.final_exam,
        base_projected,
        req.drinks.clone(),
        req.items.clone(),
        req.support_cards.clone(),
    )
    .map_err(PilotError::Solver)?;

    let solve_cfg = req.options.into_config(&req.produce_id);
    let rating_coeff = exam::rating_coefficient(&req.produce_id);
    let rating_weight = req.rating_weight.unwrap_or_else(|| match &solve_cfg.objective {
        Objective::RatingCurve { .. } | Objective::RiskAdjusted { curve: Some(_), .. } => 1.0,
        _ => 15.0,
    });

    struct ValidLoadout {
        input_index: usize, // 1-based for Lua
        id: String,
        stat_rating_delta: f64,
        extra_rating_bonus: f64,
        utility_offset: f64,
        projected: exam::ProjectedStats,
    }

    let mut valid_meta: Vec<ValidLoadout> = Vec::new();
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut rejected: Vec<Value> = Vec::new();

    for (idx, loadout) in req.loadouts.iter().enumerate() {
        let label = if loadout.id.is_empty() {
            format!("loadout-{}", idx + 1)
        } else {
            loadout.id.clone()
        };
        if let Err(reason) =
            validate_loadout_conflicts(&master, &base_deck, loadout, req.max_memories)
        {
            rejected.push(json!({
                "index": idx + 1,
                "id": label,
                "reason": reason,
            }));
            continue;
        }
        let mut deck = base_deck.clone();
        let mut guaranteed = Vec::new();
        let mut card_err = None;
        for mc in &loadout.memory_cards {
            match mc.form.clone().card() {
                Ok(cell) => {
                    if mc.phase == "ProduceStart" {
                        deck.push(cell);
                    } else if mc.phase == "EndAuditionMid" && has_midterm {
                        guaranteed.push(cell);
                    }
                }
                Err(e) => {
                    card_err = Some(e);
                    break;
                }
            }
        }
        if let Some(reason) = card_err {
            rejected.push(json!({
                "index": idx + 1,
                "id": label,
                "reason": reason,
            }));
            continue;
        }

        let (exam_override, updated) = match exam::build_loadout_exam_override(
            &master,
            &req.produce_id,
            &req.idol_card_id,
            &req.final_exam,
            base_projected,
            limits,
            [
                loadout.stat_bonus.vocal,
                loadout.stat_bonus.dance,
                loadout.stat_bonus.visual,
            ],
            loadout.stat_bonus.max_stamina,
            &req.drinks,
            &req.items,
            &loadout.items,
            &req.support_cards,
        ) {
            Ok(pair) => pair,
            Err(reason) => {
                rejected.push(json!({
                    "index": idx + 1,
                    "id": label,
                    "reason": reason,
                }));
                continue;
            }
        };

        let base_sum = base_projected.vocal + base_projected.dance + base_projected.visual;
        let updated_sum = updated.vocal + updated.dance + updated.visual;
        let stat_rating_delta = f64::from(updated_sum - base_sum) * rating_coeff;
        let utility_offset = (stat_rating_delta + loadout.extra_rating_bonus) * rating_weight;

        candidates.push(Candidate::with_offset(
            Mutation::Loadout {
                deck,
                guaranteed_cards: guaranteed,
                exam_override: Some(exam_override),
            },
            utility_offset,
        ));
        valid_meta.push(ValidLoadout {
            input_index: idx + 1,
            id: label,
            stat_rating_delta,
            extra_rating_bonus: loadout.extra_rating_bonus,
            utility_offset,
            projected: updated,
        });
    }

    if candidates.is_empty() {
        return Err(PilotError::Solver(format!(
            "all {} memory loadouts rejected by conflict/validation checks",
            req.loadouts.len()
        )));
    }

    let dec_req = DecisionRequest {
        produce_id: req.produce_id,
        exam: base_exam,
        deck: base_deck,
        guaranteed_cards: Vec::new(),
        candidates,
        producer_level: req.producer_level,
        blocked: req.blocked.into_iter().collect(),
        future,
        schedule_weights: Some(schedule_weights),
        reroll: None,
    };

    let solver = SOLVER.as_ref().map_err(|e| PilotError::Solver(e.clone()))?;
    let decision = solver
        .decide(master, dec_req, solve_cfg, start + BUDGET)
        .map_err(PilotError::Solver)?;

    let mut order: Vec<usize> = (0..valid_meta.len()).collect();
    order.sort_by(|&a, &b| {
        let aa = &decision.arms[a];
        let bb = &decision.arms[b];
        bb.utility
            .total_cmp(&aa.utility)
            .then_with(|| bb.raw_mean.total_cmp(&aa.raw_mean))
            .then_with(|| valid_meta[a].input_index.cmp(&valid_meta[b].input_index))
    });

    let rankings: Vec<Value> = order
        .iter()
        .map(|&i| {
            let meta = &valid_meta[i];
            let arm = &decision.arms[i];
            let mut row = arm_score_json(arm);
            row["index"] = json!(meta.input_index);
            row["id"] = json!(meta.id);
            row["examUtility"] = json!(arm.utility - meta.utility_offset);
            row["statRatingDelta"] = json!(meta.stat_rating_delta);
            row["extraRatingBonus"] = json!(meta.extra_rating_bonus);
            row["utilityOffset"] = json!(meta.utility_offset);
            row["projectedStats"] = projected_stats_json(meta.projected);
            row
        })
        .collect();

    let winner = &valid_meta[decision.choice];
    Ok(json!({
        "bestIndex": winner.input_index,
        "bestId": winner.id,
        "rankings": rankings,
        "rejected": rejected,
        "samples": decision.samples,
        "earlyStopped": decision.early_stopped,
        "eliminatedArms": decision.eliminated_arms,
        "elapsedMs": start.elapsed().as_millis(),
    }))
}

#[cfg(test)]
mod tests;
