use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use engine_bench::policy::{decide_action, ObsTracker, PimcConfig};
use engine_core::{search, Engine};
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveExamStepOptions {
    /// `"seedlock-fast"` (default, locks seed & reuses clairvoyant plan across turns),
    /// `"open-gnrpa"` (direct live-memory full-info board without seed scanning), or `"ismcts"`.
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_budget_ms")]
    pub budget_ms: u64,
    #[serde(default = "default_threads")]
    pub threads: usize,
    #[serde(default)]
    pub reset_session: bool,
}

impl Default for LiveExamStepOptions {
    fn default() -> Self {
        Self {
            mode: default_mode(),
            budget_ms: default_budget_ms(),
            threads: default_threads(),
            reset_session: false,
        }
    }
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

#[derive(Debug, Clone)]
struct PlannedMove {
    expected_turn: i32,
    expected_hand: Vec<(String, i64)>,
    action_code: i32,
    /// When `action_code <= -2`, the exact drink ID in the solved engine so we can resolve
    /// the current live UI drink slot dynamically even after earlier drinks are consumed.
    drink_id: Option<String>,
    /// Pre-planned secondary card-selection choices (`selectOverlay`) triggered by this move.
    selects: VecDeque<Vec<usize>>,
}

#[derive(Default)]
struct ExamSessionState {
    session_key: Option<String>,
    mode: String,
    tracker: ObsTracker,
    loadout: Option<Value>,
    /// Cached full-exam optimal plan from one-shot `open-gnrpa` solve (replayed in 0ms/step
    /// as long as live turn & hand match; automatically re-captured & re-solved on drift).
    open_plan: VecDeque<PlannedMove>,
    /// Pre-planned `selectOverlay` choices belonging to the move that was just executed.
    pending_selects: VecDeque<Vec<usize>>,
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
}

impl SolverService {
    pub fn new(master: Arc<MasterManager>) -> Self {
        let mut init = ExamSessionState::default();
        init.reset();
        Self {
            master,
            session: Arc::new(Mutex::new(init)),
        }
    }

    pub fn reset_exam_session(&self) {
        if let Ok(mut guard) = self.session.lock() {
            guard.reset();
        }
    }

    pub fn exam_session_summary(&self) -> ExamSessionSummary {
        self.session
            .lock()
            .map(|g| g.summary())
            .unwrap_or_default()
    }

    pub fn record_fallback_decision(&self, turn: i32, action: Value, source: &str, reason: &str) {
        if let Ok(mut guard) = self.session.lock() {
            guard.last_turn = turn;
            guard.last_action = action;
            guard.last_source = source.to_string();
            guard.last_meta = json!({ "fallbackReason": reason });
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
        tokio::task::spawn_blocking(move || {
            step_live_exam_blocking(&master_mgr, &session, exam_state, opts)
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
            let cell = search::gnrpa_solve_board(
                &board,
                req.budget_ms,
                req.threads.max(1),
                2,
                20,
                1,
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

fn step_live_exam_blocking(
    master_mgr: &MasterManager,
    session_arc: &Mutex<ExamSessionState>,
    exam_state: Value,
    opts: LiveExamStepOptions,
) -> PilotResult<ExamSolveResult> {
    if !exam_state
        .get("active")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(PilotError::Solver("exam is not active".into()));
    }

    let idx = master_mgr.bench_index()?;
    let key = make_session_key(&exam_state);
    let current_turn = exam_state
        .get("currentTurn")
        .and_then(Value::as_i64)
        .unwrap_or(1) as i32;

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

    // Direct open-information GNRPA using exact live memory `randomState` & ordered `deck`:
    // 1) Solves the ENTIRE remaining exam in one shot (`gnrpa_solve_board_filtered`) and caches
    //    the verified `(actions, selects)` plan queue for 0ms/step replay without cross-turn sync.
    // 2) Automatically re-captures live memory & re-solves only when the queue empties or when
    //    live `(turn, hand)` / playability drifts from the cached plan.
    // 3) Used whenever `mode == "open-gnrpa" | "gnrpa" | "auto"`, or automatically for Lessons.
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
            || (opts.mode == "seedlock-fast" && is_lesson_no_targets));

    // 1a) If a secondary card-selection modal (`selectOverlay`) popped up right after a cached
    //     `open-gnrpa` action, consume the solver's pre-planned `selects` directly in 0ms!
    if open_gnrpa_enabled && select_active {
        if let Some(picked) = try_pop_valid_planned_select(&mut sess.pending_selects, &exam_state) {
            let action = json!(["select", picked]);
            let meta = json!({
                "mode": "plan-select",
                "remainingPlannedMoves": sess.open_plan.len(),
                "remainingSelects": sess.pending_selects.len(),
            });
            sess.step_count += 1;
            sess.last_turn = current_turn;
            sess.last_action = action.clone();
            sess.last_source = "open-gnrpa:plan-select".into();
            sess.last_elapsed_ms = 0.0;
            sess.last_rollouts = 0;
            sess.seed_locked = true;
            sess.last_meta = meta.clone();
            return Ok(ExamSolveResult {
                mode: "open-gnrpa".into(),
                source: "open-gnrpa:plan-select".into(),
                action,
                expected_score: sess.expected_score,
                elapsed_ms: 0.0,
                rollouts: 0,
                seed_locked: true,
                raw: meta,
            });
        }
        // Unplanned select overlay: invalidate stale plan so the next normal turn re-solves cleanly.
        sess.open_plan.clear();
        sess.pending_selects.clear();
    }

    if open_gnrpa_enabled && !select_active {
        let mut drift_reason: Option<String> = None;

        // 1b) Fast-path: replay next move from the cached full-exam optimal sequence (0ms!).
        if let Some(next) = sess.open_plan.front() {
            let live_sig = live_hand_signature(&exam_state);
            let turn_ok = next.expected_turn == current_turn;
            let hand_ok = next.expected_hand == live_sig;
            if turn_ok && hand_ok {
                if let Some(cand_action) =
                    resolve_planned_move_action(next, &exam_state)
                {
                    match validate_action_against_live(&cand_action, &exam_state) {
                        Ok(action) => {
                            let popped = sess.open_plan.pop_front().unwrap();
                            sess.pending_selects = popped.selects;
                            let meta = json!({
                                "mode": "plan-cache",
                                "planScore": sess.expected_score,
                                "remainingPlannedMoves": sess.open_plan.len(),
                            });
                            sess.step_count += 1;
                            sess.last_turn = current_turn;
                            sess.last_action = action.clone();
                            sess.last_source = "open-gnrpa:plan-cache".into();
                            sess.last_elapsed_ms = 0.0;
                            sess.last_rollouts = 0;
                            sess.seed_locked = true;
                            sess.last_meta = meta.clone();
                            return Ok(ExamSolveResult {
                                mode: "open-gnrpa".into(),
                                source: "open-gnrpa:plan-cache".into(),
                                action,
                                expected_score: sess.expected_score,
                                elapsed_ms: 0.0,
                                rollouts: 0,
                                seed_locked: true,
                                raw: meta,
                            });
                        }
                        Err(e) => {
                            drift_reason = Some(format!("illegal cached action: {e}"));
                        }
                    }
                } else {
                    drift_reason = Some(format!(
                        "missing drink {:?} for cached move",
                        next.drink_id
                    ));
                }
            } else if !turn_ok {
                drift_reason = Some(format!(
                    "turn mismatch (planned={} live={})",
                    next.expected_turn, current_turn
                ));
            } else {
                drift_reason = Some(format!(
                    "hand mismatch (planned_len={} live_len={})",
                    next.expected_hand.len(),
                    live_sig.len()
                ));
            }
            // Plan drifted from live game state -> drop cache and immediately re-capture & re-solve!
            sess.open_plan.clear();
            sess.pending_selects.clear();
        } else {
            sess.pending_selects.clear();
        }

        // 1c) One-shot full-board capture & solve: fills `sess.open_plan` for the entire rest of the exam.
        if let Ok((board_opts, drink_slot_map)) = build_open_board_from_live(&idx, &exam_state) {
            let bytes = serde_json::to_vec(&board_opts)?;
            if let Ok(board) = Engine::from_json(Arc::clone(&idx.master), &bytes) {
                let t0 = std::time::Instant::now();
                let root_filter = build_live_root_filter(&exam_state, &drink_slot_map);
                let cell = search::gnrpa_solve_board_filtered(
                    &board,
                    opts.budget_ms.max(50),
                    opts.threads.max(1),
                    2,
                    20,
                    sess.rng.max(1),
                    if root_filter.is_empty() {
                        None
                    } else {
                        Some(&root_filter)
                    },
                );
                let mut raw: Value = serde_json::to_value(&cell)?;
                let mut plan = build_planned_queue(&board, &raw);
                let first_planned = plan.pop_front();

                let cand_action = if let Some(ref fm) = first_planned {
                    resolve_planned_move_action(fm, &exam_state).unwrap_or_else(|| {
                        decode_open_action_code(fm.action_code as i64, &drink_slot_map)
                    })
                } else {
                    let first_code = raw
                        .get("actions")
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                        .and_then(Value::as_i64)
                        .unwrap_or(-1);
                    decode_open_action_code(first_code, &drink_slot_map)
                };

                if let Ok(action) = validate_action_against_live(&cand_action, &exam_state) {
                    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    let expected_score = extract_expected_score(&raw);
                    let rollouts = raw.get("rollouts").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let source = if let Some(ref reason) = drift_reason {
                        if let Some(obj) = raw.as_object_mut() {
                            obj.insert("driftReason".into(), Value::String(reason.clone()));
                        }
                        "open-gnrpa:plan-replan"
                    } else {
                        "open-gnrpa:plan-solve"
                    };

                    sess.open_plan = plan;
                    sess.pending_selects = first_planned
                        .map(|fm| fm.selects)
                        .unwrap_or_default();
                    sess.step_count += 1;
                    sess.last_turn = current_turn;
                    sess.last_action = action.clone();
                    sess.last_source = source.into();
                    sess.expected_score = expected_score;
                    sess.last_elapsed_ms = elapsed_ms;
                    sess.total_compute_ms += elapsed_ms;
                    sess.last_rollouts = rollouts;
                    sess.seed_locked = true;
                    sess.last_meta = raw.clone();
                    return Ok(ExamSolveResult {
                        mode: "open-gnrpa".into(),
                        source: source.into(),
                        action,
                        expected_score,
                        elapsed_ms,
                        rollouts,
                        seed_locked: true,
                        raw,
                    });
                }
            }
        }
    }

    let (obs, fresh_loadout) = build_uobs_and_loadout_from_live(&exam_state, sess.step_count);
    if sess.loadout.is_none() {
        sess.loadout = Some(fresh_loadout);
    }
    let loadout = sess.loadout.clone().unwrap_or_else(|| json!({}));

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

    let action = validate_action_against_live(&decision.action, &exam_state)?;
    sess.tracker.record_action(&obs, &action);

    let expected_score = extract_expected_score(&decision.meta);
    let seed_locked = sess.tracker.seed_tracker.is_locked();
    let candidates = sess.tracker.seed_tracker.candidate_count();
    let source = decision_source(&mode, &decision.meta);

    sess.step_count += 1;
    sess.last_turn = current_turn;
    sess.last_action = action.clone();
    sess.last_source = source.clone();
    sess.expected_score = expected_score;
    sess.last_elapsed_ms = decision.elapsed_ms;
    sess.total_compute_ms += decision.elapsed_ms;
    sess.last_rollouts = decision.rollouts as usize;
    sess.seed_locked = seed_locked;
    sess.last_meta = decision.meta.clone();

    Ok(ExamSolveResult {
        mode,
        source,
        action: action.clone(),
        expected_score,
        elapsed_ms: decision.elapsed_ms,
        rollouts: decision.rollouts as usize,
        seed_locked,
        raw: json!({
            "action": action,
            "meta": decision.meta,
            "elapsedMs": decision.elapsed_ms,
            "rollouts": decision.rollouts,
            "earlyStop": decision.early_stop,
            "seedLocked": seed_locked,
            "candidates": candidates,
            "stepIndex": sess.step_count,
            "sessionKey": sess.session_key,
        }),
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

fn make_session_key(exam: &Value) -> String {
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

fn live_card_to_engine(c: &Value) -> Value {
    let id = c.get("id").and_then(Value::as_str).unwrap_or("");
    let u = c.get("upgradeCount").and_then(Value::as_i64).unwrap_or(0);
    let cc = c.get("customizeCount").and_then(Value::as_i64).unwrap_or(0);
    let fdo = c.get("fixedDeckOrder").and_then(Value::as_i64).unwrap_or(0);
    let grows = c
        .get("customizeGrowEffectIds")
        .cloned()
        .unwrap_or_else(|| json!([]));
    json!({
        "id": id,
        "name": c.get("name").and_then(Value::as_str).unwrap_or(id),
        "upgradeCount": u,
        "customizeCount": cc,
        "customizeGrowEffectIds": grows,
        "dynamicGrowEffectIds": [],
        "fixedDeckOrder": fdo,
    })
}

fn map_stance_type_num(st: &str) -> i32 {
    if st.contains("OverPreservation") {
        4
    } else if st.contains("Concentration") {
        1
    } else if st.contains("Preservation") {
        2
    } else if st.contains("FullPower") {
        3
    } else {
        0
    }
}

fn live_hand_signature(exam: &Value) -> Vec<(String, i64)> {
    exam.get("hand")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|c| {
                    (
                        c.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                        c.get("upgradeCount").and_then(Value::as_i64).unwrap_or(0),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn decode_open_action_code(code: i64, drink_slot_map: &[usize]) -> Value {
    if code <= -2 {
        let eng_idx = (-2 - code) as usize;
        let live_slot = drink_slot_map.get(eng_idx).copied().unwrap_or(eng_idx);
        json!(["drink", live_slot])
    } else {
        native_code_to_action(code)
    }
}

fn resolve_planned_move_action(pm: &PlannedMove, exam: &Value) -> Option<Value> {
    if pm.action_code == -1 {
        Some(json!(["end"]))
    } else if pm.action_code >= 0 {
        Some(json!(["play", pm.action_code]))
    } else if let Some(ref want_id) = pm.drink_id {
        let drinks = exam.get("drinks").and_then(Value::as_array)?;
        drinks
            .iter()
            .enumerate()
            .find(|(_, d)| {
                d.get("id").and_then(Value::as_str) == Some(want_id.as_str())
                    && d.get("canUse").and_then(Value::as_bool) != Some(false)
            })
            .map(|(slot, _)| json!(["drink", slot]))
    } else {
        None
    }
}

fn try_pop_valid_planned_select(
    pending: &mut VecDeque<Vec<usize>>,
    exam: &Value,
) -> Option<Vec<usize>> {
    let picked = pending.pop_front()?;
    let sel = exam.get("selectOverlay")?;
    let n_cards = sel
        .get("cards")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let min_k = sel.get("min").and_then(Value::as_u64).unwrap_or(1) as usize;
    let max_k = sel
        .get("max")
        .and_then(Value::as_u64)
        .unwrap_or(min_k as u64) as usize;
    if picked.len() < min_k || picked.len() > max_k {
        return None;
    }
    let mut seen = HashSet::new();
    for &idx in &picked {
        if idx >= n_cards || !seen.insert(idx) {
            return None;
        }
    }
    Some(picked)
}

/// Replays the solved `(actions, selects)` sequence on a local clone of `board` to build a
/// verified per-step queue (`expected_turn`, `expected_hand`, `action_code`, `drink_id`, `selects`)
/// for 0ms replay across turns without cross-turn state sync.
fn build_planned_queue(board: &Engine, raw: &Value) -> VecDeque<PlannedMove> {
    let mut queue = VecDeque::new();
    let Some(actions) = raw.get("actions").and_then(Value::as_array) else {
        return queue;
    };
    let selects_all = raw.get("selects").and_then(Value::as_array);
    let mut sim = board.clone();

    for (k, act_v) in actions.iter().enumerate() {
        let Some(code_i64) = act_v.as_i64() else {
            break;
        };
        let code = code_i64 as i32;
        let expected_turn = sim.turn;
        let expected_hand: Vec<(String, i64)> = sim
            .pools
            .hand
            .iter()
            .map(|&c| {
                let card = sim.card(c);
                (card.id().to_string(), card.upgrade_count() as i64)
            })
            .collect();
        let drink_id = if code <= -2 {
            let eng_idx = (-2 - code) as usize;
            sim.drinks.get(eng_idx).map(|d| d.id().to_string())
        } else {
            None
        };
        let sels_vec: Vec<Vec<usize>> = selects_all
            .and_then(|arr| arr.get(k))
            .and_then(Value::as_array)
            .map(|per_step| {
                per_step
                    .iter()
                    .filter_map(|sel| {
                        sel.as_array().map(|idxs| {
                            idxs.iter()
                                .filter_map(|v| v.as_u64().map(|u| u as usize))
                                .collect()
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        queue.push_back(PlannedMove {
            expected_turn,
            expected_hand,
            action_code: code,
            drink_id,
            selects: sels_vec.iter().cloned().collect(),
        });

        // Advance local simulator so the next queued step captures its exact predicted turn & hand.
        if sim.step_with_selects(code, sels_vec).is_err() || sim.is_finished() {
            break;
        }
    }
    queue
}

fn short_enum(raw: &str) -> &str {
    raw.rsplit('_').next().unwrap_or(raw)
}

fn compile_gimmick_group_from_master(
    master: &engine_core::Master,
    gimmick_id: &str,
) -> Vec<Value> {
    if gimmick_id.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for row in master.table("ProduceExamGimmickEffectGroup") {
        if engine_core::s(&row["id"]) != gimmick_id {
            continue;
        }
        let start_turn = engine_core::n(&row["startTurn"]);
        let cond_type = short_enum(engine_core::s(&row["fieldStatusType"]));
        let cond_val = engine_core::n(&row["fieldStatusValue"]);
        let check_type = short_enum(engine_core::s(&row["fieldStatusCheckType"]));

        let condition = if !cond_type.is_empty() && cond_type != "Unknown" {
            let presence = matches!(
                cond_type,
                "ParameterBuff"
                    | "StaminaConsumptionDown"
                    | "ConcentrationUp"
                    | "PreservationUp"
                    | "FullPowerUp"
                    | "OverPreservationUp"
                    | "PlayCardLesson"
                    | "PlayCardSkill"
            );
            let v = if presence { cond_val.max(1) } else { cond_val };
            Some(json!({
                "kind": cond_type,
                "value": v,
                "check": check_type,
            }))
        } else {
            None
        };

        let eff_id = engine_core::s(&row["produceExamEffectId"]);
        if eff_id.is_empty() || master.effect(eff_id).is_null() {
            continue;
        }
        out.push(json!({
            "when": "turnStart",
            "turn": start_turn,
            "condition": condition,
            "actions": [{ "op": "effect", "id": eff_id }],
        }));
    }
    out
}

fn build_turn_gimmicks_from_live(
    idx: &engine_bench::BenchMasterIndex,
    exam: &Value,
    is_lesson: bool,
) -> Vec<Value> {
    let mut group_ids: Vec<String> = Vec::new();
    if let Some(arr) = exam.get("gimmicks").and_then(Value::as_array) {
        for g in arr {
            if let Some(gid) = g.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                if !group_ids.iter().any(|x| x == gid) {
                    group_ids.push(gid.to_string());
                }
            }
        }
    }
    if group_ids.is_empty() && !is_lesson {
        let prod_id = exam.get("produceId").and_then(Value::as_str).unwrap_or("");
        let idol_id = exam.get("idolCardId").and_then(Value::as_str).unwrap_or("");
        let step_type = exam.get("stepType").and_then(Value::as_str).unwrap_or("");
        let step_enum = if step_type.contains("Final") {
            "ProduceStepType_AuditionFinal"
        } else if step_type.contains("Mid2") {
            "ProduceStepType_AuditionMid2"
        } else {
            "ProduceStepType_AuditionMid1"
        };
        if let Some(aud) = idx.resolve_audition(prod_id, idol_id, step_enum, None) {
            let gid = engine_core::s(&aud["produceExamGimmickEffectGroupId"]);
            if !gid.is_empty() {
                group_ids.push(gid.to_string());
            }
        }
    }
    let mut out = Vec::new();
    for gid in group_ids {
        out.extend(compile_gimmick_group_from_master(&idx.master, &gid));
    }
    out
}

/// Maps live `exam["statusEffects"]` into `baseline.Statuses` entries matching
/// `engine-core/src/bootstrap.rs` (restoring timed/buff statuses without disabling item passive hydration).
fn build_baseline_statuses_from_live(exam: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let Some(arr) = exam.get("statusEffects").and_then(Value::as_array) else {
        return out;
    };
    for se in arr {
        let raw_ty = se.get("type").and_then(Value::as_str).unwrap_or("");
        let ty = short_enum(raw_ty);
        let cls = se.get("className").and_then(Value::as_str).unwrap_or("");
        let turn = se.get("turn").and_then(Value::as_i64).unwrap_or(0);
        let turn_limited = se
            .get("isTurnLimited")
            .and_then(Value::as_bool)
            .unwrap_or(turn > 0);
        let turns = if turn_limited && turn > 0 { turn } else { 999 };
        let icon = se.get("iconValue").and_then(Value::as_i64).unwrap_or(0);

        let mapped: Option<(&str, i64)> = match ty {
            "LessonParameterMultiple" => Some(("lessonParameterMultiple", icon.max(1))),
            "LessonParameterMultipleDown" => Some(("lessonMultipleDown", icon.max(1))),
            "ParameterBuff" => Some(("parameterBuff", icon)),
            "ParameterBuffMultiplePerTurn" => Some(("parameterBuffPerTurn", 0)),
            "AntiDebuff" => Some(("antiDebuff", icon.max(1))),
            "FullPowerPointAdditive" => Some(("fullPowerPointAdditive", icon)),
            "FullPowerPointAdditiveFix" => Some(("fullPowerPointAddFix", icon)),
            "LessonBuffAdditive" => Some(("lessonBuffAdditive", icon)),
            "LessonBuffAdditiveFix" => Some(("lessonBuffAddFix", icon)),
            "ReviewAdditive" => Some(("reviewAdditive", icon)),
            "AggressiveAdditive" => Some(("aggressiveAddMultiple", icon)),
            "EnthusiasticAdditive" => Some(("enthusiasticAddFix", icon)),
            "BuffConsumptionAdd" => Some(("buffConsumptionAdd", icon)),
            "BuffConsumptionDown" => Some(("buffConsumptionDown", icon)),
            "StaminaConsumptionAdd" => Some(("staminaConsumptionAdd", icon)),
            "StaminaConsumptionAddFix" => Some(("staminaConsumptionAddFix", icon)),
            "StaminaConsumptionDown" => Some(("staminaConsumptionDown", icon)),
            "StaminaConsumptionDownFix" => Some(("staminaConsumptionDownFix", icon)),
            "ParameterBuffAdditive" => Some(("parameterBuffAdditive", icon)),
            "ParameterBuffAdditiveFix" => Some(("parameterBuffAddFix", icon)),
            "BlockAddDown" => Some(("blockAddDown", icon)),
            "StartTurnCardDrawDown" => Some(("drawDown", icon)),
            "BlockRestriction" => Some(("blockRestriction", icon)),
            "Slump" => Some(("slump", 0)),
            _ if cls == "EnthusiasticStatusEffect" => Some(("zeal", icon.max(1))),
            _ if cls == "MetamorphoseStatusEffect" && turn > 0 => Some(("metamorphoseBefore", 0)),
            _ if cls == "MetamorphoseStatusEffect" && turn == -1 => Some(("metamorphoseAfter", 0)),
            _ => None,
        };
        if let Some((kind, value)) = mapped {
            out.push(json!({
                "id": kind,
                "kind": kind,
                "value": value,
                "turns": turns,
            }));
        }
    }
    out
}

fn build_live_root_filter(exam: &Value, drink_slot_map: &[usize]) -> Vec<i32> {
    let mut codes = Vec::new();
    let plays = exam.get("turnCardPlayCount").and_then(Value::as_i64).unwrap_or(0);
    let playable_add = exam
        .get("playableValueAddCount")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let play_ended = exam
        .get("isTurnCardPlayEnd")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || (1 + playable_add - plays) <= 0;

    if !play_ended {
        if let Some(hand) = exam.get("hand").and_then(Value::as_array) {
            for (i, c) in hand.iter().enumerate() {
                if c.get("playable").and_then(Value::as_bool) != Some(false) {
                    codes.push(i as i32);
                }
            }
        }
    }
    if let Some(drinks) = exam.get("drinks").and_then(Value::as_array) {
        for (eng_idx, &live_slot) in drink_slot_map.iter().enumerate() {
            if drinks
                .get(live_slot)
                .and_then(|d| d.get("canUse"))
                .and_then(Value::as_bool)
                != Some(false)
            {
                codes.push(-2 - eng_idx as i32);
            }
        }
    }
    codes.push(-1);
    codes
}

/// Constructs an exact live open-information board JSON (with `capture` pools/block/score/FPP/items)
/// for `engine_core::Engine::from_json` directly from in-process memory (`randomState`, ordered `deck`,
/// `hand`, `grave`, `lost`, `hold`, `stamina`, etc.).
/// Also returns `drink_slot_map[engine_drink_idx] -> live_ui_slot_idx` to account for engine drink merging.
fn build_open_board_from_live(
    idx: &engine_bench::BenchMasterIndex,
    exam: &Value,
) -> PilotResult<(Value, Vec<usize>)> {
    let setting_id = exam
        .get("settingId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("p_exam_setting-1");
    let setting_row = idx.setting_by_id.get(setting_id);
    let mut rules_map = Map::new();
    let mut draw_per_turn = 3i32;
    let mut turn_end_rec = 2i32;
    let mut hand_limit = 5i32;
    if let Some(sr) = setting_row {
        if let Some(fields) = sr.as_object() {
            for (k, v) in fields.iter() {
                if let engine_core::Cell::Number(num) = v {
                    if let Some(i) = num.as_i64() {
                        rules_map.insert(k.to_owned(), Value::from(i));
                    } else if let Some(f) = num.as_f64() {
                        rules_map.insert(k.to_owned(), Value::from(f));
                    }
                } else if let engine_core::Cell::Bool(bv) = v {
                    rules_map.insert(k.to_owned(), Value::Bool(*bv));
                }
            }
        }
        let d = engine_core::n(&sr["turnStartDistribute"]);
        if d > 0 {
            draw_per_turn = d;
        }
        if !sr["examTurnEndRecoveryStamina"].is_null() {
            turn_end_rec = engine_core::n(&sr["examTurnEndRecoveryStamina"]);
        }
        let hl = engine_core::n(&sr["handLimit"]);
        if hl > 0 {
            hand_limit = hl;
        }
    }

    let step_type = exam.get("stepType").and_then(Value::as_str).unwrap_or("");
    let status_type = exam.get("statusType").and_then(Value::as_str).unwrap_or("");
    let turn = exam.get("currentTurn").and_then(Value::as_i64).unwrap_or(1).max(1) as i32;
    let limit = exam.get("limitTurn").and_then(Value::as_i64).unwrap_or(12).max(1) as i32;
    let limit_border = exam.get("limitBorder").and_then(Value::as_i64).unwrap_or(0).max(0) as i32;

    let raw_vo = exam.get("vocalBonusPermil").and_then(Value::as_i64).unwrap_or(0) as i32;
    let raw_da = exam.get("danceBonusPermil").and_then(Value::as_i64).unwrap_or(0) as i32;
    let raw_vi = exam.get("visualBonusPermil").and_then(Value::as_i64).unwrap_or(0) as i32;
    let is_lesson = raw_vo == 0 && raw_da == 0 && raw_vi == 0;
    let (b_vo, b_da, b_vi) = if is_lesson {
        (10000, 10000, 10000)
    } else {
        (raw_vo.max(1000), raw_da.max(1000), raw_vi.max(1000))
    };

    let mut turn_targets: Vec<String> = exam
        .get("turnTargets")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|t| {
                    t.get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("vocal")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    if turn_targets.is_empty() {
        let attr_name = match infer_lesson_attr(step_type, status_type) {
            2 => "dance",
            3 => "visual",
            _ => "vocal",
        };
        turn_targets = vec![attr_name.to_string(); limit as usize];
    }
    let turn_permils: Vec<i32> = turn_targets
        .iter()
        .map(|t| match t.as_str() {
            "vocal" => b_vo,
            "dance" => b_da,
            "visual" => b_vi,
            _ => 10000,
        })
        .collect();

    let map_zone = |key: &str| -> Vec<Value> {
        exam.get(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().map(live_card_to_engine).collect())
            .unwrap_or_default()
    };
    let hand = map_zone("hand");
    let deck = map_zone("deck");
    let grave = map_zone("grave");
    let lost = map_zone("lost");
    let hold = map_zone("hold");

    // Engine merges identical drink IDs into a single entry with `uses += 1`; track first live slot per ID.
    let mut drinks: Vec<Value> = Vec::new();
    let mut unique_drink_ids: Vec<String> = Vec::new();
    let mut drink_slot_map: Vec<usize> = Vec::new();
    if let Some(arr) = exam.get("drinks").and_then(Value::as_array) {
        for (slot, d) in arr.iter().enumerate() {
            if let Some(id) = d.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                drinks.push(json!(id));
                if !unique_drink_ids.iter().any(|u| u == id) {
                    unique_drink_ids.push(id.to_string());
                    drink_slot_map.push(slot);
                }
            }
        }
    }

    // Resolve P-item passives from live `items` via Master (skipping items whose fireLimit is exhausted).
    let mut items: Vec<Value> = Vec::new();
    if let Some(arr) = exam.get("items").and_then(Value::as_array) {
        for it in arr {
            let Some(pid) = it.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                continue;
            };
            let fire_count = it.get("fireCount").and_then(Value::as_i64).unwrap_or(0);
            let fire_limit = it.get("fireLimit").and_then(Value::as_i64).unwrap_or(0);
            if fire_limit > 0 && fire_count >= fire_limit {
                continue;
            }
            let effs: Vec<Value> = idx
                .master
                .item_effects(pid)
                .iter()
                .filter(|e| engine_core::s(&e["effectType"]).ends_with("ExamStatusEnchant"))
                .filter_map(|e| {
                    let eid = engine_core::s(&e["produceExamStatusEnchantId"]);
                    (!eid.is_empty()).then(|| json!({ "id": eid }))
                })
                .collect();
            if !effs.is_empty() {
                items.push(json!({ "id": pid, "effects": effs }));
            }
        }
    }

    // Resolve support-card upgrade triggers from live `supportCards` via Master.
    let support_cards: Vec<Value> = exam
        .get("supportCards")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|sc| {
                    let sid = sc
                        .get("supportCardId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())?;
                    let permil = sc.get("permil").and_then(Value::as_i64).unwrap_or(0) as i32;
                    let row = idx.support_by_id.get(sid);
                    let search_id = row
                        .and_then(|r| r["upgradeProduceCardSearchId"].as_str())
                        .filter(|x| !x.is_empty());
                    let filter = row
                        .and_then(|r| r["produceCardUpgradeLessonParameterType"].as_str())
                        .map(|x| {
                            x.strip_prefix("ProduceParameterType_")
                                .unwrap_or(x)
                                .to_ascii_lowercase()
                        })
                        .filter(|x| !x.is_empty() && x != "unknown");
                    Some(json!({
                        "supportCardId": sid,
                        "produceCardUpgradePermil": permil,
                        "cardSearchId": search_id,
                        "filterParameterType": filter,
                    }))
                })
                .collect()
        })
        .unwrap_or_default();

    // Remaining card plays this turn (account for cards already played this turn!).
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
        (1 + playable_add - plays).max(0)
    };

    let mut pre_statuses = Vec::new();
    if let Some(sv) = exam.get("statusValues").and_then(Value::as_object) {
        let push_s = |dst: &mut Vec<Value>, key: &str, kind: &str, turns: i64| {
            if let Some(v) = sv.get(key).and_then(Value::as_i64) {
                if v > 0 {
                    dst.push(json!({ "kind": kind, "value": v, "turns": turns }));
                }
            }
        };
        push_s(&mut pre_statuses, "lessonBuff", "concentration", 999);
        push_s(&mut pre_statuses, "review", "review", 999);
        push_s(&mut pre_statuses, "aggressive", "enthusiastic", 999);
        push_s(&mut pre_statuses, "enthusiastic", "zeal", 999);
    }
    if playable_rem > 1 {
        pre_statuses.push(json!({
            "kind": "playableValueAdd",
            "value": playable_rem - 1,
            "turns": 1,
        }));
    }

    let plan_raw = exam.get("planType").and_then(Value::as_str).unwrap_or("");
    let plan_type = if plan_raw.is_empty() || plan_raw == "Unknown" {
        Value::Null
    } else {
        Value::String(plan_raw.strip_prefix("ProducePlanType_").unwrap_or(plan_raw).to_string())
    };

    let rng_state = exam
        .get("randomState")
        .and_then(Value::as_u64)
        .filter(|&x| x != 0)
        .or_else(|| exam.get("seed").and_then(Value::as_u64).filter(|&x| x != 0))
        .unwrap_or(1) as u32;

    let stamina = exam.get("stamina").and_then(Value::as_i64).unwrap_or(30);
    let max_stamina = exam.get("maxStamina").and_then(Value::as_i64).unwrap_or(stamina.max(30));
    let block = exam.get("block").and_then(Value::as_i64).unwrap_or(0);
    let score = exam.get("score").and_then(Value::as_i64).unwrap_or(0);
    let score_vo = exam.get("scoreVocal").and_then(Value::as_i64).unwrap_or(0);
    let score_da = exam.get("scoreDance").and_then(Value::as_i64).unwrap_or(0);
    let score_vi = exam.get("scoreVisual").and_then(Value::as_i64).unwrap_or(0);
    let fpp = exam.get("fullPowerPoint").and_then(Value::as_i64).unwrap_or(0);
    let stance_ty = map_stance_type_num(exam.get("stanceType").and_then(Value::as_str).unwrap_or(""));
    let stance_step = exam.get("stanceStep").and_then(Value::as_i64).unwrap_or(1).max(1);

    let mut capture = json!({
        "currentTurn": turn,
        "stamina": stamina,
        "maxStamina": max_stamina,
        "block": block,
        "judgeParameter": score,
        "fullPowerPoint": fpp,
        "stance": { "type": stance_ty, "step": stance_step },
        "pools": {
            "hand": hand,
            "deck": deck,
            "grave": grave,
            "lost": lost,
            "hold": hold,
        },
    });
    if score_vo > 0 || score_da > 0 || score_vi > 0 {
        let obj = capture.as_object_mut().unwrap();
        obj.insert("judgeParameterVocal".into(), Value::from(score_vo));
        obj.insert("judgeParameterDance".into(), Value::from(score_da));
        obj.insert("judgeParameterVisual".into(), Value::from(score_vi));
    }

    let vo_cfg = exam.get("vocalConfigParameter").and_then(Value::as_i64).unwrap_or(0);
    let da_cfg = exam.get("danceConfigParameter").and_then(Value::as_i64).unwrap_or(0);
    let vi_cfg = exam.get("visualConfigParameter").and_then(Value::as_i64).unwrap_or(0);
    let turn_gimmicks = build_turn_gimmicks_from_live(idx, exam, is_lesson);

    // If ExamBridge exported native TriggerEffectStatusEffect metadata (`triggerId` / `effects`),
    // pass `statusEffects` directly so `engine-core::hydrate_passives` + `hydrate_statuses`
    // restores ALL live trigger enchants (P-items, memory passives, timers, remaining charges) AND
    // all timed/buff status effects natively! Otherwise fall back to `baseline.Statuses` + `items`.
    let live_status_effects = exam
        .get("statusEffects")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let has_native_triggers = live_status_effects.iter().any(|se| {
        se.get("triggerId")
            .and_then(Value::as_str)
            .map(|s| !s.is_empty())
            .unwrap_or(false)
    });

    let mut board_json = json!({
        "planType": plan_type,
        "rules": Value::Object(rules_map),
        "randomState": rng_state,
        "limitTurn": limit,
        "limitBorder": limit_border,
        "drawPerTurn": draw_per_turn,
        "playPerTurn": 1,
        "turnEndStaminaRecovery": turn_end_rec,
        "handLimit": hand_limit,
        "stamina": stamina,
        "maxStamina": max_stamina,
        "parameter": { "vocal": vo_cfg, "dance": da_cfg, "visual": vi_cfg },
        "drinks": drinks,
        "items": items,
        "supportCards": support_cards,
        "preStatuses": pre_statuses,
        "turnTargets": turn_targets,
        "turnPermils": turn_permils,
        "turnGimmicks": turn_gimmicks,
        "attributePermils": { "vocal": b_vo, "dance": b_da, "visual": b_vi },
        "startTurn": turn,
        "skipInitialTurnStart": true,
        "capture": capture,
        "strict": false,
    });
    if has_native_triggers {
        board_json
            .as_object_mut()
            .unwrap()
            .insert("statusEffects".into(), Value::Array(live_status_effects));
    } else {
        let baseline_statuses = build_baseline_statuses_from_live(exam);
        board_json.as_object_mut().unwrap().insert(
            "baseline".into(),
            json!({ "Statuses": baseline_statuses }),
        );
    }

    Ok((board_json, drink_slot_map))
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
pub fn build_uobs_and_loadout_from_live(exam: &Value, step_index: usize) -> (Value, Value) {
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
    let limit = exam.get("limitTurn").and_then(Value::as_i64).unwrap_or(12).max(1) as i32;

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
        (1 + playable_add - plays).max(0)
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
    let drink_ids: Vec<Value> = drinks_raw
        .iter()
        .filter_map(|d| d.get("id").and_then(Value::as_str).map(|s| Value::String(s.to_string())))
        .collect();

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
        for (i, card) in hand_raw.iter().enumerate() {
            let playable = card.get("playable").and_then(Value::as_bool).unwrap_or(true);
            if playable {
                leg.push(json!(["play", i]));
            }
        }
        for (di, d) in drinks_raw.iter().enumerate() {
            if d.get("canUse").and_then(Value::as_bool).unwrap_or(true) {
                leg.push(json!(["drink", di]));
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

    (obs, loadout)
}

/// Validates a solver action against the live UI state so we never attempt an illegal play/drink.
pub fn validate_action_against_live(action: &Value, exam: &Value) -> PilotResult<Value> {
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
            let idx = arr
                .get(1)
                .and_then(Value::as_u64)
                .ok_or_else(|| PilotError::Solver("drink action missing slot index".into()))?
                as usize;
            let drinks = exam
                .get("drinks")
                .and_then(Value::as_array)
                .ok_or_else(|| PilotError::Solver("exam drinks missing".into()))?;
            let drink = drinks
                .get(idx)
                .ok_or_else(|| PilotError::Solver(format!("drink index {idx} out of range")))?;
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
        let (obs, loadout) = build_uobs_and_loadout_from_live(&live, 3);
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
        let (lobs, llo) = build_uobs_and_loadout_from_live(&lesson, 0);
        assert_eq!(lobs["exam"]["permil"], json!([10000, 10000, 10000]));
        assert_eq!(lobs["exam"]["types"], json!([1, 1, 1, 1, 1]));
        assert_eq!(llo["score_bonus_permils"], json!([10000, 10000, 10000]));
    }

    #[test]
    fn validator_blocks_unplayable_card_and_allows_legal_actions() {
        let live = sample_live_exam();
        assert!(validate_action_against_live(&json!(["play", 0]), &live).is_ok());
        assert!(validate_action_against_live(&json!(["play", 1]), &live).is_err());
        assert!(validate_action_against_live(&json!(["drink", 0]), &live).is_ok());
        assert!(validate_action_against_live(&json!(["end"]), &live).is_ok());
    }

    #[test]
    fn extracts_seedlock_plan_and_witness_scores() {
        assert_eq!(extract_expected_score(&json!({"mode": "route-search", "planScore": 12345})), Some(12345.0));
        assert_eq!(extract_expected_score(&json!({"mode": "belief-witness", "witnessScore": 9876})), Some(9876.0));
        assert_eq!(decision_source("seedlock-fast", &json!({"mode": "route-cache"})), "seedlock-fast:route-cache");
    }

    #[test]
    fn maps_status_effects_stance_drinks_and_planned_selects() {
        assert_eq!(map_stance_type_num("OverPreservation"), 4);
        assert_eq!(map_stance_type_num("Concentration"), 1);
        assert_eq!(map_stance_type_num("Preservation"), 2);
        assert_eq!(map_stance_type_num("FullPower"), 3);

        let exam = json!({
            "statusEffects": [
                { "type": "ParameterBuff", "turn": 3, "iconValue": 50, "isTurnLimited": true },
                { "type": "StaminaConsumptionDown", "turn": 2, "iconValue": 1, "isTurnLimited": true },
                { "type": "Slump", "turn": 1, "iconValue": 0, "isTurnLimited": true },
                { "type": "AntiDebuff", "turn": 0, "iconValue": 2, "isTurnLimited": false }
            ],
            "drinks": [
                { "id": "pdrink_a", "canUse": false },
                { "id": "pdrink_b", "canUse": true }
            ],
            "selectOverlay": {
                "active": true,
                "min": 1,
                "max": 2,
                "cards": [{ "id": "c0" }, { "id": "c1" }, { "id": "c2" }]
            }
        });
        let statuses = build_baseline_statuses_from_live(&exam);
        assert_eq!(statuses.len(), 4);
        assert_eq!(statuses[0]["kind"], "parameterBuff");
        assert_eq!(statuses[0]["turns"], 3);
        assert_eq!(statuses[1]["kind"], "staminaConsumptionDown");
        assert_eq!(statuses[2]["kind"], "slump");
        assert_eq!(statuses[3]["kind"], "antiDebuff");
        assert_eq!(statuses[3]["turns"], 999);

        let pm = PlannedMove {
            expected_turn: 2,
            expected_hand: vec![],
            action_code: -2,
            drink_id: Some("pdrink_b".into()),
            selects: VecDeque::new(),
        };
        assert_eq!(resolve_planned_move_action(&pm, &exam), Some(json!(["drink", 1])));

        let mut pending = VecDeque::from(vec![vec![0, 2]]);
        assert_eq!(try_pop_valid_planned_select(&mut pending, &exam), Some(vec![0, 2]));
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
        // 1) One-shot `open-gnrpa:plan-solve` populates the cached plan queue;
        // 2) Next step matching predicted `(turn, hand)` replays from `open-gnrpa:plan-cache` in 0ms;
        // 3) Drift in live hand triggers automatic `open-gnrpa:plan-replan`.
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
            live.clone(),
            LiveExamStepOptions {
                mode: "open-gnrpa".into(),
                budget_ms: 150,
                threads: 4,
                reset_session: true,
            },
        )
        .unwrap();
        assert_eq!(open_res.source, "open-gnrpa:plan-solve");
        assert!(open_res.seed_locked);
        assert!(open_res.expected_score.unwrap_or(0.0) > 0.0);

        // Verify plan queue has queued future moves and replays in 0ms when live state matches!
        let next_expected = {
            let guard = svc.session.lock().unwrap();
            guard.open_plan.front().cloned()
        };
        if let Some(exp) = next_expected {
            let mut next_live = live.clone();
            next_live["currentTurn"] = json!(exp.expected_turn);
            next_live["hand"] = Value::Array(
                exp.expected_hand
                    .iter()
                    .map(|(id, u)| json!({ "id": id, "upgradeCount": u, "playable": true }))
                    .collect(),
            );
            let cached_res = step_live_exam_blocking(
                &mgr,
                &svc.session,
                next_live,
                LiveExamStepOptions {
                    mode: "open-gnrpa".into(),
                    budget_ms: 150,
                    threads: 4,
                    reset_session: false,
                },
            )
            .unwrap();
            assert_eq!(cached_res.source, "open-gnrpa:plan-cache");
            assert_eq!(cached_res.elapsed_ms, 0.0);
        }

        // Simulate hand drift -> must automatically trigger `open-gnrpa:plan-replan`!
        let has_more_plan = !svc.session.lock().unwrap().open_plan.is_empty();
        if has_more_plan {
            let mut drifted_live = live.clone();
            drifted_live["currentTurn"] = json!(2);
            drifted_live["hand"] = json!([
                {"id": "p_card-00-act-0_002", "name": "ポーズの基本", "upgradeCount": 0, "playable": true}
            ]);
            let replan_res = step_live_exam_blocking(
                &mgr,
                &svc.session,
                drifted_live,
                LiveExamStepOptions {
                    mode: "open-gnrpa".into(),
                    budget_ms: 120,
                    threads: 4,
                    reset_session: false,
                },
            )
            .unwrap();
            assert_eq!(replan_res.source, "open-gnrpa:plan-replan");
        }

        let sl_res = step_live_exam_blocking(
            &mgr,
            &svc.session,
            live,
            LiveExamStepOptions {
                mode: "seedlock-fast".into(),
                budget_ms: 150,
                threads: 4,
                reset_session: true,
            },
        )
        .unwrap();
        assert!(sl_res.action.is_array());
        assert_eq!(sl_res.source, "open-gnrpa:plan-solve");
        assert!(sl_res.seed_locked);
        assert!(sl_res.expected_score.unwrap_or(0.0) > 0.0);
    }
}
