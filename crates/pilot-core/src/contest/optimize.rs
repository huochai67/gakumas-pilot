use std::sync::Arc;

use serde_json::{json, Value};

use super::formation;
use crate::{PilotEngine, PilotError, PilotResult};

const RESOLVE_PAIRS_CHUNK_SIZE: usize = 512;
const RESOLVE_PAIRS_TIMEOUT_MS: u64 = 15_000;

impl PilotEngine {
    async fn resolve_shortlisted_pairs(
        &self,
        pairs_needed: &[(String, Option<String>)],
        allow_inferred: bool,
    ) -> PilotResult<Vec<Value>> {
        let total = pairs_needed.len();
        let _ = self.report_progress(json!({
            "phase": "resolving_pairs",
            "label": format!("解析主副记忆策略 (0/{total})"),
            "done": 0,
            "total": total,
        }));
        let mut resolved_all: Vec<Value> = Vec::with_capacity(total);
        for chunk in pairs_needed.chunks(RESOLVE_PAIRS_CHUNK_SIZE) {
            if self.is_cancelled() {
                return Err(PilotError::Cancelled);
            }
            let payload_pairs: Vec<Value> = chunk
                .iter()
                .map(|(main_id, sub_id)| {
                    json!({
                        "mainMemoryId": main_id,
                        "subMemoryId": sub_id,
                    })
                })
                .collect();
            match self
                .call(
                    "pvp_resolve_pairs",
                    json!({ "pairs": payload_pairs }),
                    RESOLVE_PAIRS_TIMEOUT_MS,
                    false,
                    "contest_optimize",
                )
                .await
            {
                Ok(resp) => {
                    let rows = resp["pairs"].as_array().ok_or_else(|| {
                        PilotError::Solver("pvp_resolve_pairs 返回格式无效".into())
                    })?;
                    resolved_all.extend(rows.iter().cloned());
                    let _ = self.report_progress(json!({
                        "phase": "resolving_pairs",
                        "label": format!("解析主副记忆策略 ({}/{total})", resolved_all.len()),
                        "done": resolved_all.len(),
                        "total": total,
                    }));
                }
                Err(PilotError::BridgeRemote { message, .. })
                    if message.contains("unknown bridge method: pvp_resolve_pairs") =>
                {
                    if allow_inferred {
                        break;
                    }
                    return Err(PilotError::Solver(
                        "当前游戏桥不支持主副记忆组合策略解析 (pvp_resolve_pairs)，请更新 GakumasPilotBridge.dll 并重启游戏".into(),
                    ));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(resolved_all)
    }

    pub async fn optimize_contest_in_task(
        &self,
        revision: Option<&str>,
        options: Value,
    ) -> PilotResult<Value> {
        if self.is_cancelled() {
            return Err(PilotError::Cancelled);
        }
        let objective = formation::validate_live_options(&options)?;
        let _ = self.report_progress(json!({
            "phase": "reading",
            "label": "正在读取竞技场规则与记忆库",
            "done": 0,
            "total": 1,
        }));
        let require_top = objective == "rival_win_rate";
        let (current, _, snapshot) = self
            .live_contest(require_top, true, "contest_optimize")
            .await?;
        if let Some(expected) = revision {
            if current != expected {
                return Err(PilotError::Solver("阵容或规则已变化，请重新计算".into()));
            }
        }
        if self.is_cancelled() {
            return Err(PilotError::Cancelled);
        }

        let allow_inferred = options["allowInferredStrategy"].as_bool().unwrap_or(false);
        let mut request = match options {
            Value::Object(map) => Value::Object(map),
            Value::Null => json!({}),
            _ => unreachable!("validated by validate_live_options"),
        };
        request["mode"] = json!("optimize_formation");
        if request.get("seed").is_none() || request["seed"].is_null() {
            request["seed"] = json!(fastrand::u32(..));
        }
        request["snapshot"] = snapshot;

        // Stage 1 pre-screen to determine only the shortlisted (main, sub) pairs needing native strategy.
        let manager = Arc::clone(self.master());
        let req_for_shortlist = request.clone();
        let pairs_needed = tokio::task::spawn_blocking(move || {
            formation::shortlist_pairs_for_live(&manager, &req_for_shortlist)
        })
        .await
        .map_err(|e| PilotError::Solver(format!("contest shortlist worker: {e}")))??;

        if self.is_cancelled() {
            return Err(PilotError::Cancelled);
        }

        if !pairs_needed.is_empty() {
            let resolved_all = self
                .resolve_shortlisted_pairs(&pairs_needed, allow_inferred)
                .await?;
            if !resolved_all.is_empty() {
                if let Some(existing) =
                    request.get_mut("pairStrategies").and_then(Value::as_array_mut)
                {
                    existing.extend(resolved_all);
                } else {
                    request["pairStrategies"] = Value::Array(resolved_all);
                }
            }
        }

        self.contest_in_task(request).await
    }
}
