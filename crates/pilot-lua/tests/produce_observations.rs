use pilot_core::{HandoffMode, MockBackend, PilotConfig, PilotEngine};
use pilot_lua::LuaRunner;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Arc};

async fn capture(name: &str, code: &str) -> Vec<Value> {
    let tmp = std::env::temp_dir().join(format!("pilot_{name}_{}", std::process::id()));
    let cfg = PilotConfig {
        config_dir: tmp.join("config"),
        runs_dir: tmp.join("runs"),
        data_dir: tmp.join("data"),
        master_pack_path: tmp.join("missing.gkmp"),
        ..PilotConfig::default()
    };
    let engine =
        PilotEngine::new(cfg, Arc::new(MockBackend::new()), HandoffMode::CliFailFast).unwrap();
    let runner = LuaRunner::new(
        engine.clone(),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
    );
    let file = tmp
        .join("runs")
        .join(engine.tracer().current_run_id())
        .join("steps.jsonl");
    runner.eval_snippet(code, false).await.unwrap();
    let records = fs::read_to_string(file).unwrap();
    fs::remove_dir_all(tmp).unwrap();
    records
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

#[tokio::test]
async fn receipt_survives_hidden_overlay_but_not_a_fresh_roll() {
    let rows = capture("receipts", r#"
        local h = require('produce.handlers')
        local cfg = {recordDeckDecisions=true}
        local ps = {stepNumber=3}
        pilot.sleep = function() end
        pilot.wait.loading_done = function() end
        local selects, receives = 0, 0
        local reject = false
        pilot.act.produce_reward_action = function(p)
            if p.action == 'select' then selects=selects+1; return {message='selected'} end
            assert(p.action=='receive')
            receives = receives+1
            if reject then return {message='REWARD_BUSY_LOADING'} end
            return {message='reward receive requested (slot='..p.index..')'}
        end
        local function offer(status,second,up)
            return {active=true,rewardType='ProduceCard',selectStatus=status,
                selectedIndex=status=='Selected' and 2 or 0,receiveEnabled=status=='Selected',rewards={
                    {index=1,resourceType='ProduceCard',cardId='p_card-a',cardRarity='R'},
                    {index=2,resourceType='ProduceCard',cardId=second,cardRarity='Sr',cardUpgradeCount=up}}}
        end
        local function choose(rw)
            local ready = true
            pilot.read.produce_reward = function()
                if ready then ready=false; return {active=true,receiveEnabled=true} end
                return {active=false}
            end
            return h.handle_reward(rw,cfg,ps)
        end
        assert(choose(offer('None','p_card-b',1)))
        assert(not choose(offer('Selected','p_card-b',1)))
        assert(selects==1 and receives==1)
        assert(choose(offer('None','p_card-b',1)))
        assert(choose(offer('Selected','p_card-b',0)))
        ps.stepNumber=4
        assert(choose(offer('Selected','p_card-b',0)))
        reject=true
        assert(not choose(offer('None','p_card-c',0)))
        reject=false
        assert(choose(offer('Selected','p_card-c',0)))
        assert(receives==6)
        local item = {index=1,resourceType='ProduceItem',cardId='pitem_a',itemId='pitem_a'}
        assert(choose({rewardType='ProduceItem',rewards={item}}))
        assert(choose({rewardType='Mixed',rewards={item,
            {index=2,resourceType='ProduceCard',cardId='p_card-x',cardRarity='R'}}}))
        assert(choose({rewardType='ProduceDrink',rewards={{index=1,resourceType='ProduceDrink',cardId='pdrink_x'}}}))
        cfg.recordDeckDecisions=false
        assert(choose(offer('None','p_card-b',1)))
        assert(not choose(offer('Selected','p_card-b',1)))
        assert(selects==10 and receives==10)
        return true
    "#).await;
    assert_eq!(rows.len(), 8);
    assert_eq!(rows[4]["params"]["decision"]["requested"], false);
    assert_eq!(rows[6]["params"]["source"], "item");
    assert_eq!(rows[7]["params"]["source"], "reward");
    assert_eq!(rows[7]["params"]["decision"]["resourceType"], "ProduceItem");
}

#[tokio::test]
async fn shop_fallback_requires_definite_failure_and_unchanged_live_slot() {
    let rows = capture("shop_fallback", r#"
        local h = require('produce.handlers')
        pilot.sleep=function() end
        pilot.wait.loading_done=function() end
        pilot.wait.event=function() end
        pilot.act.produce_advance=function() return {message='nothing to advance'} end
        pilot.act.produce_shop_exit=function() end
        local function visit(first,change)
            local card = {resourceType='ProduceCard',index=0,resourceId='p_card-x',discount=true,price=70,upgradeCount=0}
            local shop = {shopScreenOpen=true,producePoint=630,items={card,
                {resourceType='ProduceDrink',resourceId='d1',index=4,price=70,rarity='Ssr',discount=true},
                {resourceType='ProduceDrink',resourceId='d2',index=5,price=90,rarity='Ssr'}}}
            local n,confirmed=0,false
            pilot.read.produce_shop=function()
                local live = {shopScreenOpen=true,producePoint=630,items={{resourceType='ProduceCard',index=0,
                    resourceId='p_card-x',price=70,upgradeCount=0}}}
                if change=='price' then live.items[1].price=80 end
                if change=='wallet' then live.producePoint=560 end
                return live
            end
            pilot.act.produce_shop_buy=function(p)
                n=n+1
                if n==1 then assert(p.index==4); return {message=first} end
                assert(n==2 and p.index==0)
                return {message='produce shop buy clicked'}
            end
            pilot.state=function()
                if n==2 and not confirmed then return {layersActive=true,topLayer='ShopConfirm'} end
                return {}
            end
            pilot.act.sheet_confirm=function() assert(not confirmed); confirmed=true; return {message='sheet_confirmed'} end
            assert(h.handle_shop(shop,{recordDeckDecisions=true},{isDrinkMax=true,drinks={{rarity='R'}}}))
            return n,confirmed
        end
        local n,confirmed=visit('SHOP_BUY_DISABLED: index=4')
        assert(n==2 and confirmed)
        assert(visit('SHOP_BUY_DISABLED: index=4','price')==1)
        assert(visit('SHOP_BUY_DISABLED: index=4','wallet')==1)
        assert(visit('SHOP_ALREADY_IN_PROGRESS')==1)
        assert(visit('produce shop buy clicked')==1)
        return true
    "#).await;
    let first = &rows[0]["params"];
    assert_eq!(first["attempts"][0]["buyClicked"], false);
    assert_eq!(first["attempts"][1]["index"], 0);
    assert_eq!(first["decision"]["resourceId"], "p_card-x");
    assert_eq!(first["decision"]["confirmRequested"], true);
    assert_eq!(rows[1]["params"]["decision"]["action"], "leave");
    assert_eq!(rows[4]["params"]["decision"]["confirmRequested"], false);
}

#[tokio::test]
async fn impression_extra_play_uses_only_the_live_turn_skip_and_waits_for_advance() {
    let rows = capture("impression_skip", r#"
        local exam = require('produce.exam_loop')
        local turn, plays, reads, solves, clicks, ends, confirms = 1,0,0,0,0,0,0
        local path = 'ScreenCanvas/ContentArea/ExamUserContents/ExamTurnEndButtonView/FooterImage/SkipButton'
        local sheet = false
        pilot.sleep=function() end
        pilot.recover=function() end
        pilot.wait.exam_turn_ready=function() end
        pilot.state=function()
            return {screen='exam',layersActive=sheet,topLayer=sheet and 'TurnEndConfirmSheetPresenter' or '(none)'}
        end
        pilot.read.exam_result=function()
            if turn==3 then return {active=false,lessonScore=210,lessonScoreSource='lesson'} end
            return {active=false}
        end
        pilot.read.exam_state=function()
            if turn==3 then return {active=false} end
            if confirms==1 and turn==1 then
                reads=reads+1
                if reads==4 then turn=2 end
            end
            local hand={{id='p_card-02-men-2_054',playable=true},{id='p_card-02-act-0_032',playable=true}}
            if plays==0 then hand[3]={id='p_card-02-ido-3_015',playable=true} end
            return {active=true,isInProgress=true,isInitialized=true,currentTurn=turn,limitTurn=8,
                stepType='LegendLessonDanceNormal',turnCardPlayCount=plays,examCardPlayCount=plays,
                hand=hand,score=0,stamina=plays==0 and 26 or 20,isShowTurnEndButton=plays==0 or turn==2}
        end
        pilot.solver.exam_session_step=function(ex)
            solves=solves+1
            if plays==0 then return {action={'play',2}} end
            assert(solves==turn+1,'solver was called again before the turn advanced')
            return {action={'end'}}
        end
        pilot.act.exam_play=function(p)
            assert(p.index==2 and plays==0); plays=1
            return {message='play requested'}
        end
        pilot.read.find=function()
            return {matches={{path='Story/SkipButton',active=true},{path=path,active=true}}}
        end
        pilot.act.click_path=function(p)
            assert(p.path==path and turn==1 and plays==1 and clicks==0)
            clicks=clicks+1; sheet=true
            return {message='clicked SkipButton'}
        end
        pilot.act.sheet_confirm=function()
            assert(sheet); sheet=false; confirms=confirms+1
            return {message='sheet_confirmed'}
        end
        pilot.act.exam_end_turn=function()
            assert(turn==2); ends=ends+1; turn=3
            return {message='ended turn via EndTurnRequestAsync'}
        end
        pilot.read.produce_state=function() return {stepNumber=4} end
        local r=exam.run({args={recordDeckDecisions=true}})
        assert(solves==3 and clicks==1 and ends==1 and confirms==1 and r.actionsTaken==3)
        return true
    "#).await;
    let result = rows
        .iter()
        .find(|row| row["method"] == "produce_exam_result")
        .unwrap();
    assert_eq!(result["params"]["stepNumber"], 4);
    assert_eq!(result["params"]["score"], 210);
}

#[tokio::test]
async fn exam_stall_hands_off_once_instead_of_replanning_an_unchanged_prompt() {
    capture("exam_stall", r#"
        local exam = require('produce.exam_loop')
        local path = 'ScreenCanvas/ContentArea/ExamUserContents/ExamTurnEndButtonView/FooterImage/SkipButton'
        pilot.sleep=function() end
        pilot.wait.exam_turn_ready=function() end
        pilot.recover=function() end
        pilot.state=function() return {screen='exam'} end
        pilot.act.sheet_confirm=function() error('no confirmation is visible') end
        pilot.read.produce_state=function() return {stepNumber=4} end
        for _,mode in ipairs({'hidden','unavailable','unacknowledged','stale','play'}) do
            local turn,solves,handoffs,ends,plays=1,0,0,0,0
            pilot.read.exam_result=function() return {active=turn==3,score=210} end
            pilot.read.exam_state=function()
                if mode=='stale' and solves==1 then turn=2 end
                return {active=true,isInitialized=true,currentTurn=turn,isInProgress=true,hand={{id='x'}},
                    score=0,stamina=20,isShowTurnEndButton=mode~='hidden'}
            end
            pilot.read.find=function() return {matches={
                {active=true,path='Story/SkipButton'},{active=false,path=path}
            }} end
            pilot.act.click_path=function() error('skip not safe') end
            pilot.solver.exam_session_step=function(ex)
                solves=solves+1
                assert(solves==turn,'repeated solve on unchanged board')
                if turn==2 then turn=3; return {action={'play',0}} end
                return {action={mode=='play' and 'play' or 'end',0}}
            end
            pilot.act.exam_play=function() plays=plays+1; return {message='play requested'} end
            pilot.act.exam_end_turn=function()
                assert(mode=='unavailable' or mode=='unacknowledged')
                ends=ends+1
                return {message=mode=='unavailable' and 'TURN_END_NOT_AVAILABLE: IsShowTurnEndButton=false'
                            or 'ended turn via EndTurnRequestAsync'}
            end
            pilot.handoff=function(kind,why)
                assert(kind=='exam_action_stalled' and solves==1 and mode~='stale')
                if mode=='unavailable' then assert(why:find('TURN_END_NOT_AVAILABLE')) end
                handoffs=handoffs+1
                if mode=='unacknowledged' then
                    -- Resume just before the manual action lands.
                    local read=pilot.read.exam_state
                    local first=true
                    pilot.read.exam_state=function()
                        if first then first=false else turn=2; pilot.read.exam_state=read end
                        return read()
                    end
                else
                    turn=2
                end
            end
            exam.run({args={recordDeckDecisions=true}})
            assert(handoffs==(mode=='stale' and 0 or 1) and solves==2)
            assert(ends==((mode=='unavailable' or mode=='unacknowledged') and 1 or 0))
            assert(plays==(mode=='play' and 2 or 1))
        end
        return true
    "#).await;
}

#[tokio::test]
async fn exam_select_verifies_focus_and_exact_rows_before_one_confirmation() {
    capture("exam_select", r#"
        local exam = require('produce.exam_loop')
        local layer = 'ProduceCardSelectorOverlayPresenter'
        pilot.sleep=function() end
        pilot.wait.exam_turn_ready=function() end
        pilot.recover=function() end
        pilot.read.produce_state=function() return {stepNumber=20} end
        pilot.state=function() return {screen='exam',layersActive=true,topLayer=layer} end
        local function run(mode, expected, failure)
            local now, solves, done, handed = 0, 0, false, false
            local log, selected, focused, pending, ready_at = {}, {}, nil, nil, 0
            local function guard() return 'guard-'..#log end
            pilot.time.monotonic_ms=function() return now end
            pilot.wait.change=function(ms) now=now+ms end
            pilot.read.exam_result=function() return {active=done,score=210} end
            pilot.read.exam_state=function()
                if pending and now>=pending.at then
                    if mode=='wrong' then selected[0]=true
                    elseif mode=='single' or focused==pending.i then
                        selected[pending.i],focused=true,nil
                        ready_at=now+750
                    elseif mode~='unchanged' then focused=pending.i end
                    pending=nil
                end
                local cards,count={},0
                for i=0,10 do
                    if selected[i] then count=count+1 end
                    cards[i+1]={id='card',guid='guid'..i,selected=selected[i]==true,focused=i==focused,
                        restricted=false,bound=true,tapReady=now>=250}
                end
                local grid={active=true,selectorId=-3052146,min=0,max=2,cards=cards,
                    selectedCount=count,submitReady=not pending and now>=ready_at and (count>0 or mode=='skip'),
                    selectionGuard=guard()}
                if mode=='old' then grid.selectionGuard=nil end
                if mode=='replaced' and #log>0 then grid.selectorId=-99; done=true end
                if mode=='reordered' and #log>0 then cards[3].guid='replacement'; done=true end
                return {active=true,isInitialized=true,currentTurn=4,score=0,stamina=25,selectOverlay=grid}
            end
            pilot.solver.exam_session_step=function()
                solves=solves+1
                assert(solves==1)
                return {action={'select',mode=='skip' and {} or {8,2}}}
            end
            pilot.act.exam_select_cards=function(p)
                assert(p.expectedLayer==layer and p.selectorId==-3052146 and p.selectionGuard==guard())
                assert(not pending and not done)
                if p.confirmSelection then
                    assert(not p.index and now>=ready_at)
                    if mode=='skip' then assert(p.skipSelection and not p.indices)
                    else assert(selected[8] and selected[2] and not p.skipSelection) end
                    log[#log+1]='confirm'
                    done=mode~='unacknowledged'
                    return {message='card select confirmed via execute'}
                end
                assert(now>=250 and p.indices[1]==8 and p.indices[2]==2 and not selected[p.index])
                log[#log+1]=tostring(p.index)
                pending={i=p.index,at=now+500}
                return {message='card select staged: row='..p.index}
            end
            pilot.handoff=function(kind,why)
                assert(kind=='exam_action_stalled' and failure and why:find(failure,1,true),why)
                handed,done=true,true
            end
            local result=exam.run({args={recordDeckDecisions=true}})
            assert(table.concat(log,',')==expected,mode..': '..table.concat(log,','))
            assert(handed==(failure~=nil) and solves==1 and result.actionsTaken==(#log>0 and 1 or 0))
        end
        run('preview','8,8,2,2,confirm')
        run('single','8,2,confirm')
        run('skip','confirm')
        run('wrong','8','非目标')
        run('replaced','8')
        run('reordered','8')
        run('unchanged','8','等待选中')
        run('unacknowledged','8,8,2,2,confirm','card select confirmed')
        run('old','','更新游戏桥')
    "#).await;
}

#[tokio::test]
async fn upgrade_interrupts_training_then_returns_to_the_same_step_without_forcing_exit() {
    let rows = capture("upgrade_during_training", r#"
        local run = require('produce.run_produce')
        local selector = 'ProduceUpgradeCardSelectorOverlayPresenter'
        local screenButton = 'ProduceCardDifferenceView(Clone)/ScreenButton'
        local phase, submits, training, polls = 'reward', 0, 0, 0
        local staged, preview, settling = false, 0, 0
        pilot.sleep=function() end
        pilot.recover=function() end
        pilot.wait.loading_done=function() end
        pilot.handoff=function(kind,msg) error(kind..': '..msg) end
        pilot.state=function()
            return {screen=phase=='done' and 'ProduceResultLast' or 'ScheduleCustomize',
                layersActive=phase=='upgrade', topLayer=phase=='upgrade' and selector or '(none)'}
        end
        pilot.read.produce_state=function()
            return {stepNumber=9,stepType='Customize',inProgress=phase~='done',
                status=phase=='done' and 'Finished' or 'StepAction',deckContext={cards={
                    {number=10,id='ssr',upgradeCount=(phase=='training' or phase=='done') and 1 or 0}
                }}}
        end
        pilot.read.find=function(p)
            if phase=='reward' and p.pattern=='RewardGetView' then
                return {matches={{active=true,path='RewardGetView(Clone)'}}}
            elseif phase=='result' and p.pattern=='ScreenButton' then
                return {matches={{active=true,path=screenButton}}}
            end
            return {}
        end
        pilot.read.exam_state=function()
            if phase~='upgrade' then return {active=false} end
            if submits>0 then
                polls=polls+1
                if polls==3 then phase='settling' end
            elseif staged then
                preview=preview+1
            end
            return {active=false,selectOverlay={active=true,selectorId=-23,min=1,max=1,upgradeReady=preview>=3,cards={
                {id='base',upgradeCount=0},{id='ssr',upgradeCount=1},
                {id='blocked',upgradeCount=0,restricted=true},{id='ssr',upgradeCount=0,selected=preview>=2},
                {id='trouble',upgradeCount=0},
            }}}
        end
        pilot.read.produce_cards=function()
            if phase=='settling' then
                settling=settling+1
                if settling==14 then phase='result' end
                -- The overlay has closed, but the upgrade is still queued.
                -- Even a transiently visible training button must be ignored.
                return {customizeScreenOpen=true,upgradePending=true,customizeListReady=true,
                    customizePhase=settling<13 and 'transition' or 'select_card',affordableCardCount=20}
            end
            return {customizeScreenOpen=true,customizeListReady=true,remainingCustomizeCount=2,
                customizePhase=phase=='upgrade' and 'transition' or 'select_card',affordableCardCount=20,
                cards={{produceCardId='ssr',number=10,rarity='Ssr',upgradeCount=0,canCustomize=false},
                    {produceCardId='blocked',rarity='Legend',upgradeCount=0},
                    {produceCardId='trouble',category='Trouble',rarity='Legend',upgradeCount=0},
                    {produceCardId='base',rarity='N',upgradeCount=0}}}
        end
        pilot.read.exam_result=function() return {} end
        pilot.read.produce_reward=function() return {} end
        pilot.read.produce_event=function()
            assert(phase=='training' or phase=='settling','never visit background events during upgrade')
            return {}
        end
        pilot.read.produce_shop=function() return {} end
        pilot.read.produce_outing=function() return {} end
        pilot.act.produce_advance=function()
            assert(phase=='reward')
            phase='upgrade'
        end
        pilot.act.sheet_confirm=function() error('no sheet to confirm') end
        pilot.act.exam_select_cards=function(p)
            assert(phase=='upgrade' and submits==0 and p.selectorId==-23)
            assert(#p.indices==1 and p.indices[1]==3,'must use the SSR grid index, not deck number')
            if not p.confirmSelection then
                assert(not staged,'do not toggle the chosen card while the preview is loading')
                staged=true
                return {message='card select staged: waiting for upgrade preview'}
            end
            assert(staged and preview>=3,'execute only after selection and button acknowledgement')
            submits=submits+1
            return {message='card select confirmed via upgrade button'}
        end
        pilot.act.click_path=function(p)
            assert(phase=='result' and p.path==screenButton)
            phase='training'
            return {message='clicked ScreenButton'}
        end
        pilot.act.produce_customize_choose=function(p)
            assert(phase=='training' and p.customizeIndex==0)
            training=training+1
            phase='done'
            return {message='customize card selected'}
        end
        local oldState=pilot.state
        local complete = "ScreenHeaderFooterCanvas/ContentArea/InfoUIRoot/BottomRoot/Button/ProduceCompleteButton"
        local oldClick, home = pilot.act.click_path, false
        pilot.read.layout=function() return {nodes={{path=complete,active=true,interactable=true,clickable=true}}} end
        pilot.act.click_path=function(p)
            if phase~="done" then return oldClick(p) end
            assert(p.path==complete)
            home=true
            return {status="requested"}
        end
        pilot.state=function() return home and {screen="home"} or oldState() end
        local result=run.run({args={maxProduceTicks=24,recordDeckDecisions=true}})
        assert(result.completed and submits==1 and training==1 and polls==3 and settling==14)
        return true
    "#).await;
    let delta = rows.iter().find(|r| r["params"]["kind"] == "delta").unwrap();
    assert_eq!(delta["params"]["source"], "card_change");
    assert_eq!(delta["params"]["changes"][0]["kind"], "upgrade");
    assert_eq!(delta["params"]["changes"][0]["after"]["number"], 10);
}

#[tokio::test]
async fn selector_changes_during_submission_never_confirm_or_exit_the_background() {
    capture("upgrade_race", r#"
        local h = require('produce.handlers')
        local trace = require('produce.observations').new({recordDeckDecisions=true})
        local overlay = 'ProduceUpgradeCardSelectorOverlayPresenter'
        local top = overlay
        local calls = 0
        pilot.sleep=function() end
        pilot.wait.loading_done=function() end
        pilot.state=function()
            return {screen='ScheduleCustomize',topLayer=top,layersActive=top~='(none)'}
        end
        pilot.read.produce_state=function()
            return {stepNumber=9,deckContext={cards={{id='base',number=1,upgradeCount=0}}}}
        end
        pilot.act.sheet_confirm=function() error('an upgrade selector is not an exit confirmation') end
        pilot.act.produce_customize_choose=function(p)
            assert(p.customizeIndex==0 and top=='(none)')
            calls=calls+1
            top=overlay
            return {message='customize execute clicked'}
        end
        local cards={customizePhase='select_option',customizeListReady=true,remainingCustomizeCount=2}
        local progress={}
        assert(not h.handle_customize(cards,progress))
        top='(none)'
        assert(h.handle_customize(cards,progress))
        assert(calls==1)
        pilot.read.produce_cards=function()
            top='SimpleSheetPresenter'
            return {cards={{produceCardId='base',rarity='N',upgradeCount=0}}}
        end
        pilot.act.exam_select_cards=function() error('no longer the active prompt') end
        local sel={active=true,min=1,cards={{id='base',upgradeCount=0}}}
        assert(not h.handle_card_selector(overlay,sel,{},trace))
        assert(top=='SimpleSheetPresenter')
        top=overlay
        sel.selectorId=5
        pilot.read.produce_cards=function()
            return {cards={{produceCardId='base',rarity='N',upgradeCount=0}}}
        end
        for _,mode in ipairs({'replaced','wrong_card','not_selected','disabled','closed'}) do
            local staged=false
            top=overlay
            pilot.read.exam_state=function()
                if not staged then return {active=false,selectOverlay=sel} end
                return {active=false,selectOverlay={
                    active=mode~='closed',selectorId=mode=='replaced' and 6 or 5,
                    min=1,upgradeReady=mode~='disabled',cards={{
                        id=mode=='wrong_card' and 'other' or 'base',upgradeCount=0,selected=mode~='not_selected'
                    }}
                }}
            end
            pilot.act.exam_select_cards=function(p)
                assert(not staged and not p.confirmSelection,'unsafe confirmation: '..mode)
                staged=true
                return {message='card select staged: waiting for upgrade preview'}
            end
            assert(not h.handle_card_selector(overlay,sel,{},trace) and staged)
        end
        top='(none)'
        cards.customizePhase='transition'
        assert(not h.handle_customize(cards,progress))
        assert(calls==1)
        return true
    "#).await;
}

#[tokio::test]
async fn training_waits_for_each_bound_card_and_receipt_and_never_exits_on_a_timer() {
    let rows = capture("training_progress", r#"
        local h = require('produce.handlers')
        local progress, phase, left, number, recipe, confirmed = {},'select_card',2,0,'',0
        local state = {screen='ScheduleCustomize',topLayer='(none)'}
        local actions={}
        pilot.state=function() return state end
        pilot.sleep=function() end
        pilot.wait.loading_done=function() end
        pilot.read.produce_state=function()
            return {stepNumber=9,deckContext={cards={{id='same',number=6,customizeCount=2-left}}}}
        end
        local trace=require('produce.observations').new({recordDeckDecisions=true})
        trace:checkpoint('before_customize')
        local function tick()
            return h.handle_customize({customizePhase=phase,remainingCustomizeCount=left,
                selectedCardNumber=number,selectCustomizeIndex=0,selectedCustomizeId=recipe,
                executeReady=recipe~='',customizeListReady=true,affordableCardCount=left},progress)
        end
        pilot.act.sheet_confirm=function()
            assert(state.topLayer=='ScheduleCustomizeExecuteSheetPresenter')
            state.layersActive=false
            state.topLayer='(none)'
            confirmed=confirmed+1
        end
        pilot.act.produce_customize_choose=function(p)
            assert(p.phase==phase and p.remaining==left and p.cardNumber==number)
            actions[#actions+1]=p.customizeIndex
            if left==0 then assert(p.customizeIndex==-1);return {message='customize go_next clicked'} end
            assert(p.customizeIndex==0,'never exit while cards are still eligible')
            if phase=='select_card' then
                if #actions==1 then return {message='customize scrolling (index=15, card=6)'} end
                if number==0 then return {message='customize card selected'} end
                return {message='customize proceed clicked'}
            end
            if recipe=='' then return {message='customize option selected'} end
            state.layersActive=true
            state.topLayer='ScheduleCustomizeExecuteSheetPresenter'
            return {message='customize execute clicked'}
        end
        assert(not tick())
        for i=1,2 do
            assert(tick())
            for _=1,15 do assert(not tick()) end
            number=6
            assert(tick())
            phase='select_option'
            assert(tick())
            recipe='growth'
            assert(tick())
            assert(confirmed==i)
            for _=1,4 do assert(not tick()) end
            left,number,phase,recipe=left-1,0,'select_card',''
            trace:checkpoint('customize')
        end
        assert(tick() and not tick())
        assert(#actions==10 and actions[10]==-1 and confirmed==2)
        return true
    "#).await;
    let levels: Vec<_> = rows.iter().filter(|r| r["params"]["kind"] == "delta")
        .map(|r| r["params"]["changes"][0]["after"]["customizeCount"].as_u64().unwrap()).collect();
    assert_eq!(levels, [1, 2]);
}

#[tokio::test]
async fn training_exhausts_recipes_then_switches_cards_and_keeps_the_last_target() {
    let rows = capture("training_card_slots", r#"
        local h=require('produce.handlers')
        local progress,actions={},{}
        local c={customizePhase='select_option',remainingCustomizeCount=2,selectedCardNumber=9,
            selectCustomizeIndex=1,selectedCustomizeId='growth',selectedCustomizeCount=1,
            executeReady=true,selectableOptionCount=2,customizeListReady=true}
        pilot.sleep=function() end
        pilot.wait.loading_done=function() end
        pilot.state=function() return {screen='ScheduleCustomize',topLayer='(none)'} end
        pilot.act.produce_customize_choose=function(p)
            local a
            if p.phase=='select_option' then
                a=p.customizeIndex<0 and 'back' or 'execute'
            else
                a=p.customizeIndex<0 and 'go_next' or 'card selected'
            end
            actions[#actions+1]=a..':'..p.cardNumber..'/'..p.cardCount
            return {message='customize '..a..' clicked'}
        end
        local trace=require('produce.observations').new({recordDeckDecisions=true})
        local levels={[9]=1,[16]=0}
        local function advance()
            levels[c.selectedCardNumber]=c.selectedCustomizeCount
            trace:observe({stepNumber=9,deckContext={cards={
                {number=9,id='memory',customizeCount=levels[9]},
                {number=16,id='skill',customizeCount=levels[16]},
            }}},'customize')
            assert(h.handle_customize(c,progress))
            assert(not h.handle_customize(c,progress))
        end
        advance()
        c.remainingCustomizeCount=1
        c.executeReady=false
        assert(not h.handle_customize(c,progress),'a changed target budget is not a payment receipt')
        c.selectedCustomizeCount,c.executeReady=2,true
        advance()
        c.selectedCustomizeCount,c.executeReady,c.selectableOptionCount=3,false,0
        advance()
        c.selectedCustomizeId=''
        assert(not h.handle_customize(c,progress),'do not hit Back again while the menu fades')
        c.customizePhase,c.affordableCardCount='select_card',1
        advance()
        c.customizePhase,c.selectedCardNumber,c.selectedCustomizeCount='select_option',16,0
        c.selectableOptionCount,c.executeReady,c.selectedCustomizeId=1,true,'cost'
        advance()
        c.selectedCustomizeCount,c.remainingCustomizeCount=1,0
        advance()
        c.selectedCustomizeCount,c.selectableOptionCount,c.executeReady=2,0,false
        advance()
        c.customizePhase,c.affordableCardCount='select_card',0
        advance()
        assert(table.concat(actions,',')=='execute:9/1,execute:9/2,back:9/3,card selected:9/3,'
            ..'execute:16/0,execute:16/1,back:16/2,go_next:16/2')
        return true
    "#).await;
    let changes: Vec<_> = rows.iter().filter(|r| r["params"]["kind"] == "delta")
        .map(|r| {
            let card = &r["params"]["changes"][0]["after"];
            (card["number"].as_u64().unwrap(), card["customizeCount"].as_u64().unwrap())
        }).collect();
    assert_eq!(changes, [(9, 2), (9, 3), (16, 1), (16, 2)]);
}

#[tokio::test]
async fn hidden_story_menu_after_an_outing_stalls_without_replaying_or_tapping() {
    let rows = capture("hidden_story_menu", r#"
        local run = require('produce.run_produce')
        pilot.sleep=function() end
        pilot.recover=function() end
        local state=pilot.state
        pilot.state=function()
            local s=state()
            s.screen='ScheduleEvent'
            return s
        end
        pilot.read.produce_state=function()
            return {inProgress=true,stepNumber=11,status='AfterStepIdolCardEvent',stepType='EventActivity'}
        end
        pilot.read.produce_event=function()
            return {active=true,isEventExecuted=true,choicesReady=false,eventId='outing'}
        end
        for _,key in ipairs({'find','exam_state','exam_result','produce_reward','produce_shop',
                             'produce_outing','produce_cards','produce_options'}) do
            pilot.read[key]=function() return {} end
        end
        local hidden='story skip: blocked: CanvasGroup(VerticalAdvMenu)'
        local message, handoffs='story skip: blocked: CampusBlocking',0
        pilot.act.produce_advance=function() return {message=message} end
        pilot.act.tap_at=function() error('blocked input') end
        pilot.handoff=function(kind,detail)
            assert(kind=='produce_stalled' and detail:find(hidden,1,true))
            handoffs=handoffs+1
        end
        run.run({args={maxProduceTicks=20}})
        assert(handoffs==0)
        message=hidden
        run.run({args={maxProduceTicks=20}})
        assert(handoffs==1)
        return true
    "#).await;
    assert!(rows.iter().all(|r| r["method"] == "state"));
}

#[tokio::test]
async fn schedule_exchange_waits_for_the_result_to_close_and_records_the_changed_card() {
    let rows = capture("schedule_exchange", r#"
        local run = require('produce.run_produce')
        local path = 'ProduceCardDifferenceView(Clone)/ScreenButton'
        local phase, clicks, polls = 'selector', 0, 0
        pilot.sleep=function() end
        pilot.wait.loading_done=function() end
        pilot.recover=function() end
        pilot.state=function()
            if phase=='selector' then
                return {screen='ScheduleEvent',layersActive=true,topLayer='ProduceCardSelectorOverlayPresenter'}
            end
            return {screen=phase=='finished' and 'ProduceResultLast' or 'ScheduleEvent',topLayer='(none)'}
        end
        pilot.read.exam_state=function()
            assert(phase~='difference','the result must take priority over normal event handling')
            return {active=false,selectOverlay={active=true,min=1,cards={{id='old'}}}}
        end
        pilot.act.exam_select_cards=function(p)
            assert(phase=='selector' and p.indices[1]==0)
            phase='difference'
            return {message='card select confirmed via button'}
        end
        pilot.read.find=function(p)
            if p.pattern~='ScreenButton' then return {matches={}} end
            if clicks==2 then
                polls=polls+1
                if polls==3 then phase='finished' end
            end
            return {matches={
                {active=true,path='Story/ScreenButton'},
                {active=true,path='ProduceCardDifferenceView(Clone)/UIContentArea/CancelButton'},
                {active=phase=='difference',path='ScreenCanvas/ContentArea/EffectRoot/'..path}
            }}
        end
        pilot.read.produce_state=function()
            local after = phase=='finished'
            local cards={{id='old',number=1,upgradeCount=0,deleted=after}}
            if after then cards[2]={id='new',number=2,upgradeCount=0,deleted=false} end
            return {inProgress=not after,status=after and 'Finished' or 'EventSchool',
                    stepNumber=15,deckContext={cards=cards}}
        end
        pilot.act.click_path=function(p)
            assert(p.path==path and phase=='difference')
            clicks=clicks+1
            return {message=clicks==1 and 'blocked: CanvasGroup' or 'clicked ScreenButton'}
        end
        pilot.act.produce_advance=function() error('must not skip the story behind the result') end
        local oldState=pilot.state
        local complete = "ScreenHeaderFooterCanvas/ContentArea/InfoUIRoot/BottomRoot/Button/ProduceCompleteButton"
        local oldClick, home = pilot.act.click_path, false
        pilot.read.layout=function() return {nodes={{path=complete,active=true,interactable=true,clickable=true}}} end
        pilot.act.click_path=function(p)
            if phase~="finished" then return oldClick(p) end
            assert(p.path==complete)
            home=true
            return {status="requested"}
        end
        pilot.state=function() return home and {screen="home"} or oldState() end
        local r = run.run({args={maxProduceTicks=5}})
        assert(r.completed and clicks==2 and polls==3)
        return true
    "#).await;
    let delta = rows
        .iter()
        .find(|r| r["method"] == "produce_deck_change" && r["params"]["kind"] == "delta")
        .unwrap();
    assert_eq!(delta["params"]["source"], "card_change");
    let changes = &delta["params"]["changes"];
    assert_eq!(changes[0]["kind"], "delete");
    assert_eq!(changes[1]["after"]["id"], "new");
}

#[tokio::test]
async fn card_results_use_the_foreground_dialog_without_replaying_the_event() {
    let rows = capture("card_result_overlay", r#"
        local run=require('produce.run_produce')
        local screen='ProduceCardDifferenceView(Clone)/ScreenButton'
        local overlay='ProduceDialogOverlay/FullScreen/OverlayButton'
        local label='ProduceCardDifferenceView(Clone)/UIContentArea/Message Container/Animation Root/Message Text'
        pilot.sleep=function() end
        pilot.recover=function() end
        pilot.act.produce_advance=function() error('no story or event input') end
        pilot.handoff=function(_,reason) error(reason) end
        for _,mode in ipairs({'dialog','blocked','ignored','pointer','disabled'}) do
            local taps,callbacks,visible,closed=0,0,mode~='blocked' and mode~='ignored',false
            pilot.state=function()
                return {screen='ScheduleEvent',layersActive=false,topLayer='(none)'}
            end
            pilot.read.produce_state=function()
                return {stepNumber=3,inProgress=true,deckContext={cards={
                    {id='card',number=1,upgradeCount=closed and 1 or 0,deleted=false}}}}
            end
            pilot.read.find=function(p)
                if p.pattern=='ScreenButton' then
                    return {matches={{path='EffectRoot/'..screen,active=not closed}}}
                elseif p.pattern=='OverlayButton' then
                    return {matches={{path='Shop/OverlayButton',active=true},{path=overlay,active=visible}}}
                elseif p.pattern=='Message Text' then
                    return {matches={{path=label,active=true,text='セリフの基本を強化しました'}}}
                end
                error('unexpected query '..p.pattern)
            end
            pilot.act.click_path=function(p)
                taps=taps+1
                assert(taps==1)
                if mode=='pointer' then
                    assert(p.path==overlay and callbacks==1)
                    closed=true
                    return {message='clicked OverlayButton'}
                end
                assert(not visible and p.path==screen)
                visible=true
                return {message=mode=='blocked' and 'blocked: CampusBlocking(DialogBackBlocking)'
                    or 'clicked ScreenButton'}
            end
            pilot.act.invoke_callback=function(p)
                assert(visible)
                callbacks=callbacks+1
                if mode=='disabled' then
                    if callbacks==1 then
                        assert(p.path==overlay)
                        return {message='blocked: CanvasGroup(OverlayButton)'}
                    end
                    assert(p.path==screen and callbacks==2)
                    closed=true
                    return {message='invoked ButtonBase.onClickedCallback on ScreenButton'}
                end
                assert(p.path==overlay and callbacks==1)
                if mode=='pointer' then return {message='no wired callback on OverlayButton'} end
                closed=true
                return {message='invoked ButtonBase.onClickedCallback on OverlayButton'}
            end
            run.run({args={maxProduceTicks=1}})
            assert(closed and callbacks==(mode=='disabled' and 2 or 1))
            assert(taps==((mode=='dialog' or mode=='disabled') and 0 or 1))
        end
        return true
    "#).await;
    // A resumed run now snapshots its inventory before closing the result.
    assert_eq!(rows.iter().filter(|r| r["params"]["source"] == "start"
        && r["params"]["cards"][0]["upgradeCount"] == 0).count(), 5);
    assert_eq!(rows.iter().filter(|r| r["params"]["source"] == "card_change"
        && r["params"]["changes"][0]["kind"] == "upgrade"
        && r["params"]["changes"][0]["after"]["upgradeCount"] == 1).count(), 5);
}

#[tokio::test]
async fn exam_reward_upgrade_dismisses_only_the_bound_receipt_without_receiving_again() {
    let rows = capture("exam_reward_upgrade", r#"
        local h = require("produce.handlers")
        local root = "ScreenCanvas/ContentArea/RewardPanel/ProduceCardDifferenceView(Clone)/"
        local overlay = "ProduceDialogOverlay/FullScreen/OverlayButton"
        local clicks,visible,label = 0,false,false
        pilot.state=function() return {screen="ExamResult",layersActive=false,topLayer="(none)"} end
        pilot.read.produce_state=function() return {stepNumber=12,inProgress=true,deckContext={
            cards={{number=25,id="awarded",upgradeCount=0},{number=2,id="base",upgradeCount=1}}}} end
        pilot.read.find=function(p)
            if p.pattern=="ScreenButton" then
                return {matches={{active=true,path="ProduceCardDifferenceView(Clone)/ScreenButton"},
                    {active=visible,path=root.."ScreenButton"}}}
            elseif p.pattern=="Message Text" then
                return {matches={{active=label,path=root.."UIContentArea/Message Container/Animation Root/Message Text",
                    text="笑顔の基本を強化しました"}}}
            elseif p.pattern=="OverlayButton" then
                return {matches={{active=true,path=overlay}}}
            end
            error(p.pattern)
        end
        pilot.sleep=function() end
        pilot.recover=function() end
        pilot.read.produce_reward=function() error("covered reward") end
        pilot.act.produce_reward_action=function() error("never repeat a claim") end
        pilot.act.invoke_callback=function(p)
            assert(p.path==overlay and visible and label and clicks==0)
            visible=false
            clicks=clicks+1
            return {message="invoked OverlayButton"}
        end
        assert(not h.handle_card_change(pilot.state()))
        visible=true
        local handled,why=h.handle_card_change(pilot.state())
        assert(handled and why and clicks==0)
        label=true
        require("produce.run_produce").run({args={maxProduceTicks=1}})
        assert(clicks==1 and not visible and not h.handle_card_change(pilot.state()))

        -- The SP lesson upgrade can be outside RewardPanel. A label from
        -- behind it or an unrelated notice must not authorize the shared mask.
        root="ScreenCanvas/ContentArea/ProduceCardDifferenceView(Clone)/"
        visible,clicks=true,0
        local find=pilot.read.find
        local messageRoot,text="ScreenCanvas/ContentArea/RewardPanel/ProduceCardDifferenceView(Clone)/","覚醒を強化しました"
        pilot.read.find=function(p)
            if p.pattern~="Message Text" then return find(p) end
            return {matches={{active=true,path=messageRoot.."UIContentArea/Message Container/Animation Root/Message Text",
                text=text}}}
        end
        local handled,why=h.handle_card_change(pilot.state())
        assert(handled and why and clicks==0)
        messageRoot,text=root,"覚醒"
        handled,why=h.handle_card_change(pilot.state())
        assert(handled and why and clicks==0)
        text="覚醒を強化しました"
        handled,why=h.handle_card_change(pilot.state())
        assert(handled and not why and clicks==1 and not visible)
    "#).await;
    assert_eq!(rows[0]["params"]["cards"][0]["number"],25);
}

#[tokio::test]
async fn resumed_exchange_never_repeats_an_unconfirmed_click_or_hits_the_background() {
    capture("resumed_exchange", r#"
        local h=require('produce.handlers')
        local target='ProduceCardDifferenceView(Clone)/ScreenButton'
        local clicks,handoffs,visible=0,0,true
        local st={screen='ScheduleEvent'}
        pilot.state=function() return st end
        pilot.recover=function() end
        pilot.read.produce_state=function()
            return {inProgress=true,stepNumber=15,deckContext={cards={
                {id='changed',number=2,upgradeCount=0,deleted=false}}}}
        end
        pilot.sleep=function() end
        pilot.read.find=function()
            return {matches={{active=true,path='Unrelated/ScreenButton'},
                {active=true,path='Other'..target},{active=visible,path=target}}}
        end
        pilot.act.click_path=function(p)
            assert(p.path==target)
            clicks=clicks+1
            return {message='clicked ScreenButton'}
        end
        pilot.handoff=function(kind)
            assert(kind=='card_change_stalled')
            handoffs=handoffs+1
            visible=false
        end
        assert(not h.handle_card_change({screen='exam'}))
        assert(not h.handle_card_change({screen='ScheduleEvent',layersActive=true}))
        assert(not h.handle_card_change({screen='ScheduleEvent',loading=true}))
        assert(not h.handle_card_change({screen='ScheduleEvent',topLayer='ProduceCardSelectorOverlayPresenter'}))
        assert(clicks==0)
        require('produce.run_produce').run({args={maxProduceTicks=1}})
        assert(not h.handle_card_change(st))
        assert(clicks==1 and handoffs==1)
        pilot.act.invoke_callback=function() error('unrelated overlay must not be dismissed') end
        pilot.read.find=function(p)
            if p.pattern=='OverlayButton' then
                return {matches={{active=true,path='ProduceDialogOverlay/FullScreen/OverlayButton'}}}
            elseif p.pattern=='Message Text' then
                return {matches={{active=true,path='Story/Message Text',text='unrelated'}}}
            end
            return {matches={{active=visible,path=target}}}
        end
        assert(not h.handle_card_change(st))
        visible=true
        local handled,why=h.handle_card_change(st)
        assert(handled and why and clicks==1)
        return true
    "#).await;
}

#[tokio::test]
async fn produce_finishes_with_observed_evaluation_not_predicted_exam_score() {
    let rows = capture("exam_result", r#"
        local run = require("produce.run_produce")
        local phase = 'exam'
        pilot.recover=function() end
        pilot.sleep=function() end
        pilot.wait.loading_done=function() end
        pilot.wait.exam_turn_ready=function() end
        pilot.state=function() return {screen=phase} end
        pilot.read.find=function() return {} end
        pilot.read.produce_state=function(opts)
            local p = {stepNumber=18, inProgress=phase~='ProduceResultLast' and phase~='home', status='Finished',produceScore=123}
            if opts and opts.includeDeckContext then
                p.deckContext = {cards={{id='first',number=1,upgradeCount=0,deleted=false}}}
            end
            if opts and opts.includeEvaluation then
                if phase=='ProduceEvaluate' then p.evaluation={score=12345,source='observed'} end
                if phase=='ProduceResultLast' then p.evaluation={rank='SS'} end
            end
            return p
        end
        pilot.read.exam_state=function()
            if phase~='exam' then return {active=false} end
            return {active=true,isInitialized=true,currentTurn=1,limitTurn=1,stepType='AuditionFinal',
                vocalBonusPermil=1000,score=0,hand={{id='first'}},deck={}}
        end
        pilot.solver.exam_session_step=function() return {action={'play',0}, expectedScore=78900} end
        pilot.act.exam_play=function() phase='result'; return {message='played'} end
        pilot.read.exam_result=function()
            if phase=='result' then
                phase='ProduceEvaluate'
                return {active=true,isComplete=true,score=67890,isWin=true}
            end
            return {active=false}
        end
        pilot.act.invoke_callback=function() phase='ProduceResultLast'; return {} end
        local complete = "ScreenHeaderFooterCanvas/ContentArea/InfoUIRoot/BottomRoot/Button/ProduceCompleteButton"
        pilot.read.layout=function() return {nodes={{path=complete,active=true,interactable=true,clickable=true}}} end
        pilot.act.click_path=function(p)
            assert(phase=="ProduceResultLast" and p.path==complete)
            phase="home"
            return {status="requested"}
        end
        assert(run.run({args={maxProduceTicks=5}}).completed)
        return true
    "#).await;
    let find = |method: &str| &rows.iter().find(|r| r["method"] == method).unwrap()["params"];
    let opening = find("produce_exam_start");
    assert_eq!(opening["phase"], "final");
    assert_eq!(opening["state"]["deckContext"]["cards"][0]["id"], "first");
    assert_eq!(find("produce_exam_result")["score"], 67890);
    let last = &rows.last().unwrap()["params"];
    assert_eq!(last["rank"], "SS");
    assert_eq!(last["score"], 12345);
    assert_eq!(last["produceScore"], 123);
}

#[tokio::test]
async fn same_id_instances_and_late_exam_result_keep_distinct_evidence() {
    let rows = capture("inventory_delta", r#"
        local trace = require('produce.observations').new({recordDeckDecisions=true})
        local function snapshot(up,deleted,recipe,third)
            return {stepNumber=9,deckContext={cards={
                {number=1,id='X',upgradeCount=0,deleted=deleted},
                {number=2,id='X',upgradeCount=up,deleted=false,customizeCount=1,
                 customizes={{id=recipe,customizeCount=1}}},third}}}
        end
        trace:observe(snapshot(0,false,'a'),'before_selector')
        trace:observe({deckContext={cards={{number=2,id='X'}},errors={'cards: interrupted'}}},'partial')
        local after = snapshot(1,true,'b',{number=3,id='Y',upgradeCount=0,deleted=false})
        trace:observe(after,'customize')
        trace:observe(after,'schedule')
        pilot.read.produce_state=function() return after end
        trace:exam_start({stepType='Lesson',currentTurn=1},{phase='lesson'},{})
        trace:exam_result({active=false,lessonScore=0,lessonScoreSource='lesson'})
        trace:exam_start({stepType='AuditionMid1',currentTurn=4,score=234},{phase='midterm'},{})
        trace:flush_exam()
        trace:exam_start({currentTurn=1,hand={{id='Z'}},deck={{id='Y'}},stepType='AuditionFinal'}, {phase='final'}, {})
        trace:exam_result({active=true,isComplete=false,score=0})
        trace:exam_result({active=true,isComplete=true,score=45678})
        trace:exam_result({active=true,isComplete=true,score=45678})
        trace:settlement('ProduceEvaluate',{produceScore=888,evaluation={score=12456,source='view'}})
        trace:settlement('ProduceResult',{produceScore=999,evaluation={rank='SS'}})
        trace:settlement('ProduceResult',{produceScore=999,evaluation={rank='SS'}})
        return true
    "#).await;
    assert_eq!(rows[0]["params"]["kind"], "baseline");
    let changes = rows[1]["params"]["changes"].as_array().unwrap();
    assert_eq!(
        changes
            .iter()
            .map(|c| (&c["kind"], &c["after"]["number"]))
            .map(|(kind, n)| json!([kind, n]))
            .collect::<Vec<_>>(),
        [
            json!(["delete", 1]),
            json!(["upgrade", 2]),
            json!(["customize", 2]),
            json!(["acquire", 3])
        ]
    );
    assert_eq!(rows[3]["params"]["score"], 0);
    assert_eq!(rows[4]["params"]["opening"], false);
    assert!(rows[5]["params"]["score"].is_null());
    assert_eq!(rows[5]["params"]["lastObservedScore"], 234);
    assert_eq!(rows[6]["method"], "produce_exam_start");
    assert_eq!(rows[6]["params"]["exam"]["hand"][0]["id"], "Z");
    assert_eq!(rows[7]["method"], "produce_exam_result");
    assert_eq!(rows[7]["params"]["score"], 45678);
    assert_eq!(rows[9]["method"], "produce_evaluation");
    assert_eq!(rows[9]["params"]["score"], 12456);
    assert_eq!(rows[9]["params"]["rank"], "SS");
    assert_eq!(rows.len(), 10);
}

#[tokio::test]
async fn open_lesson_card_change_overlay_dismisses_via_dialog_button() {
    let rows = capture("open_lesson_card_change", r#"
        local visible = true
        local clickedPath = nil
        local st = {screen='ScheduleOpenLesson', layersActive=false, loading=false, errorSheetActive=false, topLayer='(none)'}
        pilot.state = function() return st end
        pilot.recover = function() end
        pilot.sleep = function() end
        pilot.read.produce_state = function()
            return {inProgress=true, stepNumber=2, deckContext={cards={
                {id=visible and 'p_card-01-men-0_026' or 'p_card-01-act-2_061', number=2, upgradeCount=1, deleted=false}}}}
        end
        pilot.read.find = function(p)
            if p.pattern == 'ScreenButton' then
                return {matches={{active=visible, path='ProduceCardDifferenceView(Clone)/ScreenButton'}}}
            elseif p.pattern == 'OverlayButton' then
                return {matches={{active=visible, path='ProduceDialogOverlay/FullScreen/OverlayButton'}}}
            elseif p.pattern == 'Message Text' then
                return {matches={{active=visible, path='ProduceCardDifferenceView(Clone)/UIContentArea/Message Container/Animation Root/Message Text',
                    text='思考の基本+をスタンドプレー+にチェンジしました'}}}
            end
            return {matches={}}
        end
        pilot.act.invoke_callback = function(p)
            clickedPath = p.path
            visible = false
            return {message='invoked ButtonBase.onClickedCallback on OverlayButton'}
        end
        require('produce.run_produce').run({args={maxProduceTicks=1}})
        assert(not visible, 'expected ProduceCardDifferenceView to be dismissed')
        assert(clickedPath == 'ProduceDialogOverlay/FullScreen/OverlayButton', tostring(clickedPath))
        return true
    "#).await;
    assert!(rows.iter().any(|r| r["params"]["source"] == "card_change"));
}

#[tokio::test]
async fn hif_main_result_last_hif_settles_to_home_via_bottom_complete_button() {
    let rows = capture("hif_main_settlement", r#"
        local run = require("produce.run_produce")
        local phase = "ProduceResultLastHif"
        local complete = "ScreenHeaderFooterCanvas/ContentArea/BottomRoot/Button/ProduceCompleteButton"
        local clicked = nil
        pilot.recover = function() end
        pilot.sleep = function() end
        pilot.wait.loading_done = function() end
        pilot.state = function()
            return {screen=phase, layersActive=false, loading=false, errorSheetActive=false, topLayer="(none)"}
        end
        pilot.read.produce_state = function(opts)
            local p = {
                produceId="produce-008", idolCardId="i_card-fktn-3-013",
                stepNumber=9, inProgress=false, status="Finished",
                produceScore=20885, vocal=1075, dance=3173, visual=1569,
            }
            if opts and opts.includeEvaluation then
                p.evaluation = {rank="Sss", source="UserProduceProgress.ResultMemory.Grade"}
            end
            return p
        end
        pilot.read.layout = function()
            return {nodes={
                {path=complete, active=true, interactable=true, clickable=true},
                {path=complete .. "/ButtonRoot/Main/Text", active=true, text="完了する"},
            }}
        end
        pilot.act.click_path = function(p)
            clicked = p.path
            assert(phase == "ProduceResultLastHif" and p.path == complete, tostring(p.path))
            phase = "home"
            return {status="requested", message="clicked ProduceCompleteButton"}
        end
        local res = run.run({args={mode="settle", produceId="produce-008", targetIdolCardId="i_card-fktn-3-013"}})
        assert(res.completed == true and res.screen == "home" and res.produceScore == 20885)
        assert(clicked == complete)
        return true
    "#).await;
    assert!(rows.iter().any(|r| r["params"]["rank"] == "Sss" && r["params"]["produceScore"] == 20885));
}
