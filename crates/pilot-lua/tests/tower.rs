use pilot_core::{HandoffMode, MockBackend, PilotConfig, PilotEngine};
use pilot_lua::LuaRunner;
use std::{fs, path::PathBuf, sync::Arc};

async fn scenario(name: &str, code: &str) {
    let tmp = std::env::temp_dir().join(format!("pilot_tower_{name}_{}", std::process::id()));
    let cfg = PilotConfig {
        config_dir: tmp.join("config"),
        runs_dir: tmp.join("runs"),
        data_dir: tmp.join("data"),
        master_pack_path: tmp.join("missing.gkmp"),
        ..PilotConfig::default()
    };
    let backend = Arc::new(MockBackend::new());
    let engine = PilotEngine::new(cfg, backend.clone(), HandoffMode::CliFailFast).unwrap();
    let runner = LuaRunner::new(
        engine,
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
    );
    let fixture = r#"
        local tower = require("events.tower")
        local now, day, phase, character = 0, "today", "home", "hski"
        local starts, solves, resets, applied, calls = {}, 0, 0, 0, {}
        local jumps, previousCharacter, homeAt = {}, nil, nil
        local cleared, floor, winUntil = 1, 0, 2
        local best, earned, border = {}, {}, 2
        local function stars(n) return best[n] or (n<=cleared and 3 or 0) end
        pilot.tower_retire_allowed=true
        local deck, delay, after, fault = "", 0
        local opponents, expectedScore, expectedEffort
        local roster, selected, reports = nil, {}, {}
        local publish = pilot.progress
        pilot.progress = function(batch)
            publish(batch)
            local row=batch.results[#batch.results]
            reports[#reports+1]={id=row.characterId,phase=row.phase,completed=row.completed,
                cleared=batch.cleared, attempts=batch.attempts, total=row.total}
        end
        local requested = {status="requested"}
        local function run(id)
            return tower.run({args={characterId=id or "hski",solverBudgetMs=750}})
        end
        local function auto()
            return tower.run({args={characterId="hski",solverBudgetMs=750,autoRetire=true,maxFloors=1}})
        end
        local function losing()
            opponents={isStaticNpcScore=false,npcs={
                {number=1,currentScore=0,scoreList={10,35}},
                {number=2,currentScore=0,scoreList={50,40}},
                {number=3,currentScore=0,scoreList={22,8}},
            },ranks={{rank=1,examBattleRank=2,conditions={}}}}
            expectedScore=44
        end
        local function replay(previous, score)
            losing()
            border, expectedScore, best[1] = 3, score, previous
            opponents.ranks={
                {rank=3,examBattleRank=1,conditions={{examTriggerId="extra",count=1}}},
                {rank=1,examBattleRank=3,conditions={}},
                {rank=2,examBattleRank=2,conditions={}},
            }
        end
        pilot.time.monotonic_ms = function() return now end
        pilot.wait.change = function(ms)
            now = now + ms
            if fault=="cancel" and calls[#calls]=="start" then error("cancelled") end
        end
        pilot.state = function()
            if homeAt and now>=homeAt then phase,homeAt,previousCharacter="home",nil,nil end
            local screens={home="HomeTop",top="TowerTop",stage="TowerStage",battle="TowerBattleConfirm",
                play="Exam",score="TowerResult",rank="TowerResult",ranking_update="TowerResult"}
            return {screenState=screens[phase],screen=phase,loading=homeAt~=nil,layersActive=fault=="popup"}
        end
        pilot.nav.goto_screen = function(target)
            jumps[#jumps+1]=target
            if target=="home" then
                assert(phase=="stage" or phase=="top")
                if fault=="reject_home" then return {status="blocked",message="home blocked"} end
                if fault~="no_home" then homeAt=now+500 end
            else
                assert(target=="TowerTop" and phase=="home")
                phase="top"
            end
            return requested
        end
        pilot.solver.require_master = function() end
        pilot.solver.exam_session_reset = function() resets=resets+1 end
        pilot.solver.exam_session_step = function(ex, opts)
            assert(opts.mode=="open-gnrpa" and opts.useDrinks==false and not opts.targetScore)
            assert(opts.effort==expectedEffort and opts.effortPhase==(expectedEffort and "tower"))
            assert(opts.budgetMs==(expectedEffort and 1500 or 750))
            solves=solves+1
            local action = ex.selectOverlay and {"select",{0}} or ex.hand[1] and {"play",0} or {"end"}
            return {mode=fault=="fallback" and "fallback" or opts.mode,action=action,
                seedLocked=true,expectedScore=expectedScore}
        end
        pilot.read.tower_state = function(p)
            if roster and phase=="home" then
                character=p.characterId
                local profile=roster[character]
                if profile then
                    cleared,winUntil=profile.cleared,profile.winUntil
                    day=profile.day or day
                end
            end
            assert(p.characterId==character or (p.characterId=="" and
                (phase=="score" or phase=="rank" or phase=="ranking_update")))
            if after and now>=delay then phase, after=after,nil end
            local s = {accountDay=day,characterId=character,towerId="t-"..character,
                phase=phase,layer="",guard="",floor=0,ready=true,data={}}
            if phase=="top" and roster and not roster[character] then
                s.phase,s.towerId,s.ready="unavailable",nil,false
                return s
            end
            if phase=="home" or phase=="top" then return s end
            if phase=="stage" then
                if previousCharacter or fault=="wrong_after_choose" then
                    s.phase,s.towerId="wrong_character","t-ttmr"
                    return s
                end
                local floors = {}
                for n=3,1,-1 do
                    floors[#floors+1]={floor=n,clearRank=stars(n),available=n<=cleared+1 and stars(n)<3}
                end
                s.data={floors=floors,total=3,inProgress=fault=="unfinished" and calls[#calls]=="confirm_retire"}
                if calls[#calls]=="confirm_retire" and fault~="missing_exit" then
                    s.data.lastFloor=fault=="wrong_exit" and floor+1 or floor
                    s.data.retired=true
                end
                return s
            end
            s.floor=floor
            if phase=="battle" then
                s.guard=deck
                s.data={canAuto=true,canStart=deck~=""}
            elseif phase=="auto_prompt" then
                s.layer,s.guard="SimpleSheetPresenter","prompt"..floor
                if fault=="reset" then s.phase="blocked" end
            elseif phase=="formation" then
                s.layer="TowerAutoConfirmSheetPresenter"
                s.guard="deck"..floor
                if fault=="sheet" then s.layer="UnknownSheetPresenter" end
            elseif phase=="play" or phase=="select" or phase=="end" then
                s.phase,s.guard="exam",phase..floor
                if phase=="play" then s.opening="opening"..floor end
                s.data={active=true,isInProgress=true,isInitialized=true,currentTurn=1,
                    examCardPlayCount=0,limitTurn=2,clearBorder=border,opponents=opponents,
                    hand=phase=="play" and {{id="card",guid="a"}} or {},isShowTurnEndButton=phase=="end"}
                if phase=="select" then
                    s.layer="ProduceCardSelectorOverlayPresenter"
                    s.data.selectOverlay={active=true,selectorId=144}
                    s.ready=now>=delay+500
                end
            elseif phase=="retire_confirm" then
                s.layer=fault=="wrong_sheet" and "TowerMenuRetrySheetPresenter" or "SimpleSheetPresenter"
                s.opening=fault=="changed" and "different" or "opening"..floor
                s.guard="prompt"..floor
                s.ready=now>=delay+250
            elseif phase=="turn_confirm" then
                s.layer,s.guard="ExamTurnEndConfirmSheetPresenter","1"
            elseif phase=="score" or phase=="rank" or phase=="ranking_update" then
                s.guard="result"..floor
                s.data={isWin=floor<=winUntil,clearRank=floor<=winUntil and (earned[floor] or 3) or 0,score=123}
                if fault=="wrong_result" then s.floor=floor+1 end
                if phase=="ranking_update" then
                    s.layer,s.rankingId="ProducerRankingProduceUpdatedScoreOverlayPresenter",88
                end
            end
            return s
        end
        pilot.act.tower_action = function(p)
            local live=pilot.read.tower_state(p)
            assert(live.guard==p.guard and live.phase==p.phase and p.towerId==live.towerId and p.accountDay==day)
            assert((p.expectedLayer or "")==live.layer and p.floor==live.floor)
            calls[#calls+1]=p.op
            if phase=="battle" or phase=="formation" or phase=="auto_prompt" then
                assert(p.expectedClearRank==stars(floor))
            end
            if p.op=="choose" then
                selected[#selected+1]=p.characterId
                phase="stage"
            elseif p.op=="open" then
                assert(p.number<=cleared+1 and stars(p.number)<3 and p.expectedClearRank==stars(p.number))
                phase,floor="battle",p.number
            elseif p.op=="auto" then
                phase=fault=="direct" and "formation" or "auto_prompt"
            elseif p.op=="confirm_auto" then
                assert(p.expectedLayer=="SimpleSheetPresenter" and p.guard=="prompt"..floor)
                delay,after=now+500,"formation"
            elseif p.op=="close_formation" then
                applied=applied+1
                deck,phase=fault=="deck" and "other" or live.guard,"battle"
            elseif p.op=="start" then
                assert(deck=="deck"..floor)
                starts[#starts+1]=floor
                if fault=="lost" then error("dispatched: timeout") end
                if fault=="reject" then return {status="blocked",message="formation changed"} end
                if fault~="cancel" then phase="play" end
            elseif p.op=="request_retire" then
                assert(p.opening==live.opening and phase=="play" and p.expectedLayer==nil)
                delay,after=now+500,"retire_confirm"
            elseif p.op=="confirm_retire" then
                assert(p.opening==live.opening and live.ready and p.expectedLayer=="SimpleSheetPresenter")
                if fault=="lost_retire" then error("dispatched: timeout") end
                if fault=="reject_retire" then return {status="blocked",message="stale prompt"} end
                delay,after=now+750,"stage"
            elseif p.op=="play" then
                assert(p.index==0 and p.cardGuid=="a" and phase=="play")
                if fault~="stuck" then delay,after=now+500,"select" end
            elseif p.op=="select" or p.op=="skip_select" then
                assert(live.ready and p.selectorId==144)
                if p.op=="select" then assert(p.indices[1]==0) else assert(p.indices==nil) end
                phase="end"
            elseif p.op=="end" then
                phase="turn_confirm"
            elseif p.op=="confirm_end" then
                delay,after=now+750,"score"
            elseif p.op=="confirm_score" then
                if floor>winUntil then phase="stage"
                elseif fault=="ranking" then delay,after=now+750,"ranking_update"
                else delay,after=now+750,"rank" end
            elseif p.op=="close_ranking" then
                assert(p.rankingId==88 and p.expectedLayer=="ProducerRankingProduceUpdatedScoreOverlayPresenter")
                delay,after=now+750,"rank"
            elseif p.op=="confirm_rank" then
                phase="stage"
                if fault~="stale" then
                    if best[floor] or earned[floor] then best[floor]=math.max(stars(floor),live.data.clearRank) end
                    cleared=math.max(cleared,floor)
                end
            else error("unexpected action "..p.op) end
            return requested
        end
    "#;
    let result = runner
        .eval_snippet(&format!("{fixture}\n{code}"), false)
        .await;
    drop(runner);
    fs::remove_dir_all(tmp).unwrap();
    result.unwrap();
    assert!(backend.recorded_calls().await.is_empty());
}

#[tokio::test]
async fn delayed_deck_result_and_ranking_are_consumed_once() {
    scenario("ranking", r#"
        fault="ranking"
        local read=pilot.read.tower_state
        local formationAt,resultAt
        pilot.read.tower_state=function(p)
            local s=read(p)
            if s.phase=="formation" then
                formationAt=formationAt or now
                if now<formationAt+750 then s.guard,s.ready="",false end
            elseif s.phase=="score" then
                resultAt=resultAt or now
                if now<resultAt+32000 then s.phase,s.ready="result",false end
            end
            return s
        end
        local r=tower.run({args={characterId="hski",maxFloors=1,solverBudgetMs=750}})
        assert(r.cleared==1 and #starts==1 and applied==1 and now>=resultAt+32000)
        assert(table.concat(calls,","):match("confirm_score,close_ranking,confirm_rank$"))
    "#).await;
}

#[tokio::test]
async fn recovery_requires_same_day_and_floor_and_never_repeats_a_loss() {
    scenario("recover_result", r#"
        phase,floor,winUntil="score",2,1
        for _,key in ipairs({"yesterday/hski/t-hski","today/ttmr/t-hski","today/hski/other"}) do
            pilot.config.save("events.tower.attempts",{[key]={["2"]=true}})
            assert(not pcall(run) and #calls==0)
        end
        pilot.config.save("events.tower.attempts",{["today/hski/t-hski"]={["1"]=true}})
        assert(not pcall(run) and #calls==0)
        pilot.config.save("events.tower.attempts",{["today/hski/t-hski"]={["2"]=true}})
        assert(run().reason=="already_attempted" and #starts==0)
        assert(table.concat(calls,",")=="confirm_score,choose")
    "#).await;
    scenario("changed_ranking", r#"
        phase,floor="ranking_update",2
        pilot.config.save("events.tower.attempts",{["today/hski/t-hski"]={["2"]=true}})
        local read=pilot.read.tower_state
        pilot.read.tower_state=function(p)
            local s=read(p)
            if p.characterId~="" then s.guard="different" end
            return s
        end
        assert(not pcall(run) and #calls==0)
    "#).await;
}

#[tokio::test]
async fn opening_fallback_stops_before_play_or_retirement() {
    scenario("opening_fallback", r#"
        losing()
        pilot.solver.exam_session_step=function(ex)
            ex.hand[1].playable=true
            return {mode="seedlock-fast",action={"play",0},
                raw={fallbackReason="open search failed: no valid action sequence found"}}
        end
        local ok,err=pcall(auto)
        assert(not ok and tostring(err):find("no valid action sequence found"))
        assert(#starts==1 and calls[#calls]=="start")
    "#).await;
}

#[tokio::test]
async fn empty_selection_only_skips_optional_menus() {
    scenario("optional", r#"
        local read,solve=pilot.read.tower_state,pilot.solver.exam_session_step
        pilot.read.tower_state=function(p)
            local s=read(p)
            if s.data.selectOverlay then s.data.selectOverlay.min=fault=="mandatory" and 1 or 0 end
            return s
        end
        pilot.solver.exam_session_step=function(ex,opts)
            local d=solve(ex,opts)
            if ex.selectOverlay then d.action={"select",{}} end
            return d
        end
        local r=tower.run({args={characterId="hski",maxFloors=1,solverBudgetMs=750}})
        assert(r.cleared==1 and table.concat(calls,","):find("play,skip_select,end"))
        phase,day,fault,cleared,calls="stage","tomorrow","mandatory",1,{}
        assert(not pcall(run) and calls[#calls]=="play")
    "#).await;
}

#[tokio::test]
async fn navigation_recovers_loading_error_without_a_second_jump() {
    scenario("nav_recover", r#"
        local state=pilot.state
        local recovered=0
        pilot.state=function()
            local s=state()
            if phase=="top" and recovered==0 then s.errorSheetActive,s.loading=true,true end
            return s
        end
        pilot.recover=function() recovered=recovered+1 end
        cleared=3
        assert(run().reason=="complete" and recovered==1 and #jumps==1 and #starts==0)
    "#).await;
}

#[tokio::test]
async fn all_characters_skip_unavailable_and_finished_then_continue_after_defeat() {
    scenario("all", r#"
        roster={hski={cleared=1,winUntil=1},fktn={cleared=3},amao={cleared=2,winUntil=3}}
        local r=run("all")
        assert(r.ok and r.reason=="finished" and #r.results==14 and r.attempts==2 and r.cleared==1)
        assert(table.concat(selected,",")=="hski,fktn,amao")
        assert(r.results[1].reason=="defeat" and r.results[1].completed==1)
        assert(r.results[2].reason=="unavailable" and r.results[3].reason=="complete")
        assert(r.results[4].completed==3 and r.results[4].total==3 and r.results[4].cleared==1)
        local saw=false
        for _,report in ipairs(reports) do
            if report.id=="amao" and report.phase=="exam" then
                saw=true
                assert(report.completed==2 and report.total==3 and report.cleared==0 and report.attempts==2)
            end
        end
        assert(saw and reports[#reports].cleared==1)
        local again=run("all")
        assert(again.results[1].reason=="already_attempted" and again.results[4].reason=="already_attempted")
        assert(again.attempts==0 and #starts==2)
    "#).await;
}

#[tokio::test]
async fn global_limit_includes_retirements_and_prevents_extra_selection() {
    scenario(
        "limit_all",
        r#"
        roster={hski={cleared=0},ttmr={cleared=0},fktn={cleared=0}}
        losing()
        local r=tower.run({args={characterId="all",solverBudgetMs=750,maxFloors=2,autoRetire=true}})
        assert(r.reason=="limit" and r.attempts==2 and #r.results==2 and r.cleared==0)
        assert(r.results[1].reason=="retired" and r.results[2].reason=="retired")
        assert(table.concat(selected,",")=="hski,ttmr" and table.concat(starts,",")=="1,1")
        assert(pilot.config.read("events.tower").characterId=="")
    "#,
    )
    .await;
}

#[tokio::test]
async fn all_characters_stop_on_unknown_delivery_cancellation_or_changed_day() {
    scenario(
        "stop_all",
        r#"
        roster={hski={cleared=1,winUntil=1},ttmr={cleared=1,winUntil=1,day="tomorrow"}}
        for _,problem in ipairs({"lost","cancel","wrong_result","reset","newday"}) do
            phase,after,day,fault,selected,calls="stage",nil,problem,problem,{},{}
            assert(not pcall(run,"all") and table.concat(selected,",")=="hski",problem)
        end
    "#,
    )
    .await;
}

#[tokio::test]
async fn guarded_retirement_waits_for_exit_and_never_retries() {
    scenario(
        "retire",
        r#"
        pilot.tower_retire_allowed=false
        assert(not pcall(run) and not pcall(auto) and #jumps==0 and #calls==0)
        pilot.tower_retire_allowed=true
        losing()
        local r=auto()
        assert(r.ok and r.status=="retired" and r.floor==2 and r.cleared==0 and r.score==nil)
        assert(not r.prediction.predictedWin and solves==1 and phase=="stage")
        assert(table.concat(calls,","):match("start,request_retire,confirm_retire$"))
        assert(run().reason=="already_attempted" and #starts==1 and applied==1)
        assert(pilot.config.read("events.tower").autoRetire==true)
    "#,
    )
    .await;
}

#[tokio::test]
async fn replays_in_floor_order_skipping_three_stars_and_daily_attempts() {
    scenario("replay_order", r#"
        cleared,winUntil,best[1],earned[1]=2,3,1,2
        local r=run()
        assert(r.ok and r.reason=="already_attempted" and r.floor==3 and r.completed==3 and r.stars==8)
        assert(table.concat(starts,",")=="1,3" and r.attempts==2 and r.cleared==2)
        assert(run().reason=="already_attempted" and #starts==2)
        day,earned[1]="tomorrow",3
        local done=run()
        assert(done.reason=="complete" and done.stars==9 and table.concat(starts,",")=="1,3,1")
        assert(not pcall(tower.plan,{total=1,floors={{floor=1,clearRank=4,available=true}}}))
    "#).await;
}

#[tokio::test]
async fn default_retirement_compares_the_next_star_even_when_passing() {
    scenario("replay_retire", r#"
        for previous=1,2 do
            day="day"..previous
            replay(previous,previous==1 and 44 or 46)
            local r=run()
            local p=r.prediction
            assert(r.status=="retired" and r.floor==1 and r.attempts==1 and solves==previous)
            assert(p.predictedWin and not p.canImprove and p.targetStars==previous+1)
            assert(p.opponentScore==(previous==1 and 45 or 90) and stars(1)==previous)
            assert(table.concat(calls,","):match("start,request_retire,confirm_retire$"))
        end
        local nextRun=auto()
        assert(nextRun.floor==2 and table.concat(starts,",")=="1,1,2")
    "#).await;
}

#[tokio::test]
async fn replays_preserve_the_best_and_only_retire_on_reliable_rank_shortfall() {
    scenario("replay_keep", r#"
        for _,case in ipairs({"upgrade","trigger","tie","missing","duplicate","disabled"}) do
            day,calls=case,{}
            replay(case=="upgrade" and 1 or 2,case=="trigger" and 91 or 46)
            earned[1]=case=="upgrade" and 2 or 1
            if case=="tie" then expectedScore=90
            elseif case=="missing" then table.remove(opponents.ranks,1)
            elseif case=="duplicate" then opponents.ranks[4]=opponents.ranks[1]
            elseif case=="disabled" then
                pilot.config.save("events.tower",{autoRetire=false})
                pilot.tower_retire_allowed=false
            end
            local r=tower.run({args={characterId="hski",maxFloors=1,solverBudgetMs=750}})
            assert(r.reason=="limit" and r.nextFloor==2 and r.stars==2 and r.completed==1,case)
            assert(r.cleared==1 and not table.concat(calls,","):find("retire"),case)
            if case=="upgrade" or case=="trigger" then assert(r.prediction.canImprove)
            elseif case=="disabled" then assert(not r.prediction.canImprove)
            else assert(not r.prediction) end
        end
    "#).await;
}

#[tokio::test]
async fn replay_recovery_and_retirement_verify_the_previous_stars() {
    scenario("replay_recover", r#"
        replay(2,46)
        local read=pilot.read.tower_state
        pilot.read.tower_state=function(p)
            local s=read(p)
            if s.data.retired then s.data.floors[3].clearRank=0 end
            return s
        end
        assert(not pcall(run) and #starts==1 and calls[#calls]=="confirm_retire")
        pilot.read.tower_state=read
        day,fault,earned[1]="later","wrong_result",1
        assert(not pcall(tower.run,{args={characterId="hski",solverBudgetMs=750,autoRetire=false}}))
        assert(phase=="score" and #starts==2)
        fault=nil
        local r=auto()
        assert(stars(1)==2 and r.floor==2 and table.concat(starts,",")=="1,1,2")
    "#).await;
}

#[tokio::test]
async fn ambiguous_or_rejected_retirement_stops_without_further_input() {
    scenario("retire_guard", r#"
        losing()
        for _,problem in ipairs({"wrong_sheet","changed","wrong_exit","missing_exit","lost_retire","reject_retire","unfinished"}) do
            fault,day,phase,calls,after=problem,problem,"stage",{},nil
            local ok,err=pcall(auto)
            assert(not ok,problem)
            if problem=="reject_retire" then assert(tostring(err):find("stale prompt")) end
            local sent=table.concat(calls,",")
            if problem=="wrong_sheet" or problem=="changed" then
                assert(sent:match("start,request_retire$"),sent)
            else
                assert(sent:match("start,request_retire,confirm_retire$"),sent)
            end
        end
    "#).await;
}

#[tokio::test]
async fn uncertain_or_winning_prediction_keeps_playing() {
    scenario(
        "retire_keep",
        r#"
        for _,case in ipairs({"tie","missing","win","trigger"}) do
            losing()
            day,phase,cleared,calls=case,"stage",1,{}
            if case=="tie" then expectedScore=45
            elseif case=="missing" then opponents.npcs[2].scoreList=nil
            elseif case=="win" then expectedScore=46
            else opponents.ranks[1].conditions={{count=2}} end
            local r=auto()
            assert(r.cleared==1 and not table.concat(calls,","):find("retire"))
        end
    "#,
    )
    .await;
}

#[tokio::test]
async fn opening_schedule_predicts_rank_without_overriding_the_receipt() {
    scenario(
        "forecast",
        r#"
        opponents={isStaticNpcScore=false,npcs={
            {number=1,currentScore=0,scoreList={10,35}},
            {number=2,currentScore=0,scoreList={50,40}},
            {number=3,currentScore=0,scoreList={22,8}},
        },ranks={{rank=2,examBattleRank=1,conditions={{count=1}}},{rank=1,examBattleRank=2,conditions={}}}}
        local ex={currentTurn=1,examCardPlayCount=0,limitTurn=2,clearBorder=2,opponents=opponents}
        local dec={mode="open-gnrpa",seedLocked=true,expectedScore=46}
        local prediction=tower.predict(ex,dec)
        assert(prediction.predictedWin and prediction.expectedRank==2 and prediction.opponentScore==45)
        assert(table.concat(prediction.opponentScores,",")=="90,45,30")
        dec.expectedScore=45
        assert(not tower.predict(ex,dec))
        dec.expectedScore=44
        opponents.ranks[2].conditions={{count=1}}
        assert(not tower.predict(ex,dec))
        opponents.ranks[2].conditions={}
        opponents.npcs[1].scoreList[2]=nil
        assert(not tower.predict(ex,dec))
        opponents.npcs[1].scoreList[2]=35
        ex.currentTurn=2
        assert(not tower.predict(ex,dec))
        expectedScore=44
        local r=tower.run({args={characterId="hski",maxFloors=1,solverBudgetMs=750,autoRetire=false}})
        assert(not r.prediction.predictedWin and r.prediction.expectedRank==3)
        assert(r.ok and r.cleared==1 and r.score==123 and #starts==1 and solves==3)
    "#,
    )
    .await;
}

#[tokio::test]
async fn climbs_with_fresh_decks_and_exits_at_first_loss() {
    scenario("climb", r#"
        local r=run()
        assert(not r.ok and r.reason=="defeat" and r.cleared==1 and r.floor==3 and r.score==123)
        assert(table.concat(starts,",")=="2,3" and applied==2 and resets==2 and solves==6 and phase=="stage")
        assert(table.concat(jumps,",")=="TowerTop")
        assert(run().reason=="already_attempted" and #starts==2 and applied==2)
        assert(pilot.config.read("events.tower").characterId=="")
        day,winUntil="tomorrow",3
        local done=run()
        assert(done.reason=="complete" and done.cleared==1 and #starts==3)
        assert(run().reason=="complete" and #starts==3)
    "#).await;
}

#[tokio::test]
async fn startup_leaves_the_previous_idols_stage_before_selecting_the_target() {
    scenario(
        "switch",
        r#"
        phase,previousCharacter,character="stage","ttmr","hkne"
        local r=tower.run({args={characterId="hkne",solverBudgetMs=750,maxFloors=1}})
        assert(table.concat(jumps,",")=="home,TowerTop" and calls[1]=="choose")
        assert(r.ok and r.characterId=="hkne" and r.nextFloor==3 and #starts==1)
    "#,
    )
    .await;
}

#[tokio::test]
async fn startup_never_leaves_a_battle_or_retries_a_failed_navigation() {
    scenario(
        "startup_guards",
        r#"
        for _,page in ipairs({"play","score","battle"}) do
            phase=page
            assert(not pcall(run) and #jumps==0)
        end
        phase,fault="stage","popup"
        assert(not pcall(run) and #jumps==0)
        fault="reject_home"
        local ok,err=pcall(run)
        assert(not ok and tostring(err):find("home blocked") and #jumps==1)
        fault="no_home"
        assert(not pcall(run) and #jumps==2 and #calls==0)
        phase,fault,jumps="top","wrong_after_choose",{}
        assert(not pcall(run) and table.concat(jumps,",")=="home,TowerTop")
        assert(#calls==1 and calls[1]=="choose" and #starts==0)
    "#,
    )
    .await;
}

#[tokio::test]
async fn tower_uses_deep_by_default_and_respects_transient_effort_overrides() {
    scenario("effort", r#"
        expectedEffort="deep"
        assert(tower.run({args={characterId="hski",maxFloors=1}}).cleared==1)
        assert(solves>0 and pilot.config.read("events.tower").solverBudgetMs==0)

        pilot.config.save("events.tower",{characterId="hski",maxFloors=1,solverBudgetMs=750})
        expectedEffort, day, cleared = "fast", "next", 1
        assert(tower.run({args={solverEffort="fast"}}).cleared==1)
        local saved=pilot.config.read("events.tower")
        assert(saved.solverBudgetMs==750 and saved.solverEffort=="auto")
        expectedEffort, day, cleared = nil, "later", 1
        assert(tower.run({}).cleared==1)
        assert(#starts==3)
    "#).await;
}

#[tokio::test]
async fn validates_configuration_and_binds_the_recommended_deck() {
    scenario(
        "deck",
        r#"
        assert(not pcall(tower.run,{}) and not pcall(run,"invalid"))
        for _,budget in ipairs({-1,1,49,50.5,30001,"500",false}) do
            assert(not pcall(tower.run,{args={characterId="hski",solverBudgetMs=budget}}))
        end
        assert(not pcall(tower.run,{args={characterId="hski",solverEffort="invalid"}}))
        assert(#calls==0 and #jumps==0)
        fault="reset"
        assert(not pcall(run) and calls[#calls]=="auto")
        phase="stage"
        fault="sheet"
        assert(not pcall(run) and applied==0)
        phase,fault="stage","deck"
        assert(not pcall(run) and #starts==0 and applied==1)
        assert(not pilot.config.exists("events.tower.attempts"))
        local locked=tower.plan({total=1,floors={{floor=1,clearRank=0,available=false}}})
        assert(locked.reason=="locked")
        assert(not pcall(tower.plan,{total=2,floors={{floor=2,clearRank=0,available=true}}}))
    "#,
    )
    .await;
}

#[tokio::test]
async fn bounded_run_verifies_the_next_floor_without_starting_it() {
    scenario(
        "limit",
        r#"
        assert(not pcall(tower.run,{args={characterId="hski",maxFloors=-1}}) and #calls==0)
        fault="direct"
        local r=tower.run({args={characterId="hski",maxFloors=1,solverBudgetMs=750}})
        assert(r.ok and r.cleared==1 and r.reason=="limit" and r.nextFloor==3)
        assert(#starts==1 and applied==1 and pilot.config.read("events.tower").maxFloors==0)
    "#,
    )
    .await;
}

#[tokio::test]
async fn uncertain_delivery_and_stale_receipts_never_replay() {
    scenario(
        "uncertain",
        r#"
        for _, problem in ipairs({"lost","stuck","stale","wrong_result","cancel","fallback"}) do
            phase,fault,day="stage",problem,problem
            local before=#starts
            local ok,err=pcall(run)
            assert(not ok and #starts==before+1,problem)
            if problem=="cancel" then assert(tostring(err):find("cancelled")) end
            if problem=="lost" then assert(tostring(err):find("dispatched")) end
            phase,after,fault="stage",nil,nil
            assert(run().reason=="already_attempted" and #starts==before+1)
        end
        character,phase,winUntil="ttmr","top",0
        assert(run("ttmr").reason=="defeat" and #starts==7)
    "#,
    )
    .await;
}

#[tokio::test]
async fn explicit_rejection_preserves_the_reason() {
    scenario(
        "rejection",
        r#"
        fault="reject"
        local ok,err=pcall(run)
        assert(not ok and tostring(err):find("formation changed") and #starts==1 and solves==0)
        phase,fault,winUntil="stage",nil,0
        assert(run().reason=="defeat" and #starts==2)
    "#,
    )
    .await;
}
