use pilot_core::{HandoffMode, MockBackend, PilotConfig, PilotEngine};
use pilot_lua::LuaRunner;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Arc};

async fn collect(script: &str) -> Value {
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
    let engine =
        PilotEngine::new(cfg, Arc::new(MockBackend::new()), HandoffMode::CliFailFast).unwrap();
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
