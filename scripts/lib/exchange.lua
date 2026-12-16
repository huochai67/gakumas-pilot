local pilot = require("pilot")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local shop = require("lib.shop")
local ui = require("lib.ui")

local M = {}

local function nonempty(s)
  return type(s) == "string" and s:find("%S") ~= nil
end

local function whole(n)
  return type(n) == "number" and n >= 0 and math.tointeger(n) ~= nil
end

local function read_catalog()
  local snapshot = pilot.read.exchange_items()
  if snapshot.status and snapshot.status ~= "completed" then return end
  if nonempty(snapshot.exchangeId) and snapshot.items and #snapshot.items > 0 then
    return snapshot
  end
end

local function enter(kind, id)
  local state = nav.ensure_ready()
  if state.screen == "support_detail" then nav.leave_support_detail() end
  local target = { type = kind, exchangeId = id }
  local result = pilot.act.exchange_enter(target)
  if result.status == "pending" then
    -- Opening the selector and selecting the ID are two separate steps.
    local screen = kind == "daily" and "ExchangeDailyList" or "ExchangeItemSelect"
    assert(ui.wait_until(function()
      local s = pilot.state()
      return not s.loading and s.screenState == screen
    end, 10000, "等待兑换所列表"), "无法打开兑换所列表")
    result = pilot.act.exchange_enter(target)
  end
  assert(ui.requested(result),
    "无法进入兑换所：" .. (result.message or result.status))
  local snapshot = ui.wait_until(function()
    local s = pilot.state()
    if s.loading then return end
    if kind == "daily" and s.screenState ~= "ExchangeDailyList" then return end
    local current = read_catalog()
    if current and current.type == kind and (not id or current.exchangeId == id) then return current end
  end, 10000, "等待目标兑换所商品")
  assert(snapshot, "无法核对兑换所或商品信息：" .. (id or "每日兑换所"))
  assert(dialog.dismiss_rewards(), "兑换所被其他弹窗遮挡")
  return snapshot
end

local function build_plan(snapshot, opts)
  local reserve = opts.reserve
  if reserve == nil then reserve = 0 end
  assert(whole(reserve), "保留数量必须为非负整数")
  assert(nonempty(opts.exchangeId) and snapshot.exchangeId == opts.exchangeId, "兑换所 ID 不匹配")
  assert(not snapshot.status or snapshot.status == "completed", "无法核对兑换所商品")
  local by_id, by_name, balances = {}, {}, {}
  for _, item in ipairs(snapshot.items) do
    local id, name, currency = item.id, item.name, item.currencyId
    assert(nonempty(id) and not by_id[id], "缺失或重复的兑换商品 ID")
    assert(whole(item.limit) and whole(item.exchangedCount) and type(item.soldOut) == "boolean",
      "无法核对兑换限额：" .. id)
    -- A sold-out row may have no next unit price.
    assert(nonempty(currency) and whole(item.balance)
      and (item.soldOut or (whole(item.price) and item.price > 0)), "无法核对兑换货币、单价或余额：" .. id)
    assert(not balances[currency] or balances[currency] == item.balance, "同一货币余额不一致：" .. currency)
    balances[currency] = item.balance
    by_id[id] = item
    if nonempty(name) then
      if by_name[name] == nil then by_name[name] = item else by_name[name] = false end
    end
  end

  -- Deduct each purchase from the corresponding wallet, in priority order.
  local plan, seen = pilot.config.array(), {}
  for _, key in ipairs(opts.priority) do
    assert(nonempty(key), "商品优先级必须为完整名称或 ID")
    local item = by_id[key] or by_name[key]
    assert(item ~= false, "商品名称不唯一，请使用 ID：" .. key)
    if item and item.unlocked ~= false and not item.soldOut and not seen[item.id] then
      seen[item.id] = true
      local currency = item.currencyId
      local available = (balances[currency] - reserve) // item.price
      -- No limit means no safe repeat target. Never drain an unlimited offer.
      local remaining = item.limit > 0 and item.limit - item.exchangedCount or 1
      local quantity = math.min(available, remaining)
      if opts.buyUntilLimit ~= true then
        quantity = math.min(1, quantity)
      elseif snapshot.type == "daily" and quantity > 1 then
        -- Older bridges always reset the counter to one. Stop before opening
        -- any purchase sheet rather than sending a batch they cannot verify.
        assert(whole(item.maxQuantity), "请更新游戏桥并重启游戏后再按最大数量购买")
        quantity = math.min(quantity, item.maxQuantity)
      end
      if quantity > 0 then
        plan[#plan + 1] = {
          itemId = item.id, name = item.name, price = item.price,
          currencyId = currency, quantity = quantity,
        }
        balances[currency] = balances[currency] - quantity * item.price
      end
    end
  end
  return plan, by_id
end

-- Offline callers only need the ordered list, not the original item index.
---@param snapshot ExchangeSnapshot
---@param opts ExchangeOptions
---@return {itemId:string, name:string, price:integer, currencyId:string, quantity:integer}[]
function M.plan(snapshot, opts)
  local plan = build_plan(snapshot, opts)
  return plan
end

local function lookup(snapshot, id)
  local match
  for _, item in ipairs(snapshot.items) do
    if item.id == id then
      assert(not match, "重复的兑换商品 ID：" .. id)
      match = item
    end
  end
  return match
end

local function purchase(snapshot, opts)
  local plan, original = build_plan(snapshot, opts)
  local current = snapshot
  local bought = pilot.config.array()
  for _, line in ipairs(plan) do
    local id = line.itemId
    local initial = original[id]
    -- Daily offers support one batch per item. Event offers are still
    -- re-quoted and settled one unit at a time, including tiered prices.
    local quantity = snapshot.type == "daily" and line.quantity or 1
    local cost = line.price * quantity
    local guard = {
      itemId = id, exchangeId = opts.exchangeId, price = line.price, quantity = quantity,
      currencyId = line.currencyId, reserve = math.tointeger(opts.reserve or 0),
    }
    for offset = 0, line.quantity - 1, quantity do
      local item = lookup(current, id)
      assert(item and item.name == initial.name and item.currencyId == line.currencyId
        and item.price == line.price and item.limit == initial.limit
        and item.soldOut == false and item.unlocked ~= false
        and item.exchangedCount == initial.exchangedCount + offset
        and (quantity == 1 or (whole(item.maxQuantity) and item.maxQuantity >= quantity))
        and whole(item.balance) and item.balance - cost >= guard.reserve, "兑换条件已变化：" .. id)
      local state = pilot.state()
      assert(not state.loading and not state.layersActive, "兑换界面未就绪：" .. id)
      pilot.log(("兑换 %s × %d，消耗 %d %s"):format(id, quantity, cost, line.currencyId))
      local request = pilot.act.exchange_buy(guard)
      current = shop.settle(request, "ExchangeItemSheetPresenter", guard, function()
        local updated = read_catalog()
        if not updated then return end
        assert(updated.type == snapshot.type and updated.exchangeId == guard.exchangeId, "兑换所 ID 不匹配")
        local after = lookup(updated, id)
        if not after then return end
        -- The next unit can have a different tier price. Verify the actual
        -- deduction here and recheck the quote before any further submission.
        assert(after.currencyId == line.currencyId and after.name == item.name,
          "兑换商品或货币已变化：" .. id)
        if after.exchangedCount == item.exchangedCount + quantity and after.balance == item.balance - cost then
          return updated
        end
      end)
      local name = nonempty(item.name) and item.name or id
      for _ = 1, quantity do bought[#bought + 1] = name end
    end
  end
  return bought
end

function M.open_daily()
  return enter("daily")
end

function M.buy_daily(snapshot, ids, buy_until_limit)
  assert(type(buy_until_limit) == "boolean", "按最大数量购买必须为布尔值")
  return purchase(snapshot, { exchangeId = snapshot.exchangeId, priority = ids, buyUntilLimit = buy_until_limit })
end

---@param opts ExchangeOptions
---@return {status:"disabled"|"completed", exchangeId?:string, boughtCount:integer, bought:string[]}
function M.run(opts)
  if not nonempty(opts.exchangeId) or type(opts.priority) ~= "table" or #opts.priority == 0 then
    pilot.log("未配置活动兑换所 ID 或商品优先级，跳过兑换")
    return { status = "disabled", boughtCount = 0, bought = pilot.config.array() }
  end
  local bought = purchase(enter("event", opts.exchangeId), opts)
  return { status = "completed", exchangeId = opts.exchangeId, boughtCount = #bought, bought = bought }
end

return M
