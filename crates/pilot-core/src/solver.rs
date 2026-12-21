use std::sync::{Arc, Mutex};

use engine_bench::policy::{decide_action, ObsTracker, PimcConfig};
use engine_core::{
    search, Engine, OpenBoardSnapshot, OpenCard, OpenDrink, OpenGnrpaSession, OpenGrowEffect,
    OpenItem, OpenStatusCounters, OpenSupportCard, SearchObjective, SolveOptions,
};
use pilot_protocol::ExamSessionSummary;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::error::{PilotError, PilotResult};
use crate::master::MasterManager;

/// Matches `engine_bench::policy::PUBLIC_TAPE_START` for deterministic PIMC worlds.
const PUBLIC_TAPE_START: u32 = 0x574f_524c;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamSolveRequest {
    /// Solver mode: `"seedlock-fast"` (default Zero-NN), `"open-gnrpa"` (full-info board), or `"ismcts"`.
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_budget_ms")]
    pub budget_ms: u64,
    #[serde(default = "default_threads")]
    pub threads: usize,
    /// Full opening JSON for open-information GNRPA / board replay.
    #[serde(default)]
    pub opening_json: Option<Value>,
    /// Public/full observation JSON for `seedlock-fast`.
    #[serde(default)]
    pub obs: Option<Value>,
    /// Loadout JSON for `seedlock-fast`.
    #[serde(default)]
    pub loadout: Option<Value>,
    /// Optional target score for minimum-stamina search (`Some(t)` with `t > 0` activates `SearchObjective::TargetScore`).
    #[serde(default)]
    pub target_score: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveExamStepOptions {
    /// `"open-gnrpa"` (default, direct live-memory full-info board without seed scanning),
    /// `"seedlock-fast"` (locks seed & reuses clairvoyant plan across turns), or `"ismcts"`.
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_budget_ms")]
    pub budget_ms: u64,
    #[serde(default = "default_threads")]
    pub threads: usize,
    #[serde(default)]
    pub reset_session: bool,
    /// Optional target score (`> 0` activates `SearchObjective::TargetScore` to minimize stamina once achieved).
    #[serde(default)]
    pub target_score: Option<i32>,
    /// Whether to include drinks in the open-information search (`Some(false)` omits drinks for drink-free planning).
    #[serde(default)]
    pub use_drinks: Option<bool>,
    /// Optional 0-based live drink slot indices to reserve/exclude from solver search and execution
    /// (e.g., conserving the top-2 drinks during H.I.F Round 1 while planning cleanly around surplus slots).
    #[serde(default)]
    pub excluded_drink_slots: Vec<usize>,
}

impl Default for LiveExamStepOptions {
    fn default() -> Self {
        Self {
            mode: default_mode(),
            budget_ms: default_budget_ms(),
            threads: default_threads(),
            reset_session: false,
            target_score: None,
            use_drinks: None,
            excluded_drink_slots: Vec::new(),
        }
    }
}

impl LiveExamStepOptions {
    pub fn resolve_objective(&self) -> SearchObjective {
        match self.target_score {
            Some(t) if t > 0 => SearchObjective::target_score(t),
            _ => SearchObjective::MaxScore,
        }
    }
}

/// Validates `LiveExamStepOptions` before entering solver/fallback paths so invalid option
/// combinations fail loudly instead of being swallowed into a fallback decision.
pub fn validate_live_exam_step_options(opts: &LiveExamStepOptions) -> PilotResult<()> {
    if opts.mode == "ismcts" && opts.target_score.is_some_and(|t| t > 0) {
        return Err(PilotError::Solver(
            "mode `ismcts` does not support `targetScore`; use `open-gnrpa` or `auto`".into(),
        ));
    }
    Ok(())
}

fn default_mode() -> String {
    "open-gnrpa".into()
}
fn default_budget_ms() -> u64 {
    350
}
fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8)
        .min(16)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamSolveResult {
    pub mode: String,
    pub source: String,
    pub action: Value,
    pub expected_score: Option<f64>,
    pub elapsed_ms: f64,
    pub rollouts: usize,
    pub seed_locked: bool,
    pub raw: Value,
}

#[derive(Default)]
struct ExamSessionState {
    session_key: Option<String>,
    mode: String,
    tracker: ObsTracker,
    loadout: Option<Value>,
    last_use_drinks: Option<bool>,
    last_excluded_drink_slots: Vec<usize>,
    /// Upstream full-information Open-GNRPA session (one-shot solve + 0ms replay + drift auto-replan).
    open_session: OpenGnrpaSession,
    // Passive replay of the last solution, indexed by the upstream queue length.
    forecast: Vec<ForecastMove>,
    rng: u32,
    step_count: usize,
    last_turn: i32,
    last_action: Value,
    last_source: String,
    expected_score: Option<f64>,
    last_elapsed_ms: f64,
    total_compute_ms: f64,
    last_rollouts: usize,
    seed_locked: bool,
    last_meta: Value,
}

impl ExamSessionState {
    fn reset(&mut self) {
        *self = Self {
            rng: PUBLIC_TAPE_START,
            mode: "open-gnrpa".into(),
            ..Self::default()
        };
    }

    /// Syncs cached blind-solver `loadout` and `tracker` against the current `use_drinks` flag
    /// and reserved `excluded_slots`. Changing either invalidates `tracker` (clearing stale drinks
    /// inside `seed_tracker.locked_engine`) and refreshes `loadout` from `fresh_loadout`.
    fn sync_blind_loadout(
        &mut self,
        fresh_loadout: Value,
        use_drinks: bool,
        excluded_slots: &[usize],
    ) -> Value {
        if self.last_use_drinks != Some(use_drinks)
            || self.last_excluded_drink_slots.as_slice() != excluded_slots
        {
            self.tracker = ObsTracker::default();
            self.loadout = Some(fresh_loadout);
            self.last_use_drinks = Some(use_drinks);
            self.last_excluded_drink_slots = excluded_slots.to_vec();
        } else if self.loadout.is_none() {
            self.loadout = Some(fresh_loadout);
        }
        let mut loadout = self.loadout.clone().unwrap_or_else(|| json!({}));
        if !use_drinks {
            if let Some(obj) = loadout.as_object_mut() {
                obj.insert("drink_ids".into(), json!([]));
            }
        }
        loadout
    }

    fn summary(&self) -> ExamSessionSummary {
        ExamSessionSummary {
            active: self.session_key.is_some(),
            session_key: self.session_key.clone(),
            mode: if self.mode.is_empty() {
                "open-gnrpa".into()
            } else {
                self.mode.clone()
            },
            step_count: self.step_count,
            last_turn: self.last_turn,
            last_action: self.last_action.clone(),
            last_source: self.last_source.clone(),
            expected_score: self.expected_score,
            last_elapsed_ms: self.last_elapsed_ms,
            total_compute_ms: self.total_compute_ms,
            last_rollouts: self.last_rollouts,
            seed_locked: self.seed_locked,
            last_meta: self.last_meta.clone(),
        }
    }
}

/// Direct zero-FFI Rust bridge to `gakumas-engine` (`engine-core` + `engine-bench::seedlock`),
/// with a stateful `ExamSession` that preserves `ObsTracker` & `SeedTracker` across turns.
pub struct SolverService {
    master: Arc<MasterManager>,
    session: Arc<Mutex<ExamSessionState>>,
    summary: Arc<Mutex<ExamSessionSummary>>,
}

impl SolverService {
    pub fn new(master: Arc<MasterManager>) -> Self {
        let mut init = ExamSessionState::default();
        init.reset();
        let init_summary = init.summary();
        Self {
            master,
            session: Arc::new(Mutex::new(init)),
            summary: Arc::new(Mutex::new(init_summary)),
        }
    }

    pub fn reset_exam_session(&self) {
        if let Ok(mut guard) = self.session.lock() {
            guard.reset();
            if let Ok(mut sum) = self.summary.lock() {
                *sum = guard.summary();
            }
        }
    }

    pub fn exam_session_summary(&self) -> ExamSessionSummary {
        self.summary
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn record_fallback_decision(&self, turn: i32, action: Value, source: &str, reason: &str) {
        if let Ok(mut guard) = self.session.lock() {
            guard.last_turn = turn;
            guard.last_action = action;
            guard.last_source = source.to_string();
            guard.last_meta = json!({ "fallbackReason": reason });
            if let Ok(mut sum) = self.summary.lock() {
                *sum = guard.summary();
            }
        }
    }

    /// Stateless single-step solve using raw `obs` + `loadout` or `opening_json`.
    pub async fn solve_exam(&self, req: ExamSolveRequest) -> PilotResult<ExamSolveResult> {
        let master_mgr = Arc::clone(&self.master);
        tokio::task::spawn_blocking(move || solve_exam_blocking(&master_mgr, req))
            .await
            .map_err(|e| PilotError::Solver(format!("solver task join error: {e}")))?
    }

    /// Stateful live-exam step: converts the bridge's `exam_state` JSON into `UIObs v1` + `loadout`,
    /// calls `ObsTracker::observe` -> `decide_action` -> `ObsTracker::record_action` so `SeedTracker`
    /// locks and replays its clairvoyant plan across turns (or runs direct `open-gnrpa` on the live
    /// memory board), and validates the chosen action against live UI playability.
    pub async fn step_live_exam(
        &self,
        exam_state: Value,
        opts: LiveExamStepOptions,
    ) -> PilotResult<ExamSolveResult> {
        let master_mgr = Arc::clone(&self.master);
        let session = Arc::clone(&self.session);
        let summary = Arc::clone(&self.summary);
        tokio::task::spawn_blocking(move || {
            step_live_exam_blocking(&master_mgr, &session, &summary, exam_state, opts)
        })
        .await
        .map_err(|e| PilotError::Solver(format!("solver task join error: {e}")))?
    }
}

fn native_code_to_action(code: i64) -> Value {
    if code == -1 {
        json!(["end"])
    } else if code >= 0 {
        json!(["play", code])
    } else {
        json!(["drink", -2 - code])
    }
}

fn solve_exam_blocking(
    master_mgr: &MasterManager,
    req: ExamSolveRequest,
) -> PilotResult<ExamSolveResult> {
    let t0 = std::time::Instant::now();
    match req.mode.as_str() {
        "open-gnrpa" | "gnrpa" => {
            let master = master_mgr.master()?;
            let opening = req
                .opening_json
                .ok_or_else(|| PilotError::Solver("missing openingJson for open-gnrpa".into()))?;
            let bytes = serde_json::to_vec(&opening)?;
            let board = Engine::from_json(master, &bytes).map_err(PilotError::Solver)?;
            let objective = match req.target_score {
                Some(t) if t > 0 => SearchObjective::target_score(t),
                _ => SearchObjective::MaxScore,
            };
            let cell = search::gnrpa_solve_board_with_options(
                &board,
                SolveOptions {
                    budget_ms: req.budget_ms,
                    threads: req.threads.max(1),
                    level: 2,
                    inner_iter: 20,
                    seed: 1,
                    objective,
                },
                None,
            );
            let raw: Value = serde_json::to_value(&cell)?;
            let first_code = raw
                .get("actions")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_i64)
                .unwrap_or(-1);
            let action = native_code_to_action(first_code);
            let expected_score = extract_expected_score(&raw);
            let rollouts = raw.get("rollouts").and_then(Value::as_u64).unwrap_or(0) as usize;
            Ok(ExamSolveResult {
                mode: "open-gnrpa".into(),
                source: "open-gnrpa".into(),
                action,
                expected_score,
                elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
                rollouts,
                seed_locked: true,
                raw,
            })
        }
        _ => {
            let idx = master_mgr.bench_index()?;
            let obs = req
                .obs
                .ok_or_else(|| PilotError::Solver("missing obs for seedlock-fast".into()))?;
            let loadout = req
                .loadout
                .ok_or_else(|| PilotError::Solver("missing loadout for seedlock-fast".into()))?;
            let mut tracker = ObsTracker::default();
            let mut rng = PUBLIC_TAPE_START;
            let cfg = PimcConfig {
                mode: "seedlock-fast".into(),
                budget_ms: req.budget_ms,
                worlds: 0,
                threads: req.threads.max(1),
                level: 2,
                inner_iter: 20,
                nn: None,
                ..Default::default()
            };
            tracker.observe(&obs);
            let decision = decide_action(&idx, &obs, &loadout, &mut tracker, &mut rng, &cfg)
                .map_err(PilotError::Solver)?;
            tracker.record_action(&obs, &decision.action);
            let expected_score = extract_expected_score(&decision.meta);
            let seed_locked = tracker.seed_tracker.is_locked();
            Ok(ExamSolveResult {
                mode: "seedlock-fast".into(),
                source: decision_source("seedlock-fast", &decision.meta),
                action: decision.action.clone(),
                expected_score,
                elapsed_ms: decision.elapsed_ms,
                rollouts: decision.rollouts as usize,
                seed_locked,
                raw: json!({
                    "action": decision.action,
                    "meta": decision.meta,
                    "elapsedMs": decision.elapsed_ms,
                    "rollouts": decision.rollouts,
                    "earlyStop": decision.early_stop,
                    "seedLocked": seed_locked,
                    "candidates": tracker.seed_tracker.candidate_count(),
                }),
            })
        }
    }
}

// Replay the already selected moves once, without running another search. The public
// queue inspector exposes score/HP/plays/hand, but not RNG or the status counters.
struct ForecastMove {
    expected: Value,
    // One menu per selection, in the same order as the engine's pending queue.
    menus: Vec<Vec<IntrinsicBonus>>,
}

#[derive(Deserialize)]
struct IntrinsicBonus {
    guid: String,
    #[serde(default, rename = "_customLessonHitAdd")]
    hits: i32,
    #[serde(default, rename = "_customLessonValueAdd")]
    value: i32,
}

// The engine materializes intrinsic customization on play. A card that has
// never been played may not have it yet. Capture the applied amounts from the
// same simulated menu as the queued choice, never infer them from card IDs.
fn menu_bonuses(board: &Engine, code: i32, prefix: &[Vec<usize>]) -> Vec<IntrinsicBonus> {
    let Err(err) = board.clone().step_with_selects(code, prefix.to_vec()) else { return vec![] };
    let Some(menu) = err.strip_prefix("SELECT_REQUIRED ")
        .and_then(|s| serde_json::from_str::<Value>(s).ok()) else { return vec![] };
    menu["candidates"].as_array().into_iter().flatten()
        .filter_map(|c| IntrinsicBonus::deserialize(c).ok())
        .filter(|b| !b.guid.is_empty() && (b.hits != 0 || b.value != 0))
        .collect()
}

fn selection_candidates(
    cards: &[Value], forecast: &[ForecastMove], remaining: usize, pending: usize,
) -> Vec<OpenCard> {
    let bonuses = forecast.len().checked_sub(remaining + 1)
        .and_then(|i| forecast.get(i))
        .and_then(|m| m.menus.get(m.menus.len().checked_sub(pending)?));
    cards.iter().map(|row| {
        let mut card = live_card_to_open_card(row);
        // The bridge reports only in-exam growth. Normalize the comparison
        // copy, leaving live board simulation and the engine's identity checks intact.
        if let Some(b) = bonuses.and_then(|menu| menu.iter()
            .find(|b| Some(&b.guid) == card.guid.as_ref())) {
            card.lesson_hit_add += b.hits;
            card.lesson_value_add += b.value;
        }
        card
    }).collect()
}

fn forecast_plan(master: &Arc<engine_core::Master>, snap: &OpenBoardSnapshot, raw: &Value) -> Vec<ForecastMove> {
    let Ok((mut board, _)) = snap.build_engine(master) else { return vec![] };
    let mut forecast = Vec::new();
    for (i, action) in raw["actions"].as_array().into_iter().flatten().enumerate() {
        let Some(code) = action.as_i64() else { break };
        let picks = raw["selects"].get(i).filter(|s| !s.is_null()).cloned().unwrap_or(json!([]));
        let Ok(selects) = serde_json::from_value::<Vec<Vec<usize>>>(picks) else { break };
        let menus = (0..selects.len())
            .map(|j| menu_bonuses(&board, code as i32, &selects[..j]))
            .collect();
        let expected = json!({
            "randomState": board.rng, "block": board.block,
            "stanceType": match board.stance.ty {
                1 => "Concentration", 2 => "Preservation", 3 => "FullPower",
                4 => "OverPreservation", _ => "",
            },
            "stanceStep": board.stance.step,
            "statusValues": {
                "fullPowerPoint": board.full_power_point,
                "lessonBuff": board.status_value("concentration"),
                "parameterBuffTurn": board.status_turns("parameterBuff"),
                "lessonParameterMultiple": 1.0 + board.status_value("lessonParameterMultiple") as f64 / 1000.0,
            },
            "actionCode": code, "selects": selects,
        });
        forecast.push(ForecastMove { expected, menus });
        if board.step_with_selects(code as i32, selects).is_err() || board.is_finished() { break }
    }
    forecast
}

fn queued_expectation(sess: &ExamSessionState) -> Option<Value> {
    let queue = &sess.open_session;
    let (turn, score, stamina, plays) = queue.peek_next_expected_state()?;
    let (_, hand) = queue.peek_next_expected()?;
    let mut expected = json!({
        "currentTurn": turn, "score": score, "stamina": stamina, "remainingPlays": plays,
        "hand": hand, "remainingMoves": queue.remaining_planned_moves(),
    });
    if let Some(i) = sess.forecast.len().checked_sub(queue.remaining_planned_moves()) {
        if let Some(extra) = sess.forecast.get(i).and_then(|m| m.expected.as_object()) {
            expected.as_object_mut().unwrap().extend(extra.clone());
        }
    }
    Some(expected)
}

fn step_live_exam_blocking(
    master_mgr: &MasterManager,
    session_arc: &Mutex<ExamSessionState>,
    summary_arc: &Mutex<ExamSessionSummary>,
    exam_state: Value,
    opts: LiveExamStepOptions,
) -> PilotResult<ExamSolveResult> {
    validate_live_exam_step_options(&opts)?;
    if !exam_state
        .get("active")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(PilotError::Solver("exam is not active".into()));
    }
    let use_drinks = opts.use_drinks.unwrap_or(true);
    let target_score = opts.target_score.filter(|&t| t > 0);
    let idx = master_mgr.bench_index()?;
    let key = make_session_key(&exam_state);
    let current_turn = exam_state
        .get("currentTurn")
        .and_then(Value::as_i64)
        .unwrap_or(1) as i32;

    let publish_summary = |sess: &ExamSessionState| {
        if let Ok(mut sum) = summary_arc.lock() {
            *sum = sess.summary();
        }
    };
    let mut sess = session_arc
        .lock()
        .map_err(|_| PilotError::Solver("exam session mutex poisoned".into()))?;

    let need_reset = opts.reset_session
        || sess.session_key.as_deref() != Some(key.as_str())
        || (current_turn == 1 && sess.last_turn > 1);
    if need_reset {
        sess.reset();
        sess.session_key = Some(key);
        sess.mode = opts.mode.clone();
    }

    // Direct open-information GNRPA delegated to upstream `engine_core::OpenGnrpaSession`:
    // 1) Solves the entire remaining exam/lesson in one shot (`MaxScore` or `TargetScore`) and
    //    caches the verified `(actions, selects)` queue for 0ms/step replay.
    // 2) Automatically re-captures live memory & re-solves on drift or objective/drink-mode change.
    let select_active = exam_state
        .pointer("/selectOverlay/active")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_lesson_no_targets = exam_state
        .get("turnTargets")
        .and_then(Value::as_array)
        .map(|a| a.is_empty())
        .unwrap_or(true);
    let has_live_deck = exam_state
        .get("deck")
        .and_then(Value::as_array)
        .is_some();
    let open_gnrpa_enabled = has_live_deck
        && (matches!(opts.mode.as_str(), "open-gnrpa" | "gnrpa" | "auto")
            || (opts.mode == "seedlock-fast"
                && (is_lesson_no_targets || target_score.is_some())));

    let prior = queued_expectation(&sess);
    let mut open_failure = None;
    // 1a) Secondary card-selection modal (`selectOverlay`): consume pre-planned selects in 0ms.
    if open_gnrpa_enabled && select_active {
        let pending = sess.open_session.pending_select_count();
        let sel = exam_state.get("selectOverlay");
        let cards = sel
            .and_then(|s| s.get("cards"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let candidates = selection_candidates(
            cards, &sess.forecast, sess.open_session.remaining_planned_moves(), pending,
        );
        let min_k = sel.and_then(|s| s.get("min")).and_then(Value::as_u64).unwrap_or(1) as usize;
        let max_k = sel
            .and_then(|s| s.get("max"))
            .and_then(Value::as_u64)
            .unwrap_or(min_k as u64) as usize;
        if let Some(dec) = sess
            .open_session
            .step_select_with_candidates(&candidates, min_k, max_k)
        {
            let action = dec.action.to_wire_json();
            let source = dec.source.as_str().to_string();
            let expected_score = dec.expected_score.map(|v| v as f64);
            sess.step_count += 1;
            sess.last_turn = current_turn;
            sess.last_action = action.clone();
            sess.last_source = source.clone();
            sess.expected_score = expected_score;
            sess.last_elapsed_ms = dec.elapsed_ms;
            sess.last_rollouts = dec.rollouts as usize;
            sess.seed_locked = true;
            sess.last_meta = dec.raw.clone();
            publish_summary(&sess);
            return Ok(ExamSolveResult {
                mode: "open-gnrpa".into(),
                source,
                action,
                expected_score,
                elapsed_ms: dec.elapsed_ms,
                rollouts: dec.rollouts as usize,
                seed_locked: true,
                raw: dec.raw,
            });
        }
        open_failure = Some(if pending > 0 {
            "selection_mismatch: planned candidates no longer match".to_owned()
        } else {
            "no queued selection".to_owned()
        });
    }

    // 1b) Normal open-information turn step via upstream `OpenGnrpaSession`.
    let excluded_slots = &opts.excluded_drink_slots;
    if open_gnrpa_enabled && !select_active {
        let snap = live_exam_to_open_snapshot_with_exclusions(&exam_state, use_drinks, excluded_slots);
        let solve_opts = SolveOptions {
            budget_ms: opts.budget_ms.max(50),
            threads: opts.threads.max(1),
            level: 2,
            inner_iter: 20,
            seed: sess.rng.max(1),
            objective: opts.resolve_objective(),
        };
        match sess.open_session.step(&idx.master, &snap, &solve_opts) {
            Ok(mut dec) => {
                let wire_action = dec.action.to_wire_json();
                match validate_action_against_live_with_exclusions(
                    &wire_action,
                    &exam_state,
                    use_drinks,
                    excluded_slots,
                ) {
                    Ok(action) => {
                        if dec.raw["actions"].is_array() {
                            let forecast = std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
                                forecast_plan(&idx.master, &snap, &dec.raw)
                            )).unwrap_or_default();
                            sess.forecast = if forecast.len() == sess.open_session.remaining_planned_moves() + 1 {
                                forecast
                            } else { vec![] };
                            dec.raw["searchSeed"] = json!(solve_opts.seed);
                        }
                        if let Some(expected) = prior {
                            dec.raw["priorExpected"] = expected;
                            dec.raw["liveRemainingPlays"] = json!(snap.live_remaining_plays());
                        }
                        let source = dec.source.as_str().to_string();
                        let expected_score = dec.expected_score.map(|v| v as f64);
                        sess.step_count += 1;
                        sess.last_turn = current_turn;
                        sess.last_action = action.clone();
                        sess.last_source = source.clone();
                        sess.expected_score = expected_score;
                        sess.last_elapsed_ms = dec.elapsed_ms;
                        sess.total_compute_ms += dec.elapsed_ms;
                        sess.last_rollouts = dec.rollouts as usize;
                        sess.seed_locked = true;
                        sess.last_meta = dec.raw.clone();
                        publish_summary(&sess);
                        return Ok(ExamSolveResult {
                            mode: "open-gnrpa".into(),
                            source,
                            action,
                            expected_score,
                            elapsed_ms: dec.elapsed_ms,
                            rollouts: dec.rollouts as usize,
                            seed_locked: true,
                            raw: dec.raw,
                        });
                    }
                    Err(e) => {
                        open_failure = Some(format!("action_rejected: {wire_action}: {e}"));
                        tracing::warn!(
                            "open-gnrpa live UI rejected action {wire_action} on turn {current_turn}: {e}"
                        );
                        sess.open_session.invalidate();
                    }
                }
            }
            Err(e) => {
                open_failure = Some(e.clone());
                tracing::warn!("open-gnrpa solve failed on turn {current_turn}: {e}");
                sess.open_session.invalidate();
            }
        }
    }

    let (obs, fresh_loadout, drink_slot_map) =
        build_uobs_and_loadout_from_live_with_exclusions(&exam_state, sess.step_count, use_drinks, excluded_slots);
    let loadout = sess.sync_blind_loadout(fresh_loadout, use_drinks, excluded_slots);

    let mode = match opts.mode.as_str() {
        "ismcts" => "ismcts".to_string(),
        _ => "seedlock-fast".to_string(),
    };

    let cfg = PimcConfig {
        mode: mode.clone(),
        budget_ms: opts.budget_ms.max(50),
        worlds: 0,
        threads: opts.threads.max(1),
        level: 2,
        inner_iter: 20,
        nn: None,
        ..Default::default()
    };

    // Critical ObsTracker lifecycle (mirrors `engine-bench::runner`):
    // 1) `observe(&obs)` updates stamina/stance/FPP/turn-start gauges BEFORE `decide_action`
    // 2) `decide_action(...)` synchronizes `SeedTracker`, runs locked route or search
    // 3) `record_action(&obs, &action)` appends the chosen move to `SeedTracker`'s replay transcript!
    sess.tracker.observe(&obs);
    let mut rng = sess.rng.max(1);
    let decision = decide_action(&idx, &obs, &loadout, &mut sess.tracker, &mut rng, &cfg)
        .map_err(PilotError::Solver)?;
    sess.rng = rng;

    let mapped_action = map_obs_action_to_live(&decision.action, &drink_slot_map)?;
    let action = validate_action_against_live_with_exclusions(
        &mapped_action,
        &exam_state,
        use_drinks,
        excluded_slots,
    )?;
    sess.tracker.record_action(&obs, &decision.action);

    let expected_score = extract_expected_score(&decision.meta);
    let seed_locked = sess.tracker.seed_tracker.is_locked();
    let candidates = sess.tracker.seed_tracker.candidate_count();
    let source = decision_source(&mode, &decision.meta);

    let mut meta = decision.meta.clone();
    let mut raw = json!({
        "action": action,
        "meta": decision.meta,
        "elapsedMs": decision.elapsed_ms,
        "rollouts": decision.rollouts,
        "earlyStop": decision.early_stop,
        "seedLocked": seed_locked,
        "candidates": candidates,
        "stepIndex": sess.step_count + 1,
        "sessionKey": sess.session_key,
    });
    if let Some(reason) = open_failure {
        raw["fallbackReason"] = json!(reason);
        raw["priorExpected"] = json!(prior);
    }
    if let Some(ts) = target_score {
        tracing::warn!(
            "targetScore={ts} is not supported by `{mode}` fallback backend on turn {current_turn}"
        );
        if let Some(obj) = meta.as_object_mut() {
            obj.insert("targetScoreUnsupported".into(), Value::Bool(true));
        }
        if let Some(obj) = raw.as_object_mut() {
            obj.insert("targetScoreUnsupported".into(), Value::Bool(true));
        }
    }

    sess.step_count += 1;
    sess.last_turn = current_turn;
    sess.last_action = action.clone();
    sess.last_source = source.clone();
    sess.expected_score = expected_score;
    sess.last_elapsed_ms = decision.elapsed_ms;
    sess.total_compute_ms += decision.elapsed_ms;
    sess.last_rollouts = decision.rollouts as usize;
    sess.seed_locked = seed_locked;
    sess.last_meta = meta;
    publish_summary(&sess);

    Ok(ExamSolveResult {
        mode,
        source,
        action,
        expected_score,
        elapsed_ms: decision.elapsed_ms,
        rollouts: decision.rollouts as usize,
        seed_locked,
        raw,
    })
}

fn decision_source(default_mode: &str, meta: &Value) -> String {
    if let Some(sub) = meta.get("mode").and_then(Value::as_str) {
        if !sub.is_empty() {
            return format!("{default_mode}:{sub}");
        }
    }
    if let Some(cause) = meta.get("publicCause").and_then(Value::as_str) {
        if !cause.is_empty() {
            return format!("{default_mode}:public({cause})");
        }
    }
    default_mode.to_string()
}

fn extract_expected_score(meta: &Value) -> Option<f64> {
    meta.get("planScore")
        .or_else(|| meta.get("witnessScore"))
        .or_else(|| meta.get("expectedScore"))
        .or_else(|| meta.get("bestScore"))
        .or_else(|| meta.get("score"))
        .or_else(|| meta.get("meanScore"))
        .and_then(Value::as_f64)
}

pub(crate) fn make_session_key(exam: &Value) -> String {
    let seed = exam.get("seed").and_then(Value::as_u64).unwrap_or(0);
    let prod = exam
        .get("produceId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let setting = exam
        .get("settingId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let step = exam
        .get("stepType")
        .and_then(Value::as_str)
        .unwrap_or("");
    let limit = exam.get("limitTurn").and_then(Value::as_i64).unwrap_or(0);
    format!("{seed}:{prod}:{setting}:{step}:{limit}")
}

fn map_plan_num(plan_type: &str) -> i32 {
    if plan_type.contains("Plan1") || plan_type.eq_ignore_ascii_case("sense") {
        1
    } else if plan_type.contains("Plan2") || plan_type.eq_ignore_ascii_case("logic") {
        2
    } else if plan_type.contains("Plan3") || plan_type.eq_ignore_ascii_case("anomaly") {
        3
    } else {
        1
    }
}

fn map_step_to_round_and_obs(step_type: &str) -> (&'static str, &'static str) {
    if step_type.contains("Final") {
        ("final", "AUDITION_FINAL")
    } else if step_type.contains("Mid2") {
        ("mid2", "AUDITION_MID2")
    } else {
        ("mid1", "AUDITION_MID1")
    }
}

fn infer_lesson_attr(step_type: &str, status_type: &str) -> i32 {
    if step_type.contains("Dance") || status_type.eq_ignore_ascii_case("Dance") {
        2
    } else if step_type.contains("Visual") || status_type.eq_ignore_ascii_case("Visual") {
        3
    } else {
        1
    }
}

fn live_card_to_uobs(c: &Value) -> Value {
    let id = c.get("id").and_then(Value::as_str).unwrap_or("");
    let u = c.get("upgradeCount").and_then(Value::as_i64).unwrap_or(0);
    let mut m = Map::new();
    m.insert("id".into(), Value::String(id.to_string()));
    if u != 0 {
        m.insert("u".into(), Value::from(u));
    }
    if let Some(arr) = c.get("customizeGrowEffectIds").and_then(Value::as_array) {
        let grows: Vec<Value> = arr
            .iter()
            .filter_map(|v| {
                v.as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| Value::String(s.to_string()))
            })
            .collect();
        if !grows.is_empty() {
            m.insert("g".into(), Value::Array(grows));
        }
    }
    Value::Object(m)
}

/// Format matching `engine_bench::problem::parse_loadout_card` (`id` + `u`/`current_upgrade_count`).
fn live_card_to_loadout(c: &Value) -> Value {
    let id = c.get("id").and_then(Value::as_str).unwrap_or("");
    let u = c.get("upgradeCount").and_then(Value::as_i64).unwrap_or(0);
    let mut m = Map::new();
    m.insert("id".into(), Value::String(id.to_string()));
    if u != 0 {
        m.insert("u".into(), Value::from(u));
        m.insert("current_upgrade_count".into(), Value::from(u));
    }
    Value::Object(m)
}

fn live_card_to_open_card(c: &Value) -> OpenCard {
    let id = c.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let guid = c
        .get("guid")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let name = c
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let upgrade_count = c.get("upgradeCount").and_then(Value::as_i64).unwrap_or(0) as i32;
    let base_upgrade_count = c.get("baseUpgradeCount").and_then(Value::as_i64).map(|v| v as i32);
    let effect_upgrade_levels = c
        .get("effectUpgradeLevels")
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    let is_move_effect_used_in_turn = c
        .get("isMoveEffectUsedInTurn")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let customize_count = c.get("customizeCount").and_then(Value::as_i64).unwrap_or(0) as i32;
    let fixed_deck_order = c.get("fixedDeckOrder").and_then(Value::as_i64).unwrap_or(0) as i32;
    let extract_str_list = |key: &str| -> Vec<String> {
        c.get(key)
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let customize_grow_effect_ids = extract_str_list("customizeGrowEffectIds");
    let dynamic_grow_effect_ids = extract_str_list("dynamicGrowEffectIds");
    let dynamic_grow_effects: Vec<OpenGrowEffect> = c
        .get("dynamicGrowEffects")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|g| {
                    let id = g.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                    let effect_type = g
                        .get("effectType")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let value = g.get("value").and_then(Value::as_i64).unwrap_or(0) as i32;
                    if id.is_empty() && effect_type.is_empty() {
                        None
                    } else {
                        Some(OpenGrowEffect {
                            id,
                            effect_type,
                            value,
                        })
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let support_upgrade_ids = extract_str_list("supportUpgradeIds");
    let raw_lesson_val = c
        .get("lessonValueAdd")
        .and_then(Value::as_i64)
        .map(|v| v as i32);
    let raw_lesson_hit = c
        .get("lessonHitAdd")
        .and_then(Value::as_i64)
        .map(|v| v as i32);
    let (mut lesson_value_add, mut lesson_hit_add) = (
        raw_lesson_val.unwrap_or(0),
        raw_lesson_hit.unwrap_or(0),
    );
    if (raw_lesson_val.is_none() || raw_lesson_hit.is_none()) && !dynamic_grow_effects.is_empty() {
        let mut derived_val = 0i32;
        let mut derived_hit = 0i32;
        for g in &dynamic_grow_effects {
            let eff_kind = g
                .effect_type
                .strip_prefix("ProduceCardGrowEffectType_")
                .unwrap_or(&g.effect_type);
            match eff_kind {
                "LessonAdd" => derived_val += g.value,
                "LessonReduce" => derived_val -= g.value,
                "LessonCountAdd" => derived_hit += g.value,
                "LessonCountReduce" => derived_hit -= g.value,
                _ => {}
            }
        }
        if raw_lesson_val.is_none() {
            lesson_value_add = derived_val;
        }
        if raw_lesson_hit.is_none() {
            lesson_hit_add = derived_hit;
        }
    }
    let playable = c.get("playable").and_then(Value::as_bool);
    OpenCard {
        id,
        guid,
        name,
        upgrade_count,
        base_upgrade_count,
        effect_upgrade_levels,
        is_move_effect_used_in_turn,
        customize_count,
        customize_grow_effect_ids,
        dynamic_grow_effect_ids,
        dynamic_grow_effects,
        support_upgrade_ids,
        growth_progress: c.get("growthProgress").and_then(|p| {
            let id = p.get("id")?.as_str().filter(|s| !s.is_empty())?;
            let count = |key: &str| p.get(key)?.as_u64()?.try_into().ok();
            Some(engine_core::OpenGrowthProgress {
                id: id.to_owned(),
                phase_count: count("phaseCount"),
                spend_count: count("spendCount"),
            })
        }),
        lesson_value_add,
        lesson_hit_add,
        fixed_deck_order,
        playable,
    }
}

// The bridge's LimitTurn stays at the original duration after a turn extension.
// RemainTurn includes the current turn. Keep the original limit in the session
// key so a granted turn doesn't discard the cached plan.
fn live_turn_limit(exam: &Value) -> i32 {
    let base = exam["limitTurn"].as_i64().unwrap_or(12).max(1) as i32;
    match (exam["currentTurn"].as_i64(), exam["remainTurn"].as_i64()) {
        (Some(turn @ 1..=128), Some(left @ 1..=128))
            if exam["active"] == true && exam["isInProgress"] == true =>
        {
            base.max((turn + left - 1) as i32)
        }
        _ => base,
    }
}

/// Thin adapter converting the C# bridge's live `exam_state` JSON into upstream
/// [`engine_core::OpenBoardSnapshot`]. When `use_drinks` is `false`, `drinks` is left empty so
/// the solver plans drink-free with zero drink branching overhead.
pub fn live_exam_to_open_snapshot(exam: &Value, use_drinks: bool) -> OpenBoardSnapshot {
    live_exam_to_open_snapshot_with_exclusions(exam, use_drinks, &[])
}

/// Converts live `exam_state` into [`engine_core::OpenBoardSnapshot`] while masking any
/// 0-based `excluded_drink_slots` as empty/unusable slots so slot indices stay aligned and
/// Turn 1's plan never depends on reserved drinks.
pub fn live_exam_to_open_snapshot_with_exclusions(
    exam: &Value,
    use_drinks: bool,
    excluded_drink_slots: &[usize],
) -> OpenBoardSnapshot {
    let str_field = |k: &str| -> String {
        exam.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let i32_field = |k: &str, default: i32| -> i32 {
        exam.get(k).and_then(Value::as_i64).map(|v| v as i32).unwrap_or(default)
    };
    let map_zone = |key: &str| -> Vec<OpenCard> {
        exam.get(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().map(live_card_to_open_card).collect())
            .unwrap_or_default()
    };

    let step_type = str_field("stepType");
    let missing_target = if step_type.contains("Lesson") { "unknown" } else { "vocal" };
    let turn_targets: Vec<String> = exam
        .get("turnTargets")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|t| {
                    t.get("type")
                        .and_then(Value::as_str)
                        .or_else(|| t.as_str())
                        .unwrap_or(missing_target)
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();

    let drinks: Vec<OpenDrink> = if use_drinks {
        exam.get("drinks")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .enumerate()
                    .map(|(slot_idx, d)| {
                        let id = d.get("id").and_then(Value::as_str).unwrap_or("");
                        if id.is_empty() || excluded_drink_slots.contains(&slot_idx) {
                            OpenDrink {
                                id: String::new(),
                                can_use: false,
                            }
                        } else {
                            let can_use = d.get("canUse").and_then(Value::as_bool).unwrap_or(true);
                            OpenDrink {
                                id: id.to_string(),
                                can_use,
                            }
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let items: Vec<OpenItem> = exam
        .get("items")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|it| {
                    let id = it.get("id").and_then(Value::as_str).filter(|s| !s.is_empty())?;
                    Some(OpenItem {
                        id: id.to_string(),
                        fire_count: it.get("fireCount").and_then(Value::as_i64).unwrap_or(0) as i32,
                        fire_limit: it.get("fireLimit").and_then(Value::as_i64).unwrap_or(0) as i32,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let support_cards: Vec<OpenSupportCard> = exam
        .get("supportCards")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|sc| {
                    let sid = sc
                        .get("supportCardId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())?;
                    let card_search_id = sc
                        .get("cardSearchId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let filter_parameter_type = sc
                        .get("filterParameterType")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    Some(OpenSupportCard {
                        support_card_id: sid.to_string(),
                        permil: sc.get("permil").and_then(Value::as_i64).unwrap_or(0) as i32,
                        card_search_id,
                        filter_parameter_type,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let turn_used_support_cards: Vec<String> = exam
        .get("turnUsedSupportCardIds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let gimmick_ids: Vec<String> = exam
        .get("gimmicks")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|g| {
                    g.get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();

    let sv = exam.get("statusValues");
    let sv_i32 = |k: &str| -> i32 {
        sv.and_then(|o| o.get(k))
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32
    };
    let status_values = OpenStatusCounters {
        lesson_buff: sv_i32("lessonBuff"),
        review: sv_i32("review"),
        aggressive: sv_i32("aggressive"),
        enthusiastic: sv_i32("enthusiastic"),
    };

    let status_effects = exam
        .get("statusEffects")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let rng_state = exam
        .get("randomState")
        .and_then(Value::as_u64)
        .filter(|&x| x != 0)
        .or_else(|| exam.get("seed").and_then(Value::as_u64).filter(|&x| x != 0))
        .unwrap_or(1) as u32;

    let stamina = i32_field("stamina", 30);
    let max_stamina = i32_field("maxStamina", stamina.max(30));

    OpenBoardSnapshot {
        setting_id: str_field("settingId"),
        produce_id: str_field("produceId"),
        idol_card_id: str_field("idolCardId"),
        step_type,
        status_type: str_field("statusType"),
        plan_type: str_field("planType"),
        current_turn: i32_field("currentTurn", 1).max(1),
        limit_turn: live_turn_limit(exam),
        limit_border: i32_field("limitBorder", 0).max(0),
        random_state: rng_state,
        stamina,
        max_stamina,
        block: i32_field("block", 0),
        score: i32_field("score", 0),
        score_vocal: i32_field("scoreVocal", 0),
        score_dance: i32_field("scoreDance", 0),
        score_visual: i32_field("scoreVisual", 0),
        full_power_point: i32_field("fullPowerPoint", 0),
        full_power_point_sum: i32_field("fullPowerPointSum", 0),
        total_consume_stamina: i32_field("totalConsumeStamina", 0),
        stance_type: str_field("stanceType"),
        stance_step: i32_field("stanceStep", 1).max(1),
        stance_change_count: i32_field("stanceChangeCount", 0),
        stance_concentration_count: i32_field("stanceConcentrationCount", 0),
        stance_preservation_count: i32_field("stancePreservationCount", 0),
        stance_full_power_count: i32_field("stanceFullPowerCount", 0),
        vocal_bonus_permil: i32_field("vocalBonusPermil", 0),
        dance_bonus_permil: i32_field("danceBonusPermil", 0),
        visual_bonus_permil: i32_field("visualBonusPermil", 0),
        vocal_config_parameter: i32_field("vocalConfigParameter", 0),
        dance_config_parameter: i32_field("danceConfigParameter", 0),
        visual_config_parameter: i32_field("visualConfigParameter", 0),
        turn_targets,
        turn_card_play_count: i32_field("turnCardPlayCount", 0),
        playable_value_add_count: i32_field("playableValueAddCount", 0),
        is_turn_card_play_end: exam
            .get("isTurnCardPlayEnd")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        hand: map_zone("hand"),
        deck: map_zone("deck"),
        grave: map_zone("grave"),
        lost: map_zone("lost"),
        hold: map_zone("hold"),
        drinks,
        items,
        support_cards,
        turn_used_support_cards,
        gimmick_ids,
        status_values,
        status_effects,
        status_effects_captured: exam.get("statusEffects").and_then(Value::as_array).is_some(),
    }
}

fn gen_combinations(n_items: usize, min_k: usize, max_k: usize, cap: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let max_k = max_k.min(n_items);
    let min_k = min_k.min(max_k);
    fn dfs(
        start: usize,
        n: usize,
        target: usize,
        cur: &mut Vec<usize>,
        out: &mut Vec<Vec<usize>>,
        cap: usize,
    ) {
        if out.len() >= cap {
            return;
        }
        if cur.len() == target {
            out.push(cur.clone());
            return;
        }
        for i in start..n {
            if n - i < target - cur.len() {
                break;
            }
            cur.push(i);
            dfs(i + 1, n, target, cur, out, cap);
            cur.pop();
            if out.len() >= cap {
                return;
            }
        }
    }
    for k in (min_k..=max_k).rev() {
        let mut cur = Vec::with_capacity(k);
        dfs(0, n_items, k, &mut cur, &mut out, cap);
    }
    if out.is_empty() {
        out.push(Vec::new());
    }
    out
}

/// Converts the C# bridge's live `exam_state` JSON into `(UIObs v1, loadout)` suitable for
/// `engine_bench::policy::decide_action` (`seedlock-fast` Zero-NN).
pub fn build_uobs_and_loadout_from_live(
    exam: &Value,
    step_index: usize,
    use_drinks: bool,
) -> (Value, Value, Vec<usize>) {
    build_uobs_and_loadout_from_live_with_exclusions(exam, step_index, use_drinks, &[])
}

pub fn build_uobs_and_loadout_from_live_with_exclusions(
    exam: &Value,
    step_index: usize,
    use_drinks: bool,
    excluded_drink_slots: &[usize],
) -> (Value, Value, Vec<usize>) {
    let prod_id = exam
        .get("produceId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("produce-001");
    let idol_id = exam
        .get("idolCardId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let plan_type = exam
        .get("planType")
        .and_then(Value::as_str)
        .unwrap_or("");
    let plan_num = map_plan_num(plan_type);
    let step_type = exam
        .get("stepType")
        .and_then(Value::as_str)
        .unwrap_or("");
    let status_type = exam
        .get("statusType")
        .and_then(Value::as_str)
        .unwrap_or("");
    let (round, obs_step) = map_step_to_round_and_obs(step_type);

    let turn = exam.get("currentTurn").and_then(Value::as_i64).unwrap_or(1).max(1) as i32;
    let limit = live_turn_limit(exam);

    let raw_vo = exam.get("vocalBonusPermil").and_then(Value::as_i64).unwrap_or(0) as i32;
    let raw_da = exam.get("danceBonusPermil").and_then(Value::as_i64).unwrap_or(0) as i32;
    let raw_vi = exam.get("visualBonusPermil").and_then(Value::as_i64).unwrap_or(0) as i32;
    // Lessons report 0 permil for all attributes; use 10000 (100% 1:1 score) so solver values score properly!
    let is_lesson = raw_vo == 0 && raw_da == 0 && raw_vi == 0;
    let (vo_bonus, da_bonus, vi_bonus) = if is_lesson {
        (10000, 10000, 10000)
    } else {
        (raw_vo, raw_da, raw_vi)
    };

    let vo_cfg = exam.get("vocalConfigParameter").and_then(Value::as_i64).unwrap_or(500) as i32;
    let da_cfg = exam.get("danceConfigParameter").and_then(Value::as_i64).unwrap_or(500) as i32;
    let vi_cfg = exam.get("visualConfigParameter").and_then(Value::as_i64).unwrap_or(500) as i32;

    let mut turn_types_int: Vec<i32> = exam
        .get("turnTargets")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|t| match t.get("type").and_then(Value::as_str).unwrap_or("vocal") {
                    "vocal" => 1,
                    "dance" => 2,
                    _ => 3,
                })
                .collect()
        })
        .unwrap_or_default();
    if turn_types_int.is_empty() && is_lesson {
        let attr = infer_lesson_attr(step_type, status_type);
        turn_types_int = vec![attr; limit as usize];
    }

    let score = exam.get("score").and_then(Value::as_i64).unwrap_or(0);
    let stamina = exam.get("stamina").and_then(Value::as_i64).unwrap_or(30);
    let max_stamina = exam.get("maxStamina").and_then(Value::as_i64).unwrap_or(stamina.max(30));
    let block = exam.get("block").and_then(Value::as_i64).unwrap_or(0);
    let plays = exam.get("turnCardPlayCount").and_then(Value::as_i64).unwrap_or(0);
    let playable_add = exam
        .get("playableValueAddCount")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let is_turn_play_end = exam
        .get("isTurnCardPlayEnd")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let playable_rem = if is_turn_play_end {
        0
    } else {
        1 + playable_add.max(0)
    };

    let hand_raw = exam.get("hand").and_then(Value::as_array).cloned().unwrap_or_default();
    let deck_raw = exam.get("deck").and_then(Value::as_array).cloned().unwrap_or_default();
    let grave_raw = exam.get("grave").and_then(Value::as_array).cloned().unwrap_or_default();
    let hold_raw = exam.get("hold").and_then(Value::as_array).cloned().unwrap_or_default();
    let lost_raw = exam.get("lost").and_then(Value::as_array).cloned().unwrap_or_default();

    let hand_uobs: Vec<Value> = hand_raw.iter().map(live_card_to_uobs).collect();
    let mut deck_uobs: Vec<Value> = deck_raw.iter().map(live_card_to_uobs).collect();
    deck_uobs.sort_by_key(|v| serde_json::to_string(v).unwrap_or_default());
    let grave_uobs: Vec<Value> = grave_raw.iter().map(live_card_to_uobs).collect();
    let hold_uobs: Vec<Value> = hold_raw.iter().map(live_card_to_uobs).collect();
    let lost_uobs: Vec<Value> = lost_raw.iter().map(live_card_to_uobs).collect();

    let drinks_raw = exam.get("drinks").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut drink_ids: Vec<Value> = Vec::new();
    let mut drink_slot_map: Vec<usize> = Vec::new();
    let mut drink_can_use: Vec<bool> = Vec::new();
    if use_drinks {
        for (live_slot, d) in drinks_raw.iter().enumerate() {
            if excluded_drink_slots.contains(&live_slot) {
                continue;
            }
            if let Some(id) = d.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                drink_ids.push(Value::String(id.to_string()));
                drink_slot_map.push(live_slot);
                drink_can_use.push(d.get("canUse").and_then(Value::as_bool).unwrap_or(true));
            }
        }
    }

    let mut statuses: Vec<Value> = Vec::new();
    let fpp = exam.get("fullPowerPoint").and_then(Value::as_i64).unwrap_or(0);
    if fpp > 0 {
        statuses.push(json!(["full_power_point", fpp, -1]));
    }
    if let Some(sv) = exam.get("statusValues").and_then(Value::as_object) {
        let push_i = |statuses: &mut Vec<Value>, key: &str, uobs_name: &str, turns: i64| {
            if let Some(v) = sv.get(key).and_then(Value::as_i64) {
                if v > 0 {
                    statuses.push(json!([uobs_name, v, turns]));
                }
            }
        };
        push_i(&mut statuses, "lessonBuff", "lesson_buff", -1);
        push_i(&mut statuses, "review", "review", -1);
        push_i(&mut statuses, "aggressive", "aggressive", -1);
        push_i(&mut statuses, "enthusiastic", "enthusiastic", -1);
        push_i(
            &mut statuses,
            "parameterBuffTurn",
            "parameter_buff",
            sv.get("parameterBuffTurn").and_then(Value::as_i64).unwrap_or(1),
        );
        push_i(
            &mut statuses,
            "slumpTurn",
            "slump",
            sv.get("slumpTurn").and_then(Value::as_i64).unwrap_or(1),
        );
        push_i(&mut statuses, "uplifting", "uplifting", -1);
        push_i(&mut statuses, "antiDebuff", "anti_debuff", -1);
        push_i(&mut statuses, "staminaConsumptionDownFix", "stamina_consumption_down_fix", -1);
        push_i(
            &mut statuses,
            "staminaConsumptionAddTurn",
            "stamina_consumption_add",
            sv.get("staminaConsumptionAddTurn").and_then(Value::as_i64).unwrap_or(1),
        );
        push_i(&mut statuses, "blockAddDownFix", "block_add_down_fix", -1);
        push_i(&mut statuses, "staminaRecoverAdd", "stamina_recover_add", -1);
    }

    let mut ench: Vec<Value> = Vec::new();
    if let Some(effs) = exam.get("statusEffects").and_then(Value::as_array) {
        for e in effs {
            if let Some(oid) = e.get("originId").and_then(Value::as_str) {
                if !oid.is_empty() {
                    let turns = if e.get("isTurnLimited").and_then(Value::as_bool).unwrap_or(false) {
                        e.get("turn").and_then(Value::as_i64).unwrap_or(-1)
                    } else {
                        -1
                    };
                    ench.push(json!([oid, -1, turns]));
                }
            }
        }
    }

    let stance = match exam.get("stanceType").and_then(Value::as_str).unwrap_or("") {
        "" => Value::Null,
        st => json!([st, exam.get("stanceStep").and_then(Value::as_i64).unwrap_or(1)]),
    };

    let select_overlay = exam.get("selectOverlay").unwrap_or(&Value::Null);
    let select_active = select_overlay
        .get("active")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let (legal, select_obj) = if select_active {
        let min_k = select_overlay.get("min").and_then(Value::as_u64).unwrap_or(1) as usize;
        let max_k = select_overlay
            .get("max")
            .and_then(Value::as_u64)
            .unwrap_or(min_k as u64) as usize;
        let cand_cards: Vec<Value> = select_overlay
            .get("cards")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(live_card_to_uobs).collect())
            .unwrap_or_default();
        let combos = gen_combinations(cand_cards.len(), min_k, max_k, 64);
        let leg: Vec<Value> = combos.into_iter().map(|c| json!(["select", c])).collect();
        let sel = json!({
            "min": min_k,
            "max": max_k,
            "cards": cand_cards,
        });
        (leg, Some(sel))
    } else {
        let mut leg = Vec::new();
        if !is_turn_play_end {
            for (i, card) in hand_raw.iter().enumerate() {
                let playable = card.get("playable").and_then(Value::as_bool).unwrap_or(true);
                if playable {
                    leg.push(json!(["play", i]));
                }
            }
        }
        if use_drinks {
            for (obs_di, &can_use) in drink_can_use.iter().enumerate() {
                if can_use {
                    leg.push(json!(["drink", obs_di]));
                }
            }
        }
        leg.push(json!(["end"]));
        (leg, None)
    };

    let mut obs = json!({
        "i": step_index,
        "exam": {
            "produce": prod_id,
            "idol": idol_id,
            "plan": plan_num,
            "step": obs_step,
            "turn": turn,
            "limit": limit,
            "types": turn_types_int,
            "permil": [vo_bonus, da_bonus, vi_bonus],
        },
        "num": {
            "score": score,
            "stamina": stamina,
            "max_stamina": max_stamina,
            "block": block,
            "plays": plays,
            "playable": playable_rem,
        },
        "stance": stance,
        "hand": hand_uobs,
        "deck": deck_uobs,
        "grave": grave_uobs,
        "hold": hold_uobs,
        "lost": lost_uobs,
        "drinks": drink_ids,
        "status": statuses,
        "ench": ench,
        "costs": [],
        "pcount": [],
        "legal": legal,
    });
    if let Some(sel) = select_obj {
        obs.as_object_mut().unwrap().insert("select".into(), sel);
    }

    let mut all_deck_cards: Vec<Value> = Vec::new();
    for zone in [&hand_raw, &deck_raw, &grave_raw, &hold_raw, &lost_raw] {
        for c in zone {
            all_deck_cards.push(live_card_to_loadout(c));
        }
    }

    let produce_item_ids: Vec<Value> = exam
        .get("items")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|it| {
                    it.get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(|s| Value::String(s.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();

    let support_cards: Vec<Value> = exam
        .get("supportCards")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|sc| {
                    json!({
                        "support_card_id": sc.get("supportCardId").and_then(Value::as_str).unwrap_or(""),
                        "permil": sc.get("permil").and_then(Value::as_i64).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let loadout = json!({
        "produce_id": prod_id,
        "idol_card_id": idol_id,
        "round": round,
        "parameters": [vo_cfg, da_cfg, vi_cfg],
        "score_bonus_permils": [vo_bonus, da_bonus, vi_bonus],
        "starting_stamina": stamina,
        "max_stamina": max_stamina,
        "deck_cards": all_deck_cards,
        "drink_ids": drink_ids,
        "produce_item_ids": produce_item_ids,
        "support_cards": support_cards,
    });

    (obs, loadout, drink_slot_map)
}

/// Translates a blind-solver action from compacted `obs["drinks"]` indices back to live
/// `exam_state["drinks"]` slot indices via `drink_slot_map`.
fn map_obs_action_to_live(action: &Value, drink_slot_map: &[usize]) -> PilotResult<Value> {
    let Some(arr) = action.as_array() else {
        return Ok(action.clone());
    };
    if arr.first().and_then(Value::as_str) == Some("drink") {
        let obs_di = arr
            .get(1)
            .and_then(Value::as_u64)
            .ok_or_else(|| PilotError::Solver("drink action missing slot index".into()))?
            as usize;
        let live_slot = *drink_slot_map.get(obs_di).ok_or_else(|| {
            PilotError::Solver(format!(
                "drink obs index {obs_di} out of range (mapped={})",
                drink_slot_map.len()
            ))
        })?;
        return Ok(json!(["drink", live_slot]));
    }
    Ok(action.clone())
}

/// Validates a solver action against the live UI state so we never attempt an illegal play/drink.
pub fn validate_action_against_live(
    action: &Value,
    exam: &Value,
    use_drinks: bool,
) -> PilotResult<Value> {
    validate_action_against_live_with_exclusions(action, exam, use_drinks, &[])
}

pub fn validate_action_against_live_with_exclusions(
    action: &Value,
    exam: &Value,
    use_drinks: bool,
    excluded_drink_slots: &[usize],
) -> PilotResult<Value> {
    let Some(arr) = action.as_array() else {
        return Err(PilotError::Solver(format!("invalid solver action format: {action}")));
    };
    let op = arr.first().and_then(Value::as_str).unwrap_or("");
    match op {
        "play" => {
            let idx = arr
                .get(1)
                .and_then(Value::as_u64)
                .ok_or_else(|| PilotError::Solver("play action missing hand index".into()))?
                as usize;
            let hand = exam
                .get("hand")
                .and_then(Value::as_array)
                .ok_or_else(|| PilotError::Solver("exam hand missing".into()))?;
            let card = hand.get(idx).ok_or_else(|| {
                PilotError::Solver(format!("play index {idx} out of range (hand={})", hand.len()))
            })?;
            if card.get("playable").and_then(Value::as_bool) == Some(false) {
                return Err(PilotError::Solver(format!(
                    "solver chose unplayable hand card #{idx} ({})",
                    card.get("name").and_then(Value::as_str).unwrap_or("?")
                )));
            }
            Ok(action.clone())
        }
        "drink" => {
            if !use_drinks {
                return Err(PilotError::Solver(
                    "solver chose drink action while useDrinks=false".into(),
                ));
            }
            let idx = arr
                .get(1)
                .and_then(Value::as_u64)
                .ok_or_else(|| PilotError::Solver("drink action missing slot index".into()))?
                as usize;
            if excluded_drink_slots.contains(&idx) {
                return Err(PilotError::Solver(format!(
                    "solver chose reserved drink slot #{idx}"
                )));
            }
            let drinks = exam
                .get("drinks")
                .and_then(Value::as_array)
                .ok_or_else(|| PilotError::Solver("exam drinks missing".into()))?;
            let drink = drinks
                .get(idx)
                .ok_or_else(|| PilotError::Solver(format!("drink index {idx} out of range")))?;
            let has_id = drink
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            if !has_id {
                return Err(PilotError::Solver(format!("solver chose empty drink slot #{idx}")));
            }
            if drink.get("canUse").and_then(Value::as_bool) == Some(false) {
                return Err(PilotError::Solver(format!("solver chose unusable drink #{idx}")));
            }
            Ok(action.clone())
        }
        "select" | "end" => Ok(action.clone()),
        other => Err(PilotError::Solver(format!("unsupported solver action op `{other}`"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_matches_applied_customization_by_move_menu_and_guid() {
        let bonus = || IntrinsicBonus { guid: "played".into(), hits: 1, value: 7 };
        let forecast = [
            ForecastMove { expected: Value::Null, menus: vec![vec![], vec![bonus()]] },
            ForecastMove { expected: Value::Null, menus: vec![] },
        ];
        for hits in [1, 2] {
            let cards = [
                json!({"id":"same","guid":"other","lessonHitAdd":hits}),
                json!({"id":"same","guid":"played","lessonHitAdd":hits,"lessonValueAdd":42}),
            ];
            let menu = selection_candidates(&cards, &forecast, 1, 1);
            assert_eq!(menu[0].lesson_hit_add, hits);
            assert_eq!(menu[1].lesson_hit_add, hits + 1);
            assert_eq!(menu[1].lesson_value_add, 49);
            for (remaining, pending) in [(1, 2), (0, 1), (2, 1), (1, 0)] {
                let other = selection_candidates(&cards, &forecast, remaining, pending);
                assert_eq!(other[1].lesson_hit_add, hits);
            }
            assert_eq!(live_card_to_open_card(&cards[1]).lesson_value_add, 42);
        }
    }

    fn sample_live_exam() -> Value {
        json!({
            "active": true,
            "seed": 123456,
            "produceId": "produce-001",
            "idolCardId": "p_card-hski-3-001",
            "planType": "Plan1",
            "stepType": "AuditionMid1",
            "currentTurn": 2,
            "limitTurn": 8,
            "score": 1200,
            "stamina": 24,
            "maxStamina": 30,
            "block": 5,
            "turnCardPlayCount": 0,
            "playableValueAddCount": 0,
            "fullPowerPoint": 4,
            "stanceType": "Concentration",
            "stanceStep": 1,
            "vocalBonusPermil": 12000,
            "danceBonusPermil": 10000,
            "visualBonusPermil": 8000,
            "vocalConfigParameter": 600,
            "danceConfigParameter": 500,
            "visualConfigParameter": 400,
            "turnTargets": [
                {"turn": 1, "type": "vocal", "permil": 12000},
                {"turn": 2, "type": "dance", "permil": 10000}
            ],
            "hand": [
                {"id": "p_card_01", "name": "Appeal", "upgradeCount": 1, "playable": true},
                {"id": "p_card_02", "name": "Heavy", "upgradeCount": 0, "playable": false}
            ],
            "deck": [
                {"id": "p_card_b", "upgradeCount": 0},
                {"id": "p_card_a", "upgradeCount": 0}
            ],
            "grave": [],
            "hold": [],
            "lost": [],
            "drinks": [
                {"index": 0, "id": "p_drink_01", "name": "Tea", "canUse": true}
            ],
            "statusValues": { "lessonBuff": 3, "review": 2 },
            "statusEffects": [],
            "selectOverlay": { "active": false, "min": 0, "max": 0, "cards": [] }
        })
    }

    #[test]
    fn live_exam_adapter_maps_playability_sorted_deck_upgrades_and_lesson_permil() {
        let live = sample_live_exam();
        let (obs, loadout, _) = build_uobs_and_loadout_from_live(&live, 3, true);
        assert_eq!(obs["i"], 3);
        assert_eq!(obs["exam"]["plan"], 1);
        assert_eq!(obs["exam"]["step"], "AUDITION_MID1");
        assert_eq!(obs["exam"]["types"], json!([1, 2]));
        assert_eq!(obs["stance"], json!(["Concentration", 1]));
        assert_eq!(obs["deck"][0]["id"], "p_card_a");
        assert_eq!(obs["deck"][1]["id"], "p_card_b");
        assert_eq!(obs["legal"], json!([["play", 0], ["drink", 0], ["end"]]));
        assert_eq!(loadout["deck_cards"].as_array().unwrap().len(), 4);
        // Upgraded card must carry `u` and `current_upgrade_count` for `parse_loadout_card`!
        assert_eq!(loadout["deck_cards"][0]["u"], 1);
        assert_eq!(loadout["deck_cards"][0]["current_upgrade_count"], 1);

        // Lesson with 0 bonus permils must synthesize 10000 (100%) permil + single-attr turn targets!
        let lesson = json!({
            "active": true,
            "stepType": "LessonVocalNormal",
            "statusType": "Vocal",
            "currentTurn": 1,
            "limitTurn": 5,
            "vocalBonusPermil": 0,
            "danceBonusPermil": 0,
            "visualBonusPermil": 0,
            "turnTargets": [],
            "hand": [],
            "deck": [],
            "grave": [],
            "hold": [],
            "lost": [],
            "drinks": [],
            "selectOverlay": { "active": false }
        });
        let (lobs, llo, _) = build_uobs_and_loadout_from_live(&lesson, 0, true);
        assert_eq!(lobs["exam"]["permil"], json!([10000, 10000, 10000]));
        assert_eq!(lobs["exam"]["types"], json!([1, 1, 1, 1, 1]));
        assert_eq!(llo["score_bonus_permils"], json!([10000, 10000, 10000]));
    }

    #[test]
    fn validator_blocks_unplayable_card_and_allows_legal_actions() {
        let live = sample_live_exam();
        assert!(validate_action_against_live(&json!(["play", 0]), &live, true).is_ok());
        assert!(validate_action_against_live(&json!(["play", 1]), &live, true).is_err());
        assert!(validate_action_against_live(&json!(["drink", 0]), &live, true).is_ok());
        assert!(validate_action_against_live(&json!(["drink", 0]), &live, false).is_err());
        assert!(validate_action_against_live(&json!(["end"]), &live, false).is_ok());
    }

    #[test]
    fn extracts_seedlock_plan_and_witness_scores() {
        assert_eq!(extract_expected_score(&json!({"mode": "route-search", "planScore": 12345})), Some(12345.0));
        assert_eq!(extract_expected_score(&json!({"mode": "belief-witness", "witnessScore": 9876})), Some(9876.0));
        assert_eq!(decision_source("seedlock-fast", &json!({"mode": "route-cache"})), "seedlock-fast:route-cache");
    }

    #[test]
    fn live_exam_to_open_snapshot_respects_use_drinks_and_status_fields() {
        let live = sample_live_exam();
        let snap_with = live_exam_to_open_snapshot(&live, true);
        assert_eq!(snap_with.drinks.len(), 1);
        assert_eq!(snap_with.drinks[0].id, "p_drink_01");
        assert_eq!(snap_with.hand.len(), 2);
        assert_eq!(snap_with.hand[0].playable, Some(true));
        assert_eq!(snap_with.hand[1].playable, Some(false));
        assert_eq!(snap_with.status_values.lesson_buff, 3);
        assert_eq!(snap_with.status_values.review, 2);

        let snap_no_drinks = live_exam_to_open_snapshot(&live, false);
        assert!(snap_no_drinks.drinks.is_empty());
    }

    #[test]
    fn turn_extension_keeps_the_last_live_lesson_turn_playable() {
        let mut live = json!({"active":true,"isInProgress":true,"currentTurn":5,
            "limitTurn":8,"remainTurn":4,"stepType":"LegendLessonVocalSp"});
        let key = make_session_key(&live);
        assert_eq!(live_turn_limit(&live), 8);
        live["remainTurn"] = json!(5);
        assert_eq!(live_turn_limit(&live), 9);
        live["currentTurn"] = json!(9);
        live["remainTurn"] = json!(1);
        assert_eq!(make_session_key(&live), key);
        assert_eq!(live_exam_to_open_snapshot(&live, false).limit_turn, 9);
        let (obs, _, _) = build_uobs_and_loadout_from_live(&live, 16, false);
        assert_eq!(obs["exam"]["limit"], 9);
        assert_eq!(obs["exam"]["types"].as_array().unwrap().len(), 9);
        live["isInProgress"] = json!(false);
        assert_eq!(live_turn_limit(&live), 8);
        live["isInProgress"] = json!(true);
        live["remainTurn"] = Value::Null;
        assert_eq!(live_turn_limit(&live), 8);
    }

    #[test]
    fn blind_obs_filters_drinks_when_disabled_and_fixes_playable_rem() {
        let mut live = sample_live_exam();
        live["turnCardPlayCount"] = json!(1);
        live["playableValueAddCount"] = json!(1);
        live["isTurnCardPlayEnd"] = json!(false);

        let (obs, loadout, _) = build_uobs_and_loadout_from_live(&live, 0, false);
        assert_eq!(obs["drinks"], json!([]));
        assert_eq!(loadout["drink_ids"], json!([]));
        assert_eq!(obs["legal"], json!([["play", 0], ["end"]]));
        assert_eq!(obs["num"]["playable"], 2);

        live["isTurnCardPlayEnd"] = json!(true);
        let (obs_end, _, _) = build_uobs_and_loadout_from_live(&live, 0, false);
        assert_eq!(obs_end["num"]["playable"], 0);
        assert_eq!(obs_end["legal"], json!([["end"]]));
    }

    #[test]
    fn open_snapshot_preserves_empty_drink_slots_and_status_capture_flag() {
        let mut live = sample_live_exam();
        live["drinks"] = json!([
            { "index": 0, "id": "", "canUse": false },
            { "index": 1, "id": "p_drink_02", "canUse": true }
        ]);
        let snap = live_exam_to_open_snapshot(&live, true);
        assert_eq!(snap.drinks.len(), 2);
        assert_eq!(snap.drinks[0].id, "");
        assert!(!snap.drinks[0].can_use);
        assert_eq!(snap.drinks[1].id, "p_drink_02");
        assert!(snap.drinks[1].can_use);
        assert!(snap.status_effects_captured);

        live.as_object_mut().unwrap().remove("statusEffects");
        let snap_no_eff = live_exam_to_open_snapshot(&live, true);
        assert!(!snap_no_eff.status_effects_captured);
    }

    #[test]
    fn exam_session_summary_does_not_block_when_session_mutex_held() {
        let mgr = Arc::new(MasterManager::new(""));
        let svc = SolverService::new(mgr);
        let _held_lock = svc.session.lock().unwrap();
        let summary = svc.exam_session_summary();
        assert!(!summary.active);
        assert_eq!(summary.mode, "open-gnrpa");
    }

    #[test]
    fn validate_live_exam_step_options_rejects_ismcts_with_target_score() {
        let bad = LiveExamStepOptions {
            mode: "ismcts".into(),
            target_score: Some(2000),
            ..Default::default()
        };
        assert!(validate_live_exam_step_options(&bad).is_err());

        let zero = LiveExamStepOptions {
            mode: "ismcts".into(),
            target_score: Some(0),
            ..Default::default()
        };
        assert!(validate_live_exam_step_options(&zero).is_ok());

        let none = LiveExamStepOptions {
            mode: "ismcts".into(),
            target_score: None,
            ..Default::default()
        };
        assert!(validate_live_exam_step_options(&none).is_ok());

        let open = LiveExamStepOptions {
            mode: "open-gnrpa".into(),
            target_score: Some(2000),
            ..Default::default()
        };
        assert!(validate_live_exam_step_options(&open).is_ok());

        // `step_live_exam_blocking` must reject invalid options up front even without a master pack.
        let mgr = Arc::new(MasterManager::new(""));
        let svc = SolverService::new(Arc::clone(&mgr));
        let err = step_live_exam_blocking(&mgr, &svc.session, &svc.summary, sample_live_exam(), bad)
            .unwrap_err();
        assert!(err.to_string().contains("ismcts"));
    }

    #[test]
    fn uobs_drink_slot_alignment_and_empty_drink_validation() {
        let mut live = sample_live_exam();
        live["drinks"] = json!([
            { "index": 0, "id": "", "canUse": false },
            { "index": 1, "id": "p_drink_02", "canUse": true }
        ]);

        let (obs, loadout, slot_map) = build_uobs_and_loadout_from_live(&live, 0, true);
        assert_eq!(obs["drinks"], json!(["p_drink_02"]));
        assert_eq!(loadout["drink_ids"], json!(["p_drink_02"]));
        assert_eq!(slot_map, vec![1]);
        assert_eq!(obs["legal"], json!([["play", 0], ["drink", 0], ["end"]]));

        let mapped = map_obs_action_to_live(&json!(["drink", 0]), &slot_map).unwrap();
        assert_eq!(mapped, json!(["drink", 1]));
        assert!(map_obs_action_to_live(&json!(["drink", 1]), &slot_map).is_err());

        assert_eq!(
            validate_action_against_live(&mapped, &live, true).unwrap(),
            json!(["drink", 1])
        );
        assert!(validate_action_against_live(&json!(["drink", 0]), &live, true).is_err());

        // Empty or missing drink id must be rejected even if `canUse` is true.
        live["drinks"] = json!([
            { "index": 0, "id": "", "canUse": true },
            { "index": 1, "canUse": true }
        ]);
        assert!(validate_action_against_live(&json!(["drink", 0]), &live, true).is_err());
        assert!(validate_action_against_live(&json!(["drink", 1]), &live, true).is_err());
    }

    #[test]
    fn uobs_turn_card_play_end_emits_no_play_actions() {
        let mut live = sample_live_exam();
        live["isTurnCardPlayEnd"] = json!(true);
        live["hand"] = json!([
            { "id": "p_card_01", "name": "Appeal", "upgradeCount": 0, "playable": true },
            { "id": "p_card_02", "name": "NullPlayable", "upgradeCount": 0, "playable": null },
            { "id": "p_card_03", "name": "MissingPlayable", "upgradeCount": 0 }
        ]);

        let (obs, _, _) = build_uobs_and_loadout_from_live(&live, 0, true);
        assert_eq!(obs["num"]["playable"], 0);
        assert_eq!(obs["legal"], json!([["drink", 0], ["end"]]));
    }

    #[test]
    fn use_drinks_toggle_invalidates_tracker_and_refreshes_loadout() {
        let live = sample_live_exam();
        let mut sess = ExamSessionState::default();
        sess.reset();

        // Step 1: start with `use_drinks = false`.
        let (_, fresh_off, _) = build_uobs_and_loadout_from_live(&live, 0, false);
        let lo_off = sess.sync_blind_loadout(fresh_off, false, &[]);
        assert_eq!(lo_off["drink_ids"], json!([]));
        assert_eq!(sess.last_use_drinks, Some(false));

        // Mutate tracker state so we can verify toggle invalidation vs steady-state preservation.
        sess.tracker.total_consume_stamina = 7;
        sess.tracker.seed_tracker.failed = true;

        // Step 2: unchanged `use_drinks = false` preserves tracker and cached loadout.
        let (_, fresh_off_2, _) = build_uobs_and_loadout_from_live(&live, 1, false);
        let lo_off_2 = sess.sync_blind_loadout(fresh_off_2, false, &[]);
        assert_eq!(lo_off_2["drink_ids"], json!([]));
        assert_eq!(sess.tracker.total_consume_stamina, 7);
        assert!(sess.tracker.seed_tracker.failed);

        // Step 3: toggle `false -> true` must reset tracker and restore `drink_ids`.
        let (_, fresh_on, _) = build_uobs_and_loadout_from_live(&live, 2, true);
        let lo_on = sess.sync_blind_loadout(fresh_on, true, &[]);
        assert_eq!(lo_on["drink_ids"], json!(["p_drink_01"]));
        assert_eq!(sess.last_use_drinks, Some(true));
        assert_eq!(sess.tracker.total_consume_stamina, 0);
        assert!(!sess.tracker.seed_tracker.failed);

        // Step 4: mutate tracker again, then toggle `true -> false`; tracker must reset & drinks cleared.
        sess.tracker.total_consume_stamina = 11;
        sess.tracker.seed_tracker.failed = true;
        let (_, fresh_off_3, _) = build_uobs_and_loadout_from_live(&live, 3, false);
        let lo_off_3 = sess.sync_blind_loadout(fresh_off_3, false, &[]);
        assert_eq!(lo_off_3["drink_ids"], json!([]));
        assert_eq!(sess.last_use_drinks, Some(false));
        assert_eq!(sess.tracker.total_consume_stamina, 0);
        assert!(!sess.tracker.seed_tracker.failed);
    }

    #[test]
    fn excluded_drink_slots_mask_reserved_drinks_and_block_execution() {
        let mut live = sample_live_exam();
        live["drinks"] = json!([
            { "index": 0, "id": "pdrink_top1", "canUse": true },
            { "index": 1, "id": "pdrink_surplus", "canUse": true },
            { "index": 2, "id": "pdrink_top2", "canUse": true }
        ]);
        let excluded = [0usize, 2usize];

        // Open snapshot masks slots 0 and 2 while preserving slot 1's live index!
        let snap = live_exam_to_open_snapshot_with_exclusions(&live, true, &excluded);
        assert_eq!(snap.drinks.len(), 3);
        assert_eq!(snap.drinks[0].id, "");
        assert!(!snap.drinks[0].can_use);
        assert_eq!(snap.drinks[1].id, "pdrink_surplus");
        assert!(snap.drinks[1].can_use);
        assert_eq!(snap.drinks[2].id, "");
        assert!(!snap.drinks[2].can_use);

        // Blind uobs/loadout only exposes surplus slot 1 and maps back to live slot 1!
        let (obs, loadout, slot_map) =
            build_uobs_and_loadout_from_live_with_exclusions(&live, 0, true, &excluded);
        assert_eq!(obs["drinks"], json!(["pdrink_surplus"]));
        assert_eq!(loadout["drink_ids"], json!(["pdrink_surplus"]));
        assert_eq!(slot_map, vec![1]);

        // Validator strictly rejects reserved slots 0 and 2 and accepts surplus slot 1!
        assert!(
            validate_action_against_live_with_exclusions(&json!(["drink", 0]), &live, true, &excluded)
                .is_err()
        );
        assert!(
            validate_action_against_live_with_exclusions(&json!(["drink", 2]), &live, true, &excluded)
                .is_err()
        );
        assert_eq!(
            validate_action_against_live_with_exclusions(&json!(["drink", 1]), &live, true, &excluded)
                .unwrap(),
            json!(["drink", 1])
        );
    }

    #[test]
    fn real_gkmp_seedlock_and_open_gnrpa_smoke_when_master_present() {
        let pack = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("data/master.gkmp");
        if !pack.exists() {
            return;
        }
        let mgr = Arc::new(MasterManager::new(&pack));
        mgr.load_cached().unwrap();
        let svc = SolverService::new(Arc::clone(&mgr));

        // Build a valid Lesson board from real cards in master.gkmp and verify:
        // 1) One-shot `open-gnrpa:plan-solve` populates the upstream `OpenGnrpaSession` cache;
        // 2) Next step matching predicted `(turn, hand)` replays from `open-gnrpa:plan-cache` in 0ms;
        // 3) Drift in live hand triggers automatic `open-gnrpa:plan-replan`;
        // 4) `targetScore` + `useDrinks: Some(false)` reaches target without drinking and maximizes stamina.
        let live = json!({
            "active": true,
            "seed": 1014964995u32,
            "randomState": 1014964995u32,
            "settingId": "p_exam_setting-1",
            "produceId": "produce-001",
            "idolCardId": "i_card-hkne-1-000",
            "planType": "Plan1",
            "stepType": "LessonVocalNormal",
            "statusType": "Vocal",
            "currentTurn": 1,
            "limitTurn": 5,
            "clearBorder": 25,
            "limitBorder": 50,
            "score": 0,
            "stamina": 30,
            "maxStamina": 30,
            "block": 0,
            "vocalBonusPermil": 0,
            "danceBonusPermil": 0,
            "visualBonusPermil": 0,
            "turnTargets": [],
            "hand": [
                {"id": "p_card-00-act-0_001", "name": "アピールの基本", "upgradeCount": 0, "playable": true},
                {"id": "p_card-00-men-0_003", "name": "表現の基本", "upgradeCount": 0, "playable": true},
                {"id": "p_card-01-ido-1_138", "name": "一途な従者+", "upgradeCount": 1, "playable": true}
            ],
            "deck": [
                {"id": "p_card-00-act-0_001", "name": "アピールの基本", "upgradeCount": 0},
                {"id": "p_card-00-act-0_002", "name": "ポーズの基本", "upgradeCount": 0},
                {"id": "p_card-00-men-0_003", "name": "表現の基本", "upgradeCount": 0},
                {"id": "p_card-01-men-0_008", "name": "表情の基本", "upgradeCount": 0},
                {"id": "p_card-01-act-0_006", "name": "試行錯誤", "upgradeCount": 0}
            ],
            "grave": [],
            "hold": [],
            "lost": [],
            "drinks": [{"index": 0, "id": "pdrink_01-1-003", "name": "アイスコーヒー", "canUse": true}],
            "statusValues": {},
            "statusEffects": [],
            "selectOverlay": { "active": false, "min": 0, "max": 0, "cards": [] }
        });

        let open_res = step_live_exam_blocking(
            &mgr,
            &svc.session,
            &svc.summary,
            live.clone(),
            LiveExamStepOptions {
                mode: "open-gnrpa".into(),
                budget_ms: 150,
                threads: 4,
                reset_session: true,
                target_score: None,
                use_drinks: Some(false),
                excluded_drink_slots: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(open_res.source, "open-gnrpa:plan-solve");
        assert!(open_res.seed_locked);
        assert!(open_res.expected_score.unwrap_or(0.0) > 0.0);
        assert_eq!(open_res.raw["drinksUsed"], 0);

        // Verify plan queue has queued future moves and replays in 0ms when live state matches!
        let next_expected = {
            let guard = svc.session.lock().unwrap();
            guard.open_session.peek_next_expected().map(|(t, h)| {
                let st = guard.open_session.peek_next_expected_state();
                (t, h.to_vec(), st)
            })
        };
        if let Some((exp_turn, exp_hand, exp_state)) = next_expected {
            let mut next_live = live.clone();
            next_live["currentTurn"] = json!(exp_turn);
            if let Some((_, exp_score, exp_stamina, exp_plays)) = exp_state {
                next_live["score"] = json!(exp_score);
                next_live["stamina"] = json!(exp_stamina);
                next_live["isTurnCardPlayEnd"] = json!(exp_plays <= 0);
                next_live["playableValueAddCount"] = json!((exp_plays - 1).max(0));
            }
            next_live["hand"] = Value::Array(
                exp_hand
                    .iter()
                    .map(|(id, u)| json!({ "id": id, "upgradeCount": u, "playable": true }))
                    .collect(),
            );
            let cached_res = step_live_exam_blocking(
                &mgr,
                &svc.session,
                &svc.summary,
                next_live,
                LiveExamStepOptions {
                    mode: "open-gnrpa".into(),
                    budget_ms: 150,
                    threads: 4,
                    reset_session: false,
                    target_score: None,
                    use_drinks: Some(false),
                    excluded_drink_slots: Vec::new(),
                },
            )
            .unwrap();
            assert_eq!(cached_res.source, "open-gnrpa:plan-cache");
            assert_eq!(cached_res.elapsed_ms, 0.0);
            assert_eq!(cached_res.raw["priorExpected"]["currentTurn"], exp_turn);
            assert!(cached_res.raw["priorExpected"]["randomState"].is_number());
        }

        // Simulate hand drift -> must automatically trigger `open-gnrpa:plan-replan`!
        let has_more_plan = svc.session.lock().unwrap().open_session.remaining_planned_moves() > 0;
        if has_more_plan {
            let mut drifted_live = live.clone();
            drifted_live["currentTurn"] = json!(2);
            drifted_live["hand"] = json!([
                {"id": "p_card-00-act-0_002", "name": "ポーズの基本", "upgradeCount": 0, "playable": true}
            ]);
            let replan_res = step_live_exam_blocking(
                &mgr,
                &svc.session,
                &svc.summary,
                drifted_live,
                LiveExamStepOptions {
                    mode: "open-gnrpa".into(),
                    budget_ms: 120,
                    threads: 4,
                    reset_session: false,
                    target_score: None,
                    use_drinks: Some(false),
                    excluded_drink_slots: Vec::new(),
                },
            )
            .unwrap();
            assert_eq!(replan_res.source, "open-gnrpa:plan-replan");
            assert!(replan_res.raw["priorExpected"]["hand"].is_array());
            assert!(replan_res.raw["priorExpected"]["score"].is_number());
        }

        // Test TargetScore objective (min stamina consumption to reach clearBorder=25, drink-free)!
        let tgt_res = step_live_exam_blocking(
            &mgr,
            &svc.session,
            &svc.summary,
            live.clone(),
            LiveExamStepOptions {
                mode: "open-gnrpa".into(),
                budget_ms: 150,
                threads: 4,
                reset_session: true,
                target_score: Some(25),
                use_drinks: Some(false),
                excluded_drink_slots: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(tgt_res.source, "open-gnrpa:plan-solve");
        assert_eq!(tgt_res.raw["targetScore"], 25);
        assert_eq!(tgt_res.raw["targetAchieved"], true);
        assert_eq!(tgt_res.raw["drinksUsed"], 0);

        let sl_res = step_live_exam_blocking(
            &mgr,
            &svc.session,
            &svc.summary,
            live,
            LiveExamStepOptions {
                mode: "seedlock-fast".into(),
                budget_ms: 150,
                threads: 4,
                reset_session: true,
                target_score: None,
                use_drinks: None,
                excluded_drink_slots: Vec::new(),
            },
        )
        .unwrap();
        assert!(sl_res.action.is_array());
        assert_eq!(sl_res.source, "open-gnrpa:plan-solve");
        assert!(sl_res.seed_locked);
        assert!(sl_res.expected_score.unwrap_or(0.0) > 0.0);
    }

    #[test]
    fn final_audition_aojiru_replays_generated_card_and_rng() {
        let pack = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/master.gkmp");
        if !pack.exists() {
            return;
        }
        let mgr = MasterManager::new(pack);
        let meta = mgr.load_cached().unwrap();
        let master = mgr.master().unwrap();
        let live = json!({
            "stepType":"AuditionFinal", "planType":"Plan3", "currentTurn":6, "limitTurn":12,
            "score":10783, "stamina":32, "maxStamina":32, "randomState":1256106732u32,
            "turnTargets":["dance","visual","vocal","dance","vocal","visual"],
            "supportCards":[{"supportCardId":"s_card-3-0007","permil":61,"filterParameterType":"Visual","cardSearchId":"p_card_search-hand"}],
            "drinks":[{"id":"pdrink_00-3-005","canUse":true}],
            "hand":[
                {"id":"p_card-03-act-3_056","upgradeCount":1,"lessonValueAdd":28},
                {"id":"p_card-03-men-3_062","upgradeCount":1},
                {"id":"p_card-03-men-1_049","upgradeCount":0}
            ]
        });
        let snap = live_exam_to_open_snapshot(&live, true);
        let (mut board, _) = snap.build_engine(&master).unwrap();
        board.step_with_selects(-2, vec![]).unwrap();
        let generated = board.card_at(board.pools.hand[3]);
        assert_eq!(generated.upgrade_count(), 1);
        assert_ne!(board.rng, snap.random_state);
        // Pool order and size may change across game revisions. This is seq 545
        // from the final audition on the matching revision.
        if meta.master_hash.as_deref() == Some("996dd3819c2993cc21aedbb64ea624b972da15036ee2b89e54a13f114ac0ea54") {
            assert_eq!(generated.id(), "p_card-00-men-3_005");
            assert_eq!(board.rng, 3417312415);
        }
    }

    #[test]
    fn midterm_replan_keeps_real_card_growth_limits_and_support_draws() {
        let pack = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/master.gkmp");
        if !pack.exists() {
            return;
        }
        let master = Arc::new(engine_core::Master::open(&pack).unwrap());
        let live = json!({
            "stepType":"AuditionMid1", "planType":"Plan3", "currentTurn":6,
            "limitTurn":10, "stamina":30, "maxStamina":32, "randomState":1,
            "turnTargets":[{"type":"dance"}], "playableValueAddCount":1,
            "supportCards":[{"supportCardId":"s_card-3-0069","permil":37}],
            "hand":[
                {"id":"p_card-03-men-0_049","upgradeCount":0},
                {"id":"p_card-03-ido-3_247","upgradeCount":1,"lessonValueAdd":18,
                 "growthProgress":{"id":"card_enchant-e_trigger-exam_play_count_interval-2-p_card_search-target-effect_group-visible-exam_full_power-000-3-g_effect-lesson_add-15","phaseCount":3,"spendCount":1}}
            ],
            "deck":[
                {"id":"p_card-00-men-2_012","upgradeCount":1},
                {"id":"p_card-03-act-3_057","upgradeCount":1,"lessonValueAdd":48,
                 "growthProgress":{"id":"card_enchant-e_trigger-exam_stance_change_full_power-1-g_effect-lesson_add-30","phaseCount":1,"spendCount":1}},
                {"id":"p_card-03-men-0_049","upgradeCount":0}
            ]
        });
        let snap = live_exam_to_open_snapshot(&live, false);
        let (mut board, _) = snap.build_engine(&master).unwrap();
        board.step(0).unwrap();
        assert_eq!(board.enchantments[0].remaining_uses(), Some(1));
        assert_eq!(board.enchantments[1].remaining_uses(), Some(0));
        board.step(-1).unwrap();
        assert_eq!(board.card_at(board.pools.hand[0]).upgrade_count(), 2);
    }

    #[test]
    fn dance_lesson_recovers_missing_target_and_matches_explicit_rng_through_recycle() {
        let pack = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/master.gkmp");
        if !pack.exists() {
            return;
        }
        let mgr = MasterManager::new(pack);
        mgr.load_cached().unwrap();
        let master = mgr.master().unwrap();
        let mut live = json!({
            "stepType":"LegendLessonDanceNormal", "planType":"Plan3", "currentTurn":1,
            "limitTurn":7, "stamina":26, "maxStamina":32, "randomState":1,
            "turnTargets":[{"type":"unknown"},{}],
            "supportCards":[{"supportCardId":"s_card-1-0002","permil":19,"filterParameterType":"Dance","cardSearchId":"p_card_search-hand"}],
            "hand":[{"id":"p_card-03-act-0_048","upgradeCount":0}],
            "deck":[
                {"id":"p_card-03-men-2_064","upgradeCount":1},
                {"id":"p_card-03-men-0_049","upgradeCount":0},
                {"id":"p_card-03-men-1_039","upgradeCount":1}
            ]
        });
        let (mut board, _) = live_exam_to_open_snapshot(&live, false).build_engine(&master).unwrap();
        live["turnTargets"] = json!([{"type":"dance"},{"type":"dance"}]);
        let (mut explicit, _) = live_exam_to_open_snapshot(&live, false).build_engine(&master).unwrap();
        for turn in 2..=3 {
            board.step(-1).unwrap();
            explicit.step(-1).unwrap();
            if turn == 2 {
                assert_eq!(board.card_at(board.pools.hand[0]).upgrade_count(), 2);
            }
            assert_eq!(board.rng, explicit.rng);
            assert_eq!(board.pools.hand, explicit.pools.hand);
        }
    }

    #[test]
    fn live_card_dynamic_grow_values_and_battle7_turn2_score() {
        // 1a. Direct lessonValueAdd / lessonHitAdd fields.
        let direct = live_card_to_open_card(&json!({
            "id": "p_card-03-sup-3_183",
            "upgradeCount": 1,
            "lessonValueAdd": 23,
            "lessonHitAdd": 1,
            "dynamicGrowEffectIds": ["g_effect-lesson_add-1"]
        }));
        assert_eq!(direct.lesson_value_add, 23);
        assert_eq!(direct.lesson_hit_add, 1);

        // 1b. Belt-and-suspenders fallback from dynamicGrowEffects when top-level adds are 0/omitted.
        let derived = live_card_to_open_card(&json!({
            "id": "p_card-03-sup-3_183",
            "upgradeCount": 1,
            "dynamicGrowEffectIds": ["g_effect-lesson_add-1"],
            "dynamicGrowEffects": [
                { "id": "g_effect-lesson_add-1", "effectType": "LessonAdd", "value": 25 },
                { "id": "g_effect-lesson_reduce-2", "effectType": "LessonReduce", "value": 2 },
                { "id": "g_effect-lesson_count_add-1", "effectType": "LessonCountAdd", "value": 2 },
                { "id": "g_effect-lesson_count_reduce-1", "effectType": "LessonCountReduce", "value": 1 }
            ]
        }));
        assert_eq!(derived.lesson_value_add, 23);
        assert_eq!(derived.lesson_hit_add, 1);

        // 1c. Explicit 0 and negative lessonValueAdd are preserved verbatim even when dynamicGrowEffects is present.
        let explicit_zero = live_card_to_open_card(&json!({
            "id": "p_card-03-sup-3_183",
            "upgradeCount": 1,
            "lessonValueAdd": 0,
            "lessonHitAdd": 0,
            "dynamicGrowEffects": [
                { "id": "g_effect-lesson_add-1", "effectType": "LessonAdd", "value": 25 },
                { "id": "g_effect-lesson_count_add-1", "effectType": "LessonCountAdd", "value": 2 }
            ]
        }));
        assert_eq!(explicit_zero.lesson_value_add, 0);
        assert_eq!(explicit_zero.lesson_hit_add, 0);

        let explicit_neg = live_card_to_open_card(&json!({
            "id": "p_card-03-sup-3_183",
            "upgradeCount": 1,
            "lessonValueAdd": -3,
            "dynamicGrowEffects": [
                { "id": "g_effect-lesson_add-1", "effectType": "LessonAdd", "value": 25 },
                { "id": "g_effect-lesson_count_add-1", "effectType": "LessonCountAdd", "value": 2 }
            ]
        }));
        assert_eq!(explicit_neg.lesson_value_add, -3);
        assert_eq!(explicit_neg.lesson_hit_add, 2);

        // 2. Battle #7 Turn 2 reproduction using master.gkmp (when present):
        // p_card-03-sup-3_183+1 on dance turn (danceBonusPermil=14250), lessonParameterMultiple=250,
        // Preservation:1, lessonValueAdd=23 (with merged dynamicGrowEffectIds=["g_effect-lesson_add-1"])
        // must score exact 2224 (vs stale 656 when lessonValueAdd was missing/0).
        let pack = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("data/master.gkmp");
        if !pack.exists() {
            return;
        }
        let mgr = Arc::new(MasterManager::new(&pack));
        mgr.load_cached().unwrap();
        let master = mgr.master().unwrap();

        let base_live = |card: Value| {
            json!({
                "active": true,
                "seed": 1u32,
                "randomState": 1u32,
                "settingId": "p_exam_setting-1",
                "produceId": "produce-006",
                "idolCardId": "i_card-kllj-3-015",
                "planType": "Plan3",
                "stepType": "AuditionFinal",
                "statusType": "Unknown",
                "currentTurn": 2,
                "limitTurn": 12,
                "clearBorder": 0,
                "limitBorder": 0,
                "score": 0,
                "stamina": 40,
                "maxStamina": 40,
                "block": 0,
                "fullPowerPoint": 3,
                "stanceType": "Preservation",
                "stanceStep": 1,
                "vocalBonusPermil": 11390,
                "danceBonusPermil": 14250,
                "visualBonusPermil": 14760,
                "turnTargets": [
                    { "turn": 1, "type": "visual", "permil": 14760 },
                    { "turn": 2, "type": "dance", "permil": 14250 },
                    { "turn": 3, "type": "vocal", "permil": 11390 }
                ],
                "hand": [card],
                "deck": [],
                "grave": [],
                "hold": [],
                "lost": [],
                "drinks": [],
                "items": [],
                "supportCards": [],
                "statusEffects": [
                    {
                        "type": "LessonParameterMultiple",
                        "value": 250,
                        "turn": -1,
                        "isTurnLimited": false,
                        "isCountLimited": false
                    }
                ],
                "selectOverlay": { "active": false, "min": 0, "max": 0, "cards": [] }
            })
        };

        let with_val_live = base_live(json!({
            "id": "p_card-03-sup-3_183",
            "upgradeCount": 1,
            "playable": true,
            "lessonValueAdd": 23,
            "dynamicGrowEffectIds": ["g_effect-lesson_add-1"]
        }));
        let snap = live_exam_to_open_snapshot(&with_val_live, false);
        let (mut eng, _) = snap.build_engine(&master).unwrap();
        eng.step(0).unwrap();
        assert_eq!(eng.score_of(), 2224);

        // Also verify dynamicGrowEffects fallback yields the same exact score 2224.
        let fallback_live = base_live(json!({
            "id": "p_card-03-sup-3_183",
            "upgradeCount": 1,
            "playable": true,
            "dynamicGrowEffectIds": ["g_effect-lesson_add-1"],
            "dynamicGrowEffects": [
                { "id": "g_effect-lesson_add-1", "effectType": "LessonAdd", "value": 23 }
            ]
        }));
        let snap_fb = live_exam_to_open_snapshot(&fallback_live, false);
        assert_eq!(snap_fb.hand[0].dynamic_grow_effects.len(), 1);
        assert_eq!(snap_fb.hand[0].dynamic_grow_effects[0].value, 23);
        let (mut eng_fb, _) = snap_fb.build_engine(&master).unwrap();
        eng_fb.step(0).unwrap();
        assert_eq!(eng_fb.score_of(), 2224);

        // Verify LessonReduce is NOT double-counted end-to-end (base=3, enth=5, reduce=2 -> (3+5-2)*1.25*2 = 15 -> ceil(15*14.25)*2 = 214*2 = 428).
        let reduce_live = base_live(json!({
            "id": "p_card-03-sup-3_183",
            "upgradeCount": 1,
            "playable": true,
            "lessonValueAdd": -2,
            "dynamicGrowEffectIds": ["g_effect-lesson_reduce-2"],
            "dynamicGrowEffects": [
                { "id": "g_effect-lesson_reduce-2", "effectType": "LessonReduce", "value": 2 }
            ]
        }));
        let snap_red = live_exam_to_open_snapshot(&reduce_live, false);
        let (mut eng_red, _) = snap_red.build_engine(&master).unwrap();
        eng_red.step(0).unwrap();
        assert_eq!(eng_red.score_of(), 428);
    }
}
