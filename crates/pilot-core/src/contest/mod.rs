mod apply;
mod formation;
mod live;
mod optimize;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::Value;

use crate::{MasterManager, PilotError, PilotResult};

/// CPU-only: the worker receives neither a game backend nor a live exam session.
pub(crate) async fn run(
    manager: Arc<MasterManager>,
    request: Value,
    cancel: Arc<AtomicBool>,
    progress: Option<Arc<dyn Fn(Value) + Send + Sync>>,
) -> PilotResult<Value> {
    // spawn_blocking cannot be aborted. Also stop if the awaiting request is
    // dropped, even if the next task has already reset the shared stop flag.
    let caller = Arc::new(());
    let owner = Arc::downgrade(&caller);
    tokio::task::spawn_blocking(move || {
        let cancelled = || cancel.load(Ordering::Relaxed) || owner.strong_count() == 0;
        if cancelled() {
            return Err(PilotError::Cancelled);
        }
        if request["mode"].as_str() == Some("optimize_formation") {
            let report = |v: Value| {
                if let Some(cb) = &progress {
                    cb(v);
                }
            };
            let result = formation::run(manager, request, &cancelled, &report);
            if cancelled() {
                return Err(PilotError::Cancelled);
            }
            return result;
        }
        let request = engine_contest::Input::new(request).map_err(PilotError::Solver)?;
        let master = manager.contest_master(request.master_hash().map_err(PilotError::Master)?)?;
        if cancelled() {
            return Err(PilotError::Cancelled);
        }
        let result = engine_contest::run(master, request, &cancelled);
        if cancelled() {
            return Err(PilotError::Cancelled);
        }
        result.map_err(PilotError::Solver)
    })
    .await
    .map_err(|e| PilotError::Solver(format!("contest worker: {e}")))?
}
