//! Translate pre-click produce snapshots and offline memory-loadout requests
//! into `engine-deck` v2 decisions. Never ingest a player's action, a previous
//! suggestion, a settled score, or any future game RNG.
mod exam;
mod memory;

pub(crate) use memory::evaluate_memory_loadouts;

use crate::{PilotError, PilotResult};
use engine_core::{arr, b, data, n, refs, s, tail, Cell, Master, OpenDrink, OpenItem, OpenSupportCard, R};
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
const EARLY_MIN_SAMPLES: usize = 48;
const Z_ELIM: f64 = 2.2;
const SEED: u64 = 257761;
const BUDGET: Duration = Duration::from_millis(8700);

// No Master or game session is retained here, only worker threads.
static SOLVER: LazyLock<R<DeckSolver>> = LazyLock::new(|| {
    DeckSolver::new(std::thread::available_parallelism().map_or(1, |n| n.get().min(12)))
});

/// Estimate conditioned future acquisition slots matching `engine-deck`'s `FutureBudget::from_future`.
fn estimated_future_slots(future: &[Day]) -> usize {
    if future.is_empty() {
        return 0;
    }
    let (mut n_lesson, mut n_sp, mut n_event, mut n_shop, mut n_midterm) = (0, 0, 0, 0, 0);
    for &d in future {
        match d {
            Day::Lesson => n_lesson += 1,
            Day::SpLesson => n_sp += 1,
            Day::Event => n_event += 1,
            Day::Shop => n_shop += 1,
            Day::Midterm => n_midterm += 1,
        }
    }
    let acq_raw =
        (n_lesson * 11 + n_sp * 13 + n_midterm * 10 + n_event * 6 + n_shop * 7 + 5) / 10;
    acq_raw.clamp(1, 20)
}

/// Use higher minimum sample floor (`48`) on early high-variance offers (`future_slots >= 8`)
/// so noisy batch-1 draws never mis-eliminate high-mean SR/SSR cards, while keeping `24` late.
fn adaptive_min_samples(future: &[Day]) -> usize {
    if estimated_future_slots(future) >= 8 {
        EARLY_MIN_SAMPLES
    } else {
        MIN_SAMPLES
    }
}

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
        self.into_config_for_future(produce_id, &[])
    }

    fn into_config_for_future(self, produce_id: &str, future: &[Day]) -> SolveConfig {
        let max_samples = self.max_samples.unwrap_or(SAMPLES);
        let min_samples = self
            .min_samples
            .unwrap_or_else(|| adaptive_min_samples(future))
            .min(max_samples);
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
    drink_limit: Option<usize>,
    #[serde(default)]
    is_drink_max: bool,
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
    #[serde(default, deserialize_with = "memory::de_vec_lenient")]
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
        } else if has("|shop") || has("|interval") {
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

/// Only NIA / H.I.F Qualifier (`produce-004/005/007`) auto-remove native
/// starter cards before the final exam (`produce-007` deletes 4/6 via fixed
/// story and replaces the rest). Regular/Pro/Master (`produce-001..003`),
/// Legend (`produce-006`), and H.I.F Main (`produce-008`, which carries over
/// `ISelectionMemory` with no fixed starter-deletion story) retain starters
/// unless explicitly deleted.
fn scenario_strips_starters(produce_id: &str) -> bool {
    matches!(produce_id, "produce-004" | "produce-005" | "produce-007")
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
            .any(|s| s.ends_with("|shop") || s.ends_with("|customize") || s.ends_with("|interval"))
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
    projected_mean_permil: f64,
    base_drinks: Vec<String>,
    drink_full: bool,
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
    let base_drinks: Vec<String> = state
        .drinks
        .iter()
        .filter(|d| !d.id.is_empty())
        .map(|d| d.id.clone())
        .collect();
    let drink_full = state.is_drink_max
        || state
            .drink_limit
            .is_some_and(|lim| lim > 0 && base_drinks.len() >= lim);
    let target_copy = state.deck_context.forecast.final_exam.clone();
    let (exam, schedule_weights, projected_stats) = exam::project(master, &mut state, &future)?;
    let projected_mean_permil = exam::projected_mean_multiplier(&target_copy, projected_stats);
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
        projected_mean_permil,
        base_drinks,
        drink_full,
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

    let solve_cfg = options.into_config_for_future(&prepared.produce_id, &prepared.future);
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
    #[serde(default)]
    cost: Option<i32>,
    #[serde(default)]
    available: Option<bool>,
    #[serde(default)]
    locked: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomizeMutationRequest {
    state: State,
    #[serde(default)]
    card_number: Option<u32>,
    #[serde(default, deserialize_with = "memory::de_vec_lenient")]
    card_numbers: Vec<u32>,
    #[serde(default)]
    card: Option<Form>,
    #[serde(default)]
    customize_options: Vec<CustomizeOptionInput>,
    #[serde(default)]
    allow_skip: bool,
    #[serde(default)]
    available_pp: Option<i32>,
    #[serde(default)]
    pp_penalty_per_point: Option<f64>,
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
    #[serde(default)]
    can_buy: Option<bool>,
    #[serde(default)]
    is_exclude: bool,
    #[serde(default)]
    remain_count: Option<i32>,
    #[serde(default)]
    rarity: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShopSnapshot {
    #[serde(default)]
    produce_point: i32,
    #[serde(default)]
    shop_kind: String,
    #[serde(default)]
    refresh_enabled: bool,
    #[serde(default)]
    refresh_ready: Option<bool>,
    #[serde(default)]
    refresh_uses_produce_point: bool,
    #[serde(default)]
    refresh_price: i32,
    #[serde(default)]
    refresh_remain_count: Option<i32>,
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
    refresh_count: usize,
    #[serde(default)]
    max_shop_refreshes: Option<usize>,
    #[serde(default)]
    options: SolveOptions,
}

const DEFAULT_MAX_SHOP_REFRESHES: usize = 4;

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

    let mut solve_cfg = req
        .options
        .into_config_for_future(&prepared.produce_id, &prepared.future);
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

const INTERVAL_CUSTOMIZE_MIN_COST_PP: i32 = 40;

fn customize_recipe_cost(master: &Master, card_id: &str, up: i32, opt_idx: usize) -> i32 {
    let paths = refs(&master.card(card_id, up)["produceCardCustomizeIds"], "id");
    let Some(recipe_id) = paths.get(opt_idx) else {
        return 0;
    };
    let row = master.row("ProduceCardCustomize", recipe_id);
    if row.is_null() {
        return 0;
    }
    n(&row["producePoint"]).max(0)
}

fn enumerate_master_customize_options(
    master: &Master,
    deck_index: usize,
    held: &Held,
) -> Vec<(usize, i32, Mutation)> {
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
        let recipe_pp = customize_recipe_cost(master, id, up, opt_idx);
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
        out.push((opt_idx, recipe_pp, mutation));
    }
    out
}

fn customize_pp_penalty(
    objective: &Objective,
    future_spend_days: usize,
    allow_skip: bool,
    explicit_pp_penalty: Option<f64>,
    projected_mean_permil: f64,
) -> f64 {
    if let Some(p) = explicit_pp_penalty {
        return p.max(0.0);
    }
    if !allow_skip {
        return 0.0;
    }
    let base = default_pp_penalty(objective, projected_mean_permil);
    if future_spend_days == 0 {
        // Inside an optional Interval customize overlay, leftover PP can still
        // buy drinks, cards, stamina, or PP refreshes; price recipe PP cleanly
        // so weak 70-PP Block customizes lose to Skip.
        base * 0.6
    } else {
        base
    }
}

fn run_customize_mutation(
    master: Arc<Master>,
    req_val: Value,
    start: Instant,
) -> PilotResult<Value> {
    let req: CustomizeMutationRequest = serde_json::from_value(req_val)
        .map_err(|e| PilotError::Solver(format!("invalid customize mutation request: {e}")))?;
    let prepared = prepare_state(&master, req.state).map_err(PilotError::Solver)?;
    let solve_cfg = req
        .options
        .into_config_for_future(&prepared.produce_id, &prepared.future);
    let pp_weight = customize_pp_penalty(
        &solve_cfg.objective,
        prepared.future_spend_days,
        req.allow_skip,
        req.pp_penalty_per_point,
        prepared.projected_mean_permil,
    );

    struct CustomizeArm {
        card_number: u32,
        card_id: String,
        upgrade_count: u32,
        customize_index: usize,
        cost: i32,
        mutation: Mutation,
    }

    let mut arms: Vec<CustomizeArm> = Vec::new();
    let multi_card_mode = req.card_number.is_none() && req.card.is_none();

    if !multi_card_mode {
        let deck_index = if let Some(num) = req.card_number {
            prepared
                .deck_meta
                .iter()
                .position(|c| c.number == num)
                .ok_or_else(|| {
                    PilotError::Solver(format!("card number {num} not found in deck"))
                })?
        } else if let Some(form) = &req.card {
            prepared
                .deck_meta
                .iter()
                .position(|c| {
                    c.form.id == form.id
                        && c.form.upgrade_count == form.upgrade_count
                        && c.form.customize_count == form.customize_count
                })
                .ok_or_else(|| {
                    PilotError::Solver("target customize card not found in deck".into())
                })?
        } else {
            unreachable!()
        };

        let held = &prepared.deck_meta[deck_index];
        if !req.customize_options.is_empty() {
            for opt in req.customize_options {
                if opt.locked == Some(true) || opt.available == Some(false) {
                    continue;
                }
                let opt_path = opt.customize_path.unwrap_or(opt.index as u32) as usize;
                let cost = opt
                    .cost
                    .unwrap_or_else(|| {
                        customize_recipe_cost(
                            &master,
                            &held.form.id,
                            held.form.upgrade_count as i32,
                            opt_path,
                        )
                    })
                    .max(0);
                if req.available_pp.is_some_and(|pp| cost > pp) {
                    continue;
                }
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
                        customize_path: Some(opt_path as u32),
                        customize_grow_effect_ids: Vec::new(),
                    }
                };
                arms.push(CustomizeArm {
                    card_number: held.number,
                    card_id: held.form.id.clone(),
                    upgrade_count: held.form.upgrade_count,
                    customize_index: opt.index,
                    cost,
                    mutation: m,
                });
            }
        } else {
            for (opt_idx, cost, m) in enumerate_master_customize_options(&master, deck_index, held) {
                if req.available_pp.is_some_and(|pp| cost > pp) {
                    continue;
                }
                arms.push(CustomizeArm {
                    card_number: held.number,
                    card_id: held.form.id.clone(),
                    upgrade_count: held.form.upgrade_count,
                    customize_index: opt_idx,
                    cost,
                    mutation: m,
                });
            }
        }

        if arms.is_empty() {
            if req.allow_skip {
                return Ok(json!({
                    "kind": "customize",
                    "action": "skip",
                    "customizeIndex": -1,
                    "cardNumber": 0,
                    "cardId": "",
                    "upgradeCount": 0,
                    "ppPenaltyPerPoint": pp_weight,
                    "rankings": [],
                    "skip": Value::Null,
                    "samples": 0,
                    "earlyStopped": false,
                    "eliminatedArms": 0,
                    "elapsedMs": start.elapsed().as_millis(),
                }));
            }
            return Err(PilotError::Solver(format!(
                "no legal customize recipes for {}#{}",
                held.form.id, held.form.upgrade_count
            )));
        }
    } else {
        // Multi-card `select_card` ranking across all affordable customizable cards + recipes.
        let allowed_numbers: Option<HashSet<u32>> = if req.card_numbers.is_empty() {
            None
        } else {
            Some(req.card_numbers.iter().copied().collect())
        };
        let mut seen_forms: HashSet<(String, u32, u32, Vec<String>)> = HashSet::new();
        let mut card_targets: Vec<(u8, u32, usize, &Held)> = Vec::new();
        for (di, c) in prepared.deck_meta.iter().enumerate() {
            if let Some(ref allowed) = allowed_numbers {
                if !allowed.contains(&c.number) {
                    continue;
                }
            }
            let row = master.card(&c.form.id, c.form.upgrade_count as i32);
            if tail(s(&row["category"])) == "Trouble" {
                continue;
            }
            let eq_key = (
                c.form.id.clone(),
                c.form.upgrade_count,
                c.form.customize_count,
                c.form.customize_grow_effect_ids.clone(),
            );
            if !seen_forms.insert(eq_key) {
                continue;
            }
            let rank = card_rarity_rank(&master, &c.form.id, c.form.upgrade_count);
            card_targets.push((rank, c.form.upgrade_count, di, c));
        }
        // Highest rarity and upgraded cards first when truncating to 64-arm solver cap.
        card_targets.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.3.number.cmp(&b.3.number))
        });
        let max_arms = if req.allow_skip { 62 } else { 63 };
        'outer: for (_, _, di, held) in card_targets {
            for (opt_idx, cost, m) in enumerate_master_customize_options(&master, di, held) {
                if req.available_pp.is_some_and(|pp| cost > pp) {
                    continue;
                }
                arms.push(CustomizeArm {
                    card_number: held.number,
                    card_id: held.form.id.clone(),
                    upgrade_count: held.form.upgrade_count,
                    customize_index: opt_idx,
                    cost,
                    mutation: m,
                });
                if arms.len() >= max_arms {
                    break 'outer;
                }
            }
        }
        if arms.is_empty() {
            if req.allow_skip {
                return Ok(json!({
                    "kind": "customize",
                    "action": "skip",
                    "customizeIndex": -1,
                    "cardNumber": 0,
                    "cardId": "",
                    "upgradeCount": 0,
                    "ppPenaltyPerPoint": pp_weight,
                    "rankings": [],
                    "skip": Value::Null,
                    "samples": 0,
                    "earlyStopped": false,
                    "eliminatedArms": 0,
                    "elapsedMs": start.elapsed().as_millis(),
                }));
            }
            return Err(PilotError::Solver(
                "no legal customize cards or recipes in deck".into(),
            ));
        }
    }

    let mut candidates: Vec<Candidate> = arms
        .iter()
        .map(|a| {
            let offset = -(f64::from(a.cost.max(0)) * pp_weight);
            Candidate::with_offset(a.mutation.clone(), offset)
        })
        .collect();
    let skip_arm_idx = if req.allow_skip {
        let idx = candidates.len();
        candidates.push(Candidate::new(Mutation::Skip));
        Some(idx)
    } else {
        None
    };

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
    let mut order: Vec<usize> = (0..arms.len()).collect();
    order.sort_by(|&a, &b| {
        let aa = &decision.arms[a];
        let bb = &decision.arms[b];
        bb.utility
            .total_cmp(&aa.utility)
            .then_with(|| bb.raw_mean.total_cmp(&aa.raw_mean))
            .then_with(|| arms[a].card_number.cmp(&arms[b].card_number))
            .then_with(|| arms[a].customize_index.cmp(&arms[b].customize_index))
    });

    let rankings: Vec<Value> = order
        .iter()
        .map(|&idx| {
            let arm = &arms[idx];
            let mut row = arm_score_json(&decision.arms[idx]);
            row["cardNumber"] = json!(arm.card_number);
            row["cardId"] = json!(arm.card_id);
            row["upgradeCount"] = json!(arm.upgrade_count);
            row["customizeIndex"] = json!(arm.customize_index);
            row["cost"] = json!(arm.cost);
            row
        })
        .collect();

    let best = &arms[order[0]];
    Ok(json!({
        "kind": "customize",
        "action": if skip_won { "skip" } else { "customize" },
        "customizeIndex": if skip_won { -1 } else { best.customize_index as i64 },
        "cardNumber": if skip_won { 0 } else { best.card_number },
        "cardId": if skip_won { "" } else { best.card_id.as_str() },
        "upgradeCount": if skip_won { 0 } else { best.upgrade_count },
        "ppPenaltyPerPoint": pp_weight,
        "rankings": rankings,
        "skip": skip_arm_idx.map(|i| arm_score_json(&decision.arms[i])),
        "samples": decision.samples,
        "earlyStopped": decision.early_stopped,
        "eliminatedArms": decision.eliminated_arms,
        "elapsedMs": start.elapsed().as_millis(),
    }))
}

/// Calibrate per-PP opportunity cost in objective units.
/// Rating-curve objectives use rating points directly (`0.15`/PP);
/// raw-score objectives (`TrimmedMean` / `RawMean`) scale gently with the
/// projected score-curve multiplier so Day-1 S-tier 70 PP cards are never rejected.
fn default_pp_penalty(objective: &Objective, projected_mean_permil: f64) -> f64 {
    match objective {
        Objective::RatingCurve { .. } => 0.15,
        Objective::RiskAdjusted { curve: Some(_), .. } => 0.15,
        _ => {
            if projected_mean_permil > 0.0 {
                (projected_mean_permil / 1000.0 * 0.9).clamp(1.5, 6.5)
            } else {
                3.0
            }
        }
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
    projected_mean_permil: f64,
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
        let base = default_pp_penalty(objective, projected_mean_permil);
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

fn is_blocked_drink_rarity(rarity: &str) -> bool {
    let r = tail(rarity);
    r.eq_ignore_ascii_case("R") || r.eq_ignore_ascii_case("N")
}

fn is_blocked_shop_drink(master: &Master, item: &ShopItem) -> bool {
    if !item.resource_type.contains("Drink") || item.resource_type.contains("ProduceCard") {
        return false;
    }
    let master_rarity = s(&master.row("ProduceDrink", &item.resource_id)["rarity"]);
    let rarity = if !master_rarity.is_empty() {
        master_rarity
    } else {
        item.rarity.as_str()
    };
    is_blocked_drink_rarity(rarity)
}

/// Evaluate whether a PP-paid shop refresh (e.g. H.I.F Main `ScheduleInterval`)
/// is affordable, within safety caps, and positive-EV after evaluating the current shelf.
fn evaluate_shop_refresh(
    shop: &ShopSnapshot,
    effective_reserve: i32,
    future_spend_days: usize,
    refresh_count: usize,
    max_refreshes: usize,
    shelf_has_positive_buy: bool,
) -> Value {
    let uses_pp = shop.refresh_uses_produce_point || shop.refresh_price > 0;
    let refresh_price = shop.refresh_price.max(0);
    let pp_after = shop.produce_point.saturating_sub(refresh_price);
    let min_target_price = shop
        .items
        .iter()
        .filter(|it| {
            let is_blocked_drink = it.resource_type.contains("Drink")
                && !it.resource_type.contains("ProduceCard")
                && is_blocked_drink_rarity(&it.rarity);
            it.price > 0
                && !it.is_exclude
                && !is_blocked_drink
                && (it.resource_type.contains("ProduceCard")
                    || it.resource_type.contains("Drink")
                    || it.resource_type.contains("Upgrade")
                    || it.resource_type.contains("Delete")
                    || it.resource_type.contains("Change"))
        })
        .map(|it| it.price)
        .min()
        .map(|p| p.clamp(40, 100))
        .unwrap_or(60);

    let (recommend, reason) = if !shop.refresh_enabled || shop.refresh_ready == Some(false) {
        (false, "refresh_disabled")
    } else if !uses_pp || refresh_price <= 0 {
        (false, "not_pp_refresh")
    } else if shop.refresh_remain_count == Some(0) {
        (false, "no_refresh_remaining")
    } else if refresh_count >= max_refreshes {
        (false, "max_refreshes_reached")
    } else if shelf_has_positive_buy {
        (false, "buy_current_shelf_first")
    } else if shop.produce_point < refresh_price
        || pp_after < effective_reserve.saturating_add(min_target_price)
    {
        (false, "insufficient_pp_after_refresh")
    } else if future_spend_days == 0 {
        // Pre-final / last shop before AuditionFinal: leftover PP has zero value,
        // so refreshing whenever we can still afford an impactful item is positive-EV.
        (true, "pre_final_leftover_pp")
    } else if refresh_count == 0
        && refresh_price <= 50
        && pp_after >= effective_reserve.saturating_add(180)
    {
        (true, "abundant_pp_cheap_refresh")
    } else {
        (false, "conserve_pp_for_future_shops")
    };

    json!({
        "recommend": recommend,
        "reason": reason,
        "shopKind": shop.shop_kind,
        "usesProducePoint": uses_pp,
        "refreshPrice": refresh_price,
        "ppAfterRefresh": pp_after,
        "effectiveReservePP": effective_reserve,
        "minAffordableTargetPrice": min_target_price,
        "futureSpendDays": future_spend_days,
        "refreshCount": refresh_count,
        "maxRefreshes": max_refreshes,
    })
}

fn run_shop_mutation(master: Arc<Master>, req_val: Value, start: Instant) -> PilotResult<Value> {
    let req: ShopMutationRequest = serde_json::from_value(req_val)
        .map_err(|e| PilotError::Solver(format!("invalid shop mutation request: {e}")))?;
    let prepared = prepare_state(&master, req.state).map_err(PilotError::Solver)?;
    let solve_cfg = req
        .options
        .into_config_for_future(&prepared.produce_id, &prepared.future);
    let (effective_reserve, pp_weight) = dynamic_shop_economics(
        &solve_cfg.objective,
        req.shop.produce_point,
        req.reserve_pp,
        prepared.future_spend_days,
        req.pp_penalty_per_point,
        prepared.projected_mean_permil,
    );
    let budget = req.shop.produce_point - effective_reserve;
    let max_refreshes = req.max_shop_refreshes.unwrap_or(DEFAULT_MAX_SHOP_REFRESHES);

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
        target_card_number: Option<u32>,
        customize_index: Option<usize>,
        candidate: Candidate,
    }

    let mut shop_cands: Vec<ShopCand> = Vec::new();
    for item in &req.shop.items {
        if item.purchased
            || item.locked
            || item.is_exclude
            || item.can_buy == Some(false)
            || item.remain_count == Some(0)
            || item.price < 0
            || (item.price > 0 && item.price > budget)
        {
            continue;
        }
        let offset = -(f64::from(item.price) * pp_weight);
        let rt = item.resource_type.as_str();
        if rt.contains("ProduceCard")
            && !rt.contains("Upgrade")
            && !rt.contains("Delete")
            && !rt.contains("Change")
            && !rt.contains("Customize")
        {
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
                target_card_number: None,
                customize_index: None,
                candidate: Candidate::with_offset(Mutation::Add { card }, offset),
            });
        } else if rt.contains("Drink") {
            if item.resource_id.is_empty()
                || master.row("ProduceDrink", &item.resource_id).is_null()
            {
                continue;
            }
            if is_blocked_shop_drink(&master, item) {
                continue;
            }
            if !prepared.drink_full {
                let mut next_drinks = prepared.base_drinks.clone();
                next_drinks.push(item.resource_id.clone());
                shop_cands.push(ShopCand {
                    shop_index: item.index,
                    resource_type: item.resource_type.clone(),
                    resource_id: item.resource_id.clone(),
                    upgrade_count: 0,
                    price: item.price,
                    target_deck_index: None,
                    target_card_number: None,
                    customize_index: None,
                    candidate: Candidate::with_offset(
                        Mutation::Loadout {
                            deck: prepared.deck.clone(),
                            guaranteed_cards: prepared.guaranteed_cards.clone(),
                            exam_override: Some(data!({ "drinks": next_drinks })),
                        },
                        offset,
                    ),
                });
            } else {
                // Drinks full: evaluate replacing each distinct held drink so the
                // solver prices exact replacement EV on the same PP scale as cards.
                let mut seen_replaced: HashSet<&str> = HashSet::new();
                for (slot_idx, held_id) in prepared.base_drinks.iter().enumerate() {
                    if held_id == &item.resource_id || !seen_replaced.insert(held_id.as_str()) {
                        continue;
                    }
                    let mut next_drinks = prepared.base_drinks.clone();
                    next_drinks[slot_idx] = item.resource_id.clone();
                    shop_cands.push(ShopCand {
                        shop_index: item.index,
                        resource_type: item.resource_type.clone(),
                        resource_id: item.resource_id.clone(),
                        upgrade_count: 0,
                        price: item.price,
                        target_deck_index: None,
                        target_card_number: None,
                        customize_index: None,
                        candidate: Candidate::with_offset(
                            Mutation::Loadout {
                                deck: prepared.deck.clone(),
                                guaranteed_cards: prepared.guaranteed_cards.clone(),
                                exam_override: Some(data!({ "drinks": next_drinks })),
                            },
                            offset,
                        ),
                    });
                    if seen_replaced.len() >= 4 {
                        break;
                    }
                }
            }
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
                    target_card_number: Some(c.number),
                    customize_index: None,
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
                        // Auto-pruned starters on NIA/HIF-Qual have zero delete value at final exam.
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
                    target_card_number: Some(c.number),
                    customize_index: None,
                    candidate: Candidate::with_offset(Mutation::Delete { deck_index: di }, offset),
                });
            }
        } else if req.include_services && rt.contains("Change") {
            // Prioritize up to 6 distinct weakest/low-rarity cards for CardChange (Interval shop).
            let mut seen = HashSet::new();
            let mut targets: Vec<(u8, u32, usize, &Held)> = Vec::new();
            for (di, c) in prepared.deck_meta.iter().enumerate() {
                if seen.insert((c.form.id.as_str(), c.form.upgrade_count)) {
                    let row = master.card(&c.form.id, c.form.upgrade_count as i32);
                    if tail(s(&row["category"])) == "Trouble" {
                        continue;
                    }
                    let prio = card_rarity_rank(&master, &c.form.id, c.form.upgrade_count);
                    targets.push((prio, c.form.upgrade_count, di, c));
                }
            }
            targets.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
            for (_, _, di, c) in targets.into_iter().take(6) {
                shop_cands.push(ShopCand {
                    shop_index: item.index,
                    resource_type: item.resource_type.clone(),
                    resource_id: c.form.id.clone(),
                    upgrade_count: c.form.upgrade_count,
                    price: item.price,
                    target_deck_index: Some(di),
                    target_card_number: Some(c.number),
                    customize_index: None,
                    candidate: Candidate::with_offset(
                        Mutation::Replace {
                            deck_index: di,
                            replacement: None,
                        },
                        offset,
                    ),
                });
            }
        } else if req.include_services && rt.contains("Customize") {
            // Evaluate top customizable cards using real per-recipe PP costs from
            // ProduceCardCustomize (Interval #9 has 0-PP entry, but recipes cost 40-70+ PP!).
            let is_interval_entry = item.price == 0;
            if is_interval_entry && budget < INTERVAL_CUSTOMIZE_MIN_COST_PP {
                continue;
            }
            let cust_pp_weight = if is_interval_entry {
                pp_weight.max(
                    default_pp_penalty(&solve_cfg.objective, prepared.projected_mean_permil) * 0.6,
                )
            } else {
                pp_weight
            };
            let mut seen = HashSet::new();
            let mut targets: Vec<(u8, u32, usize, &Held)> = Vec::new();
            for (di, c) in prepared.deck_meta.iter().enumerate() {
                let row = master.card(&c.form.id, c.form.upgrade_count as i32);
                if tail(s(&row["category"])) == "Trouble" {
                    continue;
                }
                let key = (
                    c.form.id.as_str(),
                    c.form.upgrade_count,
                    c.form.customize_count,
                );
                if seen.insert(key) {
                    let rank = card_rarity_rank(&master, &c.form.id, c.form.upgrade_count);
                    targets.push((rank, c.form.upgrade_count, di, c));
                }
            }
            targets.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            let mut added_cust = 0usize;
            for (_, _, di, c) in targets {
                for (opt_idx, recipe_cost, m) in enumerate_master_customize_options(&master, di, c) {
                    let effective_price = if is_interval_entry {
                        if recipe_cost > 0 {
                            recipe_cost
                        } else {
                            INTERVAL_CUSTOMIZE_MIN_COST_PP
                        }
                    } else {
                        item.price.saturating_add(recipe_cost)
                    };
                    if effective_price > budget {
                        continue;
                    }
                    let cust_offset = -(f64::from(effective_price) * cust_pp_weight);
                    shop_cands.push(ShopCand {
                        shop_index: item.index,
                        resource_type: item.resource_type.clone(),
                        resource_id: c.form.id.clone(),
                        upgrade_count: c.form.upgrade_count,
                        price: effective_price,
                        target_deck_index: Some(di),
                        target_card_number: Some(c.number),
                        customize_index: Some(opt_idx),
                        candidate: Candidate::with_offset(m, cust_offset),
                    });
                    added_cust += 1;
                    if added_cust >= 12 {
                        break;
                    }
                }
                if added_cust >= 12 {
                    break;
                }
            }
        }
    }

    if shop_cands.is_empty() {
        let shop_refresh = evaluate_shop_refresh(
            &req.shop,
            effective_reserve,
            prepared.future_spend_days,
            req.refresh_count,
            max_refreshes,
            false,
        );
        return Ok(json!({
            "kind": "shop",
            "action": "skip",
            "index": Value::Null,
            "resourceType": "",
            "resourceId": "",
            "upgradeCount": 0,
            "price": 0,
            "drinksEvaluated": true,
            "effectiveReservePP": effective_reserve,
            "ppPenaltyPerPoint": pp_weight,
            "futureSpendDays": prepared.future_spend_days,
            "shopRefresh": shop_refresh,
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
    let shop_refresh = evaluate_shop_refresh(
        &req.shop,
        effective_reserve,
        prepared.future_spend_days,
        req.refresh_count,
        max_refreshes,
        !skip_won,
    );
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
    // slots (CardUpgrade / CardDelete / CardCustomize) and full-rack drinks
    // appear once with their best target.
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
            row["targetCardNumber"] = json!(sc.target_card_number);
            row["customizeIndex"] = json!(sc.customize_index);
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
            "targetCardNumber": Value::Null,
            "customizeIndex": Value::Null,
            "drinksEvaluated": true,
            "effectiveReservePP": effective_reserve,
            "ppPenaltyPerPoint": pp_weight,
            "futureSpendDays": prepared.future_spend_days,
            "shopRefresh": shop_refresh,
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
            "targetCardNumber": chosen.target_card_number,
            "customizeIndex": chosen.customize_index,
            "drinksEvaluated": true,
            "effectiveReservePP": effective_reserve,
            "ppPenaltyPerPoint": pp_weight,
            "futureSpendDays": prepared.future_spend_days,
            "shopRefresh": shop_refresh,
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

#[cfg(test)]
mod tests;
