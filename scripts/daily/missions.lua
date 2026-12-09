local pilot = require("pilot")
local common = require("lib.common")

local function count_receivable(category)
  local ml = pilot.read.mission_list({ category = category })
  local n = 0
  for _, m in ipairs(ml.items or {}) do
    if m.receivable then
      n = n + 1
    end
  end
  return n
end

return {
  id = "daily.missions",
  name = "一键领取每日/每周任务奖励",
  run = function(_ctx)
    local daily_rec = count_receivable("Daily")
    local weekly_rec = count_receivable("Weekly")
    pilot.log("Receivable missions -> Daily=" .. tostring(daily_rec) .. ", Weekly=" .. tostring(weekly_rec))
    if daily_rec == 0 and weekly_rec == 0 then
      return { skipped = true, dailyReceivable = 0, weeklyReceivable = 0 }
    end

    common.goto_screen("mission")
    pilot.sleep(800)

    if daily_rec > 0 then
      pilot.act.mission_receive()
      pilot.sleep(1000)
      pilot.wait.loading_done(10000)
      common.close_modals(4)
      pilot.sleep(800)
    end

    if weekly_rec > 0 then
      local tabs = pilot.read.find({ pattern = "CampusSimpleTabButton" })
      for _, m in ipairs((tabs and tabs.matches) or {}) do
        if m.text and m.text:find("ウィークリー") then
          pilot.act.invoke_callback({ path = m.path })
          pilot.sleep(600)
          pilot.act.mission_receive()
          pilot.sleep(800)
          pilot.wait.loading_done(10000)
          common.close_modals(4)
          break
        end
      end
    end

    return {
      dailyBefore = daily_rec,
      weeklyBefore = weekly_rec,
      dailyAfter = count_receivable("Daily"),
      weeklyAfter = count_receivable("Weekly"),
    }
  end,
}
