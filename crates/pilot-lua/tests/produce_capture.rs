use pilot_core::{HandoffMode, MockBackend, PilotConfig, PilotEngine};
use pilot_lua::LuaRunner;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Arc};

async fn collect(script: &str) -> Value {
    collect_with_backend(script, MockBackend::new()).await
}

async fn collect_with_backend(script: &str, backend: MockBackend) -> Value {
    let root = std::env::temp_dir().join(format!(
        "pilot-capture-{}-{}",
        std::process::id(),
        std::thread::current().name().unwrap_or("capture")
    ));
    let cfg = PilotConfig {
        config_dir: root.join("config"),
        runs_dir: root.join("runs"),
        data_dir: root.join("data"),
        master_pack_path: root.join("missing.gkmp"),
        ..Default::default()
    };
    let engine = PilotEngine::new(cfg, Arc::new(backend), HandoffMode::CliFailFast).unwrap();
    let runner = LuaRunner::new(
        engine.clone(),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
    );
    runner.eval_snippet(script, false).await.unwrap();
    let bundle = engine.export_bundle(None, None).unwrap();
    let value: Value = serde_json::from_slice(&fs::read(bundle).unwrap()).unwrap();
    fs::remove_dir_all(&root).unwrap();
    value["capture"].clone()
}

#[tokio::test]
async fn continuous_schedule_includes_days_without_rewards_and_a_delayed_acquisition() {
    let files=collect(r#"
        local cfg=require("produce.config").resolve({solverBudgetMs=456})
        local trace <close> = require("produce.observations").new(cfg)
        local function state(n,step,vo,cards)
            return {stepNumber=n,pendingStepNumber=n+1,week=2,day=n-5,stepType=step,
                inProgress=true,status="SelectNextStep",vocal=vo,dance=55,visual=111,
                stamina=32,producePoint=120,deckContext={cards=cards}}
        end
        local cards={{number=1,id="X",upgradeCount=0}}
        local ps=state(8,"Shop",100,cards)
        pilot.read.produce_state=function() return ps end
        trace:start("produce",cfg,{produceRunId="original"},ps)
        trace:schedule(ps,{pendingStepNumber=9,cells={{stepType="Customize"}}},"Customize","test",{})
        ps=state(9,"Customize",115,cards)
        trace:schedule(ps,{pendingStepNumber=10},"Lesson","test",{})
        ps=state(10,"Lesson",130,cards)
        trace:observe(ps,"before_reward")
        local id=trace:decision_id()
        trace:checkpoint("reward",{resourceType="ProduceCard",resourceId="X",requested=true,decisionId=id})
        ps=state(10,"Lesson",140,{cards[1],{number=2,id="X",upgradeCount=1}})
        trace:observe(ps,"card_change")
        trace:observe(ps,"card_change")
        trace:settlement("ProduceResult",ps)
        trace:finish("completed","ProduceResult")
    "#).await;
    let rows = files["produce.jsonl"].as_array().unwrap();
    let days: Vec<_> = rows.iter().filter(|r| r["kind"] == "produce_day").collect();
    assert_eq!(days.len(), 2);
    assert_eq!(days[0]["stepNumber"], 9);
    assert_eq!(days[0]["before"]["deckContext"]["cards"][0]["id"], "X");
    assert_eq!(days[0]["choice"]["step"], "Customize");
    assert_eq!(days[0]["options"]["cells"][0]["stepType"], "Customize");
    assert_eq!(days[0]["delta"]["vocal"], 15);
    assert_eq!(days[0]["confirmed"], true);
    assert_eq!(days[1]["after"]["deckContext"]["cards"][1]["number"], 2);
    let observed: Vec<_> = rows
        .iter()
        .filter(|r| r["kind"] == "card_observed")
        .collect();
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0]["numbers"], json!([2]));
    assert_eq!(
        observed[0]["decisionId"],
        rows.iter().find(|r| r["kind"] == "checkpoint").unwrap()["decisionId"]
    );
    assert!(rows.iter().all(|r| r["produceRunId"] == "original"));
    assert_eq!(files["manifest.json"]["config"]["solverBudgetMs"], 456);
    assert_eq!(files["manifest.json"]["status"], "completed");
}

#[tokio::test]
async fn unwind_marks_partial_day_and_does_not_invent_a_receipt() {
    let files = collect(
        r#"
        local ok=pcall(function()
            local cfg={recordDeckDecisions=true}
            local trace <close> = require("produce.observations").new(cfg)
            trace:start("produce",cfg,{})
            pilot.read.produce_state=function() error("observation lost") end
            trace:schedule({stepNumber=0},{pendingStepNumber=1},"Shop","test",{})
            error("interrupted during transition")
        end)
        assert(not ok)
    "#,
    )
    .await;
    assert_eq!(files["manifest.json"]["status"], "interrupted");
    let day = files["produce.jsonl"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "produce_day")
        .unwrap();
    assert!(day["after"].is_null() && day["confirmed"].is_null());
}

#[tokio::test]
async fn recording_disabled_avoids_checkpoints_and_creates_no_produce_stream() {
    let files = collect(
        r#"
        local cfg={recordDeckDecisions=false}
        local trace <close> = require("produce.observations").new(cfg)
        pilot.read.produce_state=function() error("unexpected read") end
        trace:start("produce",cfg,{})
        trace:schedule({},{pendingStepNumber=1},"Shop","test",{})
        trace:finish("completed")
    "#,
    )
    .await;
    assert_eq!(files, json!({}));
}

#[tokio::test]
async fn upgraded_on_receipt_keeps_both_levels_without_claiming_an_exact_match() {
    let files = collect(r#"
        local cfg = {recordDeckDecisions=true}
        local trace <close> = require("produce.observations").new(cfg)
        local ps = {stepNumber=14,inProgress=true,deckContext={cards={{id="X",number=1,upgradeCount=0}}}}
        trace:start("produce",cfg,{},ps)
        pilot.read.produce_state=function() return {stepNumber=14,deckContext={cards={
            ps.deckContext.cards[1],{id="X",number=26,upgradeCount=1,originType="StepPresent"}}}} end
        trace:checkpoint("reward",{requested=true,resourceType="ProduceCard",resourceId="X",upgradeCount=0})
    "#).await;
    let r = files["produce.jsonl"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "card_observed")
        .unwrap();
    assert_eq!(r["numbers"], json!([26]));
    assert_eq!(r["offeredUpgradeCount"], 0);
    assert_eq!(r["observed"][0]["upgradeCount"], 1);
    assert_eq!(r["ambiguous"], true);
    assert_eq!(r["upgradeMismatch"], true);
}

#[tokio::test]
async fn memory_confirmation_stops_before_background_input_and_deduplicates_settlement() {
    let files = collect(
        r#"
        local state={inProgress=true,stepNumber=18,status="End",evaluation={score=21216,rank="Sss"}}
        pilot.read.produce_state=function() return state end
        pilot.state=function() return {screen="ProduceResult",layersActive=true,sheetReady=true,
            topLayer="MemoryCreateConfirmSheetPresenter"} end
        pilot.read.layout=function() return {nodes={}} end
        pilot.recover=function() end
        pilot.act.click_path=function() error("background input") end
        pilot.act.sheet_confirm=function() error("do not delete unsaved photos") end
        local out=require("produce.run_produce").run({args={maxProduceTicks=2}})
        assert(not out.ok and out.stage=="settlement" and not out.completed)
    "#,
    )
    .await;
    let events = files["produce.jsonl"].as_array().unwrap();
    assert_eq!(
        events.iter().filter(|r| r["kind"] == "settlement").count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|r| r["kind"] == "produce_evaluation")
            .count(),
        1
    );
}

#[tokio::test]
async fn hif_round_advances_once_without_using_retry_or_buying_interval_items() {
    let files = collect(
        r#"
        local run=require("produce.run_produce")
        local base="ScreenHeaderFooterCanvas/ContentArea/"
        local score=base.."AuditionResultHifScoreAnimation/"
        local go=base.."ResultRoot/ButtonRoot/GoButton"
        local close="ScreenCanvas/ContentArea/CloseButton"
        local time,sent,closed=0,0,0
        local screen="AuditionBattleResultHif"
        pilot.recover=function() end
        pilot.time.monotonic_ms=function() return time end
        pilot.wait.change=function(ms)
            time=time+ms
            if closed==1 then screen="ScheduleStoryPlayer"
            elseif time>=1250 and sent==1 then screen="ScheduleInterval" end
        end
        pilot.state=function() return {screen=screen,topLayer="(none)"} end
        pilot.read.produce_state=function()
            local first=screen=="AuditionBattleResultHif"
            return {produceId="produce-008",inProgress=true,status="StepAction",stepNumber=first and 7 or 8,
                stepType=first and "AuditionMid1" or "Interval",producePoint=400,stamina=1}
        end
        pilot.read.layout=function()
            local function node(p,t) return {active=true,path=p,text=t,interactable=true} end
            return {nodes={node(go),node(go.."/ButtonRoot/Main/Text","次へ"),
                node(base.."ResultRoot/ContinueButton"),node(score.."Title/Title","H.I.F本戦"),
                node(score.."Title/SubTitle","ラウンド1結果"),
                node(score.."ExamScoreRoot/ExamScore/ExamScoreValue","149,327"),
                node(score.."EvaluationPointsRoot/ScoreValueRoot/ScoreValue","179,192"),
                node(close),node(close.."/Title","終了"),node("ScreenCanvas/ContentArea/ExecuteButton")}}
        end
        pilot.act.click_path=function(p)
            assert(p.expectedLayer=="(none)")
            if screen=="AuditionBattleResultHif" then
                assert(p.path==go and sent==0)
                sent=sent+1
            else
                assert(p.path==close and closed==0)
                closed=closed+1
            end
            return {status="requested"}
        end
        run.run({args={maxProduceTicks=2}})
        assert(sent==1 and closed==1)
    "#,
    )
    .await;
    let round = files["produce.jsonl"].as_array().unwrap().iter()
        .find(|r| r["kind"] == "checkpoint" && r["source"] == "hif_round").unwrap();
    assert_eq!(round["action"]["score"], 149327);
    assert_eq!(round["action"]["points"], 179192);
}

#[tokio::test]
async fn hif_round_confirms_exam_result_and_waits_for_go_button_canvas_ready() {
    let files = collect(
        r#"
        local run = require("produce.run_produce")
        local base = "ScreenHeaderFooterCanvas/ContentArea/"
        local score = base .. "AuditionResultHifScoreAnimation/"
        local go = base .. "ResultRoot/ButtonRoot/GoButton"
        local time, clicks, phase = 0, 0, "exam"
        pilot.recover = function() end
        pilot.sleep = function() end
        pilot.wait.exam_turn_ready = function() end
        pilot.time.monotonic_ms = function() return time end
        pilot.wait.change = function(ms)
            time = time + ms
            if clicks == 1 and time >= 3500 then phase = "done" end
        end
        pilot.state = function()
            if phase == "exam" then return { screen = "exam", topLayer = "(none)" } end
            if phase == "hif_result" then return { screen = "AuditionBattleResultHif", topLayer = "(none)" } end
            return { screen = "home", topLayer = "(none)" }
        end
        pilot.read.produce_state = function()
            return {
                produceId = "produce-008", idolCardId = "i_card-ttmr-3-000",
                inProgress = phase ~= "done", status = phase == "done" and "Finished" or "StepAction",
                stepNumber = 7, stepType = "AuditionMid1", producePoint = 220, stamina = 29, maxStamina = 37,
            }
        end
        pilot.read.exam_result = function() return { active = false } end
        pilot.read.exam_state = function()
            if phase == "exam" then
                return {
                    active = true, isInitialized = true, isInProgress = true,
                    produceId = "produce-008", stepType = "AuditionMid1",
                    currentTurn = 9, limitTurn = 9, score = 242825, stamina = 29, maxStamina = 37,
                    vocalBonusPermil = 25000, danceBonusPermil = 12000, visualBonusPermil = 10000,
                    isShowTurnEndButton = true, hand = { { id = "c1", playable = true } }, drinks = {},
                }
            end
            return { active = false }
        end
        pilot.solver.exam_session_step = function() return { action = { "end" } } end
        pilot.act.exam_end_turn = function()
            phase = "hif_result"
            return { message = "ended turn via EndTurnRequestAsync" }
        end
        pilot.read.layout = function()
            -- Fade-in lasts until time >= 2000ms (canvasReady=false -> 0 blocked clicks!).
            local ready = time >= 2000
            local function node(p, t, cr) return { active = true, path = p, text = t, interactable = true, canvasReady = cr } end
            return { nodes = {
                node(go, nil, ready), node(go .. "/ButtonRoot/Main/Text", "次へ", ready),
                node(score .. "Title/Title", "H.I.F本戦"),
                node(score .. "Title/SubTitle", "ラウンド1結果"),
                node(score .. "ExamScoreRoot/ExamScore/ExamScoreValue", "242,825"),
                node(score .. "EvaluationPointsRoot/ScoreValueRoot/ScoreValue", "291,390"),
            } }
        end
        pilot.act.click_path = function(p)
            assert(p.path == go and p.expectedLayer == "(none)")
            assert(time >= 2000, "GoButton clicked before canvasReady became true at t=" .. tostring(time))
            clicks = clicks + 1
            return { status = "requested", message = "clicked GoButton" }
        end
        run.run({ args = { maxProduceTicks = 4 } })
        assert(clicks == 1, "expected exactly 1 GoButton click after fade-in, got " .. tostring(clicks))
    "#,
    )
    .await;
    let exam_res = files["produce.jsonl"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "produce_exam_result")
        .expect("produce_exam_result row");
    assert_eq!(exam_res["data"]["score"], 242825);
    assert_eq!(exam_res["data"]["source"], "hif_round");
    assert!(exam_res["data"]["missingReason"].is_null());
}

#[tokio::test]
async fn change_card_requires_matching_preview_before_one_confirmation() {
    collect(
        r#"
        local h=require("produce.handlers")
        local layer="ProduceChangeCardSelectorOverlayPresenter"
        local now,staged,confirmed,mode=0,0,0,"old_bridge"
        local trace={checkpoint=function() end}
        pilot.state=function() return {screen="RemainActivateEffect",layersActive=true,topLayer=layer} end
        pilot.time.monotonic_ms=function() return now end
        pilot.wait.change=function(ms) now=now+ms end
        pilot.sleep=function() end
        pilot.wait.loading_done=function() end
        local function snapshot()
            local sel={active=true,selectorId=-6,min=1,max=1,cards={{id="old",upgradeCount=0}}}
            if mode~="old_bridge" then sel.changeReady=now>=750 end
            if now>=750 then
                sel.cards[1].selected=mode~="different_row"
                if mode=="replaced" then sel.selectorId=-7 end
                if mode=="changed" then sel.cards[1].id="new" end
            end
            return sel
        end
        pilot.read.exam_state=function() return {active=false,selectOverlay=snapshot()} end
        pilot.act.exam_select_cards=function(p)
            assert(p.selectorId==-6 and p.indices[1]==0 and #p.indices==1)
            if p.confirmSelection then
                assert(now>=750 and mode=="ready" and staged==1)
                confirmed=confirmed+1
                return {message="card select confirmed via preview button"}
            end
            staged=staged+1
            return {message="card select staged: waiting for preview"}
        end
        assert(not h.handle_card_selector(layer,snapshot(),{},trace) and staged==0)
        for _,test in ipairs({"different_row","changed","replaced","ready"}) do
            now,staged,mode=0,0,test
            local ok=h.handle_card_selector(layer,snapshot(),{},trace)
            assert(staged==1 and ok==(test=="ready"))
        end
        assert(confirmed==1)
    "#,
    )
    .await;
}

#[tokio::test]
async fn final_live_reveals_hidden_controls_and_waits_for_the_same_performance_to_end() {
    collect(
        r#"
        local run=require("produce.run_produce")
        local now,mode,ops,reason
        pilot.recover=function() end
        pilot.state=function()
            if now>=1750 and (mode=="interface" or mode=="wrong_layer") then
                return {screen="",layersActive=true,sheetReady=true,
                    topLayer=mode=="interface" and "SimpleSheetPresenter" or "ErrorSheetPresenter"}
            end
            return {screen="",topLayer="(none)",loading=mode=="loading" and now<1250}
        end
        pilot.read.produce_state=function() return {inProgress=true} end
        pilot.read.find=function(p)
            assert(p.pattern=="TapToStart")
            return {matches={{active=mode=="loading" and now>=500 and now<1250}}}
        end
        pilot.time.monotonic_ms=function() return now end
        pilot.wait.change=function(ms)
            if mode=="cancel" then error("cancelled") end
            now=now+ms
        end
        pilot.act.click_path=function(p)
            assert(mode=="loading" and p.path=="FrontCanvas/Button" and p.expectedLayer=="(none)" and now==500)
            ops[#ops+1]="start"
            return {status="requested"}
        end
        pilot.act.sheet_confirm=function() error("unexpected generic confirmation") end
        pilot.handoff=function(kind,why)
            assert(kind=="produce_live_stalled" and not reason)
            reason=why
        end
        local function controls(phase,id,sheet)
            return {phase=phase,sceneId=id or 42,sheetId=sheet or 0,
                layer=sheet and "SimpleSheetPresenter" or "(none)"}
        end
        pilot.read.produce_live_state=function()
            if mode=="foreign" then return controls("confirm",42,1) end
            if mode=="unsupported" then return controls("unsupported") end
            if mode=="visible" then return controls(now<750 and "skip" or "inactive") end
            if mode=="race" and now==0 then return controls("skip") end
            if mode=="hidden" or now<500 then return controls("show") end
            if mode=="changed" then return controls("skip",43) end
            if now<1000 then return controls("waiting") end
            if now<1750 or mode=="stuck" then return controls("skip") end
            if mode=="unknown" then return controls("blocked",42,5) end
            if mode=="replaced" and now>=2000 then return controls("confirm",42,7) end
            if now<2750 and (mode=="interface" or mode=="wrong_layer") then
                return {phase="confirm",sceneId=42,sheetId=-3090918,layer="IScreenLayer"}
            end
            if now<2750 then return controls("confirm",42,6) end
            return controls("inactive")
        end
        pilot.act.produce_live_action=function(p)
            assert(p.sceneId==42)
            if p.op=="confirm" and mode=="interface" then
                assert(p.expectedLayer=="IScreenLayer" and p.sheetId==-3090918)
            elseif p.op=="confirm" then
                assert(p.expectedLayer=="SimpleSheetPresenter" and p.sheetId==6)
            else
                assert(p.expectedLayer=="(none)" and p.sheetId==0)
            end
            ops[#ops+1]=p.op
            if mode=="race" and now==0 then return {status="pending"} end
            if mode=="rejected" then return {status="blocked",message="live control changed"} end
            return {status="requested",message="delivered"}
        end
        local function test(case,expected)
            now,mode,ops,reason=0,case,{},nil
            run.run({args={maxProduceTicks=1,recordDeckDecisions=false}})
            assert(table.concat(ops,",")==expected,case.." "..table.concat(ops,","))
            return reason
        end
        assert(not test("loading","start") and now>=1250)
        assert(not test("normal","show,skip,confirm") and now>=2750)
        assert(not test("interface","show,skip,confirm") and now>=2750)
        assert(test("wrong_layer","show,skip"))
        assert(not test("visible","skip") and now>=750)
        assert(not test("race","skip,show,skip,confirm"))
        assert(test("changed","show"))
        assert(test("unknown","show,skip"))
        assert(test("foreign",""))
        assert(test("unsupported",""))
        assert(test("replaced","show,skip,confirm"))
        assert(test("rejected","show")=="live control changed")
        assert(test("hidden","show") and now==15000)
        assert(test("stuck","show,skip") and now==15000)
        local ok,err=pcall(test,"cancel","show")
        assert(not ok and err:find("cancelled") and #ops==1)
    "#,
    )
    .await;
}

#[tokio::test]
async fn hif_custom_item_waits_for_inventory_and_never_replays_receive() {
    collect(
        r#"
        local h=require("produce.handlers")
        local layer="CustomItemRewardSelectOverlayPresenter"
        local root="Canvas/UIContentArea/ContentRoot/"
        local take="Canvas/FrontUIContentArea/ButtonRoot/ExecuteButton"
        local t, picks, claims, receipts=0,0,0,0
        local visible=true
        local trace={checkpoint=function(_,kind,data)
            assert(kind=="custom_item" and data.title=="バッグ")
            if claims==3 then
                assert(data.originalId=="customize_pitem-01-04-3-003" and data.resourceId=="customize_pitem-upgraded")
            else
                assert(data.resourceId=="customize_pitem-01-04-3-003")
            end
            receipts=receipts+1
        end}
        pilot.time.monotonic_ms=function() return t end
        pilot.wait.change=function(ms) t=t+ms end
        pilot.state=function()
            return {screen="ScheduleEvent",layersActive=visible,topLayer=visible and layer or "(none)"}
        end
        pilot.read.produce_state=function()
            local items={{id="pitem_00-3-020-0"}}
            if layer=="CustomItemCustomizeSelectOverlayPresenter" then
                items[2]={id=t>=1500 and "customize_pitem-upgraded" or "customize_pitem-01-04-3-003"}
            elseif t>=1500 then
                items[2]={id=claims==1 and "customize_pitem-01-04-3-003" or "unrelated"}
            end
            return {inProgress=true,produceId="produce-007",idolCardId="idol",deckContext={items=items}}
        end
        pilot.read.layout=function()
            return {nodes={
                {active=true,path=root.."NoSelectRoot/NoSelectText",text="獲得するPアイテムを選択してください"},
                {active=true,path=root.."RewardListBase/SelectItemIcon",interactable=true},
                {active=true,path=root.."SelectRoot/TapFadeRoot/RewardTitle",text="バッグ"},
                {active=true,path=take,interactable=t>=500},
                {active=true,path=root.."NoSelectRoot/Description",text="カスタム後を選択してください"},
                {active=true,path=root.."SelectRoot/SelectDetailAfter/SelectRoot/ItemName",text="バッグ"},
                {active=true,path=take.."/ButtonRoot/Main/Text",text=claims==2 and "実行する" or "受け取る"},
            }}
        end
        pilot.act.click_path=function(p)
            assert(p.expectedLayer==layer and visible)
            if p.path==take then
                assert(t>=500 and picks==claims+1)
                claims=claims+1
                visible=false
            else
                assert(p.path==root.."RewardListBase/SelectItemIcon")
                picks=picks+1
            end
            return {status="requested"}
        end
        assert(h.handle_custom_item(trace,layer) and receipts==1 and t>=1500)
        t,visible=0,true
        assert(not h.handle_custom_item(trace,layer) and claims==2 and picks==2 and receipts==1)
        t,visible,layer=0,true,"CustomItemCustomizeSelectOverlayPresenter"
        assert(h.handle_custom_item(trace,layer) and claims==3 and picks==3 and receipts==2 and t>=1500)
    "#,
    )
    .await;
}

#[tokio::test]
async fn support_effect_notice_uses_only_the_verified_close_button() {
    collect(
        r#"
        local run=require("produce.run_produce")
        local layer="SimpleSheetPresenter"
        local root="Canvas/UIContentArea/SheetMoveRoot/SheetRoot/"
        local mode,now,closed,stopped
        pilot.time.monotonic_ms=function() return now end
        pilot.wait.change=function(ms) now=now+ms end
        pilot.recover=function() end
        pilot.read.produce_state=function() return {inProgress=true,stepNumber=17} end
        pilot.state=function()
            local active=mode=="timeout" or now<750
            return {screen="ScheduleEvent",sheetReady=true,layersActive=active,topLayer=active and layer or "(none)"}
        end
        pilot.read.layout=function()
            return {nodes={
                {active=true,path=root.."Title",text="サポートイベント効果"},
                {active=true,path=root.."ContentRoot/Description",
                    text=mode=="changed" and "Other" or "効果による影響がないため、イベント効果は発揮されませんでした。"},
                {active=true,path=root.."Buttons/CancelButton",clickable=true,interactable=true},
                {active=true,path=root.."Buttons/CancelButton/ButtonRoot/Main/Text",text="OK"},
                {active=mode=="confirm",path=root.."Buttons/ExecuteButton"},
            }}
        end
        pilot.act.sheet_confirm=function() error("not a confirmation") end
        pilot.act.sheet_close=function(p)
            assert(p.expectedLayer==layer and closed==0)
            closed=closed+1
            return {status="requested"}
        end
        pilot.handoff=function(kind) assert(kind=="support_notice");stopped=true end
        for _,case in ipairs({"ok","changed","confirm","timeout"}) do
            mode,now,closed,stopped=case,0,0,false
            run.run({args={maxProduceTicks=1,skipUnreadStory=false}})
            assert(closed==((case=="ok" or case=="timeout") and 1 or 0))
            assert(stopped==(case~="ok"))
        end
    "#,
    )
    .await;
}

#[tokio::test]
async fn story_lesson_uses_the_schedule_plan_and_never_resubmits_behind_a_limit_warning() {
    collect(
        r#"
        local run=require("produce.run_produce")
        local ps={inProgress=true,produceId="produce-003",idolCardId="amao",stepNumber=16,stepId="shop",
            pendingStepNumber=17,status="SelectNextStep",stamina=36,maxStamina=36,
            vocal=1800,dance=375,visual=491,vocalLimit=1800,danceLimit=1800,visualLimit=1800,
            vocalGrowthRatePermil=286,danceGrowthRatePermil=133,visualGrowthRatePermil=358,
            currentOptions={"LessonVocalHard|lesson","LessonDanceHard|lesson","LessonVisualHard|lesson"}}
        local cells={}
        for i,v in ipairs(ps.currentOptions) do
            cells[i]={stepType=v:match("^[^|]+"),selectable=true,kind="lesson"}
        end
        local mode,sent,reads,stops
        pilot.state=function()
            local warning=mode=="warning" or mode=="after" and sent>0
            return {screen="ScheduleStoryPlayer",layersActive=warning,
                topLayer=warning and "ProduceParameterLimitWarningSheetPresenter" or "(none)"}
        end
        pilot.recover=function() end
        pilot.sleep=function() end
        pilot.read.find=function() return {matches={}} end
        pilot.read.produce_state=function() return ps end
        pilot.read.produce_options=function() return {currentStepNumber=16,pendingStepNumber=17,cells=cells} end
        pilot.read.produce_schedule=function()
            local rewards
            if mode=="live_gains" then
                rewards={LessonVisualHard={dance=90,visual=240},LessonDanceHard={dance=100}}
            end
            return {days={{stepNumber=17,lessonRewards=rewards},{stepNumber=18,stepTypes={"AuditionFinal|exam"}}},
                finalExamTarget={vocal=500,dance=200,visual=300,parameterBaseLine=450}}
        end
        pilot.read.exam_state=function() return {active=false} end
        pilot.read.exam_result=pilot.read.exam_state
        pilot.read.produce_reward=pilot.read.exam_state
        pilot.read.produce_event=function()
            reads=reads+1
            local choices={}
            for i,label in ipairs({"ボーカルを重点的に","ビジュアルを重点的に","ダンスを重点的に"}) do
                choices[i]={index=i,text=label,active=true,valid=true,ready=true}
            end
            if mode=="changed" and reads>1 then choices[3].ready=false end
            return {active=true,choicesReady=true,choices=choices,eventId="",stepId="shop"}
        end
        pilot.act.produce_event_choose=function(p)
            -- Without a quote the planner fills the Dance gap. A live Visual
            -- reward covering the same gap changes the action on the same day.
            local quoted=mode=="live_gains"
            assert(sent==0 and p.index==(quoted and 2 or 3) and p.planning.secondaryGap==75)
            assert(p.planning.candidates[1].stepType==(quoted and "LessonVisualHard" or "LessonDanceHard"))
            assert(#p.planning.candidates==2)
            assert(not pilot.state().layersActive)
            sent=sent+1
            return {message="event choice "..p.index.." execution requested"}
        end
        pilot.handoff=function(kind)
            assert(kind=="lesson_limit" or kind=="hard_lesson")
            stops=stops+1
        end
        for _,case in ipairs({"delayed","live_gains","after","warning","changed"}) do
            mode,sent,reads,stops=case,0,0,0
            run.run({args={maxProduceTicks=3}})
            local success=case=="delayed" or case=="live_gains"
            assert(sent==((case=="after" or success) and 1 or 0),case)
            assert((stops==0)==success,case)
        end
    "#,
    )
    .await;
}

#[tokio::test]
async fn growth_next_waits_for_the_foreground_receipt_and_never_skips_the_story_behind_it() {
    collect(
        r#"
        local run=require("produce.run_produce")
        local panel="ScreenCanvas/ContentArea/EffectRoot/CharacterGrowthNextView(Clone)"
        local button="ProduceDialogOverlay/FullScreen/OverlayButton"
        local now,mode,sent,handoff,layer
        pilot.time.monotonic_ms=function() return now end
        pilot.wait.change=function(ms) now=now+ms end
        pilot.recover=function() end
        pilot.state=function()
            return {screen="ScheduleEvent",advActive=true,topLayer=layer,layersActive=layer~="(none)"}
        end
        pilot.read.produce_state=function()
            local card=(mode=="changed" and now>0) and "other" or "ttmr"
            local status=mode=="chained" and "AfterStepCharacterGrowthEvent"
                or mode=="support" and "AfterStepSupportCardEvent" or "SelectNextStep"
            return {inProgress=true,status=status,produceId="produce-003",idolCardId=card,stepId="school"}
        end
        pilot.read.produce_event=function()
            return {active=true,eventId="growth",isEventExecuted=true,choicesReady=mode=="choice",
                stepId=mode=="stale" and "other" or "school"}
        end
        pilot.read.find=function(p)
            local target=p.pattern=="OverlayButton" and button or panel
            local closed=mode~="timeout" and sent==1 and now>=1500
            return {matches={{active=not closed,path=target}}}
        end
        pilot.read.layout=function()
            if mode=="covered" then layer="OtherPresenter" end
            return {nodes={
                {active=true,path="StoryHeader/ContentArea/TitleRoot/Info/Type",text="育成課題達成"},
                {active=true,path=panel.."/BG/Context/ConditionContainer/NextLine/Title",
                    text=now>=500 and mode~="wrong" and "NEXT" or ""},
            }}
        end
        pilot.act.produce_advance=function() error("dialogue is covered") end
        pilot.act.invoke_callback=function(p)
            assert(now>=500 and p.path==button and p.expectedLayer=="(none)" and sent==0)
            sent=sent+1
            return {status="requested"}
        end
        pilot.handoff=function(kind)
            assert(kind=="produce_growth_stalled")
            handoff=true
        end
        for _,case in ipairs({"normal","chained","support","timeout","changed","stale","choice","covered","wrong"}) do
            now,mode,sent,handoff,layer=0,case,0,false,"(none)"
            run.run({args={maxProduceTicks=1}})
            local success=mode=="normal" or mode=="chained" or mode=="support"
            assert(sent==((success or mode=="timeout") and 1 or 0),mode)
            assert(handoff==not success and now>=1500,mode)
        end
    "#,
    )
    .await;
}

#[tokio::test]
async fn hif_audition_bonus_advances_only_the_foreground_pages() {
    collect(
        r#"
        local run=require("produce.run_produce")
        pilot.act.click_path=function() error("must not click the covered result") end
        local layer="AuditionBattleResultHifRewardOverlayPresenter"
        local st={screen="AuditionBattleResult",layersActive=true,topLayer=layer}
        local time,clicks,handoffs=0,0,0
        pilot.recover=function() end
        pilot.state=function() return {screen=st.screen,layersActive=st.layersActive,topLayer=st.topLayer} end
        pilot.read.produce_state=function()
            return {inProgress=true,produceId="produce-007",stepNumber=7}
        end
        pilot.time.monotonic_ms=function() return time end
        pilot.wait.change=function(ms) time=time+ms end
        pilot.read.layout=function()
            return {nodes={
                {active=true,path="ProduceDialogOverlay/FullScreen/OverlayButton",interactable=time>=500},
                {active=true,path="Canvas/UIContentArea/TapText",text=time>=1000 and "TAP" or ""},
            }}
        end
        pilot.act.invoke_callback=function(p)
            assert(p.path=="ProduceDialogOverlay/FullScreen/OverlayButton")
            assert(time>=1000 and st.screen=="AuditionBattleResult" and st.topLayer==layer)
            clicks=clicks+1
            if clicks==2 then st.topLayer="OtherOverlayPresenter" end
            return {status="requested"}
        end
        pilot.handoff=function(kind)
            assert(kind=="produce_reward_stalled")
            handoffs=handoffs+1
        end
        run.run({args={maxProduceTicks=1}})
        assert(clicks==2 and handoffs==0)
        st.topLayer=layer
        pilot.read.layout=function()
            st.topLayer="OtherOverlayPresenter"
            return {nodes={
                {active=true,path="ProduceDialogOverlay/FullScreen/OverlayButton",interactable=true},
                {active=true,path="Canvas/UIContentArea/TapText",text="TAP"},
            }}
        end
        run.run({args={maxProduceTicks=1}})
        assert(clicks==2 and handoffs==0)
        st.topLayer=layer
        st.screen="ScheduleEvent"
        run.run({args={maxProduceTicks=1}})
        assert(clicks==2 and handoffs==1)
        local function receipt(screen, presenter, label, text, button, delay, expected)
            st.screen,st.topLayer=screen,presenter
            local sent=0
            local path=button or "ProduceDialogOverlay/FullScreen/OverlayButton"
            pilot.read.layout=function()
                return {nodes={{active=true,path=path,interactable=true},{active=true,path=label,text=text}}}
            end
            pilot.act.invoke_callback=function(p)
                assert(p.path==path and p.expectedLayer==(button and presenter or nil))
                sent=sent+1
                return {status="requested"}
            end
            local deadline=time+delay
            pilot.wait.change=function(ms)
                time=time+ms
                if time>=deadline then st.topLayer="(none)" end
            end
            run.run({args={maxProduceTicks=1}})
            assert(sent==expected and handoffs==1 and st.topLayer=="(none)")
        end
        receipt("ScheduleEvent","CustomItemCustomizeAnimationOverlayPresenter",
            "Canvas/UIContentArea/ContentRoot/Title/Title","カスタマイズ完了",nil,2500,1)
        receipt("ScheduleStoryPlayer","DearnessLevelUpReceiveOverlayPresenter",
            "Canvas/UIContentArea/WarningText","※獲得/強化した親愛度効果は次回のプロデュースから反映されます",
            "Canvas/UIContentArea/TapButtonRoot/Button",5000,2)
    "#,
    )
    .await;
}

#[tokio::test]
async fn hif_final_resumes_existing_memory_without_creating_it_again() {
    collect(
        r#"
        local root="ScreenCanvas/MemoryCreate/MemoryCreateRoot/"
        local ending=root.."MemoryGenEndAnimationMidtermExam(Clone)/Root/"
        local phase,now="animation",0
        pilot.time.monotonic_ms=function() return now end
        pilot.wait.change=function(ms) now=now+ms end
        pilot.state=function() return {screen=phase=="home" and "home" or "ProduceResult"} end
        pilot.read.produce_state=function()
            return {produceId="produce-008",idolCardId="idol",stepNumber=9,produceScore=15227,
                inProgress=phase~="home",status=phase=="home" and "Finished" or "Result",
                evaluation={rank="SPlus",source="UserProduceProgress.ResultMemory.Grade"}}
        end
        pilot.read.layout=function()
            local function node(path,text)
                return {active=true,clickable=true,interactable=true,path=path,text=text}
            end
            return {nodes={
                node(root.."MemoryGenBeforeStartAnimation/Root/Button"),
                node(ending.."Text_memory/Text_memory","メモリー生成完了"),
                node(ending.."Text_TAP",now>=500 and "TAP" or ""),
                node("ProduceDialogOverlay/FullScreen/OverlayButton"),
            }}
        end
        pilot.act.click_path=function(p)
            assert(now>=500 and p.path=="ProduceDialogOverlay/FullScreen/OverlayButton" and phase=="animation")
            phase="home"
            return {status="requested"}
        end
        local out=require("produce.run_produce").run({args={mode="settle",resumeAnimation=true}})
        assert(out.completed and out.memoryObserved and out.produceScore==15227)
    "#,
    )
    .await;
}

#[tokio::test]
async fn selection_memory_uses_the_hif_animation_and_never_repeats_creation() {
    collect(
        r#"
        local root="ScreenCanvas/SelectionMemoryCreate/MemoryCreateRoot/"
        local start=root.."SelectionMemoryGenBeforeStartAnimation(Clone)/Root/"
        local ending=root.."SelectMemoryGenStartAnimation(Clone)/Root/ResultAnimationRoot/"
        local detail="ScreenCanvas/SelectionMemoryDetail/SelectionMemoryDetailView/ScreenHeaderFooterCanvas/ContentArea/SelectionMemoryDetailCloseButton"
        local reward="ScreenCanvas/ContentArea/RewardContent/Button/RewardGoNextButton"
        local complete="ScreenHeaderFooterCanvas/ContentArea/PaperArea/BottomRoot/Button/ProduceCompleteButton"
        local tag="ScreenHeaderFooterCanvas/ContentArea/Base/InfoUIRoot/Root/NameHeader/CharacterNameBg/CharacterNameTag/Title"
        local phase="animation"
        local creates,taps,time=0,0,0
        pilot.time.monotonic_ms=function() return time end
        pilot.wait.change=function(ms) time=time+ms end
        pilot.state=function()
            return {screen=phase=="home" and "home" or phase=="last" and "ProduceResultLastHifQualify" or "ProduceResult"}
        end
        pilot.read.produce_state=function()
            return {produceId="produce-007",idolCardId="idol",stepNumber=20,
                status=phase=="home" and "Finished" or (phase=="reward" or phase=="last") and "EndingCharacterDearnessStory" or "Result",
                inProgress=phase~="home",
                evaluation={rank="SPlus",source="UserProduceProgress.ResultSelectionMemory.Grade"}}
        end
        pilot.read.layout=function()
            local function node(path,text)
                return {active=true,clickable=true,interactable=true,path=path,text=text}
            end
            if phase=="last" then return {nodes={node(complete),node(complete.."/ButtonRoot/Main/Text","完了する"),
                node(tag,"選抜試験突破者")}} end
            if phase=="reward" then return {nodes={node(reward),node(reward.."/ButtonRoot/Main/Text","次へ")}} end
            if phase=="detail" then return {nodes={node(detail),node(detail.."/ButtonRoot/Main/Text","次へ")}} end
            return {nodes={
                node("ScreenCanvas/MemoryCreate/MemoryCreateRoot/MemoryGenBeforeStartAnimation/Root/Button"),
                node(start.."Button"),node(start.."Text_memory","SELECTION MEMORY"),
                node(start.."Button/Button_Outline/Button_Idol_color/Name","生成"),
                node(ending.."Text_memory/Text_memory","選抜試験メモリー\n生成完了"),
                node("ProduceDialogOverlay/FullScreen/OverlayButton"),
            }}
        end
        pilot.act.click_path=function(p)
            if p.path==start.."Button" then creates=creates+1
            elseif p.path==detail and phase=="detail" then phase="reward"
            elseif p.path==reward and phase=="reward" then phase="last"
            elseif p.path==complete and phase=="last" then phase="home"
            else
                assert(p.path=="ProduceDialogOverlay/FullScreen/OverlayButton" and creates==1)
                taps=taps+1
                if taps==2 then phase="detail" end
            end
            return {status="requested"}
        end
        local out=require("produce.run_produce").run({args={mode="settle"}})
        assert(out.completed and out.memoryObserved and creates==1 and taps==2)
        phase="last"
        local attempts=0
        pilot.act.click_path=function(p)
            assert(p.path==complete and p.expectedLayer=="(none)")
            attempts=attempts+1
            return {status="blocked",message="blocked: CanvasGroup(Button)"}
        end
        local blocked=require("produce.run_produce").run({args={mode="settle"}})
        assert(not blocked.completed and blocked.error:find("blocked: CanvasGroup(Button)",1,true))
        assert(attempts>0 and attempts<=16 and creates==1)
    "#,
    )
    .await;
}

#[tokio::test]
async fn hif_resume_closes_only_the_verified_post_qualifier_start_page() {
    collect(
        r#"
        local run=require("produce.run_produce")
        local home="Canvas/ContentArea/FooterRoot/FooterTransitionRoot/HorizontalLayout/HomeButtonRoot/HomeButton"
        local header="ScreenCanvas/ContentArea/HeaderContent/ProducePrepareProgressTitle/HifFinalRoundFromResultTitle/Background/Confirm/TItle"
        local skip="Canvas/Root/VerticalAdvMenu/SkipButton"
        local sheet="Canvas/UIContentArea/SheetMoveRoot/SheetRoot/"
        local phase,now,clicks,confirms="story",0,0,0
        local fromResult,finished,observed,skipAllowed=true,true,true,true
        pilot.time.monotonic_ms=function() return now end
        pilot.wait.change=function(ms) now=now+ms end
        pilot.state=function()
            if phase=="home" then return {screen="home"} end
            if phase=="start" then return {screen="ProduceStart",topLayer="(none)"} end
            return {screen="ScheduleStoryPlayer",advActive=true,layersActive=phase=="confirm",
                sheetReady=true,topLayer=phase=="confirm" and "SimpleSheetPresenter" or "(none)"}
        end
        pilot.read.produce_state=function()
            local done=finished and (phase=="start" or phase=="home")
            return {produceId="produce-007",idolCardId="idol",stepNumber=20,produceScore=14528,
                status=done and "Finished" or "EndingCharacterDearnessStory",inProgress=not done,
                evaluation=observed and {rank="SPlus",source="UserProduceProgress.ResultSelectionMemory.Grade"} or {}}
        end
        pilot.read.layout=function()
            local function node(path,text)
                return {active=true,clickable=true,interactable=true,path=path,text=text}
            end
            if phase=="confirm" then
                return {nodes={node(sheet.."Title",skipAllowed and "スキップ確認" or "不明"),
                    node(sheet.."ContentRoot/Description","未読のコミュです\nスキップしますか？")}}
            end
            if phase=="story" then return {nodes={node(skip),node(skip.."/ButtonRoot/CampusText","SKIP")}} end
            return {nodes={node(home),node("ScreenCanvas/ContentArea/BottomContent/MainButton/EnterButton"),
                node(fromResult and header or "OtherHeader","開始確認")}}
        end
        pilot.act.click_path=function(p)
            assert(p.expectedLayer=="(none)")
            clicks=clicks+1
            if phase=="story" then assert(p.path==skip);phase="confirm"
            else assert(phase=="start" and p.path==home and finished and observed and fromResult);phase="home" end
            return {status="requested"}
        end
        pilot.act.sheet_confirm=function(p)
            assert(phase=="confirm" and p.expectedLayer=="SimpleSheetPresenter" and skipAllowed)
            confirms=confirms+1
            phase="start"
            return {status="requested"}
        end
        local function resume(skipStory)
            return run.run({args={mode="settle",skipUnreadStory=skipStory}})
        end
        assert(not resume(false).completed and clicks==0)
        skipAllowed=false
        assert(not resume(true).completed and confirms==0)
        phase,skipAllowed,clicks="story",true,0
        local out=resume(true)
        assert(out.completed and out.screen=="home" and out.memoryObserved and clicks==2 and confirms==1)
        phase,fromResult="start",false
        assert(not resume(true).completed and clicks==2)
        fromResult,finished=true,false
        assert(not resume(true).completed and clicks==2)
        finished,observed=true,false
        assert(not resume(true).completed and clicks==2)
        observed=true
        assert(resume(true).completed and clicks==3 and confirms==1)
    "#,
    )
    .await;
}

#[tokio::test]
async fn hif_completion_waits_for_the_button_then_for_verified_home() {
    collect(
        r#"
        local run=require("produce.run_produce")
        local complete="ScreenHeaderFooterCanvas/ContentArea/PaperArea/BottomRoot/Button/ProduceCompleteButton"
        local tag="ScreenHeaderFooterCanvas/ContentArea/Base/InfoUIRoot/Root/NameHeader/CharacterNameBg/CharacterNameTag/Title"
        local now,attempts,sent=0,0,0
        local changed=false
        pilot.time.monotonic_ms=function() return now end
        pilot.wait.change=function(ms) now=now+ms end
        pilot.state=function()
            return {screen=now>=4000 and "home" or "ProduceResultLastHifQualify",topLayer="(none)"}
        end
        pilot.read.produce_state=function()
            local done=now>=5000
            return {produceId="produce-007",idolCardId=changed and now>=500 and "other" or "idol",
                status=done and "Finished" or "EndingCharacterDearnessStory",inProgress=not done,
                evaluation={rank="SPlus",source="UserProduceProgress.ResultSelectionMemory.Grade"}}
        end
        pilot.read.layout=function()
            return {nodes={
                {active=true,path=complete,clickable=true,interactable=true},
                {active=true,path=complete.."/ButtonRoot/Main/Text",text="完了する"},
                {active=true,path=tag,text="選抜試験突破者"},
            }}
        end
        pilot.act.click_path=function(p)
            assert(p.path==complete and p.expectedLayer=="(none)" and sent==0)
            attempts=attempts+1
            if now<1000 then
                return {status="blocked",message="blocked: qualification button not hit: no receiver"}
            end
            sent=sent+1
            return {status="requested"}
        end
        local ok=run.run({args={mode="settle"}})
        assert(ok.completed and ok.memoryObserved and now>=5000 and sent==1)
        now,attempts,sent,changed=0,0,0,true
        local failed=run.run({args={mode="settle"}})
        assert(not failed.completed and failed.error=="培育对象已变化" and sent==0 and attempts==1)
    "#,
    )
    .await;
}

#[tokio::test]
async fn challenge_slot_receipts_close_once_per_slot_only_after_verified_memory() {
    collect(
        r#"
        local run=require("produce.run_produce")
        local layer="ProduceResultChallengeSlotUnlockOverlayPresenter"
        local close="Canvas/FrontUIContentArea/ButtonRoot/CircleCloseButton"
        local root="Canvas/UIContentArea/ContentRoot/"
        local now,mode,closed
        pilot.time.monotonic_ms=function() return now end
        pilot.wait.change=function(ms) now=now+ms end
        pilot.state=function()
            if closed==2 and now>=2500 then return {screen="home"} end
            return {screen="ProduceResult",layersActive=true,topLayer=layer}
        end
        pilot.read.produce_state=function()
            local ev={rank="S",source="UserProduceProgress.ResultMemory.Grade"}
            return {produceId="produce-003",idolCardId="idol",status="Finished",inProgress=false,
                evaluation=mode~="no_memory" and ev or nil}
        end
        pilot.read.layout=function()
            return {nodes={
                {active=true,path=root.."Title",text=mode=="wrong" and "Other" or "チャレンジPアイテム枠解放"},
                {active=true,path=root.."info/SlotName",text=now<1500 and "チャレンジPアイテム2枠目" or "チャレンジPアイテム3枠目"},
                {active=true,path=close,clickable=true,interactable=now>=500},
            }}
        end
        pilot.act.click_path=function(p)
            assert(mode=="normal" and p.path==close and p.expectedLayer==layer)
            assert(now>=500 and closed==(now<1500 and 0 or 1))
            closed=closed+1
            return {status="requested"}
        end
        for _,case in ipairs({"normal","wrong","no_memory"}) do
            mode,now,closed=case,0,0
            local result=run.run({args={mode="settle"}})
            assert(result.completed==(mode=="normal") and closed==(mode=="normal" and 2 or 0))
        end
    "#,
    )
    .await;
}

#[tokio::test]
async fn failed_hif_audition_settles_without_a_memory_grade() {
    let backend = MockBackend::new();
    backend
        .set_response(
            "produce_state",
            json!({
                "status":"Finished", "inProgress":false, "stepNumber":7,
                "produceId":"produce-007", "idolCardId":"idol", "produceScore":4146,
                "evaluation":{"rank":null,"source":null,"score":null}
            }),
        )
        .await;
    let files = collect_with_backend(
        r#"
        local reward="ScreenCanvas/ContentArea/RewardContent/Button/RewardGoNextButton"
        local home=false
        pilot.state=function() return {screen=home and "home" or "ProduceResult"} end
        pilot.read.layout=function()
            return {nodes={
                {path=reward,active=true,clickable=true,interactable=true},
                {path=reward.."/ButtonRoot/Main/Text",active=true,text="次へ"},
            }}
        end
        pilot.act.click_path=function(p)
            assert(not home and p.path==reward)
            home=true
            return {status="requested"}
        end
        local out=require("produce.run_produce").run({args={mode="settle"}})
        assert(out.completed and out.screen=="home" and not out.memoryObserved and out.produceScore==4146)
    "#,
        backend,
    )
    .await;
    assert_eq!(files["manifest.json"]["status"], "completed");
}

#[tokio::test]
async fn one_confirm_per_memory_then_wait_for_finished_home() {
    let files = collect(r#"
        local sheet="Canvas/UIContentArea/SheetMoveRoot/SheetRoot/"
        local layer="MemoryCreateConfirmSheetPresenter"
        local last="ScreenHeaderFooterCanvas/ContentArea/InfoUIRoot/BottomRoot/Button/ProduceCompleteButton"
        local photo="ScreenCanvas/MemorySelect/MemorySelectContentArea/"
        local create="ScreenCanvas/MemoryCreate/MemoryCreateRoot/MemoryGenBeforeStartAnimation/Root/Button"
        local tap="ProduceDialogOverlay/FullScreen/OverlayButton"
        local detail="ScreenCanvas/MemoryDetail/MemoryDetailView/FixedHeaderLayout/Canvas/UIContentArea/MemoryDetailCloseButton"
        local reward="ScreenCanvas/ContentArea/RewardContent/Button/RewardGoNextButton"
        local achieve="ScreenCanvas/ContentArea/RewardContent/Button/AchievementGoNextButton"
        local rank="ProducerRankingProduceUpdatedScoreOverlayPresenter"
        local ok="Canvas/FrontUIContentArea/ButtonRoot/ExecuteButton"
        local now,saves,finishes,taps,phase=0,0,0,0,"pick"
        pilot.time.monotonic_ms=function() return now end
        pilot.wait.change=function(ms) now=now+ms end
        pilot.recover=function() end
        pilot.state=function()
            if phase=="confirm" and saves==1 and now>=1500 then phase="create" end
            if phase=="confirm" then return {screen="ProduceResult",layersActive=true,topLayer=layer,sheetReady=true} end
            if phase=="rank" then return {screen="ProduceResultLast",layersActive=true,topLayer=rank} end
            if phase=="last" then return {screen="ProduceResultLast"} end
            if phase=="home" then return {screen="home"} end
            return {screen="ProduceResult"}
        end
        pilot.read.produce_state=function()
            local ending=phase=="pick" or phase=="confirm"
            local finished=phase=="reward" or phase=="achieve" or phase=="rank" or phase=="last" or phase=="home"
            return {inProgress=not finished,status=ending and "End" or finished and "Finished" or "Result",
                stepNumber=18,produceId="produce-006",idolCardId="idol",produceScore=21216,
                evaluation=not ending and {rank="Sss",source="UserProduceProgress.ResultMemory.Grade"} or nil}
        end
        pilot.read.layout=function()
            local function label(p,text) return {path=p,active=true,text=text} end
            local function button(p,enabled)
                return {path=p,active=true,clickable=true,interactable=enabled~=false}
            end
            return {nodes={
                label(sheet.."ContentRoot/Description","選択したフォトをメモリーとして保存しますか？"),
                label(sheet.."ContentRoot/Warning","※保存していないフォトは削除されます"),
                label(sheet.."Buttons/ExecuteButton/ButtonRoot/Main/Text","決定"),
                label(photo.."txt_pagetitle","メモリーにするフォトを選んでください"),
                label("ScreenCanvas/MemoryCreate/MemoryCreateRoot/MemoryGenEndAnimation(Clone)/Root/Text_memory/Text_memory","メモリー生成完了"),
                label("Canvas/UIContentArea/ContentRoot/ScoreRoot/TotalScoreRoot/ScoreLabel","合計プロデューサーランキングPt"),
                label(ok.."/ButtonRoot/Main/Text","OK"),label(reward.."/ButtonRoot/Main/Text","次へ"),
                button(sheet.."Buttons/ExecuteButton"),button(photo.."SelectButton",phase=="pick"),button(create),
                button(tap),button(detail,phase=="details"),button(reward),button(achieve,phase=="achieve"),
                button(ok),button(last)}}
        end
        pilot.act.sheet_confirm=function(p)
            assert(phase=="confirm" and p.expectedLayer==layer and saves==0)
            saves=saves+1
            return {status="requested"}
        end
        pilot.act.click_path=function(p)
            if phase=="pick" then assert(p.path==photo.."SelectButton");phase="confirm"
            elseif phase=="create" then assert(p.path==create);phase="tap"
            elseif phase=="tap" then
                assert(p.path==tap);taps=taps+1
                if taps==4 then phase="details" end
            elseif phase=="details" then assert(p.path==detail);phase="reward"
            elseif phase=="reward" then assert(p.path==reward);phase="achieve"
            elseif phase=="achieve" then assert(p.path==achieve);phase="rank"
            elseif phase=="rank" then assert(p.path==ok and p.expectedLayer==rank);phase="last"
            elseif phase=="last" then
                assert(p.path==last and finishes==0)
                finishes=finishes+1
                phase="home"
            else error("unexpected click "..phase) end
            return {status="requested"}
        end
        local result=require("produce.run_produce").run({args={}})
        assert(result.completed and result.memoryObserved and result.screen=="home" and saves==1 and taps==4 and finishes==1)
    "#).await;
    assert_eq!(files["manifest.json"]["status"], "completed");
}

#[tokio::test]
async fn failed_handoff_keeps_the_observed_reason_even_during_async_unwind() {
    let files = collect(
        r#"
        local ok=pcall(function()
            local cfg={recordDeckDecisions=true}
            local trace <close> = require("produce.observations").new(cfg)
            trace:start("produce",cfg,{})
            trace:event({kind="handoff",reason="exam reward still selected"})
            error(function() end)
        end)
        assert(not ok)
    "#,
    )
    .await;
    assert_eq!(files["manifest.json"]["status"], "interrupted");
    assert_eq!(
        files["manifest.json"]["reason"],
        "exam reward still selected"
    );
}

#[tokio::test]
async fn automatic_audition_preserves_the_previous_ready_schedule() {
    let files = collect(
        r#"
        local cfg = {recordDeckDecisions=true}
        local trace <close> = require("produce.observations").new(cfg)
        trace:start("produce",cfg,{})
        local ps={stepNumber=8,pendingStepNumber=9,producePoint=358,vocal=558}
        pilot.read.produce_state=function() return ps end
        trace:schedule(ps,{pendingStepNumber=9},"Customize","test",{})
        ps={stepNumber=9,stepType="Customize",status="SelectNextStep",offeredStepNumber=10,
            producePoint=98,vocal=558,deckContext={cards={{number=1,id="A",customizeCount=3}}}}
        trace:checkpoint("audition_briefing")
        ps={stepNumber=10,stepType="AuditionMid1",status="StepAction",inProgress=true,
            vocal=561,producePoint=98,deckContext={cards={{number=1,id="A",customizeCount=3}}}}
        trace:checkpoint("exam_start")
        trace:finish("incomplete","test")
    "#,
    )
    .await;
    let day = files["produce.jsonl"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "produce_day" && r["stepNumber"] == 9)
        .unwrap();
    assert_eq!(day["delta"]["producePoint"], -260);
    assert_eq!(day["delta"]["vocal"], 0);
    assert_eq!(day["nextObservation"]["vocal"], 561);
    assert_eq!(day["after"]["deckContext"]["cards"][0]["customizeCount"], 3);
}

#[tokio::test]
async fn automatic_exam_and_fallback_preserve_the_overlay_and_unconfirmed_exit() {
    let files = collect(
        r#"
        local cfg = {recordDeckDecisions=true}
        local trace <close> = require("produce.observations").new(cfg)
        trace:start("produce",cfg,{})
        local ps = {stepNumber=8,pendingStepNumber=9,status="SelectNextStep",inProgress=true,
            week=2,day=3,vocal=200,deckContext={cards={{number=1,id="A"}}}}
        pilot.read.produce_state=function() return ps end
        trace:schedule(ps,{pendingStepNumber=9},"Customize","test",{})
        ps={stepNumber=10,stepType="AuditionMid1",inProgress=true,week=2,day=4,
            vocal=300,deckContext={cards={{number=1,id="A",customizeCount=1}}}}
        local ex={active=true,currentTurn=2,stepType=ps.stepType,score=99,
            selectOverlay={active=true,min=1,max=1,cards={{id="A"},{id="B"}}}}
        trace:exam_start(ex,{phase="midterm"},{})
        local dec=pilot.solver.exam_session_step(ex,{})
        assert(dec.action[1]=="select" and dec.action[2][1]==0)
        trace:finish("incomplete","test")
    "#,
    )
    .await;
    let rows = files["produce.jsonl"].as_array().unwrap();
    let days: Vec<_> = rows.iter().filter(|r| r["kind"] == "produce_day").collect();
    assert_eq!(days.len(), 2);
    assert!(days[0]["after"].is_null());
    assert_eq!(days[0]["nextObservation"]["stepNumber"], 10);
    assert_eq!(days[1]["origin"], "first_observation");
    let exam = &files["exams/01_midterm.jsonl"];
    assert_eq!(exam[0]["data"]["opening"], false);
    assert_eq!(exam[1]["liveState"]["selectOverlay"]["cards"][1]["id"], "B");
    assert_eq!(exam[1]["stepNumber"], 10);
    assert_eq!(
        files[exam[1]["mismatch"].as_str().unwrap()]["kind"],
        "solver_fallback"
    );
    assert_eq!(exam[2]["data"]["source"], "unconfirmed");
    assert!(exam[2]["data"]["score"].is_null());
}
