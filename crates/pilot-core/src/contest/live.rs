use std::hash::{DefaultHasher, Hash, Hasher};

use pilot_protocol::{ContestRivalDto, ContestStageDto, ContestStateDto, PvpSnapshot};
use serde_json::{json, Value};

use crate::{PilotEngine, PilotError, PilotResult};

pub(super) fn contest_revision(user_id: &Option<String>, value: &Value) -> String {
    let mut hash = DefaultHasher::new();
    let own = &value["own"];
    // Hash active lineup & rules independent of whether `own.memories` was requested,
    // so `contest_state` (lightweight) and `optimize_contest_in_task` (with inventory)
    // share the exact same revision for unchanged rules/teams/rivals.
    (
        user_id,
        &value["rules"],
        &own["power"],
        &own["conversions"],
        &own["teams"],
        &own["supportBonusPermyriad"],
        &own["allowSameCharacter"],
        &value["rivals"],
    )
        .hash(&mut hash);
    format!("{:016x}", hash.finish())
}

impl PilotEngine {
    pub(super) async fn live_contest(
        &self,
        require_top: bool,
        include_memories: bool,
        source: &str,
    ) -> PilotResult<(String, String, Value)> {
        self.live_contest_inner(require_top, include_memories, source, true)
            .await
    }

    pub(super) async fn live_contest_inner(
        &self,
        require_top: bool,
        include_memories: bool,
        source: &str,
        honor_cancel: bool,
    ) -> PilotResult<(String, String, Value)> {
        if !self.backend().is_connected() {
            return Err(PilotError::BridgeDisconnected(
                "not connected to game bridge".into(),
            ));
        }
        let state = self.state_store().current();
        let screen_ok = match state.screen_state.as_deref() {
            Some("PvpRateTop") => true,
            Some("PvpRateUnitEdit") if !require_top => true,
            _ => false,
        };
        if !screen_ok
            || state.loading != Some(false)
            || state.layers_active != Some(false)
            || state.error_sheet_active == Some(true)
            || state.adv_active == Some(true)
        {
            let msg = if require_top {
                "请打开竞技场对手列表并关闭弹窗"
            } else {
                "请打开竞技场首页或编成页面并关闭弹窗"
            };
            return Err(PilotError::Solver(msg.into()));
        }
        let screen_state = state.screen_state.clone().unwrap_or_default();
        let params = if include_memories {
            json!({"includeLineups": true, "includeMemories": true})
        } else {
            json!({"includeLineups": true})
        };
        let timeout_ms = if include_memories { 10_000 } else { 3000 };
        let value = if honor_cancel {
            self.call("pvp_state", params, timeout_ms, false, source)
                .await?
        } else {
            self.call_readonly_post_cancel("pvp_state", params, timeout_ms, source)
                .await?
        };
        let revision = contest_revision(&state.user_id, &value);
        Ok((revision, screen_state, value))
    }

    pub async fn contest_state(&self) -> PilotResult<ContestStateDto> {
        let (revision, screen_state, value) = self.live_contest(false, false, "telemetry").await?;
        let live: PvpSnapshot = serde_json::from_value(value)?;
        let snapshot = live.contest;
        let (Some(rules), Some(own), None) = (snapshot.rules, snapshot.own, snapshot.battle) else {
            return Err(PilotError::Solver("尚未取得赛前阵容和规则".into()));
        };
        let complete = |teams: &[engine_contest::model::PvpTeam]| {
            teams.len() == rules.stages.len()
                && teams.iter().all(|team| team.slots.iter().any(Option::is_some))
        };
        let is_top = screen_state == "PvpRateTop";
        let need_rivals = is_top && live.remaining_challenges > 0;
        if rules.stages.is_empty()
            || (is_top && (!complete(&own.teams) || (need_rivals && snapshot.rivals.is_empty())))
            || (!is_top && own.teams.len() != rules.stages.len())
        {
            return Err(PilotError::Solver("正在等待舞台和双方阵容".into()));
        }
        let mut rivals = Vec::<ContestRivalDto>::with_capacity(snapshot.rivals.len());
        for rival in snapshot.rivals {
            let r = rival.opponent;
            if !matches!(r.slot.as_str(), "high" | "middle" | "low")
                || rivals.iter().any(|other| other.slot == r.slot)
                || !r.teams.as_deref().is_some_and(complete)
            {
                return Err(PilotError::Solver("对手阵容不完整".into()));
            }
            rivals.push(ContestRivalDto {
                slot: r.slot,
                name: r.name,
                power: r.power,
            });
        }
        let mut stage_details: Vec<ContestStageDto> = rules
            .stages
            .into_iter()
            .map(|s| ContestStageDto {
                stage: s.stage,
                unlocked_slots: s.unlocked_slots,
                plan_type: s.plan_type,
                turn: s.turn,
                vocal: s.vocal,
                dance: s.dance,
                visual: s.visual,
            })
            .collect();
        stage_details.sort_by_key(|s| s.stage);
        let stages = stage_details.iter().map(|s| s.stage).collect();
        Ok(ContestStateDto {
            revision,
            screen_state,
            remaining_challenges: live.remaining_challenges,
            rank: live.rank,
            rate: live.rate,
            own_power: own.power,
            allow_same_character: own.allow_same_character,
            stages,
            stage_details,
            rivals,
        })
    }

    pub async fn estimate_contest_in_task(
        &self,
        revision: &str,
        samples: u32,
    ) -> PilotResult<Value> {
        let (current, _, snapshot) = self.live_contest(true, false, "contest").await?;
        if current != revision {
            return Err(PilotError::Solver("阵容或规则已变化，请重新估算".into()));
        }
        if snapshot["rivals"]
            .as_array()
            .is_none_or(|rows| rows.is_empty())
        {
            return Err(PilotError::Solver("当前没有可估算的对手".into()));
        }
        let mut request =
            json!({"mode": "simulate", "seed": fastrand::u32(..), "samples": samples});
        request["snapshot"] = snapshot;
        self.contest_in_task(request).await
    }
}
