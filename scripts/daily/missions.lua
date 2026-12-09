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

--- Locate a MissionTop tab button path dynamically by its child ButtonText label (e.g. "デイリー", "ウィークリー").
local function find_mission_tab_path(label)
  local l = pilot.read.layout()
  for _, n in ipairs((l and l.nodes) or {}) do
    if n.active and n.text and tostring(n.text):find(label, 1, true) then
      local p = tostring(n.path or "")
      if p:find("CampusSimpleTabButtonGroup", 1, true) then
        local btn_path = p:match("^(.-)/ScaleRoot/") or p:match("^(.-)/ButtonText$")
        if btn_path and btn_path ~= "" then
          return btn_path
        end
      end
    end
  end
  return nil
end

local function click_mission_tab(label)
  local tab_path = find_mission_tab_path(label)
  if not tab_path then
    pilot.warn("Mission tab not found for label: " .. tostring(label))
    return false
  end
  pilot.log("Switching mission tab -> " .. tostring(label) .. " (" .. tab_path .. ")")
  local r = pilot.act.click_path({ path = tab_path })
  local msg = tostring(r and r.message or "")
  if not msg:find("clicked") then
    pilot.act.invoke_callback({ path = tab_path })
  end
  pilot.sleep(700)
  pilot.wait.loading_done(10000)
  return true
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
      click_mission_tab("デイリー")
      pilot.act.mission_receive()
      pilot.sleep(1000)
      pilot.wait.loading_done(10000)
      common.close_modals(4)
      pilot.sleep(700)
    end

    if weekly_rec > 0 then
      if click_mission_tab("ウィークリー") then
        pilot.act.mission_receive()
        pilot.sleep(1000)
        pilot.wait.loading_done(10000)
        common.close_modals(4)
        pilot.sleep(600)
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
