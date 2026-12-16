use mlua::Lua;

fn run(script: &str) {
    let lua = Lua::new();
    let scripts = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts");
    lua.globals().set("scripts", scripts).unwrap();
    lua.load(
        r#"
        package.path = scripts .. '/?.lua;' .. package.path
        calls, rows, solves = {}, {}, 0
        pilot = {
            read = {}, act = {}, solver = {}, wait = {loading_done = function() end},
            log = function() end, sleep = function() end, warn = error,
            record_deck_decision = function(row) rows[#rows+1] = row end,
        }
        package.loaded.pilot = pilot
        cfg = require('produce.config').resolve()
        local h = require('produce.handlers')
        step, stepType, remaining = 3, 'LessonVocal', {['18']={'AuditionFinal|exam'}}
        pilot.read.produce_state = function(opts)
            local ps = {stepNumber=step, stepType=stepType, produceId='produce-006', inProgress=true}
            if opts and opts.includeDeckContext then
                ps.deckContext = {remaining=remaining, forecast=opts.includeDeckForecast and {producerLevel=60}}
            end
            return ps
        end
        function menu()
            -- Deliberately not in slot order. Rarity favors #1, Mean chooses #2.
            return {active=true, rewardType='ProduceCard', selectStatus='None', selectedIndex=0,
                rerollEnabled=true, rewards={
                    {index=2, resourceType='ProduceCard', cardId='b', cardUpgradeCount=1, cardRarity='R'},
                    {index=1, resourceType='ProduceCard', cardId='a', cardRarity='Ssr'},
                }}
        end
        pilot.read.produce_reward = function() return live end
        answer = {index=2, cardId='b', upgradeCount=1, samples=8, elapsedMs=20,
            scores={{index=1,mean=-20},{index=2,mean=-10}}}
        pilot.solver.choose_card = function(req)
            solves = solves + 1
            assert(req.offer == live and req.state.deckContext.forecast.producerLevel == 60)
            if pause then coroutine.yield('solving') end
            return answer
        end
        pilot.act.produce_reward_action = function(p)
            calls[#calls+1] = p.action .. ':' .. p.index
            if p.action == 'receive' then
                live = {active=false}
                return {message='reward receive requested (slot=' .. p.index .. ')'}
            end
            local nextView = {}
            for k,v in pairs(live) do nextView[k] = v end
            live = nextView
            if p.action == 'select' then
                live.selectStatus, live.selectedIndex = 'Selected', p.index
                live.receiveEnabled, live.receiveReady = not disabled, not delayed
                live.skipVisible = disabled
            elseif p.action == 'skip' then
                live.selectStatus, live.skipChecked, live.receiveEnabled = 'Skip', true, true
            end
            return {}
        end
        function handle(rw)
            live = rw
            return h.handle_reward(rw, cfg, h.read_decision_state(cfg, rw))
        end
    "#,
    )
    .exec()
    .unwrap();
    lua.load(script).exec().unwrap();
}

#[test]
fn mean_dispatches_the_offered_slot_once_with_or_without_recording() {
    run(r#"
        assert(handle(menu()))
        local row = rows[1]
        assert(row.mean.scores[2].mean == -10 and row.bestIndex == 2)
        assert(row.decision.index == 2 and row.decision.resourceId == 'b')
        assert(row.decision.requested and row.decision.action == 'take')
        local receipt = menu()
        receipt.selectStatus, receipt.selectedIndex = 'Selected', 2
        assert(not handle(receipt))
        cfg.recordDeckDecisions = false
        delayed = true
        assert(not handle(menu())) -- identical cards on a fresh roll
        live.receiveReady = true
        assert(handle(live)) -- staged slot, no new solve or select
        assert(not handle(receipt))
        assert(solves == 2 and #rows == 1)
        assert(table.concat(calls, ',') == 'select:2,receive:2,select:2,receive:2')
    "#);
}

#[test]
fn mandatory_card_offer_ignores_a_stale_hidden_skip_toggle() {
    run(r#"
        step, stepType = 13, 'Present'
        local rw = menu()
        rw.skipVisible, rw.skipReady, rw.skipChecked = false, false, true
        rw.receiveEnabled, rw.receiveReady = false, false
        disabled, delayed = false, true
        assert(not handle(rw))
        assert(live.skipChecked and live.selectedIndex == 2)
        live.receiveReady = true
        local receipt = live
        assert(handle(live))
        assert(not handle(receipt))
        assert(rows[1].offer.skipChecked and rows[2].decision.resourceId == 'b')
        assert(solves == 1 and table.concat(calls, ',') == 'select:2,receive:2')
        rw.skipVisible = true
        assert(not handle(rw) and #calls == 2)
        rw.selectStatus, rw.receiveEnabled, rw.receiveReady = 'Skip', true, true
        assert(handle(rw) and calls[3] == 'receive:0')
        assert(not handle(rw) and #calls == 3)
        local nextRoll = menu()
        nextRoll.skipVisible, nextRoll.skipReady, nextRoll.skipChecked = false, false, true
        delayed = false
        assert(handle(nextRoll) and solves == 2 and calls[5] == 'receive:2')
    "#);
}

#[test]
fn a_change_while_mean_is_suspended_never_dispatches() {
    run(r#"
        pause = true
        for _, change in ipairs({
            function() live.rewards[2].cardId = 'other' end,
            function() live.rewards[1].cardUpgradeCount = 0 end,
            function() live.rewards[1].index = 3 end,
            function() live.selectStatus, live.selectedIndex = 'Selected', 2 end,
            function() live.skipChecked = true end,
            function() live.active = false end,
            function() step = step + 1 end,
        }) do
            local co = coroutine.create(function() return handle(menu()) end)
            local ok, result = coroutine.resume(co)
            assert(ok and result == 'solving')
            live = menu()
            change()
            ok, result = coroutine.resume(co)
            assert(ok and result == false)
            assert(#calls == 0 and not rows[#rows].decision.requested)
        end
        local receipt = menu()
        receipt.selectStatus, receipt.selectedIndex = 'Selected', 1
        assert(not handle(receipt) and #calls == 0)
    "#);
}

#[test]
fn bad_recommendations_and_solver_failures_stop_instead_of_selecting_by_rarity() {
    run(r#"
        answer.index = 3
        assert(not pcall(handle, menu()))
        answer.index, answer.cardId = 1, 'b'
        assert(not pcall(handle, menu()))
        pilot.solver.choose_card = function() error('invalid forecast') end
        local ok, reason = pcall(handle, menu())
        assert(not ok and tostring(reason):find('invalid forecast'))
        remaining = nil
        ok, reason = pcall(handle, menu())
        assert(not ok and tostring(reason):find('schedule'))
        assert(#calls == 0)
    "#);
}

#[test]
fn mixed_noncard_reroll_skip_and_post_final_keep_their_existing_policy() {
    run(r#"
        local mixed = menu()
        mixed.rewards[2].resourceType = 'ProduceItem'
        assert(handle(mixed))
        local drink = {active=true, rewardType='ProduceDrink', selectStatus='None',
            rewards={{index=1,resourceType='ProduceDrink',cardId='alias',drinkRarity='Sr'}}}
        assert(handle(drink))
        local weak = menu()
        weak.rewards = {{index=1, resourceType='ProduceCard', cardId='c', cardRarity='N'}}
        assert(handle(weak))
        local checked = menu()
        checked.skipChecked, checked.receiveEnabled, checked.selectStatus = true, true, 'Skip'
        assert(handle(checked))
        stepType = 'AuditionFinal'
        assert(handle(menu()))
        stepType, remaining = 'Event', {}
        assert(handle(menu()))
        assert(solves == 0)
        assert(table.concat(calls, ',') == 'select:1,receive:1,select:1,receive:1,reroll:1,receive:0,select:1,receive:1,select:1,receive:1')
        remaining, disabled = {['18']={'AuditionFinal|exam'}}, true
        assert(handle(menu()))
        local row = rows[#rows]
        assert(row.mean.index == 2 and row.decision.action == 'skip' and row.decision.index == 0)
        assert(calls[#calls-1] == 'skip:0' and calls[#calls] == 'receive:0')
    "#);
}
