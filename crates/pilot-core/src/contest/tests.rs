use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pilot_protocol::BridgeEventKind;
use serde_json::{json, Value};

use super::apply::{live_teams_match, normalize_apply_request, ApplySlot, ApplyStage};
use super::live::contest_revision;
use crate::{HandoffMode, MasterManager, MockBackend, PilotConfig, PilotEngine, PilotError, PilotResult};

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
    assert!(!backend
        .recorded_calls()
        .await
        .iter()
        .any(|(method, _)| method == "pvp_state"));

    screen.loading = Some(false);
    engine.state_store().update(screen.clone());
    let mut rules = engine_contest::model::PvpRules::default();
    rules
        .stages
        .push(engine_contest::model::PvpStage { stage: 1, ..Default::default() });
    let teams =
        json!([{"stage":1, "slots":[null, engine_contest::model::PvpSlot::default()]}]);
    let mut preview = json!({
        "remainingChallenges":0, "rank":12, "rate":100, "rules":rules,
        "own":{"power":123,"teams":teams,"conversions":[]},
        "rivals":[{"slot":"high","power":150,"name":"R","teams":teams,"lineupGuard":"private","userId":"private"}]
    });
    backend.set_response("pvp_state", preview.clone()).await;
    let first = engine.contest_state().await.unwrap();
    assert_eq!(
        (first.own_power, first.remaining_challenges, first.rate),
        (123, 0, Some(100))
    );
    assert_eq!(first.screen_state, "PvpRateTop");
    assert_eq!(first.rivals[0].name, "R");
    assert!(!serde_json::to_string(&first).unwrap().contains("private"));

    preview["rank"] = json!(10);
    backend.set_response("pvp_state", preview.clone()).await;
    let updated = engine.contest_state().await.unwrap();
    assert_eq!(updated.rank, Some(10));
    assert_eq!(updated.revision, first.revision);
    preview["own"]["conversions"] =
        json!([{"beforeProduceCardId":"a","afterProduceCardId":"b"}]);
    backend.set_response("pvp_state", preview.clone()).await;
    let changed = engine.contest_state().await.unwrap();
    assert_ne!(changed.revision, first.revision);
    let _task = engine.begin_contest_task("estimate".into()).unwrap();
    let err = engine
        .estimate_contest_in_task(&first.revision, 16)
        .await
        .unwrap_err();
    assert!(matches!(err, PilotError::Solver(msg) if msg.contains("阵容或规则已变化")));
    drop(_task);

    // Revision must stay stable when `memories` is attached for optimization.
    let mut with_memories = preview.clone();
    with_memories["own"]["memories"] = json!([{"memoryId": "m1"}]);
    assert_eq!(
        contest_revision(&screen.user_id, &preview),
        contest_revision(&screen.user_id, &with_memories)
    );

    // PvpRateUnitEdit accepts empty rivals and partial teams for formation optimization,
    // while estimate_contest_in_task still strictly requires PvpRateTop.
    screen.screen_state = Some("PvpRateUnitEdit".into());
    engine.state_store().update(screen);
    let edit_preview = json!({
        "remainingChallenges": 5, "rank": 10, "rate": 100, "rules": rules,
        "own": {"power": 0, "teams": [{"stage": 1, "slots": [null, null]}], "conversions": []},
        "rivals": []
    });
    backend.set_response("pvp_state", edit_preview).await;
    let edit_state = engine.contest_state().await.unwrap();
    assert_eq!(edit_state.screen_state, "PvpRateUnitEdit");
    assert!(edit_state.rivals.is_empty());
    let _task2 = engine.begin_contest_task("estimate2".into()).unwrap();
    assert!(engine
        .estimate_contest_in_task(&edit_state.revision, 16)
        .await
        .is_err());
    drop(_task2);

    // Back on PvpRateTop with remainingChallenges == 0 and empty rivals:
    // contest_state() succeeds (allowing season_score formation optimization),
    // while estimate_contest_in_task cleanly rejects missing rivals.
    let mut top_screen = engine.state_store().current();
    top_screen.screen_state = Some("PvpRateTop".into());
    engine.state_store().update(top_screen);
    let mut done_today = preview.clone();
    done_today["remainingChallenges"] = json!(0);
    done_today["rivals"] = json!([]);
    backend.set_response("pvp_state", done_today).await;
    let done_state = engine.contest_state().await.unwrap();
    assert_eq!(done_state.remaining_challenges, 0);
    assert!(done_state.rivals.is_empty());
    let _task3 = engine.begin_contest_task("estimate3".into()).unwrap();
    let no_rival_err = engine
        .estimate_contest_in_task(&done_state.revision, 16)
        .await
        .unwrap_err();
    assert!(matches!(no_rival_err, PilotError::Solver(msg) if msg.contains("没有可估算的对手")));
    drop(_task3);

    // With remainingChallenges > 0, empty rivals still wait for matched opponents.
    let mut waiting_rivals = preview.clone();
    waiting_rivals["remainingChallenges"] = json!(3);
    waiting_rivals["rivals"] = json!([]);
    backend.set_response("pvp_state", waiting_rivals).await;
    assert!(engine.contest_state().await.is_err());

    // Incomplete rival slots still fail strictly.
    preview["rivals"][0]["teams"][0]["slots"] = json!([null, null]);
    backend.set_response("pvp_state", preview).await;
    assert!(engine.contest_state().await.is_err());
    std::fs::remove_dir_all(tmp).unwrap();
}

#[tokio::test]
async fn live_optimize_calls_pvp_resolve_pairs_and_fails_closed_on_legacy_bridge() {
    use crate::backend::GameBackend;
    use async_trait::async_trait;
    use pilot_protocol::{BridgeEvent, BridgeHello, ExecutionBoundary, ResponseError, ResponseMessage};
    use tokio::sync::{broadcast, Mutex};

    let pack_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/master.gkmp");
    if !pack_path.is_file() {
        return;
    }
    let manager = MasterManager::new(&pack_path);
    let meta = manager.load_cached().unwrap();
    let Some(hash) = meta.master_hash else { return };

    struct TestBridge {
        pvp_state: Value,
        legacy_no_resolve: AtomicBool,
        calls: Mutex<Vec<(String, Value)>>,
        tx: broadcast::Sender<BridgeEvent>,
    }

    #[async_trait]
    impl GameBackend for TestBridge {
        fn backend_name(&self) -> &'static str { "test" }
        fn addr(&self) -> String { "test://contest".into() }
        fn is_connected(&self) -> bool { true }
        async fn connect(&self) -> PilotResult<BridgeHello> {
            Ok(BridgeHello {
                protocol_version: pilot_protocol::PROTOCOL_VERSION,
                plugin_version: "0.1.0".into(),
                app_version: "3.6.0".into(),
                master_hash: String::new(),
                pid: 1,
            })
        }
        async fn disconnect(&self) {}
        async fn call(&self, method: &str, params: Value, _timeout_ms: u64) -> PilotResult<ResponseMessage> {
            self.calls.lock().await.push((method.into(), params.clone()));
            match method {
                "state" => Ok(ResponseMessage {
                    id: 1, ok: true, execution: ExecutionBoundary::Dispatched,
                    result: json!({"screen": "pvp", "screenState": "PvpRateUnitEdit", "loading": false, "layersActive": false}),
                    error: None,
                }),
                "pvp_state" => Ok(ResponseMessage {
                    id: 2, ok: true, execution: ExecutionBoundary::Dispatched,
                    result: self.pvp_state.clone(),
                    error: None,
                }),
                "pvp_resolve_pairs" => {
                    if self.legacy_no_resolve.load(Ordering::Relaxed) {
                        return Ok(ResponseMessage {
                            id: 3, ok: false, execution: ExecutionBoundary::NotStarted,
                            result: Value::Null,
                            error: Some(ResponseError {
                                code: "REMOTE".into(),
                                message: "unknown bridge method: pvp_resolve_pairs".into(),
                            }),
                        });
                    }
                    let pairs: Vec<Value> = params["pairs"].as_array().unwrap().iter().map(|p| json!({
                        "mainMemoryId": p["mainMemoryId"],
                        "subMemoryId": p["subMemoryId"],
                        "examEffectType": "ExamParameterBuff",
                        "power": 3200,
                    })).collect();
                    Ok(ResponseMessage {
                        id: 3, ok: true, execution: ExecutionBoundary::Dispatched,
                        result: json!({"pairs": pairs}),
                        error: None,
                    })
                }
                other => panic!("unexpected bridge call: {other}"),
            }
        }
        fn subscribe_events(&self) -> broadcast::Receiver<BridgeEvent> { self.tx.subscribe() }
    }

    let card = |id: &str| json!({"id": id, "upgradeCount": 0, "customizeCount": 0, "customizeGrowEffectIds": [], "customizes": [], "freeCustomizes": []});
    let mem = |id: &str, vo: i32, cards: Vec<Value>| json!({
        "memoryId": id, "examEffectType": "ExamParameterBuff",
        "characterId": "amao", "idolCardId": "i_card-amao-3-000", "planType": "Plan1",
        "power": 2000, "idolCardLevelLimitRank": 6, "idolCardPotentialRank": 4, "isPrimaStella": false,
        "vocal": vo, "dance": 700, "visual": 700, "stamina": 30, "cards": cards, "itemIds": []
    });
    let pvp_state = json!({
        "remainingChallenges": 5, "rank": 100, "rate": 2500, "grade": 7,
        "rules": {
            "appVersion": "3.6.0", "masterHash": hash, "configId": "season",
            "examSettingId": "p_exam_setting-1", "examBattleFirstRankBonusPermil": 200,
            "searchVersion": "V2",
            "commonDecks": [{"planType": "Plan1", "cards": [card("p_card-00-act-0_001")], "searchTurns": 2, "searchCommands": 3}],
            "stages": [{
                "stage": 1, "unlockedSlots": 1, "planType": "Plan1", "turn": 6,
                "vocal": 600, "dance": 200, "visual": 200, "scoreConfigId": "sc",
                "scoreTable": [
                    {"parameter": 600, "vocalPermil": 3000, "dancePermil": 3000, "visualPermil": 3000},
                    {"parameter": 1600, "vocalPermil": 15000, "dancePermil": 15000, "visualPermil": 15000}
                ],
                "penaltyMinPermil": 100, "penaltyMaxPermil": 250, "itemIds": [], "gimmickId": ""
            }]
        },
        "own": {
            "power": 0, "conversions": [], "supportBonusPermyriad": 200, "allowSameCharacter": true,
            "teams": [{"stage": 1, "slots": [null]}],
            "memories": [
                mem("m1", 1100, vec![card("p_card-00-act-2_009")]),
                mem("m2", 1400, vec![card("p_card-00-sup-2_025")])
            ]
        },
        "rivals": []
    });

    let (tx, _) = broadcast::channel(8);
    let backend = Arc::new(TestBridge {
        pvp_state,
        legacy_no_resolve: AtomicBool::new(false),
        calls: Mutex::new(Vec::new()),
        tx,
    });
    let tmp = std::env::temp_dir().join(format!("pilot-live-opt-{}", uuid::Uuid::new_v4()));
    let cfg = PilotConfig {
        runs_dir: tmp.join("runs"),
        master_pack_path: pack_path,
        ..PilotConfig::default()
    };
    let engine = PilotEngine::new(cfg, backend.clone(), HandoffMode::CliFailFast).unwrap();
    engine.connect().await.unwrap();
    let state = engine.contest_state().await.unwrap();
    assert_eq!(state.screen_state, "PvpRateUnitEdit");

    // 1. Live bridge with pvp_resolve_pairs succeeds with native strategySource.
    let _task = engine.begin_contest_optimize_task("req-1".into()).unwrap();
    let res = engine
        .optimize_contest_in_task(
            Some(&state.revision),
            json!({"objective": "season_score", "samples": 8, "pairLimit": 16, "seed": 7}),
        )
        .await
        .unwrap();
    drop(_task);
    assert_eq!(res["strategySource"], "native");
    assert_eq!(res["improved"], true);
    assert!(res["recommended"]["stages"][0]["slots"][0]["sub"]["memoryId"].is_string());
    let called: Vec<String> = backend.calls.lock().await.iter().map(|(m, _)| m.clone()).collect();
    assert!(called.iter().any(|m| m == "pvp_resolve_pairs"));

    // 2. Legacy bridge without pvp_resolve_pairs fails closed cleanly!
    backend.legacy_no_resolve.store(true, Ordering::Relaxed);
    let _task2 = engine.begin_contest_optimize_task("req-2".into()).unwrap();
    let err = engine
        .optimize_contest_in_task(
            Some(&state.revision),
            json!({"objective": "season_score", "samples": 8, "pairLimit": 16}),
        )
        .await
        .unwrap_err();
    drop(_task2);
    assert!(matches!(err, PilotError::Solver(msg) if msg.contains("GakumasPilotBridge.dll")));

    // 3. Stale revision is rejected before optimization.
    let _task3 = engine.begin_contest_optimize_task("req-3".into()).unwrap();
    let stale = engine
        .optimize_contest_in_task(Some("wrong-revision"), json!({"samples": 8}))
        .await
        .unwrap_err();
    drop(_task3);
    assert!(matches!(stale, PilotError::Solver(msg) if msg.contains("阵容或规则已变化")));

    // 4. Invalid options MUST be rejected BEFORE calling pvp_state / pvp_resolve_pairs over the bridge!
    backend.legacy_no_resolve.store(false, Ordering::Relaxed);
    backend.calls.lock().await.clear();
    let _task4 = engine.begin_contest_optimize_task("req-4".into()).unwrap();
    let bad_opt = engine
        .optimize_contest_in_task(Some(&state.revision), json!({"samples": 0, "pairLimit": 9999}))
        .await
        .unwrap_err();
    drop(_task4);
    assert!(matches!(bad_opt, PilotError::Solver(_)));
    assert!(
        backend.calls.lock().await.is_empty(),
        "invalid options must fail before touching bridge, got calls: {:?}",
        backend.calls.lock().await
    );

    // 5. Caller-supplied pairStrategies are preserved (not overwritten) when bridge resolves missing pairs.
    backend.calls.lock().await.clear();
    let _task5 = engine.begin_contest_optimize_task("req-5".into()).unwrap();
    let res5 = engine
        .optimize_contest_in_task(
            Some(&state.revision),
            json!({
                "objective": "season_score",
                "samples": 8,
                "pairLimit": 16,
                "seed": 7,
                "pairStrategies": [{
                    "mainMemoryId": "m2",
                    "subMemoryId": "m1",
                    "examEffectType": "ExamParameterBuff",
                    "power": 3200
                }]
            }),
        )
        .await
        .unwrap();
    drop(_task5);
    assert_eq!(res5["strategySource"], "native");
    let resolved_reqs: Vec<Value> = backend
        .calls
        .lock()
        .await
        .iter()
        .filter(|(m, _)| m == "pvp_resolve_pairs")
        .flat_map(|(_, p)| p["pairs"].as_array().cloned().unwrap_or_default())
        .collect();
    // (m2, m1) was already provided so only (m1, m2) needed bridge resolution.
    assert_eq!(resolved_reqs.len(), 1);
    assert_eq!(resolved_reqs[0]["mainMemoryId"], "m1");
    assert_eq!(resolved_reqs[0]["subMemoryId"], "m2");

    // 6. Disconnected engine returns BridgeDisconnected instead of misleading screen prompt.
    let disc_cfg = PilotConfig {
        runs_dir: tmp.join("runs_disc"),
        master_pack_path: tmp.join("missing.gkmp"),
        ..PilotConfig::default()
    };
    let disc_engine = PilotEngine::new(disc_cfg, Arc::new(MockBackend::new()), HandoffMode::CliFailFast).unwrap();
    disc_engine.disconnect().await;
    let disc_err = disc_engine.contest_state().await.unwrap_err();
    assert!(matches!(disc_err, PilotError::BridgeDisconnected(_)), "expected BridgeDisconnected, got {disc_err:?}");

    std::fs::remove_dir_all(tmp).unwrap();
}

#[tokio::test]
async fn apply_formation_verifies_receipt_handles_idempotency_and_fails_closed() {
    use crate::backend::GameBackend;
    use async_trait::async_trait;
    use pilot_protocol::{BridgeEvent, BridgeHello, ExecutionBoundary, ResponseError, ResponseMessage};
    use tokio::sync::{broadcast, Mutex};

    struct ApplyBridge {
        state_json: Mutex<Value>,
        mode: Mutex<&'static str>,
        calls: Mutex<Vec<(String, Value)>>,
        tx: broadcast::Sender<BridgeEvent>,
    }

    #[async_trait]
    impl GameBackend for ApplyBridge {
        fn backend_name(&self) -> &'static str { "test-apply" }
        fn addr(&self) -> String { "test://apply".into() }
        fn is_connected(&self) -> bool { true }
        async fn connect(&self) -> PilotResult<BridgeHello> {
            Ok(BridgeHello {
                protocol_version: pilot_protocol::PROTOCOL_VERSION,
                plugin_version: "0.1.0".into(),
                app_version: "3.7.2".into(),
                master_hash: "mh1".into(),
                pid: 1,
            })
        }
        async fn disconnect(&self) {}
        async fn call(&self, method: &str, params: Value, _timeout_ms: u64) -> PilotResult<ResponseMessage> {
            self.calls.lock().await.push((method.into(), params.clone()));
            match method {
                "state" => Ok(ResponseMessage {
                    id: 1, ok: true, execution: ExecutionBoundary::Dispatched,
                    result: json!({"screen": "pvp", "screenState": "PvpRateTop", "loading": false, "layersActive": false}),
                    error: None,
                }),
                "pvp_state" => Ok(ResponseMessage {
                    id: 2, ok: true, execution: ExecutionBoundary::Dispatched,
                    result: self.state_json.lock().await.clone(),
                    error: None,
                }),
                "pvp_apply_formation" => {
                    let mode = *self.mode.lock().await;
                    match mode {
                        "legacy" => Ok(ResponseMessage {
                            id: 3, ok: false, execution: ExecutionBoundary::NotStarted,
                            result: Value::Null,
                            error: Some(ResponseError {
                                code: "REMOTE".into(),
                                message: "unknown bridge method: pvp_apply_formation".into(),
                            }),
                        }),
                        "server_fail" => {
                            let tx = self.tx.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_millis(20)).await;
                                let _ = tx.send(BridgeEvent {
                                    seq: 1,
                                    kind: BridgeEventKind::PvpFormationApplied,
                                    ts_ms: 1,
                                    payload: json!({"requestId": "req-fail", "ok": false, "error": "server rejected"}),
                                });
                            });
                            Ok(ResponseMessage {
                                id: 3, ok: true, execution: ExecutionBoundary::Dispatched,
                                result: json!({"status": "requested", "message": "requested", "requestId": "req-fail"}),
                                error: None,
                            })
                        }
                        "ok" => {
                            // Mutate state_json to the requested formation and emit applied event.
                            let new_teams: Vec<Value> = params["stages"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|st| {
                                    let slots: Vec<Value> = st["slots"]
                                        .as_array()
                                        .unwrap()
                                        .iter()
                                        .map(|sl| {
                                            if sl.is_null() {
                                                Value::Null
                                            } else {
                                                let mut s = json!({"main": {"memoryId": sl["mainMemoryId"]}});
                                                if let Some(sub) = sl["subMemoryId"].as_str() {
                                                    s["sub"] = json!({"memoryId": sub});
                                                }
                                                s
                                            }
                                        })
                                        .collect();
                                    json!({"stage": st["stage"], "slots": slots})
                                })
                                .collect();
                            {
                                let mut snap = self.state_json.lock().await;
                                snap["own"]["teams"] = Value::Array(new_teams);
                                snap["own"]["power"] = json!(25000);
                            }
                            let tx = self.tx.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_millis(20)).await;
                                let _ = tx.send(BridgeEvent {
                                    seq: 2,
                                    kind: BridgeEventKind::PvpFormationApplied,
                                    ts_ms: 1,
                                    payload: json!({"requestId": "req-ok", "ok": true}),
                                });
                            });
                            Ok(ResponseMessage {
                                id: 3, ok: true, execution: ExecutionBoundary::Dispatched,
                                result: json!({"status": "requested", "message": "requested", "requestId": "req-ok"}),
                                error: None,
                            })
                        }
                        _ => unreachable!(),
                    }
                }
                other => panic!("unexpected call: {other}"),
            }
        }
        fn subscribe_events(&self) -> broadcast::Receiver<BridgeEvent> { self.tx.subscribe() }
    }

    let initial_state = json!({
        "remainingChallenges": 0,
        "rules": {"configId": "season-1", "masterHash": "mh1", "stages": [{"stage": 1, "unlockedSlots": 2}]},
        "own": {
            "power": 18000,
            "conversions": [],
            "teams": [{"stage": 1, "slots": [{"main": {"memoryId": "old1"}}, null]}]
        },
        "rivals": []
    });

    let (tx, _) = broadcast::channel(16);
    let backend = Arc::new(ApplyBridge {
        state_json: Mutex::new(initial_state),
        mode: Mutex::new("ok"),
        calls: Mutex::new(Vec::new()),
        tx,
    });
    let tmp = std::env::temp_dir().join(format!("pilot-apply-{}", uuid::Uuid::new_v4()));
    let cfg = PilotConfig {
        runs_dir: tmp.join("runs"),
        master_pack_path: tmp.join("missing.gkmp"),
        ..PilotConfig::default()
    };
    let engine = PilotEngine::new(cfg, backend.clone(), HandoffMode::CliFailFast).unwrap();
    engine.connect().await.unwrap();

    // 1. Reject duplicate physical memory BEFORE touching bridge.
    backend.calls.lock().await.clear();
    let dup_err = engine
        .contest_apply_formation(json!({
            "stages": [{"stage": 1, "slots": [
                {"mainMemoryId": "m1", "subMemoryId": "m1"}
            ]}]
        }))
        .await
        .unwrap_err();
    assert!(matches!(dup_err, PilotError::Solver(msg) if msg.contains("重复")));
    assert!(backend.calls.lock().await.is_empty());

    // 2. Reject stale configId before dispatching write.
    let stale_err = engine
        .contest_apply_formation(json!({
            "expectedConfigId": "old-season",
            "stages": [{"stage": 1, "slots": [{"mainMemoryId": "m1", "subMemoryId": "m2"}, null]}]
        }))
        .await
        .unwrap_err();
    assert!(matches!(stale_err, PilotError::Solver(msg) if msg.contains("赛季规则已变化")));
    assert!(!backend.calls.lock().await.iter().any(|(m, _)| m == "pvp_apply_formation"));

    // 3. Legacy bridge fails closed cleanly.
    *backend.mode.lock().await = "legacy";
    let legacy_err = engine
        .contest_apply_formation(json!({
            "expectedConfigId": "season-1",
            "expectedMasterHash": "mh1",
            "stages": [{"stage": 1, "slots": [{"mainMemoryId": "m1", "subMemoryId": "m2"}, null]}]
        }))
        .await
        .unwrap_err();
    assert!(matches!(legacy_err, PilotError::Solver(msg) if msg.contains("GakumasPilotBridge.dll")));

    // 4. Server rejection event fails immediately without retrying.
    *backend.mode.lock().await = "server_fail";
    backend.calls.lock().await.clear();
    let fail_err = engine
        .contest_apply_formation(json!({
            "stages": [{"stage": 1, "slots": [{"mainMemoryId": "m1", "subMemoryId": "m2"}, null]}]
        }))
        .await
        .unwrap_err();
    assert!(matches!(fail_err, PilotError::Solver(msg) if msg.contains("server rejected")));
    assert_eq!(
        backend.calls.lock().await.iter().filter(|(m, _)| m == "pvp_apply_formation").count(),
        1
    );

    // 5. Normal apply using full `recommended` shape succeeds and verifies post-state.
    *backend.mode.lock().await = "ok";
    backend.calls.lock().await.clear();
    let applied = engine
        .contest_apply_formation(json!({
            "configId": "season-1",
            "masterHash": "mh1",
            "recommended": {
                "stages": [{
                    "stage": 1,
                    "slots": [
                        {"main": {"memoryId": "m1"}, "sub": {"memoryId": "m2"}},
                        null
                    ]
                }]
            }
        }))
        .await
        .unwrap();
    assert_eq!(applied["ok"], true);
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["verified"], true);
    assert_eq!(applied["previousPower"], 18000);
    assert_eq!(applied["ownPower"], 25000);

    // 6. Calling apply again with the exact same formation is idempotent (zero write calls!).
    backend.calls.lock().await.clear();
    let idem = engine
        .contest_apply_formation(json!({
            "stages": [{"stage": 1, "slots": [{"mainMemoryId": "m1", "subMemoryId": "m2"}, null]}]
        }))
        .await
        .unwrap();
    assert_eq!(idem["applied"], false);
    assert_eq!(idem["alreadyMatched"], true);
    assert!(!backend.calls.lock().await.iter().any(|(m, _)| m == "pvp_apply_formation"));

    std::fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn normalize_apply_request_fails_closed_on_non_string_metadata_and_matches_trailing_slots_symmetrically() {
    let base_stages = json!([{
        "stage": 1,
        "slots": [{"mainMemoryId": "m1", "subMemoryId": "m2"}]
    }]);

    // Non-string metadata must fail closed even if a fallback key holds a valid string.
    for bad in [
        json!({"expectedConfigId": 123, "stages": base_stages}),
        json!({"expectedConfigId": 123, "configId": "season-1", "stages": base_stages}),
        json!({"configId": true, "stages": base_stages}),
        json!({"expectedMasterHash": {"v": 1}, "stages": base_stages}),
        json!({"masterHash": ["mh1"], "stages": base_stages}),
    ] {
        let err = normalize_apply_request(&bad).unwrap_err();
        assert!(
            matches!(err, PilotError::Solver(ref msg) if msg.contains("必须是字符串或 null")),
            "expected fail-closed metadata error for {bad}, got {err:?}"
        );
    }

    // Null or whitespace expected keys cleanly fall back to valid string aliases.
    let ok = normalize_apply_request(&json!({
        "expectedConfigId": null,
        "configId": " season-2 ",
        "expectedMasterHash": "   ",
        "masterHash": "mh2",
        "stages": base_stages,
    }))
    .unwrap();
    assert_eq!(ok.expected_config_id.as_deref(), Some("season-2"));
    assert_eq!(ok.expected_master_hash.as_deref(), Some("mh2"));

    // live_teams_match compares trailing empty slots symmetrically in both directions.
    let slot1 = ApplySlot {
        main_memory_id: "m1".into(),
        sub_memory_id: Some("m2".into()),
    };
    let slot2 = ApplySlot {
        main_memory_id: "m3".into(),
        sub_memory_id: None,
    };
    let live_1 = json!([{"stage": 1, "slots": [{"main": {"memoryId": "m1"}, "sub": {"memoryId": "m2"}}]}]);
    let live_3_padded = json!([{"stage": 1, "slots": [{"main": {"memoryId": "m1"}, "sub": {"memoryId": "m2"}}, null, null]}]);
    let live_2_filled = json!([{"stage": 1, "slots": [{"main": {"memoryId": "m1"}, "sub": {"memoryId": "m2"}}, {"main": {"memoryId": "m3"}}]}]);
    let live_empty_obj = json!([{"stage": 1, "slots": [{"main": {"memoryId": "m1"}, "sub": {"memoryId": "m2"}}, {}]}]);

    let exp_1 = vec![ApplyStage { stage: 1, slots: vec![Some(slot1.clone())] }];
    let exp_3_padded = vec![ApplyStage { stage: 1, slots: vec![Some(slot1.clone()), None, None] }];
    let exp_2_filled = vec![ApplyStage { stage: 1, slots: vec![Some(slot1), Some(slot2)] }];

    assert!(live_teams_match(&live_1, &exp_3_padded));
    assert!(live_teams_match(&live_3_padded, &exp_1));
    assert!(!live_teams_match(&live_1, &exp_2_filled));
    assert!(!live_teams_match(&live_2_filled, &exp_1));
    assert!(!live_teams_match(&live_empty_obj, &exp_3_padded));
}

#[tokio::test]
async fn apply_formation_handles_error_sheet_disconnect_lag_and_post_dispatch_cancel() {
    use crate::backend::GameBackend;
    use async_trait::async_trait;
    use pilot_protocol::{BridgeEvent, BridgeHello, ExecutionBoundary, ResponseMessage};
    use tokio::sync::{broadcast, Mutex};

    struct TempCleanup(std::path::PathBuf);
    impl Drop for TempCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct ScenarioBridge {
        connected: AtomicBool,
        state_json: Mutex<Value>,
        mode: Mutex<&'static str>,
        calls: Mutex<Vec<(String, Value)>>,
        tx: broadcast::Sender<BridgeEvent>,
        dispatched_notify: Arc<tokio::sync::Notify>,
    }

    #[async_trait]
    impl GameBackend for ScenarioBridge {
        fn backend_name(&self) -> &'static str { "test-apply-scenarios" }
        fn addr(&self) -> String { "test://apply-scenarios".into() }
        fn is_connected(&self) -> bool { self.connected.load(Ordering::Relaxed) }
        async fn connect(&self) -> PilotResult<BridgeHello> {
            self.connected.store(true, Ordering::Relaxed);
            Ok(BridgeHello {
                protocol_version: pilot_protocol::PROTOCOL_VERSION,
                plugin_version: "0.1.0".into(),
                app_version: "3.7.2".into(),
                master_hash: "mh1".into(),
                pid: 1,
            })
        }
        async fn disconnect(&self) {
            self.connected.store(false, Ordering::Relaxed);
        }
        async fn call(&self, method: &str, params: Value, _timeout_ms: u64) -> PilotResult<ResponseMessage> {
            if !self.is_connected() {
                return Err(PilotError::BridgeDisconnected("bridge disconnected".into()));
            }
            self.calls.lock().await.push((method.into(), params.clone()));
            match method {
                "state" => Ok(ResponseMessage {
                    id: 1, ok: true, execution: ExecutionBoundary::Dispatched,
                    result: json!({"screen": "pvp", "screenState": "PvpRateTop", "loading": false, "layersActive": false}),
                    error: None,
                }),
                "pvp_state" => Ok(ResponseMessage {
                    id: 2, ok: true, execution: ExecutionBoundary::Dispatched,
                    result: self.state_json.lock().await.clone(),
                    error: None,
                }),
                "pvp_apply_formation" => {
                    let mode = *self.mode.lock().await;
                    match mode {
                        "error_sheet_event" => {
                            let tx = self.tx.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_millis(15)).await;
                                let _ = tx.send(BridgeEvent {
                                    seq: 10,
                                    kind: BridgeEventKind::ErrorSheet,
                                    ts_ms: 10,
                                    payload: json!({"active": true}),
                                });
                            });
                            Ok(ResponseMessage {
                                id: 3, ok: true, execution: ExecutionBoundary::Dispatched,
                                result: json!({"status": "requested", "message": "requested", "requestId": "req-err"}),
                                error: None,
                            })
                        }
                        "disconnect_on_verify" => {
                            self.connected.store(false, Ordering::Relaxed);
                            Ok(ResponseMessage {
                                id: 3, ok: true, execution: ExecutionBoundary::Dispatched,
                                result: json!({"status": "completed", "message": "completed"}),
                                error: None,
                            })
                        }
                        "lagged_applied" => {
                            {
                                let mut snap = self.state_json.lock().await;
                                snap["own"]["teams"] = json!([{
                                    "stage": 1,
                                    "slots": [{"main": {"memoryId": "m1"}, "sub": {"memoryId": "m2"}}, null]
                                }]);
                                snap["own"]["power"] = json!(26000);
                            }
                            // Overflow capacity-2 broadcast channel so recv() returns Lagged.
                            let _ = self.tx.send(BridgeEvent {
                                seq: 20,
                                kind: BridgeEventKind::PvpFormationApplied,
                                ts_ms: 20,
                                payload: json!({"requestId": "req-lag", "ok": true}),
                            });
                            for seq in 21..=24 {
                                let _ = self.tx.send(BridgeEvent {
                                    seq,
                                    kind: BridgeEventKind::Heartbeat,
                                    ts_ms: seq as i64,
                                    payload: json!({"frameCount": seq}),
                                });
                            }
                            Ok(ResponseMessage {
                                id: 3, ok: true, execution: ExecutionBoundary::Dispatched,
                                result: json!({"status": "requested", "message": "requested", "requestId": "req-lag"}),
                                error: None,
                            })
                        }
                        "hang_unapplied" => {
                            self.dispatched_notify.notify_one();
                            Ok(ResponseMessage {
                                id: 3, ok: true, execution: ExecutionBoundary::Dispatched,
                                result: json!({"status": "requested", "message": "requested", "requestId": "req-hang"}),
                                error: None,
                            })
                        }
                        "hang_already_applied" => {
                            {
                                let mut snap = self.state_json.lock().await;
                                snap["own"]["teams"] = json!([{
                                    "stage": 1,
                                    "slots": [{"main": {"memoryId": "m1"}, "sub": {"memoryId": "m2"}}, null]
                                }]);
                                snap["own"]["power"] = json!(27000);
                            }
                            self.dispatched_notify.notify_one();
                            Ok(ResponseMessage {
                                id: 3, ok: true, execution: ExecutionBoundary::Dispatched,
                                result: json!({"status": "requested", "message": "requested", "requestId": "req-landed"}),
                                error: None,
                            })
                        }
                        _ => unreachable!(),
                    }
                }
                other => panic!("unexpected call: {other}"),
            }
        }
        fn subscribe_events(&self) -> broadcast::Receiver<BridgeEvent> { self.tx.subscribe() }
    }

    let initial_state = || {
        json!({
            "remainingChallenges": 0,
            "rules": {"configId": "season-1", "masterHash": "mh1", "stages": [{"stage": 1, "unlockedSlots": 2}]},
            "own": {
                "power": 18000,
                "conversions": [],
                "teams": [{"stage": 1, "slots": [{"main": {"memoryId": "old1"}}, null]}]
            },
            "rivals": []
        })
    };
    let target_req = || {
        json!({
            "expectedConfigId": "season-1",
            "expectedMasterHash": "mh1",
            "stages": [{"stage": 1, "slots": [{"mainMemoryId": "m1", "subMemoryId": "m2"}, null]}]
        })
    };

    let tmp = std::env::temp_dir().join(format!("pilot-apply-edge-{}", uuid::Uuid::new_v4()));
    let _cleanup = TempCleanup(tmp.clone());
    let cfg = PilotConfig {
        runs_dir: tmp.join("runs"),
        master_pack_path: tmp.join("missing.gkmp"),
        ..PilotConfig::default()
    };
    // Small capacity (2) so lagged_applied reliably triggers RecvError::Lagged.
    let (tx, _) = broadcast::channel(2);
    let dispatched_notify = Arc::new(tokio::sync::Notify::new());
    let backend = Arc::new(ScenarioBridge {
        connected: AtomicBool::new(true),
        state_json: Mutex::new(initial_state()),
        mode: Mutex::new("error_sheet_event"),
        calls: Mutex::new(Vec::new()),
        tx,
        dispatched_notify: Arc::clone(&dispatched_notify),
    });
    let engine = PilotEngine::new(cfg, backend.clone(), HandoffMode::CliFailFast).unwrap();
    engine.connect().await.unwrap();

    // 1. Post-dispatch ErrorSheet event fails immediately, does not retry, and writes an incident.
    let err_sheet = engine.contest_apply_formation(target_req()).await.unwrap_err();
    assert!(matches!(err_sheet, PilotError::Solver(msg) if msg.contains("通信错误弹窗")));
    assert_eq!(
        backend.calls.lock().await.iter().filter(|(m, _)| m == "pvp_apply_formation").count(),
        1
    );
    let has_incident = |dir: &std::path::Path| -> bool {
        std::fs::read_dir(dir)
            .ok()
            .map(|mut rd| {
                rd.any(|ent| {
                    ent.ok()
                        .and_then(|e| e.file_name().to_str().map(|n| n.starts_with("incident_") && n.ends_with(".json")))
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false)
    };
    let run_dir = tmp.join("runs").join(engine.tracer().current_run_id());
    let steps_text = std::fs::read_to_string(run_dir.join("steps.jsonl")).unwrap();
    assert!(steps_text.contains("\"pvp_state\""), "task-scoped pvp_state read must be traced");
    assert!(steps_text.contains("APPLY_ERROR_SHEET"));
    assert!(has_incident(&run_dir), "expected incident_*.json in {}", run_dir.display());

    // Clear ErrorSheet through the event stream (FIFO after seq 10) before next scenario.
    let _ = backend.tx.send(BridgeEvent {
        seq: 11,
        kind: BridgeEventKind::ErrorSheet,
        ts_ms: 11,
        payload: json!({"active": false}),
    });
    for _ in 0..50 {
        if engine.state_store().current().error_sheet_active == Some(false) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let mut clear = engine.state_store().current();
    clear.error_sheet_active = Some(false);
    engine.state_store().update(clear);

    // 2. BridgeDisconnected during verification propagates immediately (< 1s, never swallowed for 6s).
    *backend.mode.lock().await = "disconnect_on_verify";
    let t0 = Instant::now();
    let disc_err = engine.contest_apply_formation(target_req()).await.unwrap_err();
    assert!(
        matches!(disc_err, PilotError::BridgeDisconnected(_)),
        "expected BridgeDisconnected, got {disc_err:?}"
    );
    assert!(t0.elapsed() < Duration::from_secs(1));

    // Reconnect for remaining scenarios.
    backend.connected.store(true, Ordering::Relaxed);

    // 3. RecvError::Lagged immediately re-reads live pvp_state and verifies without waiting 25s.
    *backend.mode.lock().await = "lagged_applied";
    *backend.state_json.lock().await = initial_state();
    let t0 = Instant::now();
    let lag_ok = engine.contest_apply_formation(target_req()).await.unwrap();
    assert_eq!(lag_ok["applied"], true);
    assert_eq!(lag_ok["verified"], true);
    assert_eq!(lag_ok["ownPower"], 26000);
    assert!(t0.elapsed() < Duration::from_secs(1));

    // 4. Post-dispatch cancel when lineup has NOT updated: does NOT return Cancelled;
    //    re-reads pvp_state, records incident, and returns clear unverified warning.
    *backend.mode.lock().await = "hang_unapplied";
    *backend.state_json.lock().await = initial_state();
    backend.calls.lock().await.clear();
    let eng_cancel = Arc::clone(&engine);
    let notify_wait = Arc::clone(&dispatched_notify);
    let canceller = tokio::spawn(async move {
        notify_wait.notified().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        eng_cancel.request_cancel();
    });
    let t0 = Instant::now();
    let cancel_err = engine.contest_apply_formation(target_req()).await.unwrap_err();
    canceller.await.unwrap();
    assert!(t0.elapsed() < Duration::from_secs(2));
    assert!(
        matches!(cancel_err, PilotError::Solver(ref msg) if msg.contains("切勿重复提交")),
        "post-dispatch cancel must not silently return Cancelled, got {cancel_err:?}"
    );
    // Must have performed a post-cancel live pvp_state verification read (before + after = >= 2).
    let pvp_state_calls = backend
        .calls
        .lock()
        .await
        .iter()
        .filter(|(m, _)| m == "pvp_state")
        .count();
    assert!(pvp_state_calls >= 2, "expected post-cancel verification read, got {pvp_state_calls}");
    let cancel_run_dir = tmp.join("runs").join(engine.tracer().current_run_id());
    let cancel_steps = std::fs::read_to_string(cancel_run_dir.join("steps.jsonl")).unwrap();
    assert!(cancel_steps.contains("APPLY_UNVERIFIED_AFTER_CANCEL"));
    assert!(has_incident(&cancel_run_dir), "expected incident_*.json in {}", cancel_run_dir.display());

    // 5. Post-dispatch cancel when lineup HAS already landed: post-cancel read verifies success!
    *backend.mode.lock().await = "hang_already_applied";
    *backend.state_json.lock().await = initial_state();
    let eng_cancel2 = Arc::clone(&engine);
    let notify_wait2 = Arc::clone(&dispatched_notify);
    let canceller2 = tokio::spawn(async move {
        notify_wait2.notified().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        eng_cancel2.request_cancel();
    });
    let landed_ok = engine.contest_apply_formation(target_req()).await.unwrap();
    canceller2.await.unwrap();
    assert_eq!(landed_ok["applied"], true);
    assert_eq!(landed_ok["verified"], true);
    assert_eq!(landed_ok["ownPower"], 27000);

    // 6. Pre-dispatch cancel still returns Cancelled with zero pvp_apply_formation writes.
    *backend.state_json.lock().await = initial_state();
    backend.calls.lock().await.clear();
    let _task = engine.begin_task("pre_cancel_apply".into()).unwrap();
    engine.request_cancel();
    let pre_err = engine.apply_contest_formation_in_task(target_req()).await.unwrap_err();
    drop(_task);
    assert!(matches!(pre_err, PilotError::Cancelled));
    assert!(backend.calls.lock().await.is_empty());
}
