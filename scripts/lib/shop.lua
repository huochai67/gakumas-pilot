local pilot = require("pilot")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local ui = require("lib.ui")

local M = {}

-- A request can open a sheet or complete directly. Only a fresh business read
-- proves delivery; neither clicking nor seeing a reward popup is a receipt.
function M.settle(request, layer, guard, read_progress)
  local id = guard.itemId
  assert(ui.requested(request), ("商品 %s 请求未送达：%s"):format(id, request.message or request.status))
  local confirm = request.status == "requested" and layer or nil
  local receipt, reason = dialog.wait_result(read_progress, 15000, confirm, guard)
  if not receipt then
    error(("未能核实商品到账，停止采购：%s（%s）"):format(id, reason or "未观察到预期变更"))
  end
  return receipt
end

local function packs()
  local shop = pilot.read.shop_list()
  if shop.source == "ShopList" and #shop.items > 0 then return shop.items end
end

local function free_pack(item)
  -- Some jewel offers expose price=0. Require all free-pack evidence and
  -- send only the exact ID so a substring match cannot select another pack.
  return item.isFree == true and item.price == 0 and item.jewelCost == 0
    and item.unlocked == true and item.soldOut == false and not item.pending
    and type(item.id) == "string" and item.id ~= ""
end

function M.claim_free_packs()
  nav.goto_screen("shop_list")
  local claimed = pilot.config.array()
  local items = ui.wait_until(packs, 8000, "等待礼包商店")
  assert(items, "无法读取礼包商店")
  for _, item in ipairs(items) do
    if free_pack(item) then
      local guard = { itemId = item.id, price = 0, freeOnly = true }
      pilot.log("领取免费礼包：" .. item.name)
      local request = pilot.act.shop_buy_item(guard)
      M.settle(request, "ShopProductConfirmSheetPresenter", guard, function()
        local current = packs()
        if not current then return end
        for _, pack in ipairs(current) do
          if pack.id == item.id and not pack.pending and (pack.soldOut == true or
              (item.purchasedCount and pack.purchasedCount == item.purchasedCount + 1)) then
            return pack
          end
        end
      end)
      claimed[#claimed + 1] = item.name
    end
  end
  return claimed
end

return M
