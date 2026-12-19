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
                ps.deckContext = {
                    cards = {{number=1, id='starter', upgradeCount=0}},
                    remaining = remaining,
                    forecast = opts.includeDeckForecast and {producerLevel=60},
                }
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
        answer = {action='take', index=2, cardId='b', upgradeCount=1, samples=8, elapsedMs=20,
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
                live.selectStatus, live.skipChecked, live.receiveEnabled, live.receiveReady = 'Skip', true, true, true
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
        answer = {action='skip', index=0, cardId='', upgradeCount=0, samples=8, elapsedMs=10}
        assert(not pcall(handle, menu())) -- skipVisible is falsy
        answer = {action='reroll', index=1, cardId='a', upgradeCount=0, samples=8, elapsedMs=10}
        local noReroll = menu()
        noReroll.rerollEnabled = false
        assert(not pcall(handle, noReroll))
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
fn solver_skip_and_reroll_ev_replace_crude_rarity_reroll_gate() {
    run(r#"
        -- Weak N-rarity card still goes to the solver when useDeckSolver=true.
        local weak = menu()
        weak.skipVisible = true
        weak.rewards = {{index=1, resourceType='ProduceCard', cardId='c', cardRarity='N'}}
        answer = {action='reroll', index=1, cardId='c', upgradeCount=0, samples=24, elapsedMs=40,
            reroll={recommend=true, utility=120, rawMean=15000, advantage=35, pairedSe=10, samples=24}}
        local ok, msg = handle(weak)
        assert(ok and msg:find('rerolled') and solves == 1)
        assert(calls[1] == 'reroll:1')

        -- Solver recommends Skip when skipVisible=true -> toggles skip & receives slot 0.
        local skippable = menu()
        skippable.skipVisible = true
        skippable.skipReady = true
        answer = {action='skip', index=0, cardId='', upgradeCount=0, samples=24, elapsedMs=35,
            skip={utility=500, rawMean=22000}}
        ok, msg = handle(skippable)
        assert(ok and msg:find('skipped') and solves == 2)
        assert(calls[2] == 'skip:0' and calls[3] == 'receive:0')
        assert(rows[#rows].bestIndex == 0 and rows[#rows].decision.action == 'skip')

        -- Delayed solver skip (`selectStatus='Skip'`, `skipChecked=false`, `receiveReady=false`)
        -- stages `_pendingCard` and resumes via `receive:0` without re-solving or re-clicking skip.
        local delayedSkip = menu()
        delayedSkip.skipVisible, delayedSkip.skipReady = true, true
        local prevAct = pilot.act.produce_reward_action
        pilot.act.produce_reward_action = function(p)
            if p.action == 'skip' then
                calls[#calls+1] = 'skip:0'
                local copy = {}
                for k, v in pairs(live) do copy[k] = v end
                copy.selectStatus, copy.skipChecked = 'Skip', false
                copy.receiveEnabled, copy.receiveReady = true, false
                live = copy
                return {}
            end
            return prevAct(p)
        end
        local okDel, msgDel = handle(delayedSkip)
        assert(not okDel and msgDel == 'skip not ready' and solves == 3)
        live.receiveReady = true
        okDel, msgDel = handle(live)
        assert(okDel and msgDel:find('skipped') and solves == 3)
        assert(calls[#calls-1] == 'skip:0' and calls[#calls] == 'receive:0')
        pilot.act.produce_reward_action = prevAct

        -- If offer changes while solver computes skip/reroll, never dispatch.
        pause = true
        local co = coroutine.create(function() return handle(skippable) end)
        local okCo, yielded = coroutine.resume(co)
        assert(okCo and yielded == 'solving')
        live = menu()
        live.skipVisible = false
        okCo, yielded = coroutine.resume(co)
        assert(okCo and yielded == false and #calls == 5)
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
        -- Legacy bestScore < 11 reroll gate still applies when solver is disabled.
        cfg.useDeckSolver = false
        local weak = menu()
        weak.rewards = {{index=1, resourceType='ProduceCard', cardId='c', cardRarity='N'}}
        assert(handle(weak))
        cfg.useDeckSolver = true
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

#[test]
fn unified_solver_drives_upgrade_delete_change_customize_and_shop_with_safe_fallback() {
    run(r#"
        local h = require('produce.handlers')
        local warnings = {}
        pilot.warn = function(m) warnings[#warnings+1] = m end
        local mutCalls = {}
        local mutAnswer
        pilot.solver.choose_deck_mutation = function(req)
            mutCalls[#mutCalls+1] = req.kind
            if type(mutAnswer) == 'function' then return mutAnswer(req) end
            return mutAnswer
        end

        -- 1. Upgrade selector uses solver over rarity fallback, and falls back on solver error.
        local topLayer = 'ProduceUpgradeCardSelectorOverlayPresenter'
        local sel = {active=true, selectorId=11, min=1, max=1, upgradeReady=true, changeReady=true, cards={
            {id='low', upgradeCount=0, restricted=false},
            {id='high', upgradeCount=0, restricted=false},
        }}
        local picked = {}
        pilot.state = function() return {screen='ScheduleEvent', layersActive=true, topLayer=topLayer} end
        pilot.read.exam_state = function() return {active=false, selectOverlay=sel} end
        pilot.read.produce_cards = function()
            return {cards={{produceCardId='low', rarity='R', upgradeCount=0}, {produceCardId='high', rarity='Ssr', upgradeCount=0}}}
        end
        pilot.act.exam_select_cards = function(p)
            picked[#picked+1] = table.concat(p.indices, ',')
            return {message='card select confirmed'}
        end
        local trace = {checkpoint=function() end}
        mutAnswer = {kind='upgrade', action='select', index=0, indices={0}, cardId='low', samples=24, elapsedMs=30}
        assert(h.handle_card_selector(topLayer, sel, cfg, trace))
        assert(mutCalls[1] == 'upgrade' and picked[1] == '0')

        -- Fallback when solver errors -> picks 'high' (index 1) by rarity.
        mutAnswer = function() error('forecast incomplete') end
        assert(h.handle_card_selector(topLayer, sel, cfg, trace))
        assert(picked[2] == '1' and #warnings == 1)

        -- 2. Change & Delete selectors call choose_deck_mutation with 'change' and 'delete'.
        topLayer = 'ProduceChangeCardSelectorOverlayPresenter'
        mutAnswer = {kind='change', action='select', index=1, indices={1}, cardId='high', samples=24, elapsedMs=25}
        assert(h.handle_card_selector(topLayer, sel, cfg, trace))
        assert(mutCalls[3] == 'change' and picked[3] == '1')

        topLayer = 'ProduceCardSelectorOverlayPresenter'
        mutAnswer = {kind='delete', action='select', index=0, indices={0}, cardId='low', samples=24, elapsedMs=25}
        assert(h.handle_card_selector(topLayer, sel, cfg, trace))
        assert(mutCalls[4] == 'delete' and picked[4] == '0')

        -- 3. Customize selects solver recipe index and caches across ticks.
        local custCalls = {}
        pilot.state = function() return {screen='ScheduleCustomize', layersActive=false, topLayer='(none)'} end
        pilot.act.produce_customize_choose = function(p)
            custCalls[#custCalls+1] = p.customizeIndex
            return {message='customize option selected'}
        end
        mutAnswer = {kind='customize', action='customize', customizeIndex=2, cardNumber=7, samples=24, elapsedMs=20}
        local progress = {}
        local cards = {customizePhase='select_option', remainingCustomizeCount=1, selectedCardNumber=7,
            selectedCustomizeCount=0, selectCustomizeIndex=0, selectedCustomizeId='', executeReady=false,
            selectableOptionCount=3, customizeListReady=true}
        assert(h.handle_customize(cards, progress, cfg))
        -- Next tick after option selection (selectCustomizeIndex changed to 2) reuses cached recipe #2 without re-solving!
        cards.selectCustomizeIndex, cards.selectedCustomizeId, cards.executeReady = 2, 'rec2', true
        assert(h.handle_customize(cards, progress, cfg))
        assert(custCalls[1] == 2 and custCalls[2] == 2 and #mutCalls == 5 and mutCalls[5] == 'customize')

        -- 4. Shop uses solver to buy high-EV card and skip weak discounted card.
        local bought = {}
        pilot.wait.event = function() end
        pilot.act.produce_advance = function() return {message='nothing to advance'} end
        pilot.act.produce_shop_exit = function() end
        pilot.state = function() return {layersActive=false, topLayer='(none)'} end
        pilot.act.produce_shop_buy = function(p)
            bought[#bought+1] = p.index
            return {message='produce shop buy clicked'}
        end
        local shop = {shopScreenOpen=true, producePoint=300, items={
            {index=0, resourceType='ProduceCard', resourceId='weak_disc', upgradeCount=0, price=60, discount=true, rarity='R'},
            {index=1, resourceType='ProduceCard', resourceId='strong_card', upgradeCount=0, price=120, discount=false, rarity='Ssr'},
        }}
        local liveShop = shop
        pilot.read.produce_shop = function() return liveShop end
        local ps = h.read_decision_state(cfg)
        mutAnswer = {kind='shop', action='buy', index=1, skip={utility=100},
            rankings={{index=1, utility=180}, {index=0, utility=90}}, samples=24, elapsedMs=30}
        assert(h.handle_shop(shop, cfg, ps))
        assert(bought[1] == 1 and mutCalls[6] == 'shop')

        -- Post-solve freshness check: if PP or item changes while solver yields, never buy.
        liveShop = {shopScreenOpen=true, producePoint=220, items=shop.items}
        local okStale, msgStale = h.handle_shop(shop, cfg, ps)
        assert(not okStale and msgStale:find('shop changed') and #bought == 1)

        -- If offered item price changed in liveShop while PP stayed the same, still_offered blocks buy.
        liveShop = {shopScreenOpen=true, producePoint=300, items={
            {index=0, resourceType='ProduceCard', resourceId='weak_disc', upgradeCount=0, price=60, discount=true, rarity='R'},
            {index=1, resourceType='ProduceCard', resourceId='strong_card', upgradeCount=0, price=150, discount=false, rarity='Ssr'},
        }}
        assert(h.handle_shop(shop, cfg, ps) and #bought == 1)
        liveShop = shop

        -- When solver chooses Skip, shop buys nothing even though slot 0 is discounted.
        mutAnswer = {kind='shop', action='skip', skip={utility=100},
            rankings={{index=1, utility=95}, {index=0, utility=80}}, samples=24, elapsedMs=25}
        assert(h.handle_shop(shop, cfg, ps))
        assert(#bought == 1 and mutCalls[#mutCalls] == 'shop')
    "#);
}

#[test]
fn formation_memory_loadout_helpers_enforce_conflicts_and_call_solver() {
    run(r#"
        local formation = require('produce.formation')
        local ok, err = formation.validate_memory_loadout({
            memoryIds={'m1','m1'}, conflictKeys={'c1','c2'}, memoryCards={}
        })
        assert(not ok and err:find('duplicate memoryId'))

        ok, err = formation.validate_memory_loadout({
            memoryIds={'m1','m2'}, conflictKeys={'dup','dup'}, memoryCards={}
        })
        assert(not ok and err:find('duplicate conflictKey'))

        local pool = {
            {memoryId='m1', conflictKey='k1', statBonus={vocal=30, visual=10}, extraRatingBonus=40,
                produceCard={phase='ProduceStart', id='c1', upgradeCount=1}},
            {memoryId='m2', conflictKey='k1', statBonus={vocal=25, visual=20}, extraRatingBonus=30,
                produceCard={phase='ProduceStart', id='c2', upgradeCount=1}},
            {memoryId='m3', conflictKey='k2', statBonus={dance=20, maxStamina=2}, extraRatingBonus=50,
                produceCard={phase='EndAuditionMid', id='c3', upgradeCount=1}},
            {memoryId='m4', conflictKey='k3', statBonus={visual=40}, extraRatingBonus=60,
                produceCard={phase='EndAuditionMid', id='c4', upgradeCount=0}},
        }
        -- k1 conflicts between m1 and m2 -> exactly 2 valid 3-slot loadouts: {m1,m3,m4} and {m2,m3,m4}
        local loadouts = formation.build_memory_loadouts(pool, {slots=3})
        assert(#loadouts == 2)
        assert(loadouts[1].id == 'm1+m3+m4' and loadouts[1].statBonus.vocal == 30 and loadouts[1].statBonus.visual == 50)
        assert(loadouts[1].extraRatingBonus == 150 and #loadouts[1].memoryCards == 3)
        assert(loadouts[2].id == 'm2+m3+m4')

        local seenReq
        pilot.solver.evaluate_memory_loadouts = function(req)
            seenReq = req
            return {bestIndex=2, bestId=req.loadouts[2].id, rankings={}, rejected={}, samples=24, elapsedMs=50}
        end
        local res = formation.evaluate_memory_loadouts({
            produceId='produce-006', idolCardId='idol', finalExam={}, memories=pool, maxMemories=3,
        })
        assert(seenReq and #seenReq.loadouts == 2)
        assert(res.bestIndex == 2 and res.bestLoadout.id == 'm2+m3+m4')
    "#);
}

#[test]
fn multi_buy_shop_spends_pp_across_cards_upgrade_and_drinks_with_strict_pp_drop_guard() {
    run(r#"
        local h = require('produce.handlers')
        local logs = {}
        pilot.log = function(m) logs[#logs+1] = tostring(m) end
        pilot.wait.event = function() end
        pilot.act.produce_advance = function() return {message='nothing to advance'} end
        pilot.act.produce_shop_exit = function() end
        pilot.read.find = function() return {matches={}} end

        -- Last shop before final (remaining has only AuditionFinal|exam -> effective reservePP = 0!).
        remaining = {['18']={'AuditionFinal|exam'}}
        local curPP = 250
        local items = {
            {index=0, resourceType='ProduceCard', resourceId='card_a', upgradeCount=1, price=80, purchased=false, locked=false, rarity='Ssr'},
            {index=4, resourceType='ProduceDrink', resourceId='drink_ssr', upgradeCount=0, price=150, purchased=false, locked=false, rarity='Ssr', name='SSR Drink'},
            {index=8, resourceType='CardUpgrade', resourceId='', upgradeCount=0, price=100, purchased=false, locked=false, name='スキルカード強化'},
        }
        -- Wait: 80 + 100 = 180 leaves 70 PP; let's make drink 60 PP so all 3 fit (80+100+60=240, leaving 10 PP < 40 reserve!).
        items[2].price = 60
        local function shopSnap()
            local copy = {}
            for i, it in ipairs(items) do
                local c = {}
                for k, v in pairs(it) do c[k] = v end
                copy[i] = c
            end
            return {shopScreenOpen=true, producePoint=curPP, items=copy}
        end

        local topLayer = '(none)'
        local layersActive = false
        local bought, selectorPicked = {}, {}
        pilot.state = function()
            return {screen='ScheduleShop', layersActive=layersActive, topLayer=topLayer}
        end
        pilot.read.produce_shop = shopSnap
        pilot.read.exam_state = function()
            return {active=false, selectOverlay={
                active=true, selectorId=55, min=1, max=1, upgradeReady=true,
                cards={{id='starter', upgradeCount=0, restricted=false}},
            }}
        end
        pilot.act.sheet_confirm = function()
            layersActive, topLayer = false, '(none)'
            return {message='sheet_confirmed'}
        end
        pilot.act.exam_select_cards = function(p)
            selectorPicked[#selectorPicked+1] = p.indices[1]
            layersActive, topLayer = false, '(none)'
            return {message='card select confirmed'}
        end
        pilot.act.produce_shop_buy = function(p)
            bought[#bought+1] = p.index
            for _, it in ipairs(items) do
                if it.index == p.index then
                    it.purchased = true
                    curPP = curPP - it.price
                    if it.resourceType == 'CardUpgrade' then
                        layersActive, topLayer = true, 'ProduceUpgradeCardSelectorOverlayPresenter'
                    else
                        layersActive, topLayer = true, 'ScheduleShopConfirmSheetPresenter'
                    end
                    break
                end
            end
            return {message='produce shop buy clicked'}
        end

        local shopCalls = 0
        pilot.solver.choose_deck_mutation = function(req)
            if req.kind == 'upgrade' then
                return {kind='upgrade', action='select', index=0, indices={0}, cardId='starter', samples=16, elapsedMs=10}
            end
            assert(req.kind == 'shop' and req.includeServices == true and req.reservePP == 0)
            shopCalls = shopCalls + 1
            if shopCalls == 1 then
                return {kind='shop', action='buy', index=0, effectiveReservePP=0, skip={utility=100},
                    rankings={{index=0, utility=180}, {index=8, utility=150}}, samples=24, elapsedMs=20}
            elseif shopCalls == 2 then
                return {kind='shop', action='buy', index=8, effectiveReservePP=0, skip={utility=180},
                    rankings={{index=8, utility=230}}, samples=24, elapsedMs=20}
            else
                return {kind='shop', action='skip', index=nil, effectiveReservePP=0, skip={utility=230},
                    rankings={}, samples=24, elapsedMs=15}
            end
        end

        local ps = h.read_decision_state(cfg)
        local ok, msg = h.handle_shop(shopSnap(), cfg, ps)
        assert(ok and msg:find('buys=3'), msg)
        -- Bought card #0 (80 PP) -> CardUpgrade #8 (100 PP, opening upgrade selector!) -> SSR drink #4 (60 PP, leaving 10 PP < 40 reserve!)
        assert(table.concat(bought, ',') == '0,8,4', table.concat(bought, ','))
        assert(#selectorPicked == 1 and selectorPicked[1] == 0)
        assert(curPP == 10)
        -- Verify cosmetic shop-skip log says `idx=none` (never `userdata`).
        local foundCleanSkipLog = false
        for _, lg in ipairs(logs) do
            assert(not lg:find('userdata', 1, true), 'unexpected userdata in log: ' .. lg)
            if lg:find('action=skip idx=none', 1, true) then foundCleanSkipLog = true end
        end
        assert(foundCleanSkipLog, 'expected clean action=skip idx=none log')

        -- Safety guard: if PP does not decrease after buy #1, multi-buy stops immediately (no double-buy).
        curPP = 200
        items[1].purchased = false
        bought, shopCalls = {}, 0
        pilot.act.produce_shop_buy = function(p)
            bought[#bought+1] = p.index
            layersActive, topLayer = true, 'ScheduleShopConfirmSheetPresenter'
            return {message='produce shop buy clicked'} -- does NOT decrement curPP!
        end
        ok, msg = h.handle_shop(shopSnap(), cfg, ps)
        assert(ok and #bought == 1, 'must stop after 1 buy if PP did not drop')
    "#);
}

#[test]
fn shop_upgrade_and_delete_services_handle_fade_scroll_confirm_and_abort_safely() {
    run(r#"
        local h = require('produce.handlers')
        local nowMs = 0
        local warnings = {}
        pilot.warn = function(m) warnings[#warnings+1] = tostring(m) end
        pilot.time = { monotonic_ms = function() nowMs = nowMs + 100; return nowMs end }
        pilot.read.produce_cards = function() return {cards={}} end
        pilot.wait.event = function() end
        pilot.act.produce_advance = function() return {message='nothing to advance'} end
        pilot.act.produce_shop_exit = function() end

        remaining = {['18']={'AuditionFinal|exam'}}
        local curPP = 220
        local items = {
            {index=8, resourceType='CardUpgrade', resourceId='', upgradeCount=0, price=100, purchased=false, locked=false, name='スキルカード強化'},
            {index=9, resourceType='CardDelete', resourceId='', upgradeCount=0, price=100, purchased=false, locked=false, name='スキルカード削除'},
        }
        local function shopSnap()
            local copy = {}
            for i, it in ipairs(items) do
                local c = {}
                for k, v in pairs(it) do c[k] = v end
                copy[i] = c
            end
            return {shopScreenOpen=true, producePoint=curPP, items=copy}
        end

        local phase = 'shop'
        local topLayer, layersActive, sheetReady = '(none)', false, true
        local selFadeTicks, sheetFadeTicks, lingerTicks = 0, 0, 0
        local scrolledUpgrade, stagedUpgrade, scrolledDelete = false, false, false
        local diffVisible = false
        local activeService = nil
        local bought, confirms, selectorCalls, diffDismissed = {}, 0, 0, 0

        pilot.state = function()
            if phase == 'confirm' then
                sheetFadeTicks = sheetFadeTicks + 1
                sheetReady = sheetFadeTicks >= 2
            elseif phase == 'linger_then_confirm' then
                lingerTicks = lingerTicks + 1
                if lingerTicks >= 2 then
                    phase = 'confirm'
                    topLayer, layersActive, sheetReady = 'ScheduleShopConfirmSheetPresenter', true, false
                    sheetFadeTicks = 0
                end
            end
            return {screen='ScheduleShop', layersActive=layersActive, topLayer=topLayer, sheetReady=sheetReady}
        end
        pilot.read.produce_shop = shopSnap
        pilot.read.find = function(req)
            if diffVisible and req.pattern == 'ScreenButton' then
                return {matches={{active=true, path='ProduceCardDifferenceView(Clone)/ScreenButton'}}}
            end
            return {matches={}}
        end
        pilot.act.click_path = function(p)
            assert(p.path == 'ProduceCardDifferenceView(Clone)/ScreenButton')
            diffVisible = false
            diffDismissed = diffDismissed + 1
            return {message='clicked'}
        end
        pilot.read.exam_state = function()
            if phase ~= 'selector' then
                return {active=false, selectOverlay={active=false, cards={}}}
            end
            selFadeTicks = selFadeTicks + 1
            if selFadeTicks == 1 then
                -- First tick simulates fade-in animation before overlay canvas is ready.
                return {active=false, selectOverlay={active=false, cards={}}}
            end
            if activeService == 'CardUpgrade' then
                return {active=false, selectOverlay={
                    active=true, selectorId=101, min=1, max=1,
                    upgradeReady=stagedUpgrade,
                    cards={
                        {id='c0', upgradeCount=1, restricted=true, selected=false},
                        {id='c1', upgradeCount=0, restricted=false, selected=stagedUpgrade},
                    },
                }}
            end
            return {active=false, selectOverlay={
                active=true, selectorId=102, min=1, max=1, description='削除するスキルカードを選択してください',
                cards={
                    {id='c0', upgradeCount=0, restricted=false, selected=false},
                    {id='c1', upgradeCount=1, restricted=false, selected=false},
                },
            }}
        end
        pilot.act.exam_select_cards = function(p)
            if activeService == 'CardUpgrade' then
                assert(p.selectorId == 101 and p.indices[1] == 1)
                if not scrolledUpgrade then
                    scrolledUpgrade = true
                    return {message='card select NOT confirmed: scrolling to card 1'}
                end
                if not p.confirmSelection then
                    stagedUpgrade = true
                    return {message='card select staged: waiting for preview'}
                end
                selectorCalls = selectorCalls + 1
                phase = 'linger_then_confirm'
                lingerTicks = 0
                return {message='card select confirmed via preview button'}
            else
                assert(p.selectorId == 102 and p.indices[1] == 0)
                if not scrolledDelete then
                    scrolledDelete = true
                    return {message='card select NOT confirmed: scrolling to card 0'}
                end
                selectorCalls = selectorCalls + 1
                phase = 'confirm'
                topLayer, layersActive, sheetReady = 'ScheduleShopConfirmSheetPresenter', true, false
                sheetFadeTicks = 0
                return {message='card select confirmed via button (selected=1)'}
            end
        end
        pilot.act.sheet_confirm = function(p)
            assert(p.expectedLayer == 'ScheduleShopConfirmSheetPresenter' and sheetReady)
            confirms = confirms + 1
            for _, it in ipairs(items) do
                if it.resourceType == activeService then
                    it.purchased = true
                    curPP = curPP - it.price
                end
            end
            if activeService == 'CardUpgrade' then diffVisible = true end
            phase = 'shop'
            topLayer, layersActive = '(none)', false
            return {status='requested', message='sheet_confirmed: ButtonBase.onClickedCallback on ExecuteButton'}
        end
        pilot.act.produce_shop_buy = function(p)
            bought[#bought+1] = p.index
            for _, it in ipairs(items) do
                if it.index == p.index then
                    activeService = it.resourceType
                    phase = 'selector'
                    selFadeTicks = 0
                    layersActive = true
                    topLayer = (it.resourceType == 'CardUpgrade')
                        and 'ProduceUpgradeCardSelectorOverlayPresenter'
                        or 'ProduceCardSelectorOverlayPresenter'
                    return {message='produce shop buy clicked (service=' .. it.resourceType .. ', index=' .. p.index .. ')'}
                end
            end
            error('unexpected index')
        end

        local shopCalls = 0
        pilot.solver.choose_deck_mutation = function(req)
            if req.kind == 'upgrade' then
                return {kind='upgrade', action='select', index=1, indices={1}, cardId='c1', samples=16, elapsedMs=5}
            elseif req.kind == 'delete' then
                return {kind='delete', action='select', index=0, indices={0}, cardId='c0', samples=16, elapsedMs=5}
            end
            shopCalls = shopCalls + 1
            if shopCalls == 1 then
                return {kind='shop', action='buy', index=8, effectiveReservePP=0, skip={utility=100},
                    rankings={{index=8, utility=200}, {index=9, utility=180}}, samples=24, elapsedMs=10}
            elseif shopCalls == 2 then
                return {kind='shop', action='buy', index=9, effectiveReservePP=0, skip={utility=200},
                    rankings={{index=9, utility=240}}, samples=24, elapsedMs=10}
            else
                return {kind='shop', action='skip', index=nil, effectiveReservePP=0, skip={utility=240},
                    rankings={}, samples=24, elapsedMs=10}
            end
        end

        local ps = h.read_decision_state(cfg)
        local ok, msg = h.handle_shop(shopSnap(), cfg, ps)
        assert(ok and msg:find('buys=2'), msg)
        assert(table.concat(bought, ',') == '8,9', table.concat(bought, ','))
        assert(scrolledUpgrade and stagedUpgrade and scrolledDelete)
        assert(selectorCalls == 2, 'selector must run exactly once per service, got ' .. selectorCalls)
        assert(confirms == 2, 'ShopConfirm must be confirmed after each selector, got ' .. confirms)
        assert(diffDismissed == 1, 'CardUpgrade difference view must be dismissed')
        assert(curPP == 20, 'expected 20 PP left, got ' .. curPP)

        -- Abort safety: if service selector has no selectable cards, handle_shop aborts cleanly with 0 buys
        -- and MUST NOT call produce_shop_exit while the selector overlay remains active.
        curPP = 200
        items[1].purchased = false
        items[2].purchased = false
        bought, confirms, shopCalls = {}, 0, 0
        local exitCalls = 0
        pilot.act.produce_shop_exit = function() exitCalls = exitCalls + 1 end
        pilot.read.exam_state = function()
            return {active=false, selectOverlay={
                active=true, selectorId=201, min=1, max=1, upgradeReady=false,
                cards={{id='c0', upgradeCount=1, restricted=true, selected=false}},
            }}
        end
        pilot.solver.choose_deck_mutation = function(req)
            if req.kind == 'upgrade' then error('no upgradeable cards') end
            shopCalls = shopCalls + 1
            return {kind='shop', action='buy', index=8, effectiveReservePP=0, skip={utility=100},
                rankings={{index=8, utility=200}, {index=9, utility=180}}, samples=24, elapsedMs=10}
        end
        ok, msg = h.handle_shop(shopSnap(), cfg, ps)
        assert(not ok and tostring(msg):find('shop overlay active before exit', 1, true),
            'failed selector leaving overlay open must not exit background shop: ' .. tostring(msg))
        assert(#bought == 1 and confirms == 0 and exitCalls == 0 and curPP == 200)
    "#);
}
