local pilot = require("pilot")
local dialog = require("lib.dialog")
local ui = require("lib.ui")

local M = {}

local function ready()
  local st = pilot.state()
  if not st.loading then return st end
end

local function clear_rewards(st)
  if st.layersActive then
    if not dialog.dismiss_rewards() then
      error("存在未处理的弹窗 " .. tostring(st.topLayer) .. "，请先手动关闭；不会自动确认上次操作")
    end
    return pilot.state()
  end
  return st
end

function M.ensure_ready()
  local st = pilot.state()
  if st.errorSheetActive then
    pilot.recover()
    st = pilot.state()
  end
  if st.loading then st = assert(ui.wait_until(ready, 15000), "Game is still loading") end
  assert(not st.errorSheetActive, "Error sheet still active after recovery")
  if not st.screen or st.screen == "" then
    if ui.exists("StartButton") then
      local res = pilot.act.invoke_callback({ path = "Canvas/FullScreen/BackgroundAsset/StartButton" })
      assert(ui.requested(res), res.message)
      pilot.wait.event("logged_in", { timeout_ms = 30000 })
    end
    st = assert(ui.wait_until(function()
      local current = ready()
      if current and current.screen and current.screen ~= "" then return current end
    end, 15000), "No active screen")
  end
  st = clear_rewards(st)
  if st.screen == "ContestTotalResult" then
    local res = pilot.act.invoke_callback({ path = "ScreenHeaderFooterCanvas/ContentArea/MainButton" })
    assert(ui.requested(res), res.message)
    assert(dialog.wait_result(function(s) return s.screen == "pvp" end, 15000), "Contest result did not close")
    st = pilot.state()
  end
  return st
end

function M.leave_support_detail()
  assert(ui.click("BackButton"), "Could not leave support detail")
  return assert(ui.wait_until(function()
    local st = ready()
    if st and st.screen == "support" then return st end
  end, 10000), "Support list not reached after BackButton")
end

--- A dispatched navigation request alone is not arrival. Both bridge aliases
--- and literal ScreenState names are useful for new activities.
---@param target string
---@return GameSnapshot
function M.goto_screen(target)
  assert(type(target) == "string" and target ~= "", "Expected a screen name")
  local function arrived(st)
    return st.screen == target or st.screenState == target
  end
  local st = M.ensure_ready()
  if arrived(st) then return st end
  if st.screen == "support_detail" then
    st = M.leave_support_detail()
    if arrived(st) then return st end
  end
  local result = pilot.nav.goto_screen(target)
  assert(ui.requested(result), "Cannot navigate to " .. target .. ": " .. tostring(result.message))
  st = assert(ui.wait_until(function()
    local current = ready()
    if current and arrived(current) then return current end
  end, 12000), "Did not reach " .. target)
  st = clear_rewards(st)
  assert(arrived(st) and not st.loading, "Left " .. target .. " during navigation")
  return st
end

return M
