local pilot = require("pilot")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local ui = require("lib.ui")

local M = {
  id = "daily.capsule",
  name = "硬币扭蛋机",
  description = "按设定数量抽取每台已选且解锁的硬币扭蛋机",
  configSchema = {
    {
      key = "kinds",
      label = "抽取的扭蛋机类型",
      type = "multiselect",
      section = "扭蛋设置",
      default = { "friend", "sense", "logic", "anomaly" },
      options = {
        { value = "friend", label = "友情 (friend)" },
        { value = "sense", label = "感性 (sense)" },
        { value = "logic", label = "逻辑 (logic)" },
        { value = "anomaly", label = "异常 (anomaly)" },
      },
    },
    {
      key = "drawCount",
      label = "每台抽取数量",
      type = "integer",
      section = "扭蛋设置",
      description = "每台选中的扭蛋机单独计算。每台只提交一次，最多抽取余额和游戏单次上限允许的数量。",
      default = 1,
      min = 1,
      step = 1,
    },
  },
}

local function machine(kind)
  for _, m in ipairs(pilot.read.capsule_state().machines) do
    if m.kind == kind then return m end
  end
end

local function draw(kind, count)
  local m = machine(kind)
  if not m or not m.unlocked or m.drawCost <= 0 or m.coinBalance < m.drawCost then return end

  -- Older bridges would ignore the count and confirm the game's preset.
  assert(m.maxDrawCount, "当前游戏桥不支持指定扭蛋数量，请更新 GakumasPilotBridge.dll 并重启游戏")
  local quantity = math.min(count, m.maxDrawCount, m.coinBalance // m.drawCost)
  if quantity <= 0 then return end

  local expected = m.coinBalance - quantity * m.drawCost
  local function debited()
    local current = machine(kind)
    return current and current.coinBalance == expected
  end

  local result = pilot.act.capsule_draw({ kind = kind })
  if not ui.requested(result) then
    pilot.warn("跳过硬币扭蛋 " .. kind .. "：" .. result.message)
    return
  end
  local done, reason = dialog.wait_result(function(st)
    if st.screen == "CoinGashaResult" then return "result" end
    if st.screen == "coin_gasha" and debited() then return "debited" end
  end, 12000, "HomeGashaItemConfirmSheetPresenter", {
    kind = kind, drawCount = quantity, drawCost = m.drawCost,
  })
  if done == "result" then
    nav.goto_screen("coin_gasha")
    done = ui.wait_until(debited, 5000, "扭蛋扣款")
  end
  if not done then
    error(("无法核实 %s 扭蛋数量，已停止，不会重复提交：%s"):format(kind, reason or "未观察到预期扣款"))
  end
  pilot.log(("硬币扭蛋 %s：已抽取 %d 次，消耗 %d 枚"):format(kind, quantity, quantity * m.drawCost))
  return quantity
end

M.run = function(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
  local count = type(cfg.drawCount) == "number" and math.tointeger(cfg.drawCount)
  assert(count and count >= 1, "每台抽取数量必须是正整数")
  local selected = {}
  for _, kind in ipairs(cfg.kinds) do selected[kind] = true end
  nav.goto_screen("coin_gasha")
  local drawn, counts = pilot.config.array(), {}
  local machines = ui.wait_until(function()
    local list = pilot.read.capsule_state().machines
    if #list > 0 then return list end
  end, 5000, "coin machines")
  for _, entry in ipairs(machines or {}) do
    local kind = entry.kind
    if selected[kind] then
      selected[kind] = nil
      local quantity = draw(kind, count)
      if quantity then
        drawn[#drawn + 1] = kind
        counts[kind] = quantity
      end
    end
  end
  return { drawn = drawn, counts = counts }
end

return M
