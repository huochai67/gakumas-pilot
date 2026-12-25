use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Local, Timelike};
use mlua::{Lua, LuaOptions, LuaSerdeExt, MultiValue, Result as LuaResult, StdLib, Table, Value as LuaValue};
use pilot_core::{ExamSolveRequest, LiveExamStepOptions, PilotEngine, PilotError, PilotResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tracing::{info, warn};

use crate::config_store::ScriptConfigStore;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptEntry {
    pub rel_path: String,
    pub abs_path: String,
    pub category: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFieldOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFieldSchema {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub field_type: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub default: Value,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub options: Vec<ConfigFieldOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub rel_path: String,
    pub category: String,
    pub config_namespace: String,
    #[serde(default)]
    pub config_schema: Vec<ConfigFieldSchema>,
    #[serde(default)]
    pub config_defaults: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LuaRunOutput {
    pub script: String,
    pub logs: Vec<String>,
    pub result: Value,
}

/// Desktop consent can be narrower than the CLI's explicit --confirm-danger.
#[derive(Clone, Copy, Default)]
pub struct RunApproval {
    pub confirm_danger: bool,
    pub tower_retire: bool,
}

impl From<bool> for RunApproval {
    fn from(confirm_danger: bool) -> Self {
        Self { confirm_danger, tower_retire: false }
    }
}

/// Runs hot-editable Lua 5.4 scripts and ad-hoc debug snippets on top of `PilotEngine`.
/// Every execution constructs a fresh Lua VM so edited files take effect immediately
/// without recompiling Rust or restarting the game.
pub struct LuaRunner {
    engine: Arc<PilotEngine>,
    scripts_dir: PathBuf,
    config_store: Arc<ScriptConfigStore>,
}

impl LuaRunner {
    pub fn new(engine: Arc<PilotEngine>, scripts_dir: impl Into<PathBuf>) -> Self {
        let config_dir = engine.config().config_dir.clone();
        Self {
            engine,
            scripts_dir: scripts_dir.into(),
            config_store: Arc::new(ScriptConfigStore::new(config_dir)),
        }
    }

    pub fn scripts_dir(&self) -> &Path {
        &self.scripts_dir
    }

    pub fn config_store(&self) -> &Arc<ScriptConfigStore> {
        &self.config_store
    }

    pub fn list_scripts(&self) -> PilotResult<Vec<ScriptEntry>> {
        let mut out = Vec::new();
        if !self.scripts_dir.exists() {
            return Ok(out);
        }
        collect_lua_files(&self.scripts_dir, &self.scripts_dir, &mut out)?;
        out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        Ok(out)
    }

    pub async fn run_script(
        &self,
        rel_or_abs: &str,
        args: Value,
        approval: impl Into<RunApproval>,
    ) -> PilotResult<LuaRunOutput> {
        let path = resolve_script_path(&self.scripts_dir, rel_or_abs)?;
        let source = fs::read_to_string(&path)?;
        let label = path
            .strip_prefix(&self.scripts_dir)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        let _task = self.engine.begin_task(label.clone())?;
        self.exec_lua_chunk(&label, &source, args, approval.into(), true).await
    }

    /// A standalone snippet belongs to the caller's existing trace.
    pub async fn eval_snippet(
        &self,
        code: &str,
        confirm_danger: bool,
    ) -> PilotResult<LuaRunOutput> {
        let _task = self.engine.begin_local_task("eval")?;
        self.exec_lua_chunk("<snippet>", code, json!({}), confirm_danger.into(), false)
            .await
    }

    /// Each live evaluation on the shared desktop engine gets its own trace.
    pub async fn eval_task(&self, code: &str, confirm_danger: bool) -> PilotResult<LuaRunOutput> {
        let _task = self.engine.begin_task("eval".into())?;
        self.exec_lua_chunk("<snippet>", code, json!({}), confirm_danger.into(), false)
            .await
    }

    async fn exec_lua_chunk(
        &self,
        label: &str,
        code: &str,
        args: Value,
        approval: RunApproval,
        invoke_module_run: bool,
    ) -> PilotResult<LuaRunOutput> {
        let lua = Lua::new();
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));

        configure_package_path(&lua, &self.scripts_dir)
            .map_err(|e| PilotError::Other(format!("lua package.path: {e}")))?;

        let pilot_mod = build_pilot_module(
            &lua,
            Arc::clone(&self.engine),
            Arc::clone(&self.config_store),
            Arc::clone(&logs),
            approval,
        )
        .map_err(|e| PilotError::Other(format!("register pilot module: {e}")))?;

        register_pilot_global(&lua, pilot_mod)?;
        let failure = |err: mlua::Error| {
            // Capture Lua's traceback before mapping guard/handoff errors back to their typed codes.
            let detail = format!("{label}: {err}");
            let err = map_lua_err(err);
            let state = self.engine.state_store();
            let _ = self.engine.tracer().record_step(
                "lua", "script_error", json!({"script": label}), false, 0,
                &state.current(), Some(err.code().into()), detail.clone(),
            );
            if !matches!(err, PilotError::Cancelled) {
                let _ = self.engine.tracer().record_incident(
                    &detail, &state.recent_snapshots(), &state.recent_events(), None,
                );
            }
            err
        };

        // mlua's REPL prepends `return `, allowing Lua to optimize away the
        // caller of a bare async action. Parentheses retain its source line.
        // Only retry compilation, never execution of a submitted command.
        let chunk = if invoke_module_run {
            lua.load(code).set_name(label).into_function()
        } else {
            lua.load(format!("return ({code}\n)")).set_name(label).into_function()
                .or_else(|_| lua.load(code).set_name(label).into_function())
        }.map_err(failure)?;
        let chunk_val: LuaValue = chunk.call_async(()).await.map_err(failure)?;

        let final_val = if invoke_module_run {
            if let LuaValue::Table(ref tbl) = chunk_val {
                if let Ok(run_fn) = tbl.get::<mlua::Function>("run") {
                    let ctx = lua
                        .to_value(&json!({ "args": args, "script": label }))
                        .map_err(map_lua_err)?;
                    run_fn.call_async::<LuaValue>(ctx).await.map_err(failure)?
                } else {
                    chunk_val
                }
            } else {
                chunk_val
            }
        } else {
            chunk_val
        };

        Ok(output(label, &logs, &final_val))
    }

    /// Evaluate a strategy against captured data, never against the running game.
    pub async fn eval_offline(&self, code: &str, snapshot: &Value) -> PilotResult<LuaRunOutput> {
        let logs = Arc::new(Mutex::new(Vec::new()));
        let lua = self.local_vm(Arc::clone(&logs))?;
        let pilot: Table = lua.globals().get("pilot").map_err(map_lua_err)?;
        pilot.set("solver", shared_solvers(&lua, &self.engine, true).map_err(map_lua_err)?)
            .map_err(map_lua_err)?;
        lua.globals().set("snapshot", lua.to_value(snapshot).map_err(map_lua_err)?)
            .map_err(map_lua_err)?;
        let value = lua.load(code).set_name("<offline>").eval_async::<LuaValue>().await;
        // Even a policy which caught the final solver error must not report success.
        if lua.app_data_ref::<pilot_core::engine::RunningTask>().is_some() && self.engine.is_cancelled() {
            return Err(PilotError::Cancelled);
        }
        Ok(output("<offline>", &logs, &value.map_err(map_lua_err)?))
    }

    fn local_vm(&self, logs: Arc<Mutex<Vec<String>>>) -> PilotResult<Lua> {
        let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8
            | StdLib::COROUTINE | StdLib::PACKAGE;
        let lua = Lua::new_with(libs, LuaOptions::default()).map_err(map_lua_err)?;
        for name in ["dofile", "loadfile"] {
            lua.globals().set(name, LuaValue::Nil).map_err(map_lua_err)?;
        }
        configure_package_path(&lua, &self.scripts_dir).map_err(map_lua_err)?;
        let module = build_base_module(&lua, Arc::clone(&self.config_store), logs, false)
            .map_err(map_lua_err)?;
        register_pilot_global(&lua, module)?;
        Ok(lua)
    }

    /// Only runnable modules appear in the task list. Helpers remain editable in Studio.
    pub fn discover_manifests(&self) -> PilotResult<Vec<ScriptManifest>> {
        let entries = self.list_scripts()?;
        let mut manifests = Vec::new();
        for entry in entries {
            if entry.category == "lib" || entry.category == "types" {
                continue;
            }
            match self.inspect_script_manifest(&entry) {
                Ok(Some(manifest)) => manifests.push(manifest),
                Ok(None) => {}
                Err(err) => {
                    warn!("skip manifest for {}: {err}", entry.rel_path);
                }
            }
        }
        manifests.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        Ok(manifests)
    }

    fn inspect_script_manifest(&self, entry: &ScriptEntry) -> PilotResult<Option<ScriptManifest>> {
        let source = fs::read_to_string(&entry.abs_path)?;
        let lua = self.local_vm(Arc::new(Mutex::new(Vec::new())))?;

        let chunk_val: LuaValue = lua
            .load(&source)
            .set_name(&entry.rel_path)
            .eval()
            .map_err(map_lua_err)?;

        let LuaValue::Table(tbl) = chunk_val else {
            return Ok(None);
        };

        if tbl.get::<mlua::Function>("run").is_err() {
            return Ok(None);
        }
        let id = tbl.get::<Option<String>>("id").map_err(map_lua_err)?.unwrap_or_default();

        let effective_id = if id.is_empty() {
            entry
                .rel_path
                .trim_end_matches(".lua")
                .replace('/', ".")
        } else {
            id
        };
        let name = tbl
            .get::<Option<String>>("name")
            .ok()
            .flatten()
            .unwrap_or_else(|| effective_id.clone());
        let description = tbl.get::<Option<String>>("description").ok().flatten();
        let config_namespace = tbl
            .get::<Option<String>>("configNamespace")
            .ok()
            .flatten()
            .unwrap_or_else(|| effective_id.clone());

        let (config_schema, config_defaults) = match tbl.get::<LuaValue>("configSchema") {
            Ok(LuaValue::Table(stbl)) => parse_schema_table(&stbl)?,
            _ => (Vec::new(), Value::Object(Map::new())),
        };

        Ok(Some(ScriptManifest {
            id: effective_id,
            name,
            description,
            rel_path: entry.rel_path.clone(),
            category: entry.category.clone(),
            config_namespace,
            config_schema,
            config_defaults,
        }))
    }
}

fn output(label: &str, logs: &Mutex<Vec<String>>, value: &LuaValue) -> LuaRunOutput {
    LuaRunOutput {
        script: label.into(),
        logs: std::mem::take(&mut *logs.lock().unwrap()),
        result: serde_json::to_value(value).unwrap_or(Value::Null),
    }
}

fn register_pilot_global(lua: &Lua, pilot_mod: Table) -> PilotResult<()> {
    let loaded: Table = lua
        .globals()
        .get::<Table>("package")
        .and_then(|p| p.get::<Table>("loaded"))
        .map_err(|e| PilotError::Other(e.to_string()))?;
    loaded
        .set("pilot", pilot_mod.clone())
        .map_err(|e| PilotError::Other(e.to_string()))?;
    lua.globals()
        .set("pilot", pilot_mod)
        .map_err(|e| PilotError::Other(e.to_string()))?;
    Ok(())
}

fn configure_package_path(lua: &Lua, scripts_dir: &Path) -> LuaResult<()> {
    let dir = scripts_dir.to_string_lossy().replace('\\', "/");
    let pkg: Table = lua.globals().get("package")?;
    let existing: String = pkg.get("path").unwrap_or_default();
    let custom = format!("{dir}/?.lua;{dir}/?/init.lua;{existing}");
    pkg.set("path", custom)?;
    Ok(())
}

// Offline-safe pure solvers. No read/action callbacks, live session state,
// or bridge lookup is needed to simulate a captured snapshot or evaluate loadouts.
fn shared_solvers(lua: &Lua, engine: &Arc<PilotEngine>, offline: bool) -> LuaResult<Table> {
    let solver = lua.create_table()?;
    {
        let engine = Arc::clone(engine);
        solver.set("effort_estimate", lua.create_function(move |lua, req: Table| {
            let effort = lua.from_value(req.get("effort")?)?;
            let phase = lua.from_value(req.get("effortPhase")?)?;
            lua.to_value(&engine.effort_estimate(effort, phase))
        })?)?;
    }
    {
        let engine = Arc::clone(engine);
        solver.set("contest_simulate", lua.create_async_function(move |lua, req: Table| {
            let engine = Arc::clone(&engine);
            async move {
                // Pure previews never claim the engine. Once this VM simulates,
                // its guard survives pcall, solver replacement and Lua collection.
                if offline && lua.app_data_ref::<pilot_core::engine::RunningTask>().is_none() {
                    let task = engine.begin_local_task("offline").map_err(mlua::Error::external)?;
                    lua.set_app_data(task);
                }
                if engine.is_cancelled() {
                    return Err(mlua::Error::external(PilotError::Cancelled));
                }
                let request = serde_json::to_value(&req).map_err(mlua::Error::external)?;
                let result = engine.contest_in_task(request).await.map_err(mlua::Error::external)?;
                lua.to_value(&result)
            }
        })?)?;
    }
    {
        let engine = Arc::clone(engine);
        solver.set("contest_optimize", lua.create_async_function(move |lua, req: Option<Table>| {
            let engine = Arc::clone(&engine);
            async move {
                let mut request = match req {
                    Some(tbl) => serde_json::to_value(&tbl).map_err(mlua::Error::external)?,
                    None => json!({}),
                };
                // mlua serializes an empty Lua table `{}` as JSON `[]`; normalize to `{}`.
                if request.as_array().is_some_and(Vec::is_empty) {
                    request = json!({});
                }
                let has_snapshot = request
                    .get("snapshot")
                    .is_some_and(|v| !v.is_null());
                if !has_snapshot && offline {
                    return Err(mlua::Error::external(PilotError::Solver(
                        "contest_optimize requires snapshot in offline mode".into(),
                    )));
                }
                if offline && lua.app_data_ref::<pilot_core::engine::RunningTask>().is_none() {
                    let task = engine.begin_local_task("offline").map_err(mlua::Error::external)?;
                    lua.set_app_data(task);
                }
                if engine.is_cancelled() {
                    return Err(mlua::Error::external(PilotError::Cancelled));
                }
                let result = if has_snapshot {
                    if let Some(map) = request.as_object_mut() {
                        map.insert("mode".into(), json!("optimize_formation"));
                    }
                    engine.contest_in_task(request).await.map_err(mlua::Error::external)?
                } else {
                    engine
                        .optimize_contest_in_task(None, request)
                        .await
                        .map_err(mlua::Error::external)?
                };
                lua.to_value(&result)
            }
        })?)?;
    }
    {
        let engine = Arc::clone(engine);
        solver.set("evaluate_memory_loadouts", lua.create_async_function(move |lua, req: Table| {
            let engine = Arc::clone(&engine);
            async move {
                if offline && lua.app_data_ref::<pilot_core::engine::RunningTask>().is_none() {
                    let task = engine.begin_local_task("offline").map_err(mlua::Error::external)?;
                    lua.set_app_data(task);
                }
                if engine.is_cancelled() {
                    return Err(mlua::Error::external(PilotError::Cancelled));
                }
                let request = serde_json::to_value(&req).map_err(mlua::Error::external)?;
                let result = engine.evaluate_memory_loadouts(request).await.map_err(mlua::Error::external)?;
                lua.to_value(&result)
            }
        })?)?;
    }
    Ok(solver)
}

fn build_pilot_module(
    lua: &Lua,
    engine: Arc<PilotEngine>,
    config_store: Arc<ScriptConfigStore>,
    logs: Arc<Mutex<Vec<String>>>,
    approval: RunApproval,
) -> LuaResult<Table> {
    let m = build_base_module(lua, config_store, logs, true)?;
    let default_confirm = approval.confirm_danger;
    m.set("tower_retire_allowed", default_confirm || approval.tower_retire
        || !engine.config().safety.block_destructive)?;
    {
        let eng = Arc::clone(&engine);
        m.set("progress", lua.create_function(move |_, data: Table| {
            let report = serde_json::to_value(data).map_err(mlua::Error::external)?;
            eng.report_progress(report).map_err(mlua::Error::external)
        })?)?;
    }

    // Local observations only: never RPCs or parameters of a game action.
    {
        let eng = Arc::clone(&engine);
        m.set("record_produce_event", lua.create_function(move |_, observation: Table| {
            let row = serde_json::to_value(&observation).map_err(mlua::Error::external)?;
            eng.tracer().record_produce_event(row, &eng.master().meta())
                .map_err(mlua::Error::external)?;
            Ok(eng.tracer().current_run_id())
        })?)?;
    }
    for (name, method) in [
        ("record_deck_decision", "produce_deck_decision"),
        ("record_deck_change", "produce_deck_change"),
        ("record_exam_start", "produce_exam_start"),
        ("record_exam_result", "produce_exam_result"),
        ("record_produce_evaluation", "produce_evaluation"),
    ] {
        let eng = Arc::clone(&engine);
        m.set(
            name,
            lua.create_function(move |_, observation: Table| {
                let mut params = serde_json::to_value(&observation).map_err(mlua::Error::external)?;
                // Lua encodes an unscored shop's empty table as {}, not [].
                if params["scores"].as_object().is_some_and(Map::is_empty) {
                    params["scores"] = Value::Array(Vec::new());
                }
                let summary = format!(
                    "{}: {}",
                    params["source"].as_str().unwrap_or("unknown"),
                    params["decision"]["action"]
                        .as_str()
                        .or_else(|| params["phase"].as_str())
                        .or_else(|| params["kind"].as_str())
                        .unwrap_or(method),
                );
                eng.record_observation(method, params, summary)
                    .map_err(mlua::Error::external)?;
                Ok(())
            })?,
        )?;
    }

    // Cancellable sleep
    {
        let eng = Arc::clone(&engine);
        m.set(
            "sleep",
            lua.create_async_function(move |_, ms: u64| {
                let eng = Arc::clone(&eng);
                async move {
                    let step = Duration::from_millis(50);
                    let mut remaining = Duration::from_millis(ms);
                    while !remaining.is_zero() {
                        if eng.is_cancelled() {
                            return Err(mlua::Error::external(PilotError::Cancelled));
                        }
                        let s = remaining.min(step);
                        tokio::time::sleep(s).await;
                        remaining = remaining.saturating_sub(s);
                    }
                    Ok(())
                }
            })?,
        )?;
    }

    // Direct guarded call: pilot.call(method, params?, opts?)
    {
        let eng = Arc::clone(&engine);
        m.set(
            "call",
            lua.create_async_function(
                move |lua, (method, params, opts): (String, Option<LuaValue>, Option<Table>)| {
                    let eng = Arc::clone(&eng);
                    async move {
                        let p = match params {
                            Some(v) => serde_json::to_value(&v).map_err(mlua::Error::external)?,
                            None => json!({}),
                        };
                        let timeout_ms = opts
                            .as_ref()
                            .and_then(|t| t.get::<u64>("timeout_ms").ok())
                            .unwrap_or(10_000);
                        let confirm = default_confirm && opts
                            .as_ref()
                            .and_then(|t| t.get::<bool>("confirm_danger").ok())
                            .unwrap_or(default_confirm);
                        let val = eng
                            .call(&method, p, timeout_ms, confirm, "lua")
                            .await
                            .map_err(mlua::Error::external)?;
                        lua.to_value(&val)
                    }
                },
            )?,
        )?;
    }

    // pilot.state()
    {
        let eng = Arc::clone(&engine);
        m.set(
            "state",
            lua.create_async_function(move |lua, ()| {
                let eng = Arc::clone(&eng);
                async move {
                    let st = eng.refresh_state().await.map_err(mlua::Error::external)?;
                    lua.to_value(&st)
                }
            })?,
        )?;
    }

    // pilot.recover() & pilot.handoff(kind, reason)
    {
        let eng = Arc::clone(&engine);
        m.set(
            "recover",
            lua.create_async_function(move |_, ()| {
                let eng = Arc::clone(&eng);
                async move {
                    eng.try_recover_if_needed()
                        .await
                        .map_err(mlua::Error::external)
                }
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        m.set(
            "handoff",
            lua.create_async_function(move |_, (kind, reason): (String, String)| {
                let eng = Arc::clone(&eng);
                async move {
                    eng.request_handoff(&kind, &reason)
                        .await
                        .map_err(mlua::Error::external)
                }
            })?,
        )?;
    }

    // pilot.wait
    let wait_tbl = lua.create_table()?;
    {
        let eng = Arc::clone(&engine);
        wait_tbl.set(
            "change",
            lua.create_async_function(move |_, timeout_ms: u64| {
                let eng = Arc::clone(&eng);
                async move { eng.wait_change(timeout_ms).await.map_err(mlua::Error::external) }
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        wait_tbl.set(
            "event",
            lua.create_async_function(move |lua, (kind, opts): (String, Option<Table>)| {
                let eng = Arc::clone(&eng);
                async move {
                    let screen = opts.as_ref().and_then(|t| t.get::<String>("screen").ok());
                    let timeout_ms = opts
                        .as_ref()
                        .and_then(|t| t.get::<u64>("timeout_ms").ok())
                        .unwrap_or(10_000);
                    let st = eng
                        .wait_event(&kind, screen.as_deref(), timeout_ms)
                        .await
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&st)
                }
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        wait_tbl.set(
            "screen",
            lua.create_async_function(move |lua, (name, timeout_ms): (String, Option<u64>)| {
                let eng = Arc::clone(&eng);
                async move {
                    let st = eng
                        .wait_event("screen", Some(&name), timeout_ms.unwrap_or(12_000))
                        .await
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&st)
                }
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        wait_tbl.set(
            "loading_done",
            lua.create_async_function(move |lua, timeout_ms: Option<u64>| {
                let eng = Arc::clone(&eng);
                async move {
                    let st = eng
                        .wait_event("loading_false", None, timeout_ms.unwrap_or(15_000))
                        .await
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&st)
                }
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        wait_tbl.set(
            "exam_turn_ready",
            lua.create_async_function(move |lua, timeout_ms: Option<u64>| {
                let eng = Arc::clone(&eng);
                async move {
                    let st = eng
                        .wait_event("exam_turn_ready", None, timeout_ms.unwrap_or(10_000))
                        .await
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&st)
                }
            })?,
        )?;
    }
    m.set("wait", wait_tbl)?;

    // pilot.nav
    let nav_tbl = lua.create_table()?;
    {
        let eng = Arc::clone(&engine);
        nav_tbl.set(
            "goto_screen",
            lua.create_async_function(move |lua, screen: String| {
                let eng = Arc::clone(&eng);
                async move {
                    let v = eng
                        .call("screen_goto", json!({ "screen": screen }), 10_000, default_confirm, "lua")
                        .await
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&v)
                }
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        nav_tbl.set(
            "go_home",
            lua.create_async_function(move |lua, ()| {
                let eng = Arc::clone(&eng);
                async move {
                    let v = eng
                        .call("screen_goto", json!({ "screen": "home" }), 10_000, default_confirm, "lua")
                        .await
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&v)
                }
            })?,
        )?;
    }
    m.set("nav", nav_tbl)?;

    m.set("read", bridge_methods(lua, &engine, pilot_core::guard::READ_METHODS, 10_000, RunApproval::default())?)?;

    let actions = &[
        "click_path",
        "tap_path",
        "invoke_callback",
        "tap_at",
        "sheet_confirm",
        "sheet_close",
        "ap_recover_item",
        "loading_hide",
        "daily_collect_money",
        "work_select",
        "work_start",
        "gift_receive",
        "mission_receive",
        "shop_enter",
        "shop_buy_item",
        "exchange_enter",
        "exchange_buy",
        "pvp_enter",
        "pvp_auto_set",
        "pvp_apply_formation",
        "pvp_challenge",
        "pvp_start",
        "tower_action",
        "club_enter",
        "club_receive",
        "club_request",
        "club_select_item",
        "club_donate",
        "capsule_enter",
        "capsule_draw",
        "support_enter",
        "support_upgrade",
        "produce_enter",
        "produce_select_scenario",
        "produce_select_idol",
        "produce_formation",
        "produce_step_choose",
        "produce_event_choose",
        "produce_reward_action",
        "produce_advance",
        "produce_live_action",
        "produce_shop_buy",
        "produce_shop_reroll",
        "produce_shop_refresh",
        "produce_shop_exit",
        "produce_outing_choose",
        "produce_customize_choose",
        "produce_drink_max_discard",
        "exam_start",
        "exam_play",
        "exam_drink",
        "exam_end_turn",
        "exam_select_cards",
    ];
    m.set("act", bridge_methods(lua, &engine, actions, 12_000, approval)?)?;

    // Only the live module exposes the stateful exam and deck helpers.
    let solver_tbl = shared_solvers(lua, &engine, false)?;
    {
        let eng = Arc::clone(&engine);
        solver_tbl.set(
            "require_master",
            lua.create_async_function(move |_, ()| {
                let eng = Arc::clone(&eng);
                async move { eng.require_master().await.map_err(mlua::Error::external) }
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        solver_tbl.set(
            "choose_card",
            lua.create_async_function(move |lua, req: Table| {
                let eng = Arc::clone(&eng);
                async move {
                    let request = serde_json::to_value(&req).map_err(mlua::Error::external)?;
                    let result = eng.choose_card(request).await.map_err(mlua::Error::external)?;
                    lua.to_value(&result)
                }
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        solver_tbl.set(
            "choose_deck_mutation",
            lua.create_async_function(move |lua, req: Table| {
                let eng = Arc::clone(&eng);
                async move {
                    let request = serde_json::to_value(&req).map_err(mlua::Error::external)?;
                    let result = eng.choose_deck_mutation(request).await.map_err(mlua::Error::external)?;
                    lua.to_value(&result)
                }
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        solver_tbl.set(
            "solve_exam",
            lua.create_async_function(move |lua, req_val: LuaValue| {
                let eng = Arc::clone(&eng);
                async move {
                    let req: ExamSolveRequest = serde_json::from_value(
                        serde_json::to_value(&req_val).unwrap_or(json!({})),
                    )
                    .map_err(mlua::Error::external)?;
                    let res = eng.solve_exam(req).await.map_err(mlua::Error::external)?;
                    lua.to_value(&res)
                }
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        solver_tbl.set(
            "exam_session_reset",
            lua.create_function(move |_, ()| {
                eng.reset_exam_session();
                Ok(())
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        solver_tbl.set(
            "exam_session_info",
            lua.create_function(move |lua, ()| {
                let info = eng.exam_session_info();
                lua.to_value(&info)
            })?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        solver_tbl.set(
            "exam_session_step",
            lua.create_async_function(
                move |lua, (exam_val, opts_val): (LuaValue, Option<LuaValue>)| {
                    let eng = Arc::clone(&eng);
                    async move {
                        let state = serde_json::to_value(&exam_val).unwrap_or(json!({}));
                        let opts = parse_live_exam_step_options(opts_val)?;
                        let res = eng
                            .solve_exam_state(state, opts)
                            .await
                            .map_err(mlua::Error::external)?;
                        lua.to_value(&res)
                    }
                },
            )?,
        )?;
    }
    {
        let eng = Arc::clone(&engine);
        solver_tbl.set(
            "solve_live_exam",
            lua.create_async_function(move |lua, opts_val: Option<LuaValue>| {
                let eng = Arc::clone(&eng);
                async move {
                    let opts = parse_live_exam_step_options(opts_val)?;
                    let res = eng
                        .solve_live_exam(opts)
                        .await
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&res)
                }
            })?,
        )?;
    }
    m.set("solver", solver_tbl)?;

    Ok(m)
}

fn parse_live_exam_step_options(opts_val: Option<LuaValue>) -> LuaResult<LiveExamStepOptions> {
    match opts_val {
        None | Some(LuaValue::Nil) => Ok(LiveExamStepOptions::default()),
        Some(v) => {
            let json_val = serde_json::to_value(&v).map_err(|e| {
                mlua::Error::external(format!("invalid exam solve options: {e}"))
            })?;
            serde_json::from_value(json_val).map_err(|e| {
                mlua::Error::external(format!("invalid exam solve options: {e}"))
            })
        }
    }
}

fn bridge_methods(
    lua: &Lua,
    engine: &Arc<PilotEngine>,
    methods: &[&'static str],
    timeout_ms: u64,
    approval: RunApproval,
) -> LuaResult<Table> {
    let table = lua.create_table()?;
    for &method in methods {
        let engine = Arc::clone(engine);
        table.set(method, lua.create_async_function(move |lua, params: Option<LuaValue>| {
            let engine = Arc::clone(&engine);
            async move {
                let params = match params {
                    Some(v) => serde_json::to_value(&v).map_err(mlua::Error::external)?,
                    None => json!({}),
                };
                let confirm = approval.confirm_danger
                    || (approval.tower_retire && pilot_core::guard::is_tower_retire(method, &params));
                let value = engine.call(method, params, timeout_ms, confirm, "lua")
                    .await.map_err(mlua::Error::external)?;
                lua.to_value(&value)
            }
        })?)?;
    }
    Ok(table)
}

fn build_config_table(lua: &Lua, store: Arc<ScriptConfigStore>, writable: bool) -> LuaResult<Table> {
    let tbl = lua.create_table()?;

    // pilot.config.load(namespace, defaults?, args_override?)
    {
        let st = Arc::clone(&store);
        tbl.set(
            "load",
            lua.create_function(
                move |lua,
                      (ns, defaults, args_override): (
                    String,
                    Option<LuaValue>,
                    Option<LuaValue>,
                )| {
                    let defs_json = match defaults {
                        Some(LuaValue::Nil) | None => None,
                        Some(v) => Some(serde_json::to_value(&v).unwrap_or(json!({}))),
                    };
                    let args_json = match args_override {
                        Some(LuaValue::Nil) | None => None,
                        Some(v) => Some(serde_json::to_value(&v).unwrap_or(json!({}))),
                    };
                    let val = st
                        .load_merged(&ns, defs_json.as_ref(), args_json.as_ref(), writable)
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&val)
                },
            )?,
        )?;
    }

    // pilot.config.from_schema(namespace, schema_tbl, args_override?)
    {
        let st = Arc::clone(&store);
        tbl.set(
            "from_schema",
            lua.create_function(
                move |lua, (ns, schema_tbl, args_override): (String, Table, Option<LuaValue>)| {
                    let (_, defs) =
                        parse_schema_table(&schema_tbl).map_err(mlua::Error::external)?;
                    let args_json = match args_override {
                        Some(LuaValue::Nil) | None => None,
                        Some(v) => Some(serde_json::to_value(&v).unwrap_or(json!({}))),
                    };
                    let val = st
                        .load_merged(&ns, Some(&defs), args_json.as_ref(), writable)
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&val)
                },
            )?,
        )?;
    }

    // pilot.config.read(namespace) -> table | nil
    {
        let st = Arc::clone(&store);
        tbl.set(
            "read",
            lua.create_function(move |lua, ns: String| {
                match st.load_raw(&ns).map_err(mlua::Error::external)? {
                    Some(v) => lua.to_value(&v),
                    None => Ok(LuaValue::Nil),
                }
            })?,
        )?;
    }

    {
        let st = Arc::clone(&store);
        tbl.set("exists", lua.create_function(move |_, ns: String| {
            st.exists(&ns).map_err(mlua::Error::external)
        })?)?;
    }
    {
        let st = Arc::clone(&store);
        tbl.set("list", lua.create_function(move |lua, ()| {
            lua.to_value(&st.list().map_err(mlua::Error::external)?)
        })?)?;
    }
    tbl.set("array", lua.create_function(|lua, t: Option<Table>| {
        let arr = match t {
            Some(arr) => arr,
            None => lua.create_table()?,
        };
        arr.set_metatable(Some(lua.array_metatable()));
        Ok(arr)
    })?)?;

    if !writable {
        return Ok(tbl);
    }

    // pilot.config.save(namespace, data) -> true
    {
        let st = Arc::clone(&store);
        tbl.set(
            "save",
            lua.create_function(move |_, (ns, val): (String, LuaValue)| {
                let json_val = serde_json::to_value(&val).map_err(mlua::Error::external)?;
                st.save(&ns, &json_val).map_err(mlua::Error::external)?;
                Ok(true)
            })?,
        )?;
    }

    // pilot.config.patch(namespace, partial) -> merged table
    {
        let st = Arc::clone(&store);
        tbl.set(
            "patch",
            lua.create_function(move |lua, (ns, val): (String, LuaValue)| {
                let json_val = serde_json::to_value(&val).map_err(mlua::Error::external)?;
                let merged = st.patch(&ns, &json_val).map_err(mlua::Error::external)?;
                lua.to_value(&merged)
            })?,
        )?;
    }

    // pilot.config.delete(namespace) -> bool
    {
        let st = Arc::clone(&store);
        tbl.set(
            "delete",
            lua.create_function(move |_, ns: String| {
                st.delete(&ns).map_err(mlua::Error::external)
            })?,
        )?;
    }

    Ok(tbl)
}

fn build_base_module(
    lua: &Lua,
    config_store: Arc<ScriptConfigStore>,
    logs: Arc<Mutex<Vec<String>>>,
    live: bool,
) -> LuaResult<Table> {
    let m = lua.create_table()?;
    m.set("config", build_config_table(lua, config_store, live)?)?;

    for name in ["log", "warn"] {
        let logs = Arc::clone(&logs);
        m.set(name, lua.create_function(move |_, args: MultiValue| {
            let msg = join_lua_args(args);
            if name == "warn" {
                if live { warn!(target: "lua", "{msg}"); }
                logs.lock().unwrap().push(format!("[WARN] {msg}"));
            } else {
                if live { info!(target: "lua", "{msg}"); }
                logs.lock().unwrap().push(msg);
            }
            Ok(())
        })?)?;
    }

    let time_tbl = lua.create_table()?;
    time_tbl.set(
        "now_local",
        lua.create_function(|lua, ()| {
            let now = Local::now();
            let t = lua.create_table()?;
            t.set("hour", now.hour())?;
            t.set("minute", now.minute())?;
            t.set("second", now.second())?;
            t.set("timestampMs", now.timestamp_millis())?;
            Ok(t)
        })?,
    )?;
    let start = Instant::now();
    time_tbl.set("monotonic_ms", lua.create_function(move |_, ()| {
        Ok(start.elapsed().as_millis() as u64)
    })?)?;
    m.set("time", time_tbl)?;
    Ok(m)
}

fn parse_schema_table(stbl: &Table) -> PilotResult<(Vec<ConfigFieldSchema>, Value)> {
    let mut fields = Vec::new();
    let mut defaults = Map::new();

    for pair in stbl.clone().sequence_values::<Table>() {
        let ft = pair.map_err(map_lua_err)?;
        let key: String = ft
            .get("key")
            .map_err(|e| PilotError::Other(format!("configSchema field missing key: {e}")))?;
        let label: String = ft
            .get::<Option<String>>("label")
            .ok()
            .flatten()
            .unwrap_or_else(|| key.clone());
        let field_type: String = ft
            .get::<Option<String>>("type")
            .ok()
            .flatten()
            .unwrap_or_else(|| "string".to_string());
        let description = ft.get::<Option<String>>("description").ok().flatten();
        let section = ft.get::<Option<String>>("section").ok().flatten();
        let min = ft.get::<Option<f64>>("min").ok().flatten();
        let max = ft.get::<Option<f64>>("max").ok().flatten();
        let step = ft.get::<Option<f64>>("step").ok().flatten();
        let placeholder = ft.get::<Option<String>>("placeholder").ok().flatten();

        let mut options = Vec::new();
        if let Ok(LuaValue::Table(otbl)) = ft.get::<LuaValue>("options") {
            for ov in otbl.sequence_values::<LuaValue>() {
                match ov.map_err(map_lua_err)? {
                    LuaValue::String(s) => {
                        let sv = s.to_string_lossy().to_string();
                        options.push(ConfigFieldOption {
                            value: sv.clone(),
                            label: sv,
                        });
                    }
                    LuaValue::Table(ot) => {
                        let value: String = ot.get("value").map_err(map_lua_err)?;
                        let olabel: String = ot
                            .get::<Option<String>>("label")
                            .ok()
                            .flatten()
                            .unwrap_or_else(|| value.clone());
                        options.push(ConfigFieldOption {
                            value,
                            label: olabel,
                        });
                    }
                    _ => {}
                }
            }
        }

        let raw_default = ft
            .get::<LuaValue>("default")
            .ok()
            .map(|v| serde_json::to_value(&v).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        let default = normalize_field_default(&field_type, raw_default);

        defaults.insert(key.clone(), default.clone());
        fields.push(ConfigFieldSchema {
            key,
            label,
            field_type,
            description,
            section,
            default,
            min,
            max,
            step,
            placeholder,
            options,
        });
    }

    Ok((fields, Value::Object(defaults)))
}

fn normalize_field_default(field_type: &str, raw: Value) -> Value {
    match field_type {
        "string_list" | "multiselect" => match raw {
            Value::Array(arr) => Value::Array(arr),
            // Empty Lua `{}` serializes as JSON `{}`; coerce to `[]` for list fields.
            Value::Object(ref m) if m.is_empty() => Value::Array(Vec::new()),
            Value::Null => Value::Array(Vec::new()),
            other => Value::Array(vec![other]),
        },
        "boolean" => Value::Bool(raw.as_bool().unwrap_or(false)),
        "integer" => Value::Number(serde_json::Number::from(
            raw.as_i64()
                .or_else(|| raw.as_f64().map(|f| f as i64))
                .unwrap_or(0),
        )),
        "number" => raw
            .as_f64()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| json!(0.0)),
        "string" | "select" => match raw {
            Value::String(s) => Value::String(s),
            Value::Null => Value::String(String::new()),
            other => Value::String(other.to_string()),
        },
        _ => raw,
    }
}

fn join_lua_args(args: MultiValue) -> String {
    args.into_iter()
        .map(|v| match v {
            LuaValue::String(s) => s.to_string_lossy().to_string(),
            other => serde_json::to_string(&other).unwrap_or_else(|_| format!("{other:?}")),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn map_lua_err(err: mlua::Error) -> PilotError {
    let mut cur = &err;
    while let mlua::Error::CallbackError { cause, .. } = cur {
        cur = cause.as_ref();
    }
    if let mlua::Error::ExternalError(ref ext) = cur {
        if let Some(pe) = ext.downcast_ref::<PilotError>() {
            return match pe {
                PilotError::SafetyBlocked { method, reason } => PilotError::SafetyBlocked {
                    method: method.clone(),
                    reason: reason.clone(),
                },
                PilotError::HandoffRequired { kind, reason } => PilotError::HandoffRequired {
                    kind: kind.clone(),
                    reason: reason.clone(),
                },
                PilotError::Cancelled => PilotError::Cancelled,
                PilotError::Master(message) => PilotError::Master(message.clone()),
                PilotError::Solver(message) => PilotError::Solver(message.clone()),
                other => PilotError::Other(other.to_string()),
            };
        }
    }
    PilotError::Other(format!("lua error: {err}"))
}

fn resolve_script_path(scripts_dir: &Path, rel_or_abs: &str) -> PilotResult<PathBuf> {
    let candidate = PathBuf::from(rel_or_abs);
    if candidate.is_absolute() && candidate.exists() {
        return Ok(candidate);
    }
    let joined = scripts_dir.join(rel_or_abs);
    if joined.exists() {
        return Ok(joined);
    }
    let with_ext = scripts_dir.join(format!("{rel_or_abs}.lua"));
    if with_ext.exists() {
        return Ok(with_ext);
    }
    Err(PilotError::Other(format!(
        "lua script not found: {rel_or_abs} (searched under {})",
        scripts_dir.display()
    )))
}

fn collect_lua_files(root: &Path, dir: &Path, out: &mut Vec<ScriptEntry>) -> PilotResult<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) == Some("types") {
                continue;
            }
            collect_lua_files(root, &path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("lua") {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let category = rel
                .split('/')
                .next()
                .unwrap_or("root")
                .to_string();
            out.push(ScriptEntry {
                rel_path: rel,
                abs_path: path.display().to_string(),
                category,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::pin::Pin;
    use pilot_core::{HandoffMode, MockBackend, PilotConfig};

    #[tokio::test]
    async fn lua_snippet_runs_against_mock_and_respects_safety_guard() {
        let tmp = std::env::temp_dir().join(format!("pilot_lua_test_{}", std::process::id()));
        let mut cfg = PilotConfig::default();
        cfg.runs_dir = tmp.join("runs");
        cfg.data_dir = tmp.join("data");
        cfg.master_pack_path = tmp.join("data/master.gkmp");

        let mock = Arc::new(MockBackend::new());
        let eng = PilotEngine::new(cfg, mock.clone(), HandoffMode::CliFailFast).unwrap();
        let runner = LuaRunner::new(eng, tmp.join("scripts"));

        let out = runner
            .eval_snippet(
                r#"
                local st = pilot.state()
                local d = pilot.read.daily_state()
                pilot.log("screen=" .. st.screen .. " unreceived=" .. tostring(d.moneyUnreceived))
                if d.moneyReceivable then
                    pilot.act.daily_collect_money()
                end
                return { screen = st.screen, collected = true }
                "#,
                false,
            )
            .await
            .unwrap();
        assert_eq!(out.result["collected"], true);
        assert_eq!(out.logs.len(), 1);

        // SafetyGuard must block jewel spend even from Lua!
        let err = runner
            .eval_snippet(
                r#"
                pilot.act.shop_buy_item({ name = "Paid Pack", price = 500 })
                "#,
                false,
            )
            .await
            .unwrap_err();
        assert_eq!(err.code(), "SAFETY_BLOCKED");

        let log = tmp.join("runs").join(runner.engine.tracer().current_run_id()).join("steps.jsonl");
        let steps = fs::read_to_string(log).unwrap();
        let failure: Value = serde_json::from_str(steps.lines().last().unwrap()).unwrap();
        assert_eq!(failure["errorCode"], "SAFETY_BLOCKED");
        assert_eq!(failure["screen"], "home");
        let summary = failure["summary"].as_str().unwrap();
        assert!(summary.lines().any(|s| s.contains("<snippet>") && s.contains(":2:")), "{summary}");

        let scoped = RunApproval { confirm_danger: false, tower_retire: true };
        let script = tmp.join("guarded.lua");
        fs::write(&script, r#"
            return { run = function()
                assert(pilot.tower_retire_allowed)
                assert(not pcall(pilot.act.shop_buy_item, {price=500}))
                assert(not pcall(pilot.call, "produce_retire", {}, {confirm_danger=true}))
                pilot.act.tower_action({op="request_retire"})
                pilot.act.tower_action({op="confirm_retire"})
            end }
        "#).unwrap();
        mock.set_response("tower_action", json!({"status":"requested"})).await;
        runner.run_script(script.to_str().unwrap(), json!({}), scoped).await.unwrap();
        let calls = mock.recorded_calls().await;
        assert_eq!(calls.iter().filter(|c| c.0 == "tower_action").count(), 2);
        assert!(!calls.iter().any(|c| c.0 == "produce_retire" || c.0 == "shop_buy_item"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn achievement_list_forwards_filters_and_preserves_unclaimed_progress() {
        let tmp = std::env::temp_dir().join(format!("pilot_achievements_{}", std::process::id()));
        let cfg = PilotConfig {
            runs_dir: tmp.join("runs"),
            data_dir: tmp.join("data"),
            config_dir: tmp.join("config"),
            master_pack_path: tmp.join("missing.gkmp"),
            ..PilotConfig::default()
        };
        let mock = Arc::new(MockBackend::new());
        let engine = PilotEngine::new(cfg, mock.clone(), HandoffMode::CliFailFast).unwrap();
        let runner = LuaRunner::new(engine, tmp.join("scripts"));
        let response = json!({
            "count": 1, "completedCount": 0,
            "items": [{
                "id": "a", "category": "Idol", "characterId": "hski", "name": "成就",
                "unlocked": true, "progress": 7, "completed": false, "completedTiers": 1,
                "tiers": [
                    {"threshold": 5, "completed": true, "received": false},
                    {"threshold": 10, "completed": false, "received": false}
                ]
            }]
        });
        mock.set_response("achievement_list", response.clone()).await;
        let out = runner.eval_snippet(r#"
            return pilot.read.achievement_list({category="Idol", characterId="hski", id="a"})
        "#, false).await.unwrap();
        assert_eq!(out.result, response);
        assert_eq!(mock.recorded_calls().await, vec![(
            "achievement_list".into(), json!({"category":"Idol", "characterId":"hski", "id":"a"})
        )]);
        drop(runner);
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn idol_prepare_waits_for_matching_card_and_never_replays_a_click() {
        let lua = Lua::new();
        configure_package_path(&lua, &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts")).unwrap();
        lua.load(r#"
            local now, selected, clicked, attempts, reads, mode
            local id = "i_card-hume-3-022"
            package.loaded.pilot = {
                log = function() end,
                time = { now_local = function() return {timestampMs=now} end },
                sleep = function(ms) now = now + ms end,
                state = function() return {loading=false} end,
                read = {
                    produce_state = function() return {inProgress=false} end,
                    produce_prepare_state = function()
                        if clicked and mode ~= "no_transition" then return { supportSelectOpen=true } end
                        reads = reads + 1
                        local card = reads >= 4 and mode ~= "stale" and mode ~= "event_only" and id or ""
                        return {idolSelectOpen=true, selectedProduceId="produce-006", selectedIdolCardId=card}
                    end,
                    find = function(p)
                        assert(p.pattern=="EventTargetOnlyLabel" and (mode=="event_only" or mode=="stale"))
                        return {matches={{active=mode=="event_only",
                            path="ScreenCanvas/ContentArea/CardListContent/EventTargetOnlyLabel"}}}
                    end
                },
                act = { produce_select_idol = function(p)
                    if not p.confirm then
                        selected = selected + 1
                        if mode == "denied" then return {message="IDOL_CARD_NOT_OWNED: missing"} end
                        return {message="idol selection requested: Agitato", idolCardId=id}
                    end
                    assert(not clicked and p.confirmOnly and p.idolCardId == id and reads >= 4)
                    attempts = attempts + 1
                    if mode == "blocked" or attempts == 1 then return {message="IDOL_CONFIRM_NOT_READY: canvas"} end
                    if mode == "changed" then return {message="IDOL_SELECT_NOT_APPLIED: changed"} end
                    clicked = true
                    return {message="idol selected & confirmed: Agitato"}
                end }
            }
            local prepare = require("produce.prepare")
            local function run(case, confirm)
                now, selected, clicked, attempts, reads, mode = 0, 0, false, 0, 0, case
                local cfg = {produceId="produce-006",targetCharacterId="hume",targetIdolCardId=case=="auto" and "" or id}
                local res = prepare.select_scenario_and_idol(cfg, {confirmIdol=confirm})
                assert(selected == 1)
                return res
            end
            assert(run("auto",true).stage == "support_select" and clicked and attempts == 2)
            assert(run("preview",false).idolCardId == id and attempts == 0)
            assert(run("stale",true).error:match("^IDOL_READY_TIMEOUT: IDOL_SELECT_NOT_APPLIED") and attempts == 0)
            local filtered = run("event_only",true)
            assert(filtered.error:match("^IDOL_EVENT_FILTER") and filtered.error:match("IDOL_SELECT_NOT_APPLIED"))
            assert(attempts == 0 and not clicked)
            assert(run("denied",true).error:match("IDOL_CARD_NOT_OWNED") and attempts == 0)
            assert(run("blocked",true).error:match("IDOL_READY_TIMEOUT") and not clicked)
            assert(run("changed",true).error:match("IDOL_SELECT_NOT_APPLIED") and attempts == 2)
            assert(run("no_transition",true).error == "confirm_idol_timeout" and clicked)
            local pilot=package.loaded.pilot
            local closed=0
            local layer="IdolCardSkinNewConfirmSheetPresenter"
            local root="Canvas/UIContentArea/SheetMoveRoot/SheetRoot/"
            local original=pilot.read.produce_prepare_state
            pilot.read.produce_prepare_state=function()
                if clicked and (closed==0 or now<closed+700) then
                    return {idolSelectOpen=true,selectedProduceId="produce-006",
                        selectedIdolCardId=mode=="wrong_card" and "changed" or id}
                end
                return original()
            end
            pilot.state=function()
                if clicked and (closed==0 or now<closed+700) then
                    return {screen="ProduceIdolSelect",topLayer=layer,sheetReady=true,layersActive=true}
                end
                return {loading=false}
            end
            pilot.read.layout=function()
                return {nodes={
                    {active=true,path=root.."Title",text="プロデュースアイドル変更"},
                    {active=true,path=root.."Buttons/CancelButton",interactable=true,clickable=true},
                    {active=true,path=root.."Buttons/CancelButton/ButtonRoot/Main/Text",
                        text=mode=="wrong_label" and "切り替える" or "切り替えない"}}}
            end
            pilot.act.sheet_close=function(p)
                assert(closed==0 and p.expectedLayer==layer)
                closed=now
                return {status="requested"}
            end
            assert(run("wrong_card",true).error=="skin_prompt" and closed==0)
            assert(run("wrong_label",true).error=="skin_prompt" and closed==0)
            assert(run("skin",true).stage=="support_select" and closed>0 and now>=closed+700)
        "#).exec().unwrap();
    }

    #[tokio::test]
    async fn produce_deck_decisions_preserve_offers_without_changing_actions() {
        let tmp = std::env::temp_dir().join(format!("pilot_deck_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let cfg = PilotConfig {
            runs_dir: tmp.join("runs"),
            data_dir: tmp.join("data"),
            config_dir: tmp.join("config"),
            master_pack_path: tmp.join("data/missing.gkmp"),
            ..PilotConfig::default()
        };
        let mock = Arc::new(MockBackend::new());
        mock.set_response("produce_state", json!({
            "stepNumber": 7, "idolCardId": "idol", "producePoint": 130, "drinks": [],
            "deckContext": {
                "cards": [{"id":"A","upgradeCount":1,"number":3,"deleted":false},
                          {"id":"A","upgradeCount":0,"number":4,"deleted":true}],
                "items": [{"id":"item","fireCount":1}], "supportCards": [],
                "forecast": {"producerLevel":73, "excludedCardIds":[], "disabledCardIds":["before"],
                    "memoryCards":[{"slot":1,"phase":"EndAuditionMid","valid":true,"id":"late","upgradeCount":1,"customizeGrowEffectIds":["grow"]}]},
                "remaining": {"8":["Shop|shop","LessonVocalSp|lesson"]}, "errors":[]
            }
        })).await;
        mock.set_response("produce_reward_action", json!({"message":"reward receive requested (slot=2)"})).await;
        mock.set_response("produce_shop_buy", json!({"message":"produce shop buy clicked"})).await;
        mock.set_response("produce_advance", json!({"message":"nothing to advance"})).await;
        let eng = PilotEngine::new(cfg, mock.clone(), HandoffMode::CliFailFast).unwrap();
        let runner = LuaRunner::new(
            eng.clone(),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
        );
        let run_id = eng.tracer().current_run_id();
        runner.eval_snippet(r#"
            local config = require("produce.config")
            local h = require("produce.handlers")
            pilot.sleep = function() end
            pilot.wait.loading_done = function() end
            pilot.wait.event = function() end
            local function run(cfg)
                local reward = {active=true, rewardType="Mixed", skipVisible=true, rewards={
                    {index=1, cardId="common", cardRarity="R", recommended=true},
                    {index=2, cardId="rare", cardRarity="Ssr", cardUpgradeCount=1}
                }}
                local function reward_attempt(offer, reads)
                    pilot.read.produce_reward = function() return table.remove(reads,1) end
                    assert(h.handle_reward(offer,cfg,h.read_decision_state(cfg,offer)))
                end
                local ready = {active=true, receiveEnabled=true}
                reward_attempt(reward,{ready})
                reward_attempt(reward,{{active=true,receiveEnabled=false,skipVisible=true},ready})
                reward_attempt({rewardType="ProduceCard",rerollEnabled=true,
                                rewards={{index=1,cardId="weak",cardRarity="N"}}},{})
                reward_attempt({rewardType="ProduceDrink",rewards={{index=1,drinkId="drink",
                                resourceType="ProduceDrink",drinkRarity="Sr"}}},{ready})
                local shop = {producePoint=130, remainRerollCount=2, items={
                    {index=0,position=1,resourceType="ProduceCard",resourceId="sale",
                     price=90,discount=true,upgradeCount=1,rarity="Sr"},
                    {index=1,resourceType="ProduceCard",resourceId="locked",price=5,locked=true,discount=true},
                    {index=2,resourceType="ProduceCard",resourceId="gone",price=5,purchased=true,discount=true},
                    {index=3,resourceType="ProduceDrink",resourceId="drink",price=99}
                }}
                local confirm = true
                pilot.state = function()
                    if confirm then
                        confirm = false
                        return {layersActive=true,topLayer="ShopConfirm"}
                    end
                    return {}
                end
                assert(h.handle_shop(shop,cfg,h.read_decision_state(cfg)))
                shop.producePoint = 129 -- no longer affordable after the 40 PP reserve
                assert(h.handle_shop(shop,cfg,h.read_decision_state(cfg)))
            end
            run(config.resolve({},{}))
            run(config.resolve({recordDeckDecisions=false},{}))
            return true
        "#, false).await.unwrap();

        let calls = mock.recorded_calls().await;
        let (on, off) = calls.split_at(calls.len() / 2);
        let actions = |calls: &[(String, Value)]| {
            calls.iter().filter(|(m, _)| m != "produce_state").cloned().collect::<Vec<_>>()
        };
        assert_eq!(actions(on), actions(off));
        assert!(off.iter().all(|(_, p)| p.get("includeDeckContext").is_none()));
        assert_eq!(on.iter().filter(|(_, p)| p["includeDeckContext"] == true).count(), 5);
        assert!(on.iter().filter(|(_, p)| p["includeDeckContext"] == true)
            .all(|(_, p)| p["includeDeckForecast"] == true));
        assert!(on.iter().any(|(m, p)| m == "produce_shop_buy" && *p == json!({"index":0})));
        assert!(on.iter().all(|(m, _)| m != "produce_deck_decision"));

        let trace = fs::read_to_string(tmp.join("runs").join(&run_id).join("steps.jsonl")).unwrap();
        let rows: Vec<Value> = trace.lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap())
            .filter(|step| step["method"] == "produce_deck_decision")
            .map(|mut step| {
                assert_eq!(step["runId"], run_id);
                step["params"].take()
            })
            .collect();
        assert_eq!(rows.len(), 5, "one observation per card reward/shop, none for drinks or opt-out");
        assert_eq!(rows[0]["offer"]["rewards"][0]["cardId"], "common");
        assert_eq!(rows[0]["scores"][1]["score"], 52);
        assert_eq!(rows[0]["indexBase"], 1);
        assert_eq!(rows[0]["decision"]["action"], "take");
        assert_eq!(rows[0]["decision"]["index"], 2);
        assert_eq!(rows[1]["bestIndex"], 2);
        assert_eq!(rows[1]["decision"]["action"], "skip");
        assert_eq!(rows[1]["decision"]["index"], 0);
        assert_eq!(rows[2]["decision"]["action"], "reroll");
        let shop = &rows[3];
        assert_eq!(shop["source"], "shop");
        assert_eq!(shop["state"]["deckContext"]["cards"][1]["deleted"], true);
        assert_eq!(shop["state"]["deckContext"]["items"][0]["id"], "item");
        assert_eq!(shop["state"]["deckContext"]["remaining"]["8"][0], "Shop|shop");
        for row in [&rows[0], shop] {
            let forecast = &row["state"]["deckContext"]["forecast"];
            assert_eq!(forecast["memoryCards"][0]["customizeGrowEffectIds"][0], "grow");
            assert_eq!(forecast["excludedCardIds"], json!([]));
        }
        assert_eq!(shop["offer"]["producePoint"], 130);
        assert_eq!(shop["offer"]["items"][1]["locked"], true);
        assert_eq!(shop["offer"]["items"][2]["purchased"], true);
        assert_eq!(shop["decision"]["index"], 0);
        assert_eq!(shop["decision"]["price"], 90);
        assert_eq!(shop["decision"]["buyClicked"], true);
        assert_eq!(shop["decision"]["confirmRequested"], true);
        assert_eq!(rows[4]["offer"]["producePoint"], 129);
        assert_eq!(rows[4]["decision"]["action"], "leave");
        assert_eq!(rows[4]["scores"], json!([]));
        fs::remove_dir_all(tmp).unwrap();
    }

    #[tokio::test]
    async fn lua_produce_planner_and_exam_solver_loop_work_against_mock() {
        let tmp = std::env::temp_dir().join(format!("pilot_lua_produce_{}", std::process::id()));
        let mut cfg = PilotConfig::default();
        cfg.runs_dir = tmp.join("runs");
        cfg.data_dir = tmp.join("data");
        cfg.master_pack_path = tmp.join("data/missing.gkmp");

        let mock = Arc::new(MockBackend::new());
        mock.set_response(
            "exam_forecast",
            json!({ "active": true, "recommendIndex": 1, "recommendSource": "forecast" }),
        )
        .await;
        let eng = PilotEngine::new(cfg, mock.clone(), HandoffMode::CliFailFast).unwrap();
        let scripts_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("scripts");
        let runner = LuaRunner::new(eng, scripts_dir);

        let out = runner
            .eval_snippet(
                r#"
                local config = require("produce.config")
                local planner = require("produce.planner")
                local legacy = {solverMode="ismcts", scenario="hif", solverBudgetMs=1200}
                local cfg = config.resolve(legacy, {produceName="N.I.A"})
                assert(cfg.setupScenario == nil and cfg.solverMode == nil)
                local solve = require("produce.exam_loop").build_solve_opts({}, legacy)
                assert(solve.mode=="open-gnrpa" and solve.budgetMs==1200)
                local ps = {
                    stamina = 22, maxStamina = 30, producePoint = 80,
                    vocal = 300, dance = 200, visual = 250,
                    vocalGrowthRatePermil = 200, danceGrowthRatePermil = 100, visualGrowthRatePermil = 0,
                    pendingStepNumber = 3
                }
                local opts = {
                    pendingStepNumber = 3,
                    refreshAvailable = true,
                    selectableStepTypes = { "OpenLessonVocalSp", "OpenLessonDanceNormal", "Refresh" },
                    cells = {
                        { index = 1, stepType = "OpenLessonVocalSp", kind = "lesson", parameterType = "Vocal", selectable = true },
                        { index = 2, stepType = "OpenLessonDanceNormal", kind = "lesson", parameterType = "Dance", selectable = true },
                    }
                }
                local chosen, reason = planner.choose_step(ps, opts, { days = {} }, cfg)

                local ex = {
                    active = true, currentTurn = 1, limitTurn = 8,
                    hand = {
                        { id = "c1", playable = true },
                        { id = "c2", playable = true }
                    },
                    drinks = {}, deck = {}, grave = {}, hold = {}, lost = {},
                    selectOverlay = { active = false, min = 0, max = 0, cards = {} }
                }
                local dec = pilot.solver.exam_session_step(ex, { mode = "seedlock-fast" })
                return { chosen = chosen, reason = reason, action = dec.action, source = dec.source }
                "#,
                false,
            )
            .await
            .unwrap();

        assert_eq!(out.result["chosen"], "OpenLessonVocalSp");
        assert_eq!(out.result["action"], json!(["play", 1]));
        assert_eq!(out.result["source"], "game-forecast");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn script_config_applies_transient_overrides_without_persisting_them() {
        let tmp = std::env::temp_dir().join(format!("pilot_lua_overrides_{}", std::process::id()));
        let scripts_dir = tmp.join("scripts");
        fs::create_dir_all(scripts_dir.join("daily")).unwrap();

        let demo_script = r#"
local pilot = require("pilot")
local M = {
  id = "daily.demo_shop",
  name = "演示商店",
  description = "测试配置",
  configSchema = {
    { key = "mode", label = "模式", type = "select", default = "recommended",
      options = { { value = "recommended", label = "仅推荐" }, { value = "custom", label = "自定义" } } },
    { key = "whitelist", label = "白名单", type = "string_list", default = {} },
    { key = "enabled", label = "启用", type = "boolean", default = true },
  },
}
M.run = function(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx.args)
  return cfg
end
return M
"#;
        fs::write(scripts_dir.join("daily/demo_shop.lua"), demo_script).unwrap();

        let mut cfg = PilotConfig::default();
        cfg.runs_dir = tmp.join("runs");
        cfg.data_dir = tmp.join("data");
        cfg.config_dir = tmp.join("config");
        cfg.scripts_dir = scripts_dir.clone();
        cfg.master_pack_path = tmp.join("data/missing.gkmp");

        let mock = Arc::new(MockBackend::new());
        let eng = PilotEngine::new(cfg, mock, HandoffMode::CliFailFast).unwrap();
        let runner = LuaRunner::new(eng, &scripts_dir);

        // 1. Discover manifest statically
        let manifests = runner.discover_manifests().unwrap();
        assert_eq!(manifests.len(), 1);
        assert_eq!(manifests[0].id, "daily.demo_shop");
        assert_eq!(manifests[0].config_schema.len(), 3);
        assert_eq!(manifests[0].config_defaults["whitelist"], json!([]));
        runner.config_store().save("daily.demo_shop", &json!({
            "mode": "recommended", "whitelist": ["Vocal Note"]
        })).unwrap();

        // Script run respects ctx.args > persisted config > defaults.
        let run_out = runner
            .run_script("daily/demo_shop.lua", json!({ "mode": "custom" }), false)
            .await
            .unwrap();
        assert_eq!(run_out.result["mode"], "custom");
        assert_eq!(run_out.result["whitelist"], json!(["Vocal Note"]));
        assert_eq!(run_out.result["enabled"], true);
        assert_eq!(runner.config_store().load_raw("daily.demo_shop").unwrap().unwrap()["mode"], "recommended");

        fs::write(scripts_dir.join("daily/demo_shop.lua"), "return { run = function() return 42 end }").unwrap();
        let edited = runner.run_script("daily/demo_shop.lua", json!({}), false).await.unwrap();
        assert_eq!(edited.result, 42);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn offline_pcall_cannot_restart_a_cancelled_simulation() {
        let tmp = std::env::temp_dir().join(format!("pilot_offline_cancel_{}", std::process::id()));
        let cfg = PilotConfig {
            runs_dir: tmp.join("runs"),
            master_pack_path: tmp.join("missing.gkmp"),
            ..PilotConfig::default()
        };
        let engine = PilotEngine::new(cfg, Arc::new(MockBackend::new()), HandoffMode::CliFailFast).unwrap();
        let runner = LuaRunner::new(Arc::clone(&engine), &tmp);
        let run_id = engine.tracer().current_run_id();
        {
            let lua = runner.local_vm(Arc::new(Mutex::new(Vec::new()))).unwrap();
            let solver = shared_solvers(&lua, &engine, true).unwrap();
            lua.globals().set("solver", solver).unwrap();
            let stop = Arc::clone(&engine);
            lua.globals().set("stop", lua.create_function(move |_, ()| {
                stop.request_cancel();
                Ok(())
            }).unwrap()).unwrap();

            let result = lua.load(r#"
                local req = {snapshot = {rules = {masterHash = 'offline'}}}
                assert(not pcall(solver.contest_simulate, req))
                stop()
                local ok, err = pcall(solver.contest_simulate, req)
                assert(not ok and tostring(err):find("operation cancelled", 1, true))
                return solver.contest_simulate(req)
            "#).eval_async::<LuaValue>().await.map_err(map_lua_err);
            assert!(matches!(result, Err(PilotError::Cancelled)));
            assert!(engine.is_cancelled());

            let preview = runner.eval_offline("return snapshot.n * 2", &json!({"n": 3})).await.unwrap();
            assert_eq!(preview.result, 6);
            assert_eq!(engine.tracer().current_run_id(), run_id);
            assert!(engine.is_cancelled());
        }
        assert!(!engine.is_cancelled());
        assert!(engine.status().await.running_task.is_none());
        let next = runner.eval_offline("return snapshot.n * 2", &json!({"n": 5})).await.unwrap();
        assert_eq!(next.result, 10);
        assert_eq!(engine.tracer().current_run_id(), run_id);
    }

    #[tokio::test]
    async fn offline_preview_uses_only_supplied_data_and_read_only_config() {
        let tmp = std::env::temp_dir().join(format!("pilot_real_shop_{}", std::process::id()));
        let scripts_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("scripts");

        let mut cfg = PilotConfig::default();
        cfg.runs_dir = tmp.join("runs");
        cfg.data_dir = tmp.join("data");
        cfg.config_dir = tmp.join("config");
        cfg.scripts_dir = scripts_dir.clone();
        cfg.master_pack_path = tmp.join("data/missing.gkmp");

        let mock = Arc::new(MockBackend::new());
        let eng = PilotEngine::new(cfg, mock.clone(), HandoffMode::CliFailFast).unwrap();
        let runner = LuaRunner::new(eng, &scripts_dir);

        let preview = runner.eval_offline(r#"
            local cfg = pilot.config.load("daily.shop", {limit = 4})
            pilot.log("budget", snapshot.balance)
            return {count = math.min(cfg.limit, snapshot.balance // snapshot.price)}
        "#, &json!({"balance": 35, "price": 10})).await.unwrap();
        assert_eq!(preview.result["count"], 3);
        assert_eq!(preview.logs, ["budget 35"]);
        assert!(runner.eval_offline("pilot.act.sheet_confirm()", &json!({})).await.is_err());
        assert!(runner.eval_offline("pilot.config.save('daily.shop', {})", &json!({})).await.is_err());
        let result = runner.eval_offline(r#"
            assert(not pilot.call and not pilot.read and not pilot.solver.solve_live_exam)
            return pilot.solver.contest_simulate({snapshot = snapshot})
        "#, &json!({"rules":{"masterHash":"offline"}})).await;
        assert!(matches!(result, Err(PilotError::Master(_))));
        assert!(mock.recorded_calls().await.is_empty());
        assert!(!runner.config_store().exists("daily.shop").unwrap());

        let manifests = runner.discover_manifests().unwrap();
        let routine = manifests.iter().find(|m| m.id == "daily.run_all").unwrap();
        let preview = runner.eval_offline(r#"
            local daily = require("daily.run_all")
            return daily.plan(pilot.config.from_schema(daily.id, daily.configSchema))
        "#, &json!({})).await.unwrap();
        assert_eq!(preview.result, routine.config_defaults["enabledSteps"]);
        let empty = runner.eval_offline(
            "return require('daily.run_all').plan(snapshot)", &json!({"enabledSteps":[]}),
        ).await.unwrap();
        assert_eq!(empty.result, json!([]));
        assert!(!runner.config_store().exists("daily.run_all").unwrap());
        assert!(mock.recorded_calls().await.is_empty());
        let tower = manifests.iter().find(|m| m.id == "events.tower").unwrap();
        assert_eq!(tower.config_defaults["characterId"], "");
        assert!(tower.config_schema.iter().any(|f| f.key == "characterId"
            && f.field_type == "select" && f.options.iter().any(|opt| opt.value == "hski")));
        let next = runner.eval_offline(
            "return require('events.tower').plan(snapshot)",
            &json!({"total":1, "floors":[{"floor":1, "clearRank":0, "available":true}]}),
        ).await.unwrap();
        assert_eq!(next.result["floor"], 1);
        assert!(!runner.config_store().exists("events.tower").unwrap());
        let club_m = manifests.iter().find(|m| m.id == "daily.club").unwrap();
        assert!(club_m.config_schema.iter().any(|f| f.key == "requestItem"));
        let work_m = manifests.iter().find(|m| m.id == "daily.work").unwrap();
        let pref_field = work_m
            .config_schema
            .iter()
            .find(|f| f.key == "preferredCharacter")
            .unwrap();
        assert!(pref_field
            .description
            .as_deref()
            .unwrap_or("")
            .contains("绝好调"));

        let prod_m = manifests.iter().find(|m| m.id == "produce.run").unwrap();
        assert!(!prod_m
            .config_schema
            .iter()
            .any(|f| matches!(f.key.as_str(), "scenario" | "solverMode")));
        let shop = manifests.iter().find(|m| m.id == "daily.shop").unwrap();
        assert_eq!(shop.config_defaults["whitelist"], json!([]));
        let preview = runner.eval_offline("return require('produce.preview')(snapshot)", &json!({})).await.unwrap();
        assert_eq!(preview.result["live"], false);
        assert!(preview.result["dp"]["plan"].as_array().unwrap().len() >= 2);
        assert!(preview.result["dp"]["candidates"].as_array().unwrap().len() >= 2);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parse_live_exam_step_options_rejects_malformed_table() {
        let lua = Lua::new();
        let def_none = parse_live_exam_step_options(None).unwrap();
        assert_eq!(def_none.mode, "open-gnrpa");
        assert_eq!(def_none.use_drinks, None);
        assert_eq!(def_none.target_score, None);

        let def_nil = parse_live_exam_step_options(Some(LuaValue::Nil)).unwrap();
        assert_eq!(def_nil.mode, "open-gnrpa");

        let valid: LuaValue = lua
            .load(r#"return { mode = "auto", targetScore = 2500, useDrinks = false }"#)
            .eval()
            .unwrap();
        let parsed = parse_live_exam_step_options(Some(valid)).unwrap();
        assert_eq!(parsed.mode, "auto");
        assert_eq!(parsed.target_score, Some(2500));
        assert_eq!(parsed.use_drinks, Some(false));

        let malformed: LuaValue = lua
            .load(r#"return { targetScore = "2500", useDrinks = false }"#)
            .eval()
            .unwrap();
        let err = parse_live_exam_step_options(Some(malformed)).unwrap_err();
        assert!(
            err.to_string().contains("invalid exam solve options"),
            "unexpected error: {err}"
        );
    }

    /// Thin wrapper around `MockBackend` that dismisses the `produce_drink_max` sheet
    /// immediately after `produce_drink_max_discard` is invoked.
    struct DismissingMockBackend {
        inner: Arc<MockBackend>,
    }

    impl pilot_core::GameBackend for DismissingMockBackend {
        fn backend_name(&self) -> &'static str {
            self.inner.backend_name()
        }

        fn addr(&self) -> String {
            self.inner.addr()
        }

        fn is_connected(&self) -> bool {
            self.inner.is_connected()
        }

        fn connect<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<
            Box<
                dyn Future<Output = PilotResult<pilot_protocol::BridgeHello>>
                    + Send
                    + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            self.inner.connect()
        }

        fn disconnect<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = ()> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            self.inner.disconnect()
        }

        fn call<'life0, 'life1, 'async_trait>(
            &'life0 self,
            method: &'life1 str,
            params: Value,
            timeout_ms: u64,
        ) -> Pin<
            Box<
                dyn Future<Output = PilotResult<pilot_protocol::ResponseMessage>>
                    + Send
                    + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let inner = Arc::clone(&self.inner);
            let method_owned = method.to_string();
            Box::pin(async move {
                let res = inner.call(&method_owned, params, timeout_ms).await;
                if method_owned == "produce_drink_max_discard" && res.is_ok() {
                    inner
                        .set_response(
                            "produce_drink_max",
                            json!({ "active": false, "ready": false, "items": [] }),
                        )
                        .await;
                }
                res
            })
        }

        fn subscribe_events(
            &self,
        ) -> tokio::sync::broadcast::Receiver<pilot_protocol::BridgeEvent> {
            self.inner.subscribe_events()
        }
    }

    #[test]
    fn planner_covers_legend_secondary_floors_then_specializes_to_cap() {
        let lua = Lua::new();
        configure_package_path(&lua, &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts")).unwrap();
        lua.load(r#"
            local planner = require("produce.planner")
            -- Paused hski-3-015 run, with hypothetical alternative lessons.
            local target = {stepType="AuditionFinal", vocal=1062, dance=1360, visual=1827,
                parameterBaseLine=950, baseScore=173950, rivals={{min=146133,max=201803},{min=97422,max=129896}},
                scoreCurve={
                    {parameter=0,vocal=64,dance=482,visual=964},
                    {parameter=1062,vocal=6436,dance=6854,visual=7336},
                    {parameter=1360,vocal=7640,dance=8642,visual=9124},
                    {parameter=1827,vocal=9527,dance=10529,visual=11926},
                    {parameter=10000,vocal=42549,dance=43551,visual=44949}}}
            local ps = {produceId="produce-006", stamina=34, maxStamina=34, pendingStepNumber=1,
                vocal=767,dance=815,visual=2543,vocalLimit=3000,danceLimit=3000,visualLimit=3000}
            local opts = {selectableStepTypes={"LegendLessonVisualSp","LegendLessonDanceNormal","LegendLessonVocalNormal"}}
            local sched = {nextExamTarget=target, finalExamTarget=target, days={{stepNumber=1,lessonRewards={
                LegendLessonVisualSp={visual=400},LegendLessonDanceNormal={dance=300},LegendLessonVocalNormal={vocal=300}
            }},{stepNumber=2,stepTypes={"AuditionFinal"}}}}
            local step, _, trace = planner.choose_step(ps, opts, sched, {})
            assert(step=="LegendLessonVocalNormal", step)
            local best=trace.candidates[1]
            assert(best.chosen and best.secondaryGap==135 and best.gain.vocal==300)
            assert(trace.exam.ratingDelta==best.ratingDelta and trace.exam.expectedRank>1)
            assert(trace.primary=="Visual" and trace.baseline==950 and trace.secondaryGap==318)
            for _, c in ipairs(trace.candidates) do
                if c.stepType=="LegendLessonVisualSp" then
                    assert(c.secondaryGap==318 and not c.chosen)
                end
            end
            -- Skew is not an eligibility rule; a sole SP lesson is still legal.
            local only = {selectableStepTypes={"LegendLessonVisualSp"}}
            assert(planner.choose_step(ps,only,sched,{})=="LegendLessonVisualSp")
            -- Strict baseline priority: closing a 1-pt shortfall beats a +400 SP lesson when the exam is in view.
            ps.vocal,ps.dance,ps.visual=950,949,2543
            local near = planner.plan_dp(ps,opts,sched,{})
            assert(near.stepType=="LegendLessonDanceNormal", "1-pt gap must be closed before SP lesson, got "..tostring(near.stepType))
            ps.dance=950
            assert(planner.choose_step(ps,opts,sched,{})=="LegendLessonVisualSp")
            ps.visual=3000
            local capped = planner.plan_dp(ps,opts,sched,{})
            assert(capped.stepType~="LegendLessonVisualSp")
            -- A midterm has its own baseline, not the final's 950.
            ps.vocal,ps.dance,ps.visual=300,300,1000
            sched.nextExamTarget={stepType="AuditionMid1",vocal=400,dance=600,visual=800,parameterBaseLine=300}
            sched.days[2].stepTypes={"AuditionMid1"}
            local mid = planner.plan_dp(ps,opts,sched,{})
            assert(mid.baseline==300 and mid.stepType=="LegendLessonVisualSp")
            -- Equal references use growth as tie-break, without distorting +400 SP vs +300 Normal.
            local tied={vocal=1000,dance=1000,visual=1000,stepType="AuditionFinal"}
            ps.danceGrowthRatePermil=300
            local tie=planner.plan_dp(ps,opts,{finalExamTarget=tied,days=sched.days},{})
            assert(tie.primary=="Dance" and tie.baseline==0 and tie.stepType=="LegendLessonVisualSp")
            local equalYield={days={{stepNumber=1,lessonRewards={
                LegendLessonVisualNormal={visual=300},LegendLessonDanceNormal={dance=300}
            }},{stepNumber=2,stepTypes={"AuditionFinal"}}},finalExamTarget=tied}
            local equalTie=planner.plan_dp(ps,{selectableStepTypes={"LegendLessonVisualNormal","LegendLessonDanceNormal"}},equalYield,{})
            assert(equalTie.stepType=="LegendLessonDanceNormal")
        "#).exec().unwrap();
    }

    #[test]
    fn planner_uses_future_events_and_supports_to_cover_secondary_floors() {
        let lua = Lua::new();
        configure_package_path(&lua, &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts")).unwrap();
        lua.load(r#"
            local planner = require("produce.planner")
            local ps = {produceId="produce-005",stamina=30,maxStamina=30,pendingStepNumber=1,
                vocal=500,dance=500,visual=900}
            local target = {stepType="AuditionFinal",vocal=1000,dance=1000,visual=1500,parameterBaseLine=900}
            local opts = {selectableStepTypes={"LessonVisualSp","LessonDanceNormal"}}
            local days = {{stepNumber=1,lessonRewards={
                LessonDanceNormal={dance=180},LessonVisualSp={visual=200}}},
                {stepNumber=2,stepTypes={"EventSchool"},eventRewards={EventSchool={
                    vocal=400,dance=300,staminaCost=2,
                    bonuses={{key=1,stat="Dance",amount=100,condition="",remaining=1}}}}},
                {stepNumber=3,stepTypes={"AuditionFinal"}}}
            local sched={days=days,finalExamTarget=target}
            assert(planner.choose_step(ps,opts,sched,{dpHorizonDays=1})=="LessonDanceNormal")
            local dp=planner.plan_dp(ps,opts,sched,{})
            assert(dp.stepType=="LessonVisualSp" and dp.projectedStats.dance==900)
            assert(dp.candidates[1].secondaryGap==0 and dp.projectedExam.ratingDelta==2300)
            -- Any shortfall below 900 prioritizes covering the baseline when the exam is in view.
            days[2].eventRewards.EventSchool.bonuses[1].amount=99
            assert(planner.choose_step(ps,opts,sched,{})=="LessonDanceNormal")
            days[2].eventRewards.EventSchool.bonuses[1].amount=0
            assert(planner.choose_step(ps,opts,sched,{})=="LessonDanceNormal")
            days[2].eventRewards.EventSchool.bonuses[1].amount=100
            assert(planner.choose_step(ps,opts,sched,{})=="LessonVisualSp")
            -- Several routes share the same stats after choosing in opposite order.
            -- Credit during beam pruning must not change final route value.
            for i=2,6 do
                table.insert(days,i,{stepNumber=i,stepTypes={"LessonDanceNormal","LessonVocalNormal","LessonVisualSp"},
                    lessonRewards={LessonDanceNormal={dance=50,staminaCost=1},
                    LessonVocalNormal={vocal=50,staminaCost=1},LessonVisualSp={visual=50,staminaCost=1}}})
            end
            days[7].stepNumber=7
            days[8].stepNumber=8
            local narrow=planner.plan_dp(ps,opts,sched,{dpBeamWidth=4})
            local wide=planner.plan_dp(ps,opts,sched,{dpBeamWidth=256})
            assert(narrow.value<=wide.value+1e-6)
            local sum = narrow.plan[#narrow.plan].endStamina * 0.1
            for _, p in ipairs(narrow.plan) do sum=sum+p.imm end
            assert(math.abs(narrow.value-sum)<1e-6)
        "#).exec().unwrap();
    }

    #[test]
    fn planner_preserves_cap_routes_and_limits_conditional_gains() {
        let lua = Lua::new();
        configure_package_path(&lua, &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts")).unwrap();
        lua.load(r#"
            local planner = require("produce.planner")
            local ps = {stamina=25, maxStamina=30, vocal=900, dance=300, visual=100,
                        vocalLimit=1000, danceGrowthRatePermil=500, pendingStepNumber=1}
            local opts = {selectableStepTypes={"Interval"}}
            local sched = {days={
                {stepNumber=2,stepTypes={"LessonVocalNormal","LessonDanceNormal"},lessonRewards={
                    LessonVocalNormal={vocal=100,staminaCost=5},
                    LessonDanceNormal={dance=50,includesGrowth=false,staminaCost=5}}},
                {stepNumber=3,stepTypes={"EventSchool"},eventRewards={
                    EventSchool={vocal=100,staminaCost=3}}},
            }}
            -- The higher immediate score on day 2 would waste day 3's entire reward.
            local dp = planner.plan_dp(ps,opts,sched,{dpBeamWidth=4})
            assert(dp.plan[2].stepType=="LessonDanceNormal")
            assert(dp.projectedStats.vocal==1000 and dp.projectedStats.dance==375)
            assert(dp.plan[3].endStamina==17)
            local lesson = {dance=100,visual=10,includesGrowth=true,staminaCost=4,bonuses={
                {key=3,remaining=1,condition="dance-0400_0000",stat="Visual",amount=20},
                {key=3,remaining=1,condition="dance-0400_0000",stat="Vocal",amount=5},
                {key=1,remaining=2,condition="",stat="Vocal",amount=1}}}
            local days = {}
            for i=1,3 do
                days[i]={stepNumber=i,stepTypes={"LessonDanceNormal"},lessonRewards={LessonDanceNormal=lesson}}
            end
            dp = planner.plan_dp(ps,{selectableStepTypes={"LessonDanceNormal"}},{days=days},{})
            assert(dp.projectedStats.dance==600 and dp.projectedStats.visual==150)
            assert(dp.projectedStats.vocal==907 and dp.plan[3].endStamina==13)
            ps.stamina=2
            dp = planner.plan_dp(ps,{selectableStepTypes={"LessonDanceNormal"}},{days=days},{dpHorizonDays=1})
            assert(dp.projectedStats.dance==350 and dp.projectedStats.visual==105)
        "#).exec().unwrap();
    }

    #[test]
    fn lesson_cost_prefers_the_schedule_then_configuration() {
        let lua = Lua::new();
        configure_package_path(&lua, &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts")).unwrap();
        lua.load(r#"
            local planner=require("produce.planner")
            local cfg=require("produce.config").resolve({lessonStaminaCost=3,spLessonStaminaCost=9},nil,{})
            local ps={stamina=30,maxStamina=35,pendingStepNumber=4,staminaReduceRatePermil=1000}
            local function cost(step,quoted)
                local opts={cells={{stepType=step,kind="lesson",selectable=true}}}
                local sched={days={{stepNumber=4,lessonRewards={[step]={vocal=120,staminaCost=quoted}}}}}
                local plan=planner.plan_dp(ps,opts,sched,cfg)
                assert(plan.projectedStats.vocal==120)
                return -plan.candidates[1].deltaStamina
            end
            assert(cost("LegendLessonVocalSp",7)==7)
            assert(cost("SelfLessonVocalNormal",5)==5)
            assert(cost("OpenLessonVocalSp",0)==0)
            assert(cost("LessonVocalNormal")==6)
            assert(cost("LegendLessonVocalSp")==18)
            cfg.spLessonStaminaCost=0
            assert(cost("LegendLessonVocalSp")==0)
        "#).exec().unwrap();
    }

    #[test]
    fn planner_reads_live_bonus_conditions_and_zero_recovery() {
        let lua = Lua::new();
        configure_package_path(&lua, &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts")).unwrap();
        lua.load(r#"
            local planner = require("produce.planner")
            local ps = {stamina=23,maxStamina=32,pendingStepNumber=1,
                vocal=601,dance=503,visual=450,beforeAuditionRefreshRecoveryPermil=700}
            local reward = {vocal=24,staminaCost=3,bonuses={
                {key=1,remaining=1,condition="vocal-0625_0000",stat="Dance",amount=10},
                {key=2,remaining=1,condition="stamina_ratio-0625_0000",stat="Visual",amount=25},
                {key=3,remaining=1,condition="dance-0504_0000",stat="Visual",amount=30},
                {key=4,remaining=1,condition="visual-0200_0600",stat="Dance",amount=99},
                {key=5,remaining=1,condition="unknown-0010_0000",stat="Dance",amount=99},
            }}
            local schedule = {beforeAuditionRefreshRecoveryPermil=0,examStaminaThreshold=21,
                days={{stepNumber=1,lessonRewards={LessonVocalSp=reward}},
                    {stepNumber=2,stepTypes={"AuditionFinal|exam"}}}}
            local opts = {selectableStepTypes={"LessonVocalSp"}}
            local cfg = {preExamAutoRecoveryPermil=500,avoidLessonBelowStamina=21}
            local dp = planner.plan_dp(ps,opts,schedule,cfg)
            assert(dp.preExamAutoRecovery==0 and dp.plan[2].endStamina==20)
            assert(dp.projectedStats.dance==513 and dp.projectedStats.visual==475)
            schedule.examStaminaThreshold=19
            local unchanged = planner.plan_dp(ps,opts,schedule,cfg)
            assert(unchanged.value==dp.value and unchanged.dangerStamina==21)
            cfg.avoidLessonBelowStamina=0
            local lessRisk = planner.plan_dp(ps,opts,schedule,cfg)
            assert(lessRisk.value>dp.value and lessRisk.dangerStamina==0)
            ps.stamina=22
            reward.bonuses[1].condition="vocal-0626_0000"
            schedule.beforeAuditionRefreshRecoveryPermil=nil
            local changed=planner.plan_dp(ps,opts,schedule,{})
            assert(changed.preExamAutoRecovery==22 and changed.projectedStats.dance==503
                and changed.projectedStats.visual==450)
        "#).exec().unwrap();
    }

    #[test]
    fn event_choice_uses_future_lessons_and_counts_each_gain_once() {
        let lua = Lua::new();
        configure_package_path(&lua, &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts")).unwrap();
        lua.load(r#"
            local chosen, trace
            pilot={read={
                produce_schedule=function() return {days={
                    {stepNumber=4,eventRewards={EventSchool={dance=150}}},
                    {stepNumber=5,stepTypes={"LessonVocalNormal"},lessonRewards={LessonVocalNormal={vocal=100}}}
                }} end,
                produce_event=function() return {active=false} end},
                act={produce_event_choose=function(p)
                    chosen,trace=p.index,p.planning
                    return {message="execution requested"}
                end}, sleep=function()end, log=function()end, wait={loading_done=function()end}}
            local ps={stepNumber=4,pendingStepNumber=5,vocal=900,dance=300,visual=100,
                      vocalLimit=1000,danceLimit=450,stamina=25,maxStamina=30,producePoint=30}
            local handlers=require("produce.handlers")
            assert(handlers.handle_event({choices={
                {index=1,vocal=100,statGain=100},
                {index=2,dance=65,statGain=65},
                {index=3,visual=160,statGain=160,producePointCost=40},
                {index=4,visual=200,statGain=200,disabled=true}
            }},ps,{}))
            assert(chosen==2)
            assert(trace.candidates[1].choiceIndex==2 and trace.candidates[1].gain.dance==65)
            assert(trace.candidates[1].projected.vocal==1000 and trace.candidates[1].secondaryGap==0)
            local target={stepType="AuditionFinal",vocal=600,dance=500,visual=900,parameterBaseLine=350}
            pilot.read.produce_schedule=function()
                return {nextExamTarget=target,days={{stepNumber=5,stepTypes={"AuditionFinal"}}}}
            end
            -- When both Dance (200) and primary Visual (100) are below baseline=350,
            -- total shortfall is 400 and +160 Visual closes more gap (240 vs 280).
            ps.dance=200
            local choices={{index=1,dance=120,statGain=120},{index=2,visual=160,statGain=160}}
            assert(handlers.handle_event({choices=choices},ps,{}))
            assert(chosen==2 and trace.primary=="Visual" and trace.secondaryGap==400)
            -- Once primary Visual meets 350, Dance's 150-pt shortfall beats +160 Visual;
            -- once all 3 meet 350 (gap=0), Visual wins.
            ps.visual=350
            assert(handlers.handle_event({choices=choices},ps,{}))
            assert(chosen==1 and trace.primary=="Visual" and trace.secondaryGap==150)
            ps.dance=350
            assert(handlers.handle_event({choices=choices},ps,{}))
            assert(chosen==2 and trace.secondaryGap==0)
            ps.dance=300
            ps.visual=100
            local planner=require("produce.planner")
            local dp=planner.plan_dp(ps,{pendingStepNumber=4,selectableStepTypes={"EventSchool"}},
                {days={{stepNumber=4,eventRewards={EventSchool={choices={
                    {dance=30,visual=-5,staminaCost=2,producePointCost=20},
                    {visual=200,staminaCost=26}}}}}}},{})
            assert(dp.projectedStats.dance==330 and dp.projectedStats.visual==95)
            assert(dp.plan[1].producePoint==10 and dp.plan[1].endStamina==23)
        "#).exec().unwrap();
    }

    #[test]
    fn evaluation_respects_score_breakpoints_rival_ranges_and_caps() {
        let lua = Lua::new();
        configure_package_path(&lua, &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts")).unwrap();
        lua.load(r#"
            local eval = require("produce.evaluation")
            local final={stepType="AuditionFinal",vocal=1000,dance=1000,visual=1000,baseScore=300000,
                rivals={{min=290000,max=309999}},scoreCurve={
                    {parameter=0,vocal=0,dance=0,visual=0},
                    {parameter=1000,vocal=1000,dance=1000,visual=1000}}}
            local ctx={next=final,final=final,dangerStamina=10,limits={Vocal=1000,Dance=1000,Visual=1000}}
            local value=eval.build({produceId="produce-006"},{},ctx)
            local points,score,rank,mid=value(1000,1000,1000,10)
            assert(score==300000 and mid==nil and math.abs(rank-1.5)<0.001)
            assert(math.abs(points-(6300+4500+1300))<0.1)
            assert(value(1000,1000,1000,5)<points)
            final.baseScore=2500000
            value=eval.build({produceId="produce-006"},{},ctx)
            assert(value(1000,1000,1000,10)==6300+8700+1700)
            local nia=eval.build({produceId="produce-005"},{},ctx)
            assert(nia(1000,1000,1000,nil,140000)==6900+9400)
            local planner=require("produce.planner")
            final.baseScore=300000
            final.scoreCurve[2].vocal=2000
            local dp=planner.plan_dp({produceId="produce-006",stamina=20,maxStamina=30,
                vocal=900,dance=900,visual=1000,pendingStepNumber=1},
                {selectableStepTypes={"LessonDanceNormal","LessonVocalNormal"}},
                {nextExamTarget=final,finalExamTarget=final,days={{stepNumber=1,lessonRewards={
                    LessonVocalNormal={vocal=100},LessonDanceNormal={dance=100}}}}},{})
            assert(dp.stepType=="LessonVocalNormal" and dp.projectedExam.finalScore==292500)
        "#).exec().unwrap();
    }

    #[tokio::test]
    async fn lua_stamina_dp_planner_and_smart_drink_max_work_end_to_end() {
        let tmp = std::env::temp_dir().join(format!("pilot_lua_dp_drink_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let mut cfg = PilotConfig::default();
        cfg.runs_dir = tmp.join("runs");
        cfg.data_dir = tmp.join("data");
        cfg.config_dir = tmp.join("config");
        cfg.master_pack_path = tmp.join("data/missing.gkmp");

        let drink_max_active = json!({
            "active": true,
            "ready": true,
            "drinkLimitCount": 3,
            "hasCount": 3,
            "addCount": 1,
            "discardCount": 1,
            "selectedCount": 0,
            "selectionMode": "keep",
            "items": [
                { "slot": 0, "isGetDrink": true,  "drinkIndex": 0, "isSelected": false, "id": "p_drink-ssr-1", "name": "特製ハブドリンク", "rarity": "Ssr", "planType": "Sense", "description": "好調+4 スキルカード使用数追加+1" },
                { "slot": 1, "isGetDrink": false, "drinkIndex": 0, "isSelected": false, "id": "p_drink-sr-1",  "name": "センブリソーダ",   "rarity": "Sr",  "planType": "Logic", "description": "カードを引く+2" },
                { "slot": 2, "isGetDrink": false, "drinkIndex": 1, "isSelected": false, "id": "p_drink-n-1",   "name": "ビタミンドリンク", "rarity": "N",   "planType": "Common", "description": "体力回復+3" },
                { "slot": 3, "isGetDrink": false, "drinkIndex": 2, "isSelected": false, "id": "p_drink-r-1",   "name": "アイスコーヒー",   "rarity": "R",   "planType": "Common", "description": "スコア上昇" }
            ],
            "error": ""
        });
        let mock = Arc::new(MockBackend::new());
        mock.set_response("produce_drink_max", drink_max_active.clone())
            .await;
        mock.set_response(
            "produce_drink_max_discard",
            json!({ "message": "drink max discarded [N:ビタミンドリンク] -> confirmed: ok" }),
        )
        .await;
        mock.set_response(
            "produce_event_choose",
            json!({ "message": "event choice execution requested" }),
        )
        .await;
        mock.set_response("produce_event", json!({ "active": false }))
            .await;
        let backend = Arc::new(DismissingMockBackend {
            inner: Arc::clone(&mock),
        });
        let eng = PilotEngine::new(cfg, backend, HandoffMode::CliFailFast).unwrap();
        let _ = eng.refresh_state().await;
        let scripts_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("scripts");
        let runner = LuaRunner::new(eng.clone(), scripts_dir);
        let out = runner
            .eval_snippet(
                r#"
                local config = require("produce.config")
                local planner = require("produce.planner")
                local handlers = require("produce.handlers")
                local cfg = config.resolve()

                -- Case 1: Zero-refresh priority with 50% pre-exam auto-recovery!
                -- HP=15/30, Day 1 SP (cost 8 -> 7), Day 2 Normal (cost 6 -> 1), Day 3 Exam (+15 auto -> 16).
                -- DP should take ZERO refreshes (LessonVocalSp -> LessonVisualNormal -> AuditionMid1)!
                local ps1 = {
                    stamina = 15, maxStamina = 30, producePoint = 80,
                    vocal = 200, dance = 200, visual = 200,
                    vocalGrowthRatePermil = 200, danceGrowthRatePermil = 100, visualGrowthRatePermil = 0,
                    pendingStepNumber = 1
                }
                local opts1 = {
                    pendingStepNumber = 1,
                    refreshAvailable = true,
                    selectableStepTypes = { "LessonVocalSp", "LessonDanceNormal", "Refresh" },
                    cells = {
                        { index = 1, stepType = "LessonVocalSp", kind = "lesson", parameterType = "Vocal", selectable = true },
                        { index = 2, stepType = "LessonDanceNormal", kind = "lesson", parameterType = "Dance", selectable = true },
                    }
                }
                local sched1 = {
                    refreshRecoveryPermil = 500,
                    remainRefreshCount = 2,
                    days = {
                        { stepNumber = 1, stepTypes = { "LessonVocalSp|lesson", "LessonDanceNormal|lesson", "Refresh|refresh" } },
                        { stepNumber = 2, stepTypes = { "LessonVisualNormal|lesson", "Refresh|refresh" } },
                        { stepNumber = 3, stepTypes = { "AuditionMid1|exam" } },
                    }
                }
                local dp1 = planner.plan_dp(ps1, opts1, sched1, cfg)

                -- Case 2: Low stamina (4/30) with EventActivity (外出 +40% = +12 HP) today ->
                -- DP picks EventActivity (+12 -> 16) -> SP (-8 -> 8) -> EventSchool (-5 -> 3) -> Exam (+15 -> 18) with ZERO refreshes!
                local ps2 = {
                    stamina = 4, maxStamina = 30, producePoint = 60,
                    vocal = 200, dance = 200, visual = 200,
                    pendingStepNumber = 5
                }
                local opts2 = {
                    pendingStepNumber = 5,
                    refreshAvailable = true,
                    selectableStepTypes = { "LessonVocalNormal", "EventActivity", "Refresh" },
                    cells = {
                        { index = 1, stepType = "LessonVocalNormal", kind = "lesson", parameterType = "Vocal", selectable = true },
                        { index = 2, stepType = "EventActivity", kind = "outing", parameterType = "", selectable = true },
                    }
                }
                local sched2 = {
                    remainRefreshCount = 2,
                    days = {
                        { stepNumber = 5, stepTypes = { "LessonVocalNormal|lesson", "EventActivity|outing", "Refresh|refresh" } },
                        { stepNumber = 6, stepTypes = { "LessonVocalSp|lesson", "Refresh|refresh" } },
                        { stepNumber = 7, stepTypes = { "EventSchool|event" } },
                        { stepNumber = 8, stepTypes = { "AuditionMid1|exam" } },
                    }
                }
                local dp2 = planner.plan_dp(ps2, opts2, sched2, cfg)
                -- Case 2b: Dry stamina (2/30) with 3 consecutive lesson-only days -> DP DOES take 1 Refresh on Day 0!
                local ps2b = { stamina = 2, maxStamina = 30, producePoint = 40, vocal = 200, dance = 200, visual = 200, pendingStepNumber = 1 }
                local opts2b = {
                    pendingStepNumber = 1,
                    refreshAvailable = true,
                    selectableStepTypes = { "LessonVocalNormal", "Refresh" },
                    cells = { { index = 1, stepType = "LessonVocalNormal", kind = "lesson", parameterType = "Vocal", selectable = true } }
                }
                local sched2b = {
                    refreshRecoveryPermil = 500,
                    remainRefreshCount = 2,
                    days = {
                        { stepNumber = 1, stepTypes = { "LessonVocalNormal|lesson", "Refresh|refresh" } },
                        { stepNumber = 2, stepTypes = { "LessonDanceNormal|lesson", "Refresh|refresh" } },
                        { stepNumber = 3, stepTypes = { "LessonVisualNormal|lesson", "Refresh|refresh" } },
                        { stepNumber = 4, stepTypes = { "AuditionMid1|exam" } },
                    }
                }
                local dp2b = planner.plan_dp(ps2b, opts2b, sched2b, cfg)
                local ps3 = {
                    stamina = 24, maxStamina = 30, producePoint = 50,
                    vocal = 1500, dance = 900, visual = 900,
                    vocalLimit = 1500, danceLimit = 1500, visualLimit = 1500,
                    vocalGrowthRatePermil = 200, danceGrowthRatePermil = 100, visualGrowthRatePermil = 100,
                    pendingStepNumber = 10
                }
                local opts3 = {
                    pendingStepNumber = 10,
                    refreshAvailable = true,
                    selectableStepTypes = { "LessonVocalNormal", "LessonDanceNormal", "Refresh" },
                    cells = {
                        { index = 1, stepType = "LessonVocalNormal", kind = "lesson", parameterType = "Vocal", selectable = true },
                        { index = 2, stepType = "LessonDanceNormal", kind = "lesson", parameterType = "Dance", selectable = true },
                    }
                }
                local dp3 = planner.plan_dp(ps3, opts3, { days = {} }, cfg)

                -- Case 4: Multi-discard DrinkMax (discard 2 of 5 -> discards N and R, keeps SSR and both SRs).
                local multiItems = {
                    { slot = 0, rarity = "Sr",  id = "d_sr1",  name = "SR1",  description = "カードを引く" },
                    { slot = 1, rarity = "N",   id = "d_n1",   name = "N1",   description = "スコア" },
                    { slot = 2, rarity = "Ssr", id = "d_ssr1", name = "SSR1", description = "スキルカード使用数追加" },
                    { slot = 3, rarity = "R",   id = "d_r1",   name = "R1",   description = "体力回復" },
                    { slot = 4, rarity = "Sr",  id = "d_sr2",  name = "SR2",  description = "好調" },
                }
                local multiSlots = handlers.pick_drinks_to_discard(multiItems, 2, cfg, ps1)

                -- Case 5: Reward drink upgrade when drinkLimitWarning=true:
                -- Offered SSR drink vs held N drink gets upgrade bonus and beats an N drink offer.
                local psFull = {
                    stamina = 20, maxStamina = 30, isDrinkMax = true,
                    drinks = {
                        { index = 0, id = "d_sr", rarity = "Sr", name = "SR" },
                        { index = 1, id = "d_n",  rarity = "N",  name = "N" },
                        { index = 2, id = "d_r",  rarity = "R",  name = "R" },
                    }
                }
                local ssrRewardScore = handlers.score_reward({ resourceType = "ProduceDrink", drinkRarity = "Ssr", name = "SSR Drink" }, cfg, true, psFull)
                local nRewardScore = handlers.score_reward({ resourceType = "ProduceDrink", drinkRarity = "N", name = "N Drink" }, cfg, true, psFull)

                -- Case 6: Live handle_drink_max calls produce_drink_max_discard with slot 2 (N drink).
                local okDm, dmMsg = handlers.handle_drink_max(cfg, psFull)

                -- Case 7: Interval step is NOT treated as Refresh (legal even at full stamina and remainRefreshCount == 0).
                local psInt = {
                    stamina = 30, maxStamina = 30, producePoint = 80,
                    vocal = 200, dance = 200, visual = 200,
                    pendingStepNumber = 12
                }
                local optsInt = {
                    pendingStepNumber = 12,
                    refreshAvailable = false,
                    selectableStepTypes = { "Interval" },
                    cells = {
                        { index = 1, stepType = "Interval", kind = "", parameterType = "Unknown", selectable = true },
                    }
                }
                local schedInt = {
                    refreshRecoveryPermil = 500,
                    beforeAuditionRefreshRecoveryPermil = 500,
                    remainRefreshCount = 0,
                    refreshLimitReached = true,
                    days = {
                        { stepNumber = 12, stepTypes = { "Interval|interval" } },
                        { stepNumber = 13, stepTypes = { "LessonVocalSp|lesson" } },
                        { stepNumber = 14, stepTypes = { "AuditionMid1|exam" } },
                    }
                }
                local dpInt = planner.plan_dp(psInt, optsInt, schedInt, cfg)

                -- Case 8: Mandatory Exam Day 0 returns full metadata and plan[1].startStamina/endStamina,
                -- with beforeAuditionRefreshRecoveryPermil=700 driving preExamAutoRecovery (30 * 0.7 = 21).
                local psExam = {
                    stamina = 5, maxStamina = 30, producePoint = 100,
                    vocal = 300, dance = 300, visual = 300,
                    pendingStepNumber = 10
                }
                local optsExam = {
                    pendingStepNumber = 10,
                    refreshAvailable = false,
                    selectableStepTypes = { "AuditionMid1" },
                    cells = {
                        { index = 1, stepType = "AuditionMid1", kind = "exam", parameterType = "Unknown", selectable = true },
                    }
                }
                local schedExam = {
                    refreshRecoveryPermil = 500,
                    beforeAuditionRefreshRecoveryPermil = 700,
                    remainRefreshCount = 1,
                    refreshLimitReached = false,
                    days = {
                        { stepNumber = 10, stepTypes = { "AuditionMid1|exam" } },
                    }
                }
                local dpExam = planner.plan_dp(psExam, optsExam, schedExam, cfg)

                -- Case 9: beforeAuditionRefreshRecoveryPermil=700 drives preExamAutoRecovery (+21),
                -- while refreshRecoveryPermil=500 drives manual Refresh (+15) even on the day before an exam.
                local psPre = {
                    stamina = 1, maxStamina = 30, producePoint = 40,
                    vocal = 200, dance = 200, visual = 200,
                    pendingStepNumber = 1
                }
                local optsPre = {
                    pendingStepNumber = 1,
                    refreshAvailable = true,
                    selectableStepTypes = { "LessonVocalNormal", "Refresh" },
                    cells = {
                        { index = 1, stepType = "LessonVocalNormal", kind = "lesson", parameterType = "Vocal", selectable = true },
                    }
                }
                local schedPre = {
                    refreshRecoveryPermil = 500,
                    beforeAuditionRefreshRecoveryPermil = 700,
                    remainRefreshCount = 2,
                    refreshLimitReached = false,
                    days = {
                        { stepNumber = 1, stepTypes = { "LessonVocalNormal|lesson", "Refresh|refresh" } },
                        { stepNumber = 2, stepTypes = { "AuditionMid1|exam" } },
                    }
                }
                local dpPre = planner.plan_dp(psPre, optsPre, schedPre, cfg)
                local preRefreshDelta = nil
                for _, cand in ipairs(dpPre.candidates or {}) do
                    if cand.stepType == "Refresh" then
                        preRefreshDelta = cand.deltaStamina
                    end
                end

                -- Case 10: handlers.handle_event does NOT give recovery bonus to stamina-costing text like "体力-5" (staminaCost=5).
                local psLow = { stamina = 10, maxStamina = 30, producePoint = 50 }
                local evCost = {
                    active = true,
                    choicesReady = true,
                    choices = {
                        { index = 1, active = true, valid = true, ready = true, text = "体力-5 少し頑張る", staminaCost = 5, statGain = 0 },
                        { index = 2, active = true, valid = true, ready = true, text = "静かに過ごす", staminaCost = 0, statGain = 0 },
                    }
                }
                local okEv, evMsg = handlers.handle_event(evCost, psLow)

                -- Case 11: Master exam target priority (shro produce-006: Vo=1827, Da=1360, Vi=1062).
                -- Even though Visual is currently lowest (900), DP must prioritize Vocal (1000 vs 1827) over Visual!
                local psTgt = {
                    stamina = 28, maxStamina = 30, producePoint = 80,
                    vocal = 1000, dance = 950, visual = 900,
                    vocalGrowthRatePermil = 272, danceGrowthRatePermil = 344, visualGrowthRatePermil = 170,
                    vocalLimit = 3000, danceLimit = 3000, visualLimit = 3000,
                    pendingStepNumber = 14
                }
                local optsTgt = {
                    pendingStepNumber = 14,
                    refreshAvailable = true,
                    selectableStepTypes = { "LegendLessonVocalNormal", "LegendLessonDanceNormal", "LegendLessonVisualNormal", "Refresh" },
                    cells = {
                        { index = 1, stepType = "LegendLessonVocalNormal", kind = "lesson", parameterType = "Vocal", selectable = true },
                        { index = 2, stepType = "LegendLessonDanceNormal", kind = "lesson", parameterType = "Dance", selectable = true },
                        { index = 3, stepType = "LegendLessonVisualNormal", kind = "lesson", parameterType = "Visual", selectable = true },
                    }
                }
                local schedTgt = {
                    refreshRecoveryPermil = 700,
                    beforeAuditionRefreshRecoveryPermil = 700,
                    remainRefreshCount = 2,
                    nextExamTarget = { stepType = "AuditionFinal", vocal = 1827, dance = 1360, visual = 1062, baseScore = 173950 },
                    finalExamTarget = { stepType = "AuditionFinal", vocal = 1827, dance = 1360, visual = 1062, baseScore = 173950 },
                    days = {
                        { stepNumber = 14, stepTypes = { "LegendLessonVocalNormal|lesson", "LegendLessonDanceNormal|lesson", "LegendLessonVisualNormal|lesson" } },
                        { stepNumber = 15, stepTypes = { "LegendLessonVocalNormal|lesson", "LegendLessonDanceNormal|lesson", "LegendLessonVisualNormal|lesson" } },
                        { stepNumber = 16, stepTypes = { "AuditionFinal|exam" } },
                    }
                }
                local dpTgt = planner.plan_dp(psTgt, optsTgt, schedTgt, cfg)
                local step, _, trace = planner.choose_step(psTgt, optsTgt, schedTgt, cfg)
                pilot.act.produce_step_choose({step=step, planning=trace})

                -- Case 12: Fully capped primary must pivot to the higher-yield secondary.
                local psCap = {
                    stamina = 28, maxStamina = 30, producePoint = 80,
                    vocal = 3000, dance = 1200, visual = 1100,
                    vocalGrowthRatePermil = 272, danceGrowthRatePermil = 344, visualGrowthRatePermil = 170,
                    vocalLimit = 3000, danceLimit = 3000, visualLimit = 3000,
                    pendingStepNumber = 14
                }
                local dpCap = planner.plan_dp(psCap, optsTgt, schedTgt, cfg)

                return {
                    dp1_step = dp1.stepType,
                    dp1_next = dp1.plan[2] and dp1.plan[2].stepType or "",
                    dp1_refreshes = dp1.plannedRefreshes,
                    dp1_exam_hp = dp1.plan[3] and dp1.plan[3].endStamina or 0,
                    dp2_step = dp2.stepType,
                    dp2_refreshes = dp2.plannedRefreshes,
                    dp2b_step = dp2b.stepType,
                    dp2b_refreshes = dp2b.plannedRefreshes,
                    dp3_step = dp3.stepType,
                    multiSlots = multiSlots,
                    ssrRewardScore = ssrRewardScore,
                    nRewardScore = nRewardScore,
                    okDm = okDm,
                    dmMsg = dmMsg,
                    dpInt_step = dpInt.stepType,
                    dpInt_kind = dpInt.plan[1] and dpInt.plan[1].kind or "",
                    dpInt_refreshes = dpInt.plannedRefreshes,
                    dpExam_max = dpExam.maxStamina,
                    dpExam_cur = dpExam.currentStamina,
                    dpExam_autoRec = dpExam.preExamAutoRecovery,
                    dpExam_start = dpExam.plan[1] and dpExam.plan[1].startStamina or -1,
                    dpExam_end = dpExam.plan[1] and dpExam.plan[1].endStamina or -1,
                    dpPre_autoRec = dpPre.preExamAutoRecovery,
                    dpPre_refreshDelta = preRefreshDelta,
                    okEv = okEv,
                    evMsg = evMsg,
                    dpTgt_step = dpTgt.stepType,
                    dpTgt_proj_vo = dpTgt.projectedStats and dpTgt.projectedStats.vocal or 0,
                    dpCap_step = dpCap.stepType,
                    dpCap_proj_da = dpCap.projectedStats and dpCap.projectedStats.dance or 0,
                }
                "#,
                false,
            )
            .await
            .unwrap();

        assert_eq!(out.result["dp1_step"], "LessonVocalSp");
        assert_eq!(out.result["dp1_next"], "LessonVisualNormal");
        assert_eq!(out.result["dp1_refreshes"], 0);
        assert_eq!(out.result["dp1_exam_hp"], 16);
        assert_eq!(out.result["dp2_step"], "EventActivity");
        assert_eq!(out.result["dp2_refreshes"], 0);
        assert_eq!(out.result["dp2b_step"], "Refresh");
        assert_eq!(out.result["dp2b_refreshes"], 1);
        assert_eq!(out.result["dp3_step"], "LessonDanceNormal");
        assert_eq!(out.result["multiSlots"], json!([1, 3]));
        assert!(
            out.result["ssrRewardScore"].as_f64().unwrap()
                > out.result["nRewardScore"].as_f64().unwrap() + 50.0,
            "SSR upgrade should strongly beat N drink when full: {:?}",
            out.result
        );
        assert_eq!(out.result["okDm"], true);

        assert_eq!(out.result["dpInt_step"], "Interval");
        assert_eq!(out.result["dpInt_kind"], "interval");
        assert_eq!(out.result["dpInt_refreshes"], 0);

        assert_eq!(out.result["dpExam_max"], 30);
        assert_eq!(out.result["dpExam_cur"], 5);
        assert_eq!(out.result["dpExam_autoRec"], 21);
        assert_eq!(out.result["dpExam_start"], 5);
        assert_eq!(out.result["dpExam_end"], 26);

        assert_eq!(out.result["dpPre_autoRec"], 21);
        assert_eq!(out.result["dpPre_refreshDelta"], 15);

        assert_eq!(out.result["okEv"], true);
        assert_eq!(
            out.result["dpTgt_step"], "LegendLessonVocalNormal",
            "Master target Vo=1827 must beat lowest stat Visual=900: {:?}",
            out.result
        );
        assert!(
            out.result["dpTgt_proj_vo"].as_i64().unwrap() > 1100,
            "Projected Vocal should grow across horizon: {:?}",
            out.result
        );
        assert_eq!(
            out.result["dpCap_step"], "LegendLessonDanceNormal",
            "Capped Vocal must pivot to the higher-yield Dance lesson: {:?}",
            out.result
        );
        assert!(
            out.result["dpCap_proj_da"].as_i64().unwrap() >= 1360,
            "Projected Dance should clear 1360 target: {:?}",
            out.result
        );
        let log = tmp.join("runs").join(eng.tracer().current_run_id()).join("steps.jsonl");
        let rows = fs::read_to_string(log).unwrap();
        let decision = rows.lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|row| row["method"] == "produce_step_choose")
            .unwrap();
        let plan = &decision["params"]["planning"];
        assert_eq!(plan["primary"], "Vocal");
        assert_eq!(plan["candidates"][0]["stepType"], decision["params"]["step"]);
        assert_eq!(plan["candidates"][0]["secondaryGap"], 0);
        assert!(plan["candidates"][0]["q"].is_number());
        let calls = mock.recorded_calls().await;
        let discard_call = calls
            .iter()
            .find(|(m, _)| m == "produce_drink_max_discard")
            .expect("produce_drink_max_discard must be called");
        assert_eq!(discard_call.1["index"], 2);
        assert_eq!(discard_call.1["indices"], json!([2]));
        assert_eq!(discard_call.1["keepIndices"], json!([0, 1, 3]));
        let event_call = calls
            .iter()
            .find(|(m, _)| m == "produce_event_choose")
            .expect("produce_event_choose must be called");
        assert_eq!(
            event_call.1["index"], 2,
            "stamina-costing text '体力-5' must not get a recovery bonus"
        );

        // The strategy preview uses captured data and never navigates or discards.
        let snapshot = json!({
            "produce_drink_max": drink_max_active,
            "produce_state": {
                "inProgress": true,
                "produceName": "レジェンド",
                "characterName": "葛城 リーリヤ",
                "idolCardName": "Atmosphere",
                "week": 1, "day": 1,
                "stepNumber": 0, "pendingStepNumber": 1,
                "stamina": 33, "maxStamina": 33,
                "producePoint": 250,
                "vocal": 160, "dance": 152, "visual": 199,
                "vocalLimit": 3000, "danceLimit": 3000, "visualLimit": 3000,
                "refreshRecoveryPermil": 700,
                "selectableOptions": ["EventSchool|event"],
                "drinks": [], "drinkLimit": 3, "isDrinkMax": false
            },
            "produce_options": {
                "scheduleScreenOpen": true,
                "pendingStepNumber": 1,
                "refreshAvailable": false,
                "selectableStepTypes": ["EventSchool"],
                "cells": [
                    { "index": 1, "stepType": "EventSchool", "kind": "event", "parameterType": "Unknown", "selectable": true }
                ]
            },
            "produce_schedule": {
                "inProgress": true,
                "pendingStepNumber": 1,
                "refreshRecoveryPermil": 700,
                "days": [
                    { "stepNumber": 1, "stepTypes": ["EventSchool|event"] },
                    { "stepNumber": 2, "stepTypes": ["LessonVocalNormal|lesson", "Refresh|refresh"] },
                    { "stepNumber": 3, "stepTypes": ["AuditionMid1|exam"] }
                ]
            }
        });
        let preview = runner.eval_offline("return require('produce.preview')(snapshot)", &snapshot).await.unwrap();
        assert_eq!(preview.result["live"], true);
        assert_eq!(preview.result["dp"]["currentStamina"], 33);
        assert_eq!(preview.result["dp"]["maxStamina"], 33);
        assert_eq!(preview.result["overflow"]["discardSlots"], json!([2]));
        assert_eq!(mock.recorded_calls().await, calls);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn planner_overhaul_fixes_equal_weight_sp_gap_inversion_and_dynamic_customize_shop() {
        let lua = Lua::new();
        configure_package_path(
            &lua,
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
        )
        .unwrap();
        lua.load(r#"
            local planner = require("produce.planner")
            local cfg = require("produce.config").resolve({}, nil, {})

            -- 1. Equal-weight produce-007: zero primary bias -> secondary SP lesson beats primary Normal!
            local ps007 = {
                produceId = "produce-007", stamina = 30, maxStamina = 34, producePoint = 120,
                vocal = 500, dance = 500, visual = 600,
                vocalGrowthRatePermil = 100, danceGrowthRatePermil = 100, visualGrowthRatePermil = 250,
                vocalLimit = 3000, danceLimit = 3000, visualLimit = 3000,
                pendingStepNumber = 4,
            }
            local target007 = { stepType = "AuditionFinal", vocal = 1000, dance = 1000, visual = 1000 }
            local opts007 = { selectableStepTypes = { "LessonVisualNormal", "LessonDanceSp" } }
            local sched007 = {
                finalExamTarget = target007,
                days = {
                    { stepNumber = 4, lessonRewards = {
                        LessonVisualNormal = { visual = 120, staminaCost = 6 },
                        LessonDanceSp = { dance = 210, staminaCost = 8 },
                    } },
                    { stepNumber = 5, stepTypes = { "AuditionFinal" } },
                },
            }
            local dp007 = planner.plan_dp(ps007, opts007, sched007, cfg)
            assert(dp007.stepType == "LessonDanceSp", "produce-007 must take higher-yield SP lesson, got " .. tostring(dp007.stepType))

            -- 2. Strict all-3-attribute baseline priority when the exam is in view:
            --    a 21-pt Dance shortfall below parameterBaseLine=950 must beat a +450 Visual SP lesson,
            --    and once all 3 pass, Visual SP wins.
            local target006 = {
                stepType = "AuditionFinal", vocal = 1062, dance = 1360, visual = 1827,
                parameterBaseLine = 950, baseScore = 173950,
                rivals = { { min = 146133, max = 201803 }, { min = 97422, max = 129896 } },
                scoreCurve = {
                    { parameter = 0, vocal = 64, dance = 482, visual = 964 },
                    { parameter = 1062, vocal = 6436, dance = 6854, visual = 7336 },
                    { parameter = 1360, vocal = 7640, dance = 8642, visual = 9124 },
                    { parameter = 1827, vocal = 9527, dance = 10529, visual = 11926 },
                    { parameter = 10000, vocal = 42549, dance = 43551, visual = 44949 },
                },
            }
            local psGap = {
                produceId = "produce-006", stamina = 30, maxStamina = 34, producePoint = 100,
                vocal = 950, dance = 929, visual = 1900, -- 21-pt dance gap
                vocalLimit = 3000, danceLimit = 3000, visualLimit = 3000,
                pendingStepNumber = 14,
            }
            local optsGap = { selectableStepTypes = { "LegendLessonVisualSp", "LegendLessonDanceNormal" } }
            local schedGap = {
                nextExamTarget = target006, finalExamTarget = target006,
                days = {
                    { stepNumber = 14, lessonRewards = {
                        LegendLessonVisualSp = { visual = 450, staminaCost = 8 },
                        LegendLessonDanceNormal = { dance = 150, staminaCost = 6 },
                    } },
                    { stepNumber = 15, stepTypes = { "AuditionFinal" } },
                },
            }
            local dpGap = planner.plan_dp(psGap, optsGap, schedGap, cfg)
            assert(dpGap.stepType == "LegendLessonDanceNormal", "21-pt gap must prioritize passing baseline=950, got " .. tostring(dpGap.stepType))
            psGap.dance = 950
            local dpCleared = planner.plan_dp(psGap, optsGap, schedGap, cfg)
            assert(dpCleared.stepType == "LegendLessonVisualSp", "once all 3 pass baseline=950, SP lesson must win, got " .. tostring(dpCleared.stepType))

            -- Primary attribute itself below parameterBaseLine=950 must also be prioritized over a stronger secondary SP lesson.
            local psPrimaryGap = {
                produceId = "produce-006", stamina = 30, maxStamina = 34, producePoint = 100,
                vocal = 950, dance = 950, visual = 920, -- primary Visual is 30 pts below baseline
                vocalLimit = 3000, danceLimit = 3000, visualLimit = 3000,
                pendingStepNumber = 14,
            }
            local optsPrimaryGap = { selectableStepTypes = { "LegendLessonDanceSp", "LegendLessonVisualNormal" } }
            local schedPrimaryGap = {
                nextExamTarget = target006, finalExamTarget = target006,
                days = {
                    { stepNumber = 14, lessonRewards = {
                        LegendLessonDanceSp = { dance = 450, staminaCost = 8 },
                        LegendLessonVisualNormal = { visual = 150, staminaCost = 6 },
                    } },
                    { stepNumber = 15, stepTypes = { "AuditionFinal" } },
                },
            }
            local dpPrimaryGap = planner.plan_dp(psPrimaryGap, optsPrimaryGap, schedPrimaryGap, cfg)
            assert(dpPrimaryGap.stepType == "LegendLessonVisualNormal", "primary attribute below baseline=950 must be prioritized, got " .. tostring(dpPrimaryGap.stepType))

            -- 3. Dynamic Customize vs Shop: Customize beats Shop on Legend/HIF when PP >= customizeMinPP & deck uncustomized.
            local psCust = {
                produceId = "produce-007", stamina = 28, maxStamina = 34, producePoint = 220,
                vocal = 1000, dance = 1200, visual = 1000,
                pendingStepNumber = 12,
                deckContext = {
                    cards = {
                        { number = 1, id = "p_card-ssr-1", upgradeCount = 1, customizeCount = 0, originType = "StepReward" },
                        { number = 2, id = "p_card-sr-1", upgradeCount = 1, customizeCount = 0, originType = "StepReward" },
                        { number = 3, id = "p_card-sr-2", upgradeCount = 0, customizeCount = 0, originType = "StepReward" },
                    },
                },
            }
            local optsCS = { selectableStepTypes = { "Shop", "Customize" } }
            local schedCS = { totalSteps = 18, days = {
                { stepNumber = 12, stepTypes = { "Shop|shop", "Customize|customize" } },
                { stepNumber = 13, stepTypes = { "AuditionFinal|exam" } },
            } }
            local dpCust = planner.plan_dp(psCust, optsCS, schedCS, cfg)
            assert(dpCust.stepType == "Customize", "Uncustomized deck with 220 PP should pick Customize over Shop, got " .. tostring(dpCust.stepType))

            -- Once deck already has 4 customized cards and exam is tomorrow with 360 PP, Shop wins!
            psCust.producePoint = 360
            psCust.deckContext.cards = {
                { number = 1, id = "p_card-1", customizeCount = 1, originType = "StepReward" },
                { number = 2, id = "p_card-2", customizeCount = 2, originType = "StepReward" },
                { number = 3, id = "p_card-3", customizeCount = 1, originType = "StepReward" },
                { number = 4, id = "p_card-4", customizeCount = 1, originType = "StepReward" },
                { number = 5, id = "p_card-5", customizeCount = 0, originType = "StepReward" },
            }
            local dpShopAfter = planner.plan_dp(psCust, optsCS, schedCS, cfg)
            assert(dpShopAfter.stepType == "Shop", "Well-customized deck with 360 PP before exam should pick Shop, got " .. tostring(dpShopAfter.stepType))

            -- 4. High excess PP (574 PP): Shop decisively beats EventActivity!
            local psRich = {
                produceId = "produce-003", stamina = 26, maxStamina = 34, producePoint = 574,
                vocal = 900, dance = 1400, visual = 800,
                pendingStepNumber = 16,
            }
            local optsRich = { selectableStepTypes = { "Shop", "EventActivity" } }
            local schedRich = { totalSteps = 18, days = {
                { stepNumber = 16, stepTypes = { "Shop|shop", "EventActivity|outing" },
                  eventRewards = { EventActivity = { vocal = 50, dance = 50, visual = 50, staminaRecoverFlat = 8 } } },
                { stepNumber = 17, stepTypes = { "AuditionFinal|exam" } },
            } }
            local dpRich = planner.plan_dp(psRich, optsRich, schedRich, cfg)
            assert(dpRich.stepType == "Shop", "Holding 574 PP must pick Shop over EventActivity, got " .. tostring(dpRich.stepType))

            -- 5. produce-007 Step 1 opening deck (b51916 replay, no canCustomize field):
            --    1 IdolCard + 2 upgraded Produce starters (+1) + 5 base Produce starters (+0).
            --    Customize must get imm=0 and never beat Shop (at 290 PP) or FanPresent (at 100 PP).
            local openingDeck = {
                { number = 1, id = "p_card-02-ido-3_081", originType = "IdolCard", upgradeCount = 1, customizeCount = 0 },
                { number = 2, id = "p_card-02-men-0_035", originType = "Produce",  upgradeCount = 0, customizeCount = 0 },
                { number = 3, id = "p_card-02-act-0_032", originType = "Produce",  upgradeCount = 0, customizeCount = 0 },
                { number = 4, id = "p_card-02-act-0_032", originType = "Produce",  upgradeCount = 0, customizeCount = 0 },
                { number = 5, id = "p_card-02-men-0_034", originType = "Produce",  upgradeCount = 1, customizeCount = 0 },
                { number = 6, id = "p_card-02-men-0_034", originType = "Produce",  upgradeCount = 1, customizeCount = 0 },
                { number = 7, id = "p_card-02-men-0_034", originType = "Produce",  upgradeCount = 0, customizeCount = 0 },
                { number = 8, id = "p_card-02-men-0_036", originType = "Produce",  upgradeCount = 0, customizeCount = 0 },
            }
            local psOpen = {
                produceId = "produce-007", stamina = 44, maxStamina = 44, producePoint = 290,
                vocal = 227, dance = 324, visual = 319,
                pendingStepNumber = 1,
                deckContext = { cards = openingDeck },
            }
            local optsOpen = { selectableStepTypes = { "FanPresent", "Shop", "Customize" } }
            local schedOpen = { totalSteps = 18, days = {
                { stepNumber = 1, stepTypes = { "FanPresent|outing", "Shop|shop", "Customize|customize" } },
                { stepNumber = 2, stepTypes = { "AuditionMid1|exam" } },
            } }
            local dpOpen290 = planner.plan_dp(psOpen, optsOpen, schedOpen, cfg)
            assert(dpOpen290.stepType == "Shop", "produce-007 opening at 290 PP must pick Shop over empty Customize, got " .. tostring(dpOpen290.stepType))
            for _, c in ipairs(dpOpen290.candidates) do
                if c.stepType == "Customize" then
                    assert(c.imm == 0, "empty opening Customize must have imm == 0, got " .. tostring(c.imm))
                end
            end

            psOpen.producePoint = 100
            local dpOpen100 = planner.plan_dp(psOpen, optsOpen, schedOpen, cfg)
            assert(dpOpen100.stepType == "FanPresent", "produce-007 opening at 100 PP must pick FanPresent over empty Customize, got " .. tostring(dpOpen100.stepType))

            -- 6. Explicit bridge canCustomize=false overrides fallback heuristic on StepReward cards.
            psCust.producePoint = 220
            psCust.deckContext.cards = {
                { number = 1, id = "p_card-ssr-1", upgradeCount = 0, customizeCount = 0, originType = "StepReward", canCustomize = false },
                { number = 2, id = "p_card-sr-1",  upgradeCount = 0, customizeCount = 0, originType = "StepReward", canCustomize = false },
            }
            local dpLocked = planner.plan_dp(psCust, optsCS, schedCS, cfg)
            assert(dpLocked.stepType == "Shop", "canCustomize=false on all cards must pick Shop, got " .. tostring(dpLocked.stepType))
            for _, c in ipairs(dpLocked.candidates) do
                if c.stepType == "Customize" then
                    assert(c.imm == 0, "canCustomize=false Customize must have imm == 0, got " .. tostring(c.imm))
                end
            end

            -- 7. Explicit bridge canCustomize=true on mid-run StepReward cards still lets Customize beat Shop.
            psCust.deckContext.cards = {
                { number = 1, id = "p_card-ssr-1", upgradeCount = 1, customizeCount = 0, originType = "StepReward", canCustomize = true },
                { number = 2, id = "p_card-sr-1",  upgradeCount = 1, customizeCount = 0, originType = "StepReward", canCustomize = true },
                { number = 3, id = "p_card-sr-2",  upgradeCount = 0, customizeCount = 0, originType = "StepReward", canCustomize = false },
            }
            local dpEligible = planner.plan_dp(psCust, optsCS, schedCS, cfg)
            assert(dpEligible.stepType == "Customize", "canCustomize=true mid-run deck at 220 PP must pick Customize, got " .. tostring(dpEligible.stepType))
        "#)
        .exec()
        .unwrap();
    }

    #[test]
    fn runtime_stamina_defaults_override_config_and_leave_schema() {
        let lua = Lua::new();
        configure_package_path(
            &lua,
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
        )
        .unwrap();
        lua.load(r#"
            local config = require("produce.config")
            local planner = require("produce.planner")
            local removed = {
                lessonStaminaCost = true,
                spLessonStaminaCost = true,
                selfLessonStaminaCost = true,
                eventSchoolStaminaCost = true,
                outingRecoveryPermil = true,
                preExamAutoRecoveryPermil = true,
            }
            for _, field in ipairs(config.schema) do
                assert(not removed[field.key], "runtime-derived field must not be in schema: " .. tostring(field.key))
            end
            for key in pairs(removed) do
                assert(type(config.defaults[key]) == "number", "fallback default missing: " .. key)
            end

            local cfg = config.resolve({}, nil, {})
            local ps = {
                produceId = "produce-007", stamina = 10, maxStamina = 40, producePoint = 80,
                pendingStepNumber = 1, vocal = 300, dance = 300, visual = 300,
            }
            local sched = {
                outingRecoveryPermil = 600,
                outingFreeRecoveryPermil = 600,
                eventSchoolStaminaCost = 8,
                beforeAuditionRefreshRecoveryPermil = 700,
                days = {
                    { stepNumber = 1, stepTypes = { "EventActivity|outing", "EventSchool|event" } },
                    { stepNumber = 2, stepTypes = { "AuditionMid1|exam" } },
                },
            }
            local opts = { selectableStepTypes = { "EventActivity", "EventSchool" } }
            local dp = planner.plan_dp(ps, opts, sched, cfg)
            assert(dp.outingRecoveryPermil == 600, "expected runtime outingRecoveryPermil=600, got " .. tostring(dp.outingRecoveryPermil))
            assert(dp.eventSchoolStaminaCost == 8, "expected runtime eventSchoolStaminaCost=8, got " .. tostring(dp.eventSchoolStaminaCost))
            assert(dp.preExamAutoRecoveryPermil == 700, "expected runtime preExamAutoRecoveryPermil=700, got " .. tostring(dp.preExamAutoRecoveryPermil))
            assert(dp.preExamAutoRecovery == 28, "expected preExamAutoRecovery=28 (40*70%), got " .. tostring(dp.preExamAutoRecovery))
            for _, c in ipairs(dp.candidates) do
                if c.stepType == "EventActivity" then
                    assert(c.deltaStamina == 24, "expected outing +24 HP (40*60%), got " .. tostring(c.deltaStamina))
                elseif c.stepType == "EventSchool" then
                    assert(c.deltaStamina == -8, "expected school -8 HP from runtime cost, got " .. tostring(c.deltaStamina))
                end
            end
        "#)
        .exec()
        .unwrap();
    }

    #[test]
    fn drink_scoring_duplicate_decay_and_trouble_filter() {
        let lua = Lua::new();
        configure_package_path(
            &lua,
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
        )
        .unwrap();
        lua.load(r#"
            package.loaded.pilot = {}
            local handlers = require("produce.handlers")
            local exam_loop = require("produce.exam_loop")
            local cfg = require("produce.config").resolve({}, nil, {})
            local psHealthy = { stamina = 28, maxStamina = 34 }
            local psLow = { stamina = 10, maxStamina = 34 }

            -- 1. Mechanical SR drinks beat weak stat-only SSR drinks (zero hardcoded IDs!).
            local scoreMultSr = { id = "d_boost", rarity = "Sr", planType = "Common", description = "スコア上昇量増加+50%" }
            local drawSr = { id = "d_draw", rarity = "Sr", planType = "Logic", description = "スキルカードを2枚引く" }
            local costZeroSr = { id = "d_cost0", rarity = "Sr", planType = "Common", description = "消費体力0" }
            local weakSsr = { id = "d_weak_ssr", rarity = "Ssr", planType = "Common", description = "パラメータ+12" }
            assert(handlers.score_drink(scoreMultSr, cfg, psHealthy) > handlers.score_drink(weakSsr, cfg, psHealthy))
            assert(handlers.score_drink(drawSr, cfg, psHealthy) > handlers.score_drink(weakSsr, cfg, psHealthy))
            assert(handlers.score_drink(costZeroSr, cfg, psHealthy) > handlers.score_drink(weakSsr, cfg, psHealthy))

            -- 2. Low-HP stamina drink value rises sharply when HP < 45%.
            local healSr = { id = "d_heal", rarity = "Sr", planType = "Common", description = "体力回復+50%" }
            assert(handlers.score_drink(healSr, cfg, psLow) > handlers.score_drink(healSr, cfg, psHealthy) + 50)

            -- 3. Strong duplicate decay: 4x weak SSR + 1x SR ScoreMult -> discards duplicate SSRs, keeps SR ScoreMult!
            local rack = {
                { slot = 0, id = "d_dup_ssr", rarity = "Ssr", description = "好調+2" },
                { slot = 1, id = "d_dup_ssr", rarity = "Ssr", description = "好調+2" },
                { slot = 2, id = "d_dup_ssr", rarity = "Ssr", description = "好調+2" },
                { slot = 3, id = "d_dup_ssr", rarity = "Ssr", description = "好調+2" },
                { slot = 4, id = "d_boost",   rarity = "Sr",  description = "スコア上昇量増加+50%" },
            }
            local discardSlots = handlers.pick_drinks_to_discard(rack, 2, cfg, psHealthy)
            assert(#discardSlots == 2)
            assert(discardSlots[1] == 3 and discardSlots[2] == 2,
                "must discard 4th and 3rd duplicate SSRs, got " .. tostring(discardSlots[1]) .. "," .. tostring(discardSlots[2]))

            -- 4. "トラブルカード以外" does NOT trigger the -60 trouble penalty on Card-Change events!
            local chosenIdx
            pilot = {
                read = { produce_event = function() return { active = false } end },
                act = { produce_event_choose = function(p) chosenIdx = p.index; return { message = "execution requested" } end },
                log = function() end, sleep = function() end, wait = { loading_done = function() end },
            }
            local evChange = {
                choices = {
                    { index = 1, active = true, valid = true, ready = true, text = "チェンジ",
                      description = "トラブルカード以外のスキルカードを選択してチェンジ", hasReward = true },
                    { index = 2, active = true, valid = true, ready = true, text = "何もしない",
                      description = "少し休む", hasReward = false },
                },
            }
            assert(handlers.handle_event(evChange, psHealthy, cfg))
            assert(chosenIdx == 1, "Card-Change with 'トラブルカード以外' must not be penalized, got #" .. tostring(chosenIdx))

            -- Real trouble card choice STILL gets penalized -60!
            local evRealTrouble = {
                choices = {
                    { index = 1, active = true, valid = true, ready = true, text = "無理をする",
                      description = "トラブルカード「眠気」を1枚獲得", hasReward = true },
                    { index = 2, active = true, valid = true, ready = true, text = "安全策",
                      description = "少し休む", hasReward = false },
                },
            }
            assert(handlers.handle_event(evRealTrouble, psHealthy, cfg))
            assert(chosenIdx == 2, "Real trouble description must still be penalized, got #" .. tostring(chosenIdx))

            -- 5. H.I.F Main (produce-008) follows midtermUseDrinks directly without R1 drink conservation
            local cfgDrinksOn = require("produce.config").resolve({ midtermUseDrinks = true }, nil, {})
            local cfgDrinksOff = require("produce.config").resolve({ midtermUseDrinks = false }, nil, {})
            assert(cfgDrinksOn.hifRound1ConserveDrinks == nil)
            local r1High = {
                produceId = "produce-008", stepType = "AuditionMid1",
                vocalBonusPermil = 5000, score = 720000, currentTurn = 6, limitTurn = 12,
                drinks = { { id = "d1", canUse = true }, { id = "d2", canUse = true }, { id = "d3", canUse = true } },
            }
            local o1 = exam_loop.build_solve_opts(r1High, cfgDrinksOn, {})
            assert(o1.useDrinks == true, "HIF R1 follows midtermUseDrinks=true")

            local r1TwoLeft = {
                produceId = "produce-008", stepType = "AuditionMid1",
                vocalBonusPermil = 5000, score = 350000, currentTurn = 5, limitTurn = 12,
                drinks = { { id = "d1", canUse = true }, { id = "d2", canUse = true } },
            }
            local o2 = exam_loop.build_solve_opts(r1TwoLeft, cfgDrinksOn, {})
            assert(o2.useDrinks == true, "HIF R1 follows midtermUseDrinks=true regardless of drink count")

            local o3 = exam_loop.build_solve_opts(r1TwoLeft, cfgDrinksOff, {})
            assert(o3.useDrinks == false, "HIF R1 follows midtermUseDrinks=false")

            local r2Final = {
                produceId = "produce-008", stepType = "AuditionFinal",
                vocalBonusPermil = 5000, score = 800000, currentTurn = 6, limitTurn = 12,
                drinks = { { id = "d1", canUse = true }, { id = "d2", canUse = true } },
            }
            local o4 = exam_loop.build_solve_opts(r2Final, cfgDrinksOff, {})
            assert(o4.useDrinks == true, "HIF R2 Final always uses drinks")

            -- Explicit args.useDrinks overrides config.
            local o5 = exam_loop.build_solve_opts(r1High, cfgDrinksOff, { useDrinks = true })
            assert(o5.useDrinks == true)
            local o6 = exam_loop.build_solve_opts(r1High, cfgDrinksOn, { useDrinks = false })
            assert(o6.useDrinks == false)
        "#)
        .exec()
        .unwrap();
    }
}
