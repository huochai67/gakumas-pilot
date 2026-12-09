use std::sync::Arc;

use engine_bench::policy::{decide_action, ObsTracker, PimcConfig};
use engine_core::{search, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{PilotError, PilotResult};
use crate::master::MasterManager;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamSolveRequest {
    /// Solver mode: `"seedlock-fast"` (default Zero-NN) or `"open-gnrpa"` (full-info board).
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

fn default_mode() -> String {
    "seedlock-fast".into()
}
fn default_budget_ms() -> u64 {
    400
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
    pub action: Value,
    pub expected_score: Option<f64>,
    pub elapsed_ms: f64,
    pub raw: Value,
}

/// Direct zero-FFI Rust bridge to `gakumas-engine` (`engine-core` + `engine-bench::seedlock`).
pub struct SolverService {
    master: Arc<MasterManager>,
}

impl SolverService {
    pub fn new(master: Arc<MasterManager>) -> Self {
        Self { master }
    }

    /// Solve a single exam step using either `seedlock-fast` (Zero-NN) or full-info `open-gnrpa`.
    pub async fn solve_exam(&self, req: ExamSolveRequest) -> PilotResult<ExamSolveResult> {
        let master_mgr = Arc::clone(&self.master);
        tokio::task::spawn_blocking(move || solve_exam_blocking(&master_mgr, req))
            .await
            .map_err(|e| PilotError::Solver(format!("solver task join error: {e}")))?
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
            let action = raw
                .get("bestAction")
                .or_else(|| raw.get("action"))
                .cloned()
                .unwrap_or(Value::Null);
            let expected_score = raw
                .get("bestScore")
                .or_else(|| raw.get("score"))
                .and_then(|v| v.as_f64());
            Ok(ExamSolveResult {
                mode: "open-gnrpa".into(),
                action,
                expected_score,
                elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
                raw,
            })
        }
        _ => {
            // Default: `seedlock-fast` (100% Zero-NN)
            let idx = master_mgr.bench_index()?;
            let obs = req
                .obs
                .ok_or_else(|| PilotError::Solver("missing obs for seedlock-fast".into()))?;
            let loadout = req
                .loadout
                .ok_or_else(|| PilotError::Solver("missing loadout for seedlock-fast".into()))?;
            let mut tracker = ObsTracker::default();
            let mut rng = 1u32;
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
            let decision = decide_action(&idx, &obs, &loadout, &mut tracker, &mut rng, &cfg)
                .map_err(PilotError::Solver)?;
            let expected_score = decision
                .meta
                .get("expectedScore")
                .or_else(|| decision.meta.get("bestScore"))
                .and_then(|v| v.as_f64());
            Ok(ExamSolveResult {
                mode: "seedlock-fast".into(),
                action: decision.action.clone(),
                expected_score,
                elapsed_ms: decision.elapsed_ms,
                raw: json!({
                    "action": decision.action,
                    "meta": decision.meta,
                    "elapsedMs": decision.elapsed_ms,
                    "rollouts": decision.rollouts,
                    "earlyStop": decision.early_stop,
                }),
            })
        }
    }
}
