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
    local dismissed, reason = dialog.dismiss_rewards()
    if not dismissed then
      error((reason or "存在未处理的弹窗 " .. tostring(st.topLayer)) .. "，请先手动关闭；不会自动确认上次操作")
    end
    return pilot.state()
  end
  return st
end

-- Startup never owns an existing confirmation or battle. In particular, only
-- the submitter can verify and close a total result against its saved preview.
local function unowned_contest(st)
  local screen = st.screenState or st.screen
  if screen == "PvpRateBattleConfirm" or screen == "ContestPreparation"
      or screen == "ContestMatchResult" or screen == "ContestTotalResult" then
    return {
      ok = false, status = "unowned_contest", requiresHandoff = true, challenged = 0,
      reason = "已有竞技场操作（" .. screen .. "），缺少本次入场凭证，请手动处理",
    }
  end
end

function M.prepare_daily()
  local st = pilot.state()
  local pending = unowned_contest(st)
  if pending then return nil, pending end
  if st.errorSheetActive then
    pilot.recover()
    st = pilot.state()
  end
  if st.loading then st = assert(ui.wait_until(ready, 15000), "Game is still loading") end
  pending = unowned_contest(st)
  if pending then return nil, pending end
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
    pending = unowned_contest(st)
    if pending then return nil, pending end
  end
  if st.layersActive then
    st = clear_rewards(st)
    pending = unowned_contest(st)
    if pending then return nil, pending end
  end
  return st
end

function M.ensure_ready()
  local st, pending = M.prepare_daily()
  if pending then error(pending.reason) end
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
---@param opts? {recoverError?: boolean, timeoutMs?: integer}
---@return GameSnapshot
function M.goto_screen(target, opts)
  assert(type(target) == "string" and target ~= "", "Expected a screen name")
  local function arrived(st)
    -- HomeTop's PvP tab also reports the "pvp" alias.
    if target == "PvpRateTop" then return st.screenState == target end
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
  local recovered = false
  st = assert(ui.wait_until(function()
    local current = pilot.state()
    if opts and opts.recoverError and current.errorSheetActive then
      if not recovered then
        recovered = true
        pilot.recover()
      end
      return
    end
    if not current.loading and arrived(current) then return current end
  end, opts and opts.timeoutMs or 12000), "Did not reach " .. target)
  st = clear_rewards(st)
  assert(arrived(st) and not st.loading, "Left " .. target .. " during navigation")
  return st
end

return M
