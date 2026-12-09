local pilot = require("pilot")
local common = require("lib.common")

return {
  id = "daily.shop",
  name = "每日兑换所与免费周礼包",
  run = function(ctx)
    local bought = {}

    -- 1. Daily Money Exchange (recommended items only by default)
    common.goto_screen("exchange_daily")
    pilot.sleep(800)
    common.close_modals(2)
    local ex = pilot.read.exchange_items()
    for _, item in ipairs(ex.items or {}) do
      if not item.soldOut and (item.recommended or (ctx.args and ctx.args.buyAllDaily)) then
        pilot.log("Exchanging daily item: " .. tostring(item.name))
        local res = pilot.act.exchange_buy({ itemId = item.id, name = item.name, type = "daily" })
        if res and res.message and res.message:find("exchange_requested") then
          pilot.sleep(700)
          pilot.act.sheet_confirm()
          pilot.sleep(800)
          pilot.wait.loading_done(10000)
          common.close_modals(3)
          table.insert(bought, item.name)
        end
      end
    end

    -- 2. Weekly Free Pack in Jewel Shop (SafetyGuard enforces freeOnly=true, price=0)
    common.goto_screen("jewel")
    pilot.sleep(800)
    local shop = pilot.read.shop_list()
    for _, item in ipairs(shop.items or {}) do
      if not item.soldOut and item.price == 0 then
        pilot.log("Claiming free pack: " .. tostring(item.name))
        local res = pilot.act.shop_buy_item({ itemId = item.id, name = item.name, price = 0, freeOnly = true })
        if res and res.message and res.message:find("purchase_requested") then
          pilot.sleep(700)
          pilot.act.sheet_confirm()
          pilot.sleep(800)
          pilot.wait.loading_done(10000)
          common.close_modals(3)
          table.insert(bought, item.name)
        end
      end
    end

    return { boughtCount = #bought, bought = bought }
  end,
}
