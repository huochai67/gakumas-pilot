use std::collections::HashSet;
use std::time::{Duration, Instant};

use pilot_protocol::{BridgeEvent, BridgeEventKind};
use serde_json::{json, Value};
use tokio::sync::broadcast;

use super::formation;
use crate::{PilotEngine, PilotError, PilotResult};

const APPLY_RPC_TIMEOUT_MS: u64 = 15_000;
// Exceeds the bridge's 20s apply deadline so late bridge errors/timeouts are not dropped.
const APPLY_EVENT_TIMEOUT: Duration = Duration::from_secs(25);
const APPLY_VERIFY_TIMEOUT: Duration = Duration::from_secs(6);
const APPLY_EVENT_POLL_SLICE: Duration = Duration::from_millis(300);
const APPLY_VERIFY_WAIT_MS: u64 = 250;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ApplySlot {
    pub(super) main_memory_id: String,
    pub(super) sub_memory_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ApplyStage {
    pub(super) stage: i32,
    pub(super) slots: Vec<Option<ApplySlot>>,
}

#[derive(Debug, Clone)]
pub(super) struct ApplyFormationPlan {
    pub(super) stages: Vec<ApplyStage>,
    pub(super) expected_config_id: Option<String>,
    pub(super) expected_master_hash: Option<String>,
}

pub(super) fn normalize_apply_request(raw: &Value) -> PilotResult<ApplyFormationPlan> {
    let obj = raw
        .as_object()
        .ok_or_else(|| PilotError::Solver("应用编成请求必须是 JSON 对象".into()))?;

    // Accept either `{ stages: [...] }`, `{ formation: { stages: [...] } }`, or a full
    // `optimize_formation` response `{ recommended: { stages: [...] }, configId, masterHash }`.
    let stages_val = obj
        .get("stages")
        .or_else(|| obj.get("formation").and_then(|f| f.get("stages")))
        .or_else(|| obj.get("recommended").and_then(|r| r.get("stages")))
        .and_then(Value::as_array)
        .ok_or_else(|| PilotError::Solver("应用编成缺少 stages 列表".into()))?;

    let stage_count = stages_val.len();
    if !matches!(stage_count, 1 | 3) {
        return Err(PilotError::Solver(format!(
            "应用编成舞台数量无效（期望 1 或 3，实际 {stage_count}）"
        )));
    }

    let mut ordered: Vec<Option<ApplyStage>> = vec![None; stage_count];
    let mut used_memories: HashSet<String> = HashSet::new();

    for item in stages_val {
        let st_obj = item
            .as_object()
            .ok_or_else(|| PilotError::Solver("stages 每一项必须是对象".into()))?;
        let stage_num = st_obj
            .get("stage")
            .and_then(Value::as_i64)
            .and_then(|v| i32::try_from(v).ok())
            .ok_or_else(|| PilotError::Solver("舞台缺少有效的 stage 编号".into()))?;
        if stage_num < 1 || stage_num as usize > stage_count {
            return Err(PilotError::Solver(format!("舞台编号越界: {stage_num}")));
        }
        let idx = (stage_num - 1) as usize;
        if ordered[idx].is_some() {
            return Err(PilotError::Solver(format!("重复的舞台编号: {stage_num}")));
        }
        let slots_arr = st_obj
            .get("slots")
            .and_then(Value::as_array)
            .ok_or_else(|| PilotError::Solver(format!("舞台 {stage_num} 缺少 slots 数组")))?;
        if slots_arr.is_empty() || slots_arr.len() > formation::POSITIONS {
            return Err(PilotError::Solver(format!(
                "舞台 {stage_num} 的 slots 数量无效: {}",
                slots_arr.len()
            )));
        }

        let mut slots = Vec::with_capacity(slots_arr.len());
        let mut populated = 0usize;
        for (pos, slot_val) in slots_arr.iter().enumerate() {
            if slot_val.is_null() {
                slots.push(None);
                continue;
            }
            let slot_obj = slot_val.as_object().ok_or_else(|| {
                PilotError::Solver(format!(
                    "舞台 {stage_num} 位置 {} 格式无效（必须为对象或 null）",
                    pos + 1
                ))
            })?;
            let main_id = slot_obj
                .get("mainMemoryId")
                .and_then(Value::as_str)
                .or_else(|| {
                    slot_obj
                        .get("main")
                        .and_then(|m| m.get("memoryId"))
                        .and_then(Value::as_str)
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    PilotError::Solver(format!(
                        "舞台 {stage_num} 位置 {} 缺少主记忆 ID",
                        pos + 1
                    ))
                })?
                .to_owned();
            if !used_memories.insert(main_id.clone()) {
                return Err(PilotError::Solver(format!(
                    "编成中存在重复的物理记忆: {main_id}"
                )));
            }

            let sub_id = match slot_obj.get("subMemoryId") {
                Some(Value::Null) => None,
                Some(Value::String(s)) => {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_owned())
                    }
                }
                Some(_) => {
                    return Err(PilotError::Solver(format!(
                        "舞台 {stage_num} 位置 {} 的 subMemoryId 必须是字符串或 null",
                        pos + 1
                    )));
                }
                None => match slot_obj.get("sub") {
                    None | Some(Value::Null) => None,
                    Some(sub_obj) => {
                        let id = sub_obj
                            .get("memoryId")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .ok_or_else(|| {
                                PilotError::Solver(format!(
                                    "舞台 {stage_num} 位置 {} 缺少副记忆 ID",
                                    pos + 1
                                ))
                            })?;
                        Some(id.to_owned())
                    }
                },
            };
            if let Some(ref sid) = sub_id {
                if !used_memories.insert(sid.clone()) {
                    return Err(PilotError::Solver(format!(
                        "编成中存在重复的物理记忆: {sid}"
                    )));
                }
            }
            populated += 1;
            slots.push(Some(ApplySlot {
                main_memory_id: main_id,
                sub_memory_id: sub_id,
            }));
        }

        if populated == 0 {
            return Err(PilotError::Solver(format!(
                "舞台 {stage_num} 至少需要配置 1 个主记忆"
            )));
        }
        ordered[idx] = Some(ApplyStage {
            stage: stage_num,
            slots,
        });
    }

    let opt_str = |keys: &[&str]| -> PilotResult<Option<String>> {
        let mut found = None;
        for k in keys {
            match obj.get(*k) {
                None | Some(Value::Null) => {}
                Some(Value::String(s)) => {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() && found.is_none() {
                        found = Some(trimmed.to_owned());
                    }
                }
                Some(_) => {
                    return Err(PilotError::Solver(format!(
                        "{k} 必须是字符串或 null"
                    )));
                }
            }
        }
        Ok(found)
    };

    Ok(ApplyFormationPlan {
        stages: ordered.into_iter().map(Option::unwrap).collect(),
        expected_config_id: opt_str(&["expectedConfigId", "configId"])?,
        expected_master_hash: opt_str(&["expectedMasterHash", "masterHash"])?,
    })
}

pub(super) fn live_teams_match(teams_val: &Value, expected: &[ApplyStage]) -> bool {
    let Some(teams) = teams_val.as_array() else {
        return false;
    };
    if teams.len() != expected.len() {
        return false;
    }
    for exp_stage in expected {
        let Some(team) = teams
            .iter()
            .find(|t| t["stage"].as_i64() == Some(i64::from(exp_stage.stage)))
        else {
            return false;
        };
        let Some(live_slots) = team["slots"].as_array() else {
            return false;
        };
        let slot_count = live_slots.len().max(exp_stage.slots.len());
        for pos in 0..slot_count {
            let live_slot = live_slots.get(pos).filter(|v| !v.is_null());
            let want = exp_stage.slots.get(pos).and_then(Option::as_ref);
            match (live_slot, want) {
                (None, None) => {}
                (Some(live_slot), Some(exp_slot)) => {
                    let cur_main = live_slot["main"]["memoryId"].as_str().unwrap_or("");
                    let cur_sub = live_slot["sub"]["memoryId"]
                        .as_str()
                        .filter(|s| !s.is_empty());
                    if cur_main != exp_slot.main_memory_id
                        || cur_sub != exp_slot.sub_memory_id.as_deref()
                    {
                        return false;
                    }
                }
                _ => return false,
            }
        }
    }
    true
}

fn apply_result_json(
    applied: bool,
    already_matched: bool,
    revision: String,
    screen_state: String,
    previous_power: i64,
    own_power: i64,
    stages: &[ApplyStage],
) -> Value {
    json!({
        "ok": true,
        "applied": applied,
        "alreadyMatched": already_matched,
        "verified": true,
        "revision": revision,
        "screenState": screen_state,
        "previousPower": previous_power,
        "ownPower": own_power,
        "stages": apply_stages_json(stages),
    })
}

fn apply_stages_json(stages: &[ApplyStage]) -> Value {
    Value::Array(
        stages
            .iter()
            .map(|st| {
                let slots: Vec<Value> = st
                    .slots
                    .iter()
                    .map(|slot| match slot {
                        None => Value::Null,
                        Some(s) => json!({
                            "mainMemoryId": s.main_memory_id,
                            "subMemoryId": s.sub_memory_id,
                        }),
                    })
                    .collect();
                json!({
                    "stage": st.stage,
                    "slots": slots,
                })
            })
            .collect(),
    )
}

impl PilotEngine {
    fn record_apply_incident(&self, step: &str, params: Value, code: &str, message: &str) {
        let cur = self.state_store().current();
        let _ = self.tracer().record_step(
            "contest_apply",
            step,
            params,
            false,
            0,
            &cur,
            Some(code.into()),
            message.to_string(),
        );
        let _ = self.tracer().record_incident(
            &format!("{step} failed: {message}"),
            &self.state_store().recent_snapshots(),
            &self.state_store().recent_events(),
            None,
        );
    }

    async fn verify_applied_once(
        &self,
        plan: &ApplyFormationPlan,
        before_power: i64,
        allow_cancelled: bool,
    ) -> PilotResult<Option<Value>> {
        match self
            .live_contest_inner(false, false, "contest_apply", !allow_cancelled)
            .await
        {
            Ok((after_rev, after_screen, after_snap)) => {
                if live_teams_match(&after_snap["own"]["teams"], &plan.stages) {
                    let after_power = after_snap["own"]["power"].as_i64().unwrap_or(0);
                    return Ok(Some(apply_result_json(
                        true,
                        false,
                        after_rev,
                        after_screen,
                        before_power,
                        after_power,
                        &plan.stages,
                    )));
                }
                Ok(None)
            }
            Err(e @ PilotError::BridgeDisconnected(_)) => Err(e),
            Err(PilotError::Cancelled) => Err(PilotError::Cancelled),
            Err(_) => Ok(None),
        }
    }

    async fn settle_dispatched_apply_on_cancel(
        &self,
        plan: &ApplyFormationPlan,
        before_power: i64,
        phase: &str,
    ) -> PilotResult<Value> {
        if self.state_store().current().error_sheet_active == Some(true) {
            let msg = "应用编成期间出现游戏通信错误弹窗，请在游戏内核对编成，切勿重复提交";
            self.record_apply_incident(
                "pvp_apply_verify",
                json!({ "phase": phase, "reason": "error_sheet_after_cancel" }),
                "APPLY_ERROR_SHEET",
                msg,
            );
            return Err(PilotError::Solver(msg.into()));
        }
        match self.verify_applied_once(plan, before_power, true).await {
            Ok(Some(verified)) => Ok(verified),
            Ok(None) => {
                let msg = "应用编成请求已提交后被取消，未能核实游戏内编成是否已更新，请在游戏内手动核对，切勿重复提交";
                self.record_apply_incident(
                    "pvp_apply_verify",
                    json!({ "phase": phase, "reason": "cancelled_after_dispatch" }),
                    "APPLY_UNVERIFIED_AFTER_CANCEL",
                    msg,
                );
                Err(PilotError::Solver(msg.into()))
            }
            Err(e @ PilotError::BridgeDisconnected(_)) => {
                self.record_apply_incident(
                    "pvp_apply_verify",
                    json!({ "phase": phase, "reason": "disconnected_after_cancel" }),
                    e.code(),
                    &e.to_string(),
                );
                Err(e)
            }
            Err(e) => {
                let msg = format!(
                    "应用编成请求已提交后被取消，未能核实游戏内编成（{e}），请在游戏内手动核对，切勿重复提交"
                );
                self.record_apply_incident(
                    "pvp_apply_verify",
                    json!({ "phase": phase, "reason": "cancelled_after_dispatch_error" }),
                    "APPLY_UNVERIFIED_AFTER_CANCEL",
                    &msg,
                );
                Err(PilotError::Solver(msg))
            }
        }
    }

    async fn wait_for_apply_receipt(
        &self,
        events: &mut broadcast::Receiver<BridgeEvent>,
        req_id: &str,
        plan: &ApplyFormationPlan,
        before_power: i64,
    ) -> PilotResult<Option<Value>> {
        let deadline = Instant::now() + APPLY_EVENT_TIMEOUT;
        loop {
            let cancel_wake = self.cancel_notified();
            tokio::pin!(cancel_wake);
            cancel_wake.as_mut().enable();
            if self.is_cancelled() {
                return self
                    .settle_dispatched_apply_on_cancel(plan, before_power, "wait_event")
                    .await
                    .map(Some);
            }
            let st = self.state_store().current();
            if st.error_sheet_active == Some(true) {
                let msg = "应用编成期间出现游戏通信错误弹窗，请在游戏内核对编成，切勿重复提交";
                self.record_apply_incident(
                    "pvp_apply_wait",
                    json!({ "requestId": req_id, "reason": "error_sheet" }),
                    "APPLY_ERROR_SHEET",
                    msg,
                );
                return Err(PilotError::Solver(msg.into()));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            let wait = remaining.min(APPLY_EVENT_POLL_SLICE);
            tokio::select! {
                biased;
                _ = &mut cancel_wake => continue,
                recv = tokio::time::timeout(wait, events.recv()) => match recv {
                    Ok(Ok(ev)) => {
                        if ev.kind == BridgeEventKind::PvpFormationApplied
                            && (req_id.is_empty()
                                || ev.payload["requestId"].as_str() == Some(req_id))
                        {
                            if ev.payload["ok"].as_bool() == Some(true) {
                                return Ok(None);
                            }
                            let err = ev.payload["error"]
                                .as_str()
                                .unwrap_or("游戏服务端拒绝更新编成");
                            let msg = format!("应用编成失败：{err}");
                            self.record_apply_incident(
                                "pvp_apply_wait",
                                json!({ "requestId": req_id, "error": err }),
                                "APPLY_SERVER_REJECTED",
                                &msg,
                            );
                            return Err(PilotError::Solver(msg));
                        }
                        if ev.kind == BridgeEventKind::ErrorSheet
                            && ev.payload["active"].as_bool() == Some(true)
                        {
                            let msg = "应用编成期间出现游戏通信错误弹窗，请在游戏内核对编成，切勿重复提交";
                            self.record_apply_incident(
                                "pvp_apply_wait",
                                json!({ "requestId": req_id, "reason": "error_sheet_event" }),
                                "APPLY_ERROR_SHEET",
                                msg,
                            );
                            return Err(PilotError::Solver(msg.into()));
                        }
                    }
                    Ok(Err(broadcast::error::RecvError::Lagged(skipped))) => {
                        if self.state_store().current().error_sheet_active == Some(true) {
                            let msg = "应用编成期间出现游戏通信错误弹窗，请在游戏内核对编成，切勿重复提交";
                            self.record_apply_incident(
                                "pvp_apply_wait",
                                json!({ "requestId": req_id, "skipped": skipped, "reason": "error_sheet_after_lag" }),
                                "APPLY_ERROR_SHEET",
                                msg,
                            );
                            return Err(PilotError::Solver(msg.into()));
                        }
                        match self.verify_applied_once(plan, before_power, false).await {
                            Ok(Some(verified)) => return Ok(Some(verified)),
                            Ok(None) => {
                                let _ = self.tracer().record_step(
                                    "contest_apply",
                                    "pvp_apply_wait_lagged",
                                    json!({ "requestId": req_id, "skipped": skipped }),
                                    true,
                                    0,
                                    &self.state_store().current(),
                                    None,
                                    format!("event stream lagged by {skipped}; re-read did not match yet"),
                                );
                            }
                            Err(PilotError::Cancelled) => {
                                return self
                                    .settle_dispatched_apply_on_cancel(
                                        plan,
                                        before_power,
                                        "wait_event_lagged",
                                    )
                                    .await
                                    .map(Some);
                            }
                            Err(e @ PilotError::BridgeDisconnected(_)) => {
                                self.record_apply_incident(
                                    "pvp_apply_wait",
                                    json!({ "requestId": req_id, "skipped": skipped, "reason": "disconnected_after_lag" }),
                                    e.code(),
                                    &e.to_string(),
                                );
                                return Err(e);
                            }
                            Err(e) => return Err(e),
                        }
                    }
                    Err(_) => {}
                    Ok(Err(broadcast::error::RecvError::Closed)) => {
                        let msg = "应用编成期间游戏连接中断，请手动核对游戏内编成";
                        self.record_apply_incident(
                            "pvp_apply_wait",
                            json!({ "requestId": req_id, "reason": "event_channel_closed" }),
                            "BRIDGE_DISCONNECTED",
                            msg,
                        );
                        return Err(PilotError::BridgeDisconnected(msg.into()));
                    }
                }
            }
        }
    }

    async fn verify_applied_until_deadline(
        &self,
        plan: &ApplyFormationPlan,
        before_power: i64,
    ) -> PilotResult<Value> {
        // Verify the business result against a fresh live lineup read before reporting success.
        let verify_deadline = Instant::now() + APPLY_VERIFY_TIMEOUT;
        loop {
            if self.is_cancelled() {
                return self
                    .settle_dispatched_apply_on_cancel(plan, before_power, "verify")
                    .await;
            }
            let st = self.state_store().current();
            if st.error_sheet_active == Some(true) {
                let msg = "应用编成后检测到通信错误弹窗，请在游戏内手动核对，切勿重复提交";
                self.record_apply_incident(
                    "pvp_apply_verify",
                    json!({ "reason": "error_sheet" }),
                    "APPLY_ERROR_SHEET",
                    msg,
                );
                return Err(PilotError::Solver(msg.into()));
            }
            match self.verify_applied_once(plan, before_power, false).await {
                Ok(Some(verified)) => return Ok(verified),
                Ok(None) => {}
                Err(PilotError::Cancelled) => {
                    return self
                        .settle_dispatched_apply_on_cancel(plan, before_power, "verify")
                        .await;
                }
                Err(e @ PilotError::BridgeDisconnected(_)) => {
                    self.record_apply_incident(
                        "pvp_apply_verify",
                        json!({ "reason": "bridge_disconnected" }),
                        e.code(),
                        &e.to_string(),
                    );
                    return Err(e);
                }
                Err(e) => {
                    self.record_apply_incident(
                        "pvp_apply_verify",
                        json!({ "reason": "verify_error" }),
                        e.code(),
                        &e.to_string(),
                    );
                    return Err(e);
                }
            }
            let remaining = verify_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let msg = "未能核实游戏内编成已更新为目标编成，请在游戏内手动核对，切勿重复提交";
                self.record_apply_incident(
                    "pvp_apply_verify",
                    json!({ "reason": "verify_timeout" }),
                    "APPLY_VERIFY_TIMEOUT",
                    msg,
                );
                return Err(PilotError::Solver(msg.into()));
            }
            let wait_ms =
                (remaining.as_millis().min(u128::from(APPLY_VERIFY_WAIT_MS)) as u64).max(1);
            match self.wait_change(wait_ms).await {
                Ok(_) => {}
                Err(PilotError::Cancelled) => {
                    return self
                        .settle_dispatched_apply_on_cancel(plan, before_power, "verify_wait")
                        .await;
                }
                Err(e @ PilotError::BridgeDisconnected(_)) => {
                    self.record_apply_incident(
                        "pvp_apply_verify",
                        json!({ "reason": "event_channel_closed" }),
                        e.code(),
                        &e.to_string(),
                    );
                    return Err(e);
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub async fn apply_contest_formation_in_task(&self, request: Value) -> PilotResult<Value> {
        if self.is_cancelled() {
            return Err(PilotError::Cancelled);
        }
        let plan = normalize_apply_request(&request)?;
        let (before_rev, screen_state, before_snap) =
            self.live_contest(false, false, "contest_apply").await?;

        let live_config_id = before_snap["rules"]["configId"].as_str().unwrap_or("");
        let live_master_hash = before_snap["rules"]["masterHash"].as_str().unwrap_or("");
        if let Some(ref exp) = plan.expected_config_id {
            if !live_config_id.is_empty() && live_config_id != exp {
                return Err(PilotError::Solver(
                    "当前赛季规则已变化，请重新计算最优编成后再应用".into(),
                ));
            }
        }
        if let Some(ref exp) = plan.expected_master_hash {
            if !live_master_hash.is_empty() && live_master_hash != exp {
                return Err(PilotError::Solver(
                    "游戏数据版本已更新，请重新计算最优编成后再应用".into(),
                ));
            }
        }

        let before_power = before_snap["own"]["power"].as_i64().unwrap_or(0);
        if live_teams_match(&before_snap["own"]["teams"], &plan.stages) {
            return Ok(apply_result_json(
                false,
                true,
                before_rev,
                screen_state,
                before_power,
                before_power,
                &plan.stages,
            ));
        }

        let stages_json = apply_stages_json(&plan.stages);
        let mut payload = json!({
            "expectedLayer": "(none)",
            "stages": stages_json,
        });
        if !live_config_id.is_empty() {
            payload["expectedConfigId"] = json!(live_config_id);
        } else if let Some(ref exp) = plan.expected_config_id {
            payload["expectedConfigId"] = json!(exp);
        }
        if !live_master_hash.is_empty() {
            payload["expectedMasterHash"] = json!(live_master_hash);
        } else if let Some(ref exp) = plan.expected_master_hash {
            payload["expectedMasterHash"] = json!(exp);
        }

        let mut events = self.backend().subscribe_events();
        let resp = match self
            .call(
                "pvp_apply_formation",
                payload,
                APPLY_RPC_TIMEOUT_MS,
                false,
                "contest_apply",
            )
            .await
        {
            Ok(v) => v,
            Err(PilotError::BridgeRemote { message, .. })
                if message.contains("unknown bridge method: pvp_apply_formation") =>
            {
                return Err(PilotError::Solver(
                    "当前游戏桥不支持自动应用编成 (pvp_apply_formation)，请更新 GakumasPilotBridge.dll 并重启游戏".into(),
                ));
            }
            Err(e) => return Err(e),
        };

        let status = resp["status"].as_str().unwrap_or("");
        let msg = resp["message"].as_str().unwrap_or("未知错误");
        match status {
            "completed" => {}
            "requested" => {
                let req_id = resp["requestId"].as_str().unwrap_or("");
                if let Some(verified) = self
                    .wait_for_apply_receipt(&mut events, req_id, &plan, before_power)
                    .await?
                {
                    return Ok(verified);
                }
            }
            "blocked" | "unavailable" | "failed" => {
                return Err(PilotError::Solver(format!("应用编成未执行：{msg}")));
            }
            other => {
                return Err(PilotError::Solver(format!(
                    "应用编成返回未知状态 `{other}`：{msg}"
                )));
            }
        }

        self.verify_applied_until_deadline(&plan, before_power)
            .await
    }
}
