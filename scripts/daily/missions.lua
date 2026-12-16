local pilot = require("pilot")
local mission = require("lib.mission")
local nav = require("lib.nav")

return {
  id = "daily.missions",
  name = "一键领取每日/每周任务奖励",
  run = function(_ctx)
    nav.ensure_ready()
    local daily = mission.count_receivable("Daily")
    local weekly = mission.count_receivable("Weekly")
    if daily == 0 and weekly == 0 then
      return { skipped = true, dailyReceivable = 0, weeklyReceivable = 0 }
    end

    nav.goto_screen("mission")
    if daily > 0 and not mission.receive("Daily", "デイリー") then
      pilot.warn("Daily mission collection not verified")
    end
    if weekly > 0 and not pilot.state().layersActive and not mission.receive("Weekly", "ウィークリー") then
      pilot.warn("Weekly mission collection not verified")
    end
    return {
      dailyBefore = daily,
      weeklyBefore = weekly,
      dailyAfter = mission.count_receivable("Daily"),
      weeklyAfter = mission.count_receivable("Weekly"),
      layersActiveAfter = pilot.state().layersActive == true,
    }
  end,
}
