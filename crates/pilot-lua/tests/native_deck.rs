use engine_core::{arr, b, refs, s, tail, Master};
use pilot_core::{HandoffMode, MockBackend, PilotConfig, PilotEngine};
use pilot_lua::LuaRunner;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Arc};

fn resolve_master_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GKMP_MASTER") {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return Some(pb);
        }
    }
    for candidate in [
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../gakumas-engine/data/master.gkmp"),
        PathBuf::from(r"E:\code\gakumas-engine\data\master.gkmp"),
    ] {
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

#[tokio::test]
async fn native_v2_reward_mutations_and_memory_loadouts_when_master_present() {
    let Some(master_path) = resolve_master_path() else {
        eprintln!("skipping native_v2 test: master.gkmp not found");
        return;
    };
    let master = Master::open(&master_path).unwrap();

    // Pick a valid Plan1 idol and real Plan1/Common skill cards purely from Master (no hardcoded card IDs).
    let idol_id = master
        .table("IdolCard")
        .iter()
        .find(|row| tail(s(&row["planType"])) == "Plan1")
        .map(|row| s(&row["id"]).to_owned())
        .expect("Plan1 idol card in master");

    let mut normal_cards = Vec::new();
    let mut customizable_card: Option<String> = None;
    let pool_row = master.row("ProduceCardPool", "p_random_pool-all-upgrade_1");
    for entry in arr(&pool_row["produceCardRatios"]) {
        let Some(id) = entry["id"]
            .as_str()
            .or_else(|| entry["produceCardId"].as_str())
        else {
            continue;
        };
        let row = master.card(id, 0);
        if row.is_null() {
            continue;
        }
        let plan = tail(s(&row["planType"]));
        let cat = tail(s(&row["category"]));
        let rar = tail(s(&row["rarity"]));
        if (plan == "Plan1" || plan == "Common")
            && (cat.starts_with("Active") || cat.starts_with("Mental"))
            && matches!(rar, "R" | "Sr" | "Ssr")
            && !b(&row["isRestrict"])
            && !b(&row["isInitialDeckProduceCard"])
            && master.card_can_upgrade(id, 0) == Some(true)
        {
            if customizable_card.is_none()
                && !refs(&master.card(id, 1)["produceCardCustomizeIds"], "id").is_empty()
                && !b(&master.customization(id, 1, 1, Some(0))["ambiguous"])
            {
                customizable_card = Some(id.to_owned());
            } else if normal_cards.len() < 8 && !normal_cards.iter().any(|c| c == id) {
                normal_cards.push(id.to_owned());
            }
        }
        if normal_cards.len() >= 8 && customizable_card.is_some() {
            break;
        }
    }
    assert!(normal_cards.len() >= 6, "expected >=6 Plan1 cards in master");
    let custom_id = customizable_card.expect("expected a customizable Plan1 card in master");

    let tmp = std::env::temp_dir().join(format!("pilot-native-deck-v2-{}", std::process::id()));
    let cfg = PilotConfig {
        config_dir: tmp.join("cfg"),
        runs_dir: tmp.join("runs"),
        data_dir: tmp.join("data"),
        master_pack_path: master_path,
        ..PilotConfig::default()
    };
    let backend = Arc::new(MockBackend::new());
    let engine = PilotEngine::new(cfg, backend.clone(), HandoffMode::CliFailFast).unwrap();
    let runner = LuaRunner::new(
        engine,
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
    );

    let final_exam = json!({
        "gimmickId": "",
        "turn": 10,
        "vocal": 3,
        "dance": 2,
        "visual": 1,
        "scoreCurve": [
            {"parameter": 100, "vocal": 2000, "dance": 1500, "visual": 1200},
            {"parameter": 1500, "vocal": 7500, "dance": 5000, "visual": 3800}
        ]
    });

    let state = json!({
        "produceId": "produce-006",
        "idolCardId": idol_id,
        "stepNumber": 4,
        "stamina": 12,
        "maxStamina": 32,
        "beforeAuditionRefreshRecoveryPermil": 500,
        "vocal": 320,
        "dance": 240,
        "visual": 180,
        "vocalGrowthRatePermil": 200,
        "danceGrowthRatePermil": 100,
        "visualGrowthRatePermil": 50,
        "vocalLimit": 1500,
        "danceLimit": 1500,
        "visualLimit": 1500,
        "produceCardRemainSelectRerollCount": 2,
        "drinks": [],
        "deckContext": {
            "cards": [
                {"number": 1, "originType": "StepReward", "deleted": false, "id": normal_cards[0], "upgradeCount": 0, "customizeCount": 0, "customizeGrowEffectIds": []},
                {"number": 2, "originType": "StepReward", "deleted": false, "id": normal_cards[1], "upgradeCount": 0, "customizeCount": 0, "customizeGrowEffectIds": []},
                {"number": 3, "originType": "StepReward", "deleted": false, "id": custom_id, "upgradeCount": 1, "customizeCount": 0, "customizeGrowEffectIds": []},
                {"number": 4, "originType": "StepReward", "deleted": false, "id": normal_cards[2], "upgradeCount": 1, "customizeCount": 0, "customizeGrowEffectIds": []}
            ],
            "items": [],
            "supportCards": [],
            "remaining": {
                "5": ["LessonVocalSp|lesson"],
                "7": ["Shop|shop"],
                "9": ["AuditionMid1|exam"],
                "12": ["AuditionFinal|exam"]
            },
            "errors": [],
            "forecast": {
                "producerLevel": 60,
                "excludedCardIds": [],
                "disabledCardIds": [],
                "memoryCards": [],
                "finalExam": final_exam
            }
        }
    });

    let offer = json!({
        "active": true,
        "selectStatus": "None",
        "skipVisible": true,
        "skipReady": true,
        "rerollEnabled": true,
        "rewards": [
            {"index": 1, "resourceType": "ProduceCard", "cardId": normal_cards[3], "cardUpgradeCount": 0},
            {"index": 2, "resourceType": "ProduceCard", "cardId": normal_cards[4], "cardUpgradeCount": 1}
        ]
    });

    let overlay = json!({
        "active": true,
        "min": 1,
        "max": 1,
        "cards": [
            {"id": normal_cards[0], "upgradeCount": 0, "restricted": false},
            {"id": normal_cards[1], "upgradeCount": 0, "restricted": false}
        ]
    });

    let shop = json!({
        "producePoint": 250,
        "items": [
            {"index": 0, "resourceType": "ProduceCard", "resourceId": normal_cards[5], "upgradeCount": 0, "price": 80, "purchased": false, "locked": false}
        ]
    });

    backend.set_response("produce_state", state.clone()).await;
    backend.set_response("produce_reward", offer.clone()).await;
    backend
        .set_response("exam_state", json!({"active": false, "selectOverlay": overlay}))
        .await;
    backend.set_response("produce_shop", shop.clone()).await;

    // 1. Live VM: choose_card (with Skip + Reroll + projected stats) + all choose_deck_mutation kinds.
    runner.eval_snippet(r#"
        local ps = pilot.read.produce_state({includeDeckContext=true, includeDeckForecast=true})
        local offer = pilot.read.produce_reward()
        local opts = {maxSamples=16, minSamples=8}

        local rw = pilot.solver.choose_card({state=ps, offer=offer, options=opts})
        assert(rw.action == 'take' or rw.action == 'skip' or rw.action == 'reroll')
        assert(#rw.scores == #offer.rewards and rw.samples >= 2)
        assert(rw.skip ~= nil and rw.reroll ~= nil)
        assert(rw.projectedStats.vocal > ps.vocal, 'expected final-exam vocal stat projection')

        local ov = pilot.read.exam_state().selectOverlay
        for _, kind in ipairs({'upgrade', 'delete', 'change'}) do
            local res = pilot.solver.choose_deck_mutation({kind=kind, state=ps, overlay=ov, options=opts})
            assert(res.kind == kind and res.action == 'select' and #res.indices == 1 and res.samples >= 2)
            assert(res.index == 0 or res.index == 1)
        end

        local cust = pilot.solver.choose_deck_mutation({
            kind='customize', state=ps, cardNumber=3, allowSkip=true, options=opts
        })
        assert(cust.kind == 'customize' and (cust.action == 'customize' or cust.action == 'skip') and cust.samples >= 2)

        local shopSnap = pilot.read.produce_shop()
        local sh = pilot.solver.choose_deck_mutation({
            kind='shop', state=ps, shop=shopSnap, reservePP=40, options=opts
        })
        assert(sh.kind == 'shop' and (sh.action == 'buy' or sh.action == 'skip') and sh.samples >= 2)
    "#, false).await.unwrap();

    // 2. Offline VM (`eval_offline`): formation.evaluate_memory_loadouts with zero game connection!
    let mem_snapshot = json!({
        "produceId": "produce-006",
        "idolCardId": idol_id,
        "producerLevel": 60,
        "baseStats": {
            "vocal": 300, "dance": 200, "visual": 180,
            "maxStamina": 30, "vocalGrowthRatePermil": 200,
            "danceGrowthRatePermil": 100, "visualGrowthRatePermil": 50,
            "vocalLimit": 1500, "danceLimit": 1500, "visualLimit": 1500
        },
        "finalExam": final_exam,
        "baseDeck": [
            {"id": normal_cards[0], "upgradeCount": 0, "customizeCount": 0, "customizeGrowEffectIds": []},
            {"id": normal_cards[1], "upgradeCount": 0, "customizeCount": 0, "customizeGrowEffectIds": []}
        ],
        "future": ["spLesson", "lesson", "midterm", "spLesson"],
        "options": {"maxSamples": 16, "minSamples": 8},
        "loadouts": [
            {
                "id": "high-stat-loadout",
                "memoryIds": ["m1", "m2"],
                "conflictKeys": ["k1", "k2"],
                "memoryCards": [
                    {"phase": "ProduceStart", "id": normal_cards[3], "upgradeCount": 1},
                    {"phase": "EndAuditionMid", "id": normal_cards[4], "upgradeCount": 1}
                ],
                "statBonus": {"vocal": 120, "dance": 40, "visual": 20, "maxStamina": 4},
                "extraRatingBonus": 80
            },
            {
                "id": "low-stat-loadout",
                "memoryIds": ["m3", "m4"],
                "conflictKeys": ["k3", "k4"],
                "memoryCards": [
                    {"phase": "ProduceStart", "id": normal_cards[5], "upgradeCount": 0}
                ],
                "statBonus": {"vocal": 10, "dance": 10, "visual": 10, "maxStamina": 0},
                "extraRatingBonus": 0
            },
            {
                "id": "conflicting-loadout",
                "memoryIds": ["m5", "m5"],
                "conflictKeys": ["k5", "k6"],
                "memoryCards": []
            }
        ]
    });

    let offline_out = runner
        .eval_offline(
            r#"
            local formation = require("produce.formation")
            local res = formation.evaluate_memory_loadouts(snapshot)
            assert(res.samples >= 2 and #res.rankings == 2 and #res.rejected == 1)
            assert(res.rejected[1].id == "conflicting-loadout")
            assert(res.bestLoadout and res.bestLoadout.id == res.bestId)
            return res
            "#,
            &mem_snapshot,
        )
        .await
        .unwrap();
    assert_eq!(offline_out.result["rejected"][0]["id"], "conflicting-loadout");
    assert_eq!(offline_out.result["rankings"].as_array().unwrap().len(), 2);

    // 3. Live VM: produce_memory_candidates (via READ_METHODS / host.rs) -> two-stage Rust pre-screen
    //    & paired engine-deck evaluation -> produce_formation(op="select_memories") -> start_confirm (0 AP).
    let mut owned_memories = Vec::new();
    for i in 0..12usize {
        let is_strong = i >= 8;
        let card_id = &normal_cards[i % normal_cards.len()];
        owned_memories.push(json!({
            "memoryId": format!("owned_mem_{i}"),
            "idolCardId": idol_id,
            "characterId": "chr_test",
            "planType": "Plan1",
            "rarity": if is_strong { "Ssr" } else { "Sr" },
            "evaluationValue": if is_strong { 15000 } else { 9000 },
            "rank": if is_strong { "SS" } else { "A+" },
            "isRental": false,
            "selectable": true,
            "equippedSlot": if i < 4 { json!(i + 1) } else { Value::Null },
            "conflictKey": Value::Null,
            "statBonus": {
                "vocal": if is_strong { 45 } else { 5 },
                "dance": if is_strong { 25 } else { 5 },
                "visual": if is_strong { 15 } else { 5 },
                "maxStamina": if is_strong { 2 } else { 0 },
                "vocalGrowthRatePermil": if is_strong { 120 } else { 0 },
                "danceGrowthRatePermil": if is_strong { 40 } else { 0 },
                "visualGrowthRatePermil": 0,
                "producePoint": if is_strong { 40 } else { 0 }
            },
            "produceCards": [
                {
                    "id": card_id,
                    "upgradeCount": if is_strong { 1 } else { 0 },
                    "customizeCount": 0,
                    "customizeGrowEffectIds": [],
                    "phase": if i % 2 == 0 { "ProduceStart" } else { "EndAuditionMid" },
                    "valid": true,
                    "noDeckDuplication": false
                }
            ],
            "items": [],
            "examStatusEnchantIds": []
        }));
    }

    backend
        .set_response(
            "produce_memory_candidates",
            json!({
                "active": true,
                "error": Value::Null,
                "produceId": "produce-006",
                "produceGroupId": "grp-legend",
                "produceType": "FirstStar",
                "idolCardId": idol_id,
                "characterId": "chr_test",
                "planType": "Plan1",
                "guard": "g_live_mem",
                "layer": "(none)",
                "slotLimitCount": 4,
                "currentMemoryDeck": "digest_initial",
                "equippedMemoryIds": ["owned_mem_0", "owned_mem_1", "owned_mem_2", "owned_mem_3"],
                "equippedHasRental": false,
                "recommendedMemoryIds": ["owned_mem_0", "owned_mem_1", "owned_mem_2", "owned_mem_3"],
                "supportCards": [],
                "baseDeck": [
                    {"id": normal_cards[0], "upgradeCount": 0, "customizeCount": 0, "customizeGrowEffectIds": []}
                ],
                "baseItems": [],
                "idolStats": {
                    "vocal": 260, "dance": 200, "visual": 160,
                    "maxStamina": 30,
                    "vocalGrowthRatePermil": 150, "danceGrowthRatePermil": 80, "visualGrowthRatePermil": 50,
                    "vocalLimit": 1500, "danceLimit": 1500, "visualLimit": 1500,
                    "beforeAuditionRefreshRecoveryPermil": 500
                },
                "forecast": {
                    "producerLevel": 60,
                    "disabledCardIds": [],
                    "excludedCardIds": [],
                    "finalExam": final_exam,
                    "future": Value::Null
                },
                "memories": owned_memories
            }),
        )
        .await;

    let live_mem_out = runner
        .eval_snippet(
            r#"
            -- Verify pilot.read.produce_memory_candidates is exposed via READ_METHODS and
            -- flows cleanly through Lua -> Rust two-stage prescreen -> paired engine-deck eval -> select_memories.
            local cand = pilot.read.produce_memory_candidates()
            assert(cand.active == true and #cand.memories == 12)
            local formation = require("produce.formation")
            local res = formation.evaluate_memory_loadouts({
                produceId = cand.produceId,
                idolCardId = cand.idolCardId,
                producerLevel = cand.forecast.producerLevel,
                baseStats = cand.idolStats,
                finalExam = cand.forecast.finalExam,
                baseDeck = cand.baseDeck,
                items = cand.baseItems,
                supportCards = cand.supportCards,
                blocked = cand.forecast.disabledCardIds,
                maxMemories = cand.slotLimitCount,
                recommendedMemoryIds = cand.recommendedMemoryIds,
                equippedMemoryIds = cand.equippedMemoryIds,
                memories = cand.memories,
                prescreen = true,
                maxLoadouts = 10,
                options = { maxSamples = 16, minSamples = 8 },
            })
            assert(res.eligibleMemoryCount == 12)
            assert(res.samples >= 2 and #res.bestMemoryIds == 4)
            assert(res.baselineIndex == 1 and res.baselineDelta > 0)
            for _, id in ipairs(res.bestMemoryIds) do
                assert(id:find("^owned_mem_[89]") or id:find("^owned_mem_1[01]"),
                    "expected strong growth memory to win, got " .. tostring(id))
            end
            return res
            "#,
            false,
        )
        .await
        .unwrap();
    assert_eq!(live_mem_out.result["eligibleMemoryCount"], 12);

    fs::remove_dir_all(tmp).unwrap();
}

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
                local active, selected, skipped, received, rerolled = true, nil, false, nil, false
                pilot.sleep = function() end
                pilot.wait.loading_done = function() end
                pilot.read.produce_reward = function()
                    if not active then return {active=false} end
                    local copy = {}
                    for key,v in pairs(offer) do copy[key]=v end
                    if skipped then
                        copy.selectStatus, copy.skipChecked = 'Skip', true
                        copy.receiveEnabled, copy.receiveReady = true, true
                    elseif selected then
                        copy.selectStatus, copy.selectedIndex = 'Selected', selected
                        copy.receiveEnabled, copy.receiveReady = true, true
                    end
                    return copy
                end
                pilot.act.produce_reward_action = function(p)
                    if p.action == 'select' then
                        assert(not selected); selected = p.index
                        return {message='selected'}
                    elseif p.action == 'skip' then
                        skipped = true
                        return {message='skipped'}
                    elseif p.action == 'reroll' then
                        rerolled = true; active = false
                        return {message='rerolled'}
                    end
                    assert(p.action == 'receive' and not received)
                    active, received = false, p.index
                    return {message='reward receive requested (slot='..p.index..')'}
                end
                local recorded
                pilot.record_deck_decision = function(row) recorded = row end
                assert(h.handle_reward(offer, cfg, ps))
                assert(recorded and recorded.mean)
                if recorded.mean.action == 'reroll' then
                    assert(rerolled)
                elseif recorded.mean.action == 'skip' then
                    assert(received == 0 and recorded.decision.action == 'skip')
                else
                    assert(received and recorded.mean.index == received)
                    assert(recorded.decision.requested and recorded.decision.index == received)
                end
            "#, false).await.unwrap();
        }
        runner.eval_snippet(r#"
            local offer = pilot.read.produce_reward()
            local state = pilot.read.produce_state({includeDeckContext=true, includeDeckForecast=true})
            local result = pilot.solver.choose_card({state=state, offer=offer})
            assert(#result.scores == #offer.rewards and result.samples >= 2)
            assert(result.action == 'take' or result.action == 'skip' or result.action == 'reroll')
            for i, v in ipairs(result.scores) do
                assert(v.index == offer.rewards[i].index)
            end
            print(("deck %s %s step=%d action=%s index=%d worlds=%d ms=%d"):format(
                state.produceId, state.idolCardId, state.stepNumber, result.action, result.index, result.samples, result.elapsedMs))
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
