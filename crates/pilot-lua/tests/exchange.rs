use mlua::Lua;

// Exercise the actual scripts, wait loops and dialog guards with virtual time.
fn run(scenario: &str) {
    let lua = Lua::new();
    lua.globals()
        .set("scripts", concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts"))
        .unwrap();
    lua.load(
        r#"
        package.path = scripts .. '/?.lua;' .. package.path
        local now = 0
        state = {screen='home', screenState='Home', layersActive=false, loading=false}
        requests, confirmations, visits = {}, 0, 0
        pilot = {
            state = function() return state end,
            log = function() end, warn = function() end,
            config = {
                array = function() return {} end,
                save = function(namespace, value) saved = {namespace, value} end,
                from_schema = function(_, fields, args)
                    local cfg = {}
                    for _, field in ipairs(fields) do cfg[field.key] = field.default end
                    for k,v in pairs(args or {}) do cfg[k] = v end
                    return cfg
                end,
            },
            time = {
                monotonic_ms = function() return now end,
                now_local = function() return {hour=12, minute=34, second=56} end,
            },
            wait = {change = function(ms)
                now = now + ms
                assert(now < 60000, 'unbounded wait')
                return state
            end},
            nav = {goto_screen = function(screen)
                state.screen = screen
                return {status='requested'}
            end},
            act = {}, read = {},
        }
        package.loaded.pilot = pilot
        exchange = require('lib.exchange')
        event = require('events.exchange')
        daily = require('daily.shop')
        function offer(id, name, cost, balance, limit, used)
            return {id=id, name=name, price=cost, currencyId='token', balance=balance,
                limit=limit, exchangedCount=used, maxQuantity=limit>0 and limit-used or 1,
                unlocked=true, soldOut=false}
        end
        ticket = offer('ticket', 'SSRチケット', 30, 100, 3, 1)
        catalog = {type='event', status='completed', exchangeId='winter', items={ticket}}
        opts = {exchangeId='winter', priority={'ticket'}, reserve=20, buyUntilLimit=true}
        function copy(row)
            local out = {}
            for k,v in pairs(row) do out[k] = v end
            return out
        end
        pilot.read.exchange_items = function()
            if on_read then on_read() end
            local snapshot = copy(catalog)
            snapshot.items = {}
            for i,item in ipairs(catalog.items) do snapshot.items[i] = copy(item) end
            return snapshot
        end
        pilot.act.exchange_enter = function(target)
            visits = visits + 1
            if target.type == 'event' then
                assert(target.exchangeId == opts.exchangeId)
                if visits == 1 then
                    state.screenState = 'ExchangeItemSelect'
                    return {status='pending'}
                end
                state.screenState = 'ExchangeItemList'
            else
                assert(target.type == 'daily')
                state.screenState, catalog.type = 'ExchangeDailyList', 'daily'
            end
            return {status='requested'}
        end
        function show(layer)
            state.layersActive, state.topLayer, state.sheetReady = true, layer, true
        end
        pilot.act.exchange_buy = function(guard)
            requests[#requests+1] = guard
            if on_buy then return on_buy(guard) end
            show('ExchangeItemSheetPresenter')
            return {status='requested'}
        end
        function deliver(guard)
            for _,item in ipairs(catalog.items) do
                if item.currencyId == guard.currencyId then item.balance = item.balance - guard.price * guard.quantity end
                if item.id == guard.itemId then
                    item.exchangedCount = item.exchangedCount + guard.quantity
                    item.soldOut = item.limit > 0 and item.exchangedCount == item.limit
                end
            end
        end
        pilot.act.sheet_confirm = function(guard)
            confirmations = confirmations + 1
            assert(guard.expectedLayer == state.topLayer)
            for key,value in pairs(requests[#requests]) do assert(guard[key] == value) end
            state.layersActive, state.topLayer, state.sheetReady = false, '(none)', false
            if on_confirm then on_confirm(guard) else deliver(guard) end
            return {status='requested'}
        end
        function stopped(pattern)
            local ok, err = pcall(exchange.run, opts)
            assert(not ok and tostring(err):find(pattern, 1, true), tostring(err))
        end
    "#,
    )
    .exec()
    .unwrap();
    lua.load(scenario).exec().unwrap();
}

#[test]
fn missing_configuration_or_wrong_exchange_never_submits() {
    run(r#"
        assert(event.run({}).status == 'disabled')
        assert(event.run({args={exchangeId='winter'}}).status == 'disabled')
        assert(visits == 0)
        catalog.exchangeId = 'winter-extra'
        stopped('winter')
        assert(visits == 2 and #requests == 0 and confirmations == 0)
    "#);
}

#[test]
fn reserve_and_stock_apply_per_wallet_in_exact_priority_order() {
    run(r#"
        local note = offer('note', 'ノート', 20, 100, 4, 1)
        local bonus = offer('bonus', 'ボーナス', 5, 100, 0, 0)
        bonus.currencyId = 'bonus-token'
        local locked = offer('locked', '未開放', 1, 100, 10, 0)
        locked.unlocked = false
        catalog.items = {note, bonus, locked, ticket}
        opts.priority = {'locked', 'ノー', 'SSRチケット', 'ticket', 'note', 'bonus'}
        local plan = exchange.plan(catalog, opts)
        assert(plan[1].itemId == 'ticket' and plan[1].quantity == 2)
        assert(plan[2].itemId == 'note' and plan[2].quantity == 1)
        assert(plan[3].itemId == 'bonus' and plan[3].quantity == 1)
        local out = event.run({args=opts})
        assert(table.concat(out.bought, ',') == 'SSRチケット,SSRチケット,ノート,ボーナス')
        assert(ticket.balance == 20 and ticket.exchangedCount == 3 and bonus.balance == 95)
        assert(#requests == 4 and confirmations == 4)
        assert(requests[1].exchangeId == 'winter' and requests[1].reserve == 20)
        assert(requests[1].price == 30 and requests[1].currencyId == 'token')
    "#);
}

#[test]
fn depleted_or_unaffordable_offers_cannot_dip_into_reserve() {
    run(r#"
        ticket.balance = 49
        assert(exchange.run(opts).boughtCount == 0)
        ticket.balance, ticket.exchangedCount = 100, ticket.limit
        assert(exchange.run(opts).boughtCount == 0)
        ticket.exchangedCount, ticket.price = 0, 0
        assert(not pcall(exchange.run, opts))
        ticket.price, ticket.currencyId = 1, ''
        assert(not pcall(exchange.run, opts))
        assert(#requests == 0)
    "#);
}

#[test]
fn never_confirms_a_different_sheet_or_replays_a_request_without_a_receipt() {
    run(r#"
        on_buy = function()
            show('ExchangeDailyDefaultMaxSettingConfirmSheetPresenter')
            return {status='requested'}
        end
        stopped('ticket')
        assert(#requests == 1 and confirmations == 0)
    "#);
    run(r#"
        on_buy = function() return {status='requested'} end
        stopped('ticket')
        assert(#requests == 1 and confirmations == 0)
    "#);
    run(r#"
        on_confirm = function() ticket.exchangedCount = ticket.exchangedCount + 1 end
        stopped('ticket')
        assert(#requests == 1 and confirmations == 1)
    "#);
}

#[test]
fn exchange_reports_the_blocking_control_instead_of_assuming_a_purchase() {
    run(r#"
        pilot.act.sheet_confirm = function(guard)
            assert(guard.expectedLayer == 'ExchangeItemSheetPresenter')
            confirmations = confirmations + 1
            return {status='blocked', message='CampusBlocking(DialogBackBlocking) on ExecuteButton'}
        end
        stopped('DialogBackBlocking')
        assert(#requests == 1 and confirmations == 1 and ticket.balance == 100)
    "#);
}

#[test]
fn status_never_substitutes_for_a_receipt_and_direct_delivery_needs_no_click() {
    run(r#"
        on_buy = function() return {status='completed'} end
        stopped('ticket')
        assert(#requests == 1 and confirmations == 0)
    "#);
    run(r#"
        ticket.exchangedCount = 2
        on_buy = function(guard)
            deliver(guard)
            ticket.price = 0 -- sold out, no next quote
            return {status='requested'}
        end
        assert(exchange.run(opts).boughtCount == 1)
        assert(#requests == 1 and confirmations == 0)
    "#);
}

#[test]
fn late_progress_must_belong_to_the_same_wallet_and_exchange() {
    run(r#"
        opts.buyUntilLimit = false
        local reads = 0
        on_confirm = function(guard)
            on_read = function()
                reads = reads + 1
                if reads == 3 then deliver(guard) end
            end
        end
        assert(exchange.run(opts).boughtCount == 1)
        assert(#requests == 1 and confirmations == 1 and ticket.balance == 70)
    "#);
    run(r#"
        on_confirm = function(guard)
            deliver(guard)
            ticket.currencyId = 'wrong-token'
        end
        stopped('ticket')
        assert(#requests == 1 and confirmations == 1)
    "#);
    run(r#"
        on_confirm = function(guard)
            deliver(guard)
            catalog.exchangeId = 'another'
        end
        stopped('ID')
        assert(#requests == 1 and confirmations == 1)
    "#);
}

#[test]
fn daily_buys_the_maximum_in_one_confirmation_per_selected_offer() {
    run(r#"
        local points = offer('points', 'サポート強化Pt', 4500, 4740121, 2, 0)
        points.recommended = true
        catalog.items = {points, offer('other', 'Other', 1, 4740121, 5, 0)}
        local out = daily.run({args={claimWeeklyFreePack=false}})
        assert(#requests == 1 and confirmations == 1 and requests[1].quantity == 2)
        assert(points.exchangedCount == 2 and points.balance == 4731121)
        assert(out.boughtCount == 2 and out.skippedCount == 1)
    "#);
    run(r#"
        local a = offer('a', 'A', 30, 112, 5, 3)
        local b = offer('b', 'B', 20, 112, 9, 0)
        local c = offer('c', 'C', 2, 112, 0, 0)
        catalog.items = {a,b,c}
        local out = daily.run({args={dailyBuyMode='all',claimWeeklyFreePack=false}})
        assert(#requests == 3 and confirmations == 3 and out.boughtCount == 5)
        assert(a.exchangedCount == 5 and b.exchangedCount == 2 and c.exchangedCount == 1)
        assert(c.balance == 10)
    "#);
    run(r#"
        ticket.limit, ticket.maxQuantity = 10, 2
        local out = daily.run({args={dailyBuyMode='all',claimWeeklyFreePack=false}})
        assert(out.boughtCount == 2 and ticket.balance == 40 and confirmations == 1)
    "#);
}

#[test]
fn daily_rejects_unverified_batches_without_submitting_again() {
    run(r#"
        ticket.maxQuantity = nil
        local ok, err = pcall(daily.run, {args={dailyBuyMode='all',claimWeeklyFreePack=false}})
        assert(not ok and tostring(err):find('游戏桥') and #requests == 0)
    "#);
    run(r#"
        on_confirm = function(guard)
            ticket.exchangedCount = ticket.exchangedCount + 1
            ticket.balance = ticket.balance - guard.price
        end
        local ok, err = pcall(daily.run, {args={dailyBuyMode='all',claimWeeklyFreePack=false}})
        assert(not ok and tostring(err):find('ticket') and #requests == 1 and confirmations == 1)
    "#);
    run(r#"
        on_confirm = function(guard)
            ticket.exchangedCount = ticket.exchangedCount + 2
            ticket.balance = ticket.balance - guard.price
        end
        local ok, err = pcall(daily.run, {args={dailyBuyMode='all',claimWeeklyFreePack=false}})
        assert(not ok and tostring(err):find('ticket') and #requests == 1 and confirmations == 1)
    "#);
}

#[test]
fn catalog_sync_does_not_buy_and_daily_policy_never_claims_priced_packs() {
    run(r#"
        local note = offer('note', 'ノート', 20, 100, 4, 1)
        ticket.recommended = true
        catalog.items = {ticket, note}
        local sync = daily.run({args={syncCatalog=true, dailyBuyMode='all'}})
        assert(saved[1] == 'daily.shop.catalog' and saved[2].items[2].name == 'ノート')
        assert(sync.count == 2 and state.screen == 'home' and #requests == 0)
        local free = {id='free', name='無料', isFree=true, jewelCost=0, price=0,
            unlocked=true, soldOut=false, pending=false, purchasedCount=0}
        pilot.read.shop_list = function()
            local jewel, priced, paid = copy(free), copy(free), copy(free)
            jewel.id, jewel.jewelCost = 'jewel', 10
            priced.id, priced.price = 'priced', 100
            paid.id, paid.isFree = 'paid', false
            return {source='ShopList', items={jewel, priced, paid, copy(free)}}
        end
        pilot.act.shop_buy_item = function(guard)
            assert(guard.itemId == 'free' and guard.price == 0 and guard.freeOnly)
            requests[#requests+1] = guard
            show('ShopProductConfirmSheetPresenter')
            return {status='requested'}
        end
        on_confirm = function(guard)
            if guard.itemId == 'free' then free.purchasedCount = 1 else deliver(guard) end
        end
        local out = daily.run({args={dailyBuyMode='recommended_plus_custom', buyUntilLimit=false,
            keywords={'ノー'}, blacklist={'TIC'}}})
        assert(out.skippedCount == 1 and out.boughtCount == 2)
        assert(note.exchangedCount == 2 and note.balance == 80)
        assert(table.concat(out.bought, ',') == 'ノート,無料' and out.freePacks[1] == '無料')
        assert(#requests == 2 and confirmations == 2)
    "#);
}
