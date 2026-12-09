use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Local, Timelike};
use mlua::{Lua, LuaSerdeExt, MultiValue, Result as LuaResult, Table, Value as LuaValue};
use pilot_core::{ExamSolveRequest, LiveExamStepOptions, PilotEngine, PilotError, PilotResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptEntry {
    pub rel_path: String,
    pub abs_path: String,
    pub category: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LuaRunOutput {
    pub script: String,
    pub logs: Vec<String>,
    pub result: Value,
}

/// Runs hot-editable Lua 5.4 scripts and ad-hoc debug snippets on top of `PilotEngine`.
/// Every execution constructs a fresh Lua VM so edited files take effect immediately
/// without recompiling Rust or restarting the game.
pub struct LuaRunner {
    engine: Arc<PilotEngine>,
    scripts_dir: PathBuf,
}

impl LuaRunner {
    pub fn new(engine: Arc<PilotEngine>, scripts_dir: impl Into<PathBuf>) -> Self {
        Self {
            engine,
            scripts_dir: scripts_dir.into(),
        }
    }

    pub fn scripts_dir(&self) -> &Path {
        &self.scripts_dir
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
        confirm_danger: bool,
    ) -> PilotResult<LuaRunOutput> {
        let path = resolve_script_path(&self.scripts_dir, rel_or_abs)?;
        let source = fs::read_to_string(&path)?;
        let label = path
            .strip_prefix(&self.scripts_dir)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        self.engine.set_running_task(Some(label.clone())).await;
        let run_res = self
            .exec_lua_chunk(&label, &source, args, confirm_danger, true)
            .await;
        self.engine.set_running_task(None).await;
        run_res
    }

    pub async fn eval_snippet(
        &self,
        code: &str,
        confirm_danger: bool,
    ) -> PilotResult<LuaRunOutput> {
        self.exec_lua_chunk("<snippet>", code, json!({}), confirm_danger, false)
            .await
    }

    async fn exec_lua_chunk(
        &self,
        label: &str,
        code: &str,
        args: Value,
        confirm_danger: bool,
        invoke_module_run: bool,
    ) -> PilotResult<LuaRunOutput> {
        let lua = Lua::new();
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));

        configure_package_path(&lua, &self.scripts_dir)
            .map_err(|e| PilotError::Other(format!("lua package.path: {e}")))?;

        let pilot_mod = build_pilot_module(
            &lua,
            Arc::clone(&self.engine),
            Arc::clone(&logs),
            confirm_danger,
        )
        .map_err(|e| PilotError::Other(format!("register pilot module: {e}")))?;

        // Register `require("pilot")` and also bind global `pilot` for fast snippet debugging.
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

        let chunk_val: LuaValue = lua
            .load(code)
            .set_name(label)
            .eval_async()
            .await
            .map_err(map_lua_err)?;

        let final_val = if invoke_module_run {
            if let LuaValue::Table(ref tbl) = chunk_val {
                if let Ok(run_fn) = tbl.get::<mlua::Function>("run") {
                    let ctx = lua
                        .to_value(&json!({ "args": args, "script": label }))
                        .map_err(map_lua_err)?;
                    run_fn
                        .call_async::<LuaValue>(ctx)
                        .await
                        .map_err(map_lua_err)?
                } else {
                    chunk_val
                }
            } else {
                chunk_val
            }
        } else {
            chunk_val
        };

        let result_json = serde_json::to_value(&final_val).unwrap_or(Value::Null);
        let collected_logs = logs.lock().unwrap().clone();
        Ok(LuaRunOutput {
            script: label.to_string(),
            logs: collected_logs,
            result: result_json,
        })
    }
}

fn configure_package_path(lua: &Lua, scripts_dir: &Path) -> LuaResult<()> {
    let dir = scripts_dir.to_string_lossy().replace('\\', "/");
    let pkg: Table = lua.globals().get("package")?;
    let existing: String = pkg.get("path").unwrap_or_default();
    let custom = format!("{dir}/?.lua;{dir}/?/init.lua;{existing}");
    pkg.set("path", custom)?;
    Ok(())
}

fn build_pilot_module(
    lua: &Lua,
    engine: Arc<PilotEngine>,
    logs: Arc<Mutex<Vec<String>>>,
    default_confirm: bool,
) -> LuaResult<Table> {
    let m = lua.create_table()?;

    // Logging
    {
        let logs_c = Arc::clone(&logs);
        m.set(
            "log",
            lua.create_function(move |_, args: MultiValue| {
                let msg = join_lua_args(args);
                info!(target: "lua", "{msg}");
                logs_c.lock().unwrap().push(msg);
                Ok(())
            })?,
        )?;
    }
    {
        let logs_c = Arc::clone(&logs);
        m.set(
            "warn",
            lua.create_function(move |_, args: MultiValue| {
                let msg = format!("[WARN] {}", join_lua_args(args));
                warn!(target: "lua", "{msg}");
                logs_c.lock().unwrap().push(msg);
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
                            Some(v) => serde_json::to_value(&v).unwrap_or(json!({})),
                            None => json!({}),
                        };
                        let timeout_ms = opts
                            .as_ref()
                            .and_then(|t| t.get::<u64>("timeout_ms").ok())
                            .unwrap_or(10_000);
                        let confirm = opts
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

    // pilot.time
    let time_tbl = lua.create_table()?;
    time_tbl.set(
        "now_local",
        lua.create_function(|lua, ()| {
            let now = Local::now();
            lua.to_value(&json!({
                "hour": now.hour(),
                "minute": now.minute(),
                "second": now.second(),
                "timestampMs": now.timestamp_millis(),
            }))
        })?,
    )?;
    m.set("time", time_tbl)?;

    // pilot.wait
    let wait_tbl = lua.create_table()?;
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

    // pilot.read (typed convenience wrappers)
    let read_tbl = lua.create_table()?;
    for method in [
        "account",
        "item_list",
        "daily_state",
        "shop_list",
        "exchange_list",
        "exchange_items",
        "mission_list",
        "gift_list",
        "pvp_state",
        "club_state",
        "capsule_state",
        "support_list",
        "layout",
        "find",
        "produce_state",
        "produce_schedule",
        "produce_options",
        "produce_event",
        "produce_reward",
        "produce_shop",
        "produce_outing",
        "produce_cards",
        "exam_state",
        "exam_hand",
        "exam_forecast",
        "exam_result",
    ] {
        let eng = Arc::clone(&engine);
        let mname = method.to_string();
        read_tbl.set(
            method,
            lua.create_async_function(move |lua, params: Option<LuaValue>| {
                let eng = Arc::clone(&eng);
                let mname = mname.clone();
                async move {
                    let p = match params {
                        Some(v) => serde_json::to_value(&v).unwrap_or(json!({})),
                        None => json!({}),
                    };
                    let v = eng
                        .call(&mname, p, 10_000, false, "lua")
                        .await
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&v)
                }
            })?,
        )?;
    }
    m.set("read", read_tbl)?;

    // pilot.act (guarded write convenience wrappers)
    let act_tbl = lua.create_table()?;
    for method in [
        "click_path",
        "tap_path",
        "invoke_callback",
        "tap_at",
        "sheet_confirm",
        "sheet_close",
        "loading_hide",
        "adv",
        "daily_collect_money",
        "work_select",
        "work_start",
        "gift_receive",
        "mission_receive",
        "shop_enter",
        "shop_buy_item",
        "exchange_enter",
        "exchange_buy",
        "exchange_reset",
        "pvp_enter",
        "pvp_auto_set",
        "pvp_challenge",
        "club_enter",
        "club_receive",
        "club_request",
        "club_donate",
        "capsule_enter",
        "capsule_draw",
        "support_enter",
        "support_upgrade",
        "produce_enter",
        "produce_step_choose",
        "produce_event_choose",
        "produce_reward_action",
        "produce_advance",
        "produce_shop_buy",
        "produce_shop_reroll",
        "produce_shop_exit",
        "produce_outing_choose",
        "produce_customize_choose",
        "produce_drink_max_discard",
        "exam_start",
        "exam_play",
        "exam_drink",
        "exam_end_turn",
        "exam_select_cards",
    ] {
        let eng = Arc::clone(&engine);
        let mname = method.to_string();
        act_tbl.set(
            method,
            lua.create_async_function(move |lua, params: Option<LuaValue>| {
                let eng = Arc::clone(&eng);
                let mname = mname.clone();
                async move {
                    let p = match params {
                        Some(v) => serde_json::to_value(&v).unwrap_or(json!({})),
                        None => json!({}),
                    };
                    let v = eng
                        .call(&mname, p, 12_000, default_confirm, "lua")
                        .await
                        .map_err(mlua::Error::external)?;
                    lua.to_value(&v)
                }
            })?,
        )?;
    }
    m.set("act", act_tbl)?;

    // pilot.solver (direct gakumas-engine seedlock-fast / open-gnrpa + stateful ExamSession)
    let solver_tbl = lua.create_table()?;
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
                        let opts: LiveExamStepOptions = match opts_val {
                            Some(v) => serde_json::from_value(
                                serde_json::to_value(&v).unwrap_or(json!({})),
                            )
                            .unwrap_or_default(),
                            None => LiveExamStepOptions::default(),
                        };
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
                    let opts: LiveExamStepOptions = match opts_val {
                        Some(v) => serde_json::from_value(
                            serde_json::to_value(&v).unwrap_or(json!({})),
                        )
                        .unwrap_or_default(),
                        None => LiveExamStepOptions::default(),
                    };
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

        let _ = fs::remove_dir_all(&tmp);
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
                local cfg = config.resolve({ scenario = "hajime" }, nil)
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
}
