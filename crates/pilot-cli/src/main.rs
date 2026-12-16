use std::path::PathBuf;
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
    if !cli.direct {
        if let Some(req) = to_control_request(&cli.cmd) {
            let ctrl = ControlClient::new(&cfg.control_addr);
            if ctrl.is_gui_online().await {
                match ctrl.send(req).await {
                    Ok(resp) => return print_control_response(resp),
                    Err(e) => return print_err(&e),
                }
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
                Ok(out) => print_ok(serde_json::to_value(out).unwrap_or(Value::Null)),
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
                runner.eval_offline(&code, &snapshot)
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

fn to_control_request(cmd: &Commands) -> Option<ControlRequest> {
    match cmd {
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
            params: serde_json::from_str(params).ok()?,
            confirm_danger: *confirm_danger,
        }),
        Commands::Scripts => Some(ControlRequest::ListScripts),
        Commands::Run {
            script,
            args,
            confirm_danger,
        } => Some(ControlRequest::RunScript {
            script: script.clone(),
            args: serde_json::from_str(args).ok()?,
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
        Commands::MasterSync { .. } | Commands::Manifests | Commands::Config { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_catalog_only_request_cannot_turn_into_a_default_shop_run() {
        let cmd = Cli::try_parse_from([
            "gkpilot", "run", "daily/shop.lua", "--args", r#"{"syncCatalog":true"#,
        ]).unwrap().cmd;
        assert!(to_control_request(&cmd).is_none());
    }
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
