local pilot = require("pilot")
local common = require("lib.common")

local OVERLAY_CLOSE_PATHS = {
  "Canvas/UIContentArea/CloseButton",
  "Canvas/FullScreen/BackgroundRoot/BackgroundTap",
}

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

local function click_any(paths)
  for _, p in ipairs(paths) do
    local r = pilot.act.click_path({ path = p })
    if tostring(r and r.message or ""):find("clicked") then
      return true, p
    end
  end
  return false, nil
end

--- Dismisses chained mission result sheets (`MissionReceiveResultSheetPresenter`) AND
--- milestone reward overlays (`MissionReceiveRewardOverlayPresenter`, which `sheet_close` ignores!),
--- requiring 2 consecutive quiet polls (~1s) before returning so delayed chained overlays don't linger.
local function dismiss_mission_modals(max_steps)
  local quiet = 0
  for _ = 1, (max_steps or 14) do
    local st = pilot.state()
    if st.loading then
      quiet = 0
      pcall(pilot.wait.loading_done, 10000)
      pilot.sleep(350)
    elseif st.layersActive then
      quiet = 0
      local layer = tostring(st.topLayer or "")
      if layer:find("Overlay") or layer:find("Reward") then
        local ok, hit = click_any(OVERLAY_CLOSE_PATHS)
        pilot.log(string.format("[missions] dismissed overlay %s -> %s", layer, tostring(hit or "fallback")))
        if not ok then
          pilot.act.sheet_close()
        end
        pilot.sleep(650)
      else
        local r = pilot.act.sheet_close()
        local msg = tostring(r and r.message or "")
        pilot.log(string.format("[missions] closed sheet %s -> %s", layer, msg))
        if msg:find("NO_ACTIVE_SHEET") then
          click_any(OVERLAY_CLOSE_PATHS)
        end
        pilot.sleep(600)
      end
      pcall(pilot.wait.loading_done, 8000)
    else
      quiet = quiet + 1
      if quiet >= 2 then
        return true
      end
      pilot.sleep(500)
    end
  end
  return not (pilot.state().layersActive == true)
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
  pcall(pilot.wait.loading_done, 10000)
  return true
end

return {
  id = "daily.missions",
  name = "一键领取每日/每周任务奖励",
  run = function(_ctx)
    -- If already on mission screen with a lingering reward overlay, clear it first.
    local st0 = pilot.state()
    if st0.screen == "mission" and st0.layersActive then
      dismiss_mission_modals(10)
    end

    local daily_rec = count_receivable("Daily")
    local weekly_rec = count_receivable("Weekly")
    pilot.log("Receivable missions -> Daily=" .. tostring(daily_rec) .. ", Weekly=" .. tostring(weekly_rec))
    if daily_rec == 0 and weekly_rec == 0 then
      return { skipped = true, dailyReceivable = 0, weeklyReceivable = 0 }
    end

    common.goto_screen("mission")
    pilot.sleep(800)
    dismiss_mission_modals(6)

    if daily_rec > 0 then
      click_mission_tab("デイリー")
      pilot.act.mission_receive()
      pilot.sleep(1000)
      pcall(pilot.wait.loading_done, 10000)
      dismiss_mission_modals(14)
    end

    if weekly_rec > 0 then
      if click_mission_tab("ウィークリー") then
        pilot.act.mission_receive()
        pilot.sleep(1000)
        pcall(pilot.wait.loading_done, 10000)
        dismiss_mission_modals(14)
      end
    end

    return {
      dailyBefore = daily_rec,
      weeklyBefore = weekly_rec,
      dailyAfter = count_receivable("Daily"),
      weeklyAfter = count_receivable("Weekly"),
      layersActiveAfter = pilot.state().layersActive == true,
    }
  end,
}
