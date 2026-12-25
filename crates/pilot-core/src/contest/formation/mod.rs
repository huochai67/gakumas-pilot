//! Multi-stage Arena (Contest) optimal formation solver.
//!
//! Exploits the exact structural independence of contest exams:
//! 1. Analytical pre-screening across all legal `(stage, main, sub)` pairs (including
//!    singles and baseline equipped slots) with character/idol diversity preservation.
//! 2. Native pair strategy resolution (via live bridge `pvp_resolve_pairs` or supplied
//!    `pairStrategies`), never silently fabricating unverified AI profiles unless explicitly
//!    requested offline.
//! 3. Multi-fidelity parallel `NativeAuto` + `SimCore` simulation with Common Random
//!    Numbers (CRN) and cyclic per-seat de-correlation.
//! 4. Exact global Branch-and-Bound assignment (with admissible upper bounds for
//!    `season_score`, and exact bitmask paired series evaluation + local polish for
//!    `rival_win_rate`) enforcing all hard Gakumas Contest constraints.
//! 5. Independent full-precision paired re-evaluation on the requested seed using the
//!    exact `engine-contest` `Role { stage, position, rival }` seed schedule so the
//!    reported result is reproducible and free of search selection bias.

mod assign_rival;
mod assign_score;
mod inventory;
mod physics;
mod present;
mod request;
mod sim;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine_contest::model::*;
use engine_core::{native_auto::NativeAuto, Master, R};
use rayon::prelude::*;
use serde_json::{json, Value};

use crate::{MasterManager, PilotError, PilotResult};

use assign_rival::assign_rival_win_rate;
use assign_score::{assign_season_score, canonical_members, ScoredCandidate};
use inventory::{build_shortlist, IndexedInventory, ShortlistPlan};
use physics::{assemble_slot, find_team, ordered_stages, Curve};
use present::{
    align_board_positions, build_alternatives_json, build_rival_comparison_rows,
    evaluate_board_full, formation_json, ReevalCache, ReevalEnv,
};
use request::{
    request_master_hash, unpack_request, validate_rival_teams, Objective, OptimizeRequest,
};
use sim::{
    mean_i32, prepare_slot_actor, sample_actor_range, sample_actor_serial, search_seed, Role,
};

pub(crate) use inventory::shortlist_pairs_for_live;
pub(crate) use request::validate_live_options;

pub(crate) const POSITIONS: usize = 3;
const FINALISTS: usize = 6;
const MAX_BNB_NODES: usize = 500_000;
const STAGE_TEAM_POOL: usize = 64;
const MAX_RIVAL_SEARCH_SAMPLES: usize = 64;

pub(crate) type ProgressFn<'a> = &'a (dyn Fn(Value) + Send + Sync);

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
struct Pair {
    main: usize,
    sub: Option<usize>,
}

type Board = [[Option<Pair>; POSITIONS]; 3];
type TeamCols = [Option<usize>; POSITIONS];

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Outcome {
    wins: usize,
    stage_wins: usize,
    margin: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SolveError {
    Cancelled,
    BudgetExceeded,
    Message(String),
}

type SolveResult<T> = Result<T, SolveError>;

impl std::fmt::Display for SolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("contest cancelled"),
            Self::BudgetExceeded => f.write_str("contest time budget exceeded"),
            Self::Message(msg) => f.write_str(msg),
        }
    }
}

impl From<String> for SolveError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl From<&str> for SolveError {
    fn from(message: &str) -> Self {
        Self::Message(message.to_owned())
    }
}

impl SolveError {
    fn with_context(self, prefix: impl FnOnce() -> String) -> Self {
        match self {
            Self::Cancelled => Self::Cancelled,
            Self::BudgetExceeded => Self::BudgetExceeded,
            Self::Message(msg) => Self::Message(format!("{}: {msg}", prefix())),
        }
    }

    fn into_pilot_error(self) -> PilotError {
        match self {
            Self::Cancelled => PilotError::Cancelled,
            Self::BudgetExceeded => PilotError::Solver(self.to_string()),
            Self::Message(msg) => PilotError::Solver(msg),
        }
    }
}

struct Context<'a> {
    master: Arc<Master>,
    ai: NativeAuto,
    start: Instant,
    deadline: Instant,
    cancelled: &'a (dyn Fn() -> bool + Sync),
}

impl Context<'_> {
    fn check(&self) -> SolveResult<()> {
        if (self.cancelled)() {
            return Err(SolveError::Cancelled);
        }
        if Instant::now() >= self.deadline {
            return Err(SolveError::BudgetExceeded);
        }
        Ok(())
    }

    fn elapsed_fraction(&self) -> f64 {
        let total = self.deadline.saturating_duration_since(self.start).as_secs_f64();
        if total <= 0.0 {
            return 1.0;
        }
        self.start.elapsed().as_secs_f64() / total
    }
}

/// Interleave items round-robin across distinct key groups while preserving first-seen
/// group order and intra-group order (e.g. distinct `idol_card_id`s within a character).
fn interleave_by_key<T, K, F>(items: impl IntoIterator<Item = T>, mut key_of: F) -> VecDeque<T>
where
    K: Eq + std::hash::Hash + Copy,
    F: FnMut(&T) -> K,
{
    let mut by_key: HashMap<K, VecDeque<T>> = HashMap::new();
    let mut order: Vec<K> = Vec::new();
    for item in items {
        let key = key_of(&item);
        if !by_key.contains_key(&key) {
            order.push(key);
        }
        by_key.entry(key).or_default().push_back(item);
    }
    let mut out = VecDeque::new();
    loop {
        let mut progressed = false;
        for &key in &order {
            if let Some(item) = by_key.get_mut(&key).unwrap().pop_front() {
                out.push_back(item);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    out
}

struct SearchEnv<'a> {
    ctx: &'a Context<'a>,
    rules: &'a PvpRules,
    own: &'a PvpUnit,
    stages: &'a [&'a PvpStage],
    curves: &'a [Curve<'a>],
    inv: &'a IndexedInventory<'a>,
    master: &'a Master,
    allow_inferred_strategy: bool,
    s_seed: u32,
    screen_samples: usize,
    refine_samples: usize,
    workers: usize,
    progress: ProgressFn<'a>,
}

struct PreparedStageCandidates {
    stage_prepared: Vec<Vec<(Pair, Actor, bool)>>,
    total_to_screen: usize,
    unknown_strategy_pairs: usize,
    native_strategy_pairs: usize,
    inferred_strategy_pairs: usize,
    excluded_pairs: usize,
}

fn prepare_stage_candidates(
    env: &SearchEnv<'_>,
    shortlist: &ShortlistPlan,
) -> SolveResult<PreparedStageCandidates> {
    let mut stage_prepared: Vec<Vec<(Pair, Actor, bool)>> = Vec::with_capacity(env.stages.len());
    let mut total_to_screen = 0usize;
    let mut unknown_strategy_pairs = shortlist.skipped_unknown_pairs;
    let mut native_strategy_pairs = 0usize;
    let mut inferred_strategy_pairs = 0usize;
    let mut excluded_pairs = 0usize;

    for (s, stage) in env.stages.iter().enumerate() {
        let mut list = Vec::new();
        for &pair in &shortlist.stage_pairs[s] {
            env.ctx.check()?;
            let is_baseline = env.inv.baseline_board[s].contains(&Some(pair));
            if let Some(&base_slot) = env.inv.baseline_slots.get(&(s, pair)) {
                let actor = prepare_slot_actor(env.rules, stage, base_slot)?;
                native_strategy_pairs += 1;
                list.push((pair, actor, true));
                continue;
            }
            let Some((effect, inferred)) =
                env.inv
                    .resolve_effect(pair, env.master, env.allow_inferred_strategy)
            else {
                unknown_strategy_pairs += 1;
                continue;
            };
            if inferred {
                inferred_strategy_pairs += 1;
            } else {
                native_strategy_pairs += 1;
            }
            let native_power = env.inv.native_powers.get(&pair).copied();
            match assemble_slot(
                env.master,
                &env.curves[s],
                &env.own.conversions,
                env.inv.memories[pair.main],
                pair.sub.map(|u| env.inv.memories[u]),
                &effect,
                native_power,
            )? {
                Some(slot) => {
                    let actor = prepare_slot_actor(env.rules, stage, &slot)?;
                    list.push((pair, actor, is_baseline));
                }
                None => {
                    excluded_pairs += 1;
                }
            }
        }
        if list.is_empty() {
            return Err(SolveError::Message(format!(
                "舞台 {} 没有可模拟的合法记忆组合",
                stage.stage
            )));
        }
        total_to_screen += list.len();
        stage_prepared.push(list);
    }

    Ok(PreparedStageCandidates {
        stage_prepared,
        total_to_screen,
        unknown_strategy_pairs,
        native_strategy_pairs,
        inferred_strategy_pairs,
        excluded_pairs,
    })
}

/// Round 1: Candidate-parallel coarse CRN screening (each worker reuses one Session
/// across all `screen_samples` of a candidate, with fair per-stage budget slices).
fn screen_stage_candidates(
    env: &SearchEnv<'_>,
    mut stage_prepared: Vec<Vec<(Pair, Actor, bool)>>,
    total_to_screen: usize,
) -> SolveResult<(Vec<Vec<ScoredCandidate>>, usize)> {
    let done_counter = AtomicUsize::new(0);
    let chunk_size = (env.workers * 2).max(4);
    let mut stage_screened: Vec<Vec<ScoredCandidate>> = Vec::with_capacity(env.stages.len());
    let mut screened_total = 0usize;

    for (s, stage) in env.stages.iter().enumerate() {
        let role = Role {
            stage: stage.stage,
            position: 0,
            rival: false,
        };
        let stage_budget_end = 0.55 * (s + 1) as f64 / env.stages.len() as f64;
        let baseline_count = stage_prepared[s].iter().filter(|(_, _, b)| *b).count();
        let min_rows = baseline_count.max(12);
        let mut rows = Vec::with_capacity(stage_prepared[s].len());
        let mut pending = std::mem::take(&mut stage_prepared[s]).into_iter();
        loop {
            env.ctx.check()?;
            let chunk: Vec<(Pair, Actor, bool)> = pending.by_ref().take(chunk_size).collect();
            if chunk.is_empty() {
                break;
            }
            let has_baseline = chunk.iter().any(|(_, _, b)| *b);
            if !has_baseline && rows.len() >= min_rows && env.ctx.elapsed_fraction() > stage_budget_end
            {
                break;
            }
            let evaluated_chunk: Vec<ScoredCandidate> = chunk
                .into_par_iter()
                .map(|(pair, actor, _)| -> SolveResult<ScoredCandidate> {
                    let scores = sample_actor_serial(
                        env.ctx,
                        env.rules,
                        stage,
                        &actor,
                        0,
                        env.screen_samples,
                        |i| role.seed(env.s_seed, i),
                    )?;
                    let mean = mean_i32(&scores);
                    let max_score = scores.iter().copied().max().unwrap_or(0);
                    let d = done_counter.fetch_add(1, AtomicOrdering::Relaxed) + 1;
                    if d == 1 || d.is_multiple_of(4) || d == total_to_screen {
                        (env.progress)(json!({
                            "phase": "screening",
                            "label": format!("初筛候选组合 ({d}/{total_to_screen})"),
                            "done": d,
                            "total": total_to_screen,
                        }));
                    }
                    Ok(ScoredCandidate {
                        pair,
                        actor,
                        scores,
                        mean,
                        max_score,
                    })
                })
                .collect::<SolveResult<Vec<_>>>()?;
            screened_total += evaluated_chunk.len();
            rows.extend(evaluated_chunk);
        }
        rows.sort_unstable_by(|a, b| b.mean.total_cmp(&a.mean).then_with(|| a.pair.cmp(&b.pair)));
        stage_screened.push(rows);
    }

    Ok((stage_screened, screened_total))
}

/// Select refinement finalists per stage:
/// 1) always keep baseline slots;
/// 2) keep the top `elite_keep` highest-scoring screened candidates globally so strong
///    characters' top sub-variants are never crowded out by weak 1-memory characters;
/// 3) fill the remainder up to `refine_cap_per_stage` via character round-robin with
///    idol-card interleaving for cross-stage conflict and boss-sacrifice diversity.
fn select_refinement_pool(
    inv: &IndexedInventory,
    stage_screened: Vec<Vec<ScoredCandidate>>,
) -> (Vec<Vec<ScoredCandidate>>, usize) {
    let refine_cap_per_stage = 64usize;
    let elite_keep = 32usize;
    let mut stage_refined: Vec<Vec<ScoredCandidate>> = Vec::with_capacity(stage_screened.len());
    let mut total_to_refine = 0usize;

    for (s, rows) in stage_screened.into_iter().enumerate() {
        let mut keep = Vec::new();
        let mut keep_pairs = HashSet::new();
        let mut remaining = Vec::with_capacity(rows.len());
        for row in rows {
            let is_base = inv.baseline_board[s].contains(&Some(row.pair));
            if is_base && keep_pairs.insert(row.pair) {
                keep.push(row);
            } else {
                remaining.push(row);
            }
        }
        let target_keep = refine_cap_per_stage.max(keep.len());
        let elite_target = (keep.len() + elite_keep).min(target_keep);
        let mut by_char: HashMap<usize, Vec<ScoredCandidate>> = HashMap::new();
        let mut char_order: Vec<usize> = Vec::new();
        for row in remaining {
            if keep.len() < elite_target && keep_pairs.insert(row.pair) {
                keep.push(row);
                continue;
            }
            let cid = inv.char_ids[row.pair.main];
            if !by_char.contains_key(&cid) {
                char_order.push(cid);
            }
            by_char.entry(cid).or_default().push(row);
        }
        let mut queues: Vec<VecDeque<ScoredCandidate>> = char_order
            .into_iter()
            .map(|cid| {
                let list = by_char.remove(&cid).unwrap();
                interleave_by_key(list, |row| inv.idol_ids[row.pair.main])
            })
            .collect();
        while keep.len() < target_keep {
            let mut progressed = false;
            for q in &mut queues {
                if keep.len() >= target_keep {
                    break;
                }
                while let Some(row) = q.pop_front() {
                    if keep_pairs.insert(row.pair) {
                        keep.push(row);
                        progressed = true;
                        break;
                    }
                }
            }
            if !progressed {
                break;
            }
        }
        total_to_refine += keep.len();
        stage_refined.push(keep);
    }

    (stage_refined, total_to_refine)
}

/// Round 2: Wave-based candidate-parallel refinement on the same search stream.
/// Splitting into waves ensures partial budget timeouts keep completed waves instead
/// of discarding all refinement work, while keeping identical sample counts across pools.
fn refine_stage_candidates(
    env: &SearchEnv<'_>,
    stage_refined: &mut [Vec<ScoredCandidate>],
    total_to_refine: usize,
) -> SolveResult<(usize, usize)> {
    let mut effective_search_samples = env.screen_samples;
    let mut refined_total = 0usize;

    if env.refine_samples > env.screen_samples && env.ctx.elapsed_fraction() < 0.72 {
        let delta = env.refine_samples - env.screen_samples;
        let waves: Vec<(usize, usize)> = if delta > 10 {
            let mid = delta / 2;
            vec![
                (env.screen_samples, mid),
                (env.screen_samples + mid, delta - mid),
            ]
        } else {
            vec![(env.screen_samples, delta)]
        };
        let total_wave_steps = total_to_refine * waves.len();
        let refine_done = AtomicUsize::new(0);
        for (wave_start, wave_count) in waves {
            if env.ctx.elapsed_fraction() > 0.76 {
                break;
            }
            let mut wave_ok = true;
            let mut wave_extras: Vec<Vec<Vec<i32>>> = Vec::with_capacity(env.stages.len());
            for (s, stage) in env.stages.iter().enumerate() {
                if env.ctx.elapsed_fraction() > 0.78 {
                    wave_ok = false;
                    break;
                }
                let role = Role {
                    stage: stage.stage,
                    position: 0,
                    rival: false,
                };
                let extras = stage_refined[s]
                    .par_iter()
                    .map(|cand| -> SolveResult<Vec<i32>> {
                        let extra = sample_actor_serial(
                            env.ctx,
                            env.rules,
                            stage,
                            &cand.actor,
                            wave_start,
                            wave_count,
                            |i| role.seed(env.s_seed, i),
                        )?;
                        let d = refine_done.fetch_add(1, AtomicOrdering::Relaxed) + 1;
                        if d == 1 || d.is_multiple_of(4) || d == total_wave_steps {
                            (env.progress)(json!({
                                "phase": "refining",
                                "label": format!("精筛高分组合 ({d}/{total_wave_steps})"),
                                "done": d,
                                "total": total_wave_steps,
                            }));
                        }
                        Ok(extra)
                    })
                    .collect::<SolveResult<Vec<_>>>()?;
                wave_extras.push(extras);
            }
            if !wave_ok {
                break;
            }
            for (s, extras) in wave_extras.into_iter().enumerate() {
                for (cand, extra) in stage_refined[s].iter_mut().zip(extras) {
                    cand.scores.extend(extra);
                    cand.mean = mean_i32(&cand.scores);
                    cand.max_score = cand.scores.iter().copied().max().unwrap_or(0);
                }
            }
            effective_search_samples = wave_start + wave_count;
            refined_total = total_to_refine;
        }
    }
    for list in stage_refined.iter_mut() {
        list.sort_unstable_by(|a, b| b.mean.total_cmp(&a.mean).then_with(|| a.pair.cmp(&b.pair)));
    }

    Ok((effective_search_samples, refined_total))
}

fn sample_rival_search_scores(
    env: &SearchEnv<'_>,
    rival_teams: &[PvpTeam],
    effective_search_samples: usize,
) -> SolveResult<Vec<Vec<Vec<i32>>>> {
    let mut rival_stage_scores = Vec::with_capacity(env.stages.len());
    for stage in env.stages {
        let team = find_team(rival_teams, stage.stage)?;
        let mut slots_scores = Vec::new();
        for (pos, slot) in team.slots.iter().enumerate() {
            let Some(slot) = slot else { continue };
            let actor = prepare_slot_actor(env.rules, stage, slot)?;
            let role = Role {
                stage: stage.stage,
                position: pos,
                rival: true,
            };
            let scores = sample_actor_range(
                env.ctx,
                env.rules,
                stage,
                &actor,
                0,
                effective_search_samples,
                |i| role.seed(env.s_seed, i),
            )?;
            slots_scores.push(scores);
        }
        rival_stage_scores.push(slots_scores);
    }
    Ok(rival_stage_scores)
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

pub(crate) fn run(
    manager: Arc<MasterManager>,
    raw_request: Value,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: ProgressFn<'_>,
) -> PilotResult<Value> {
    let start = Instant::now();
    if cancelled() {
        return Err(PilotError::Cancelled);
    }
    let hash = request_master_hash(&raw_request)?;
    let master = manager.contest_master(&hash)?;
    if cancelled() {
        return Err(PilotError::Cancelled);
    }
    let req = unpack_request(raw_request)?;
    run_with_master(master, req, start, cancelled, progress).map_err(SolveError::into_pilot_error)
}

fn run_with_master(
    master: Arc<Master>,
    req: OptimizeRequest,
    start: Instant,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: ProgressFn<'_>,
) -> SolveResult<Value> {
    if !(1..=4096).contains(&req.samples) {
        return Err("samples must be 1..=4096".into());
    }
    if !(1..=64).contains(&req.threads) {
        return Err("threads must be 1..=64".into());
    }
    if !(1..=600_000).contains(&req.budget_ms) {
        return Err("budgetMs must be 1..=600000".into());
    }
    if !(4..=1024).contains(&req.pair_limit) {
        return Err("pairLimit must be 4..=1024".into());
    }

    let objective = match req.objective.as_str() {
        "season_score" => Objective::SeasonScore,
        "rival_win_rate" => Objective::RivalWinRate,
        other => {
            return Err(SolveError::Message(format!(
                "unknown optimize objective: {other}"
            )))
        }
    };
    let target_rival_slot = match objective {
        Objective::SeasonScore => None,
        Objective::RivalWinRate => {
            let slot = req.rival.as_deref().unwrap_or("high");
            if !matches!(slot, "high" | "middle" | "low") {
                return Err("rival must be high, middle or low".into());
            }
            Some(slot.to_owned())
        }
    };

    if req.snapshot.battle.is_some() {
        return Err("a completed battle is not a lineup preview".into());
    }
    let rules = req
        .snapshot
        .rules
        .as_ref()
        .ok_or("contest snapshot missing rules")?;
    let own = req
        .snapshot
        .own
        .as_ref()
        .ok_or("contest snapshot missing own unit")?;
    if rules.master_hash.is_empty() || master.master_version() != Some(rules.master_hash.as_str()) {
        return Err("contest masterHash differs from the loaded master pack".into());
    }
    if rules.app_version.is_empty()
        || rules.config_id.is_empty()
        || master.row("ExamSetting", &rules.exam_setting_id).is_null()
    {
        return Err("missing contest version, config or exam setting".into());
    }
    if rules.search_version != "V2" {
        return Err(SolveError::Message(format!(
            "unsupported native auto search {}",
            rules.search_version
        )));
    }

    let stages = ordered_stages(rules)?;
    let support = own
        .support_bonus_permyriad
        .filter(|&v| v >= 0)
        .ok_or("includeMemories preview requires own.supportBonusPermyriad")?;
    let curves = stages
        .iter()
        .map(|s| Curve::new(s, support))
        .collect::<R<Vec<_>>>()?;
    let inv = IndexedInventory::build(own, &stages, &req.pair_strategies)?;
    inv.validate_board(&stages, &inv.baseline_board, true)?;
    let baseline_complete = inv.validate_board(&stages, &inv.baseline_board, false).is_ok();

    // Collect valid rivals if present.
    let mut complete_rivals: Vec<&PvpRival> = Vec::new();
    for rival in &req.snapshot.rivals {
        if matches!(rival.slot.as_str(), "high" | "middle" | "low")
            && !complete_rivals.iter().any(|r| r.slot == rival.slot)
            && rival
                .teams
                .as_deref()
                .is_some_and(|t| validate_rival_teams(&stages, t))
        {
            complete_rivals.push(rival);
        }
    }
    let target_rival = match &target_rival_slot {
        Some(slot) => Some(
            *complete_rivals
                .iter()
                .find(|r| r.slot == *slot)
                .ok_or_else(|| {
                    format!("缺少对手 {slot} 的完整阵容，请先在竞技场对手列表页面重试")
                })?,
        ),
        None => None,
    };

    let ai = NativeAuto::load(&master)?;
    let ctx = Context {
        master: Arc::clone(&master),
        ai,
        start,
        deadline: start + Duration::from_millis(req.budget_ms),
        cancelled,
    };
    ctx.check()?;

    progress(json!({
        "phase": "prescreening",
        "label": "分析记忆库与候选组合",
        "done": 0,
        "total": 1,
    }));

    // Stage 1: Analytical pre-screening.
    let shortlist = build_shortlist(
        &inv,
        &stages,
        &curves,
        &own.conversions,
        &master,
        req.pair_limit,
        !req.allow_inferred_strategy,
    );

    let s_seed = search_seed(req.seed);
    let screen_samples = req.samples.clamp(1, 12);
    let refine_samples = req
        .samples
        .min(32)
        .min(MAX_RIVAL_SEARCH_SAMPLES)
        .max(screen_samples);

    let workers = req.threads.max(1);
    let pool_executor = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .stack_size(8 * 1024 * 1024)
        .build()
        .map_err(|e| format!("contest optimize workers: {e}"))?;

    let search_env = SearchEnv {
        ctx: &ctx,
        rules,
        own,
        stages: &stages,
        curves: &curves,
        inv: &inv,
        master: &master,
        allow_inferred_strategy: req.allow_inferred_strategy,
        s_seed,
        screen_samples,
        refine_samples,
        workers,
        progress,
    };

    let (
        finalists,
        target_rival_search_ready,
        effective_search_samples,
        unknown_strategy_pairs,
        native_strategy_pairs,
        inferred_strategy_pairs,
        excluded_pairs,
        screened_total,
        refined_total,
    ) = pool_executor.install(|| -> SolveResult<_> {
        let prep = prepare_stage_candidates(&search_env, &shortlist)?;
        let (stage_screened, screened_total) =
            screen_stage_candidates(&search_env, prep.stage_prepared, prep.total_to_screen)?;
        let (mut stage_refined, total_to_refine) = select_refinement_pool(&inv, stage_screened);
        let (effective_search_samples, refined_total) =
            refine_stage_candidates(&search_env, &mut stage_refined, total_to_refine)?;

        // Stage 3: Global formation assignment.
        progress(json!({
            "phase": "assigning",
            "label": "求解全局最优三舞台编成",
            "done": 0,
            "total": 1,
        }));

        let boards = match (objective, target_rival) {
            (Objective::SeasonScore, _) => assign_season_score(
                &ctx,
                &inv,
                &stages,
                &stage_refined,
                effective_search_samples,
                rules.exam_battle_first_rank_bonus_permil,
            )?,
            (Objective::RivalWinRate, Some(rival)) => {
                let rival_stage_scores = sample_rival_search_scores(
                    &search_env,
                    rival.teams.as_deref().unwrap(),
                    effective_search_samples,
                )?;
                assign_rival_win_rate(
                    &ctx,
                    &inv,
                    &stages,
                    &stage_refined,
                    &rival_stage_scores,
                    effective_search_samples,
                    rules.exam_battle_first_rank_bonus_permil,
                )?
            }
            (Objective::RivalWinRate, None) => unreachable!(),
        };

        Ok((
            boards,
            target_rival.is_some(),
            effective_search_samples,
            prep.unknown_strategy_pairs,
            prep.native_strategy_pairs,
            prep.inferred_strategy_pairs,
            prep.excluded_pairs,
            screened_total,
            refined_total,
        ))
    })?;

    if !baseline_complete && finalists.is_empty() {
        let hint = if !inv.allow_same_character {
            "（当前赛季禁止同角色跨舞台，请确认记忆库中满足各舞台类型且互不冲突的角色与偶像卡数量足够）"
        } else {
            "（请确认记忆库中满足各舞台类型且偶像卡与记忆不重复的组合足够）"
        };
        return Err(SolveError::Message(format!(
            "无法为所有舞台凑出满足跨舞台约束的完整合法编成{hint}"
        )));
    }

    // Stage 4: Independent full-precision paired re-evaluation on `req.seed` & `req.samples`.
    let mut candidate_boards: Vec<Board> = Vec::with_capacity(finalists.len() + 1);
    let mut seen_boards: HashSet<Board> = HashSet::new();
    seen_boards.insert(canonical_members(inv.baseline_board));
    candidate_boards.push(inv.baseline_board);
    for b in finalists {
        let aligned = align_board_positions(&inv.baseline_board, &b, &stages);
        if seen_boards.insert(canonical_members(aligned)) {
            candidate_boards.push(aligned);
        }
    }

    let total_reeval = candidate_boards.len();
    let (evaluated, rival_comparisons, cache) = pool_executor.install(|| -> SolveResult<_> {
        let mut cache = ReevalCache::new(&ctx, rules, req.seed, req.samples);

        // Pre-evaluate all complete rivals so both baseline & finalists share exact CRN.
        let mut rival_cols_list: Vec<(&PvpRival, Vec<TeamCols>)> =
            Vec::with_capacity(complete_rivals.len());
        for &rival in &complete_rivals {
            ctx.check()?;
            let cols = cache.eval_rival_teams(&stages, rival.teams.as_deref().unwrap())?;
            rival_cols_list.push((rival, cols));
        }

        let target_cols = target_rival.and_then(|tr| {
            rival_cols_list
                .iter()
                .find(|(r, _)| r.slot == tr.slot)
                .map(|(_, cols)| cols.as_slice())
        });

        let env = ReevalEnv {
            inv: &inv,
            stages: &stages,
            curves: &curves,
            conversions: &own.conversions,
            master: &master,
            allow_inferred: req.allow_inferred_strategy,
            target_rival_cols: target_cols,
            bonus_permil: rules.exam_battle_first_rank_bonus_permil,
        };
        let mut evaluated = Vec::with_capacity(candidate_boards.len());
        for (idx, board) in candidate_boards.into_iter().enumerate() {
            ctx.check()?;
            progress(json!({
                "phase": "reevaluating",
                "label": format!("独立复评编成方案 ({}/{total_reeval})", idx + 1),
                "done": idx + 1,
                "total": total_reeval,
            }));
            inv.validate_board(&stages, &board, idx == 0)?;
            let ev = evaluate_board_full(&mut cache, &env, board)?;
            evaluated.push(ev);
        }
        Ok((evaluated, rival_cols_list, cache))
    })?;

    ctx.check()?;

    // Select winner strictly from independent re-evaluation; never regress below a valid baseline.
    let baseline_eval = &evaluated[0];
    let mut best_idx = 0usize;
    for (idx, cand) in evaluated.iter().enumerate().skip(1) {
        let better = if !baseline_complete && best_idx == 0 {
            true
        } else {
            match objective {
                Objective::SeasonScore => {
                    let best = &evaluated[best_idx];
                    cand.total_with_bonus_mean > best.total_with_bonus_mean + 1e-6
                        || ((cand.total_with_bonus_mean - best.total_with_bonus_mean).abs() <= 1e-6
                            && cand.total_mean > best.total_mean + 1e-6)
                }
                Objective::RivalWinRate => cand.target_outcome > evaluated[best_idx].target_outcome,
            }
        };
        if better {
            best_idx = idx;
        }
    }
    let improved = best_idx != 0;
    let best_eval = &evaluated[best_idx];
    inv.validate_board(&stages, &best_eval.board, false)?;

    let rival_rows = build_rival_comparison_rows(
        &stages,
        &rival_comparisons,
        &cache,
        baseline_eval,
        best_eval,
        req.samples,
        rules.exam_battle_first_rank_bonus_permil,
    )?;
    let alternatives = build_alternatives_json(
        &master,
        &stages,
        &evaluated,
        best_idx,
        objective,
        &cache,
        req.samples,
    );

    let strategy_source = if inferred_strategy_pairs == 0 {
        "native"
    } else if native_strategy_pairs > 0 {
        "mixed"
    } else {
        "inferred"
    };

    let baseline_json = formation_json(&master, &stages, baseline_eval, &cache, None);
    let recommended_json =
        formation_json(&master, &stages, best_eval, &cache, Some(baseline_eval));

    let mut out = json!({
        "mode": "optimize_formation",
        "objective": req.objective,
        "targetRival": target_rival_slot,
        "masterHash": rules.master_hash,
        "configId": rules.config_id,
        "experimental": true,
        "improved": improved,
        "seed": req.seed,
        "samples": req.samples,
        "searchSeed": s_seed,
        "searchSamples": screen_samples,
        "refineSamples": effective_search_samples,
        "elapsedMs": start.elapsed().as_millis() as u64,
        "inventoryCount": inv.memories.len(),
        "allowSameCharacter": inv.allow_same_character,
        "totalLegalPairs": shortlist.total_legal_pairs,
        "screenedPairs": screened_total,
        "refinedPairs": refined_total,
        "reevaluatedFormations": evaluated.len(),
        "strategySource": strategy_source,
        "unknownStrategyPairs": unknown_strategy_pairs,
        "inferredStrategyPairs": inferred_strategy_pairs,
        "excludedPairs": excluded_pairs,
        "baseline": baseline_json,
        "recommended": recommended_json,
        "scoreDelta": best_eval.total_mean - baseline_eval.total_mean,
        "scoreWithBonusDelta": best_eval.total_with_bonus_mean - baseline_eval.total_with_bonus_mean,
        "powerDelta": best_eval.total_power - baseline_eval.total_power,
        "changedSlots": recommended_json["changedSlots"],
        "rivals": rival_rows,
        "alternatives": alternatives,
    });

    if target_rival_search_ready {
        if let (Some(bo), Some(ro)) = (baseline_eval.target_outcome, best_eval.target_outcome) {
            out["baselineWins"] = json!(bo.wins);
            out["baselineWinRate"] = json!(bo.wins as f64 / req.samples as f64);
            out["wins"] = json!(ro.wins);
            out["winRate"] = json!(ro.wins as f64 / req.samples as f64);
        }
    }

    Ok(out)
}
