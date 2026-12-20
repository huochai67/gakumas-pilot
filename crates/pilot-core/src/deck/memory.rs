//! Two-stage memory loadout pre-screener and paired-CRN `engine-deck` evaluator.
//!
//! Stage 1 filters owned, non-rental, selectable memories and scores each purely
//! from Master metadata + projected final stats/growth-rates + exam score curve
//! (zero hardcoded memory or skill-card IDs), builds a diverse candidate pool,
//! and constructs up to `max_loadouts` (default 20, max 64) conflict-free K-memory
//! loadouts while ALWAYS preserving the baseline (equipped / game-recommended)
//! loadout so the solver never underperforms the built-in recommendation.
//!
//! Stage 2 runs a single paired-CRN `engine-deck` v2 solve with early stopping
//! over all finalist loadouts, incorporating each loadout's flat stat bonuses,
//! growth-rate bonuses, max-stamina bonus, carried P-items, and ProduceStart /
//! EndAuditionMid skill cards.

use super::{arm_score_json, exam, projected_stats_json, Form, SolveOptions, SOLVER};
use crate::{PilotError, PilotResult};
use engine_core::{b, s, tail, Cell, Master, OpenDrink, OpenItem, OpenSupportCard};
use engine_deck::{Candidate, Day, DecisionRequest, Mutation, Objective, SolveConfig};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

const MEMORY_MAX_SAMPLES: usize = 72;
const MEMORY_MIN_SAMPLES: usize = 16;
const MEMORY_Z_ELIM: f64 = 2.0;
const MEMORY_BUDGET: Duration = Duration::from_millis(6500);
const DEFAULT_POOL_SIZE: usize = 14;
const DEFAULT_MAX_LOADOUTS: usize = 20;
const MAX_ENUMERATED_COMBINATIONS: usize = 6000;

/// Leniently deserialize a JSON array, treating `null` or an empty JSON object
/// `{}` (produced by Lua empty tables) as an empty `Vec`.
pub(super) fn de_vec_lenient<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned,
{
    let val = Value::deserialize(deserializer)?;
    match val {
        Value::Null => Ok(Vec::new()),
        Value::Object(ref map) if map.is_empty() => Ok(Vec::new()),
        Value::Array(arr) => arr
            .into_iter()
            .map(|v| serde_json::from_value(v).map_err(serde::de::Error::custom))
            .collect(),
        other => Err(serde::de::Error::custom(format!(
            "expected sequence or empty object, got {other}"
        ))),
    }
}

fn de_string_or_null<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

fn de_opt_future_lenient<'de, D>(deserializer: D) -> Result<Option<Vec<Day>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = Value::deserialize(deserializer)?;
    match val {
        Value::Null => Ok(None),
        Value::Object(ref map) if map.is_empty() => Ok(None),
        Value::Array(arr) if arr.is_empty() => Ok(None),
        Value::Array(arr) => arr
            .into_iter()
            .map(|v| serde_json::from_value(v).map_err(serde::de::Error::custom))
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        other => Err(serde::de::Error::custom(format!(
            "expected future day sequence or empty object, got {other}"
        ))),
    }
}

fn default_true() -> bool {
    true
}

fn default_pre_exam_recovery() -> i32 {
    500
}

fn default_produce_start() -> String {
    "ProduceStart".into()
}

fn default_producer_level() -> u32 {
    60
}

fn default_max_memories() -> usize {
    4
}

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
    #[serde(default)]
    produce_point: i32,
}

impl StatBlock {
    fn add_assign(&mut self, other: &StatBlock) {
        self.vocal = self.vocal.saturating_add(other.vocal);
        self.dance = self.dance.saturating_add(other.dance);
        self.visual = self.visual.saturating_add(other.visual);
        self.max_stamina = self.max_stamina.saturating_add(other.max_stamina);
        self.vocal_growth_rate_permil = self
            .vocal_growth_rate_permil
            .saturating_add(other.vocal_growth_rate_permil);
        self.dance_growth_rate_permil = self
            .dance_growth_rate_permil
            .saturating_add(other.dance_growth_rate_permil);
        self.visual_growth_rate_permil = self
            .visual_growth_rate_permil
            .saturating_add(other.visual_growth_rate_permil);
        self.produce_point = self.produce_point.saturating_add(other.produce_point);
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryCardSpec {
    #[serde(default = "default_produce_start")]
    phase: String,
    #[serde(default = "default_true")]
    valid: bool,
    #[serde(flatten)]
    form: Form,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryCandidateInput {
    memory_id: String,
    #[serde(default)]
    is_rental: bool,
    #[serde(default = "default_true")]
    selectable: bool,
    #[serde(default)]
    is_selection_memory: bool,
    #[serde(default)]
    star: i32,
    #[serde(default, deserialize_with = "de_string_or_null")]
    conflict_key: String,
    #[serde(default)]
    stat_bonus: StatBlock,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    produce_cards: Vec<MemoryCardSpec>,
    #[serde(default)]
    produce_card: Option<MemoryCardSpec>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    items: Vec<OpenItem>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    exam_status_enchant_ids: Vec<String>,
    #[serde(default)]
    extra_rating_bonus: f64,
}

impl MemoryCandidateInput {
    fn all_cards(&self) -> Vec<MemoryCardSpec> {
        let mut cards: Vec<MemoryCardSpec> = self
            .produce_cards
            .iter()
            .filter(|c| c.valid)
            .cloned()
            .collect();
        if let Some(ref single) = self.produce_card {
            if single.valid {
                cards.push(single.clone());
            }
        }
        cards
    }

    /// Extra rating points beyond stat delta (including H.I.F Main's 7.5 rating/star).
    fn effective_extra_rating(&self, produce_id: &str) -> f64 {
        let star_bonus = if produce_id == "produce-008" && self.star > 0 {
            f64::from(self.star) * 7.5
        } else {
            0.0
        };
        self.extra_rating_bonus + star_bonus
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryLoadoutInput {
    #[serde(default)]
    id: String,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    memory_ids: Vec<String>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    conflict_keys: Vec<String>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    memory_cards: Vec<MemoryCardSpec>,
    #[serde(default)]
    stat_bonus: StatBlock,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    items: Vec<OpenItem>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    exam_status_enchant_ids: Vec<String>,
    #[serde(default)]
    extra_rating_bonus: f64,
    #[serde(default)]
    is_baseline: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryEvaluationRequest {
    produce_id: String,
    idol_card_id: String,
    #[serde(default = "default_producer_level")]
    producer_level: u32,
    #[serde(default, alias = "idolStats")]
    base_stats: StatBlock,
    final_exam: exam::Target,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    base_deck: Vec<Form>,
    #[serde(default, alias = "baseItems", deserialize_with = "de_vec_lenient")]
    items: Vec<OpenItem>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    support_cards: Vec<OpenSupportCard>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    drinks: Vec<OpenDrink>,
    #[serde(default, deserialize_with = "de_opt_future_lenient")]
    future: Option<Vec<Day>>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    blocked: Vec<String>,
    #[serde(default = "default_max_memories")]
    max_memories: usize,
    #[serde(default)]
    is_selection_memory: bool,
    #[serde(default)]
    rating_weight: Option<f64>,
    #[serde(default)]
    pool_size: Option<usize>,
    #[serde(default)]
    max_loadouts: Option<usize>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    baseline_memory_ids: Vec<String>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    recommended_memory_ids: Vec<String>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    equipped_memory_ids: Vec<String>,
    #[serde(default)]
    options: SolveOptions,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    loadouts: Vec<MemoryLoadoutInput>,
    #[serde(default, deserialize_with = "de_vec_lenient")]
    memories: Vec<MemoryCandidateInput>,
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
        "produce-008" => vec![Day::Shop, Day::Midterm, Day::Shop],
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

fn memory_solve_config(options: SolveOptions, produce_id: &str) -> SolveConfig {
    let max_samples = options.max_samples.unwrap_or(MEMORY_MAX_SAMPLES);
    let min_samples = options
        .min_samples
        .unwrap_or(MEMORY_MIN_SAMPLES)
        .min(max_samples);
    SolveOptions {
        max_samples: Some(max_samples),
        min_samples: Some(min_samples),
        z_elim: Some(options.z_elim.unwrap_or(MEMORY_Z_ELIM)),
        ..options
    }
    .into_config(produce_id)
}

fn axis_weighted_multiplier(target: &exam::Target, stats: exam::ProjectedStats) -> f64 {
    let w_vo = f64::from(target.vocal.max(1));
    let w_da = f64::from(target.dance.max(1));
    let w_vi = f64::from(target.visual.max(1));
    let m_vo = f64::from(target.multiplier(stats.vocal, |p| p.vocal));
    let m_da = f64::from(target.multiplier(stats.dance, |p| p.dance));
    let m_vi = f64::from(target.multiplier(stats.visual, |p| p.visual));
    (w_vo * m_vo + w_da * m_da + w_vi * m_vi) / (w_vo + w_da + w_vi)
}

fn project_with_bonus(
    produce_id: &str,
    base_stats: &StatBlock,
    base_stamina: i32,
    base_max_stamina: i32,
    target: &exam::Target,
    future: &[Day],
    bonus: &StatBlock,
) -> exam::ProjectedStats {
    let limits = [
        base_stats.vocal_limit,
        base_stats.dance_limit,
        base_stats.visual_limit,
    ];
    let curve_max = target.max_curve_parameter();
    let clamp = |base: i32, delta: i32, lim: i32| {
        let cap = if lim > 0 {
            lim
        } else if curve_max > 0 {
            curve_max
        } else {
            i32::MAX
        };
        base.saturating_add(delta).max(base).min(cap.max(base))
    };
    let start_stats = [
        clamp(base_stats.vocal, bonus.vocal, limits[0]),
        clamp(base_stats.dance, bonus.dance, limits[1]),
        clamp(base_stats.visual, bonus.visual, limits[2]),
    ];
    let start_growth = [
        base_stats
            .vocal_growth_rate_permil
            .saturating_add(bonus.vocal_growth_rate_permil),
        base_stats
            .dance_growth_rate_permil
            .saturating_add(bonus.dance_growth_rate_permil),
        base_stats
            .visual_growth_rate_permil
            .saturating_add(bonus.visual_growth_rate_permil),
    ];
    let start_max_stamina = base_max_stamina.saturating_add(bonus.max_stamina).max(1);
    let start_stamina = base_stamina
        .saturating_add(bonus.max_stamina)
        .clamp(1, start_max_stamina);
    exam::project_final_stats(
        produce_id,
        start_stats,
        start_growth,
        limits,
        start_stamina,
        start_max_stamina,
        base_stats.before_audition_refresh_recovery_permil,
        target,
        future,
    )
}

fn score_stat_block(
    produce_id: &str,
    base_stats: &StatBlock,
    base_stamina: i32,
    base_max_stamina: i32,
    base_projected: exam::ProjectedStats,
    target: &exam::Target,
    future: &[Day],
    rating_coeff: f64,
    bonus: &StatBlock,
    extra_rating_bonus: f64,
) -> f64 {
    let with_bonus = project_with_bonus(
        produce_id,
        base_stats,
        base_stamina,
        base_max_stamina,
        target,
        future,
        bonus,
    );
    let base_sum = base_projected.vocal + base_projected.dance + base_projected.visual;
    let bonus_sum = with_bonus.vocal + with_bonus.dance + with_bonus.visual;
    let stat_rating_delta = f64::from(bonus_sum - base_sum) * rating_coeff;
    let mult_delta =
        (axis_weighted_multiplier(target, with_bonus) - axis_weighted_multiplier(target, base_projected))
            * 0.25;
    let stamina_bonus = f64::from(bonus.max_stamina) * 18.0;
    let pp_bonus = f64::from(bonus.produce_point.max(0)) * 0.10;
    stat_rating_delta + mult_delta + stamina_bonus + pp_bonus + extra_rating_bonus
}

fn score_memory_cards_and_items(
    master: &Master,
    idol_plan: &str,
    has_midterm: bool,
    cards: &[MemoryCardSpec],
    items: &[OpenItem],
    enchant_ids: &[String],
) -> f64 {
    let mut score = 0.0;
    for mc in cards {
        if !mc.valid || (mc.phase == "EndAuditionMid" && !has_midterm) {
            continue;
        }
        let row = master.card(&mc.form.id, mc.form.upgrade_count as i32);
        if row.is_null() {
            continue;
        }
        if tail(s(&row["category"])) == "Trouble" {
            score -= 200.0;
            continue;
        }
        let rarity_val = match tail(s(&row["rarity"])) {
            "Legend" => 160.0,
            "Ssr" => 115.0,
            "Sr" => 65.0,
            "R" => 30.0,
            "N" => 8.0,
            _ => 12.0,
        };
        let plan_bonus = if !idol_plan.is_empty() && tail(s(&row["planType"])) == idol_plan {
            20.0
        } else {
            0.0
        };
        let non_starter_bonus =
            if !b(&row["isInitialDeckProduceCard"]) && s(&row["searchTag"]) != "starter" {
                12.0
            } else {
                0.0
            };
        let upgrade_bonus = if mc.form.upgrade_count > 0 { 35.0 } else { 0.0 };
        let custom_bonus = f64::from(mc.form.customize_count) * 28.0
            + (mc.form.customize_grow_effect_ids.len() as f64) * 10.0;
        let phase_weight = match mc.phase.as_str() {
            "ProduceStart" => 1.0,
            "EndAuditionMid" => 0.85,
            _ => 0.5,
        };
        score += (rarity_val + plan_bonus + non_starter_bonus + upgrade_bonus + custom_bonus)
            * phase_weight;
    }
    for item in items {
        if !master.row("ProduceItem", &item.id).is_null()
            || !master.row("ProduceCustomizeItem", &item.id).is_null()
        {
            score += 45.0;
        }
    }
    for eid in enchant_ids {
        if !eid.is_empty() && !master.enchant(eid).is_null() {
            score += 45.0;
        }
    }
    score
}

struct EligibleMemory {
    candidate: MemoryCandidateInput,
    cards: Vec<MemoryCardSpec>,
    stat_score: f64,
    card_score: f64,
    combined_score: f64,
}

fn validate_memory_entry(master: &Master, cand: &MemoryCandidateInput) -> Result<Vec<MemoryCardSpec>, String> {
    if cand.memory_id.trim().is_empty() {
        return Err("empty memoryId".into());
    }
    if cand.is_rental {
        return Err("rental memory excluded".into());
    }
    if !cand.selectable {
        return Err("memory not selectable".into());
    }
    let cards = cand.all_cards();
    for mc in &cards {
        let row = master.card(&mc.form.id, mc.form.upgrade_count as i32);
        if row.is_null() {
            return Err(format!(
                "unknown memory skill card {}#{}",
                mc.form.id, mc.form.upgrade_count
            ));
        }
        mc.form.clone().card()?;
    }
    let mut items_check = cand.items.clone();
    exam::subscriptions(master, &mut items_check)?;
    for eid in &cand.exam_status_enchant_ids {
        if !eid.is_empty() && master.enchant(eid).is_null() {
            return Err(format!("unknown memory exam status enchant {eid}"));
        }
    }
    Ok(cards)
}

fn canonical_id_key(memory_ids: &[String]) -> Vec<String> {
    let mut key = memory_ids.to_vec();
    key.sort();
    key
}

fn loadout_from_indices(
    pool: &[EligibleMemory],
    indices: &[usize],
    produce_id: &str,
    is_baseline: bool,
) -> MemoryLoadoutInput {
    let mut memory_ids = Vec::with_capacity(indices.len());
    let mut conflict_keys = Vec::with_capacity(indices.len());
    let mut memory_cards = Vec::new();
    let mut items = Vec::new();
    let mut exam_status_enchant_ids = Vec::new();
    let mut stat_bonus = StatBlock::default();
    let mut extra_rating_bonus = 0.0;

    for &idx in indices {
        let m = &pool[idx];
        memory_ids.push(m.candidate.memory_id.clone());
        if !m.candidate.conflict_key.is_empty() {
            conflict_keys.push(m.candidate.conflict_key.clone());
        }
        memory_cards.extend(m.cards.iter().cloned());
        items.extend(m.candidate.items.iter().cloned());
        exam_status_enchant_ids.extend(m.candidate.exam_status_enchant_ids.iter().cloned());
        stat_bonus.add_assign(&m.candidate.stat_bonus);
        extra_rating_bonus += m.candidate.effective_extra_rating(produce_id);
    }

    let id = memory_ids.join("+");
    MemoryLoadoutInput {
        id,
        memory_ids,
        conflict_keys,
        memory_cards,
        stat_bonus,
        items,
        exam_status_enchant_ids,
        extra_rating_bonus,
        is_baseline,
    }
}

fn has_unique_card_conflict(
    master: &Master,
    base_unique: &HashSet<String>,
    pool: &[EligibleMemory],
    indices: &[usize],
    selection_mode: bool,
) -> bool {
    if selection_mode && base_unique.is_empty() && indices.len() <= 1 {
        return false;
    }
    let mut seen = base_unique.clone();
    for &idx in indices {
        for mc in &pool[idx].cards {
            if mc.phase == "ProduceStart"
                && b(&master.card(&mc.form.id, 0)["noDeckDuplication"])
                && !seen.insert(mc.form.id.clone())
            {
                return true;
            }
        }
    }
    false
}

struct PrescreenResult {
    loadouts: Vec<MemoryLoadoutInput>,
    eligible_count: usize,
    prescreened_count: usize,
    rejected_memories: Vec<Value>,
}

fn prescreen_and_build_loadouts(
    master: &Master,
    req: &MemoryEvaluationRequest,
    base_deck: &[Cell],
    base_stamina: i32,
    base_max_stamina: i32,
    base_projected: exam::ProjectedStats,
    future: &[Day],
    has_midterm: bool,
    rating_coeff: f64,
    selection_mode: bool,
) -> Result<PrescreenResult, String> {
    let idol_plan = tail(s(&master.row("IdolCard", &req.idol_card_id)["planType"]));
    let mut eligible: Vec<EligibleMemory> = Vec::new();
    let mut rejected_memories: Vec<Value> = Vec::new();
    let mut seen_mem_ids: HashSet<String> = HashSet::new();

    for cand in &req.memories {
        if !cand.memory_id.is_empty() && !seen_mem_ids.insert(cand.memory_id.clone()) {
            continue;
        }
        match validate_memory_entry(master, cand) {
            Ok(cards) => {
                let stat_score = score_stat_block(
                    &req.produce_id,
                    &req.base_stats,
                    base_stamina,
                    base_max_stamina,
                    base_projected,
                    &req.final_exam,
                    future,
                    rating_coeff,
                    &cand.stat_bonus,
                    cand.effective_extra_rating(&req.produce_id),
                );
                let card_score = score_memory_cards_and_items(
                    master,
                    idol_plan,
                    has_midterm,
                    &cards,
                    &cand.items,
                    &cand.exam_status_enchant_ids,
                );
                eligible.push(EligibleMemory {
                    candidate: cand.clone(),
                    cards,
                    stat_score,
                    card_score,
                    combined_score: stat_score + card_score,
                });
            }
            Err(reason) => {
                rejected_memories.push(json!({
                    "memoryId": cand.memory_id,
                    "reason": reason,
                }));
            }
        }
    }

    let k = req.max_memories.max(1);
    if eligible.len() < k {
        return Err(format!(
            "fewer than {k} eligible owned memories ({} available)",
            eligible.len()
        ));
    }

    let id_to_idx: HashMap<&str, usize> = eligible
        .iter()
        .enumerate()
        .map(|(i, m)| (m.candidate.memory_id.as_str(), i))
        .collect();

    let base_unique: HashSet<String> = base_deck
        .iter()
        .filter_map(|card| {
            let id = s(&card["id"]);
            b(&master.card(id, 0)["noDeckDuplication"]).then(|| id.to_owned())
        })
        .collect();

    // Collect distinct valid baseline loadouts (explicit baseline, game recommendation, currently equipped).
    let mut baseline_sets: Vec<Vec<usize>> = Vec::new();
    let mut seen_loadout_keys: HashSet<Vec<String>> = HashSet::new();
    for raw_ids in [
        &req.baseline_memory_ids,
        &req.recommended_memory_ids,
        &req.equipped_memory_ids,
    ] {
        if raw_ids.is_empty() || raw_ids.len() > k {
            continue;
        }
        let mut idxs = Vec::with_capacity(raw_ids.len());
        let mut keys = HashSet::new();
        let mut uniq_ids = HashSet::new();
        let mut ok = true;
        for id in raw_ids {
            let Some(&idx) = id_to_idx.get(id.as_str()) else {
                ok = false;
                break;
            };
            if !uniq_ids.insert(id.as_str()) {
                ok = false;
                break;
            }
            let ck = &eligible[idx].candidate.conflict_key;
            if !ck.is_empty() && !keys.insert(ck.as_str()) {
                ok = false;
                break;
            }
            idxs.push(idx);
        }
        if ok
            && !idxs.is_empty()
            && !has_unique_card_conflict(master, &base_unique, &eligible, &idxs, selection_mode)
        {
            let key = canonical_id_key(raw_ids);
            if seen_loadout_keys.insert(key) {
                baseline_sets.push(idxs);
            }
        }
    }

    let max_loadouts = req
        .max_loadouts
        .unwrap_or(DEFAULT_MAX_LOADOUTS)
        .clamp(1, 64);

    // Build diverse pre-screened pool: always retain baseline memories, then
    // interleave top combined, top stat, and top skill-card memories.
    // For 1-slot H.I.F Selection Memories, screen top 16-24 diverse candidates
    // (defaulting to max_loadouts clamped to [16, 24]) with no conflict-key cap.
    let default_pool = if k == 1 {
        max_loadouts.clamp(16, 24)
    } else {
        DEFAULT_POOL_SIZE
    };
    let pool_limit = req
        .pool_size
        .unwrap_or(default_pool)
        .clamp(k.max(4), 24)
        .min(eligible.len());

    let mut pool_indices: Vec<usize> = Vec::with_capacity(pool_limit);
    let mut in_pool: HashSet<usize> = HashSet::new();
    let mut key_counts: HashMap<String, usize> = HashMap::new();

    fn try_add_to_pool(
        idx: usize,
        enforce_key_cap: bool,
        eligible: &[EligibleMemory],
        in_pool: &mut HashSet<usize>,
        key_counts: &mut HashMap<String, usize>,
        pool_indices: &mut Vec<usize>,
    ) -> bool {
        if in_pool.contains(&idx) {
            return false;
        }
        let ck = &eligible[idx].candidate.conflict_key;
        if enforce_key_cap && !ck.is_empty() && key_counts.get(ck).copied().unwrap_or(0) >= 2 {
            return false;
        }
        in_pool.insert(idx);
        if !ck.is_empty() {
            *key_counts.entry(ck.clone()).or_insert(0) += 1;
        }
        pool_indices.push(idx);
        true
    }

    for bset in &baseline_sets {
        for &idx in bset {
            try_add_to_pool(
                idx,
                false,
                &eligible,
                &mut in_pool,
                &mut key_counts,
                &mut pool_indices,
            );
        }
    }

    let mut by_combined: Vec<usize> = (0..eligible.len()).collect();
    by_combined.sort_by(|&a, &b| {
        eligible[b]
            .combined_score
            .total_cmp(&eligible[a].combined_score)
            .then_with(|| eligible[a].candidate.memory_id.cmp(&eligible[b].candidate.memory_id))
    });
    let mut by_stat: Vec<usize> = (0..eligible.len()).collect();
    by_stat.sort_by(|&a, &b| {
        eligible[b]
            .stat_score
            .total_cmp(&eligible[a].stat_score)
            .then_with(|| eligible[a].candidate.memory_id.cmp(&eligible[b].candidate.memory_id))
    });
    let mut by_card: Vec<usize> = (0..eligible.len()).collect();
    by_card.sort_by(|&a, &b| {
        eligible[b]
            .card_score
            .total_cmp(&eligible[a].card_score)
            .then_with(|| eligible[a].candidate.memory_id.cmp(&eligible[b].candidate.memory_id))
    });

    let enforce_key_cap = k > 1;
    let mut cursors = [0usize; 3];
    let lists: [&[usize]; 3] = [&by_combined, &by_stat, &by_card];
    while pool_indices.len() < pool_limit {
        let mut progressed = false;
        for slot in 0..3 {
            while cursors[slot] < lists[slot].len() {
                let idx = lists[slot][cursors[slot]];
                cursors[slot] += 1;
                if try_add_to_pool(
                    idx,
                    enforce_key_cap,
                    &eligible,
                    &mut in_pool,
                    &mut key_counts,
                    &mut pool_indices,
                ) {
                    progressed = true;
                    break;
                }
            }
            if pool_indices.len() >= pool_limit {
                break;
            }
        }
        if !progressed {
            break;
        }
    }
    if pool_indices.len() < pool_limit {
        for &idx in &by_combined {
            if pool_indices.len() >= pool_limit {
                break;
            }
            try_add_to_pool(
                idx,
                false,
                &eligible,
                &mut in_pool,
                &mut key_counts,
                &mut pool_indices,
            );
        }
    }

    // Output loadouts always start with guaranteed baseline(s).
    let mut loadouts: Vec<MemoryLoadoutInput> = Vec::with_capacity(max_loadouts);
    let mut selected_sets: Vec<HashSet<usize>> = Vec::with_capacity(max_loadouts);
    for bset in &baseline_sets {
        if loadouts.len() >= max_loadouts {
            break;
        }
        loadouts.push(loadout_from_indices(&eligible, bset, &req.produce_id, true));
        selected_sets.push(bset.iter().copied().collect());
    }

    // Enumerate conflict-free k-combinations from the diverse pool.
    struct ScoredCombo {
        indices: Vec<usize>,
        total_score: f64,
        stat_score: f64,
        card_score: f64,
    }

    let mut combos: Vec<ScoredCombo> = Vec::new();
    let mut current: Vec<usize> = Vec::with_capacity(k);
    let mut used_keys: HashSet<&str> = HashSet::new();

    #[allow(clippy::too_many_arguments)]
    fn enumerate_combos<'a>(
        start: usize,
        k: usize,
        pool_indices: &[usize],
        eligible: &'a [EligibleMemory],
        master: &Master,
        base_unique: &HashSet<String>,
        req: &MemoryEvaluationRequest,
        base_stamina: i32,
        base_max_stamina: i32,
        base_projected: exam::ProjectedStats,
        future: &[Day],
        rating_coeff: f64,
        selection_mode: bool,
        current: &mut Vec<usize>,
        used_keys: &mut HashSet<&'a str>,
        combos: &mut Vec<ScoredCombo>,
    ) {
        if combos.len() >= MAX_ENUMERATED_COMBINATIONS {
            return;
        }
        if current.len() == k {
            if has_unique_card_conflict(master, base_unique, eligible, current, selection_mode) {
                return;
            }
            let mut sum_bonus = StatBlock::default();
            let mut extra_rating = 0.0;
            let mut card_score = 0.0;
            let mut distinct_cards: HashSet<&str> = HashSet::new();
            for &idx in current.iter() {
                let m = &eligible[idx];
                sum_bonus.add_assign(&m.candidate.stat_bonus);
                extra_rating += m.candidate.effective_extra_rating(&req.produce_id);
                card_score += m.card_score;
                for mc in &m.cards {
                    distinct_cards.insert(mc.form.id.as_str());
                }
            }
            let stat_score = score_stat_block(
                &req.produce_id,
                &req.base_stats,
                base_stamina,
                base_max_stamina,
                base_projected,
                &req.final_exam,
                future,
                rating_coeff,
                &sum_bonus,
                extra_rating,
            );
            let card_diversity = (distinct_cards.len() as f64) * 8.0;
            let card_total = card_score + card_diversity;
            combos.push(ScoredCombo {
                indices: current.clone(),
                total_score: stat_score + card_total,
                stat_score,
                card_score: card_total,
            });
            return;
        }
        let need = k - current.len();
        if pool_indices.len().saturating_sub(start) < need {
            return;
        }
        for pos in start..=pool_indices.len() - need {
            if combos.len() >= MAX_ENUMERATED_COMBINATIONS {
                return;
            }
            let idx = pool_indices[pos];
            let ck = eligible[idx].candidate.conflict_key.as_str();
            if !ck.is_empty() && used_keys.contains(ck) {
                continue;
            }
            if !ck.is_empty() {
                used_keys.insert(ck);
            }
            current.push(idx);
            enumerate_combos(
                pos + 1,
                k,
                pool_indices,
                eligible,
                master,
                base_unique,
                req,
                base_stamina,
                base_max_stamina,
                base_projected,
                future,
                rating_coeff,
                selection_mode,
                current,
                used_keys,
                combos,
            );
            current.pop();
            if !ck.is_empty() {
                used_keys.remove(ck);
            }
        }
    }

    enumerate_combos(
        0,
        k,
        &pool_indices,
        &eligible,
        master,
        &base_unique,
        req,
        base_stamina,
        base_max_stamina,
        base_projected,
        future,
        rating_coeff,
        selection_mode,
        &mut current,
        &mut used_keys,
        &mut combos,
    );

    if combos.is_empty() && loadouts.is_empty() {
        return Err(format!(
            "no conflict-free {k}-memory loadout found among {} eligible memories",
            eligible.len()
        ));
    }

    let mut order_total: Vec<usize> = (0..combos.len()).collect();
    order_total.sort_by(|&a, &b| combos[b].total_score.total_cmp(&combos[a].total_score));
    let mut order_stat: Vec<usize> = (0..combos.len()).collect();
    order_stat.sort_by(|&a, &b| combos[b].stat_score.total_cmp(&combos[a].stat_score));
    let mut order_card: Vec<usize> = (0..combos.len()).collect();
    order_card.sort_by(|&a, &b| combos[b].card_score.total_cmp(&combos[a].card_score));

    #[allow(clippy::too_many_arguments)]
    fn try_add_combo(
        ci: usize,
        min_diff: usize,
        k: usize,
        max_loadouts: usize,
        produce_id: &str,
        combos: &[ScoredCombo],
        eligible: &[EligibleMemory],
        seen_loadout_keys: &mut HashSet<Vec<String>>,
        selected_sets: &mut Vec<HashSet<usize>>,
        loadouts: &mut Vec<MemoryLoadoutInput>,
    ) -> bool {
        if loadouts.len() >= max_loadouts {
            return false;
        }
        let idxs = &combos[ci].indices;
        let ids: Vec<String> = idxs
            .iter()
            .map(|&i| eligible[i].candidate.memory_id.clone())
            .collect();
        let key = canonical_id_key(&ids);
        if seen_loadout_keys.contains(&key) {
            return false;
        }
        if min_diff > 0 {
            let candidate_set: HashSet<usize> = idxs.iter().copied().collect();
            for existing in selected_sets.iter() {
                let overlap = candidate_set.intersection(existing).count();
                if k.saturating_sub(overlap) < min_diff {
                    return false;
                }
            }
        }
        seen_loadout_keys.insert(key);
        selected_sets.push(idxs.iter().copied().collect());
        loadouts.push(loadout_from_indices(eligible, idxs, produce_id, false));
        true
    }

    // Pass 1: top combined, top stat, and top skill-card loadouts.
    let mut added = 0usize;
    for &ci in &order_total {
        if added >= 6 || loadouts.len() >= max_loadouts {
            break;
        }
        if try_add_combo(
            ci,
            0,
            k,
            max_loadouts,
            &req.produce_id,
            &combos,
            &eligible,
            &mut seen_loadout_keys,
            &mut selected_sets,
            &mut loadouts,
        ) {
            added += 1;
        }
    }
    added = 0;
    for &ci in &order_stat {
        if added >= 4 || loadouts.len() >= max_loadouts {
            break;
        }
        if try_add_combo(
            ci,
            0,
            k,
            max_loadouts,
            &req.produce_id,
            &combos,
            &eligible,
            &mut seen_loadout_keys,
            &mut selected_sets,
            &mut loadouts,
        ) {
            added += 1;
        }
    }
    added = 0;
    for &ci in &order_card {
        if added >= 4 || loadouts.len() >= max_loadouts {
            break;
        }
        if try_add_combo(
            ci,
            0,
            k,
            max_loadouts,
            &req.produce_id,
            &combos,
            &eligible,
            &mut seen_loadout_keys,
            &mut selected_sets,
            &mut loadouts,
        ) {
            added += 1;
        }
    }
    // Pass 2: explore distinct multi-slot builds differing by >=2 slots from existing picks.
    if k > 1 {
        for &ci in &order_total {
            if loadouts.len() >= max_loadouts {
                break;
            }
            try_add_combo(
                ci,
                2,
                k,
                max_loadouts,
                &req.produce_id,
                &combos,
                &eligible,
                &mut seen_loadout_keys,
                &mut selected_sets,
                &mut loadouts,
            );
        }
    }
    // Pass 3: fill remaining slots with best distinct loadouts.
    for &ci in &order_total {
        if loadouts.len() >= max_loadouts {
            break;
        }
        try_add_combo(
            ci,
            0,
            k,
            max_loadouts,
            &req.produce_id,
            &combos,
            &eligible,
            &mut seen_loadout_keys,
            &mut selected_sets,
            &mut loadouts,
        );
    }

    Ok(PrescreenResult {
        loadouts,
        eligible_count: eligible.len(),
        prescreened_count: pool_indices.len(),
        rejected_memories,
    })
}

fn validate_loadout_conflicts(
    master: &Master,
    base_deck: &[Cell],
    loadout: &MemoryLoadoutInput,
    max_memories: usize,
    selection_mode: bool,
) -> Result<(), String> {
    if loadout.memory_ids.len() > max_memories {
        return Err(format!(
            "loadout has {} memories, exceeding limit {max_memories}",
            loadout.memory_ids.len()
        ));
    }
    // Note: each memory can carry 0..N produce cards depending on scenario/abilities,
    // so only enforce memory_cards <= max_memories when memory_ids is empty (legacy
    // callers that specify only memoryCards without memoryIds).
    if loadout.memory_ids.is_empty() && loadout.memory_cards.len() > max_memories {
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
    let check_unique_cards = !(selection_mode && base_deck.is_empty() && loadout.memory_ids.len() <= 1);
    let mut unique_cards: HashSet<String> = HashSet::new();
    if check_unique_cards {
        for card in base_deck {
            let id = s(&card["id"]);
            if b(&master.card(id, 0)["noDeckDuplication"]) {
                unique_cards.insert(id.to_owned());
            }
        }
    }
    for mc in &loadout.memory_cards {
        let row = master.card(&mc.form.id, mc.form.upgrade_count as i32);
        if row.is_null() {
            return Err(format!(
                "unknown memory skill card {}#{}",
                mc.form.id, mc.form.upgrade_count
            ));
        }
        if check_unique_cards
            && mc.phase == "ProduceStart"
            && b(&master.card(&mc.form.id, 0)["noDeckDuplication"])
            && !unique_cards.insert(mc.form.id.clone())
        {
            return Err(format!(
                "duplicate unique ProduceStart skill card: {}",
                mc.form.id
            ));
        }
    }
    Ok(())
}

fn default_idol_base_deck(master: &Master, idol_card_id: &str) -> Vec<Cell> {
    let mut deck = Vec::new();
    let idol = master.row("IdolCard", idol_card_id);
    let sig_id = s(&idol["produceCardId"]);
    if !sig_id.is_empty() && !master.card(sig_id, 0).is_null() {
        deck.push(engine_core::data!({"id": sig_id, "upgradeCount": 0}));
    }
    deck
}

pub(crate) fn evaluate_memory_loadouts(
    master: Arc<Master>,
    request: Value,
    start: Instant,
) -> PilotResult<Value> {
    let req: MemoryEvaluationRequest = serde_json::from_value(request)
        .map_err(|e| PilotError::Solver(format!("invalid memory evaluation request: {e}")))?;

    let selection_mode = req.is_selection_memory
        || req.memories.iter().any(|m| m.is_selection_memory);

    let future = req
        .future
        .clone()
        .unwrap_or_else(|| default_full_run_future(&req.produce_id));
    let has_midterm = future.iter().any(|d| matches!(d, Day::Midterm));

    let mut base_deck = Vec::with_capacity(req.base_deck.len());
    for form in &req.base_deck {
        base_deck.push(form.clone().card().map_err(PilotError::Solver)?);
    }
    if base_deck.is_empty() && !selection_mode {
        base_deck = default_idol_base_deck(&master, &req.idol_card_id);
    }

    let base_max_stamina = if selection_mode {
        req.base_stats.max_stamina.max(0)
    } else {
        req.base_stats.max_stamina.max(20)
    };
    let base_stamina = req.base_stats.stamina.unwrap_or(base_max_stamina).max(0);
    let limits = [
        req.base_stats.vocal_limit,
        req.base_stats.dance_limit,
        req.base_stats.visual_limit,
    ];
    let base_current = [
        req.base_stats.vocal,
        req.base_stats.dance,
        req.base_stats.visual,
    ];
    let base_growth = [
        req.base_stats.vocal_growth_rate_permil,
        req.base_stats.dance_growth_rate_permil,
        req.base_stats.visual_growth_rate_permil,
    ];
    let base_projected = exam::project_final_stats(
        &req.produce_id,
        base_current,
        base_growth,
        limits,
        base_stamina,
        base_max_stamina,
        req.base_stats.before_audition_refresh_recovery_permil,
        &req.final_exam,
        &future,
    );

    let rating_coeff = exam::rating_coefficient(&req.produce_id);
    let mut eligible_memory_count: Option<usize> = None;
    let mut prescreened_count: Option<usize> = None;
    let mut rejected_memories: Vec<Value> = Vec::new();

    let loadouts: Vec<MemoryLoadoutInput> = if !req.loadouts.is_empty() {
        req.loadouts.clone()
    } else if !req.memories.is_empty() {
        let pre = prescreen_and_build_loadouts(
            &master,
            &req,
            &base_deck,
            base_stamina,
            base_max_stamina,
            base_projected,
            &future,
            has_midterm,
            rating_coeff,
            selection_mode,
        )
        .map_err(PilotError::Solver)?;
        eligible_memory_count = Some(pre.eligible_count);
        prescreened_count = Some(pre.prescreened_count);
        rejected_memories = pre.rejected_memories;
        pre.loadouts
    } else {
        return Err(PilotError::Solver(
            "evaluate_memory_loadouts requires at least one loadout or memory".into(),
        ));
    };

    if loadouts.len() > 64 {
        return Err(PilotError::Solver(
            "evaluate_memory_loadouts supports at most 64 candidate loadouts".into(),
        ));
    }

    let mut template_projected = base_projected;
    if template_projected.max_stamina < 1 {
        template_projected.max_stamina = 20;
        template_projected.stamina = 20;
    }
    let (base_exam, schedule_weights) = exam::build_exam_cell(
        &master,
        &req.produce_id,
        &req.idol_card_id,
        &req.final_exam,
        template_projected,
        req.drinks.clone(),
        req.items.clone(),
        req.support_cards.clone(),
    )
    .map_err(PilotError::Solver)?;

    let solve_cfg = memory_solve_config(req.options.clone(), &req.produce_id);
    let rating_weight = req.rating_weight.unwrap_or_else(|| match &solve_cfg.objective {
        Objective::RatingCurve { .. } | Objective::RiskAdjusted { curve: Some(_), .. } => 1.0,
        _ => 15.0,
    });

    struct ValidLoadout {
        input_index: usize, // 1-based for Lua
        id: String,
        memory_ids: Vec<String>,
        is_baseline: bool,
        stat_rating_delta: f64,
        extra_rating_bonus: f64,
        utility_offset: f64,
        projected: exam::ProjectedStats,
    }

    let mut valid_meta: Vec<ValidLoadout> = Vec::new();
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut rejected: Vec<Value> = Vec::new();

    for (idx, loadout) in loadouts.iter().enumerate() {
        let label = if loadout.id.is_empty() {
            format!("loadout-{}", idx + 1)
        } else {
            loadout.id.clone()
        };
        if let Err(reason) =
            validate_loadout_conflicts(&master, &base_deck, loadout, req.max_memories, selection_mode)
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
            if !mc.valid {
                continue;
            }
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
            base_current,
            base_growth,
            limits,
            base_stamina,
            base_max_stamina,
            req.base_stats.before_audition_refresh_recovery_permil,
            &future,
            [
                loadout.stat_bonus.vocal,
                loadout.stat_bonus.dance,
                loadout.stat_bonus.visual,
            ],
            [
                loadout.stat_bonus.vocal_growth_rate_permil,
                loadout.stat_bonus.dance_growth_rate_permil,
                loadout.stat_bonus.visual_growth_rate_permil,
            ],
            loadout.stat_bonus.max_stamina,
            &req.drinks,
            &req.items,
            &loadout.items,
            &loadout.exam_status_enchant_ids,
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
        let pp_rating_bonus = f64::from(loadout.stat_bonus.produce_point.max(0)) * 0.10;
        let extra_bonus = loadout.extra_rating_bonus + pp_rating_bonus;
        let utility_offset = (stat_rating_delta + extra_bonus) * rating_weight;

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
            memory_ids: loadout.memory_ids.clone(),
            is_baseline: loadout.is_baseline,
            stat_rating_delta,
            extra_rating_bonus: extra_bonus,
            utility_offset,
            projected: updated,
        });
    }

    if candidates.is_empty() {
        return Err(PilotError::Solver(format!(
            "all {} memory loadouts rejected by conflict/validation checks",
            loadouts.len()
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
        .decide(master, dec_req, solve_cfg, start + MEMORY_BUDGET)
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
            row["memoryIds"] = json!(meta.memory_ids);
            row["isBaseline"] = json!(meta.is_baseline);
            row["examUtility"] = json!(arm.utility - meta.utility_offset);
            row["statRatingDelta"] = json!(meta.stat_rating_delta);
            row["extraRatingBonus"] = json!(meta.extra_rating_bonus);
            row["utilityOffset"] = json!(meta.utility_offset);
            row["projectedStats"] = projected_stats_json(meta.projected);
            row
        })
        .collect();

    let winner = &valid_meta[decision.choice];
    let winner_utility = decision.arms[decision.choice].utility;
    let baseline_pos = valid_meta.iter().position(|m| m.is_baseline);
    let baseline_index = baseline_pos.map(|p| valid_meta[p].input_index);
    let baseline_id = baseline_pos.map(|p| valid_meta[p].id.clone());
    let baseline_delta = baseline_pos.map(|p| winner_utility - decision.arms[p].utility);

    Ok(json!({
        "bestIndex": winner.input_index,
        "bestId": winner.id,
        "bestMemoryIds": winner.memory_ids,
        "baselineIndex": baseline_index,
        "baselineId": baseline_id,
        "baselineDelta": baseline_delta,
        "eligibleMemoryCount": eligible_memory_count,
        "prescreenedCount": prescreened_count,
        "evaluatedLoadoutCount": valid_meta.len(),
        "rankings": rankings,
        "rejected": rejected,
        "rejectedMemories": rejected_memories,
        "samples": decision.samples,
        "earlyStopped": decision.early_stopped,
        "eliminatedArms": decision.eliminated_arms,
        "elapsedMs": start.elapsed().as_millis(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::{arr, data, Master};
    use std::path::PathBuf;

    fn resolve_master_path() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("GKMP_MASTER") {
            let pb = PathBuf::from(p);
            if pb.exists() {
                return Some(pb);
            }
        }
        for candidate in [
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../gakumas-engine/data/master.gkmp"),
            PathBuf::from(r"E:\code\gakumas-engine\data\master.gkmp"),
        ] {
            if candidate.exists() {
                return Some(candidate);
            }
        }
        None
    }

    fn synthetic_master() -> Master {
        let mut tables = data!({});
        for &name in engine_core::master_pack::REQUIRED_TABLES {
            tables[name] = data!([]);
        }
        tables["IdolCard"] = data!([
            {"id": "idol_a", "planType": "ProducePlanType_Plan1", "produceCardId": "card_sig"}
        ]);
        tables["ProduceCard"] = data!([
            {"id": "card_sig", "upgradeCount": 0, "rarity": "ProduceCardRarity_Ssr", "planType": "ProducePlanType_Plan1", "category": "ProduceCardCategory_ActiveSkill", "isInitialDeckProduceCard": true},
            {"id": "card_ssr", "upgradeCount": 0, "rarity": "ProduceCardRarity_Ssr", "planType": "ProducePlanType_Plan1", "category": "ProduceCardCategory_ActiveSkill", "noDeckDuplication": true},
            {"id": "card_ssr", "upgradeCount": 1, "rarity": "ProduceCardRarity_Ssr", "planType": "ProducePlanType_Plan1", "category": "ProduceCardCategory_ActiveSkill", "noDeckDuplication": true},
            {"id": "card_sr", "upgradeCount": 0, "rarity": "ProduceCardRarity_Sr", "planType": "ProducePlanType_Plan1", "category": "ProduceCardCategory_MentalSkill"},
            {"id": "card_sr", "upgradeCount": 1, "rarity": "ProduceCardRarity_Sr", "planType": "ProducePlanType_Plan1", "category": "ProduceCardCategory_MentalSkill"},
            {"id": "card_r", "upgradeCount": 0, "rarity": "ProduceCardRarity_R", "planType": "ProducePlanType_Common", "category": "ProduceCardCategory_ActiveSkill"},
            {"id": "card_trouble", "upgradeCount": 0, "rarity": "ProduceCardRarity_N", "planType": "ProducePlanType_Common", "category": "ProduceCardCategory_Trouble"}
        ]);
        tables["ProduceCustomizeItem"] = data!([]);
        tables["ProduceExamStatusEnchant"] = data!([
            {"id": "ench_test", "produceExamTriggerId": "on_start", "produceExamEffectIds": []}
        ]);
        Master::from_pack(data!({"version": 2, "rules": {}, "tables": tables})).unwrap()
    }

    fn sample_target() -> exam::Target {
        serde_json::from_value(json!({
            "gimmickId": "",
            "turn": 12,
            "vocal": 1,
            "dance": 2,
            "visual": 4,
            "scoreCurve": [
                {"parameter": 100, "vocal": 1500, "dance": 2000, "visual": 3500},
                {"parameter": 1500, "vocal": 4500, "dance": 6000, "visual": 9500}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn prescreen_handles_60_memories_enforces_conflicts_and_guarantees_baseline() {
        let master = synthetic_master();
        let target = sample_target();
        let future = default_full_run_future("produce-006");

        // Build 60 memories:
        // - 20 memories share conflictKey "ck_spam" with high raw stats
        // - 4 memories form a mediocre baseline ("m_base_0..3")
        // - 2 rental memories with huge stats (MUST be excluded)
        // - 1 unselectable memory with huge stats (MUST be excluded)
        // - 33 diverse owned memories spanning conflict keys, growth rates, and SSR/SR cards
        let mut memories = Vec::new();
        for i in 0..20 {
            memories.push(json!({
                "memoryId": format!("m_spam_{i}"),
                "conflictKey": "ck_spam",
                "isRental": false,
                "selectable": true,
                "statBonus": {"visual": 80 + i, "visualGrowthRatePermil": 60},
                "produceCards": [{"phase": "ProduceStart", "id": "card_sr", "upgradeCount": 1}]
            }));
        }
        for i in 0..4 {
            memories.push(json!({
                "memoryId": format!("m_base_{i}"),
                "conflictKey": format!("ck_base_{i}"),
                "isRental": false,
                "selectable": true,
                "statBonus": {"vocal": 5, "dance": 5, "visual": 5},
                "produceCards": [{"phase": "ProduceStart", "id": "card_r", "upgradeCount": 0}]
            }));
        }
        for i in 0..2 {
            memories.push(json!({
                "memoryId": format!("m_rental_{i}"),
                "conflictKey": format!("ck_rental_{i}"),
                "isRental": true,
                "selectable": true,
                "statBonus": {"visual": 500, "visualGrowthRatePermil": 500},
                "produceCards": [{"phase": "ProduceStart", "id": "card_ssr", "upgradeCount": 1}]
            }));
        }
        memories.push(json!({
            "memoryId": "m_locked",
            "conflictKey": "ck_locked",
            "isRental": false,
            "selectable": false,
            "statBonus": {"visual": 500},
            "produceCards": []
        }));
        for i in 0..33 {
            let ck = format!("ck_div_{}", i % 10);
            let card_id = if i < 2 {
                // Both carry unique card_ssr -> cannot both be in ProduceStart together!
                "card_ssr"
            } else if i % 3 == 0 {
                "card_sr"
            } else {
                "card_r"
            };
            memories.push(json!({
                "memoryId": format!("m_div_{i}"),
                "conflictKey": ck,
                "isRental": false,
                "selectable": true,
                "statBonus": {
                    "vocal": (i % 4) * 10,
                    "dance": (i % 5) * 12,
                    "visual": 20 + i * 2,
                    "visualGrowthRatePermil": if i % 2 == 0 { 80 } else { 20 },
                    "maxStamina": if i % 7 == 0 { 2 } else { 0 }
                },
                "produceCards": [{"phase": "ProduceStart", "id": card_id, "upgradeCount": if card_id == "card_r" { 0 } else { 1 }}]
            }));
        }
        assert_eq!(memories.len(), 60);

        let req: MemoryEvaluationRequest = serde_json::from_value(json!({
            "produceId": "produce-006",
            "idolCardId": "idol_a",
            "baseStats": {
                "vocal": 150, "dance": 180, "visual": 220,
                "maxStamina": 30,
                "vocalGrowthRatePermil": 50, "danceGrowthRatePermil": 100, "visualGrowthRatePermil": 200,
                "vocalLimit": 1500, "danceLimit": 1500, "visualLimit": 1500
            },
            "finalExam": {
                "gimmickId": "",
                "turn": 12,
                "vocal": 1, "dance": 2, "visual": 4,
                "scoreCurve": [
                    {"parameter": 100, "vocal": 1500, "dance": 2000, "visual": 3500},
                    {"parameter": 1500, "vocal": 4500, "dance": 6000, "visual": 9500}
                ]
            },
            "recommendedMemoryIds": ["m_base_0", "m_base_1", "m_base_2", "m_base_3"],
            "poolSize": 14,
            "maxLoadouts": 18,
            "memories": memories
        }))
        .unwrap();

        let base_proj = exam::project_final_stats(
            "produce-006",
            [150, 180, 220],
            [50, 100, 200],
            [1500, 1500, 1500],
            30,
            30,
            500,
            &target,
            &future,
        );
        let pre = prescreen_and_build_loadouts(
            &master,
            &req,
            &[],
            30,
            30,
            base_proj,
            &future,
            true,
            exam::rating_coefficient("produce-006"),
            false,
        )
        .unwrap();

        // 60 - 2 rentals - 1 unselectable = 57 eligible.
        assert_eq!(pre.eligible_count, 57);
        assert_eq!(pre.rejected_memories.len(), 3);
        assert_eq!(pre.prescreened_count, 14);
        assert_eq!(pre.loadouts.len(), 18);

        // Guaranteed baseline MUST be first.
        assert!(pre.loadouts[0].is_baseline);
        assert_eq!(
            pre.loadouts[0].memory_ids,
            vec!["m_base_0", "m_base_1", "m_base_2", "m_base_3"]
        );

        // Every generated loadout must satisfy conflict, rental, and unique-card constraints.
        let mut seen_sets = HashSet::new();
        for lo in &pre.loadouts {
            assert_eq!(lo.memory_ids.len(), 4);
            for mid in &lo.memory_ids {
                assert!(!mid.starts_with("m_rental_"));
                assert_ne!(mid, "m_locked");
            }
            assert!(
                validate_loadout_conflicts(&master, &[], lo, 4, false).is_ok(),
                "invalid generated loadout {}",
                lo.id
            );
            assert!(seen_sets.insert(canonical_id_key(&lo.memory_ids)));
        }
    }

    #[test]
    fn lenient_deserializer_accepts_lua_empty_objects_for_array_fields() {
        let req: MemoryEvaluationRequest = serde_json::from_value(json!({
            "produceId": "produce-006",
            "idolCardId": "idol_a",
            "finalExam": {
                "gimmickId": "",
                "turn": 12,
                "vocal": 1, "dance": 2, "visual": 4,
                "scoreCurve": [
                    {"parameter": 100, "vocal": 1500, "dance": 2000, "visual": 3500},
                    {"parameter": 1500, "vocal": 4500, "dance": 6000, "visual": 9500}
                ]
            },
            "baseDeck": {},
            "baseItems": {},
            "supportCards": {},
            "drinks": {},
            "future": {},
            "blocked": {},
            "equippedMemoryIds": {},
            "recommendedMemoryIds": null,
            "memories": [
                {
                    "memoryId": "m1",
                    "conflictKey": null,
                    "produceCards": {},
                    "items": {},
                    "examStatusEnchantIds": {}
                }
            ]
        }))
        .unwrap();
        assert!(req.base_deck.is_empty());
        assert!(req.future.is_none());
        assert_eq!(req.memories.len(), 1);
        assert!(req.memories[0].conflict_key.is_empty());
        assert!(req.memories[0].produce_cards.is_empty());
        assert!(req.memories[0].exam_status_enchant_ids.is_empty());
    }

    #[test]
    fn growth_rate_bonus_outranks_flat_zero_in_paired_memory_eval_when_master_present() {
        let Some(master_path) = resolve_master_path() else {
            eprintln!("skipping growth-rate paired eval test: master.gkmp not found");
            return;
        };
        let master = Arc::new(Master::open(&master_path).unwrap());
        let idol_id = master
            .table("IdolCard")
            .iter()
            .find(|row| tail(s(&row["planType"])) == "Plan1")
            .map(|row| s(&row["id"]).to_owned())
            .expect("Plan1 idol card");

        let mut cards = Vec::new();
        let pool_row = master.row("ProduceCardPool", "p_random_pool-all-upgrade_1");
        for entry in arr(&pool_row["produceCardRatios"]) {
            let Some(id) = entry["id"]
                .as_str()
                .or_else(|| entry["produceCardId"].as_str())
            else {
                continue;
            };
            let row = master.card(id, 0);
            if !row.is_null()
                && (tail(s(&row["planType"])) == "Plan1" || tail(s(&row["planType"])) == "Common")
                && !b(&row["isRestrict"])
                && !b(&row["isInitialDeckProduceCard"])
                && !b(&row["noDeckDuplication"])
                && !cards.iter().any(|c| c == id)
            {
                cards.push(id.to_owned());
            }
            if cards.len() >= 4 {
                break;
            }
        }
        assert!(cards.len() >= 4);

        let mut memories = Vec::new();
        for i in 0..4 {
            memories.push(json!({
                "memoryId": format!("weak_{i}"),
                "conflictKey": format!("ck_w_{i}"),
                "statBonus": {"vocal": 5, "dance": 5, "visual": 5, "visualGrowthRatePermil": 0},
                "produceCards": [{"phase": "ProduceStart", "id": cards[i], "upgradeCount": 0}]
            }));
            memories.push(json!({
                "memoryId": format!("strong_{i}"),
                "conflictKey": format!("ck_s_{i}"),
                "statBonus": {"vocal": 10, "dance": 10, "visual": 40, "visualGrowthRatePermil": 120, "maxStamina": 1},
                "produceCards": [{"phase": "ProduceStart", "id": cards[i], "upgradeCount": 0}]
            }));
        }

        let res = evaluate_memory_loadouts(
            master,
            json!({
                "produceId": "produce-006",
                "idolCardId": idol_id,
                "producerLevel": 60,
                "baseStats": {
                    "vocal": 180, "dance": 180, "visual": 220,
                    "maxStamina": 30,
                    "vocalGrowthRatePermil": 50, "danceGrowthRatePermil": 50, "visualGrowthRatePermil": 100,
                    "vocalLimit": 1500, "danceLimit": 1500, "visualLimit": 1500
                },
                "finalExam": {
                    "gimmickId": "",
                    "turn": 10,
                    "vocal": 1, "dance": 1, "visual": 4,
                    "scoreCurve": [
                        {"parameter": 100, "vocal": 1500, "dance": 1500, "visual": 3000},
                        {"parameter": 1500, "vocal": 4500, "dance": 4500, "visual": 9000}
                    ]
                },
                "recommendedMemoryIds": ["weak_0", "weak_1", "weak_2", "weak_3"],
                "maxLoadouts": 8,
                "options": {"maxSamples": 16, "minSamples": 8},
                "memories": memories
            }),
            Instant::now(),
        )
        .unwrap();

        let best_ids: Vec<&str> = res["bestMemoryIds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(best_ids.len(), 4);
        assert!(
            best_ids.iter().all(|id| id.starts_with("strong_")),
            "expected all 4 high-growth memories to win, got {best_ids:?}"
        );
        assert_eq!(res["baselineIndex"], 1);
        assert!(res["baselineDelta"].as_f64().unwrap() > 0.0);
        assert_eq!(res["eligibleMemoryCount"], 8);
    }

    #[test]
    fn prescreen_1_slot_hif_selection_memories_screens_top_20_includes_baseline_and_scores_stars() {
        let master = synthetic_master();
        let target = sample_target();
        let future = default_full_run_future("produce-008");
        assert_eq!(future.len(), 3);

        // 28 H.I.F Main Selection Memories sharing the same idol (and same conflictKey)
        // plus 1 weak baseline equipped memory -> verifies 1-slot pre-screen picks 20 diverse
        // candidates with baseline guaranteed first, no phantom base_deck signature conflict,
        // exact carried-over stamina (no +20 floor), and +7.5 rating/star scoring.
        let mut memories = Vec::new();
        memories.push(json!({
            "memoryId": "sel_baseline",
            "isSelectionMemory": true,
            "isRental": false,
            "selectable": true,
            "star": 10,
            "conflictKey": "same_idol",
            "statBonus": {"vocal": 600, "dance": 600, "visual": 700, "maxStamina": 30},
            "produceCards": [
                {"phase": "ProduceStart", "id": "card_sig", "upgradeCount": 0},
                {"phase": "ProduceStart", "id": "card_ssr", "upgradeCount": 0},
                {"phase": "ProduceStart", "id": "card_r", "upgradeCount": 0}
            ]
        }));
        for i in 1..28 {
            memories.push(json!({
                "memoryId": format!("sel_{i:02}"),
                "isSelectionMemory": true,
                "isRental": false,
                "selectable": true,
                "star": 100 + i * 5,
                "conflictKey": "same_idol",
                "statBonus": {
                    "vocal": 700 + i * 10,
                    "dance": 650 + i * 8,
                    "visual": 900 + i * 15,
                    "maxStamina": 32 + (i % 6),
                    "producePoint": 120 + i * 5
                },
                "produceCards": [
                    {"phase": "ProduceStart", "id": "card_sig", "upgradeCount": 0},
                    {"phase": "ProduceStart", "id": "card_ssr", "upgradeCount": 1},
                    {"phase": "ProduceStart", "id": "card_sr", "upgradeCount": 1}
                ],
                "examStatusEnchantIds": ["ench_test"]
            }));
        }

        let req: MemoryEvaluationRequest = serde_json::from_value(json!({
            "produceId": "produce-008",
            "idolCardId": "idol_a",
            "isSelectionMemory": true,
            "maxMemories": 1,
            "baseStats": {
                "vocal": 0, "dance": 0, "visual": 0,
                "maxStamina": 0,
                "vocalLimit": 1800, "danceLimit": 1800, "visualLimit": 1800,
                "beforeAuditionRefreshRecoveryPermil": 500
            },
            "finalExam": {
                "gimmickId": "",
                "turn": 12,
                "vocal": 1, "dance": 2, "visual": 4,
                "scoreCurve": [
                    {"parameter": 100, "vocal": 1500, "dance": 2000, "visual": 3500},
                    {"parameter": 1800, "vocal": 5000, "dance": 6500, "visual": 10500}
                ]
            },
            "baseDeck": [],
            "equippedMemoryIds": ["sel_baseline"],
            "recommendedMemoryIds": ["sel_baseline"],
            "memories": memories
        }))
        .unwrap();

        let base_proj = exam::project_final_stats(
            "produce-008",
            [0, 0, 0],
            [0, 0, 0],
            [1800, 1800, 1800],
            0,
            0,
            500,
            &target,
            &future,
        );
        let pre = prescreen_and_build_loadouts(
            &master,
            &req,
            &[],
            0,
            0,
            base_proj,
            &future,
            true,
            exam::rating_coefficient("produce-008"),
            true,
        )
        .unwrap();

        assert_eq!(pre.eligible_count, 28);
        assert_eq!(pre.prescreened_count, 20);
        assert_eq!(pre.loadouts.len(), 20);
        assert!(pre.loadouts[0].is_baseline);
        assert_eq!(pre.loadouts[0].memory_ids, vec!["sel_baseline"]);
        // Star bonus: 10 * 7.5 = 75.0 on baseline.
        assert!((pre.loadouts[0].extra_rating_bonus - 75.0).abs() < 1e-6);
        for lo in &pre.loadouts {
            assert_eq!(lo.memory_ids.len(), 1);
            assert!(validate_loadout_conflicts(&master, &[], lo, 1, true).is_ok());
        }
    }

    #[test]
    fn hif_main_1_slot_selection_memory_paired_eval_when_master_present() {
        let Some(master_path) = resolve_master_path() else {
            eprintln!("skipping HIF 1-slot paired eval test: master.gkmp not found");
            return;
        };
        let master = Arc::new(Master::open(&master_path).unwrap());
        let idol_row = master
            .table("IdolCard")
            .iter()
            .find(|row| tail(s(&row["planType"])) == "Plan1")
            .expect("Plan1 idol card");
        let idol_id = s(&idol_row["id"]).to_owned();
        let sig_id = s(&idol_row["produceCardId"]).to_owned();

        let mut cards = Vec::new();
        let pool_row = master.row("ProduceCardPool", "p_random_pool-all-upgrade_1");
        for entry in arr(&pool_row["produceCardRatios"]) {
            let Some(id) = entry["id"]
                .as_str()
                .or_else(|| entry["produceCardId"].as_str())
            else {
                continue;
            };
            let row = master.card(id, 0);
            if !row.is_null()
                && (tail(s(&row["planType"])) == "Plan1" || tail(s(&row["planType"])) == "Common")
                && !b(&row["isRestrict"])
                && !b(&row["isInitialDeckProduceCard"])
                && !cards.iter().any(|c| c == id)
            {
                cards.push(id.to_owned());
            }
            if cards.len() >= 4 {
                break;
            }
        }
        assert!(cards.len() >= 4);

        let make_deck = |up: u32| {
            let mut v = vec![json!({"phase": "ProduceStart", "id": sig_id, "upgradeCount": up})];
            for c in &cards {
                v.push(json!({"phase": "ProduceStart", "id": c, "upgradeCount": up}));
            }
            v
        };

        let res = evaluate_memory_loadouts(
            master,
            json!({
                "produceId": "produce-008",
                "idolCardId": idol_id,
                "producerLevel": 60,
                "isSelectionMemory": true,
                "maxMemories": 1,
                "baseStats": {
                    "vocal": 0, "dance": 0, "visual": 0,
                    "maxStamina": 0,
                    "vocalLimit": 1800, "danceLimit": 1800, "visualLimit": 1800,
                    "beforeAuditionRefreshRecoveryPermil": 500
                },
                "finalExam": {
                    "gimmickId": "",
                    "turn": 12,
                    "vocal": 1, "dance": 2, "visual": 4,
                    "scoreCurve": [
                        {"parameter": 100, "vocal": 1500, "dance": 2000, "visual": 3500},
                        {"parameter": 1800, "vocal": 5000, "dance": 6500, "visual": 10500}
                    ]
                },
                "baseDeck": [],
                "equippedMemoryIds": ["sel_weak"],
                "recommendedMemoryIds": ["sel_weak"],
                "options": {"maxSamples": 16, "minSamples": 8},
                "memories": [
                    {
                        "memoryId": "sel_weak",
                        "isSelectionMemory": true,
                        "star": 50,
                        "statBonus": {"vocal": 650, "dance": 650, "visual": 800, "maxStamina": 30},
                        "produceCards": make_deck(0)
                    },
                    {
                        "memoryId": "sel_strong",
                        "isSelectionMemory": true,
                        "star": 220,
                        "statBonus": {"vocal": 1050, "dance": 1050, "visual": 1450, "maxStamina": 38},
                        "produceCards": make_deck(1)
                    }
                ]
            }),
            Instant::now(),
        )
        .unwrap();

        assert_eq!(res["bestMemoryIds"], json!(["sel_strong"]));
        assert_eq!(res["baselineIndex"], 1);
        assert!(res["baselineDelta"].as_f64().unwrap() > 0.0);
        // Verify exact carried-over stamina (38 + small growth, NOT 20 + 38 = 58!).
        let strong_row = res["rankings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "sel_strong")
            .unwrap();
        let proj_max_hp = strong_row["projectedStats"]["maxStamina"].as_i64().unwrap();
        assert!(
            (38..=42).contains(&proj_max_hp),
            "expected carried-over stamina ~38..42 without +20 floor, got {proj_max_hp}"
        );
    }
}
