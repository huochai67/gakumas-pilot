local pilot = require("pilot")
local common = require("lib.common")

return {
  id = "daily.activity_fee",
  name = "收取活动费",
  run = function(_ctx)
    common.goto_screen("home")
    local d = pilot.read.daily_state()
    if (d.moneyUnreceived or 0) <= 0 then
      pilot.log("Activity fee empty (unreceived=0); skipping.")
      return { skipped = true, moneyUnreceived = 0 }
    end

    pilot.log("Collecting activity fee: " .. tostring(d.moneyUnreceived))
    local res = pilot.act.daily_collect_money()
    pilot.sleep(800)
    pilot.wait.loading_done(10000)
    common.close_modals(3)
    return { collected = true, amount = d.moneyUnreceived, detail = res }
  end,
}
