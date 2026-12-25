use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use pilot_core::{
    BepInExTcpBackend, ControlClient, HandoffMode, LiveExamStepOptions, PilotConfig, PilotEngine,
    PilotError,
};
use pilot_lua::LuaRunner;
use pilot_protocol::{ControlRequest, ControlResponse};
use serde_json::{json, Value};

#[derive(Parser, Debug)]
#[command(
    name = "gkpilot",
    version,
    about = "gakumas-pilot 0-LLM CLI (auto-attaches to running Tauri GUI or runs headless)"
)]
struct Cli {
    /// Path to pilot.toml configuration file.
    #[arg(long, default_value = "pilot.toml", global = true)]
    config: PathBuf,

    /// Override bridge TCP address (default 127.0.0.1:18770).
    #[arg(long, global = true)]
    bridge: Option<String>,

    /// Override local GUI control address (default 127.0.0.1:18771).
    #[arg(long, global = true)]
    control: Option<String>,

    /// Force direct connection to bridge instead of attaching to running GUI.
    #[arg(long, global = true)]
    direct: bool,

    #[command(subcommand)]
    cmd: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Show connection, master pack, active task, and current game snapshot.
    Status,
    /// Read live game snapshot.
    State,
    /// Call any guarded bridge method directly.
    Call {
        method: String,
        #[arg(long, default_value = "{}")]
        params: String,
        #[arg(long)]
        confirm_danger: bool,
    },
    /// List discovered Lua scripts under scripts/.
    Scripts,
    /// List runnable tasks and their configuration schemas.
    Manifests,
    /// Inspect or modify managed script configs under config/.
    Config {
        #[command(subcommand)]
        action: ConfigSubcmd,
    },
    /// Execute a Lua 5.4 script (hot-reloaded on every run).
    Run {
        script: String,
        #[arg(long, default_value = "{}")]
        args: String,
        #[arg(long)]
        confirm_danger: bool,
    },
    /// Evaluate an inline Lua 5.4 snippet for rapid debugging.
    Eval {
        code: String,
        /// Evaluate offline with this JSON file as `snapshot`. No game connection or writes.
        #[arg(long, conflicts_with = "confirm_danger")]
        snapshot: Option<PathBuf>,
        #[arg(long)]
        confirm_danger: bool,
    },
    /// Stop the currently running GUI task.
    Stop,
    /// Resume a paused human handoff in GUI.
    Resume,
    /// Sync `.gkmp` MasterPack from in-game memory dump.
    MasterSync {
        #[arg(long)]
        force: bool,
    },
    /// Simulate, audit or optimize a saved contest with the cached pack. No game connection.
    Contest(ContestArgs),
    /// Compute the optimal multi-stage contest formation from live game inventory.
    ContestOptimize(ContestOptimizeArgs),
    /// Apply a calculated contest formation JSON to the live game and verify the saved lineup.
    ContestApply(ContestApplyArgs),
    /// Read live produce progress snapshot.
    ProduceState,
    /// Read live exam snapshot (hand, playability, drinks, turn targets, buffs).
    ExamState,
    /// Inspect stateful seedlock ExamSession metrics.
    ExamSession,
    /// Run `gakumas-engine` (`open-gnrpa` / `seedlock-fast`) on the live exam without executing the move.
    ExamSolve {
        #[arg(long, default_value = "open-gnrpa")]
        mode: String,
        #[arg(long, default_value_t = 350)]
        budget_ms: u64,
        /// Optional target score (>0 enables minimum-stamina TargetScore search).
        #[arg(long)]
        target_score: Option<i32>,
        /// Omit drinks from open-information search for drink-free planning.
        #[arg(long, default_value_t = false)]
        no_drinks: bool,
    },
    /// Export a self-contained JSON troubleshooting bundle for a run.
    ExportBundle {
        #[arg(long)]
        run_id: Option<String>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(clap::Args, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ContestArgs {
    /// Captured pvp_state JSON, including gkpilot call output.
    #[serde(skip)]
    input: PathBuf,
    #[arg(long, default_value = "simulate", value_parser = ["simulate", "play", "replay", "predict", "verify", "optimize", "optimize_formation"])]
    mode: String,
    /// Actual pre-match snapshot for verify, paired with --rival.
    #[arg(long, requires = "rival", conflicts_with = "rules")]
    #[serde(skip)]
    preview: Option<PathBuf>,
    /// Rules JSON or matching lineup snapshot for a historical battle.
    #[arg(long)]
    #[serde(skip)]
    rules: Option<PathBuf>,
    /// Objective for optimize_formation (`season_score` or `rival_win_rate`).
    #[arg(long, value_parser = ["season_score", "rival_win_rate"])]
    #[serde(skip_serializing_if = "Option::is_none")]
    objective: Option<String>,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    seed: Option<u32>,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    samples: Option<usize>,
    #[arg(long, value_parser = ["high", "middle", "low"])]
    #[serde(skip_serializing_if = "Option::is_none")]
    rival: Option<String>,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    threads: Option<usize>,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    budget_ms: Option<u64>,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    candidate_limit: Option<usize>,
    /// Per-stage candidate pair shortlist cap for optimize_formation (4..=1024).
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pair_limit: Option<usize>,
    /// Captured `pvp_resolve_pairs` JSON file (or raw pairStrategies array) for offline optimize_formation.
    #[arg(long)]
    #[serde(skip)]
    pair_strategies: Option<PathBuf>,
    /// Allow inferring (main, sub) strategy from main memory when offline snapshot omits pairStrategies.
    #[arg(long, default_value_t = false)]
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    allow_inferred_strategy: bool,
}

#[derive(clap::Args, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ContestOptimizeArgs {
    /// Optimization objective (`season_score` or `rival_win_rate`).
    #[arg(long, default_value = "season_score", value_parser = ["season_score", "rival_win_rate"])]
    objective: String,
    /// Target rival slot when `--objective rival_win_rate`.
    #[arg(long, value_parser = ["high", "middle", "low"])]
    #[serde(skip_serializing_if = "Option::is_none")]
    rival: Option<String>,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    seed: Option<u32>,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    samples: Option<usize>,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    threads: Option<usize>,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    budget_ms: Option<u64>,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pair_limit: Option<usize>,
    /// Fallback to main-memory standalone strategy if the live bridge lacks `pvp_resolve_pairs`.
    #[arg(long, default_value_t = false)]
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    allow_inferred_strategy: bool,
}

#[derive(clap::Args, Debug)]
struct ContestApplyArgs {
    /// Saved `gkpilot contest-optimize` or `optimize_formation` JSON file (or `{stages:[...]}`).
    input: PathBuf,
    /// Optional 1-based alternative index (`alternatives[index - 1]`) instead of `recommended`.
    #[arg(long)]
    alternative: Option<usize>,
}

impl ContestApplyArgs {
    fn request(&self) -> Result<Value, PilotError> {
        let data = std::fs::read(&self.input)?;
        let mut raw: Value =
            serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))?;
        if raw["ok"] == false || raw["data"]["ok"] == false {
            return Err(PilotError::Solver(
                "cannot apply a failed contest optimization result".into(),
            ));
        }
        if let Some(d) = raw.get_mut("data") {
            raw = d.get_mut("result").map(Value::take).unwrap_or_else(|| d.take());
        }
        if let Some(alt_idx) = self.alternative {
            if alt_idx == 0 {
                return Err(PilotError::Solver("--alternative must be >= 1".into()));
            }
            let alt = raw
                .get("alternatives")
                .and_then(Value::as_array)
                .and_then(|arr| arr.get(alt_idx - 1))
                .cloned()
                .ok_or_else(|| {
                    PilotError::Solver(format!("alternative #{alt_idx} not found in input file"))
                })?;
            let mut out = json!({ "formation": alt });
            if let Some(cid) = raw.get("configId").cloned() {
                out["expectedConfigId"] = cid;
            }
            if let Some(mh) = raw.get("masterHash").cloned() {
                out["expectedMasterHash"] = mh;
            }
            return Ok(out);
        }
        Ok(raw)
    }
}

impl ContestArgs {
    fn request(&self) -> Result<Value, PilotError> {
        fn capture(path: &Path) -> Result<Value, PilotError> {
            let data = std::fs::read(path)?;
            Ok(serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))?)
        }

        // Read paths on the CLI side even when attached: the GUI may have
        // a different working directory and never opens client-supplied paths.
        let mut request = serde_json::to_value(self)?;
        request["snapshot"] = capture(&self.input)?;
        if let Some(path) = &self.rules {
            request["rules"] = capture(path)?;
        }
        if let Some(path) = &self.preview {
            request["preview"] = capture(path)?;
        }
        if let Some(path) = &self.pair_strategies {
            let mut raw = capture(path)?;
            if raw["ok"] == false || raw["data"]["ok"] == false {
                return Err(PilotError::Solver("cannot import a failed pvp_resolve_pairs response".into()));
            }
            if let Some(data) = raw.get_mut("data") {
                raw = data
                    .get_mut("result")
                    .map(Value::take)
                    .unwrap_or_else(|| data.take());
            }
            let pairs = if raw.is_array() {
                raw
            } else if let Some(arr) = raw.get_mut("pairs").filter(|v| v.is_array()) {
                arr.take()
            } else {
                return Err(PilotError::Solver(
                    "pairStrategies file must be a JSON array or {pairs:[...]}".into(),
                ));
            };
            request["pairStrategies"] = pairs;
        }
        Ok(request)
    }
}

#[derive(Subcommand, Debug)]
enum ConfigSubcmd {
    /// List all persisted script config namespaces.
    List,
    /// Print the JSON config for a namespace.
    Get { namespace: String },
    /// Overwrite or patch a namespace config with a JSON object.
    Set {
        namespace: String,
        json_value: String,
        /// Deep-merge patch instead of full overwrite.
        #[arg(long)]
        patch: bool,
    },
    /// Delete a persisted namespace config file.
    Reset { namespace: String },
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    let mut cfg = match PilotConfig::load_or_default(&cli.config) {
        Ok(c) => c,
        Err(e) => return print_err(&e),
    };
    if let Some(b) = cli.bridge {
        cfg.bridge_addr = b;
    }
    if let Some(c) = cli.control {
        cfg.control_addr = c;
    }

    // 1. Auto-attach to running Tauri GUI control socket unless `--direct`.
    let local_only = matches!(&cli.cmd, Commands::Eval { snapshot: Some(_), .. }
        | Commands::Manifests | Commands::Config { .. });
    if !cli.direct && !local_only {
        let ctrl = ControlClient::new(&cfg.control_addr);
        if ctrl.is_gui_online().await {
            match to_control_request(&cli.cmd) {
                Ok(Some(req)) => match ctrl.send(req).await {
                    Ok(resp) if resp.ok && matches!(&cli.cmd, Commands::Contest(_) | Commands::ContestOptimize(_)) => return print_contest(resp.data),
                    Ok(resp) if resp.ok && matches!(&cli.cmd, Commands::Run { .. }) => return print_task(resp.data),
                    Ok(resp) => return print_control_response(resp),
                    Err(e) => return print_err(&e),
                },
                Ok(None) => {}
                Err(e) => return print_err(&e),
            }
        }
    }

    // 2. Headless standalone execution (CLI fail-fast handoff mode).
    let backend = Arc::new(BepInExTcpBackend::new(&cfg.bridge_addr));
    let engine = match PilotEngine::new(cfg.clone(), backend, HandoffMode::CliFailFast) {
        Ok(e) => e,
        Err(e) => return print_err(&e),
    };
    let runner = LuaRunner::new(Arc::clone(&engine), &cfg.scripts_dir);

    match cli.cmd {
        Commands::Scripts => match runner.list_scripts() {
            Ok(list) => print_ok(json!({ "scripts": list })),
            Err(e) => print_err(&e),
        },
        Commands::Manifests => match runner.discover_manifests() {
            Ok(list) => print_ok(json!({ "manifests": list })),
            Err(e) => print_err(&e),
        },
        Commands::Config { action } => {
            let store = runner.config_store();
            match action {
                ConfigSubcmd::List => match store.list() {
                    Ok(list) => print_ok(json!({ "dir": store.root_dir().display().to_string(), "namespaces": list })),
                    Err(e) => print_err(&e),
                },
                ConfigSubcmd::Get { namespace } => match store.load_raw(&namespace) {
                    Ok(Some(v)) => print_ok(json!({ "namespace": namespace, "exists": true, "config": v })),
                    Ok(None) => print_ok(json!({ "namespace": namespace, "exists": false, "config": {} })),
                    Err(e) => print_err(&e),
                },
                ConfigSubcmd::Set {
                    namespace,
                    json_value,
                    patch,
                } => {
                    let parsed: Value = match serde_json::from_str(&json_value) {
                        Ok(v) => v,
                        Err(e) => return print_err(&PilotError::Json(e)),
                    };
                    if patch {
                        match store.patch(&namespace, &parsed) {
                            Ok(v) => print_ok(json!({ "namespace": namespace, "config": v })),
                            Err(e) => print_err(&e),
                        }
                    } else {
                        match store.save(&namespace, &parsed) {
                            Ok(()) => print_ok(json!({ "namespace": namespace, "config": parsed })),
                            Err(e) => print_err(&e),
                        }
                    }
                }
                ConfigSubcmd::Reset { namespace } => match store.delete(&namespace) {
                    Ok(deleted) => print_ok(json!({ "namespace": namespace, "deleted": deleted })),
                    Err(e) => print_err(&e),
                },
            }
        }
        Commands::ExportBundle { run_id, out } => {
            match engine.export_bundle(run_id.as_deref(), out.as_deref()) {
                Ok(p) => print_ok(json!({ "bundlePath": p.display().to_string() })),
                Err(e) => print_err(&e),
            }
        }
        Commands::Stop | Commands::Resume => print_err(&PilotError::Other(
            "no running GUI control server detected".into(),
        )),
        Commands::Status => {
            let _ = engine.connect().await;
            let st = engine.status().await;
            print_ok(serde_json::to_value(st).unwrap_or(Value::Null))
        }
        Commands::State => {
            if let Err(e) = engine.connect().await {
                return print_err(&e);
            }
            match engine.refresh_state().await {
                Ok(st) => print_ok(serde_json::to_value(st).unwrap_or(Value::Null)),
                Err(e) => print_err(&e),
            }
        }
        Commands::Call {
            method,
            params,
            confirm_danger,
        } => {
            let parsed: Value = match serde_json::from_str(&params) {
                Ok(v) => v,
                Err(e) => return print_err(&PilotError::Json(e)),
            };
            if let Err(e) = engine.connect().await {
                return print_err(&e);
            }
            match engine.call(&method, parsed, 15_000, confirm_danger, "cli").await {
                Ok(v) => print_ok(v),
                Err(e) => print_err(&e),
            }
        }
        Commands::Run {
            script,
            args,
            confirm_danger,
        } => {
            let parsed: Value = match serde_json::from_str(&args) {
                Ok(v) => v,
                Err(e) => return print_err(&PilotError::Json(e)),
            };
            if let Err(e) = engine.connect().await {
                return print_err(&e);
            }
            match runner.run_script(&script, parsed, confirm_danger).await {
                Ok(out) => print_task(serde_json::to_value(out).unwrap_or(Value::Null)),
                Err(e) => print_err(&e),
            }
        }
        Commands::Eval {
            code,
            snapshot,
            confirm_danger,
        } => {
            let result = if let Some(path) = snapshot {
                let data = match std::fs::read(path) {
                    Ok(data) => data,
                    Err(e) => return print_err(&e.into()),
                };
                let snapshot = match serde_json::from_slice(&data) {
                    Ok(data) => data,
                    Err(e) => return print_err(&PilotError::Json(e)),
                };
                runner.eval_offline(&code, &snapshot).await
            } else {
                if let Err(e) = engine.connect().await {
                    return print_err(&e);
                }
                runner.eval_snippet(&code, confirm_danger).await
            };
            match result {
                Ok(out) => print_ok(serde_json::to_value(out).unwrap_or(Value::Null)),
                Err(e) => print_err(&e),
            }
        }
        Commands::Contest(args) => {
            let request = match args.request() {
                Ok(request) => request,
                Err(e) => return print_err(&e),
            };
            match engine.contest(request).await {
                Ok(result) => print_contest(result),
                Err(e) => print_err(&e),
            }
        }
        Commands::ContestOptimize(args) => {
            if let Err(e) = engine.connect().await {
                return print_err(&e);
            }
            let options = match serde_json::to_value(&args) {
                Ok(v) => v,
                Err(e) => return print_err(&PilotError::Json(e)),
            };
            match engine.contest_optimize_live(options).await {
                Ok(result) => print_contest(result),
                Err(e) => print_err(&e),
            }
        }
        Commands::ContestApply(args) => {
            let request = match args.request() {
                Ok(v) => v,
                Err(e) => return print_err(&e),
            };
            if let Err(e) = engine.connect().await {
                return print_err(&e);
            }
            match engine.contest_apply_formation(request).await {
                Ok(result) => print_ok(result),
                Err(e) => print_err(&e),
            }
        }
        Commands::MasterSync { force } => {
            if let Err(e) = engine.connect().await {
                return print_err(&e);
            }
            match engine.sync_master_pack(force).await {
                Ok(meta) => print_ok(serde_json::to_value(meta).unwrap_or(Value::Null)),
                Err(e) => print_err(&e),
            }
        }
        Commands::ProduceState => {
            if let Err(e) = engine.connect().await {
                return print_err(&e);
            }
            match engine.call("produce_state", json!({}), 10_000, false, "cli").await {
                Ok(v) => print_ok(v),
                Err(e) => print_err(&e),
            }
        }
        Commands::ExamState => {
            if let Err(e) = engine.connect().await {
                return print_err(&e);
            }
            match engine.call("exam_state", json!({}), 10_000, false, "cli").await {
                Ok(v) => print_ok(v),
                Err(e) => print_err(&e),
            }
        }
        Commands::ExamSession => {
            let info = engine.exam_session_info();
            print_ok(serde_json::to_value(info).unwrap_or(Value::Null))
        }
        Commands::ExamSolve {
            mode,
            budget_ms,
            target_score,
            no_drinks,
        } => {
            if let Err(e) = engine.connect().await {
                return print_err(&e);
            }
            let opts = LiveExamStepOptions {
                mode,
                budget_ms,
                target_score,
                use_drinks: if no_drinks { Some(false) } else { None },
                ..Default::default()
            };
            match engine.solve_live_exam(opts).await {
                Ok(res) => print_ok(serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(e) => print_err(&e),
            }
        }
    }
}

fn to_control_request(cmd: &Commands) -> Result<Option<ControlRequest>, PilotError> {
    Ok(match cmd {
        Commands::Status => Some(ControlRequest::Status),
        Commands::State => Some(ControlRequest::GetState),
        Commands::ProduceState => Some(ControlRequest::CallBridge {
            method: "produce_state".into(),
            params: json!({}),
            confirm_danger: false,
        }),
        Commands::ExamState => Some(ControlRequest::CallBridge {
            method: "exam_state".into(),
            params: json!({}),
            confirm_danger: false,
        }),
        Commands::ExamSession => Some(ControlRequest::ExamSessionInfo),
        Commands::MasterSync { force } => Some(ControlRequest::MasterSync { force: *force }),
        Commands::Contest(args) => Some(ControlRequest::Contest { request: args.request()? }),
        Commands::ContestOptimize(args) => Some(ControlRequest::ContestOptimizeLive {
            options: serde_json::to_value(args)?,
        }),
        Commands::ContestApply(args) => Some(ControlRequest::ContestApplyFormation {
            request: args.request()?,
        }),
        Commands::ExamSolve {
            mode,
            budget_ms,
            target_score,
            no_drinks,
        } => Some(ControlRequest::SolveLiveExam {
            mode: Some(mode.clone()),
            budget_ms: Some(*budget_ms),
            target_score: *target_score,
            use_drinks: if *no_drinks { Some(false) } else { None },
        }),
        Commands::Call {
            method,
            params,
            confirm_danger,
        } => Some(ControlRequest::CallBridge {
            method: method.clone(),
            // Invalid JSON must take the normal CLI parse-error path, not issue a default action.
            params: serde_json::from_str(params)?,
            confirm_danger: *confirm_danger,
        }),
        Commands::Scripts => Some(ControlRequest::ListScripts),
        Commands::Run {
            script,
            args,
            confirm_danger,
        } => Some(ControlRequest::RunScript {
            script: script.clone(),
            args: serde_json::from_str(args)?,
            confirm_danger: *confirm_danger,
        }),
        Commands::Eval { snapshot: Some(_), .. } => None,
        Commands::Eval {
            code,
            snapshot: None,
            confirm_danger,
        } => Some(ControlRequest::EvalLua {
            code: code.clone(),
            confirm_danger: *confirm_danger,
        }),
        Commands::Stop => Some(ControlRequest::StopCurrent),
        Commands::Resume => Some(ControlRequest::ResumeHandoff),
        Commands::ExportBundle { run_id, out } => Some(ControlRequest::ExportBundle {
            run_id: run_id.clone(),
            out_path: out.as_ref().map(|p| p.display().to_string()),
        }),
        Commands::Manifests | Commands::Config { .. } => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attached_contest_reads_bom_captures_locally_and_rejects_invalid_json() {
        let dir = std::env::temp_dir().join(format!("gkpilot-contest-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let input = dir.join("result.json");
        let rules = dir.join("rules.json");
        std::fs::write(&input, b"\xef\xbb\xbf{\"battle\":{\"masterHash\":\"revision\"}}").unwrap();
        std::fs::write(&rules, br#"{"masterHash":"revision"}"#).unwrap();
        let cmd = Cli::try_parse_from([
            "gkpilot", "contest", input.to_str().unwrap(), "--rules", rules.to_str().unwrap(),
            "--mode", "predict", "--seed", "4294967295",
        ]).unwrap().cmd;
        let Some(ControlRequest::Contest { request }) = to_control_request(&cmd).unwrap() else {
            panic!("contest must attach with a local snapshot");
        };
        assert_eq!(request, json!({
            "mode":"predict", "seed":u32::MAX,
            "snapshot":{"battle":{"masterHash":"revision"}}, "rules":{"masterHash":"revision"}
        }));
        std::fs::write(&input, b"{").unwrap();
        assert!(matches!(to_control_request(&cmd), Err(PilotError::Json(_))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cli_signals_an_unverified_task_or_a_failed_comparison() {
        assert_eq!(print_task(json!({"result":{"ok":false, "requiresHandoff":true,
            "reason":"unknown delivery", "challenged":1}})), ExitCode::FAILURE);
        assert_eq!(print_contest(json!({"mode":"verify", "aligned":false})), ExitCode::FAILURE);
        assert_eq!(print_contest(json!({"mode":"play", "isWin":false})), ExitCode::SUCCESS);
    }

    #[test]
    fn invalid_catalog_only_request_cannot_turn_into_a_default_shop_run() {
        let cmd = Cli::try_parse_from([
            "gkpilot", "run", "daily/shop.lua", "--args", r#"{"syncCatalog":true"#,
        ]).unwrap().cmd;
        assert!(matches!(to_control_request(&cmd), Err(PilotError::Json(_))));
    }

    #[test]
    fn contest_optimize_cli_preserves_strict_simulate_schema_and_forwards_live_options() {
        let dir = std::env::temp_dir().join(format!("gkpilot-opt-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("inv.json");
        std::fs::write(&input, br#"{"rules":{"masterHash":"h1"}}"#).unwrap();

        // Standard `simulate` must NOT serialize optimize-only fields (`allowInferredStrategy`, etc.)
        // because `engine_contest::model::Request` uses `#[serde(deny_unknown_fields)]`.
        let sim_cmd = Cli::try_parse_from([
            "gkpilot", "contest", input.to_str().unwrap(), "--mode", "simulate", "--samples", "16",
        ]).unwrap().cmd;
        let Some(ControlRequest::Contest { request: sim_req }) = to_control_request(&sim_cmd).unwrap() else {
            panic!("expected ControlRequest::Contest");
        };
        assert!(sim_req.get("allowInferredStrategy").is_none());
        assert!(sim_req.get("objective").is_none());
        assert!(sim_req.get("pairLimit").is_none());

        // Offline `optimize_formation` forwards all optimization parameters cleanly, including captured `--pair-strategies`.
        let pairs_file = dir.join("pairs.json");
        std::fs::write(
            &pairs_file,
            br#"{"ok":true,"data":{"pairs":[{"mainMemoryId":"m1","subMemoryId":"m2","examEffectType":"ExamLessonBuff","power":3100}]}}"#,
        )
        .unwrap();
        let opt_cmd = Cli::try_parse_from([
            "gkpilot", "contest", input.to_str().unwrap(),
            "--mode", "optimize_formation", "--objective", "rival_win_rate",
            "--rival", "high", "--samples", "64", "--pair-limit", "128",
            "--pair-strategies", pairs_file.to_str().unwrap(), "--allow-inferred-strategy",
        ]).unwrap().cmd;
        let Some(ControlRequest::Contest { request: opt_req }) = to_control_request(&opt_cmd).unwrap() else {
            panic!("expected ControlRequest::Contest");
        };
        assert_eq!(opt_req["mode"], "optimize_formation");
        assert_eq!(opt_req["objective"], "rival_win_rate");
        assert_eq!(opt_req["rival"], "high");
        assert_eq!(opt_req["samples"], 64);
        assert_eq!(opt_req["pairLimit"], 128);
        assert_eq!(opt_req["allowInferredStrategy"], true);
        assert_eq!(opt_req["pairStrategies"][0]["mainMemoryId"], "m1");
        assert_eq!(opt_req["pairStrategies"][0]["subMemoryId"], "m2");
        assert_eq!(opt_req["pairStrategies"][0]["power"], 3100);

        // Live `contest-optimize` attaches via ControlRequest::ContestOptimizeLive.
        let live_cmd = Cli::try_parse_from([
            "gkpilot", "contest-optimize", "--objective", "season_score", "--samples", "32", "--pair-limit", "64",
        ]).unwrap().cmd;
        let Some(ControlRequest::ContestOptimizeLive { options }) = to_control_request(&live_cmd).unwrap() else {
            panic!("expected ControlRequest::ContestOptimizeLive");
        };
        assert_eq!(options["objective"], "season_score");
        assert_eq!(options["samples"], 32);
        assert_eq!(options["pairLimit"], 64);

        // `contest-apply` unpacks saved CLI `{ok, data}` wrapper and supports `--alternative`.
        let saved_opt = dir.join("opt.json");
        std::fs::write(
            &saved_opt,
            br#"{"ok":true,"data":{"configId":"c1","masterHash":"h1","recommended":{"stages":[{"stage":1,"slots":[{"main":{"memoryId":"m1"}}]}]},"alternatives":[{"stages":[{"stage":1,"slots":[{"main":{"memoryId":"m2"}}]}]}]}}"#,
        )
        .unwrap();
        let apply_cmd = Cli::try_parse_from(["gkpilot", "contest-apply", saved_opt.to_str().unwrap()])
            .unwrap()
            .cmd;
        let Some(ControlRequest::ContestApplyFormation { request: apply_req }) =
            to_control_request(&apply_cmd).unwrap()
        else {
            panic!("expected ControlRequest::ContestApplyFormation");
        };
        assert_eq!(apply_req["configId"], "c1");
        assert_eq!(apply_req["recommended"]["stages"][0]["slots"][0]["main"]["memoryId"], "m1");

        let alt_cmd = Cli::try_parse_from([
            "gkpilot", "contest-apply", saved_opt.to_str().unwrap(), "--alternative", "1",
        ])
        .unwrap()
        .cmd;
        let Some(ControlRequest::ContestApplyFormation { request: alt_req }) =
            to_control_request(&alt_cmd).unwrap()
        else {
            panic!("expected ControlRequest::ContestApplyFormation");
        };
        assert_eq!(alt_req["expectedConfigId"], "c1");
        assert_eq!(alt_req["expectedMasterHash"], "h1");
        assert_eq!(alt_req["formation"]["stages"][0]["slots"][0]["main"]["memoryId"], "m2");

        std::fs::remove_dir_all(dir).unwrap();
    }
}

fn print_task(data: Value) -> ExitCode {
    let result = &data["result"];
    if result["ok"] == false {
        let code = if result["requiresHandoff"] == true { "HANDOFF_REQUIRED" } else { "TASK_FAILED" };
        let reason = result["reason"].as_str().unwrap_or("task did not complete");
        let mut response = ControlResponse::err(code, reason);
        response.data = data;
        return print_control_response(response);
    }
    print_ok(data)
}

fn print_contest(data: Value) -> ExitCode {
    // A successful computation can still have failed the offline comparison.
    let mismatch = data["aligned"] == false;
    let code = print_ok(data);
    if mismatch { ExitCode::FAILURE } else { code }
}

fn print_ok(data: Value) -> ExitCode {
    let out = json!({ "ok": true, "data": data });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
    ExitCode::SUCCESS
}

fn print_err(err: &PilotError) -> ExitCode {
    let out = json!({
        "ok": false,
        "errorCode": err.code(),
        "error": err.to_string(),
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
    ExitCode::FAILURE
}

fn print_control_response(resp: ControlResponse) -> ExitCode {
    println!("{}", serde_json::to_string_pretty(&resp).unwrap());
    if resp.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
