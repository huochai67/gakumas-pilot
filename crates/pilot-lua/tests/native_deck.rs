use pilot_core::{HandoffMode, MockBackend, PilotConfig, PilotEngine};
use pilot_lua::LuaRunner;
use serde_json::Value;
use std::{fs, path::PathBuf, sync::Arc};

#[tokio::test]
#[ignore = "requires GKMP_MASTER and DECK_REQUESTS (pre-click request JSONL)"]
async fn native_mean_preserves_live_slots_and_never_dispatches_on_its_own() {
    let tmp = std::env::temp_dir().join(format!("pilot-native-deck-{}", std::process::id()));
    let cfg = PilotConfig {
        config_dir: tmp.join("cfg"),
        runs_dir: tmp.join("runs"),
        master_pack_path: PathBuf::from(std::env::var_os("GKMP_MASTER").unwrap()),
        ..PilotConfig::default()
    };
    let backend = Arc::new(MockBackend::new());
    let engine = PilotEngine::new(cfg, backend.clone(), HandoffMode::CliFailFast).unwrap();
    let runner = LuaRunner::new(
        engine,
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
    );
    let requests = fs::read_to_string(std::env::var_os("DECK_REQUESTS").unwrap()).unwrap();
    assert!(!requests.trim().is_empty());
    for (i, line) in requests.lines().enumerate() {
        let mut req: Value = serde_json::from_str(line).unwrap();
        backend
            .set_response("produce_state", req["state"].take())
            .await;
        backend
            .set_response("produce_reward", req["offer"].take())
            .await;
        if i == 0 {
            // One real pre-click solve through the normal handler. Substitute
            // only the game responses, not the ranking or the Lua binding.
            runner.eval_snippet(r#"
                local h = require("produce.handlers")
                local cfg = require("produce.config").resolve({}, {})
                local offer = pilot.read.produce_reward()
                local ps = h.read_decision_state(cfg, offer)
                local active, selected, received = true, nil, nil
                pilot.sleep = function() end
                pilot.wait.loading_done = function() end
                pilot.read.produce_reward = function()
                    if not active then return {active=false} end
                    if selected then
                        local copy = {}
                        for key,v in pairs(offer) do copy[key]=v end
                        copy.selectStatus, copy.selectedIndex = 'Selected', selected
                        copy.receiveEnabled, copy.receiveReady = true, true
                        return copy
                    end
                    return offer
                end
                pilot.act.produce_reward_action = function(p)
                    if p.action == 'select' then
                        assert(not selected); selected = p.index
                        return {message='selected'}
                    end
                    assert(p.action == 'receive' and p.index==selected and not received)
                    active, received = false, p.index
                    return {message='reward receive requested (slot='..p.index..')'}
                end
                local recorded
                pilot.record_deck_decision = function(row) recorded = row end
                assert(h.handle_reward(offer, cfg, ps))
                assert(received and recorded and recorded.mean and recorded.mean.index==received)
                assert(recorded.decision.requested and recorded.decision.index==received)
            "#, false).await.unwrap();
        }
        runner.eval_snippet(r#"
            local offer = pilot.read.produce_reward()
            local state = pilot.read.produce_state({includeDeckContext=true, includeDeckForecast=true})
            local result = pilot.solver.choose_card({state=state, offer=offer})
            local highest = -math.huge
            local winner
            assert(#result.scores == #offer.rewards and result.samples >= 2)
            for i, v in ipairs(result.scores) do
                assert(v.index == offer.rewards[i].index)
                if v.mean > highest then highest=v.mean; winner=offer.rewards[i] end
            end
            assert(result.index==winner.index and result.cardId==winner.cardId)
            assert(result.upgradeCount==winner.cardUpgradeCount and highest>0)
            print(("deck %s %s step=%d index=%d worlds=%d ms=%d"):format(
                state.produceId, state.idolCardId, state.stepNumber, result.index, result.samples, result.elapsedMs))
            state.deckContext.forecast = {error='no conversion data'}
            local ok, err=pcall(pilot.solver.choose_card, {state=state, offer=offer})
            assert(not ok and tostring(err):find('no conversion data',1,true))
        "#,false).await.unwrap();
    }
    assert!(backend
        .recorded_calls()
        .await
        .iter()
        .all(|(m, _)| matches!(m.as_str(), "produce_state" | "produce_reward")));
    fs::remove_dir_all(tmp).unwrap();
}
