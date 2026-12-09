local pilot = require("pilot")
local common = require("lib.common")

local STEPS = {
  "daily.activity_fee",
  "daily.work",
  "daily.gifts",
  "daily.shop",
  "daily.contest",
  "daily.club",
  "daily.support",
  "daily.missions",
}

return {
  id = "daily.run_all",
  name = "全套 0-LLM 日常闭环",
  run = function(ctx)
    common.ensure_ready()
    local steps = {}
    for _, s in ipairs(STEPS) do table.insert(steps, s) end
    if ctx.args and ctx.args.runCapsule then
      table.insert(steps, #steps, "daily.capsule")
    end

    local summary = {}
    for _, mod_name in ipairs(steps) do
      local mod = require(mod_name)
      pilot.log("=== Running " .. (mod.name or mod_name) .. " ===")
      local ok, res = pcall(mod.run, ctx)
      if ok then
        summary[mod_name] = { ok = true, result = res }
      else
        pilot.warn("Step " .. mod_name .. " failed: " .. tostring(res))
        summary[mod_name] = { ok = false, error = tostring(res) }
        pcall(pilot.recover)
      end
    end
    pcall(common.goto_screen, "home")
    pilot.log("=== Daily routine complete ===")
    return summary
  end,
}
