use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::PilotResult;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyConfig {
    /// Block any paid/free jewel spending unless explicitly overridden.
    pub block_jewel_spend: bool,
    /// Block produce retire / discard / destructive mutations unless overridden.
    pub block_destructive: bool,
    /// Pause for human handoff on unread story ADV screens.
    pub handoff_on_unread_story: bool,
    /// Pause for human handoff on unknown blocking modals.
    pub handoff_on_unknown_modal: bool,
    /// Maximum automatic retry clicks on communication `ErrorSheet`.
    pub max_error_sheet_retries: u32,
    /// Loading stall watchdog threshold in seconds.
    pub loading_stall_secs: u64,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            block_jewel_spend: true,
            block_destructive: true,
            handoff_on_unread_story: true,
            handoff_on_unknown_modal: true,
            max_error_sheet_retries: 3,
            loading_stall_secs: 45,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchConfig {
    /// Optional command/executable path for one-click game launch (no credentials stored).
    pub executable: Option<String>,
    pub args: Vec<String>,
    pub working_dir: Option<String>,
}

impl Default for LaunchConfig {
    fn default() -> Self {
        Self {
            executable: None,
            args: Vec::new(),
            working_dir: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleConfig {
    /// Enable built-in daily schedule trigger inside Tauri GUI.
    pub enabled: bool,
    /// Local HH:MM trigger time (e.g. "05:05").
    pub daily_time: String,
    /// Script to run on schedule.
    pub script: String,
}

impl Default for ScheduleConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            daily_time: "05:05".into(),
            script: "daily/run_all.lua".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PilotConfig {
    pub bridge_addr: String,
    pub control_addr: String,
    pub scripts_dir: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub runs_dir: PathBuf,
    pub master_pack_path: PathBuf,
    pub safety: SafetyConfig,
    pub launch: LaunchConfig,
    pub schedule: ScheduleConfig,
    /// Show developer tools (`Lua 策略台`, `事件 & 原语`) in the desktop GUI.
    pub developer_mode: bool,
}

impl Default for PilotConfig {
    fn default() -> Self {
        Self {
            bridge_addr: "127.0.0.1:18770".into(),
            control_addr: "127.0.0.1:18771".into(),
            scripts_dir: PathBuf::from("scripts"),
            config_dir: PathBuf::from("config"),
            data_dir: PathBuf::from("data"),
            runs_dir: PathBuf::from("runs"),
            master_pack_path: PathBuf::from("data/master.gkmp"),
            safety: SafetyConfig::default(),
            launch: LaunchConfig::default(),
            schedule: ScheduleConfig::default(),
            developer_mode: false,
        }
    }
}

impl PilotConfig {
    pub fn load_or_default(path: &Path) -> PilotResult<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(path)?;
        let cfg: Self = toml::from_str(&text)
            .map_err(|e| crate::PilotError::Other(format!("invalid config {}: {e}", path.display())))?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> PilotResult<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let text = toml::to_string_pretty(self)
            .map_err(|e| crate::PilotError::Other(format!("serialize config: {e}")))?;
        fs::write(path, text)?;
        Ok(())
    }
}
