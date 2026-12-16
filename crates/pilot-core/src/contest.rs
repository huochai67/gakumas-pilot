use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use pilot_protocol::{ContestRivalDto, ContestStateDto, PvpSnapshot};
use serde_json::{json, Value};

use crate::{MasterManager, PilotEngine, PilotError, PilotResult};

impl PilotEngine {
    async fn live_contest(&self) -> PilotResult<(String, Value)> {
        let state = self.state_store().current();
        if state.screen_state.as_deref() != Some("PvpRateTop")
            || state.loading != Some(false)
            || state.layers_active != Some(false)
            || state.error_sheet_active == Some(true)
            || state.adv_active == Some(true)
        {
            return Err(PilotError::Solver("请打开竞技场首页并关闭弹窗".into()));
        }
        let value = self
            .call("pvp_state", json!({"includeLineups": true}), 3000, false, "telemetry")
            .await?;
        // Equal power doesn't imply equal decks. This is a local change detector, not an action guard.
        let mut hash = DefaultHasher::new();
        (state.user_id, &value["rules"], &value["own"], &value["rivals"]).hash(&mut hash);
        Ok((format!("{:016x}", hash.finish()), value))
    }

    pub async fn contest_state(&self) -> PilotResult<ContestStateDto> {
        let (revision, value) = self.live_contest().await?;
        let live: PvpSnapshot = serde_json::from_value(value)?;
        let snapshot = live.contest;
        let (Some(rules), Some(own), None) = (snapshot.rules, snapshot.own, snapshot.battle) else {
            return Err(PilotError::Solver("尚未取得赛前阵容和规则".into()));
        };
        let complete = |teams: &[engine_contest::model::PvpTeam]| {
            teams.len() == rules.stages.len()
                && teams.iter().all(|team| team.slots.iter().any(Option::is_some))
        };
        if rules.stages.is_empty() || !complete(&own.teams) || snapshot.rivals.is_empty() {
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
            rivals.push(ContestRivalDto { slot: r.slot, name: r.name, power: r.power });
        }
        Ok(ContestStateDto {
            revision,
            remaining_challenges: live.remaining_challenges,
            rank: live.rank,
            rate: live.rate,
            own_power: own.power,
            stages: rules.stages.into_iter().map(|s| s.stage).collect(),
            rivals,
        })
    }

    pub async fn estimate_contest_in_task(&self, revision: &str, samples: u32) -> PilotResult<Value> {
        let (current, snapshot) = self.live_contest().await?;
        if current != revision {
            return Err(PilotError::Solver("阵容或规则已变化，请重新估算".into()));
        }
        let mut request = json!({"mode": "simulate", "seed": fastrand::u32(..), "samples": samples});
        request["snapshot"] = snapshot;
        self.contest_in_task(request).await
    }
}

/// CPU-only: the worker receives neither a game backend nor a live exam session.
pub(crate) async fn run(
    manager: Arc<MasterManager>,
    request: Value,
    cancel: Arc<AtomicBool>,
) -> PilotResult<Value> {
    // spawn_blocking cannot be aborted. Also stop if the awaiting request is
    // dropped, even if the next task has already reset the shared stop flag.
    let caller = Arc::new(());
    let owner = Arc::downgrade(&caller);
    tokio::task::spawn_blocking(move || {
        let cancelled = || cancel.load(Ordering::Relaxed) || owner.strong_count() == 0;
        if cancelled() {
            return Err(PilotError::Cancelled);
        }
        let request = engine_contest::Input::new(request).map_err(PilotError::Solver)?;
        let master = manager.contest_master(request.master_hash().map_err(PilotError::Master)?)?;
        if cancelled() {
            return Err(PilotError::Cancelled);
        }
        let result = engine_contest::run(master, request, &cancelled);
        if cancelled() {
            return Err(PilotError::Cancelled);
        }
        result.map_err(PilotError::Solver)
    })
    .await
    .map_err(|e| PilotError::Solver(format!("contest worker: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HandoffMode, MockBackend, PilotConfig};

    #[tokio::test]
    async fn live_contest_rejects_stale_equal_power_teams_and_obstructed_screens() {
        let tmp = std::env::temp_dir().join(format!("pilot-preview-{}", uuid::Uuid::new_v4()));
        let cfg = PilotConfig {
            runs_dir: tmp.join("runs"),
            master_pack_path: tmp.join("missing.gkmp"),
            ..PilotConfig::default()
        };
        let backend = Arc::new(MockBackend::new());
        let engine = PilotEngine::new(cfg, backend.clone(), HandoffMode::GuiSuspend).unwrap();
        engine.connect().await.unwrap();
        let mut screen = engine.state_store().current();
        screen.screen = Some("pvp".into());
        engine.state_store().update(screen.clone());
        assert!(engine.contest_state().await.is_err());
        screen.screen_state = Some("PvpRateTop".into());
        screen.layers_active = Some(true);
        engine.state_store().update(screen.clone());
        assert!(engine.contest_state().await.is_err());
        screen.layers_active = Some(false);
        screen.loading = Some(true);
        engine.state_store().update(screen.clone());
        assert!(engine.contest_state().await.is_err());
        assert!(!backend.recorded_calls().await.iter().any(|(method, _)| method == "pvp_state"));

        screen.loading = Some(false);
        engine.state_store().update(screen);
        let mut rules = engine_contest::model::PvpRules::default();
        rules.stages.push(engine_contest::model::PvpStage { stage: 1, ..Default::default() });
        let teams = json!([{"stage":1, "slots":[null, engine_contest::model::PvpSlot::default()]}]);
        let mut preview = json!({
            "remainingChallenges":0, "rank":12, "rate":100, "rules":rules,
            "own":{"power":123,"teams":teams,"conversions":[]},
            "rivals":[{"slot":"high","power":150,"name":"R","teams":teams,"lineupGuard":"private","userId":"private"}]
        });
        backend.set_response("pvp_state", preview.clone()).await;
        let first = engine.contest_state().await.unwrap();
        assert_eq!((first.own_power, first.remaining_challenges, first.rate), (123, 0, Some(100)));
        assert_eq!(first.rivals[0].name, "R");
        assert!(!serde_json::to_string(&first).unwrap().contains("private"));

        preview["rank"] = json!(10);
        backend.set_response("pvp_state", preview.clone()).await;
        let updated = engine.contest_state().await.unwrap();
        assert_eq!(updated.rank, Some(10));
        assert_eq!(updated.revision, first.revision);
        preview["own"]["conversions"] = json!([{"beforeProduceCardId":"a","afterProduceCardId":"b"}]);
        backend.set_response("pvp_state", preview.clone()).await;
        let changed = engine.contest_state().await.unwrap();
        assert_ne!(changed.revision, first.revision);
        let _task = engine.begin_contest_task("estimate".into()).unwrap();
        let err = engine.estimate_contest_in_task(&first.revision, 16).await.unwrap_err();
        assert!(matches!(err, PilotError::Solver(msg) if msg.contains("阵容或规则已变化")));
        preview["rivals"][0]["teams"][0]["slots"] = json!([null, null]);
        backend.set_response("pvp_state", preview).await;
        assert!(engine.contest_state().await.is_err());
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
