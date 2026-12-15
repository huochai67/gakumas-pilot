local pilot = require("pilot")
local common = require("lib.common")

local M = {
  id = "daily.capsule",
  name = "硬币扭蛋机",
  description = "按所选属性硬币类型自动抽取已解锁的硬币扭蛋机",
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
  },
}

M.run = function(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
  local kinds = cfg.kinds or { "friend", "sense", "logic", "anomaly" }
  common.goto_screen("coin_gasha")
  pilot.sleep(600)

  local cap = pilot.read.capsule_state()
  local drawn = {}
  for _, m in ipairs(cap.machines or {}) do
    local want = false
    for _, k in ipairs(kinds) do
      if k == m.kind then want = true end
    end
    if want and m.unlocked and (m.drawCost or 0) > 0 and (m.coinBalance or 0) >= m.drawCost then
      local res = pilot.act.capsule_draw({ kind = m.kind })
      if res and res.message == "capsule_draw opened: " .. m.kind then
        pilot.sleep(800)
        pilot.wait.loading_done(10000)
        common.close_modals(4)
        table.insert(drawn, m.kind)
      else
        pilot.warn("Skipped coin gasha " .. m.kind .. ": " .. tostring(res and res.message))
      end
    end
  end

  return { drawn = drawn }
end

return M
