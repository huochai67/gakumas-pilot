use pilot_core::{HandoffMode, MockBackend, PilotConfig, PilotEngine};
use pilot_lua::LuaRunner;
use std::{fs, path::PathBuf, sync::Arc};

async fn scenario(name: &str, code: &str) {
    let tmp = std::env::temp_dir().join(format!("pilot_daily_{name}_{}", std::process::id()));
    fs::create_dir_all(&tmp).unwrap();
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
    let clock = r#"
        local now = 0
        pilot.time.monotonic_ms = function() return now end
        pilot.wait.change = function(ms) now = now + ms end
        local requested = {status='requested', message='queued'}
    "#;
    let result = runner.eval_snippet(&format!("{clock}\n{code}"), false).await;
    drop(runner);
    fs::remove_dir_all(tmp).unwrap();
    result.unwrap();
    assert!(backend.recorded_calls().await.is_empty());
}

#[tokio::test]
async fn daily_plan_matches_execution_order_without_running_tasks() {
    scenario("daily_plan", r#"
        local daily = require("daily.run_all")
        local selected = { "daily.missions", "daily.activity_fee", "daily.capsule", "daily.capsule" }
        local plan = daily.plan({ enabledSteps = selected, runCapsule = true })
        assert(table.concat(plan, ",") == "daily.activity_fee,daily.capsule,daily.missions")
        assert(#selected == 4 and selected[1] == "daily.missions")
        assert(#daily.plan({ enabledSteps = {} }) == 0)
        assert(daily.plan({ enabledSteps = {}, runCapsule = true })[1] == "daily.capsule")
        assert(not pilot.config.exists(daily.id))
    "#).await;
}

const CLUB: &str = r#"
    local club = require('daily.club')
    local picker, confirm = 'GuildRequestItemSelectOverlayPresenter', 'GuildRequestItemConfirmSheetPresenter'
    local opened, reviewed, published, changes = 0, 0, 0, 0
    local target, fault = 'a', nil
    pilot.state = function()
        local layer
        if opened>0 then
            if reviewed==0 then layer=picker
            elseif published==0 then layer=fault=='unknown' and 'SimpleSheetPresenter' or confirm
            elseif now<1750 then layer=picker end
        end
        return {screen='guild',screenState='GuildTop',layersActive=layer~=nil,topLayer=layer,
            sheetReady=layer==confirm and now>=1250,loading=false}
    end
    pilot.read.club_state = function()
        local active=published==1 and now>=2250
        local selected=changes==1 and now>=1000 and 'b' or 'a'
        return {inClub=true,requestReceivable=false,requestActive=active,
            requestState=active and 'Requesting' or 'CanRequest',
            requestItemId=active and (fault=='wrong_receipt' and 'other' or target),
            remainingDonations=1, pickerId=fault=='replaced' and now>=500 and 8 or 7,
            pickerReady=opened==1 and now>=750 and fault~='blocked',selectedItemId=selected,
            requestItems={{itemId='a',name='ボーカル',selected=selected=='a'},
                          {itemId='b',name='ダンス',selected=selected=='b'}}}
    end
    pilot.act.club_request=function() opened=opened+1; return requested end
    pilot.act.club_select_item=function(p)
        assert(now>=750 and p.itemId=='b' and p.pickerId==7)
        changes=changes+1
        return requested
    end
    pilot.act.sheet_confirm=function(p)
        assert(p.itemId==target and p.pickerId==7)
        if p.expectedLayer==picker then
            assert(now>=750 and pilot.read.club_state().selectedItemId==p.itemId)
            reviewed=reviewed+1
            if fault=='rejected' then return {status='blocked',message='blocked: CampusBlocking(DialogBackBlocking)'} end
        else
            assert(p.expectedLayer==confirm and now>=1250)
            published=published+1
            if fault=='lost' then error('dispatched: timeout') end
        end
        return requested
    end
    pilot.act.club_donate=function() error('unexpected donation') end
"#;

#[tokio::test]
async fn club_waits_for_interactive_picker_and_verifies_the_exact_request() {
    for mode in ["auto", "dance"] {
        scenario(&format!("club_{mode}"), &format!(r#"{CLUB}
            target='{mode}'=='auto' and 'a' or 'b'
            local out=club.run({{args={{requestItem='{mode}',donateEnabled=false}}}})
            assert(out.requested and out.selectedItem==target and out.requestActive and now>=2250)
            assert(opened==1 and reviewed==1 and published==1 and changes==(target=='a' and 0 or 1))
        "#)).await;
    }
}

#[tokio::test]
async fn club_stops_on_blocked_or_changed_picker_and_never_replays_uncertain_requests() {
    for fault in ["blocked", "rejected", "replaced", "unknown", "wrong_receipt", "lost"] {
        scenario(&format!("club_{fault}"), &format!(r#"{CLUB}
            fault='{fault}'
            local out=club.run({{}})
            assert(out.ok==false and out.requiresHandoff and out.donated==0)
            assert(opened==1 and reviewed<=1 and published<=1)
            if fault=='rejected' then assert(out.reason:find('DialogBackBlocking')) end
            if fault=='lost' then assert(out.reason:find('dispatched')) end
            if fault=='wrong_receipt' or fault=='lost' then assert(published==1) else assert(published==0) end
            if fault=='blocked' or fault=='replaced' then assert(reviewed==0) end
        "#)).await;
    }
}

#[tokio::test]
async fn club_does_not_reopen_an_active_request_or_swallow_cancellation() {
    scenario("club_active", &format!(r#"{CLUB}
        pilot.read.club_state = function()
            if now<500 then return {{inClub=true,requestActive=true,remainingDonations=1}} end
            return {{inClub=true,requestActive=true,requestReceivable=false,
                requestState='Requesting',requestItemId='a',remainingDonations=1}}
        end
        local out=club.run({{args={{donateEnabled=false}}}})
        assert(now>=500 and out.requestActive and not out.requested and out.donated==0 and opened==0)
    "#)).await;
    scenario("club_missing_state", &format!(r#"{CLUB}
        pilot.read.club_state=function() return {{inClub=true,requestActive=true,remainingDonations=1}} end
        local ok,err=pcall(club.run,{{}})
        assert(not ok and tostring(err):find('无法读取社团募集状态') and opened==0)
    "#)).await;
    scenario("club_cancel", &format!(r#"{CLUB}
        pilot.wait.change=function() error("cancelled") end
        local ok,err=pcall(club.run,{{}})
        assert(not ok and tostring(err):find('cancelled') and opened==1 and reviewed==0 and published==0)
    "#)).await;
}

#[tokio::test]
async fn wait_deadline_includes_reads_and_preserves_failures() {
    scenario("wait", r#"
        local ui = require('lib.ui')
        local reads = 0
        local found = ui.wait_until(function()
            reads = reads + 1
            if now == 410 then return 'ready' end
            now = now + 40
        end, 410)
        assert(found == 'ready' and reads == 3)
        assert(ui.wait_until(function() return false end, 35) == nil and now == 445)
        local ok, err = pcall(ui.wait_until, function() error('read failed') end, 400)
        assert(not ok and tostring(err):find('read failed', 1, true))
        pilot.wait.change = function() error('cancelled') end
        ok, err = pcall(ui.wait_until, function() return false end, 400)
        assert(not ok and tostring(err):find('cancelled', 1, true))
    "#).await;
}

#[tokio::test]
async fn label_click_requires_one_enabled_button_with_an_unambiguous_path() {
    scenario("label", r#"
        local ui = require('lib.ui')
        local button = {path='Screen/Claim',active=true,clickable=true,interactable=false}
        local nodes = {
            {path='Screen',active=true,clickable=true},
            button,
            {path='Screen/Claim/Text',active=true,text='Claim'},
        }
        pilot.read.layout = function() return {nodes=nodes} end
        local clicks = {}
        pilot.act.click_path = function(p)
            clicks[#clicks+1] = p.path
            return requested
        end
        assert(not ui.click_text('Claim'))
        button.interactable = true
        nodes[4] = button
        assert(not ui.click_text('Claim'))
        nodes[4] = {path='Other',active=true,clickable=true,text='Claim'}
        assert(not ui.click_text('Claim'))
        nodes[4].active = false
        assert(ui.click_text('Claim'))
        assert(#clicks == 1 and clicks[1] == 'Screen/Claim')
    "#).await;
}

#[tokio::test]
async fn capsule_uses_one_guarded_batch_per_kind_with_live_limits() {
    scenario("capsule", r#"
        local capsule = require('daily.capsule')
        pilot.config.save(capsule.id, {kinds={'logic','sense','anomaly'}})
        local screen, layer, opened = 'coin_gasha', nil, nil
        local receipts, machines = {}, {
            {kind='friend', unlocked=true, drawCost=5, coinBalance=50, maxDrawCount=10},
            {kind='logic', unlocked=true, drawCost=5, coinBalance=19, maxDrawCount=10},
            {kind='sense', unlocked=true, drawCost=1, coinBalance=80, maxDrawCount=4},
            {kind='anomaly', unlocked=false, drawCost=1, coinBalance=80, maxDrawCount=10},
        }
        pilot.state = function() return {screen=screen, topLayer=layer, layersActive=layer~=nil, sheetReady=true} end
        pilot.nav.goto_screen = function(target)
            assert(screen == 'CoinGashaResult' and target == 'coin_gasha')
            screen = target
            return requested
        end
        pilot.read.capsule_state = function()
            local rows = {}
            for i,m in ipairs(machines) do
                rows[i] = {}
                for k,v in pairs(m) do rows[i][k] = v end
            end
            return {machines=rows}
        end
        pilot.act.capsule_draw = function(p)
            assert(not opened and screen == 'coin_gasha')
            layer, opened = 'HomeGashaItemConfirmSheetPresenter', p.kind
            return requested
        end
        pilot.act.sheet_confirm = function(p)
            assert(p.expectedLayer == layer and p.kind == opened)
            local m = machines[opened == 'logic' and 2 or 3]
            assert(p.drawCost == m.drawCost)
            m.coinBalance = m.coinBalance - p.drawCost * p.drawCount
            receipts[#receipts+1] = p.kind .. ':' .. p.drawCount
            if opened == 'logic' then screen = 'CoinGashaResult' end
            layer, opened = nil, nil
            return requested
        end
        local first = capsule.run({})
        assert(table.concat(first.drawn, ',') == 'logic,sense')
        assert(first.counts.logic == 1 and first.counts.sense == 1)
        local second = capsule.run({args={drawCount=7}})
        assert(second.counts.logic == 2 and second.counts.sense == 4)
        local third = capsule.run({args={drawCount=3}})
        assert(third.counts.logic == nil and third.counts.sense == 3)
        assert(table.concat(receipts, ',') == 'logic:1,sense:1,logic:2,sense:4,sense:3')
        assert(machines[2].coinBalance == 4 and machines[3].coinBalance == 72)
        assert(pilot.config.read(capsule.id).drawCount == 1)
    "#).await;
}

#[tokio::test]
async fn capsule_rejects_invalid_counts_and_stops_on_uncertain_debit() {
    scenario("capsule_unverified", r#"
        local capsule = require('daily.capsule')
        local clicks, confirms, layer = 0, 0, nil
        local row = {kind='friend', unlocked=true, drawCost=2, coinBalance=100}
        pilot.state = function() return {screen='coin_gasha', topLayer=layer, layersActive=layer~=nil} end
        pilot.read.capsule_state = function() return {machines={row}} end
        pilot.act.capsule_draw = function()
            clicks = clicks + 1
            layer = 'HomeGashaItemConfirmSheetPresenter'
            return requested
        end
        pilot.act.sheet_confirm = function()
            confirms, layer = confirms + 1, nil
            row.coinBalance = 98 -- only one draw debited instead of five
            return requested
        end
        local ok, err = pcall(capsule.run, {args={drawCount=5}})
        assert(not ok and tostring(err):find('GakumasPilotBridge.dll', 1, true))
        row.maxDrawCount = 10
        for _, count in ipairs({0, -1, 1.5, '3'}) do
            assert(not pcall(capsule.run, {args={drawCount=count}}))
        end
        assert(clicks == 0)
        assert(not pcall(capsule.run, {args={drawCount=5}}))
        assert(clicks == 1 and confirms == 1)
    "#).await;
}

#[tokio::test]
async fn capsule_waits_for_input_and_surfaces_a_blocked_button_without_replaying() {
    scenario("capsule_blocker", r#"
        local capsule = require('daily.capsule')
        local sheet = 'HomeGashaItemConfirmSheetPresenter'
        local active, opens, confirms = false, 0, 0
        local row = {kind='friend', unlocked=true, coinBalance=100, drawCost=10, maxDrawCount=10}
        pilot.read.capsule_state = function() return {machines={row}} end
        pilot.state = function()
            return {screen='coin_gasha', layersActive=active, topLayer=active and sheet or '(none)',
                sheetReady=active and now>=750}
        end
        pilot.act.capsule_draw = function()
            opens, active = opens + 1, true
            return requested
        end
        pilot.act.sheet_confirm = function(p)
            assert(now>=750 and p.expectedLayer==sheet and p.drawCount==1 and p.drawCost==10)
            confirms = confirms + 1
            return {status='blocked',message='CampusBlocking(DialogFrontBlocking) on ExecuteButton'}
        end
        local ok, err = pcall(capsule.run, {})
        assert(not ok and tostring(err):find('DialogFrontBlocking', 1, true), tostring(err))
        -- A second invocation doesn't own the old confirmation.
        ok, err = pcall(capsule.run, {})
        assert(not ok and tostring(err):find(sheet, 1, true))
        assert(opens==1 and confirms==1 and row.coinBalance==100)
    "#).await;
}

#[tokio::test]
async fn receipt_waits_for_the_cancel_button_and_never_confirms_a_blocked_close() {
    scenario("receipt_input", r#"
        local dialog = require('lib.dialog')
        local layer = 'MissionReceiveResultSheetPresenter'
        local closes = 0
        pilot.state = function()
            return {layersActive=true, topLayer=layer, sheetReady=now>=750}
        end
        pilot.act.sheet_close = function(p)
            assert(now>=750 and p.expectedLayer==layer)
            closes = closes + 1
            return {status='blocked',message='DialogFrontBlocking on CancelButton'}
        end
        pilot.act.sheet_confirm = function() error('must not confirm when close was blocked') end
        local _, reason = dialog.wait_result(function() return true end, 500)
        assert(reason:find(layer,1,true) and closes==0)
        assert(not dialog.dismiss_rewards() and closes==1)
    "#).await;
}

#[tokio::test]
async fn work_drains_consecutive_auto_results_before_dispatching_each_job_once() {
    scenario("work_results", r#"
        local work = require('daily.work')
        local overlay, receipt = 'WorkResultOverlayPresenter', 'WorkResultSheetPresenter'
        local screen, selected, confirming = 'home', nil, false
        local receipts, closes, clicks, starts = 0, 0, 0, 0
        local jobs = {'MiniLive', 'LiveStreaming'}
        local states = {MiniLive='Completed', LiveStreaming='Completed'}
        pilot.nav.goto_screen = function(target)
            assert(target=='work' and screen=='home')
            screen = 'WorkTop'
            return requested
        end
        pilot.state = function()
            local layer, ready
            if confirming then
                layer, ready = 'WorkStartConfirmSheetPresenter', true
            elseif screen=='WorkTop' and (now<7000 or receipts<2) then
                -- Both receipts share a presenter name, with no empty frame between them.
                local elapsed = now<3500 and now or now-3500
                layer = elapsed<2500 and overlay or receipt
                ready = elapsed>=3000
            end
            return {screen=screen=='home' and 'home' or 'work', screenState=screen,
                layersActive=layer~=nil, topLayer=layer, sheetReady=ready}
        end
        pilot.read.daily_state = function()
            return {works={{workType=jobs[1],state=states[jobs[1]]},
                           {workType=jobs[2],state=states[jobs[2]]}}}
        end
        pilot.act.click_path = function(p)
            clicks = clicks+1
            return {status='unavailable',message='not found: '..p.path}
        end
        pilot.act.sheet_close = function(p)
            assert(p.expectedLayer==receipt and pilot.state().sheetReady)
            closes = closes+1
            return {status='unavailable',message='NO_ACTIVE_SHEET'}
        end
        pilot.act.sheet_confirm = function(p)
            assert(p.expectedLayer==pilot.state().topLayer and pilot.state().sheetReady)
            if p.expectedLayer==receipt then
                assert(receipts==(now<3500 and 0 or 1), 'duplicate or missed work receipt')
                receipts = receipts+1
                states[jobs[receipts]] = 'Acceptable'
            else
                assert(confirming and selected==jobs[starts])
                states[selected] = 'Working'
                screen, selected, confirming = 'WorkTop', nil, false
            end
            return requested
        end
        pilot.act.work_select = function(p)
            assert(receipts==2 and now>=7500 and p.work==jobs[starts+1])
            screen, selected = 'WorkSelect', p.work
            return requested
        end
        pilot.act.work_start = function(p)
            assert(not confirming and states[selected]=='Acceptable' and p.durationIndex==2)
            starts, confirming = starts+1, true
            return requested
        end
        local out = work.run({args={durationMode='2'}})
        assert(receipts==2 and closes==2 and clicks==0 and starts==2)
        assert(out.finished==2 and out.started==2)
    "#).await;
}

#[tokio::test]
async fn work_waits_for_return_and_never_silently_skips_the_second_job() {
    scenario("work_return", r#"
        local run = require('daily.work').run
        local function check(mode, failure)
            now = 0
            local screen, selected, first_start, back_sent = 'home', nil, nil, nil
            local starts, clicks = 0, 0
            local states = {MiniLive='Acceptable', LiveStreaming='Acceptable'}
            pilot.nav.goto_screen = function(target)
                assert(target=='work')
                screen = 'WorkTop'
                return requested
            end
            pilot.state = function()
                if screen=='WorkSelect' and starts==1 and not selected then
                    if (mode=='auto' and now-first_start>=3000)
                        or (mode=='transition' and clicks>0)
                        or (back_sent and mode~='stuck' and now-back_sent>=1000) then
                        screen = 'WorkTop'
                    end
                end
                return {screen=screen=='home' and 'home' or 'work',screenState=screen,
                    loading=false,layersActive=false}
            end
            pilot.read.daily_state = function()
                return {works={{workType='MiniLive',state=states.MiniLive},
                               {workType='LiveStreaming',state=states.LiveStreaming}}}
            end
            pilot.act.work_select = function(p)
                assert(screen=='WorkTop' and states[p.work]=='Acceptable')
                if mode=='rejected' and p.work=='LiveStreaming' then
                    return {status='blocked',message='selection rejected'}
                end
                if mode=='changed' and p.work=='LiveStreaming' then states[p.work]='Working' end
                screen, selected = 'WorkSelect', p.work
                return requested
            end
            pilot.act.work_start = function()
                assert(selected==(starts==0 and 'MiniLive' or 'LiveStreaming') and starts<2)
                starts = starts+1
                first_start = first_start or now
                states[selected], selected = 'Working', nil
                return requested
            end
            pilot.act.click_path = function(p)
                clicks = clicks+1
                assert(screen=='WorkSelect' and not back_sent and p.path:match('/BackButton$'))
                if mode=='auto' or mode=='transition' or mode=='blocked' or (mode=='retry' and clicks==1) then
                    return {status='blocked',message='blocked: CanvasGroup(FooterTransitionRoot)'}
                end
                assert(p.expectedLayer=='(none)')
                back_sent = now
                return requested
            end
            local ok, result = pcall(run, {args={durationMode='2'}})
            if failure then
                assert(not ok and tostring(result):find('LiveStreaming') and tostring(result):find(failure,1,true),
                    mode..': '..tostring(result))
                assert(starts==1 and now<15000)
            else
                assert(ok and result.started==2 and starts==2, mode..': '..tostring(result))
            end
            if mode=='auto' then assert(clicks==0)
            elseif mode=='retry' then assert(clicks==2)
            elseif mode~='blocked' then assert(clicks==1) end
        end
        check('auto')
        check('transition')
        check('retry')
        check('blocked', 'CanvasGroup(FooterTransitionRoot)')
        check('stuck', 'WorkTop')
        check('rejected', 'selection rejected')
        check('changed', '已不可派遣')
    "#).await;
}

#[tokio::test]
async fn work_animation_times_out_without_clicks_and_reports_the_actual_blocked_receipt() {
    scenario("work_blocked", r#"
        local nav = require('lib.nav')
        local overlay, receipt = 'WorkResultOverlayPresenter', 'WorkResultSheetPresenter'
        local show_result, closes = false, 0
        pilot.state = function()
            local ready = show_result and now>=12500
            return {screen='work',layersActive=true,topLayer=ready and receipt or overlay,sheetReady=ready}
        end
        pilot.act.click_path = function() error('unexpected click on work animation') end
        pilot.act.sheet_close = function(p)
            assert(p.expectedLayer==receipt)
            closes = closes+1
            return {status='blocked',message='DialogFrontBlocking on CancelButton'}
        end
        pilot.act.sheet_confirm = function() error('unexpected confirmation') end
        local ok, err = pcall(nav.goto_screen, 'work')
        assert(not ok and tostring(err):find('结算动画') and closes==0 and now==12000)
        show_result = true
        ok, err = pcall(nav.goto_screen, 'work')
        assert(not ok and tostring(err):find(receipt) and tostring(err):find('DialogFrontBlocking') and closes==1)
    "#).await;
}

#[tokio::test]
async fn failed_back_navigation_prevents_home_jump() {
    scenario("nav", r#"
        local nav = require('lib.nav')
        local screen = 'support_detail'
        pilot.state = function() return {screen=screen} end
        local back, jumps = 0, 0
        pilot.act.click_path = function(p)
            assert(p.path == 'BackButton')
            back = back + 1
            return requested
        end
        pilot.nav.goto_screen = function() jumps = jumps + 1; return requested end
        assert(not pcall(nav.goto_screen, 'home'))
        assert(back == 1 and jumps == 0)
        screen = 'support'
        assert(not pcall(nav.goto_screen, 'home'))
        assert(jumps == 1)
    "#).await;
}

#[tokio::test]
async fn daily_startup_does_not_close_or_recover_an_unowned_contest_result() {
    scenario("unowned_contest", r#"
        local run = require('daily.run_all').run
        local actions = 0
        local function act() actions=actions+1; return requested end
        pilot.nav.goto_screen, pilot.recover, pilot.act.invoke_callback = act, act, act
        require('daily.activity_fee').run = act
        pilot.state = function()
            if now==0 then return {screen='pvp',screenState='HomeTop',loading=true} end
            return {screen='ContestTotalResult',screenState='ContestTotalResult',layersActive=true,
                topLayer='ContestResultRateRewardSheetPresenter'}
        end
        pilot.act.sheet_close = act
        local result = run({args={enabledSteps={'daily.activity_fee','daily.contest'}}})
        assert(result.ok==false and result.requiresHandoff and result.status=='unowned_contest')
        assert(result['daily.contest'].ok==false and not result['daily.activity_fee'] and actions==0)
        assert(not pcall(require('lib.nav').goto_screen, 'home') and actions==0)
    "#).await;
}

#[tokio::test]
async fn daily_chain_distinguishes_recoverable_errors_from_business_and_contest_failures() {
    scenario("chain", r#"
        local run = require('daily.run_all').run
        local activity = require('daily.activity_fee')
        local contest = require('daily.contest')
        local club = require('daily.club')
        local recoveries, later, jumps = 0, 0, 0
        local screen = 'guild'
        pilot.state = function() return {screen=screen} end
        pilot.recover = function() recoveries = recoveries+1 end
        pilot.nav.goto_screen = function(target)
            jumps, screen = jumps+1, target
            return requested
        end
        club.run = function() later=later+1; return {donated=1} end
        activity.run = function() error('ordinary failure') end
        contest.run = function() return {ok=true,skipped=true} end
        local args = {enabledSteps={'daily.activity_fee','daily.contest','daily.club'}}
        local summary = run({args=args})
        assert(not summary['daily.activity_fee'].ok and summary['daily.contest'].ok)
        assert(summary['daily.club'].result.donated==1 and later==1 and recoveries==1 and jumps==1)

        screen = 'guild'
        activity.run = function() return {ok=false,status='failed',reason='business failure'} end
        summary = run({args=args})
        assert(summary.ok==false and summary['daily.activity_fee'].error=='business failure')
        assert(not summary['daily.contest'] and not summary['daily.club'])
        activity.run = function() return {collected=true} end
        contest.run = function() error('unknown delivery') end
        summary = run({args=args})
        assert(summary.ok==false and summary.requiresHandoff and summary['daily.activity_fee'].ok)
        assert(not summary['daily.contest'].ok and summary.reason:find('unknown delivery',1,true))
        assert(not summary['daily.club'] and later==1 and recoveries==1 and jumps==1)
    "#).await;
}

#[tokio::test]
async fn delayed_collection_never_resubmits_or_confirms_an_unknown_sheet() {
    scenario("fee", r#"
        local fee = require('daily.activity_fee')
        local sent, layer = 0, nil
        pilot.state = function() return {screen='home',layersActive=layer~=nil,topLayer=layer} end
        pilot.read.daily_state = function()
            return {moneyLastReceivedTime=100, moneyUnreceived=42, moneyReceivable=true}
        end
        pilot.act.daily_collect_money = function()
            sent = sent + 1
            if sent == 2 then layer = 'ShopProductConfirmSheetPresenter' end
            return requested
        end
        assert(fee.run({}).collected == false and sent == 1)
        assert(fee.run({}).collected == false and sent == 2)
        layer = nil
        pilot.act.daily_collect_money = function() return {status='unavailable'} end
        local clicks = 0
        pilot.act.click_path = function(p)
            assert(p.path:match('/MoneyButton$'))
            clicks = clicks + 1
            return requested
        end
        pilot.read.daily_state = function()
            return {moneyLastReceivedTime=100+clicks, moneyUnreceived=42, moneyReceivable=true}
        end
        assert(fee.run({}).collected and clicks == 1)
    "#).await;
}

#[tokio::test]
async fn rewards_are_drained_once_and_wrong_mission_tab_never_submits() {
    scenario("mission", r#"
        local layer, closing, received, overlays = nil, nil, false, 0
        pilot.state = function()
            if closing and now >= closing then layer, closing = nil, nil end
            if received and not layer and overlays == 0 and now >= 750 then
                layer = 'MissionReceiveRewardOverlayPresenter'
            end
            return {screen='mission',topLayer=layer,layersActive=layer~=nil,sheetReady=true}
        end
        pilot.read.mission_list = function(p)
            local due = p.category == 'Weekly' or not received
            return {activeCategory='Daily',items={{receivable=due}}}
        end
        pilot.act.mission_receive = function(p)
            assert(not received and p.category == 'Daily')
            received, layer = true, 'MissionReceiveResultSheetPresenter'
            return requested
        end
        pilot.act.sheet_close = function(p)
            assert(p.expectedLayer == layer and not closing)
            closing = now + 500
            return requested
        end
        pilot.read.layout = function()
            return {nodes={{active=true,text='ウィークリー',path='CampusSimpleTabButtonGroup/Weekly/ButtonText'}}}
        end
        pilot.act.click_path = function(p)
            if p.expectedLayer then
                assert(p.expectedLayer == layer and layer == 'MissionReceiveRewardOverlayPresenter')
                overlays, layer = overlays + 1, nil
            else
                assert(not layer and p.path:match('/Weekly$'))
                -- A delivered tab click does not mean the model switched tabs.
            end
            return requested
        end
        local result = require('daily.missions').run({})
        assert(overlays == 1 and not result.layersActiveAfter)
        assert(result.dailyAfter == 0 and result.weeklyAfter == 1)
    "#).await;
}

#[tokio::test]
async fn confirmation_stops_on_layer_change_and_does_not_retry_a_pending_action() {
    scenario("confirm", r#"
        local dialog = require('lib.dialog')
        local expected = 'WorkStartConfirmSheetPresenter'
        local count = 0
        pilot.act.sheet_confirm = function(p)
            assert(p.expectedLayer == expected)
            count = count + 1
            return requested
        end
        pilot.state = function()
            return {layersActive=true,topLayer=now==0 and expected or 'SimpleSheetPresenter',sheetReady=now>0}
        end
        assert(not dialog.confirm(expected) and count == 0)
        pilot.state = function() return {layersActive=true,topLayer=expected,sheetReady=true} end
        assert(not dialog.wait_result(function() return false end, 3000, expected))
        assert(count == 1)

        local switch = now + 250
        pilot.state = function()
            return {layersActive=now>=switch,topLayer=expected,sheetReady=true}
        end
        assert(not dialog.wait_result(function() return true end, 3000, expected))
        assert(count == 1)
    "#).await;
}

#[tokio::test]
async fn support_requires_the_selected_card_and_an_observed_level_change() {
    scenario("support", r#"
        local screen, detail, ready = 'support', 'wrong', false
        local executions = 0
        pilot.state = function() return {screen=screen} end
        pilot.read.support_list = function()
            return {cards={{id='a',name='A',level=1,maxLevel=10}},
                    detailCardId=detail,enhanceReady=ready}
        end
        pilot.act.support_upgrade = function(p)
            assert(p.cardId == 'a' and p.level == 1)
            if screen == 'support' then
                assert(not p.execute)
                screen = 'support_detail'
            elseif p.execute then
                assert(ready)
                executions = executions + 1
            else
                assert(detail == 'a')
                ready = true
            end
            return requested
        end
        pilot.act.click_path = function(p)
            assert(p.path == 'BackButton')
            screen = 'support'
            return requested
        end
        local run = require('daily.support').run
        assert(not run({args={force=true}}).upgraded and executions == 0)
        detail = 'a'
        assert(not run({args={force=true}}).upgraded and executions == 1)
    "#).await;
}
