use pilot_core::{HandoffMode, MockBackend, PilotConfig, PilotEngine};
use pilot_lua::LuaRunner;
use std::{fs, path::PathBuf, sync::Arc};

async fn scenario(name: &str, code: &str) {
    let tmp = std::env::temp_dir().join(format!("pilot_contest_{name}_{}", std::process::id()));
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
    // Exercise the same JSON null representation that mlua receives from pvp_state.
    runner
        .config_store()
        .save("seats", &serde_json::json!({"empty": null}))
        .unwrap();
    // Model only the game and sampled outcomes. Exercise the real configuration,
    // decision, action ordering, navigation, receipt and wait code without a clock.
    let fixture = r#"
        local contest = require('daily.contest')
        local now, screen, layer = 0, 'pvp', nil
        local homeTab, errorSheet, jumps, recoveries = false, false, {}, 0
        local remaining, displayed, debit = 5, nil, 1
        local previews, forecasts, receipts, closes = 0, 0, 0, 0
        local challenges, starts = {}, {}
        local requested = {status='requested'}
        local empty = pilot.config.read('seats').empty
        local function actor(id) return {characterId=id, idolCardId='card-'..id} end
        local function seat(id) return {main=actor(id)} end
        local rules = {appVersion='app', masterHash='v1', examSettingId='exam', stages={
            {stage=2, turn=8, vocal=1, dance=3, visual=2, gimmickId=''},
            {stage=1, turn=7, vocal=3, dance=2, visual=1, gimmickId='effect'},
        }}
        local own = {teams={
            {stage=1, slots={seat('a'), empty, seat('b')}},
            {stage=2, slots={seat('c')}},
        }}
        local function receipt(slot)
            return {appVersion='app', masterHash='v1', examSettingId='exam', isValidVersion=true,
                isHistory=false, isRehearsal=false, isWin=false, stages={
                    {stage=1, limitTurn=7, vocal=3, dance=2, visual=1, gimmickId='effect',
                        own={actor('a'), empty, actor('b')}, rival={empty, actor(slot)}},
                    {stage=2, limitTurn=8, vocal=1, dance=3, visual=2, gimmickId='',
                        own={actor('c'), empty}, rival={actor('d')}},
                }}
        end
        local battle
        local rivals = {
            {slot='high', power=200, earnedRate=100},
            {slot='middle', power=100, earnedRate=80},
            {slot='low', power=300, earnedRate=40},
        }
        for _, r in ipairs(rivals) do
            r.teams = {
                {stage=2, slots={seat('d')}},
                {stage=1, slots={empty, seat(r.slot), empty}},
            }
        end
        local wins = {high=6, middle=8, low=9}
        local function guard(slot) return slot .. ':' .. previews end
        pilot.time.monotonic_ms = function() return now end
        pilot.wait.change = function(ms) now = now + ms end
        pilot.state = function()
            local state = screen=='pvp' and (homeTab and 'HomeTop' or 'PvpRateTop') or screen
            return {screen=screen, screenState=state, layersActive=layer~=nil, topLayer=layer,
                errorSheetActive=errorSheet}
        end
        pilot.recover = function() recoveries = recoveries+1 end
        pilot.nav.goto_screen = function(target)
            jumps[#jumps+1] = target
            if target=='PvpRateTop' then
                assert(screen=='pvp' and homeTab)
                homeTab = false
            else
                assert(screen=='pvp' and not homeTab and target=='home')
                screen = target
            end
            return requested
        end
        local resultPath = 'ScreenHeaderFooterCanvas/ContentArea/MainButton'
        local resultLabel = '終了'
        pilot.read.layout = function()
            if screen=='ContestTotalResult' then
                return {nodes={
                    {active=true, path=resultPath, clickable=true, interactable=true},
                    {active=true, path=resultPath..'/ButtonRoot/Main/Text', text=resultLabel},
                }}
            end
            return {nodes={{active=true, name='ValueText', text=(displayed or remaining)..'/5'}}}
        end
        pilot.read.pvp_state = function(p)
            if p and p.includeResult then
                assert(screen=='ContestTotalResult' and not p.includeLineups)
                receipts = receipts + 1
                return {battle=battle}
            end
            assert(screen=='pvp' and not homeTab)
            if p and p.includeLineups then
                previews = previews + 1
                for _, r in ipairs(rivals) do r.lineupGuard = guard(r.slot) end
                return {remainingChallenges=remaining, rules=rules, own=own, rivals=rivals}
            end
            return {remainingChallenges=remaining, rivals={}}
        end
        pilot.solver.contest_simulate = function(req)
            forecasts = forecasts + 1
            assert(req.mode=='simulate' and req.samples==10)
            assert(math.type(req.seed)=='integer' and req.seed>=0 and req.seed<=0xffffffff)
            assert(req.snapshot.rules==rules and req.snapshot.rivals==rivals and not req.rival)
            local rows = {}
            for i=#rivals,1,-1 do
                local r = rivals[i]
                local n = wins[r.slot]
                rows[#rows+1] = {slot=r.slot, power=r.power, earnedRate=r.earnedRate,
                    wins=n, winRate=n/req.samples, expectedPoints=n/req.samples*r.earnedRate}
            end
            return {mode='simulate', seed=req.seed, samples=req.samples, rivals=rows}
        end
        pilot.act.pvp_challenge = function(p)
            assert(screen=='pvp' and p.lineupGuard==guard(p.rival))
            challenges[#challenges+1] = p.rival
            screen = 'PvpRateBattleConfirm'
            return requested
        end
        pilot.act.pvp_start = function(p)
            assert(screen=='PvpRateBattleConfirm' and not layer)
            assert(p.rival==challenges[#challenges] and p.lineupGuard==guard(p.rival))
            starts[#starts+1] = p.rival
            screen, battle = 'ContestTotalResult', receipt(p.rival)
            return requested
        end
        pilot.act.invoke_callback = function(p)
            assert(screen=='ContestTotalResult' and p.path=='ScreenHeaderFooterCanvas/ContentArea/MainButton')
            closes = closes + 1
            screen, remaining = 'pvp', remaining-debit
            return requested
        end
        local function handoff(result, status, verified)
            assert(result.ok==false and result.status==status and result.requiresHandoff==true)
            assert(type(result.reason)=='string' and result.reason~='' and result.challenged==(verified or 0))
        end
        local function predict(policy, percent, limit)
            return contest.run({args={rivalPolicy=policy, minWinRatePercent=percent, maxMatches=limit or 1,
                simulationSamples=10, allowExperimentalPredictions=true}})
        end
    "#;
    let result = runner.eval_snippet(&format!("{fixture}\n{code}"), false).await;
    drop(runner);
    fs::remove_dir_all(tmp).unwrap();
    result.unwrap();
    assert!(backend.recorded_calls().await.is_empty());
}

#[tokio::test]
async fn ordinary_policies_honor_mission_caps_and_live_counter_without_forecasting() {
    scenario("ordinary", r#"
        pilot.read.mission_list = function() return {items={{id='daily_pvp', received=true}}} end
        assert(contest.run({args={onlyForMission=true}}).reason=='daily_mission_done')
        displayed = 0
        assert(contest.run({}).challenged==0 and previews==0)
        screen, displayed = 'pvp', nil
        assert(contest.run({args={maxMatches=1}}).challenged==1)
        for _, slot in ipairs({'low','middle','high'}) do
            screen = 'pvp'
            local summary = contest.run({args={rivalPolicy=slot, maxMatches=1}})
            assert(summary.challenged==1 and summary.remaining==remaining)
        end
        assert(table.concat(starts, ',')=='middle,low,middle,high')
        assert(forecasts==0 and receipts==4 and closes==4 and remaining==1)
    "#).await;
}

#[tokio::test]
async fn panel_run_keeps_opponents_visible_and_does_not_change_the_next_daily_run() {
    scenario("panel", r#"
        local start = pilot.act.pvp_start
        pilot.act.pvp_start = function(p)
            local sent = start(p)
            battle.isWin = #starts == 1
            return sent
        end
        local result = contest.run({args={returnHomeAfter=false, rivalPolicy='high', maxMatches=2}})
        assert(result.ok and result.challenged==2 and result.wins==1 and result.remaining==3)
        assert(screen=='pvp' and #jumps==0 and table.concat(starts, ',')=='high,high')
        local daily = contest.run({})
        assert(daily.ok and daily.challenged==3 and daily.wins==0 and daily.remaining==0)
        assert(screen=='home' and table.concat(starts, ',')=='high,high,middle,middle,middle')
    "#).await;
}

#[tokio::test]
async fn home_pvp_tab_is_not_the_contest_presenter_on_entry_or_after_settlement() {
    scenario("alias", r#"
        homeTab = true
        pilot.read.mission_list = function()
            return {items={{id='daily_pvp', receivable=closes>0}}}
        end
        local result = contest.run({args={onlyForMission=true}})
        assert(result.ok and result.challenged==1 and result.remaining==4)
        assert(table.concat(jumps, ',')=='PvpRateTop,home' and #starts==1 and closes==1)
        local close = pilot.act.invoke_callback
        pilot.act.invoke_callback = function(p)
            local result = close(p)
            homeTab = true
            return result
        end
        screen, jumps = 'pvp', {}
        handoff(contest.run({}), 'unverified')
        assert(#starts==2 and closes==2 and #jumps==0 and homeTab)
    "#).await;
}

#[tokio::test]
async fn predictions_require_explicit_consent_samples_and_a_qualifying_opponent() {
    scenario("opt_in", r#"
        local args = {rivalPolicy='max_win_rate'}
        assert(contest.run({args=args}).reason=='predictions_disabled')
        args.allowExperimentalPredictions = 'true'
        assert(contest.run({args=args}).reason=='predictions_disabled')
        args.allowExperimentalPredictions, args.simulationSamples = true, 1
        assert(not pcall(contest.run, {args=args}))
        assert(previews==0 and forecasts==0)
        assert(not pcall(predict, 'max_reward_above_threshold', -1))
        local summary = predict('max_reward_above_threshold', 91)
        assert(summary.challenged==0 and summary.reason=='below_min_win_rate')
        assert(#challenges==0 and #starts==0 and forecasts==1 and remaining==5)
    "#).await;
}

#[tokio::test]
async fn ranks_full_series_and_accepts_the_threshold_boundary() {
    scenario("ranking", r#"
        assert(predict('max_win_rate').challenged==1)
        screen = 'pvp'
        assert(predict('max_expected_points').challenged==1)
        screen = 'pvp'
        assert(predict('max_reward_above_threshold', 60).challenged==1)
        assert(table.concat(starts, ',')=='low,middle,high')
        assert(receipts==3 and forecasts==3)
    "#).await;
}

#[tokio::test]
async fn tie_breaks_ignore_forecast_order_and_each_match_uses_a_fresh_preview() {
    scenario("ties", r#"
        -- Equal win counts favor higher points. Equal expectations favor more wins.
        wins = {high=8,middle=8,low=8}
        assert(predict('max_win_rate').challenged==1)
        screen = 'pvp'
        wins = {high=4,middle=5,low=10}
        assert(predict('max_expected_points').challenged==1)
        screen = 'pvp'
        wins = {high=7,middle=7,low=7}
        for _, r in ipairs(rivals) do r.earnedRate = 50 end
        local close = pilot.act.invoke_callback
        pilot.act.invoke_callback = function(p)
            local result = close(p)
            -- Equal points, wins and power after the first match: prefer preview order.
            for _, r in ipairs(rivals) do r.power = 100 end
            return result
        end
        assert(predict('max_reward_above_threshold',70,2).challenged==2)
        assert(table.concat(starts, ',')=='high,low,middle,high')
        assert(forecasts==4 and previews==4 and receipts==4)
    "#).await;
}

#[tokio::test]
async fn unsupported_or_inconsistent_predictions_do_not_fall_back_to_power() {
    scenario("unsupported", r#"
        local simulate = pilot.solver.contest_simulate
        for _, invalidate in ipairs({
            function(r) error('unsupported rules') end,
            function(r) r.seed = r.seed ~ 1 end,
            function(r) r.samples = 9 end,
            function(r) r.rivals[3] = nil end,
            function(r) r.rivals[2].slot = r.rivals[1].slot end,
            function(r) r.rivals[1].wins = 11 end,
            function(r) r.rivals[3].earnedRate = 99 end,
        }) do
            pilot.solver.contest_simulate = function(req)
                local result = simulate(req)
                invalidate(result)
                return result
            end
            assert(not pcall(predict, 'max_win_rate'))
        end
        local read = pilot.read.pvp_state
        pilot.read.pvp_state = function(p)
            local snapshot = read(p)
            if p and p.includeLineups then snapshot.rivals[2].lineupGuard = nil end
            return snapshot
        end
        assert(not pcall(contest.run, {}))
        assert(#challenges==0 and #starts==0 and remaining==5)
    "#).await;
}

#[tokio::test]
async fn rejected_stale_or_delayed_requests_are_never_replayed_or_blindly_confirmed() {
    scenario("guard", r#"
        local open = pilot.act.pvp_challenge
        local attempts = 0
        for _, status in ipairs({'failed','blocked','pending','requested'}) do
            pilot.act.pvp_challenge = function(p)
                attempts = attempts + 1
                return {status=status, message='no transition'}
            end
            local result = contest.run({})
            handoff(result, 'not_started')
            assert(screen=='pvp')
        end
        assert(attempts==4 and #starts==0)
        pilot.act.pvp_challenge = function(p)
            local result = open(p)
            layer = 'UnknownConfirmSheet'
            return result
        end
        handoff(contest.run({}), 'not_started')
        assert(#starts==0)
        layer, screen = nil, 'pvp'
        pilot.act.pvp_challenge = open
        pilot.act.pvp_start = function(p)
            assert(p.lineupGuard==guard('low'))
            starts[#starts+1] = p.rival
            return {status='blocked', message='lineup changed'}
        end
        local result = predict('max_win_rate',nil,5)
        handoff(result, 'unverified')
        assert(result.reason:find('lineup changed',1,true))
        handoff(contest.run({}), 'unowned_contest')
        assert(#challenges==2 and #starts==1 and closes==0)
    "#).await;
}

#[tokio::test]
async fn wrong_rules_or_physical_lineup_block_receipt_close_and_all_further_actions() {
    scenario("receipt", r#"
        local start = pilot.act.pvp_start
        for i, change in ipairs({
            function(b) b.isHistory=true end,
            function(b) b.isRehearsal=true end,
            function(b) b.isValidVersion=false end,
            function(b) b.isValidVersion=nil end,
            function(b) b.isWin=nil end,
            function(b) b.appVersion='other' end,
            function(b) b.masterHash='other' end,
            function(b) b.examSettingId='other' end,
            function(b) b.stages[2]=nil end,
            function(b) b.stages[2].stage=1 end,
            function(b) b.stages[2].limitTurn=9 end,
            function(b) b.stages[2].vocal=4 end,
            function(b) b.stages[1].dance=4 end,
            function(b) b.stages[1].visual=4 end,
            function(b) b.stages[1].gimmickId='' end,
            function(b) b.stages[1].own[3].characterId='other' end,
            function(b) b.stages[1].own[1].idolCardId='other' end,
            function(b) b.stages[1].rival[2].characterId='high' end,
            function(b) b.stages[2].rival[1].idolCardId='other' end,
            function(b) b.stages[1].own={actor('a'), actor('b'), empty} end,
            function(b) b.stages[1].own={actor('a')} end,
            function(b) b.stages[1].rival={actor('middle'), empty} end,
            function(b) b.stages[2].rival[2]=actor('extra') end,
            function(b) b.stages[2].own[1]=empty end,
        }) do
            screen = 'pvp'
            pilot.act.pvp_start = function(p)
                local sent = start(p)
                change(battle)
                return sent
            end
            handoff(contest.run({}), 'unverified')
            assert(#starts==i and receipts==i and closes==0 and #jumps==0 and recoveries==0)
        end
    "#).await;
}

#[tokio::test]
async fn missing_identity_or_ambiguous_stages_prevent_submission() {
    scenario("incomplete", r#"
        rules.stages[1].stage = 1
        assert(not pcall(contest.run, {}))
        rules.stages[1].stage = 2
        own.teams[1].slots[3].main.characterId = ''
        assert(not pcall(contest.run, {}))
        own.teams[1].slots[3].main.characterId = 'b'
        rivals[2].teams[2].slots[2].main.idolCardId = nil
        assert(not pcall(contest.run, {}))
        assert(#challenges==0 and #starts==0)
    "#).await;
}

#[tokio::test]
async fn only_one_verified_debit_allows_another_attempt() {
    scenario("debit", r#"
        for _, spent in ipairs({0,2}) do
            screen, debit = 'pvp', spent
            local result = contest.run({})
            handoff(result, 'unverified')
            assert(result.wins==0)
        end
        assert(#starts==2 and receipts==2 and closes==2 and #jumps==0)
        -- The game cache can lag; wait for the live counter, not a second submission.
        local update_at = now + 1250
        screen, debit = 'pvp', 0
        local layout = pilot.read.layout
        pilot.read.layout = function()
            if now >= update_at then displayed = remaining - 1 end
            return layout()
        end
        local result = contest.run({args={maxMatches=1}})
        assert(result.ok and result.challenged==1 and result.remaining==2 and #starts==3)
    "#).await;
}

#[tokio::test]
async fn unowned_confirmations_and_active_matches_are_left_for_manual_review() {
    scenario("resume", r#"
        for _, page in ipairs({'PvpRateBattleConfirm','ContestPreparation','ContestMatchResult','ContestTotalResult'}) do
            screen, errorSheet = page, true
            local result = contest.run({args={maxMatches=1}})
            handoff(result, 'unowned_contest')
            assert(result.reason:find(page,1,true))
        end
        assert(#starts==0 and #challenges==0 and closes==0 and receipts==0 and #jumps==0 and recoveries==0)
    "#).await;
}

#[tokio::test]
async fn owned_match_can_skip_preparation_and_advance_to_a_verified_result() {
    scenario("preparation", r#"
        local start, close = pilot.act.pvp_start, pilot.act.invoke_callback
        local skipped, advanced = 0, 0
        pilot.act.pvp_start = function(p)
            local sent = start(p)
            screen = 'ContestPreparation'
            return sent
        end
        pilot.act.invoke_callback = function(p)
            if screen=='ContestPreparation' then
                assert(p.path=='ScreenCanvas/ContentArea/ButtonRoot/SkipButton')
                skipped, screen = skipped+1, 'ContestMatchResult'
                return requested
            end
            return close(p)
        end
        pilot.read.find = function()
            return {matches={{active=true, path='BackgroundTap'}}}
        end
        pilot.act.click_path = function(p)
            assert(screen=='ContestMatchResult' and p.path=='BackgroundTap')
            advanced, screen = advanced+1, 'ContestTotalResult'
            return requested
        end
        local result = contest.run({args={maxMatches=1}})
        assert(result.ok and result.challenged==1 and result.remaining==4)
        assert(skipped==1 and advanced==1 and receipts==1 and #challenges==1 and #starts==1)
    "#).await;
}

#[tokio::test]
async fn animated_contest_buttons_wait_before_dispatch_and_never_replay_a_sent_skip() {
    scenario("animated", r#"
        local start, close = pilot.act.pvp_start, pilot.act.invoke_callback
        local skipped, next_screen = 0, nil
        pilot.act.pvp_start = function(p)
            local sent = start(p)
            battle.isWin, screen = false, 'ContestPreparation'
            return sent
        end
        local state = pilot.state
        pilot.state = function()
            if next_screen and now >= next_screen then screen, next_screen = 'ContestTotalResult', nil end
            return state()
        end
        pilot.act.invoke_callback = function(p)
            assert(p.expectedLayer=='(none)')
            if screen=='ContestPreparation' then
                if now<500 then return {status='blocked',message='blocked: CanvasGroup(ButtonRoot)'} end
                skipped, next_screen = skipped+1, now+500
                return requested
            end
            if now<1500 then return {status='blocked',message='blocked: disabled MainButton'} end
            return close(p)
        end
        pilot.act.click_path = function() error('cannot bypass a blocked button') end
        local result = contest.run({args={maxMatches=1,returnHomeAfter=false}})
        assert(result.ok and result.challenged==1 and result.wins==0 and result.remaining==4)
        assert(#challenges==1 and #starts==1 and skipped==1 and closes==1)
    "#).await;
}

#[tokio::test]
async fn all_skip_overlay_waits_for_its_own_tap_and_never_repeats_a_dispatched_tap() {
    scenario("skip_overlay", r#"
        local overlay = 'ContestMatchResultAllSkipOverlayPresenter'
        local start, state = pilot.act.pvp_start, pilot.state
        local sent, advances = nil, 0
        pilot.act.pvp_start = function(p)
            local result = start(p)
            screen, layer = 'ContestPreparation', overlay
            return result
        end
        pilot.act.click_path = function(p)
            assert(p.expectedLayer==overlay and p.path=='Canvas/FullScreen/BackgroundRoot/BackgroundTap')
            if now<250 then return {status='unavailable',message='not found: '..p.path} end
            if now<750 then return {status='blocked',message='blocked: CampusBlocking(DialogBackBlocking)'} end
            advances, sent = advances+1, now
            return requested
        end
        pilot.state = function()
            if sent and now-sent>=500 and layer==overlay then screen, layer='ContestTotalResult', nil end
            return state()
        end
        local result = contest.run({args={maxMatches=1,returnHomeAfter=false}})
        assert(result.ok and result.challenged==1 and result.remaining==4)
        assert(advances==1 and #starts==1 and closes==1)
        pilot.act.click_path = function()
            advances = advances+1
            return {status='failed',message='tap outcome unknown'}
        end
        sent = nil
        result = contest.run({args={maxMatches=1}})
        handoff(result, 'unverified')
        assert(result.reason:find('tap outcome unknown',1,true))
        assert(advances==2 and #starts==2 and closes==1 and remaining==4 and #jumps==0)
    "#).await;
}

#[tokio::test]
async fn a_delayed_reward_page_shares_the_report_button_but_needs_its_own_verification() {
    scenario("report_pages", r#"
        local state, close = pilot.state, pilot.act.invoke_callback
        local next_at, advances, change_winner = nil, 0, false
        pilot.state = function()
            if next_at and now>=next_at then
                resultLabel, next_at = '終了', nil
                if change_winner then battle.isWin = not battle.isWin end
            end
            return state()
        end
        pilot.act.invoke_callback = function(p)
            assert(p.path==resultPath and p.expectedLayer=='(none)')
            if resultLabel=='次へ' then
                advances, next_at = advances+1, now+1000
                return requested
            end
            return close(p)
        end
        resultLabel='次へ'
        local result = contest.run({args={maxMatches=1,returnHomeAfter=false}})
        assert(result.ok and result.challenged==1 and result.remaining==4)
        assert(advances==1 and closes==1 and #starts==1)
        resultLabel, change_winner = '次へ', true
        handoff(contest.run({args={maxMatches=1}}), 'unverified')
        assert(advances==2 and closes==1 and #starts==2 and remaining==4 and #jumps==0)
    "#).await;
}

#[tokio::test]
async fn permanent_and_uncertain_contest_skip_failures_keep_the_game_open() {
    scenario("skip_blocked", r#"
        local start = pilot.act.pvp_start
        pilot.act.pvp_start = function(p)
            local sent = start(p)
            screen = 'ContestPreparation'
            return sent
        end
        local attempts = 0
        pilot.act.invoke_callback = function()
            attempts = attempts+1
            return {status='blocked',message='blocked: CanvasGroup(ButtonRoot)'}
        end
        local result = contest.run({})
        handoff(result, 'unverified')
        assert(result.reason:find('CanvasGroup(ButtonRoot)',1,true) and result.reason:find('超时',1,true))
        assert(#starts==1 and attempts>1 and closes==0 and #jumps==0)
        screen, attempts = 'pvp', 0
        pilot.act.invoke_callback = function()
            attempts = attempts+1
            return {status='failed',message='callback may have run'}
        end
        result = contest.run({})
        handoff(result, 'unverified')
        assert(result.reason:find('callback may have run',1,true) and attempts==1)
        assert(#starts==2 and closes==0 and #jumps==0)
    "#).await;
}

#[tokio::test]
async fn ambiguous_dispatch_and_receipt_failures_stop_the_real_daily_chain() {
    scenario("handoff", r#"
        local run = require('daily.run_all').run
        local later = 0
        require('daily.club').run = function() later = later+1 end
        local start, close = pilot.act.pvp_start, pilot.act.invoke_callback
        local read = pilot.read.pvp_state
        local cases = {
            {'dispatch lost', function() error('dispatch lost') end},
            {'pending confirmation', function() return {status='pending',message='pending confirmation'} end},
            {'超时', function() screen='PvpRateBattleConfirm'; return requested end},
            {'通信错误', function() errorSheet=true; return requested end},
            {'设置与预览不符', function() battle.masterHash='other'; return requested end},
            {'receipt lost', function()
                pilot.read.pvp_state = function() error('receipt lost') end
                return requested
            end},
            {'close blocked', function()
                pilot.act.invoke_callback = function() return {status='blocked',message='close blocked'} end
                return requested
            end},
            {'debit lost', function()
                pilot.act.invoke_callback = function(p)
                    local sent = close(p)
                    pilot.read.pvp_state = function() error('debit lost') end
                    return sent
                end
                return requested
            end},
        }
        for i, case in ipairs(cases) do
            screen, errorSheet = 'pvp', false
            pilot.read.pvp_state, pilot.act.invoke_callback = read, close
            pilot.act.pvp_start = function(p) start(p); return case[2]() end
            local result = run({args={enabledSteps={'daily.contest','daily.club'}}})
            local step = result['daily.contest']
            assert(result.ok==false and result.requiresHandoff and result.status=='unverified')
            assert(step.ok==false and step.error==result.reason and step.error:find(case[1],1,true), step.error)
            handoff(step.result, 'unverified')
            assert(not result['daily.club'] and later==0 and #jumps==0 and recoveries==0)
            assert(#starts==i and #challenges==i)
        end
    "#).await;
}

#[tokio::test]
async fn a_failed_second_dispatch_keeps_the_first_receipt_and_propagates_cancellation() {
    scenario("interrupted", r#"
        local start = pilot.act.pvp_start
        pilot.act.pvp_start = function(p)
            local sent = start(p)
            if #starts>1 then error('transport interrupted') end
            battle.isWin = true
            return sent
        end
        local stopped = contest.run({args={returnHomeAfter=false}})
        handoff(stopped, 'unverified', 1)
        assert(stopped.wins==1)
        assert(#starts==2 and closes==1 and #jumps==0)
        screen = 'pvp'
        pilot.wait.change = function() error('cancelled') end
        local ok, err = pcall(require('daily.run_all').run, {args={enabledSteps={'daily.contest'}}})
        assert(not ok and tostring(err):find('cancelled',1,true))
        assert(#starts==3 and #jumps==0 and recoveries==0)
    "#).await;
}

#[tokio::test]
async fn lua_exposes_pvp_resolve_pairs_and_offline_contest_optimize_guards() {
    let tmp = std::env::temp_dir().join(format!("pilot_contest_opt_lua_{}", std::process::id()));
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
        Arc::clone(&engine),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
    );

    // Offline eval must expose contest_optimize and refuse calls without snapshot (never touch bridge
    // and never claim the engine task lock before validation).
    let out = runner
        .eval_offline(
            r#"
            assert(type(pilot.solver.contest_optimize) == "function")
            local ok, err = pcall(pilot.solver.contest_optimize, { objective = "season_score" })
            assert(not ok and tostring(err):find("requires snapshot", 1, true), tostring(err))
            local ok2, err2 = pcall(pilot.solver.contest_optimize, {})
            assert(not ok2 and tostring(err2):find("requires snapshot", 1, true), tostring(err2))
            return true
            "#,
            &serde_json::json!({}),
        )
        .await
        .unwrap();
    assert_eq!(out.result, serde_json::json!(true));
    assert!(backend.recorded_calls().await.is_empty());

    // Connected live VM on PvpRateUnitEdit: calling `pilot.solver.contest_optimize({})` must
    // normalize empty Lua table `{}` to JSON `{}` (not `[]`) and proceed to read `pvp_state`.
    engine.connect().await.unwrap();
    let mut snap = engine.state_store().current();
    snap.screen = Some("pvp".into());
    snap.screen_state = Some("PvpRateUnitEdit".into());
    snap.loading = Some(false);
    snap.layers_active = Some(false);
    engine.state_store().update(snap);
    backend
        .set_response("pvp_state", serde_json::json!({"rules": null, "own": null, "rivals": []}))
        .await;

    let live = runner
        .eval_snippet(
            r#"
            assert(type(pilot.read.pvp_resolve_pairs) == "function")
            assert(type(pilot.solver.contest_optimize) == "function")
            local ok, err = pcall(pilot.solver.contest_optimize, {})
            assert(not ok, "expected missing masterHash/rules error on empty mock pvp_state")
            assert(not tostring(err):find("must be a JSON object", 1, true),
              "empty Lua table {} must normalize to object, got: " .. tostring(err))
            return true
            "#,
            false,
        )
        .await
        .unwrap();
    assert_eq!(live.result, serde_json::json!(true));
    assert!(
        backend
            .recorded_calls()
            .await
            .iter()
            .any(|(m, _)| m == "pvp_state"),
        "expected normalized {{}} options to pass validation and call pvp_state"
    );

    drop(runner);
    fs::remove_dir_all(tmp).unwrap();
}
