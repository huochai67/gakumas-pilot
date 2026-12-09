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
    pub slot: String,
    pub user_id: String,
    pub name: String,
    pub power: i64,
    pub rank: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PvpSnapshot {
    pub remaining_challenges: i32,
    pub grade: Option<i32>,
    pub rank: Option<i64>,
    pub rate: Option<i64>,
    pub unit_configured: Option<bool>,
    pub rivals: Vec<PvpRival>,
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
    pub x: f32,
    pub y: f32,
    pub clickable: bool,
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
    pub message: String,
    #[serde(default)]
    pub data: Value,
}

/// Reserved v1.1 contract for produce macro orchestration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProduceSnapshot {
    pub active: bool,
    pub scenario: Option<String>,
    pub character_id: Option<String>,
    pub step_number: Option<i32>,
    pub stamina: Option<i32>,
    pub max_stamina: Option<i32>,
    pub p_point: Option<i32>,
    pub raw: Value,
}

/// Reserved v1.1 contract for full-information exam state fed straight into `gakumas-engine::seedlock`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamSnapshot {
    pub active: bool,
    pub turn: Option<i32>,
    pub limit_turn: Option<i32>,
    pub score: Option<i64>,
    pub opening_json: Option<Value>,
    pub hand: Value,
    pub drinks: Value,
}
