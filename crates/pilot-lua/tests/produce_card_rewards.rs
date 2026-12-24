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

#[test]
fn pre_final_interval_shop_pp_refresh_buys_after_refresh_and_guards_stale_or_failed_refresh() {
    run(r#"
        local h = require('produce.handlers')
        local warnings = {}
        pilot.warn = function(m) warnings[#warnings+1] = tostring(m) end
        pilot.wait.event = function() end
        pilot.act.produce_advance = function() return {message='nothing to advance'} end
        pilot.read.find = function() return {matches={}} end

        -- H.I.F Main pre-final Interval shop: remaining has only AuditionFinal|exam -> future_spend_days == 0!
        step, stepType = 8, 'Interval'
        remaining = {['9']={'AuditionFinal|exam'}}
        local origPs = pilot.read.produce_state
        pilot.read.produce_state = function(opts)
            local ps = origPs(opts)
            ps.produceId = 'produce-008'
            return ps
        end

        local curPP = 190
        local refreshPrice = 50
        local shelfVersion = 1
        local itemsByVersion = {
            [1] = {
                {index=0, resourceType='ProduceCard', resourceId='weak_card', upgradeCount=0, price=80, purchased=false, locked=false, canBuy=true, isExclude=false, rarity='R'},
                {index=1, resourceType='ProduceCard', resourceId='excluded_card', upgradeCount=0, price=40, purchased=false, locked=false, canBuy=false, isExclude=true, rarity='Ssr'},
            },
            [2] = {
                {index=0, resourceType='ProduceCard', resourceId='ace_card', upgradeCount=1, price=90, purchased=false, locked=false, canBuy=true, isExclude=false, rarity='Ssr', name='Ace Card'},
                {index=1, resourceType='ProduceDrink', resourceId='weak_drink', upgradeCount=0, price=120, purchased=false, locked=false, canBuy=true, isExclude=false, rarity='R'},
            },
        }
        local function shopSnap()
            local copy = {}
            for i, it in ipairs(itemsByVersion[shelfVersion]) do
                local c = {}
                for k, v in pairs(it) do c[k] = v end
                copy[i] = c
            end
            return {
                shopScreenOpen = true,
                shopKind = 'interval',
                producePoint = curPP,
                refreshAvailable = true,
                refreshEnabled = true,
                refreshReady = true,
                refreshUsesProducePoint = true,
                refreshPrice = refreshPrice,
                refreshRemainCount = -1,
                items = copy,
            }
        end

        local topLayer, layersActive = '(none)', false
        local bought, refreshes, confirms, exitConfirms = {}, {}, {}, 0
        local mode = 'normal'
        pilot.state = function()
            return {screen='ScheduleInterval', layersActive=layersActive, topLayer=topLayer, sheetReady=true}
        end
        pilot.read.produce_shop = shopSnap
        pilot.act.produce_shop_refresh = function(p)
            refreshes[#refreshes+1] = p
            assert(p.expectedPrice == refreshPrice and p.expectedPP == curPP and p.expectedShopKind == 'interval')
            if mode == 'blocked' then
                return {status='blocked', message='REROLL_DISABLED'}
            end
            layersActive, topLayer = true, 'ScheduleIntervalRerollConfirmSheetPresenter'
            return {status='requested', message='interval shop reroll clicked'}
        end
        pilot.act.produce_shop_buy = function(p)
            bought[#bought+1] = p.index
            for _, it in ipairs(itemsByVersion[shelfVersion]) do
                if it.index == p.index then
                    it.purchased = true
                    curPP = curPP - it.price
                    layersActive, topLayer = true, 'ScheduleShopConfirmSheetPresenter'
                    return {message='produce shop buy clicked'}
                end
            end
            error('unexpected buy index')
        end
        pilot.act.produce_shop_exit = function()
            layersActive, topLayer = true, 'ProduceShopEndWarningSheetPresenter'
            return {status='requested'}
        end
        pilot.act.sheet_confirm = function(p)
            if p.expectedLayer == 'ScheduleIntervalRerollConfirmSheetPresenter' then
                assert(p.expectedPrice == refreshPrice and p.expectedPP == curPP)
                confirms[#confirms+1] = p
                if mode ~= 'stale_pp' then
                    curPP = curPP - refreshPrice
                    if shelfVersion == 1 then shelfVersion = 2 end
                end
                layersActive, topLayer = false, '(none)'
                return {status='requested', message='sheet_confirmed'}
            elseif p.expectedLayer == 'ProduceShopEndWarningSheetPresenter' then
                exitConfirms = exitConfirms + 1
                layersActive, topLayer = false, '(none)'
                return {status='requested', message='sheet_confirmed'}
            else
                layersActive, topLayer = false, '(none)'
                return {status='requested', message='sheet_confirmed'}
            end
        end

        pilot.solver.choose_deck_mutation = function(req)
            assert(req.kind == 'shop')
            if shelfVersion == 1 then
                -- Skip weak shelf -> recommend PP refresh if affordable and within cap!
                local canRef = req.shop.producePoint - refreshPrice >= 80
                    and (req.refreshCount or 0) < (req.maxShopRefreshes or 4)
                    and remaining['8'] == nil
                return {
                    kind='shop', action='skip', index=nil, effectiveReservePP=0, futureSpendDays=0,
                    skip={utility=100}, rankings={},
                    shopRefresh={recommend=canRef, reason=canRef and 'pre_final_leftover_pp' or 'conserve_pp', refreshPrice=refreshPrice},
                    samples=16, elapsedMs=15,
                }
            else
                if not itemsByVersion[2][1].purchased and req.shop.producePoint >= 90 then
                    return {
                        kind='shop', action='buy', index=0, effectiveReservePP=0, futureSpendDays=0,
                        skip={utility=100}, rankings={{index=0, utility=220}},
                        shopRefresh={recommend=false, reason='buy_current_shelf_first'},
                        samples=16, elapsedMs=15,
                    }
                end
                return {
                    kind='shop', action='skip', index=nil, effectiveReservePP=0, futureSpendDays=0,
                    skip={utility=220}, rankings={},
                    shopRefresh={recommend=false, reason='insufficient_pp_after_refresh'},
                    samples=16, elapsedMs=15,
                }
            end
        end

        -- 1. Normal pre-final flow: skip weak shelf -> PP refresh (190->140) -> buy ace_card (140->50) -> stop (50 too low to refresh+buy) -> exit confirm!
        local ps = h.read_decision_state(cfg)
        local ok, msg = h.handle_shop(shopSnap(), cfg, ps)
        assert(ok and msg:find('buys=1') and msg:find('refreshes=1'), msg)
        assert(#refreshes == 1 and #confirms == 1 and #bought == 1 and bought[1] == 0)
        assert(curPP == 50 and exitConfirms == 1)
        assert(rows[#rows].refreshes and #rows[#rows].refreshes == 1 and rows[#rows].refreshes[1].ppDropped == true)

        -- 2. Stale PP safety guard: if PP does NOT strictly drop after refresh confirm, stop immediately (0 retries / 0 infinite loop).
        mode, curPP, shelfVersion = 'stale_pp', 190, 1
        bought, refreshes, confirms = {}, {}, {}
        ok, msg = h.handle_shop(shopSnap(), cfg, ps)
        assert(ok and msg:find('refreshes=0'), msg)
        assert(#refreshes == 1 and #confirms == 1 and #bought == 0 and curPP == 190)

        -- 3. Blocked refresh safety guard: never confirm or retry when produce_shop_refresh returns blocked.
        mode, curPP, shelfVersion = 'blocked', 190, 1
        bought, refreshes, confirms = {}, {}, {}
        ok, msg = h.handle_shop(shopSnap(), cfg, ps)
        assert(ok and msg:find('refreshes=0'), msg)
        assert(#refreshes == 1 and #confirms == 0 and #bought == 0)

        -- 4. Hard safety cap (maxShopRefreshes = 2): stops cleanly after 2 refreshes even with 500 PP.
        mode, curPP, shelfVersion = 'normal', 500, 1
        itemsByVersion[2][1].purchased = true -- nothing to buy on shelf 2 either
        bought, refreshes, confirms = {}, {}, {}
        local capCfg = require('produce.config').resolve({maxShopRefreshes=2}, nil, {})
        pilot.solver.choose_deck_mutation = function(req)
            local rec = (req.refreshCount or 0) < (req.maxShopRefreshes or 2)
            return {
                kind='shop', action='skip', index=nil, effectiveReservePP=0, futureSpendDays=0,
                skip={utility=100}, rankings={},
                shopRefresh={recommend=rec, reason='pre_final_leftover_pp', refreshPrice=refreshPrice},
                samples=16, elapsedMs=10,
            }
        end
        ok, msg = h.handle_shop(shopSnap(), capCfg, ps)
        assert(ok and msg:find('refreshes=2'), msg)
        assert(#refreshes == 2 and curPP == 400)

        -- 5. Earlier shop (future_spend_days > 0): conserves PP and does NOT refresh.
        step = 6
        remaining = {['7']={'AuditionMid1|exam'}, ['8']={'Interval|interval'}, ['9']={'AuditionFinal|exam'}}
        curPP, shelfVersion = 180, 1
        bought, refreshes, confirms = {}, {}, {}
        pilot.solver.choose_deck_mutation = function()
            return {
                kind='shop', action='skip', index=nil, effectiveReservePP=40, futureSpendDays=1,
                skip={utility=100}, rankings={},
                shopRefresh={recommend=false, reason='conserve_pp_for_future_shops'},
                samples=16, elapsedMs=10,
            }
        end
        ps = h.read_decision_state(cfg)
        ok, msg = h.handle_shop(shopSnap(), cfg, ps)
        assert(ok and msg:find('refreshes=0'), msg)
        assert(#refreshes == 0 and curPP == 180)

        -- 6. Regression: unlimited items (remainCount = -1), equal-utility rawMean tie-break,
        --    and stale pre-solve refresh_disabled recovering once post-solve shop is ready.
        step = 8
        remaining = {['9']={'AuditionFinal|exam'}}
        mode, curPP, shelfVersion = 'normal', 200, 1
        refreshPrice = 10
        itemsByVersion = {
            [1] = {
                {index=0, position=1, resourceType='ProduceCard', resourceId='tie_card', upgradeCount=1,
                 rarity='Sr', name='情熱ターン+', price=50, remainCount=-1, purchased=false, locked=false, canBuy=true},
            },
            [2] = {
                {index=0, position=1, resourceType='ProduceCard', resourceId='post_refresh_card', upgradeCount=1,
                 rarity='Sr', name='祝福+', price=50, remainCount=-1, purchased=false, locked=false, canBuy=true},
            },
        }
        bought, refreshes, confirms = {}, {}, {}
        local solveCalls = 0
        pilot.solver.choose_deck_mutation = function()
            solveCalls = solveCalls + 1
            if solveCalls == 1 then
                -- Equal utility (-2000 == -2000) with higher rawMean -> buy idx=0 (remainCount=-1 must be buyable!)
                return {
                    kind='shop', action='buy', index=0, effectiveReservePP=0, futureSpendDays=0,
                    skip={utility=-2000, rawMean=40500},
                    rankings={{index=0, utility=-2000, rawMean=44700, price=50}},
                    shopRefresh={recommend=false, reason='buy_current_shelf_first'},
                    samples=16, elapsedMs=10,
                }
            elseif solveCalls == 2 then
                -- Stale pre-solve refresh_disabled while live shop IS refreshReady=true -> must still refresh on pre-final!
                return {
                    kind='shop', action='skip', index=nil, effectiveReservePP=0, futureSpendDays=0,
                    skip={utility=-2000, rawMean=44700}, rankings={},
                    shopRefresh={recommend=false, reason='refresh_disabled'},
                    samples=16, elapsedMs=10,
                }
            else
                return {
                    kind='shop', action='skip', index=nil, effectiveReservePP=0, futureSpendDays=0,
                    skip={utility=-2000, rawMean=44700}, rankings={},
                    shopRefresh={recommend=false, reason='insufficient_pp_after_refresh'},
                    samples=16, elapsedMs=10,
                }
            end
        end
        ps = h.read_decision_state(cfg)
        ok, msg = h.handle_shop(shopSnap(), cfg, ps)
        assert(ok and msg:find('buys=1') and msg:find('refreshes=1'), msg)
        assert(#bought == 1 and bought[1] == 0 and #refreshes == 1 and curPP == 140)
    "#);
}

#[test]
fn interval_free_customize_stamina_unified_drinks_disabled_replan_and_select_card_solver() {
    run(r#"
        local h = require('produce.handlers')
        pilot.warn = function() end
        pilot.wait.event = function() end

        -- 1. ScheduleCustomize `select_card` solver picks targetCardNumber (not index 0!)
        local custCalls = {}
        local mutRequests = {}
        pilot.state = function()
            return { screen = 'ScheduleCustomize', layersActive = false, topLayer = '(none)' }
        end
        pilot.solver.choose_deck_mutation = function(req)
            mutRequests[#mutRequests + 1] = req
            if req.kind == 'customize' and req.cardNumbers then
                return { kind = 'customize', action = 'customize', cardNumber = 22, customizeIndex = 1,
                    cardId = 'ssr_card', samples = 16, elapsedMs = 20 }
            end
            return { kind = 'customize', action = 'customize', cardNumber = 22, customizeIndex = 1,
                samples = 16, elapsedMs = 15 }
        end
        pilot.act.produce_customize_choose = function(p)
            custCalls[#custCalls + 1] = p
            return { message = 'customize card selected (index=2, card=22): ok' }
        end
        local progress = {}
        local cardsSnap = {
            customizeScreenOpen = true,
            overlayOpen = false,
            customizePhase = 'select_card',
            remainingCustomizeCount = 2,
            selectedCardNumber = 0,
            selectedCustomizeCount = 0,
            customizeListReady = true,
            affordableCardCount = 2,
            eligibleCardNumbers = { 11, 22 },
            cards = {
                { number = 11, produceCardId = 'r_card', canCustomize = true },
                { number = 22, produceCardId = 'ssr_card', canCustomize = true },
            },
        }
        assert(h.handle_customize(cardsSnap, progress, cfg))
        assert(#custCalls == 1 and custCalls[1].targetCardNumber == 22,
            'expected targetCardNumber=22, got ' .. tostring(custCalls[1] and custCalls[1].targetCardNumber))
        assert(#mutRequests == 1 and mutRequests[1].kind == 'customize' and #mutRequests[1].cardNumbers == 2)

        -- 2. ScheduleInterval: 0-PP #9 CardCustomize (remainCount 2 -> 1 -> 0),
        --    #10 Stamina (10 PP, ProduceStaminaRecoverSheetPresenter with count=1, expectedPrice=10, expectedPP),
        --    unified solver drink buy (drinksEvaluated=true), and SHOP_BUY_DISABLED replan -> refresh!
        step = 8
        remaining = { ['9'] = { 'AuditionFinal|exam' } }
        local curPP = 160
        local curHP, maxHP = 15, 36
        local custRemain = 2
        local overlayOpen = false
        local overlayPhase = 'select_card'
        local overlaySelected = 0
        local staminaSheetOpen = false
        local shopConfirmOpen = false
        local shelfVer = 1
        local shopBuys, staminaConfirms, refreshCalls, overlayCalls = {}, {}, {}, {}

        pilot.read.produce_state = function(opts)
            local ps = {
                stepNumber = step, stepType = 'Interval', produceId = 'produce-008',
                inProgress = true, stamina = curHP, maxStamina = maxHP, producePoint = curPP,
                drinks = {}, drinkLimit = 3, isDrinkMax = false,
            }
            if opts and opts.includeDeckContext then
                ps.deckContext = {
                    cards = {
                        { number = 11, id = 'r_card', upgradeCount = 0 },
                        { number = 22, id = 'ssr_card', upgradeCount = 1 },
                    },
                    remaining = remaining,
                    forecast = opts.includeDeckForecast and { producerLevel = 60 },
                }
            end
            return ps
        end

        local function intervalShop()
            if shelfVer == 1 then
                return {
                    shopScreenOpen = true, shopKind = 'interval', producePoint = curPP,
                    refreshEnabled = true, refreshReady = true, refreshUsesProducePoint = true,
                    refreshPrice = 50, refreshRemainCount = -1,
                    items = {
                        { index = 0, position = 1, resourceType = 'ProduceCard', resourceId = 'blocked_card',
                          price = 70, canBuy = true, purchased = false, locked = false, remainCount = 1 },
                        { index = 4, position = 5, resourceType = 'ProduceDrink', resourceId = 'd_good',
                          rarity = 'Sr', price = 60, canBuy = true, purchased = false, locked = false, remainCount = 1 },
                        { index = 9, position = 10, resourceType = 'CardCustomize', resourceId = '',
                          slotCategory = 'card_customize', price = 0, remainCount = custRemain,
                          canBuy = custRemain > 0, purchased = custRemain == 0, locked = false },
                        { index = 10, position = 11, resourceType = 'Stamina', resourceId = '',
                          slotCategory = 'recover_stamina', price = 10, staminaRecoverValue = 12,
                          remainCount = -1, canBuy = curHP < maxHP, purchased = false, locked = false },
                    },
                }
            else
                return {
                    shopScreenOpen = true, shopKind = 'interval', producePoint = curPP,
                    refreshEnabled = true, refreshReady = true, refreshUsesProducePoint = true,
                    refreshPrice = 50, refreshRemainCount = -1,
                    items = {
                        { index = 4, position = 5, resourceType = 'ProduceDrink', resourceId = 'd_after_ref',
                          rarity = 'Sr', price = 60, canBuy = true, purchased = false, locked = false, remainCount = 1 },
                    },
                }
            end
        end

        pilot.read.produce_shop = intervalShop
        pilot.read.produce_cards = function()
            return {
                customizeScreenOpen = overlayOpen,
                overlayOpen = overlayOpen,
                customizePhase = overlayPhase,
                remainingCustomizeCount = custRemain,
                selectedCardNumber = overlaySelected,
                selectedCustomizeCount = 0,
                customizeListReady = true,
                affordableCardCount = custRemain > 0 and 2 or 0,
                selectableOptionCount = 1,
                executeReady = overlayPhase == 'select_option',
                eligibleCardNumbers = { 11, 22 },
                cards = {
                    { number = 11, produceCardId = 'r_card', canCustomize = true },
                    { number = 22, produceCardId = 'ssr_card', canCustomize = true },
                },
            }
        end
        pilot.state = function()
            if staminaSheetOpen then
                return { screen = 'ScheduleInterval', layersActive = true, topLayer = 'ProduceStaminaRecoverSheetPresenter', sheetReady = true }
            end
            if shopConfirmOpen then
                return { screen = 'ScheduleInterval', layersActive = true, topLayer = 'ShopConfirm', sheetReady = true }
            end
            if overlayOpen then
                return { screen = 'ScheduleInterval', layersActive = true, topLayer = 'ProduceCustomizeCardSelectorOverlayPresenter', sheetReady = true }
            end
            return { screen = 'ScheduleInterval', layersActive = false, topLayer = '(none)' }
        end
        pilot.act.produce_advance = function() return { message = 'nothing to advance' } end
        pilot.act.produce_shop_exit = function() return { message = 'exited' } end
        pilot.act.produce_customize_choose = function(p)
            overlayCalls[#overlayCalls + 1] = p
            if p.phase == 'select_card' then
                overlaySelected = p.targetCardNumber or 22
                overlayPhase = 'select_option'
                return { message = 'customize proceed clicked (card=' .. tostring(overlaySelected) .. '): ok' }
            else
                custRemain = custRemain - 1
                overlayOpen = false
                overlayPhase = 'select_card'
                overlaySelected = 0
                return { message = 'customize execute clicked (card=22, idx=0): ok' }
            end
        end
        pilot.act.produce_shop_buy = function(p)
            shopBuys[#shopBuys + 1] = p.index
            if p.index == 9 then
                overlayOpen = true
                overlayPhase = 'select_card'
                overlaySelected = 0
                return { message = 'produce shop buy clicked (interval, service=CardCustomize, slot=card_customize)' }
            elseif p.index == 10 then
                staminaSheetOpen = true
                return { message = 'produce shop buy clicked (interval, service=Stamina, slot=recover_stamina)' }
            elseif p.index == 0 then
                return { message = 'SHOP_BUY_DISABLED: excluded index=0' }
            elseif p.index == 4 then
                shopConfirmOpen = true
                return { message = 'produce shop buy clicked (interval, slot=buy_drink)' }
            end
            return { message = 'SHOP_SLOT_EMPTY' }
        end
        pilot.act.sheet_confirm = function(p)
            if p.expectedLayer == 'ProduceStaminaRecoverSheetPresenter' then
                assert(p.count == 2 and p.expectedPrice == 10 and p.expectedPP == curPP and p.expectedTotalCost == 20,
                    'stamina confirm must batch count=2, expectedPrice=10, expectedPP, expectedTotalCost=20, got count=' .. tostring(p.count))
                staminaConfirms[#staminaConfirms + 1] = p
                staminaSheetOpen = false
                curPP = curPP - 10 * p.count
                curHP = math.min(maxHP, curHP + 12 * p.count)
                return { status = 'requested', message = 'sheet_confirmed' }
            elseif p.expectedLayer == 'ShopConfirm' then
                shopConfirmOpen = false
                curPP = curPP - 60
                return { status = 'requested', message = 'sheet_confirmed' }
            end
            return { status = 'requested', message = 'sheet_confirmed' }
        end
        pilot.act.produce_shop_refresh = function(p)
            refreshCalls[#refreshCalls + 1] = p
            curPP = curPP - p.expectedPrice
            shelfVer = shelfVer + 1
            return { status = 'requested', message = 'refreshed' }
        end

        pilot.solver.choose_deck_mutation = function(req)
            if req.kind == 'customize' then
                return { kind = 'customize', action = 'customize', cardNumber = 22, customizeIndex = 0,
                    samples = 12, elapsedMs = 10 }
            end
            -- Shop solver: drinksEvaluated=true!
            if shelfVer == 1 then
                local slot0 = req.shop.items[1]
                if custRemain > 0 then
                    -- Once HP is safe (>= 78%), solver ranks #9 CardCustomize highest when worthwhile!
                    return {
                        kind = 'shop', action = 'buy', index = 9, drinksEvaluated = true,
                        effectiveReservePP = 0, futureSpendDays = 0,
                        skip = { utility = 100 },
                        rankings = {
                            { index = 9, utility = 220, resourceType = 'CardCustomize', price = 40 },
                            { index = 0, utility = 200, resourceType = 'ProduceCard', price = 70 },
                            { index = 4, utility = 90, resourceType = 'ProduceDrink', price = 60 },
                        },
                        shopRefresh = { recommend = false, reason = 'buy_current_shelf_first' },
                        samples = 12, elapsedMs = 10,
                    }
                elseif slot0 and slot0.canBuy ~= false then
                    -- Next recommends slot 0 (which will return SHOP_BUY_DISABLED!) and skips slot 4 drink.
                    return {
                        kind = 'shop', action = 'buy', index = 0, drinksEvaluated = true,
                        effectiveReservePP = 0, futureSpendDays = 0,
                        skip = { utility = 100 },
                        rankings = {
                            { index = 0, utility = 200, resourceType = 'ProduceCard', price = 70 },
                            { index = 4, utility = 90, resourceType = 'ProduceDrink', price = 60 },
                        },
                        shopRefresh = { recommend = false, reason = 'buy_current_shelf_first' },
                        samples = 12, elapsedMs = 10,
                    }
                else
                    -- After slot 0 was marked disabled, solver skips shelf 1 and recommends refresh!
                    return {
                        kind = 'shop', action = 'skip', index = nil, drinksEvaluated = true,
                        effectiveReservePP = 0, futureSpendDays = 0,
                        skip = { utility = 100 },
                        rankings = { { index = 4, utility = 90, resourceType = 'ProduceDrink', price = 60 } },
                        shopRefresh = { recommend = true, reason = 'pre_final_leftover_pp' },
                        samples = 12, elapsedMs = 10,
                    }
                end
            else
                -- After refresh: solver buys drink #4 (60 PP) on unified utility scale!
                if curPP >= 60 then
                    return {
                        kind = 'shop', action = 'buy', index = 4, drinksEvaluated = true,
                        effectiveReservePP = 0, futureSpendDays = 0,
                        skip = { utility = 100 },
                        rankings = { { index = 4, utility = 250, resourceType = 'ProduceDrink', price = 60 } },
                        shopRefresh = { recommend = false, reason = 'buy_current_shelf_first' },
                        samples = 12, elapsedMs = 10,
                    }
                end
                return {
                    kind = 'shop', action = 'skip', index = nil, drinksEvaluated = true,
                    effectiveReservePP = 0, futureSpendDays = 0,
                    skip = { utility = 100 }, rankings = {},
                    shopRefresh = { recommend = false, reason = 'insufficient_pp_after_refresh' },
                    samples = 12, elapsedMs = 10,
                }
            end
        end

        local ps = h.read_decision_state(cfg)
        local ok, msg = h.handle_shop(intervalShop(), cfg, ps)
        assert(ok, msg)
        -- Stamina healed FIRST in 1 batched RPC (count=2: 15 -> 36 >= ceil(36*0.78)=29) BEFORE #9 CardCustomize!
        assert(shopBuys[1] == 10 and shopBuys[2] == 9,
            'Batched Stamina #10 (1 RPC) must run before #9 CardCustomize, got ' .. tostring(shopBuys[1]) .. ',' .. tostring(shopBuys[2]))
        assert(#staminaConfirms == 1 and staminaConfirms[1].count == 2 and curHP == 36,
            'expected 1 batched stamina confirm (count=2) -> HP 36, got ' .. tostring(#staminaConfirms) .. '/' .. tostring(curHP))
        -- Both solver-ranked #9 CardCustomize uses executed AFTER HP was safe!
        assert(custRemain == 0, 'both solver-ranked customizes must be used after HP safe, remain=' .. tostring(custRemain))
        assert(#overlayCalls >= 4 and overlayCalls[1].targetCardNumber == 22)
        -- Slot 0 SHOP_BUY_DISABLED did not strand PP: replanned, refreshed (-50 PP), bought post-refresh drink #4 (-60 PP)!
        assert(#refreshCalls == 1, 'expected 1 PP refresh after disabled slot replan, got ' .. tostring(#refreshCalls))
        assert(curPP == 30, 'expected 160 - 20(stam) - 50(ref) - 60(drink) = 30 PP left, got ' .. tostring(curPP))

        -- 3. Multi-use overlay (stays open across remainCount 2 -> 1 -> 0): must re-read fresh deckContext
        --    between customize #1 and #2, AND generic SimpleSheetPresenter must NEVER be auto-confirmed!
        local card22CustCount = 0
        local custSolverSeenCounts = {}
        custRemain = 2
        overlayOpen = false
        overlayPhase = 'select_card'
        overlaySelected = 0
        curHP = 36
        curPP = 100
        shelfVer = 1
        pilot.read.produce_state = function(opts)
            local psFresh = {
                stepNumber = step, stepType = 'Interval', produceId = 'produce-008',
                inProgress = true, stamina = curHP, maxStamina = maxHP, producePoint = curPP,
                drinks = {}, drinkLimit = 3, isDrinkMax = false,
            }
            if opts and opts.includeDeckContext then
                psFresh.deckContext = {
                    cards = {
                        { number = 11, id = 'r_card', upgradeCount = 0, customizeCount = 0 },
                        { number = 22, id = 'ssr_card', upgradeCount = 1, customizeCount = card22CustCount,
                          customizeGrowEffectIds = card22CustCount > 0 and { 'grow_1' } or {} },
                    },
                    remaining = remaining,
                    forecast = opts.includeDeckForecast and { producerLevel = 60 },
                }
            end
            return psFresh
        end
        pilot.act.produce_customize_choose = function(p)
            if p.phase == 'select_card' then
                overlaySelected = p.targetCardNumber or 22
                overlayPhase = 'select_option'
                return { message = 'customize proceed clicked (card=' .. tostring(overlaySelected) .. '): ok' }
            else
                custRemain = custRemain - 1
                card22CustCount = card22CustCount + 1
                -- Keep overlay OPEN when custRemain == 1 to test multi-use state refresh!
                if custRemain == 0 then
                    overlayOpen = false
                else
                    overlayPhase = 'select_card'
                    overlaySelected = 0
                end
                return { message = 'customize execute clicked (card=22, idx=0): ok' }
            end
        end
        pilot.solver.choose_deck_mutation = function(req)
            if req.kind == 'customize' then
                local c22 = req.state.deckContext.cards[2]
                if req.cardNumbers then
                    custSolverSeenCounts[#custSolverSeenCounts + 1] = c22.customizeCount
                end
                return { kind = 'customize', action = 'customize', cardNumber = 22, customizeIndex = 0,
                    samples = 12, elapsedMs = 10 }
            end
            if custRemain > 0 then
                return {
                    kind = 'shop', action = 'buy', index = 9, drinksEvaluated = true,
                    effectiveReservePP = 0, futureSpendDays = 0,
                    skip = { utility = 100 },
                    rankings = { { index = 9, utility = 220, resourceType = 'CardCustomize', price = 40 } },
                    shopRefresh = { recommend = false, reason = 'buy_current_shelf_first' },
                    samples = 12, elapsedMs = 10,
                }
            end
            return {
                kind = 'shop', action = 'skip', index = nil, drinksEvaluated = true,
                effectiveReservePP = 0, futureSpendDays = 0,
                skip = { utility = 100 }, rankings = {},
                shopRefresh = { recommend = false, reason = 'insufficient_pp_after_refresh' },
                samples = 12, elapsedMs = 10,
            }
        end
        ps = h.read_decision_state(cfg)
        ok, msg = h.handle_shop(intervalShop(), cfg, ps)
        assert(ok and custRemain == 0 and card22CustCount == 2, tostring(msg))
        assert(#custSolverSeenCounts == 2 and custSolverSeenCounts[1] == 0 and custSolverSeenCounts[2] == 1,
            'multi-use customize overlay must re-read fresh deckContext between uses: '
            .. tostring(custSolverSeenCounts[1]) .. ',' .. tostring(custSolverSeenCounts[2]))

        -- Generic SimpleSheetPresenter during shop buy must NOT be auto-confirmed!
        local simpleSheetConfirmed = false
        pilot.state = function()
            return { screen = 'ScheduleInterval', layersActive = true, topLayer = 'SimpleSheetPresenter', sheetReady = true }
        end
        pilot.act.produce_shop_buy = function()
            return { message = 'produce shop buy clicked (interval, slot=buy_drink)' }
        end
        pilot.act.sheet_confirm = function(p)
            if p and p.expectedLayer == 'SimpleSheetPresenter' then simpleSheetConfirmed = true end
            return { status = 'requested', message = 'sheet_confirmed' }
        end
        pilot.solver.choose_deck_mutation = function()
            return {
                kind = 'shop', action = 'buy', index = 4, drinksEvaluated = true,
                effectiveReservePP = 0, futureSpendDays = 0,
                skip = { utility = 100 },
                rankings = { { index = 4, utility = 250, resourceType = 'ProduceDrink', price = 60 } },
                shopRefresh = { recommend = false, reason = 'buy_current_shelf_first' },
                samples = 12, elapsedMs = 10,
            }
        end
        local okSimple = h.handle_shop(intervalShop(), cfg, h.read_decision_state(cfg))
        assert(not simpleSheetConfirmed, 'handle_shop must never auto-confirm generic SimpleSheetPresenter')
        assert(not okSimple, 'handle_shop must abort cleanly instead of exiting with unexpected SimpleSheetPresenter active')
    "#);
}

#[test]
fn interval_stamina_first_before_customize_and_shop_passes_preserved() {
    run(r#"
        local h = require('produce.handlers')
        pilot.warn = function() end
        pilot.wait.event = function() end

        -- Exact e80bd1 Step 8 replay: 3/37 HP, 220 PP, Stamina +2 HP for 10 PP,
        -- #9 CardCustomize (0 PP entry, recipes cost 40-70 PP), high-EV drink (75 PP).
        step = 8
        remaining = { ['9'] = { 'AuditionFinal|exam' } }
        local curPP = 220
        local curHP, maxHP = 3, 37
        local drinkBought = false
        local staminaSheetOpen = false
        local shopConfirmOpen = false
        local buys = {}
        local solverCalledAtHP = {}

        pilot.read.produce_state = function(opts)
            local ps = {
                stepNumber = step, stepType = 'Interval', produceId = 'produce-008',
                inProgress = true, stamina = curHP, maxStamina = maxHP, producePoint = curPP,
                drinks = drinkBought and { { id = 'pdrink_rec' } } or {}, drinkLimit = 3, isDrinkMax = false,
            }
            if opts and opts.includeDeckContext then
                ps.deckContext = {
                    cards = { { number = 11, id = 'c_ssr', upgradeCount = 1 } },
                    remaining = remaining,
                    forecast = opts.includeDeckForecast and { producerLevel = 60 },
                }
            end
            return ps
        end

        local function shopSnap()
            return {
                shopScreenOpen = true, shopKind = 'interval', producePoint = curPP,
                refreshEnabled = true, refreshReady = true, refreshUsesProducePoint = true,
                refreshPrice = 50, refreshRemainCount = -1,
                items = {
                    { index = 3, position = 4, resourceType = 'ProduceCard', resourceId = 'c_card',
                      price = 80, canBuy = true, purchased = false, locked = false, remainCount = -1 },
                    { index = 6, position = 7, resourceType = 'ProduceDrink', resourceId = 'pdrink_rec',
                      rarity = 'Sr', price = 75, canBuy = not drinkBought, purchased = drinkBought, locked = false, remainCount = -1 },
                    { index = 9, position = 10, resourceType = 'CardCustomize', resourceId = '',
                      slotCategory = 'card_customize', price = 0, remainCount = 2,
                      canBuy = true, purchased = false, locked = false },
                    { index = 10, position = 11, resourceType = 'Stamina', resourceId = '',
                      slotCategory = 'recover_stamina', price = 10, staminaRecoverValue = 2,
                      remainCount = -1, canBuy = curHP < maxHP, purchased = false, locked = false },
                },
            }
        end

        pilot.read.produce_shop = shopSnap
        pilot.state = function()
            if staminaSheetOpen then
                return { screen = 'ScheduleInterval', layersActive = true, topLayer = 'ProduceStaminaRecoverSheetPresenter', sheetReady = true }
            end
            if shopConfirmOpen then
                return { screen = 'ScheduleInterval', layersActive = true, topLayer = 'ShopConfirm', sheetReady = true }
            end
            return { screen = 'ScheduleInterval', layersActive = false, topLayer = '(none)' }
        end
        pilot.act.produce_advance = function() return { message = 'nothing to advance' } end
        pilot.act.produce_shop_exit = function() return { message = 'exited' } end
        pilot.act.produce_shop_buy = function(p)
            buys[#buys + 1] = p.index
            if p.index == 10 then
                staminaSheetOpen = true
                return { message = 'produce shop buy clicked (interval, service=Stamina)' }
            elseif p.index == 6 then
                shopConfirmOpen = true
                return { message = 'produce shop buy clicked (interval, slot=buy_drink)' }
            elseif p.index == 9 then
                error('#9 CardCustomize must NEVER be opened ahead of urgent Stamina or higher-EV Drink or with PP < 40!')
            end
            return { message = 'SHOP_SLOT_EMPTY' }
        end
        local staminaConfirms = {}
        pilot.act.sheet_confirm = function(p)
            if p.expectedLayer == 'ProduceStaminaRecoverSheetPresenter' then
                assert(p.count == 13 and p.expectedPrice == 10 and p.expectedPP == curPP and p.expectedTotalCost == 130,
                    'expected batched count=13, expectedPrice=10, expectedPP=220, expectedTotalCost=130, got count=' .. tostring(p.count))
                staminaConfirms[#staminaConfirms + 1] = p
                staminaSheetOpen = false
                curPP = curPP - 10 * p.count
                curHP = math.min(maxHP, curHP + 2 * p.count)
                return { status = 'requested', message = 'sheet_confirmed' }
            elseif p.expectedLayer == 'ShopConfirm' then
                shopConfirmOpen = false
                curPP = curPP - 75
                drinkBought = true
                return { status = 'requested', message = 'sheet_confirmed' }
            end
            return { status = 'requested', message = 'sheet_confirmed' }
        end

        pilot.solver.choose_deck_mutation = function(req)
            solverCalledAtHP[#solverCalledAtHP + 1] = req.state.stamina
            if not drinkBought and curPP >= 75 then
                -- Drink #6 (+250) beats CardCustomize #9 (+130) on unified scale!
                return {
                    kind = 'shop', action = 'buy', index = 6, drinksEvaluated = true,
                    effectiveReservePP = 0, futureSpendDays = 0,
                    skip = { utility = 100 },
                    rankings = {
                        { index = 6, utility = 250, resourceType = 'ProduceDrink', price = 75 },
                        { index = 9, utility = 130, resourceType = 'CardCustomize', price = 60 },
                    },
                    shopRefresh = { recommend = false, reason = 'buy_current_shelf_first' },
                    samples = 24, elapsedMs = 30,
                }
            end
            -- Final pass with 15 PP left: empty skip!
            return {
                kind = 'shop', action = 'skip', index = nil, drinksEvaluated = true,
                effectiveReservePP = 0, futureSpendDays = 0,
                skip = { utility = 100 }, rankings = {},
                shopRefresh = { recommend = false, reason = 'insufficient_pp_after_refresh' },
                samples = 0, elapsedMs = 0,
            }
        end

        rows = {}
        local ok, msg = h.handle_shop(shopSnap(), cfg, h.read_decision_state(cfg))
        assert(ok, msg)
        -- 1. Stamina healed FIRST in 1 batched RPC: count=13 * +2 HP = 29/37 (>= math.ceil(37 * 0.78) = 29), 130 PP spent!
        assert(curHP == 29, 'expected HP healed to 29/37 (>=78%), got ' .. tostring(curHP))
        assert(#staminaConfirms == 1 and staminaConfirms[1].count == 13 and buys[1] == 10,
            'expected 1 batched Stamina #10 buy (count=13), got confirms=' .. tostring(#staminaConfirms))
        -- Solver never wasted time running at 3/37 HP; first ran at 29/37 HP!
        assert(solverCalledAtHP[1] == 29, 'solver should wait until HP >= 78%, got ' .. tostring(solverCalledAtHP[1]))
        -- 2. Higher-EV drink bought at buy #2 (90 -> 15 PP), #9 never opened with 15 PP < 40!
        assert(drinkBought and buys[2] == 6 and #buys == 2 and curPP == 15)
        -- 3. Shop telemetry: row.mean is NOT overwritten by final empty skip pass; row.passes preserves both passes!
        local shopRow = rows[#rows]
        assert(shopRow and shopRow.mean and shopRow.mean.action == 'buy' and #shopRow.mean.rankings == 2,
            'row.mean must preserve last meaningful buy decision, not trailing empty skip')
        assert(shopRow.passes and #shopRow.passes == 2
            and shopRow.passes[1].mean.action == 'buy'
            and shopRow.passes[2].mean.action == 'skip',
            'row.passes must preserve every solver pass')
        assert(shopRow.attempts[1].count == 13 and shopRow.attempts[1].totalCost == 130)
        assert(shopRow.attempts[2].mean and shopRow.attempts[2].mean.action == 'buy' and shopRow.attempts[2].pass == 2)

        -- 4. Inside #9 CardCustomize overlay when HP is safe & PP >= 40: solver returning action='skip'
        --    exits overlay cleanly (customizeIndex=-1) and lets handle_shop proceed without looping!
        curHP, curPP = 32, 120
        drinkBought = false
        buys = {}
        local overlayOpen = false
        local custExited = false
        local sawAllowSkip, sawAvailPP = false, nil
        pilot.read.produce_cards = function()
            return {
                customizeScreenOpen = overlayOpen, overlayOpen = overlayOpen,
                customizePhase = 'select_card', remainingCustomizeCount = 2,
                selectedCardNumber = 0, selectedCustomizeCount = 0,
                customizeListReady = true, affordableCardCount = 1,
                eligibleCardNumbers = { 11 },
                cards = { { number = 11, produceCardId = 'c_ssr', canCustomize = true } },
            }
        end
        pilot.state = function()
            if overlayOpen then
                return { screen = 'ScheduleInterval', layersActive = true, topLayer = 'ProduceCustomizeCardSelectorOverlayPresenter', sheetReady = true }
            end
            if shopConfirmOpen then
                return { screen = 'ScheduleInterval', layersActive = true, topLayer = 'ShopConfirm', sheetReady = true }
            end
            return { screen = 'ScheduleInterval', layersActive = false, topLayer = '(none)' }
        end
        pilot.act.produce_shop_buy = function(p)
            buys[#buys + 1] = p.index
            if p.index == 9 then
                overlayOpen = true
                return { message = 'produce shop buy clicked (interval, service=CardCustomize)' }
            elseif p.index == 6 then
                shopConfirmOpen = true
                return { message = 'produce shop buy clicked (interval, slot=buy_drink)' }
            end
            return { message = 'SHOP_SLOT_EMPTY' }
        end
        pilot.act.produce_customize_choose = function(p)
            assert(p.customizeIndex == -1, 'expected skip exit customizeIndex=-1, got ' .. tostring(p.customizeIndex))
            overlayOpen = false
            custExited = true
            return { message = 'customize go_next clicked (overlay): ok' }
        end
        pilot.solver.choose_deck_mutation = function(req)
            if req.kind == 'customize' then
                sawAllowSkip = req.allowSkip == true
                sawAvailPP = req.availablePP
                return { kind = 'customize', action = 'skip', customizeIndex = -1, cardNumber = 0, samples = 12, elapsedMs = 10 }
            end
            local slot9 = req.shop.items[3]
            if slot9 and slot9.canBuy ~= false then
                return {
                    kind = 'shop', action = 'buy', index = 9, drinksEvaluated = true,
                    effectiveReservePP = 0, futureSpendDays = 0,
                    skip = { utility = 100 },
                    rankings = { { index = 9, utility = 120, resourceType = 'CardCustomize', price = 70 } },
                    shopRefresh = { recommend = false, reason = 'buy_current_shelf_first' },
                    samples = 12, elapsedMs = 10,
                }
            elseif not drinkBought then
                return {
                    kind = 'shop', action = 'buy', index = 6, drinksEvaluated = true,
                    effectiveReservePP = 0, futureSpendDays = 0,
                    skip = { utility = 100 },
                    rankings = { { index = 6, utility = 115, resourceType = 'ProduceDrink', price = 75 } },
                    shopRefresh = { recommend = false, reason = 'buy_current_shelf_first' },
                    samples = 12, elapsedMs = 10,
                }
            end
            return {
                kind = 'shop', action = 'skip', index = nil, drinksEvaluated = true,
                effectiveReservePP = 0, futureSpendDays = 0,
                skip = { utility = 100 }, rankings = {},
                shopRefresh = { recommend = false, reason = 'insufficient_pp_after_refresh' },
                samples = 0, elapsedMs = 0,
            }
        end
        ok, msg = h.handle_shop(shopSnap(), cfg, h.read_decision_state(cfg))
        assert(ok and custExited and sawAllowSkip and sawAvailPP == 120,
            'overlay skip must pass allowSkip=true, availablePP=120 and exit cleanly')
        assert(drinkBought and curPP == 45 and buys[1] == 9 and buys[2] == 6 and #buys == 2,
            'after skipping #9 overlay, handle_shop must disable #9 and buy remaining drink without looping')
    "#);
}

#[test]
fn interval_stamina_batched_count_and_delayed_post_confirm_pp_wait_until() {
    run(r#"
        local h = require('produce.handlers')
        local nowMs = 0
        local waitChangeCalls = 0
        local pendingRpc = nil

        local function settle_if_due()
            if pendingRpc and nowMs >= pendingRpc.atMs then
                local fn = pendingRpc.apply
                pendingRpc = nil
                fn()
            end
        end

        pilot.time = {
            monotonic_ms = function()
                settle_if_due()
                return nowMs
            end,
        }
        pilot.wait.change = function(ms)
            waitChangeCalls = waitChangeCalls + 1
            nowMs = nowMs + (ms or 250)
            settle_if_due()
        end
        pilot.wait.event = function() end
        pilot.act.produce_advance = function() return { message = 'nothing to advance' } end
        pilot.act.produce_shop_exit = function() return { message = 'exited' } end

        -- Part A: Exact e0ac68 Step 8 replay (8/37 HP, 281 PP, +2 HP / 10 PP) with slow server RPCs!
        -- Stamina batches count=11 (ceil((ceil(37*0.78)-8)/2) = ceil(21/2) = 11 -> 30/37 HP, 110 PP) in 1 RPC,
        -- whose PP drop arrives 1750ms AFTER confirm (well past old 700ms sleep, well within 4000ms wait_until).
        step, stepType = 8, 'Interval'
        remaining = { ['9'] = { 'AuditionFinal|exam' } }
        local curPP, curHP, maxHP = 281, 8, 37
        local drinkBought, cardBought = false, false
        local staminaSheetOpen, shopConfirmOpen = false, false
        local buys, staminaConfirms = {}, {}

        pilot.read.produce_state = function(opts)
            settle_if_due()
            local ps = {
                stepNumber = step, stepType = 'Interval', produceId = 'produce-008',
                inProgress = true, stamina = curHP, maxStamina = maxHP, producePoint = curPP,
                drinks = drinkBought and { { id = 'pdrink_ace' } } or {}, drinkLimit = 3, isDrinkMax = false,
            }
            if opts and opts.includeDeckContext then
                ps.deckContext = {
                    cards = { { number = 11, id = 'c_ssr', upgradeCount = 1 } },
                    remaining = remaining,
                    forecast = opts.includeDeckForecast and { producerLevel = 78 },
                }
            end
            return ps
        end

        local function shopSnap()
            settle_if_due()
            return {
                shopScreenOpen = true, shopKind = 'interval', producePoint = curPP,
                refreshEnabled = true, refreshReady = true, refreshUsesProducePoint = true,
                refreshPrice = 10, refreshRemainCount = -1,
                items = {
                    { index = 3, position = 4, resourceType = 'ProduceCard', resourceId = 'c_ace',
                      price = 80, canBuy = not cardBought, purchased = cardBought, locked = false, remainCount = 1 },
                    { index = 6, position = 7, resourceType = 'ProduceDrink', resourceId = 'pdrink_ace',
                      rarity = 'Ssr', price = 75, canBuy = not drinkBought, purchased = drinkBought, locked = false, remainCount = 1 },
                    { index = 10, position = 11, resourceType = 'Stamina', resourceId = '',
                      slotCategory = 'recover_stamina', price = 10, staminaRecoverValue = 2,
                      remainCount = -1, canBuy = curHP < maxHP, purchased = false, locked = false },
                },
            }
        end

        pilot.read.produce_shop = shopSnap
        pilot.state = function()
            settle_if_due()
            if staminaSheetOpen then
                return { screen = 'ScheduleInterval', layersActive = true, topLayer = 'ProduceStaminaRecoverSheetPresenter', sheetReady = true }
            end
            if shopConfirmOpen then
                return { screen = 'ScheduleInterval', layersActive = true, topLayer = 'ScheduleShopConfirmSheetPresenter', sheetReady = true }
            end
            return { screen = 'ScheduleInterval', layersActive = false, topLayer = '(none)' }
        end

        local pendingBuyIdx = nil
        pilot.act.produce_shop_buy = function(p)
            buys[#buys + 1] = p.index
            pendingBuyIdx = p.index
            if p.index == 10 then
                staminaSheetOpen = true
                return { message = 'produce shop buy clicked (interval, service=Stamina)' }
            else
                shopConfirmOpen = true
                return { message = 'produce shop buy clicked (interval)' }
            end
        end

        pilot.act.sheet_confirm = function(p)
            if p.expectedLayer == 'ProduceStaminaRecoverSheetPresenter' then
                staminaConfirms[#staminaConfirms + 1] = p
                staminaSheetOpen = false
                -- Delayed RPC: PP & HP update 1750ms later!
                local cnt = p.count
                pendingRpc = {
                    atMs = nowMs + 1750,
                    apply = function()
                        curPP = curPP - 10 * cnt
                        curHP = math.min(maxHP, curHP + 2 * cnt)
                    end,
                }
                return { status = 'requested', message = 'sheet_confirmed' }
            elseif p.expectedLayer == 'ScheduleShopConfirmSheetPresenter' then
                shopConfirmOpen = false
                local idx = pendingBuyIdx
                -- Delayed RPC: PP & slot update 1000ms later!
                pendingRpc = {
                    atMs = nowMs + 1000,
                    apply = function()
                        if idx == 6 then
                            curPP = curPP - 75
                            drinkBought = true
                        elseif idx == 3 then
                            curPP = curPP - 80
                            cardBought = true
                        end
                    end,
                }
                return { status = 'requested', message = 'sheet_confirmed' }
            end
            return { status = 'requested', message = 'sheet_confirmed' }
        end

        pilot.solver.choose_deck_mutation = function(req)
            if not drinkBought and req.shop.producePoint >= 75 then
                return {
                    kind = 'shop', action = 'buy', index = 6, drinksEvaluated = true,
                    effectiveReservePP = 0, futureSpendDays = 0,
                    skip = { utility = 100 }, rankings = { { index = 6, utility = 260 } },
                    shopRefresh = { recommend = false, reason = 'buy_current_shelf_first' },
                    samples = 16, elapsedMs = 10,
                }
            elseif not cardBought and req.shop.producePoint >= 80 then
                return {
                    kind = 'shop', action = 'buy', index = 3, drinksEvaluated = true,
                    effectiveReservePP = 0, futureSpendDays = 0,
                    skip = { utility = 100 }, rankings = { { index = 3, utility = 220 } },
                    shopRefresh = { recommend = false, reason = 'buy_current_shelf_first' },
                    samples = 16, elapsedMs = 10,
                }
            end
            return {
                kind = 'shop', action = 'skip', index = nil, drinksEvaluated = true,
                effectiveReservePP = 0, futureSpendDays = 0,
                skip = { utility = 220 }, rankings = {},
                shopRefresh = { recommend = false, reason = 'insufficient_pp_after_refresh' },
                samples = 16, elapsedMs = 10,
            }
        end

        local ok, msg = h.handle_shop(shopSnap(), cfg, h.read_decision_state(cfg))
        assert(ok and msg:find('buys=3'), tostring(msg))
        assert(#staminaConfirms == 1, 'expected 1 batched stamina RPC, got ' .. tostring(#staminaConfirms))
        assert(staminaConfirms[1].count == 11 and staminaConfirms[1].expectedPrice == 10
            and staminaConfirms[1].expectedPP == 281 and staminaConfirms[1].expectedTotalCost == 110)
        assert(curHP == 30 and drinkBought and cardBought and curPP == 16,
            string.format('expected HP=30, drink+card bought, PP=16; got HP=%d PP=%d', curHP, curPP))
        assert(table.concat(buys, ',') == '10,6,3', table.concat(buys, ','))
        assert(waitChangeCalls >= 10, 'expected ui.wait_until to yield via pilot.wait.change for delayed RPCs, got ' .. tostring(waitChangeCalls))

        -- Part B: PP-capped batched count (3/37 HP, 55 PP, reservePP=0 -> count=5 -> 13/37 HP, 5 PP).
        curPP, curHP, maxHP = 55, 3, 37
        drinkBought, cardBought = true, true
        buys, staminaConfirms = {}, {}
        pilot.act.sheet_confirm = function(p)
            staminaConfirms[#staminaConfirms + 1] = p
            staminaSheetOpen = false
            curPP = curPP - 10 * p.count
            curHP = math.min(maxHP, curHP + 2 * p.count)
            return { status = 'requested', message = 'sheet_confirmed' }
        end
        ok, msg = h.handle_shop(shopSnap(), cfg, h.read_decision_state(cfg))
        assert(ok and #staminaConfirms == 1 and staminaConfirms[1].count == 5 and curPP == 5 and curHP == 13,
            string.format('PP-capped stamina failed: count=%s PP=%d HP=%d', tostring(staminaConfirms[1] and staminaConfirms[1].count), curPP, curHP))

        -- Part C: ReservePP-capped batched count (non-final shop with future spend days -> reservePP=40,
        -- 100 PP, 10/37 HP, targetHP=29 -> needed=10, capped by floor((100-40)/10)=6 -> 22/37 HP, 40 PP).
        step = 6
        remaining = { ['7'] = { 'Shop|shop' }, ['9'] = { 'AuditionFinal|exam' } }
        curPP, curHP, maxHP = 100, 10, 37
        buys, staminaConfirms = {}, {}
        ok, msg = h.handle_shop(shopSnap(), cfg, h.read_decision_state(cfg))
        -- First buy takes count=6 (100->40 PP, 10->22 HP), then still needsStamina with 40 PP (unitPrice=10 <= 40,
        -- reserve cap clamps to >=1 -> 1 each if allowed; check first confirm specifically respected reservePP=6!).
        assert(ok and staminaConfirms[1].count == 6 and staminaConfirms[1].expectedPP == 100,
            'expected reservePP-capped first batch count=6, got ' .. tostring(staminaConfirms[1] and staminaConfirms[1].count))

        -- Part D: Stalled RPC timeout guard: if PP NEVER drops within 4000ms, ui.wait_until times out cleanly
        -- without pilot.warn panic and exits without ever double-submitting!
        step = 8
        remaining = { ['9'] = { 'AuditionFinal|exam' } }
        curPP, curHP, maxHP = 281, 8, 37
        buys, staminaConfirms = {}, {}
        local t0 = nowMs
        pilot.act.sheet_confirm = function(p)
            staminaConfirms[#staminaConfirms + 1] = p
            staminaSheetOpen = false
            -- Deliberately NEVER drops curPP!
            return { status = 'requested', message = 'sheet_confirmed' }
        end
        ok, msg = h.handle_shop(shopSnap(), cfg, h.read_decision_state(cfg))
        assert(ok and #buys == 1 and #staminaConfirms == 1 and curPP == 281,
            'stalled RPC must stop after 1 buy with 0 retries, got buys=' .. tostring(#buys))
        assert(nowMs - t0 >= 4000, 'must wait full 4000ms deadline before giving up, elapsed=' .. tostring(nowMs - t0))
    "#);
}

#[test]
fn shop_blocks_r_and_n_drinks_in_both_solver_and_heuristic_modes() {
    run(r#"
        local h = require('produce.handlers')
        local curPP = 200
        local buys = {}
        local seenSolverShop = nil
        local items = {
            { index = 0, position = 1, resourceType = 'ProduceDrink', resourceId = 'pdrink_00-1-004', name = '烏龍茶',
              rarity = 'R', price = 35, discount = true, canBuy = true, remainCount = -1 },
            { index = 1, position = 2, resourceType = 'ProduceDrink', resourceId = 'pdrink_n', name = '水',
              rarity = 'N', price = 20, discount = true, canBuy = true, remainCount = -1 },
            { index = 2, position = 3, resourceType = 'ProduceDrink', resourceId = 'pdrink_00-2-010', name = 'センブリソーダ',
              rarity = 'Sr', price = 52, discount = true, canBuy = true, remainCount = -1 },
        }
        local function shopSnap()
            local copy = {}
            for i, it in ipairs(items) do
                local c = {}
                for k, v in pairs(it) do c[k] = v end
                copy[i] = c
            end
            return { shopScreenOpen = true, shopKind = 'shop', producePoint = curPP, items = copy }
        end
        pilot.state = function()
            return { screen = 'ScheduleShop', layersActive = false, topLayer = '(none)', sheetReady = true }
        end
        pilot.read.produce_shop = shopSnap
        pilot.read.produce_state = function(opts)
            local ps = { inProgress = true, produceId = 'produce-007', stepNumber = 1, stepType = 'Shop',
                stamina = 44, maxStamina = 44, producePoint = curPP, isDrinkMax = false, drinks = {} }
            if opts and opts.includeDeckContext then
                ps.deckContext = {
                    cards = { { number = 1, id = 'p_card-02-ido-3_081', originType = 'IdolCard', upgradeCount = 1, deleted = false } },
                    items = {}, supportCards = {},
                    remaining = { ['7'] = { 'AuditionMid1|exam' }, ['20'] = { 'AuditionFinal|exam' } },
                    forecast = { producerLevel = 60, finalExam = { turn = 10, vocal = 1, dance = 1, visual = 1, scoreCurve = {} } },
                }
            end
            return ps
        end
        pilot.act.produce_shop_buy = function(p)
            local it = items[p.index + 1]
            buys[#buys + 1] = it.resourceId
            it.purchased = true
            it.canBuy = false
            curPP = curPP - it.price
            return { status = 'requested', message = 'bought' }
        end
        pilot.act.produce_shop_exit = function() return { status = 'requested', message = 'exited' } end

        -- 1. Solver mode: clone_shop_excluding_disabled masks R/N drinks and handle_shop buys only SR
        --    even if a rogue solver response ranks R/N drinks above Skip.
        pilot.solver.choose_deck_mutation = function(req)
            seenSolverShop = req.shop
            return {
                kind = 'shop', action = 'buy', index = 0, drinksEvaluated = true,
                skip = { utility = 100 },
                rankings = {
                    { index = 0, utility = 999, resourceType = 'ProduceDrink', price = 35 },
                    { index = 1, utility = 888, resourceType = 'ProduceDrink', price = 20 },
                    { index = 2, utility = 500, resourceType = 'ProduceDrink', price = 52 },
                },
            }
        end
        local ok = h.handle_shop(shopSnap(), { useDeckSolver = true, shopReservePP = 40 }, h.read_decision_state({ useDeckSolver = true }))
        assert(ok and seenSolverShop ~= nil)
        assert(seenSolverShop.items[1].canBuy == false, 'R drink must be disabled before solver')
        assert(seenSolverShop.items[2].canBuy == false, 'N drink must be disabled before solver')
        assert(seenSolverShop.items[3].canBuy == true, 'SR drink must stay enabled for solver')
        assert(#buys == 1 and buys[1] == 'pdrink_00-2-010', 'solver mode must buy only SR drink, got ' .. table.concat(buys, ','))

        -- 2. Heuristic fallback mode (useDeckSolver=false): discounted cheap R/N drinks are still blocked.
        curPP = 200
        buys = {}
        items[1].purchased, items[1].canBuy = false, true
        items[2].purchased, items[2].canBuy = false, true
        items[3].purchased, items[3].canBuy = false, true
        ok = h.handle_shop(shopSnap(), { useDeckSolver = false, shopReservePP = 40 }, h.read_decision_state({}))
        assert(ok)
        assert(#buys == 1 and buys[1] == 'pdrink_00-2-010', 'heuristic mode must buy only SR drink, got ' .. table.concat(buys, ','))
    "#);
}
