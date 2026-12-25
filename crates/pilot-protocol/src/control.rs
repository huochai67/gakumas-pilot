use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::GameSnapshot;

/// Local control-socket request sent from `gkpilot` CLI to a running Tauri GUI host
/// so CLI and GUI share one game session without concurrent contention.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ControlRequest {
    Ping,
    Status,
    GetState,
    CallBridge {
        method: String,
        #[serde(default)]
        params: Value,
        #[serde(default)]
        confirm_danger: bool,
    },
    RunScript {
        script: String,
        #[serde(default)]
        args: Value,
        #[serde(default)]
        confirm_danger: bool,
    },
    EvalLua {
        code: String,
        #[serde(default)]
        confirm_danger: bool,
    },
    StopCurrent,
    ResumeHandoff,
    ListScripts,
    ExamSessionInfo,
    Contest {
        request: Value,
    },
    ContestOptimizeLive {
        #[serde(default)]
        options: Value,
    },
    ContestApplyFormation {
        request: Value,
    },
    MasterSync {
        #[serde(default)]
        force: bool,
    },
    SolveLiveExam {
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        budget_ms: Option<u64>,
        #[serde(default)]
        target_score: Option<i32>,
        #[serde(default)]
        use_drinks: Option<bool>,
    },
    ExportBundle {
        run_id: Option<String>,
        out_path: Option<String>,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunStatusDto {
    pub connected: bool,
    pub bridge_addr: String,
    pub running_task: Option<String>,
    /// Latest compact progress report from the active task, cleared on exit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_progress: Option<Value>,
    pub current_run_id: Option<String>,
    pub paused_handoff: Option<String>,
    pub master_loaded: bool,
    pub master_hash: Option<String>,
    pub state: GameSnapshot,
}

/// Only the comparison table crosses the desktop boundary, never the decks or action guards.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContestStateDto {
    pub revision: String,
    pub screen_state: String,
    pub remaining_challenges: i32,
    pub rank: Option<i64>,
    pub rate: Option<i64>,
    pub own_power: i64,
    pub allow_same_character: bool,
    pub stages: Vec<i32>,
    pub stage_details: Vec<ContestStageDto>,
    pub rivals: Vec<ContestRivalDto>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContestStageDto {
    pub stage: i32,
    pub unlocked_slots: i32,
    pub plan_type: String,
    pub turn: i32,
    pub vocal: i32,
    pub dance: i32,
    pub visual: i32,
}

#[derive(Debug, Serialize)]
pub struct ContestRivalDto {
    pub slot: String,
    pub name: String,
    pub power: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlResponse {
    pub ok: bool,
    #[serde(default)]
    pub data: Value,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

impl ControlResponse {
    pub fn ok(data: Value) -> Self {
        Self {
            ok: true,
            data,
            error_code: None,
            error: None,
        }
    }

    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: Value::Null,
            error_code: Some(code.into()),
            error: Some(message.into()),
        }
    }
}
