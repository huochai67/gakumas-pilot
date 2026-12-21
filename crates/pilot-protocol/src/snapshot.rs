use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Origin of an observation, ordered by trust (`Memory > Screen > Inferred`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationSource {
    Inferred,
    Screen,
    Memory,
}

impl Default for ObservationSource {
    fn default() -> Self {
        Self::Memory
    }
}

/// Core real-time snapshot of the running game client.
/// `Option<T>` distinguishes "not observed" from empty/zero values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameSnapshot {
    #[serde(default)]
    pub source: ObservationSource,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub user_name: Option<String>,
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub screen_state: Option<String>,
    #[serde(default)]
    pub top_layer: Option<String>,
    #[serde(default)]
    pub layers_active: Option<bool>,
    #[serde(default)]
    pub sheet_ready: Option<bool>,
    #[serde(default)]
    pub loading: Option<bool>,
    #[serde(default)]
    pub error_sheet_active: Option<bool>,
    #[serde(default)]
    pub adv_active: Option<bool>,
    #[serde(default)]
    pub maintenance: Option<String>,
    #[serde(default)]
    pub master_hash: Option<String>,
    #[serde(default)]
    pub frame_count: Option<u64>,
    #[serde(default)]
    pub ts_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSnapshot {
    pub user_id: Option<String>,
    pub name: Option<String>,
    pub level: Option<i64>,
    pub exp: Option<i64>,
    pub fan_count: Option<i64>,
    pub money: Option<i64>,
    pub jewel_free: Option<i64>,
    pub jewel_paid: Option<i64>,
    pub jewel_total: Option<i64>,
    pub ap: Option<i64>,
    pub ap_max: Option<i64>,
    pub cp: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkStatus {
    pub work_type: String,
    pub name: String,
    pub state: String,
    pub character_id: String,
    pub character_name: String,
    pub level: i32,
    pub duration_minutes: i32,
    pub started_time: i64,
    pub remaining_seconds: i64,
    pub skip_count: i32,
    pub total_finish_count: i32,
    pub fixed_is_excellent: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailySnapshot {
    pub works: Vec<WorkStatus>,
    pub money_unreceived: i64,
    pub money_unreceived_elapsed_seconds: i64,
    pub money_last_received_time: i64,
    pub money_receivable: bool,
    pub jewel_free: i64,
    pub jewel_paid: i64,
    pub jewel_total: i64,
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GiftItem {
    pub id: String,
    pub title: String,
    pub quantity: i64,
    pub received: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionItem {
    pub id: String,
    pub category: String,
    pub title: String,
    pub progress: i64,
    pub target: i64,
    pub receivable: bool,
    pub received: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopItem {
    pub id: String,
    pub name: String,
    pub price: i64,
    pub currency: String,
    pub sold_out: bool,
    pub recommended: bool,
    pub remaining: Option<i32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PvpRival {
    #[serde(flatten)]
    pub opponent: engine_contest_model::PvpRival,
    pub user_id: String,
    pub rank: Option<i64>,
    /// Opaque challenge precondition for this opponent and the observed active teams.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lineup_guard: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PvpSnapshot {
    pub remaining_challenges: i32,
    pub grade: Option<i32>,
    pub rank: Option<i64>,
    pub rate: Option<i64>,
    pub unit_configured: Option<bool>,
    #[serde(flatten)]
    pub contest: engine_contest_model::PvpSnapshot<PvpRival>,
}

#[cfg(test)]
mod contest_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guarded_preview_keeps_physical_slots_but_offline_model_drops_dispatch_fields() {
        let wire = json!({
            "remainingChallenges":4, "rivals":[{
                "slot":"high", "name":"a", "userId":"", "lineupGuard":"bound", "power":120,
                "teams":[{"stage":1,"slots":[null,null]}]
            }]
        });
        let live: PvpSnapshot = serde_json::from_value(wire).unwrap();
        assert_eq!(live.contest.rivals[0].lineup_guard.as_deref(), Some("bound"));
        let saved = serde_json::to_value(live).unwrap();
        let offline: engine_contest_model::PvpSnapshot = serde_json::from_value(saved).unwrap();
        let exported = serde_json::to_value(offline).unwrap();
        assert_eq!(exported["rivals"][0]["teams"][0]["slots"], json!([null, null]));
        assert!(exported["rivals"][0].get("lineupGuard").is_none());
        assert!(exported.get("remainingChallenges").is_none());
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClubSnapshot {
    pub in_club: bool,
    pub request_receivable: bool,
    pub request_active: bool,
    pub remaining_donations: i32,
    pub donatable_members: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapsuleEntry {
    pub kind: String,
    pub unlocked: bool,
    pub coin_balance: i64,
    pub draw_cost: i64,
    pub max_draw_count: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapsuleSnapshot {
    pub machines: Vec<CapsuleEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SupportCardItem {
    pub id: String,
    pub name: String,
    pub level: i32,
    pub max_level: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutNode {
    pub path: String,
    pub name: String,
    pub active: bool,
    pub text: String,
    pub clickable: bool,
    pub interactable: Option<bool>,
    #[serde(default)]
    pub canvas_ready: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindMatch {
    pub path: String,
    pub name: String,
    pub active: bool,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotResult {
    pub path: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionOutcome {
    pub status: Option<String>,
    pub message: String,
    #[serde(default)]
    pub data: Value,
}

/// v1.1 contract for produce macro state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProduceSnapshot {
    #[serde(default)]
    pub in_progress: bool,
    #[serde(default)]
    pub in_progress_step: bool,
    #[serde(default)]
    pub produce_id: String,
    #[serde(default)]
    pub produce_name: String,
    #[serde(default)]
    pub produce_type: String,
    #[serde(default)]
    pub character_id: String,
    #[serde(default)]
    pub character_name: String,
    #[serde(default)]
    pub idol_card_id: String,
    #[serde(default)]
    pub idol_card_name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub step_type: String,
    #[serde(default)]
    pub step_kind: String,
    #[serde(default)]
    pub step_id: String,
    #[serde(default)]
    pub step_number: i32,
    #[serde(default)]
    pub pending_step_number: i32,
    #[serde(default)]
    pub offered_step_number: i32,
    #[serde(default)]
    pub week: i32,
    #[serde(default)]
    pub day: i32,
    #[serde(default)]
    pub stamina: i32,
    #[serde(default)]
    pub max_stamina: i32,
    #[serde(default)]
    pub produce_point: i32,
    #[serde(default)]
    pub produce_score: i32,
    #[serde(default)]
    pub vocal: i32,
    #[serde(default)]
    pub dance: i32,
    #[serde(default)]
    pub visual: i32,
    #[serde(default)]
    pub vote_count: i32,
    #[serde(default)]
    pub star: i32,
    #[serde(default)]
    pub current_options: Vec<String>,
    #[serde(default)]
    pub selectable_options: Vec<String>,
    #[serde(default)]
    pub refresh_available: bool,
    #[serde(default)]
    pub error: String,
}

/// v1.1 contract for full-information live exam state fed into `gakumas-engine` (`seedlock-fast` / `open-gnrpa`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamSnapshot {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub is_in_progress: bool,
    #[serde(default)]
    pub is_command_playing: bool,
    #[serde(default)]
    pub is_busy: bool,
    #[serde(default)]
    pub is_initialized: bool,
    #[serde(default)]
    pub is_show_turn_end_button: bool,
    #[serde(default)]
    pub is_turn_card_play_end: bool,
    #[serde(default)]
    pub status_type: String,
    #[serde(default)]
    pub seed: u32,
    #[serde(default)]
    pub random_state: u32,
    #[serde(default)]
    pub setting_id: String,
    #[serde(default)]
    pub produce_id: String,
    #[serde(default)]
    pub idol_card_id: String,
    #[serde(default)]
    pub plan_type: String,
    #[serde(default)]
    pub step_type: String,
    #[serde(default)]
    pub current_turn: i32,
    #[serde(default)]
    pub limit_turn: i32,
    #[serde(default)]
    pub remain_turn: i32,
    #[serde(default)]
    pub score: i64,
    #[serde(default)]
    pub score_vocal: i64,
    #[serde(default)]
    pub score_dance: i64,
    #[serde(default)]
    pub score_visual: i64,
    #[serde(default)]
    pub clear_border: i64,
    #[serde(default)]
    pub limit_border: i64,
    #[serde(default)]
    pub stamina: i32,
    #[serde(default)]
    pub max_stamina: i32,
    #[serde(default)]
    pub block: i32,
    #[serde(default)]
    pub turn_card_play_count: i32,
    #[serde(default)]
    pub exam_card_play_count: i32,
    #[serde(default)]
    pub playable_value_add_count: i32,
    #[serde(default)]
    pub full_power_point: i32,
    #[serde(default)]
    pub stance_type: String,
    #[serde(default)]
    pub stance_step: i32,
    #[serde(default)]
    pub vocal_bonus_permil: i32,
    #[serde(default)]
    pub dance_bonus_permil: i32,
    #[serde(default)]
    pub visual_bonus_permil: i32,
    #[serde(default)]
    pub vocal_config_parameter: i32,
    #[serde(default)]
    pub dance_config_parameter: i32,
    #[serde(default)]
    pub visual_config_parameter: i32,
    #[serde(default)]
    pub turn_targets: Value,
    #[serde(default)]
    pub gimmicks: Value,
    #[serde(default)]
    pub hand: Value,
    #[serde(default)]
    pub deck: Value,
    #[serde(default)]
    pub grave: Value,
    #[serde(default)]
    pub lost: Value,
    #[serde(default)]
    pub hold: Value,
    #[serde(default)]
    pub drinks: Value,
    #[serde(default)]
    pub items: Value,
    #[serde(default)]
    pub support_cards: Value,
    #[serde(default)]
    pub status_effects: Value,
    #[serde(default)]
    pub status_values: Value,
    #[serde(default)]
    pub select_overlay: Value,
    #[serde(default)]
    pub error: String,
}

/// Summary of the stateful `ExamSession` (exposed to CLI, Lua, and GUI Live Exam inspector).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamSessionSummary {
    pub active: bool,
    pub session_key: Option<String>,
    pub mode: String,
    pub step_count: usize,
    pub last_turn: i32,
    pub last_action: Value,
    pub last_source: String,
    pub expected_score: Option<f64>,
    pub last_elapsed_ms: f64,
    pub total_compute_ms: f64,
    pub last_rollouts: usize,
    pub seed_locked: bool,
    pub last_meta: Value,
}
