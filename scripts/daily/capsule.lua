local pilot = require("pilot")
local common = require("lib.common")

return {
  id = "daily.capsule",
  name = "硬币扭蛋机",
  run = function(ctx)
    local kinds = (ctx.args and ctx.args.kinds) or { "friend", "sense", "logic", "anomaly" }
    common.goto_screen("coin_gasha")
    pilot.sleep(600)

    local cap = pilot.read.capsule_state()
    local drawn = {}
    for _, m in ipairs(cap.machines or {}) do
      local want = false
      for _, k in ipairs(kinds) do
        if k == m.kind then want = true end
      end
      if want and m.unlocked and (m.coinBalance or 0) >= (m.drawCost or 10) then
        pilot.log("Drawing coin gasha: " .. tostring(m.kind))
        pilot.act.capsule_draw({ kind = m.kind })
        pilot.sleep(800)
        pilot.wait.loading_done(10000)
        common.close_modals(4)
        table.insert(drawn, m.kind)
      end
    end

    return { drawn = drawn }
  end,
}
