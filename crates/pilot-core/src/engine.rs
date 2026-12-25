use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pilot_protocol::{
    BridgeEvent, BridgeEventKind, BridgeHello, ExamSessionSummary, ExecutionBoundary, GameSnapshot,
    RunStatusDto,
};
use serde_json::{json, Value};
use tokio::sync::{broadcast, Mutex, Notify, RwLock};
use tracing::{info, warn};

use crate::backend::GameBackend;
use crate::config::PilotConfig;
use crate::{contest, deck};
use crate::error::{PilotError, PilotResult};
use crate::guard::{ActionRequest, SafetyGuard};
use crate::master::{MasterDump, MasterManager, MasterMeta};
use crate::solver::{
    validate_live_exam_step_options, Effort, EffortEstimate, EffortPhase, ExamSolveRequest,
    ExamSolveResult, LiveExamStepOptions, SolverService,
};
use crate::state::StateStore;
use crate::trace::TraceRecorder;

// RPC delivery and game-side acceptance are distinct. Keep the full reply for Lua.
fn prepare_action_trace(method: &str, result: &Value) -> (Option<String>, String) {
    if !crate::guard::is_read_only_method(method) {
        if let Some(status) = result["status"].as_str() {
            let error = match status {
                "completed" | "requested" | "pending" => None,
                _ => Some(format!("ACTION_{}", status.to_ascii_uppercase())),
            };
            let message = result["message"].as_str().unwrap_or("");
            return (error, format!("{status}: {message}"));
        }
    }
    let (message, success) = match method {
        "produce_select_idol" | "produce_select_scenario" => {
            let msg = result["message"].as_str().unwrap_or("");
            let ok = if method == "produce_select_idol" {
                msg.starts_with("idol selected:") || msg.starts_with("idol selection requested:")
                    || msg.starts_with("idol selected & confirmed:")
            } else {
                msg.starts_with("scenario selected:")
            };
            (msg, ok)
        }
        _ => return (None, "ok".into()),
    };
    if success {
        return (None, message.into());
    }
    let code = message.split(':').next().filter(|s| {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
    }).unwrap_or("PREPARE_ACTION_FAILED");
    (Some(code.into()), message.into())
}

/// Controls how human-in-the-loop handoffs behave:
/// - `GuiSuspend`: pause task, emit handoff reason/notification, await `resume_handoff()`.
/// - `CliFailFast`: immediately return `PilotError::HandoffRequired` with structured error code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffMode {
    GuiSuspend,
    CliFailFast,
}

#[derive(Debug, Clone)]
pub struct HandoffEvent {
    pub kind: String,
    pub reason: String,
    pub incident_path: Option<String>,
}

/// Central 0-LLM automation runtime shared by Tauri GUI, `gkpilot` CLI, and `pilot-lua`.
pub struct PilotEngine {
    config: PilotConfig,
    backend: Arc<dyn GameBackend>,
    state: Arc<StateStore>,
    guard: SafetyGuard,
    master: Arc<MasterManager>,
    solver: SolverService,
    tracer: Arc<TraceRecorder>,
    handoff_mode: HandoffMode,

    running_task: Arc<std::sync::Mutex<Option<ActiveTask>>>,
    paused_handoff: RwLock<Option<String>>,
    event_pump_started: AtomicBool,
    resume_notify: Notify,
    handoff_tx: broadcast::Sender<HandoffEvent>,
    ui_events_tx: broadcast::Sender<BridgeEvent>,
    recovery_lock: Mutex<()>,
}

struct ActiveTask {
    name: String,
    progress: Option<Value>,
    contest_id: Option<String>,
    cancelled: Arc<AtomicBool>,
}

/// Owned so an offline Lua VM can retain its task across solver calls.
#[must_use]
pub struct RunningTask(Arc<std::sync::Mutex<Option<ActiveTask>>>);

impl Drop for RunningTask {
    fn drop(&mut self) {
        // A detached blocking worker must never observe a subsequent task's flag.
        let task = self.0.lock().unwrap().take().unwrap();
        task.cancelled.store(true, Ordering::Relaxed);
    }
}

impl PilotEngine {
    pub fn new(
        config: PilotConfig,
        backend: Arc<dyn GameBackend>,
        handoff_mode: HandoffMode,
    ) -> PilotResult<Arc<Self>> {
        let master = Arc::new(MasterManager::new(&config.master_pack_path));
        let solver = SolverService::with_data_dir(Arc::clone(&master), &config.data_dir);
        let tracer = Arc::new(TraceRecorder::new(&config.runs_dir)?);
        let guard = SafetyGuard::new(config.safety.clone());
        let (handoff_tx, _) = broadcast::channel(32);
        let (ui_events_tx, _) = broadcast::channel(256);

        let engine = Arc::new(Self {
            config,
            backend,
            state: Arc::new(StateStore::new(64)),
            guard,
            master,
            solver,
            tracer,
            handoff_mode,
            running_task: Arc::new(std::sync::Mutex::new(None)),
            paused_handoff: RwLock::new(None),
            event_pump_started: AtomicBool::new(false),
            resume_notify: Notify::new(),
            handoff_tx,
            ui_events_tx,
            recovery_lock: Mutex::new(()),
        });

        // If constructed inside a Tokio runtime (e.g. CLI / tests), start background pump immediately.
        // In Tauri GUI, `setup()` calls `start_background_tasks()` inside Tauri's Tokio runtime.
        if tokio::runtime::Handle::try_current().is_ok() {
            engine.start_background_tasks();
        }
        Ok(engine)
    }

    /// Starts the background bridge event pump and non-blocking `.gkmp` cache preload.
    /// Safe to call multiple times; must be invoked inside a Tokio runtime.
    pub fn start_background_tasks(self: &Arc<Self>) {
        if self.event_pump_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut rx = self.backend.subscribe_events();
        let state = Arc::clone(&self.state);
        let ui_tx = self.ui_events_tx.clone();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        state.push_event(ev.clone());
                        let _ = ui_tx.send(ev);
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!("event pump lagged by {n} events");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let master = Arc::clone(&self.master);
        if master.pack_path().exists() && !master.is_loaded() {
            tokio::task::spawn_blocking(move || {
                if let Err(e) = master.load_cached() {
                    warn!("failed to preload cached .gkmp: {e}");
                }
            });
        }
    }

    pub fn config(&self) -> &PilotConfig {
        &self.config
    }

    pub fn backend(&self) -> &Arc<dyn GameBackend> {
        &self.backend
    }

    pub fn state_store(&self) -> &Arc<StateStore> {
        &self.state
    }

    pub fn master(&self) -> &Arc<MasterManager> {
        &self.master
    }

    pub fn tracer(&self) -> &Arc<TraceRecorder> {
        &self.tracer
    }

    /// Observations never initiate a second solve or a bridge command.
    pub fn record_observation(&self, method: &str, params: Value, summary: String) -> PilotResult<()> {
        let interrupted = params["interrupted"] == true;
        self.tracer.record_step(
            "lua", method, params, !interrupted, 0, &self.state.current(),
            interrupted.then(|| "DECISION_INTERRUPTED".into()), summary,
        )?;
        Ok(())
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<BridgeEvent> {
        self.ui_events_tx.subscribe()
    }

    pub fn subscribe_handoffs(&self) -> broadcast::Receiver<HandoffEvent> {
        self.handoff_tx.subscribe()
    }

    pub async fn connect(&self) -> PilotResult<BridgeHello> {
        let hello = self.backend.connect().await?;
        let _ = self.refresh_state().await;
        Ok(hello)
    }

    pub async fn disconnect(&self) {
        self.backend.disconnect().await;
    }

    pub async fn status(&self) -> RunStatusDto {
        let meta = self.master.meta();
        let (running_task, task_progress) = self.running_task.lock().unwrap().as_ref()
            .map(|task| (Some(task.name.clone()), task.progress.clone())).unwrap_or_default();
        RunStatusDto {
            connected: self.backend.is_connected(),
            bridge_addr: self.backend.addr(),
            running_task,
            task_progress,
            current_run_id: Some(self.tracer.current_run_id()),
            paused_handoff: self.paused_handoff.read().await.clone(),
            master_loaded: self.master.is_loaded(),
            master_hash: meta.master_hash.or_else(|| self.state.current().master_hash),
            state: self.state.current(),
        }
    }

    fn start_task(&self, name: String, contest_id: Option<String>, new_trace: bool) -> PilotResult<RunningTask> {
        let mut active = self.running_task.lock().unwrap();
        if active.is_some() {
            return Err(PilotError::Other("another task is already running".into()));
        }
        if new_trace {
            self.tracer.start_new_run(&name)?;
        }
        *active = Some(ActiveTask { name, progress: None, contest_id, cancelled: Arc::new(AtomicBool::new(false)) });
        Ok(RunningTask(Arc::clone(&self.running_task)))
    }

    pub fn begin_task(&self, name: String) -> PilotResult<impl Drop + '_> {
        self.start_task(name, None, true)
    }

    pub fn report_progress(&self, progress: Value) -> PilotResult<()> {
        let mut active = self.running_task.lock().unwrap();
        let task = active.as_mut().ok_or(PilotError::Cancelled)?;
        if task.cancelled.load(Ordering::Relaxed) {
            return Err(PilotError::Cancelled);
        }
        task.progress = Some(progress);
        Ok(())
    }

    /// Register a local evaluation without rotating the current trace.
    pub fn begin_local_task(&self, name: &str) -> PilotResult<RunningTask> {
        self.start_task(name.into(), None, false)
    }

    pub fn begin_contest_task(&self, request_id: String) -> PilotResult<impl Drop + '_> {
        self.start_task("contest".into(), Some(request_id), true)
    }

    pub fn begin_contest_optimize_task(&self, request_id: String) -> PilotResult<impl Drop + '_> {
        self.start_task("contest_optimize".into(), Some(request_id), true)
    }

    /// Desktop contest estimates and formation optimizations carry a request ID.
    /// A late cancel is a no-op, including when the current task is another contest
    /// or a nested solver.
    pub fn cancel_contest(&self, request_id: &str) -> bool {
        let active = self.running_task.lock().unwrap();
        let Some(task) = active.as_ref().filter(|t| t.contest_id.as_deref() == Some(request_id)) else {
            return false;
        };
        task.cancelled.store(true, Ordering::Relaxed);
        self.resume_notify.notify_waiters();
        true
    }

    pub(crate) fn cancel_notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.resume_notify.notified()
    }

    pub fn request_cancel(&self) {
        if let Some(task) = self.running_task.lock().unwrap().as_ref() {
            task.cancelled.store(true, Ordering::Relaxed);
            self.resume_notify.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.running_task.lock().unwrap().as_ref()
            .is_some_and(|task| task.cancelled.load(Ordering::Relaxed))
    }

    pub async fn resume_handoff(&self) {
        *self.paused_handoff.write().await = None;
        self.resume_notify.notify_waiters();
    }

    pub async fn refresh_state(&self) -> PilotResult<GameSnapshot> {
        let val = self.call_raw("state", json!({}), 5000, false, false, "core").await?;
        let snap: GameSnapshot = serde_json::from_value(val)?;
        Ok(self.state.update(snap))
    }

    /// Primary guarded entry point for all Lua scripts, CLI commands, and GUI actions.
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
        confirm_danger: bool,
        source: &str,
    ) -> PilotResult<Value> {
        self.call_raw(method, params, timeout_ms, confirm_danger, false, source)
            .await
    }

    pub async fn call_raw(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
        confirm_danger: bool,
        is_recovery_action: bool,
        source: &str,
    ) -> PilotResult<Value> {
        if self.is_cancelled() {
            return Err(PilotError::Cancelled);
        }
        self.call_raw_inner(
            method,
            params,
            timeout_ms,
            confirm_danger,
            is_recovery_action,
            source,
        )
        .await
    }

    /// Read-only bridge call allowed during post-dispatch verification even after task
    /// cancellation has been requested, so an already-dispatched write can still be verified.
    pub(crate) async fn call_readonly_post_cancel(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
        source: &str,
    ) -> PilotResult<Value> {
        if !crate::guard::is_read_only_method(method) {
            return Err(PilotError::SafetyBlocked {
                method: method.to_string(),
                reason: "post-cancel verification only permits read-only bridge methods".into(),
            });
        }
        self.call_raw_inner(method, params, timeout_ms, false, false, source)
            .await
    }

    async fn call_raw_inner(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
        confirm_danger: bool,
        is_recovery_action: bool,
        source: &str,
    ) -> PilotResult<Value> {

        // Planning describes *all* candidates, including unselected ones. Keep
        // it in the trace, but guard and send exactly the same action payload.
        let action_params = match (method, &params) {
            ("produce_step_choose" | "produce_event_choose", Value::Object(fields))
                if fields.contains_key("planning") =>
            {
                Some(Value::Object(
                    fields.iter()
                        .filter(|(key, _)| key.as_str() != "planning")
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect(),
                ))
            }
            _ => None,
        };
        let cur_state = self.state.current();
        let req = ActionRequest {
            method,
            params: action_params.as_ref().unwrap_or(&params),
            confirm_danger,
            is_recovery_action,
        };
        if let Err(err) = self.guard.enforce(&req, &cur_state) {
            let _ = self.tracer.record_step(
                source,
                method,
                params,
                false,
                0,
                &cur_state,
                Some(err.code().into()),
                err.to_string(),
            );
            return Err(err);
        }

        let t0 = Instant::now();
        let payload = action_params.unwrap_or_else(|| params.clone());
        let call_res = self.backend.call(method, payload, timeout_ms).await;
        let elapsed_ms = t0.elapsed().as_millis() as u64;

        match call_res {
            Ok(resp) if resp.ok => {
                if method == "state" {
                    if let Ok(snap) = serde_json::from_value::<GameSnapshot>(resp.result.clone()) {
                        self.state.update(snap);
                    }
                }
                let post_state = self.state.current();
                if source != "telemetry" {
                    let (error_code, summary) = prepare_action_trace(method, &resp.result);
                    let _ = self.tracer.record_call(
                        source,
                        method,
                        params,
                        error_code.is_none(),
                        elapsed_ms,
                        &post_state,
                        error_code,
                        summary,
                        Some(&resp.result),
                    );
                }
                Ok(resp.result)
            }
            Ok(resp) => {
                let err_info = resp.error.unwrap_or(pilot_protocol::ResponseError {
                    code: "UNKNOWN".into(),
                    message: "bridge returned ok=false".into(),
                });
                let err = if err_info.code == "GAME_TIMEOUT" {
                    PilotError::BridgeTimeout {
                        method: method.to_string(),
                        execution: resp.execution,
                        message: err_info.message,
                    }
                } else {
                    PilotError::BridgeRemote {
                        code: err_info.code,
                        execution: resp.execution,
                        message: err_info.message,
                    }
                };
                self.record_error_and_snapshot(source, method, params, elapsed_ms, &err)
                    .await;
                Err(err)
            }
            Err(err) => {
                self.record_error_and_snapshot(source, method, params, elapsed_ms, &err)
                    .await;
                Err(err)
            }
        }
    }

    async fn record_error_and_snapshot(
        &self,
        source: &str,
        method: &str,
        params: Value,
        elapsed_ms: u64,
        err: &PilotError,
    ) {
        let cur = self.state.current();
        let _ = self.tracer.record_step(
            source,
            method,
            params,
            false,
            elapsed_ms,
            &cur,
            Some(err.code().into()),
            err.to_string(),
        );
        let _ = self.tracer.record_incident(
            &format!("{method} failed: {err}"),
            &self.state.recent_snapshots(),
            &self.state.recent_events(),
            None,
        );
    }

    /// Wait for a useful change before rechecking a script predicate. Expiry is
    /// normal: inventory changes, for example, don't always emit a UI event.
    pub async fn wait_change(&self, timeout_ms: u64) -> PilotResult<bool> {
        if self.is_cancelled() {
            return Err(PilotError::Cancelled);
        }
        if timeout_ms == 0 {
            return Ok(false);
        }
        let mut events = self.subscribe_events();
        let timer = tokio::time::sleep(Duration::from_millis(timeout_ms));
        tokio::pin!(timer);
        loop {
            let wake = self.resume_notify.notified();
            if self.is_cancelled() {
                return Err(PilotError::Cancelled);
            }
            tokio::select! {
                biased;
                _ = wake => continue,
                _ = &mut timer => return Ok(false),
                event = events.recv() => match event {
                    Ok(ev) if ev.kind == BridgeEventKind::Heartbeat => continue,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => return Ok(true),
                    Err(broadcast::error::RecvError::Closed) => {
                        return Err(PilotError::BridgeDisconnected("event channel closed".into()));
                    }
                }
            }
        }
    }

    /// Event-driven wait eliminating busy HTTP polling.
    pub async fn wait_event(
        &self,
        kind: &str,
        expected_screen: Option<&str>,
        timeout_ms: u64,
    ) -> PilotResult<GameSnapshot> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut rx = self.subscribe_events();

        // Fast-path check against current state before waiting.
        let cur = self.state.current();
        if Self::condition_satisfied(kind, expected_screen, &cur) {
            return Ok(cur);
        }

        loop {
            if self.is_cancelled() {
                return Err(PilotError::Cancelled);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                // One final live refresh in case an event was missed.
                let latest = self.refresh_state().await?;
                if Self::condition_satisfied(kind, expected_screen, &latest) {
                    return Ok(latest);
                }
                return Err(PilotError::BridgeTimeout {
                    method: format!("wait_event:{kind}"),
                    execution: ExecutionBoundary::NotStarted,
                    message: format!("condition `{kind}` not met within {timeout_ms}ms"),
                });
            }

            match tokio::time::timeout(remaining.min(Duration::from_millis(500)), rx.recv()).await {
                Ok(Ok(ev)) => {
                    let st = self.state.current();
                    if Self::event_matches(kind, expected_screen, &ev, &st) {
                        return Ok(st);
                    }
                }
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => {
                    let st = self.refresh_state().await?;
                    if Self::condition_satisfied(kind, expected_screen, &st) {
                        return Ok(st);
                    }
                }
                Ok(Err(broadcast::error::RecvError::Closed)) => {
                    return Err(PilotError::BridgeDisconnected("event channel closed".into()));
                }
                Err(_) => {
                    // Periodic gentle check in case bridge hasn't pushed recently.
                    if let Ok(st) = self.refresh_state().await {
                        if Self::condition_satisfied(kind, expected_screen, &st) {
                            return Ok(st);
                        }
                    }
                }
            }
        }
    }

    fn condition_satisfied(kind: &str, expected_screen: Option<&str>, st: &GameSnapshot) -> bool {
        match kind {
            "loading_false" => st.loading == Some(false),
            "loading_true" => st.loading == Some(true),
            "screen" => expected_screen.map_or(false, |s| {
                st.screen.as_deref().map_or(false, |cur| cur.eq_ignore_ascii_case(s))
                    && st.loading != Some(true)
            }),
            "logged_in" => {
                st.user_id.as_deref().map_or(false, |id| !id.is_empty())
                    && st.screen.as_deref() == Some("home")
                    && st.loading != Some(true)
            }
            _ => false,
        }
    }

    fn event_matches(
        kind: &str,
        expected_screen: Option<&str>,
        ev: &BridgeEvent,
        st: &GameSnapshot,
    ) -> bool {
        match kind {
            "layer_changed" => ev.kind == BridgeEventKind::LayerChanged,
            "state_changed" => ev.kind == BridgeEventKind::StateChanged,
            "exam_turn_ready" => ev.kind == BridgeEventKind::ExamTurnReady,
            "pvp_formation_applied" => ev.kind == BridgeEventKind::PvpFormationApplied,
            _ => Self::condition_satisfied(kind, expected_screen, st),
        }
    }

    /// Automatic recovery for `ErrorSheet` and loading stalls.
    pub async fn try_recover_if_needed(&self) -> PilotResult<bool> {
        let _guard = self.recovery_lock.lock().await;
        let st = self.refresh_state().await?;
        if st.error_sheet_active != Some(true) {
            return Ok(false);
        }

        let max_retries = self.guard.config().max_error_sheet_retries;
        let mut fatal_no_retry = false;
        for attempt in 1..=max_retries {
            info!(attempt, max_retries, "attempting ErrorSheet retry");
            let retry_res = self
                .call_raw(
                    "invoke_callback",
                    json!({
                        "path": "Canvas/ErrorSheet(Clone)/Canvas/UIContentArea/SheetMoveRoot/SheetRoot/Buttons/ExecuteButton"
                    }),
                    5000,
                    false,
                    true,
                    "recovery",
                )
                .await;
            if let Ok(v) = &retry_res {
                let m = v.get("message").and_then(|x| x.as_str()).unwrap_or("");
                if m.starts_with("not found:") || m.starts_with("inactive:") {
                    fatal_no_retry = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(1200)).await;
            let after = self.refresh_state().await?;
            if after.error_sheet_active != Some(true) {
                return Ok(true);
            }
        }

        let reason = if fatal_no_retry {
            "Communication ErrorSheet has no retry button (fatal error, e.g. 1001)"
        } else {
            "Communication ErrorSheet persisted after max retries"
        };
        self.request_handoff("error_sheet", reason).await?;
        Ok(true)
    }

    /// Trigger human handoff:
    /// - In GUI mode: captures optional screenshot & incident snapshot, emits notification, and suspends until resumed.
    /// - In CLI mode: captures incident snapshot and fails fast with `HANDOFF_REQUIRED`.
    pub async fn request_handoff(&self, kind: &str, reason: &str) -> PilotResult<()> {
        let _ = self.tracer.record_produce_event(
            json!({"kind":"handoff","cause":kind,"reason":reason}), &self.master.meta(),
        );
        let shot_path = self
            .call_raw("screenshot", json!({}), 4000, false, true, "handoff")
            .await
            .ok()
            .and_then(|v| v.get("path").and_then(|p| p.as_str()).map(str::to_string));

        let incident_path = self
            .tracer
            .record_incident(
                &format!("handoff[{kind}]: {reason}"),
                &self.state.recent_snapshots(),
                &self.state.recent_events(),
                shot_path.as_deref(),
            )
            .ok()
            .map(|p| p.display().to_string());

        match self.handoff_mode {
            HandoffMode::CliFailFast => Err(PilotError::HandoffRequired {
                kind: kind.to_string(),
                reason: reason.to_string(),
            }),
            HandoffMode::GuiSuspend => {
                *self.paused_handoff.write().await = Some(format!("{kind}: {reason}"));
                let _ = self.handoff_tx.send(HandoffEvent {
                    kind: kind.to_string(),
                    reason: reason.to_string(),
                    incident_path,
                });
                loop {
                    let wake = self.resume_notify.notified();
                    if self.is_cancelled() {
                        *self.paused_handoff.write().await = None;
                        return Err(PilotError::Cancelled);
                    }
                    if self.paused_handoff.read().await.is_none() {
                        let _ = self.tracer.record_produce_event(
                            json!({"kind":"resume","cause":kind}), &self.master.meta(),
                        );
                        return Ok(());
                    }
                    wake.await;
                }
            }
        }
    }

    /// Trigger in-game `master_dump` via bridge and compile/reload `.gkmp` automatically.
    pub async fn sync_master_pack(&self, force: bool) -> PilotResult<MasterMeta> {
        // refresh_state merges unobserved fields with older snapshots. A sync
        // must instead use the hash returned by this particular live read.
        let mut state = self.call("state", json!({}), 5000, false, "master_sync").await?;
        let live_hash = match state.get_mut("masterHash").map(Value::take) {
            Some(Value::String(hash)) if !hash.trim().is_empty() => hash,
            _ => return Err(PilotError::Master("live state omitted masterHash".into())),
        };
        if !force && !self.master.needs_rebuild(&live_hash) {
            self.ensure_master_loaded().await?;
            if !self.master.needs_rebuild(&live_hash) {
                return Ok(self.master.meta());
            }
        }

        let dir = MasterDump::new(&self.config.data_dir)?;
        // Strip Windows verbatim `\\?\` prefix so .NET Path.GetFullPath handles it cleanly.
        let dump_dir_str = dir.path()
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_string();
        let dump = self
            .call(
                "master_dump",
                json!({ "outDir": dump_dir_str }),
                60_000,
                false,
                "master_sync",
            )
            .await?;
        let manager = Arc::clone(&self.master);
        tokio::task::spawn_blocking(move || manager.rebuild_from_dump_dir(&dir, &dump, &live_hash))
            .await.map_err(|e| PilotError::Master(format!("master pack worker: {e}")))?
    }

    /// Standalone desktop/CLI computation, cancellable through StopCurrent.
    pub async fn contest(&self, request: Value) -> PilotResult<Value> {
        let _task = self.begin_task("contest".into())?;
        self.contest_in_task(request).await
    }

    /// Live contest formation optimization (reads live inventory and resolves pair strategies).
    pub async fn contest_optimize_live(&self, options: Value) -> PilotResult<Value> {
        let _task = self.begin_task("contest_optimize".into())?;
        self.optimize_contest_in_task(None, options).await
    }

    /// Guarded live write + post-condition verification for applying a contest formation.
    pub async fn contest_apply_formation(&self, request: Value) -> PilotResult<Value> {
        let _task = self.begin_task("contest_apply".into())?;
        self.apply_contest_formation_in_task(request).await
    }

    /// Nested solvers share the parent task's cancellation and trace identity.
    pub async fn contest_in_task(&self, request: Value) -> PilotResult<Value> {
        let cancel = self.running_task.lock().unwrap().as_ref()
            .map(|task| Arc::clone(&task.cancelled))
            .ok_or_else(|| PilotError::Other("contest requires an active task".into()))?;
        if cancel.load(Ordering::Relaxed) {
            return Err(PilotError::Cancelled);
        }
        let running_slot = Arc::clone(&self.running_task);
        let cancel_ref = Arc::clone(&cancel);
        let progress: Arc<dyn Fn(Value) + Send + Sync> = Arc::new(move |value: Value| {
            if let Ok(mut guard) = running_slot.lock() {
                if let Some(task) = guard.as_mut() {
                    if Arc::ptr_eq(&task.cancelled, &cancel_ref)
                        && !cancel_ref.load(Ordering::Relaxed)
                    {
                        task.progress = Some(value);
                    }
                }
            }
        });
        contest::run(Arc::clone(&self.master), request, cancel, Some(progress)).await
    }

    /// Evaluate before dispatch. No access to the exam session or the game
    /// from the worker, and no historical plan survives a master reload.
    async fn run_deck_worker<F>(&self, timeout_msg: &'static str, f: F) -> PilotResult<Value>
    where
        F: FnOnce(Arc<engine_core::Master>, Instant) -> PilotResult<Value> + Send + 'static,
    {
        let start = Instant::now();
        let solve = async {
            if self.is_cancelled() {
                return Err(PilotError::Cancelled);
            }
            self.ensure_master_loaded().await?;
            let master = self.master.master()?;
            let result = tokio::task::spawn_blocking(move || f(master, start))
                .await
                .map_err(|e| PilotError::Solver(format!("deck worker: {e}")))??;
            if self.is_cancelled() {
                return Err(PilotError::Cancelled);
            }
            Ok(result)
        };
        tokio::time::timeout_at((start + Duration::from_secs(10)).into(), solve)
            .await
            .map_err(|_| PilotError::Solver(timeout_msg.into()))?
    }

    pub async fn choose_card(&self, request: Value) -> PilotResult<Value> {
        self.run_deck_worker("card decision timed out", move |master, start| {
            deck::choose(master, request, start)
        })
        .await
    }

    pub async fn choose_deck_mutation(&self, request: Value) -> PilotResult<Value> {
        self.run_deck_worker("deck mutation decision timed out", move |master, start| {
            deck::choose_mutation(master, request, start)
        })
        .await
    }

    pub async fn evaluate_memory_loadouts(&self, request: Value) -> PilotResult<Value> {
        self.run_deck_worker("memory loadout evaluation timed out", move |master, start| {
            deck::evaluate_memory_loadouts(master, request, start)
        })
        .await
    }

    pub async fn solve_exam(&self, req: ExamSolveRequest) -> PilotResult<ExamSolveResult> {
        self.ensure_master_loaded().await?;
        self.solver.solve_exam(req).await
    }

    pub fn reset_exam_session(&self) {
        self.solver.reset_exam_session();
        self.tracer.reset_exam_capture();
    }

    pub fn exam_session_info(&self) -> ExamSessionSummary {
        self.solver.exam_session_summary()
    }

    /// Read-only estimate for the next fresh plan. Does not start a search or a session.
    pub fn effort_estimate(&self, effort: Effort, phase: EffortPhase) -> EffortEstimate {
        self.solver.effort_estimate(effort, phase)
    }

    /// Check the local rules before committing to a run that requires native search.
    pub async fn require_master(&self) -> PilotResult<()> {
        self.ensure_master_loaded().await?;
        self.master.master().map(|_| ())
    }

    async fn ensure_master_loaded(&self) -> PilotResult<()> {
        if !self.master.is_loaded() && self.master.pack_path().exists() {
            let m = Arc::clone(&self.master);
            tokio::task::spawn_blocking(move || m.load_cached())
                .await
                .map_err(|e| PilotError::Master(e.to_string()))??;
        }
        Ok(())
    }

    /// Stateful exam step on a provided `exam_state` snapshot.
    /// Uses `gakumas-engine::seedlock-fast` (Zero-NN) when `.gkmp` is available, and seamlessly
    /// falls back to the game's native `exam_forecast` (or first legal card/end turn) if the
    /// solver cannot handle an unsupported lesson/gimmick or master pack is missing.
    pub async fn solve_exam_state(
        &self,
        exam_state: Value,
        opts: LiveExamStepOptions,
    ) -> PilotResult<ExamSolveResult> {
        validate_live_exam_step_options(&opts)?;
        let cancel = self.running_task.lock().unwrap().as_ref().map(|t| Arc::clone(&t.cancelled));
        if cancel.as_ref().is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(PilotError::Cancelled);
        }

        let turn = exam_state
            .get("currentTurn")
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;

        // If card selection overlay is active, try solver first; fallback picks first `min` indices.
        let select_active = exam_state
            .pointer("/selectOverlay/active")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if opts.reset_session { self.tracer.reset_exam_capture(); }
        let solved = if self.ensure_master_loaded().await.is_ok() && self.master.is_loaded() {
            self.solver.step_live_exam_in_task(exam_state.clone(), opts.clone(), cancel.clone()).await
        } else {
            Err(PilotError::Master("master.gkmp not loaded".into()))
        };
        if cancel.as_ref().is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(PilotError::Cancelled);
        }
        let res = match solved {
            Ok(res) => res,
            Err(PilotError::Cancelled) => return Err(PilotError::Cancelled),
            Err(error) => {
                let reason = error.to_string();
                warn!("exam solver fallback on turn {turn}: {reason}");
                let fallback = self.fallback_exam_decision(&exam_state, select_active, &reason).await;
                self.solver.record_fallback_decision(turn, fallback.action.clone(), &fallback.source, &reason);
                fallback
            }
        };
        let post_state = self.state.current();
        let drift = res
            .raw
            .get("driftReason")
            .and_then(Value::as_str)
            .map(str::to_string);
        let score_diff = match (res.raw.pointer("/priorExpected/score").and_then(Value::as_i64),
            exam_state["score"].as_i64()) {
            (Some(old), Some(actual)) if drift.is_some() => Some(actual - old),
            _ => res.raw.get("scoreDiff").and_then(Value::as_i64),
        };
        let mut summary = match &drift {
            Some(d) => format!("{} drift={d}", res.source),
            None => res.source.clone(),
        };
        if let Some(sd) = score_diff.filter(|&d| d != 0) {
            summary.push_str(&format!(" scoreDiff={sd:+}"));
        }
        let planned_lesson_mult_permil =
            res.raw.get("plannedLessonMult").and_then(Value::as_f64);
        let planned_mult = planned_lesson_mult_permil.map(|p| 1.0 + p / 1000.0);
        let mut params = json!({
            "turn": turn,
            "score": exam_state.get("score").and_then(Value::as_i64).unwrap_or(0),
            "plannedScore": res.raw.pointer("/priorExpected/score").filter(|_| drift.is_some())
                .or_else(|| res.raw.get("plannedScore")),
            "scoreDiff": score_diff,
            "handDrift": res.raw.get("handDrift"),
            "supportCardSource": exam_state.get("supportCardSource"),
            "supportCardCount": exam_state.get("supportCards").and_then(Value::as_array).map(Vec::len),
            "stamina": exam_state.get("stamina").and_then(Value::as_i64).unwrap_or(0),
            "plannedStamina": res.raw.pointer("/priorExpected/stamina").filter(|_| drift.is_some())
                .or_else(|| res.raw.get("plannedStamina")),
            "conc": exam_state.pointer("/statusValues/lessonBuff").and_then(Value::as_i64).unwrap_or(0),
            "plannedConc": res.raw.get("plannedConc"),
            "good": exam_state.pointer("/statusValues/parameterBuffTurn").and_then(Value::as_i64).unwrap_or(0),
            "plannedGood": res.raw.get("plannedGood"),
            "plannedExcellent": res.raw.get("plannedExcellent"),
            "mult": exam_state.pointer("/statusValues/lessonParameterMultiple"),
            "plannedMult": planned_mult,
            "plannedLessonMultPermil": res.raw.get("plannedLessonMult"),
            "plays": exam_state.get("turnCardPlayCount").and_then(Value::as_i64).unwrap_or(0),
            "add": exam_state.get("playableValueAddCount").and_then(Value::as_i64).unwrap_or(0),
            "playEnd": exam_state.get("isTurnCardPlayEnd").and_then(Value::as_bool).unwrap_or(false),
            "action": res.action,
            "card": res.raw.get("actionCardId"),
            "expectedScore": res.expected_score,
            "expectedStamina": res.raw.get("stamina").or_else(|| res.raw.get("expectedStamina")),
        });
        // Record the budget actually passed to the open solver. Keep the original
        // request intact until the blind fallback has finished.
        let mut recorded = opts;
        if let Some(ms) = res.raw.pointer("/effortEstimate/budgetMs").and_then(Value::as_u64) {
            recorded.budget_ms = ms;
            params["effortEstimate"] = res.raw["effortEstimate"].clone();
        }
        match self.tracer.capture_solver(&exam_state, &recorded, &res, &self.master.meta()) {
            Ok(fields) => params.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone()),
            Err(e) => warn!("exam capture failed: {e}"),
        }
        let _ = self.tracer.record_step(
            "solver",
            "solver_step",
            params,
            true,
            res.elapsed_ms.round() as u64,
            &post_state,
            None,
            summary,
        );
        Ok(res)
    }

    /// Reads live `exam_state` from the connected bridge and computes the recommended action
    /// without executing it (used by `gkpilot exam-solve` and the GUI Solve Preview button).
    pub async fn solve_live_exam(&self, opts: LiveExamStepOptions) -> PilotResult<ExamSolveResult> {
        let state = self
            .call("exam_state", json!({}), 8000, false, "solver")
            .await?;
        if !state.get("active").and_then(Value::as_bool).unwrap_or(false) {
            return Err(PilotError::Solver("no active exam screen".into()));
        }
        self.solve_exam_state(state, opts).await
    }

    async fn fallback_exam_decision(
        &self,
        exam_state: &Value,
        select_active: bool,
        reason: &str,
    ) -> ExamSolveResult {
        if select_active {
            let min_k = exam_state
                .pointer("/selectOverlay/min")
                .and_then(Value::as_u64)
                .unwrap_or(1) as usize;
            let count = exam_state
                .pointer("/selectOverlay/cards")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            let picks: Vec<usize> = (0..min_k.min(count)).collect();
            return ExamSolveResult {
                mode: "fallback".into(),
                source: "select-fallback".into(),
                action: json!(["select", picks]),
                expected_score: None,
                elapsed_ms: 0.0,
                rollouts: 0,
                seed_locked: false,
                raw: json!({ "fallbackReason": reason }),
            };
        }

        // Try game-native `exam_forecast` when connected.
        if self.backend.is_connected() {
            if let Ok(fc) = self.call("exam_forecast", json!({}), 5000, false, "solver_fallback").await {
                if let Some(idx) = fc.get("recommendIndex").and_then(Value::as_i64) {
                    if idx >= 0 {
                        return ExamSolveResult {
                            mode: "fallback".into(),
                            source: "game-forecast".into(),
                            action: json!(["play", idx]),
                            expected_score: None,
                            elapsed_ms: 0.0,
                            rollouts: 0,
                            seed_locked: false,
                            raw: json!({ "fallbackReason": reason, "forecast": fc }),
                        };
                    }
                }
            }
        }

        // Last resort: first playable hand card, else end turn.
        if let Some(hand) = exam_state.get("hand").and_then(Value::as_array) {
            for (i, c) in hand.iter().enumerate() {
                if c.get("playable").and_then(Value::as_bool) != Some(false) {
                    return ExamSolveResult {
                        mode: "fallback".into(),
                        source: "first-playable".into(),
                        action: json!(["play", i]),
                        expected_score: None,
                        elapsed_ms: 0.0,
                        rollouts: 0,
                        seed_locked: false,
                        raw: json!({ "fallbackReason": reason }),
                    };
                }
            }
        }

        ExamSolveResult {
            mode: "fallback".into(),
            source: "end-turn-fallback".into(),
            action: json!(["end"]),
            expected_score: None,
            elapsed_ms: 0.0,
            rollouts: 0,
            seed_locked: false,
            raw: json!({ "fallbackReason": reason }),
        }
    }

    pub fn export_bundle(&self, run_id: Option<&str>, out_path: Option<&Path>) -> PilotResult<PathBuf> {
        self.tracer.export_bundle(run_id, out_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::MockBackend;

    #[tokio::test]
    async fn progress_belongs_to_the_running_task() {
        let tmp = std::env::temp_dir().join(format!("pilot-progress-{}", uuid::Uuid::new_v4()));
        let cfg = PilotConfig {
            runs_dir: tmp.join("runs"),
            master_pack_path: tmp.join("missing.gkmp"),
            ..PilotConfig::default()
        };
        let engine = PilotEngine::new(cfg, Arc::new(MockBackend::new()), HandoffMode::GuiSuspend).unwrap();
        let first = engine.begin_task("first".into()).unwrap();
        engine.report_progress(json!({"completed": 3})).unwrap();
        assert_eq!(engine.status().await.task_progress, Some(json!({"completed": 3})));
        engine.request_cancel();
        assert!(matches!(engine.report_progress(json!({})), Err(PilotError::Cancelled)));
        drop(first);
        assert!(engine.status().await.task_progress.is_none());
        let _second = engine.begin_task("second".into()).unwrap();
        assert!(engine.status().await.task_progress.is_none());
        assert!(!tmp.exists(), "progress alone must not create a trace directory");
    }

    #[tokio::test]
    async fn stale_contest_cancel_cannot_stop_a_successor_or_poison_reads() {
        let tmp = std::env::temp_dir().join(format!("pilot-cancel-{}", uuid::Uuid::new_v4()));
        let cfg = PilotConfig {
            runs_dir: tmp.join("runs"),
            master_pack_path: tmp.join("missing.gkmp"),
            ..PilotConfig::default()
        };
        let engine = PilotEngine::new(cfg, Arc::new(MockBackend::new()), HandoffMode::GuiSuspend).unwrap();
        let first = engine.begin_contest_task("first".into()).unwrap();
        assert!(engine.cancel_contest("first"));
        assert!(matches!(engine.contest_in_task(json!({})).await, Err(PilotError::Cancelled)));
        drop(first);

        assert!(!engine.cancel_contest("first"));
        engine.request_cancel();
        engine.refresh_state().await.unwrap();

        let second = engine.begin_contest_task("second".into()).unwrap();
        assert!(!engine.cancel_contest("first"));
        assert!(!engine.is_cancelled());
        engine.request_cancel();
        assert!(engine.is_cancelled());
        drop(second);

        let _script = engine.begin_task("first".into()).unwrap();
        assert!(!engine.cancel_contest("first"));
        engine.refresh_state().await.unwrap();
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[tokio::test]
    async fn cancel_contest_wakes_async_waiters_for_optimize_tasks() {
        let tmp = std::env::temp_dir().join(format!("pilot-cancel-wake-{}", uuid::Uuid::new_v4()));
        let cfg = PilotConfig {
            runs_dir: tmp.join("runs"),
            master_pack_path: tmp.join("missing.gkmp"),
            ..PilotConfig::default()
        };
        let engine = PilotEngine::new(cfg, Arc::new(MockBackend::new()), HandoffMode::GuiSuspend).unwrap();
        let _task = engine.begin_contest_optimize_task("opt-1".into()).unwrap();
        let t0 = Instant::now();
        let (wait_res, cancelled) = tokio::join!(engine.wait_change(5_000), async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            engine.cancel_contest("opt-1")
        });
        assert!(cancelled);
        assert!(matches!(wait_res, Err(PilotError::Cancelled)));
        assert!(t0.elapsed() < Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn nested_contest_honors_script_cancellation_without_touching_the_game() {
        let mock = Arc::new(MockBackend::new());
        let mut cfg = PilotConfig::default();
        cfg.master_pack_path = std::env::temp_dir().join(format!("{}.gkmp", uuid::Uuid::new_v4()));
        let engine = PilotEngine::new(cfg, mock.clone(), HandoffMode::CliFailFast).unwrap();
        let request = json!({"snapshot":{"rules":{"masterHash":"local"}}});
        let script = engine.begin_task("daily/contest.lua".into()).unwrap();
        let run_id = engine.tracer().current_run_id();
        engine.request_cancel();
        assert!(matches!(engine.contest(request.clone()).await, Err(PilotError::Other(_))));
        assert!(matches!(engine.contest_in_task(request.clone()).await, Err(PilotError::Cancelled)));
        assert_eq!(engine.status().await.running_task.as_deref(), Some("daily/contest.lua"));
        assert_eq!(engine.tracer().current_run_id(), run_id);
        assert!(engine.is_cancelled());
        drop(script);
        assert!(matches!(engine.contest(request).await, Err(PilotError::Master(_))));
        assert!(engine.status().await.running_task.is_none());
        assert!(mock.recorded_calls().await.is_empty());
    }

    #[tokio::test]
    async fn sync_rejects_unobserved_hash_instead_of_reusing_previous_state() {
        let mock = Arc::new(MockBackend::new());
        let tmp = std::env::temp_dir().join(format!("pilot-sync-{}", uuid::Uuid::new_v4()));
        let mut cfg = PilotConfig::default();
        cfg.runs_dir = tmp.join("runs");
        cfg.data_dir = tmp.join("data");
        cfg.master_pack_path = tmp.join("missing.gkmp");
        let engine = PilotEngine::new(cfg, mock.clone(), HandoffMode::CliFailFast).unwrap();
        engine.refresh_state().await.unwrap();
        mock.set_response("state", json!({"source":"memory"})).await;
        let result = engine.sync_master_pack(true).await;
        std::fs::remove_dir_all(tmp).unwrap();
        assert!(matches!(result, Err(PilotError::Master(_))));
        assert!(mock.recorded_calls().await.iter().all(|(method, _)| method == "state"));
    }

    #[tokio::test]
    async fn planning_metadata_stays_in_trace_without_authorizing_unsafe_actions() {
        let tmp = std::env::temp_dir().join(format!("pilot-planning-{}", uuid::Uuid::new_v4()));
        let mut cfg = PilotConfig::default();
        cfg.runs_dir = tmp.clone();
        let mock = Arc::new(MockBackend::new());
        let engine = PilotEngine::new(cfg, mock.clone(), HandoffMode::CliFailFast).unwrap();
        let planning = json!({"candidates":[{
            "source":"school-phase:paid-bound:event-detail-school-001-produce_006-plan3-early-01"
        }]});
        for (method, mut params) in [
            ("produce_step_choose", json!({"step":"EventSchool"})),
            ("produce_event_choose", json!({"index":2})),
        ] {
            mock.set_response(method, json!({"message":"ok"})).await;
            params["planning"] = planning.clone();
            engine.call(method, params, 500, false, "lua").await.unwrap();
        }
        for (method, params) in [
            ("produce_step_choose", json!({"step":"paid","planning":planning})),
            ("produce_event_choose", json!({"index":1,"extra":{"path":"jewel"},"planning":planning})),
            ("click_path", json!({"path":"リタイア","planning":planning})),
            ("click_path", json!({"path":"button","planning":planning})),
        ] {
            assert!(matches!(
                engine.call(method, params, 500, false, "lua").await,
                Err(PilotError::SafetyBlocked { .. })
            ));
        }
        assert_eq!(mock.recorded_calls().await, vec![
            ("produce_step_choose".to_owned(), json!({"step":"EventSchool"})),
            ("produce_event_choose".to_owned(), json!({"index":2})),
        ]);
        let path = tmp.join(engine.tracer().current_run_id()).join("steps.jsonl");
        let steps = std::fs::read_to_string(path).unwrap();
        std::fs::remove_dir_all(tmp).unwrap();
        for line in steps.lines().take(2) {
            let row: Value = serde_json::from_str(line).unwrap();
            assert_eq!(row["ok"], true);
            assert_eq!(row["params"]["planning"], planning);
        }
    }

    #[tokio::test]
    async fn change_wait_ignores_heartbeats_and_observes_cancellation() {
        let mock = Arc::new(MockBackend::new());
        let engine = PilotEngine::new(PilotConfig::default(), mock.clone(), HandoffMode::CliFailFast).unwrap();
        let (changed, ()) = tokio::join!(engine.wait_change(1000), async {
            tokio::task::yield_now().await;
            mock.emit_event(BridgeEvent {
                seq: 1, ts_ms: 1, kind: BridgeEventKind::LayerChanged,
                payload: json!({"topLayer": "Reward", "layersActive": true}),
            });
        });
        assert!(changed.unwrap());
        assert_eq!(engine.state_store().current().top_layer.as_deref(), Some("Reward"));
        let (changed, ()) = tokio::join!(engine.wait_change(10), async {
            mock.emit_event(BridgeEvent {
                seq: 2, ts_ms: 2, kind: BridgeEventKind::Heartbeat, payload: json!({}),
            });
        });
        assert!(!changed.unwrap());
        let _task = engine.begin_task("wait".into()).unwrap();
        let (cancelled, ()) = tokio::join!(engine.wait_change(1000), async {
            tokio::task::yield_now().await;
            engine.request_cancel();
        });
        assert!(matches!(cancelled, Err(PilotError::Cancelled)));
        assert!(matches!(engine.wait_change(0).await, Err(PilotError::Cancelled)));
    }

    #[test]
    fn structured_action_status_takes_precedence_over_message_text() {
        let (err, summary) = prepare_action_trace("exchange_buy", &json!({
            "status": "blocked", "message": "exchange_requested is not valid for this currency"
        }));
        assert_eq!(err.as_deref(), Some("ACTION_BLOCKED"));
        assert!(summary.contains("currency"));
        let (err, summary) = prepare_action_trace("exchange_buy", &json!({"status": "requested"}));
        assert!(err.is_none());
        assert!(summary.contains("requested"));
        assert!(prepare_action_trace("produce_state", &json!({"status": "Playing"})).0.is_none());
    }

    #[tokio::test]
    async fn idol_business_failure_is_visible_in_steps_and_returned_to_lua() {
        let tmp = std::env::temp_dir().join(format!("pilot-idol-{}", uuid::Uuid::new_v4()));
        let mut cfg = PilotConfig::default();
        cfg.runs_dir = tmp.clone();
        let mock = Arc::new(MockBackend::new());
        let engine = PilotEngine::new(cfg, mock.clone(), HandoffMode::CliFailFast).unwrap();
        let method = "produce_select_idol";
        for message in ["IDOL_CONFIRM_NOT_READY: transitioning", "idol selected & confirmed: Agitato"] {
            mock.set_response(method, json!({"message":message})).await;
            let result = engine.call(method, json!({"confirm":true}), 500, false, "lua").await.unwrap();
            assert_eq!(result["message"], message);
        }
        let path = tmp.join(engine.tracer().current_run_id()).join("steps.jsonl");
        let steps = std::fs::read_to_string(path).unwrap();
        std::fs::remove_dir_all(tmp).unwrap();
        let rows: Vec<Value> = steps.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(rows[0]["ok"], false);
        assert_eq!(rows[0]["errorCode"], "IDOL_CONFIRM_NOT_READY");
        assert_eq!(rows[0]["summary"], "IDOL_CONFIRM_NOT_READY: transitioning");
        assert_eq!(rows[1]["ok"], true);
        assert!(rows[1]["errorCode"].is_null());
    }

    #[tokio::test]
    async fn solve_exam_state_propagates_invalid_ismcts_target_score_error() {
        let tmp = std::env::temp_dir().join(format!("gkpilot-engine-test-{}", uuid::Uuid::new_v4()));
        let mut cfg = PilotConfig::default();
        cfg.runs_dir = tmp.clone();
        cfg.master_pack_path = tmp.join("missing.gkmp");

        let engine = PilotEngine::new(cfg, Arc::new(MockBackend::new()), HandoffMode::CliFailFast)
            .unwrap();
        let err = engine
            .solve_exam_state(
                json!({ "active": true, "currentTurn": 1, "hand": [] }),
                LiveExamStepOptions {
                    mode: "ismcts".into(),
                    target_score: Some(2000),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(err.to_string().contains("ismcts"));
    }
}
