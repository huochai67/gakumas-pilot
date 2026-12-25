#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Local, Timelike};
use pilot_core::{
    BepInExTcpBackend, ControlServer, HandoffMode, LiveExamStepOptions, PilotConfig, PilotEngine,
};
use pilot_lua::{
    LuaRunOutput, LuaRunner, RunApproval, ScriptEntry, ScriptManifest, ScriptWatcher,
};
use pilot_protocol::{
    ContestStateDto, ControlRequest, ControlResponse, ExamSessionSummary, GameSnapshot, RunStatusDto,
};
use serde_json::{json, Value};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{Emitter, Manager, State, WindowEvent};
use tokio::sync::Mutex;
use tracing::{info, warn};

struct AppState {
    engine: Arc<PilotEngine>,
    runner: Arc<LuaRunner>,
    config_path: PathBuf,
    _watcher: Option<ScriptWatcher>,
    task_lock: Arc<Mutex<()>>,
}

#[tauri::command]
async fn get_status(state: State<'_, AppState>) -> Result<RunStatusDto, String> {
    Ok(state.engine.status().await)
}

#[tauri::command]
async fn connect_bridge(state: State<'_, AppState>) -> Result<Value, String> {
    let hello = state.engine.connect().await.map_err(|e| e.to_string())?;
    serde_json::to_value(hello).map_err(|e| e.to_string())
}

#[tauri::command]
async fn disconnect_bridge(state: State<'_, AppState>) -> Result<(), String> {
    state.engine.disconnect().await;
    Ok(())
}

#[tauri::command]
async fn refresh_state(state: State<'_, AppState>) -> Result<GameSnapshot, String> {
    state.engine.refresh_state().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_scripts(state: State<'_, AppState>) -> Result<Vec<ScriptEntry>, String> {
    state.runner.list_scripts().map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_script_manifests(state: State<'_, AppState>) -> Result<Vec<ScriptManifest>, String> {
    state.runner.discover_manifests().map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_script_config(
    state: State<'_, AppState>,
    namespace: String,
    defaults: Option<Value>,
) -> Result<Value, String> {
    state
        .runner
        .config_store()
        .load_merged(&namespace, defaults.as_ref(), None, false)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_script_config(
    state: State<'_, AppState>,
    namespace: String,
    value: Value,
) -> Result<(), String> {
    state
        .runner
        .config_store()
        .save(&namespace, &value)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn reset_script_config(
    state: State<'_, AppState>,
    namespace: String,
    defaults: Option<Value>,
) -> Result<Value, String> {
    let store = state.runner.config_store();
    if let Some(defs) = defaults {
        store.save(&namespace, &defs).map_err(|e| e.to_string())?;
        Ok(defs)
    } else {
        store.delete(&namespace).map_err(|e| e.to_string())?;
        Ok(json!({}))
    }
}

#[tauri::command]
async fn read_live(state: State<'_, AppState>, method: String) -> Result<Value, String> {
    if !pilot_core::guard::is_read_only_method(&method) {
        return Err(format!("not a read-only method: {method}"));
    }
    state.engine.call(&method, json!({}), 3000, false, "telemetry")
        .await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn eval_offline(
    state: State<'_, AppState>,
    code: String,
    snapshot: Value,
) -> Result<LuaRunOutput, String> {
    state.runner.eval_offline(&code, &snapshot).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn read_script(state: State<'_, AppState>, rel_path: String) -> Result<String, String> {
    let path = safe_script_join(state.runner.scripts_dir(), &rel_path)?;
    fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))
}

#[tauri::command]
async fn save_script(
    state: State<'_, AppState>,
    rel_path: String,
    content: String,
    create_new: bool,
) -> Result<(), String> {
    let path = safe_script_join(state.runner.scripts_dir(), &rel_path)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // A new draft must never replace an existing task, even if a watcher update is pending.
    fs::OpenOptions::new().write(true).create_new(create_new).truncate(!create_new)
        .open(&path).and_then(|mut file| file.write_all(content.as_bytes()))
        .map_err(|e| format!("write {}: {e}", path.display()))
}

#[tauri::command]
async fn run_script(
    state: State<'_, AppState>,
    script: String,
    args: Option<Value>,
    confirm_danger: Option<bool>,
    confirm_tower_retire: Option<bool>,
) -> Result<LuaRunOutput, String> {
    let _guard = state
        .task_lock
        .try_lock()
        .map_err(|_| "another task is already running".to_string())?;
    state
        .runner
        .run_script(&script, args.unwrap_or_else(|| json!({})), RunApproval {
            confirm_danger: confirm_danger.unwrap_or(false),
            tower_retire: confirm_tower_retire.unwrap_or(false),
        })
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn eval_lua(
    state: State<'_, AppState>,
    code: String,
    confirm_danger: Option<bool>,
) -> Result<LuaRunOutput, String> {
    let _guard = state.task_lock.try_lock().map_err(|_| "another task is already running")?;
    state.runner.eval_task(&code, confirm_danger.unwrap_or(false)).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn contest_state(state: State<'_, AppState>) -> Result<ContestStateDto, String> {
    state.engine.contest_state().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn contest(
    state: State<'_, AppState>,
    request_id: String,
    revision: String,
    samples: u32,
) -> Result<Value, String> {
    let _guard = state.task_lock.try_lock().map_err(|_| "another task is already running")?;
    let _task = state.engine.begin_contest_task(request_id).map_err(|e| e.to_string())?;
    state.engine.estimate_contest_in_task(&revision, samples).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn contest_optimize(
    state: State<'_, AppState>,
    request_id: String,
    revision: String,
    options: Value,
) -> Result<Value, String> {
    let _guard = state.task_lock.try_lock().map_err(|_| "another task is already running")?;
    let _task = state
        .engine
        .begin_contest_optimize_task(request_id)
        .map_err(|e| e.to_string())?;
    state
        .engine
        .optimize_contest_in_task(Some(&revision), options)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn contest_apply_formation(
    state: State<'_, AppState>,
    request: Value,
) -> Result<Value, String> {
    let _guard = state.task_lock.try_lock().map_err(|_| "another task is already running")?;
    state
        .engine
        .contest_apply_formation(request)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn cancel_contest(state: State<'_, AppState>, request_id: String) -> bool {
    state.engine.cancel_contest(&request_id)
}

#[tauri::command]
async fn stop_task(state: State<'_, AppState>) -> Result<(), String> {
    state.engine.request_cancel();
    Ok(())
}

#[tauri::command]
async fn resume_handoff(state: State<'_, AppState>) -> Result<(), String> {
    state.engine.resume_handoff().await;
    Ok(())
}

#[tauri::command]
async fn call_bridge(
    state: State<'_, AppState>,
    method: String,
    params: Option<Value>,
    confirm_danger: Option<bool>,
) -> Result<Value, String> {
    let _guard = if pilot_core::guard::is_read_only_method(&method) {
        None
    } else {
        Some(state.task_lock.try_lock().map_err(|_| "another task is already running")?)
    };
    state
        .engine
        .call(
            &method,
            params.unwrap_or_else(|| json!({})),
            12_000,
            confirm_danger.unwrap_or(false),
            "gui",
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn sync_master_pack(state: State<'_, AppState>, force: Option<bool>) -> Result<Value, String> {
    let meta = state
        .engine
        .sync_master_pack(force.unwrap_or(false))
        .await
        .map_err(|e| e.to_string())?;
    serde_json::to_value(meta).map_err(|e| e.to_string())
}

#[tauri::command]
async fn export_bundle(
    state: State<'_, AppState>,
    run_id: Option<String>,
) -> Result<String, String> {
    let path = state
        .engine
        .export_bundle(run_id.as_deref(), None)
        .map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

#[tauri::command]
async fn launch_game(state: State<'_, AppState>) -> Result<String, String> {
    let launch = &state.engine.config().launch;
    let exe = launch
        .executable
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "launch.executable is not configured in pilot.toml".to_string())?;
    let mut cmd = Command::new(exe);
    cmd.args(&launch.args);
    if let Some(ref wd) = launch.working_dir {
        if !wd.trim().is_empty() {
            cmd.current_dir(wd);
        }
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn `{exe}`: {e}"))?;
    Ok(format!("launched pid={}", child.id()))
}

#[tauri::command]
async fn get_config(state: State<'_, AppState>) -> Result<PilotConfig, String> {
    PilotConfig::load_or_default(&state.config_path).map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_config(state: State<'_, AppState>, cfg: PilotConfig) -> Result<(), String> {
    cfg.save(&state.config_path).map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_exam_session(state: State<'_, AppState>) -> Result<ExamSessionSummary, String> {
    Ok(state.engine.exam_session_info())
}

#[tauri::command]
async fn solve_live_exam(
    state: State<'_, AppState>,
    mode: Option<String>,
    budget_ms: Option<u64>,
) -> Result<Value, String> {
    let mut opts = LiveExamStepOptions::default();
    if let Some(m) = mode {
        opts.mode = m;
    }
    if let Some(b) = budget_ms {
        opts.budget_ms = b;
    }
    let res = state
        .engine
        .solve_live_exam(opts)
        .await
        .map_err(|e| e.to_string())?;
    serde_json::to_value(res).map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RunEntryDto {
    run_id: String,
    modified_ms: u64,
    steps_bytes: u64,
    step_count: usize,
    has_bundle: bool,
}

#[tauri::command]
async fn list_runs(state: State<'_, AppState>, limit: Option<usize>) -> Result<Vec<RunEntryDto>, String> {
    let dir = &state.engine.config().runs_dir;
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    let rd = std::fs::read_dir(dir).map_err(|e| e.to_string())?;
    for ent in rd.flatten() {
        let path = ent.path();
        if !path.is_dir() {
            continue;
        }
        let Some(run_id) = path.file_name().and_then(|s| s.to_str()).map(str::to_string) else {
            continue;
        };
        let steps_path = path.join("steps.jsonl");
        let meta = std::fs::metadata(&steps_path)
            .or_else(|_| std::fs::metadata(&path))
            .ok();
        let modified_ms = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let steps_bytes = std::fs::metadata(&steps_path).map(|m| m.len()).unwrap_or(0);
        let step_count = if steps_bytes > 0 && steps_bytes < 8 * 1024 * 1024 {
            std::fs::read(&steps_path)
                .map(|b| b.iter().filter(|&&c| c == b'\n').count())
                .unwrap_or(0)
        } else {
            0
        };
        let has_bundle = std::fs::read_dir(&path)
            .ok()
            .map(|mut r| {
                r.any(|f| {
                    f.ok()
                        .and_then(|x| x.file_name().to_str().map(|n| n.ends_with(".json")))
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false);
        entries.push(RunEntryDto {
            run_id,
            modified_ms,
            steps_bytes,
            step_count,
            has_bundle,
        });
    }
    entries.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
    entries.truncate(limit.unwrap_or(40).clamp(1, 200));
    Ok(entries)
}

#[tauri::command]
async fn read_run_steps(
    state: State<'_, AppState>,
    run_id: String,
    tail: Option<usize>,
) -> Result<Vec<Value>, String> {
    if run_id.contains("..") || run_id.contains('/') || run_id.contains('\\') {
        return Err("invalid run_id".into());
    }
    let steps_path = state.engine.config().runs_dir.join(&run_id).join("steps.jsonl");
    if !steps_path.exists() {
        return Ok(Vec::new());
    }
    let content = std::fs::read_to_string(&steps_path).map_err(|e| e.to_string())?;
    let max_lines = tail.unwrap_or(120).clamp(10, 500);
    let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(max_lines);
    let mut out = Vec::with_capacity(lines.len() - start);
    for line in &lines[start..] {
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            out.push(v);
        }
    }
    out.reverse();
    Ok(out)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ScreenshotDto {
    width: u64,
    height: u64,
    bytes: u64,
    data_url: String,
}

#[tauri::command]
async fn capture_screenshot(state: State<'_, AppState>) -> Result<ScreenshotDto, String> {
    let v = state
        .engine
        .call("screenshot", json!({}), 10_000, false, "gui")
        .await
        .map_err(|e| e.to_string())?;
    let b64 = v
        .get("pngBase64")
        .or_else(|| v.get("base64"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            let note = v.get("note").and_then(Value::as_str).unwrap_or("empty pngBase64");
            format!("in-memory screenshot unavailable: {note}")
        })?;
    let width = v.get("width").and_then(Value::as_u64).unwrap_or(0);
    let height = v.get("height").and_then(Value::as_u64).unwrap_or(0);
    let bytes = v
        .get("bytes")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| (b64.len() * 3 / 4) as u64);
    let data_url = if b64.starts_with("data:") {
        b64.to_string()
    } else {
        format!("data:image/png;base64,{b64}")
    };
    Ok(ScreenshotDto {
        width,
        height,
        bytes,
        data_url,
    })
}

fn safe_script_join(base: &Path, rel: &str) -> Result<PathBuf, String> {
    let cleaned = rel.replace('\\', "/");
    if !cleaned.ends_with(".lua") || cleaned.contains(':') ||
        cleaned.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return Err("invalid script path".into());
    }
    Ok(base.join(cleaned))
}

fn build_control_handler(
    engine: Arc<PilotEngine>,
    runner: Arc<LuaRunner>,
    task_lock: Arc<Mutex<()>>,
) -> pilot_core::control::ControlHandler {
    Arc::new(move |req: ControlRequest| {
        let engine = Arc::clone(&engine);
        let runner = Arc::clone(&runner);
        let task_lock = Arc::clone(&task_lock);
        Box::pin(async move {
            match req {
                ControlRequest::Ping => ControlResponse::ok(json!({ "pong": true })),
                ControlRequest::Status => {
                    let st = engine.status().await;
                    ControlResponse::ok(serde_json::to_value(st).unwrap_or(Value::Null))
                }
                ControlRequest::GetState => match engine.refresh_state().await {
                    Ok(st) => ControlResponse::ok(serde_json::to_value(st).unwrap_or(Value::Null)),
                    Err(e) => ControlResponse::err(e.code(), e.to_string()),
                },
                ControlRequest::CallBridge {
                    method,
                    params,
                    confirm_danger,
                } => {
                    let _guard = if pilot_core::guard::is_read_only_method(&method) {
                        None
                    } else {
                        let Ok(lock) = task_lock.try_lock() else {
                            return ControlResponse::err("BUSY", "another task is already running");
                        };
                        Some(lock)
                    };
                    match engine.call(&method, params, 15_000, confirm_danger, "cli_attached").await {
                        Ok(v) => ControlResponse::ok(v),
                        Err(e) => ControlResponse::err(e.code(), e.to_string()),
                    }
                }
                ControlRequest::RunScript {
                    script,
                    args,
                    confirm_danger,
                } => {
                    let Ok(_guard) = task_lock.try_lock() else {
                        return ControlResponse::err("BUSY", "another task is already running");
                    };
                    match runner.run_script(&script, args, confirm_danger).await {
                        Ok(out) => {
                            ControlResponse::ok(serde_json::to_value(out).unwrap_or(Value::Null))
                        }
                        Err(e) => ControlResponse::err(e.code(), e.to_string()),
                    }
                }
                ControlRequest::EvalLua {
                    code,
                    confirm_danger,
                } => {
                    let Ok(_guard) = task_lock.try_lock() else {
                        return ControlResponse::err("BUSY", "another task is already running");
                    };
                    match runner.eval_task(&code, confirm_danger).await {
                        Ok(out) => ControlResponse::ok(serde_json::to_value(out).unwrap_or(Value::Null)),
                        Err(e) => ControlResponse::err(e.code(), e.to_string()),
                    }
                }
                ControlRequest::Contest { request } => {
                    let Ok(_guard) = task_lock.try_lock() else {
                        return ControlResponse::err("BUSY", "another task is already running");
                    };
                    match engine.contest(request).await {
                        Ok(result) => ControlResponse::ok(result),
                        Err(e) => ControlResponse::err(e.code(), e.to_string()),
                    }
                }
                ControlRequest::ContestOptimizeLive { options } => {
                    let Ok(_guard) = task_lock.try_lock() else {
                        return ControlResponse::err("BUSY", "another task is already running");
                    };
                    if !engine.backend().is_connected() {
                        if let Err(e) = engine.connect().await {
                            return ControlResponse::err(e.code(), e.to_string());
                        }
                    }
                    match engine.contest_optimize_live(options).await {
                        Ok(result) => ControlResponse::ok(result),
                        Err(e) => ControlResponse::err(e.code(), e.to_string()),
                    }
                }
                ControlRequest::ContestApplyFormation { request } => {
                    let Ok(_guard) = task_lock.try_lock() else {
                        return ControlResponse::err("BUSY", "another task is already running");
                    };
                    if !engine.backend().is_connected() {
                        if let Err(e) = engine.connect().await {
                            return ControlResponse::err(e.code(), e.to_string());
                        }
                    }
                    match engine.contest_apply_formation(request).await {
                        Ok(result) => ControlResponse::ok(result),
                        Err(e) => ControlResponse::err(e.code(), e.to_string()),
                    }
                }
                ControlRequest::MasterSync { force } => {
                    if !engine.backend().is_connected() {
                        if let Err(e) = engine.connect().await {
                            return ControlResponse::err(e.code(), e.to_string());
                        }
                    }
                    match engine.sync_master_pack(force).await {
                        Ok(meta) => ControlResponse::ok(json!(meta)),
                        Err(e) => ControlResponse::err(e.code(), e.to_string()),
                    }
                }
                ControlRequest::StopCurrent => {
                    engine.request_cancel();
                    ControlResponse::ok(json!({ "stopped": true }))
                }
                ControlRequest::ResumeHandoff => {
                    engine.resume_handoff().await;
                    ControlResponse::ok(json!({ "resumed": true }))
                }
                ControlRequest::ListScripts => match runner.list_scripts() {
                    Ok(list) => ControlResponse::ok(json!({ "scripts": list })),
                    Err(e) => ControlResponse::err(e.code(), e.to_string()),
                },
                ControlRequest::ExamSessionInfo => {
                    let info = engine.exam_session_info();
                    ControlResponse::ok(serde_json::to_value(info).unwrap_or(Value::Null))
                }
                ControlRequest::SolveLiveExam {
                    mode,
                    budget_ms,
                    target_score,
                    use_drinks,
                } => {
                    let mut opts = LiveExamStepOptions::default();
                    if let Some(m) = mode {
                        opts.mode = m;
                    }
                    if let Some(b) = budget_ms {
                        opts.budget_ms = b;
                    }
                    opts.target_score = target_score;
                    opts.use_drinks = use_drinks;
                    match engine.solve_live_exam(opts).await {
                        Ok(res) => {
                            ControlResponse::ok(serde_json::to_value(res).unwrap_or(Value::Null))
                        }
                        Err(e) => ControlResponse::err(e.code(), e.to_string()),
                    }
                }
                ControlRequest::ExportBundle { run_id, out_path } => {
                    let out_p = out_path.as_deref().map(Path::new);
                    match engine.export_bundle(run_id.as_deref(), out_p) {
                        Ok(p) => {
                            ControlResponse::ok(json!({ "bundlePath": p.display().to_string() }))
                        }
                        Err(e) => ControlResponse::err(e.code(), e.to_string()),
                    }
                }
            }
        })
    })
}

fn resolve_app_root() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("scripts").is_dir() || cwd.join("pilot.toml").is_file() {
            return cwd;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent();
        for _ in 0..4 {
            if let Some(d) = dir {
                if d.join("scripts").is_dir() || d.join("pilot.toml").is_file() {
                    return d.to_path_buf();
                }
                dir = d.parent();
            }
        }
        if let Some(d) = exe.parent() {
            return d.to_path_buf();
        }
    }
    PathBuf::from(".")
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let app_root = resolve_app_root();
    let _ = std::env::set_current_dir(&app_root);
    let config_path = app_root.join("pilot.toml");
    let cfg = PilotConfig::load_or_default(&config_path).unwrap_or_default();
    let backend = Arc::new(BepInExTcpBackend::new(&cfg.bridge_addr));
    let engine = PilotEngine::new(cfg.clone(), backend, HandoffMode::GuiSuspend)
        .expect("failed to initialize PilotEngine");
    let runner = Arc::new(LuaRunner::new(Arc::clone(&engine), &cfg.scripts_dir));
    let watcher = ScriptWatcher::watch(cfg.scripts_dir.clone()).ok();
    let changes = watcher.as_ref().map(ScriptWatcher::subscribe);
    let task_lock = Arc::new(Mutex::new(()));

    tauri::Builder::default()
        .manage(AppState {
            engine: Arc::clone(&engine),
            runner: Arc::clone(&runner),
            config_path,
            _watcher: watcher,
            task_lock: Arc::clone(&task_lock),
        })
        .setup(move |app| {
            // Start PilotEngine background event pump & .gkmp preload inside Tauri's Tokio runtime.
            let engine_bg = Arc::clone(&engine);
            tauri::async_runtime::spawn(async move {
                engine_bg.start_background_tasks();
            });

            // System tray with show / stop / quit.
            let show_i = MenuItem::with_id(app, "show", "打开 gakumas-pilot", true, None::<&str>)?;
            let stop_i = MenuItem::with_id(app, "stop", "停止当前任务", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &stop_i, &quit_i])?;

            let engine_tray = Arc::clone(&engine);
            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("gakumas-pilot")
                .on_tray_icon_event(|tray, event| {
                    if let tauri::tray::TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        ..
                    } = event
                    {
                        if let Some(win) = tray.app_handle().get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                })
                .on_menu_event(move |app_handle, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(win) = app_handle.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                    "stop" => {
                        engine_tray.request_cancel();
                    }
                    "quit" => {
                        app_handle.exit(0);
                    }
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _tray = tray_builder.build(app)?;

            // Spawn local CLI control server.
            let ctrl_addr = cfg.control_addr.clone();
            let handler =
                build_control_handler(Arc::clone(&engine), Arc::clone(&runner), Arc::clone(&task_lock));
            tauri::async_runtime::spawn(async move {
                if let Err(e) = ControlServer::new(ctrl_addr).spawn(handler).await {
                    warn!("failed to start local control server: {e}");
                }
            });

            if let Some(mut changes) = changes {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    while !matches!(changes.recv().await, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                        let _ = handle.emit("pilot://scripts-changed", ());
                    }
                });
            }

            // Forward bridge events to UI.
            let app_handle_ev = app.handle().clone();
            let mut ev_rx = engine.subscribe_events();
            tauri::async_runtime::spawn(async move {
                while let Ok(ev) = ev_rx.recv().await {
                    let _ = app_handle_ev.emit("pilot://event", &ev);
                }
            });

            // Forward handoff requests to UI & bring window to attention.
            let app_handle_ho = app.handle().clone();
            let mut ho_rx = engine.subscribe_handoffs();
            tauri::async_runtime::spawn(async move {
                while let Ok(ho) = ho_rx.recv().await {
                    let _ = app_handle_ho.emit(
                        "pilot://handoff",
                        json!({
                            "kind": ho.kind,
                            "reason": ho.reason,
                            "incidentPath": ho.incident_path,
                        }),
                    );
                    if let Some(win) = app_handle_ho.get_webview_window("main") {
                        let _ = win.show();
                        let _ = win.set_focus();
                    }
                }
            });

            // Optional daily schedule loop.
            if cfg.schedule.enabled {
                let sched = cfg.schedule.clone();
                let eng_s = Arc::clone(&engine);
                let run_s = Arc::clone(&runner);
                let lock_s = Arc::clone(&task_lock);
                tauri::async_runtime::spawn(async move {
                    let mut last_day: Option<String> = None;
                    loop {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        let now = Local::now();
                        let hhmm = format!("{:02}:{:02}", now.hour(), now.minute());
                        let today = now.format("%Y-%m-%d").to_string();
                        if hhmm == sched.daily_time && last_day.as_deref() != Some(&today) {
                            last_day = Some(today);
                            if eng_s.backend().is_connected() {
                                if let Ok(_g) = lock_s.try_lock() {
                                    info!(script = %sched.script, "scheduled daily trigger firing");
                                    let _ = run_s.run_script(&sched.script, json!({}), false).await;
                                }
                            }
                        }
                    }
                });
            }

            Ok(())
        })
        .on_window_event(|win, event| {
            // Minimize to system tray instead of killing active runs when closing window.
            if let WindowEvent::CloseRequested { api, .. } = event {
                let _ = win.hide();
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            connect_bridge,
            disconnect_bridge,
            refresh_state,
            list_scripts,
            list_script_manifests,
            get_script_config,
            save_script_config,
            reset_script_config,
            read_live,
            eval_offline,
            read_script,
            save_script,
            run_script,
            eval_lua,
            contest_state,
            contest,
            contest_optimize,
            contest_apply_formation,
            cancel_contest,
            stop_task,
            resume_handoff,
            call_bridge,
            sync_master_pack,
            export_bundle,
            launch_game,
            get_config,
            save_config,
            get_exam_session,
            solve_live_exam,
            list_runs,
            read_run_steps,
            capture_screenshot,
        ])
        .run(tauri::generate_context!())
        .expect("error while running gakumas-pilot tauri app");
}
