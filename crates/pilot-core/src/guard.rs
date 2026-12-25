use pilot_protocol::GameSnapshot;
use serde_json::Value;

use crate::config::SafetyConfig;
use crate::error::{PilotError, PilotResult};

const JEWEL_KEYWORDS: &[&str] = &[
    "ジュエル",
    "有償",
    "課金",
    "jewel",
    "paid",
    "purchase_jewel",
    "recover_ap_jewel",
];

const DESTRUCTIVE_KEYWORDS: &[&str] = &[
    "リタイア",
    "破棄",
    "削除",
    "retire",
    "discard",
    "delete_save",
    "abandon",
];

/// Every mutating call passes through `SafetyGuard::check` before reaching `GameBackend`.
#[derive(Debug, Clone)]
pub struct ActionRequest<'a> {
    pub method: &'a str,
    pub params: &'a Value,
    pub confirm_danger: bool,
    pub is_recovery_action: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafetyDecision {
    Allow,
    Block { reason: String },
}

pub struct SafetyGuard {
    cfg: SafetyConfig,
}

impl SafetyGuard {
    pub fn new(cfg: SafetyConfig) -> Self {
        Self { cfg }
    }

    pub fn config(&self) -> &SafetyConfig {
        &self.cfg
    }

    /// Evaluate whether `req` is permitted given the latest `GameSnapshot`.
    /// This layer cannot be bypassed by Lua scripts or default CLI calls.
    pub fn check(&self, req: &ActionRequest<'_>, state: &GameSnapshot) -> SafetyDecision {
        // Read-only methods are always safe.
        if is_read_only_method(req.method) {
            return SafetyDecision::Allow;
        }

        // 1. Block non-recovery writes while ErrorSheet is active so we never click behind modals.
        if state.error_sheet_active == Some(true) && !req.is_recovery_action {
            return SafetyDecision::Block {
                reason: "ErrorSheet is active; only error recovery actions are allowed".into(),
            };
        }

        // 2. Block dangerous jewel spending unless explicitly confirmed.
        // Navigation-only calls (`screen_goto`, `shop_enter`, `exchange_enter`) do not spend jewels.
        if self.cfg.block_jewel_spend && !req.confirm_danger {
            if is_jewel_spend_method(req.method, req.params) {
                return SafetyDecision::Block {
                    reason: format!(
                        "method `{}` may consume jewels (pass confirm_danger=true or allow free pack only)",
                        req.method
                    ),
                };
            }
            if !is_navigation_only_method(req.method)
                && contains_any_keyword(req.params, JEWEL_KEYWORDS)
            {
                return SafetyDecision::Block {
                    reason: "target path/parameters contain blocked jewel/payment keyword".into(),
                };
            }
        }

        // 3. Block destructive / retire / discard actions unless explicitly confirmed.
        if self.cfg.block_destructive && !req.confirm_danger {
            if is_destructive_method(req.method) || is_tower_retire(req.method, req.params)
                || contains_any_keyword(req.params, DESTRUCTIVE_KEYWORDS)
            {
                return SafetyDecision::Block {
                    reason: format!(
                        "destructive action `{}` blocked by SafetyGuard",
                        req.method
                    ),
                };
            }
        }

        // 4. Protect deep sub-screens from direct `screen_goto home` crash.
        if req.method == "screen_goto" {
            let target = req
                .params
                .get("screen")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if target.eq_ignore_ascii_case("home")
                && state.screen.as_deref() == Some("support_detail")
            {
                return SafetyDecision::Block {
                    reason: "cannot screen_goto home directly from support_detail; press BackButton first".into(),
                };
            }
        }

        SafetyDecision::Allow
    }

    pub fn enforce(&self, req: &ActionRequest<'_>, state: &GameSnapshot) -> PilotResult<()> {
        match self.check(req, state) {
            SafetyDecision::Allow => Ok(()),
            SafetyDecision::Block { reason } => Err(PilotError::SafetyBlocked {
                method: req.method.to_string(),
                reason,
            }),
        }
    }
}

/// Side-effect-free bridge calls. Also the complete set exposed by `pilot.read`.
pub const READ_METHODS: &[&str] = &[
    "state", "account", "ap_recovery_state", "daily_state", "shop_list", "exchange_items", "mission_list", "achievement_list",
    "gift_list", "pvp_state", "pvp_resolve_pairs", "tower_state", "tower_progress", "club_state", "capsule_state", "support_list", "layout",
    "find", "screenshot", "produce_state", "produce_catalog", "produce_prepare_state",
    "produce_memory_candidates",
    "produce_schedule", "produce_options", "produce_event", "produce_reward", "produce_shop",
    "produce_outing", "produce_cards", "produce_drink_max", "produce_live_state", "exam_state", "exam_hand",
    "exam_forecast", "exam_result",
];

pub fn is_read_only_method(method: &str) -> bool {
    READ_METHODS.contains(&method)
}

pub fn is_tower_retire(method: &str, params: &Value) -> bool {
    method == "tower_action"
        && matches!(params["op"].as_str(), Some("request_retire" | "confirm_retire"))
}

fn is_navigation_only_method(method: &str) -> bool {
    matches!(
        method,
        "screen_goto"
            | "shop_enter"
            | "exchange_enter"
            | "pvp_enter"
            | "club_enter"
            | "capsule_enter"
            | "support_enter"
            | "produce_enter"
    )
}

fn is_jewel_spend_method(method: &str, params: &Value) -> bool {
    match method {
        "shop_buy_item" => {
            // A zero display price alone does not rule out a separate jewel cost.
            params.get("freeOnly").and_then(Value::as_bool) != Some(true)
                || params.get("price").is_some_and(|price| price.as_i64() != Some(0))
        }
        "gasha_draw" | "ap_recover_jewel" => true,
        _ => false,
    }
}

fn is_destructive_method(method: &str) -> bool {
    matches!(
        method,
        "produce_retire" | "produce_discard" | "account_delete"
    )
}

fn contains_any_keyword(val: &Value, keywords: &[&str]) -> bool {
    match val {
        Value::String(s) => {
            let lower = s.to_lowercase();
            keywords.iter().any(|kw| lower.contains(&kw.to_lowercase()))
        }
        Value::Array(arr) => arr.iter().any(|v| contains_any_keyword(v, keywords)),
        Value::Object(map) => map.values().any(|v| contains_any_keyword(v, keywords)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn blocks_jewel_spend_and_allows_free_pack() {
        let guard = SafetyGuard::new(SafetyConfig::default());
        let st = GameSnapshot::default();

        let paid = ActionRequest {
            method: "shop_buy_item",
            params: &json!({"name": "Starter Pack", "price": 500}),
            confirm_danger: false,
            is_recovery_action: false,
        };
        assert!(matches!(guard.check(&paid, &st), SafetyDecision::Block { .. }));

        let free = ActionRequest {
            method: "shop_buy_item",
            params: &json!({"name": "Weekly Free Pack", "freeOnly": true}),
            confirm_danger: false,
            is_recovery_action: false,
        };
        assert_eq!(guard.check(&free, &st), SafetyDecision::Allow);
        for params in [json!({"price": 0}), json!({"price": 20, "freeOnly": true})] {
            let ambiguous = ActionRequest { params: &params, ..free.clone() };
            assert!(matches!(guard.check(&ambiguous, &st), SafetyDecision::Block { .. }));
        }
    }

    #[test]
    fn blocks_click_on_retire_or_jewel_text() {
        let guard = SafetyGuard::new(SafetyConfig::default());
        let st = GameSnapshot::default();

        let retire = ActionRequest {
            method: "click_path",
            params: &json!({"path": "SheetRoot/Buttons/リタイアButton"}),
            confirm_danger: false,
            is_recovery_action: false,
        };
        assert!(matches!(guard.check(&retire, &st), SafetyDecision::Block { .. }));
    }

    #[test]
    fn blocks_writes_during_error_sheet_unless_recovery() {
        assert!(is_read_only_method("tower_state"));
        assert!(is_read_only_method("tower_progress"));
        assert!(is_read_only_method("pvp_resolve_pairs"));
        assert!(!is_read_only_method("pvp_apply_formation"));
        assert!(is_read_only_method("achievement_list"));
        assert!(is_read_only_method("ap_recovery_state"));
        assert!(!is_read_only_method("ap_recover_item"));
        assert!(is_read_only_method("produce_live_state"));
        assert!(!is_read_only_method("produce_live_action"));
        assert!(is_read_only_method("produce_memory_candidates"));
        assert!(!is_read_only_method("produce_formation"));
        assert!(!is_read_only_method("produce_shop_refresh"));
        assert!(!is_read_only_method("tower_action"));
        let guard = SafetyGuard::new(SafetyConfig::default());
        let st = GameSnapshot {
            error_sheet_active: Some(true),
            ..Default::default()
        };

        let shop_refresh = ActionRequest {
            method: "produce_shop_refresh",
            params: &json!({"expectedPrice": 50, "expectedPP": 200}),
            confirm_danger: false,
            is_recovery_action: false,
        };
        assert_eq!(
            guard.check(&shop_refresh, &GameSnapshot::default()),
            SafetyDecision::Allow
        );
        assert!(matches!(
            guard.check(&shop_refresh, &st),
            SafetyDecision::Block { .. }
        ));

        let normal = ActionRequest {
            method: "daily_collect_money",
            params: &json!({}),
            confirm_danger: false,
            is_recovery_action: false,
        };
        assert!(matches!(guard.check(&normal, &st), SafetyDecision::Block { .. }));

        let recovery = ActionRequest {
            method: "invoke_callback",
            params: &json!({"path": "Canvas/ErrorSheet(Clone)/Canvas/UIContentArea/SheetMoveRoot/SheetRoot/Buttons/ExecuteButton"}),
            confirm_danger: false,
            is_recovery_action: true,
        };
        assert_eq!(guard.check(&recovery, &st), SafetyDecision::Allow);
    }

    #[test]
    fn tower_retirement_is_guarded_at_both_steps() {
        let guard = SafetyGuard::new(SafetyConfig::default());
        for op in ["request_retire", "confirm_retire"] {
            let params = json!({"op":op});
            let mut req = ActionRequest {
                method: "tower_action", params: &params, confirm_danger: false, is_recovery_action: false,
            };
            assert!(matches!(guard.check(&req, &GameSnapshot::default()), SafetyDecision::Block { .. }));
            req.confirm_danger = true;
            assert_eq!(guard.check(&req, &GameSnapshot::default()), SafetyDecision::Allow);
            let error = GameSnapshot { error_sheet_active: Some(true), ..Default::default() };
            assert!(matches!(guard.check(&req, &error), SafetyDecision::Block { .. }));
        }
    }

    #[test]
    fn blocks_direct_home_jump_from_support_detail() {
        let guard = SafetyGuard::new(SafetyConfig::default());
        let st = GameSnapshot {
            screen: Some("support_detail".into()),
            ..Default::default()
        };
        let jump = ActionRequest {
            method: "screen_goto",
            params: &json!({"screen": "home"}),
            confirm_danger: false,
            is_recovery_action: false,
        };
        assert!(matches!(guard.check(&jump, &st), SafetyDecision::Block { .. }));
    }
}
