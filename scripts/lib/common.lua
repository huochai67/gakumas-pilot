local pilot = require("pilot")

local M = {}

--- Ensure the game is logged in and recover from any active ErrorSheet.
function M.ensure_ready()
  local st = pilot.state()
  if st.errorSheetActive then
    pilot.recover()
    st = pilot.state()
  end
  if st.screen == "" or st.screen == nil then
    local found = pilot.read.find({ pattern = "StartButton" })
    if found and found.count and found.count > 0 then
      pilot.log("Title screen detected, clicking StartButton...")
      pilot.act.invoke_callback({ path = "Canvas/FullScreen/BackgroundAsset/StartButton" })
      pilot.wait.event("logged_in", { timeout_ms = 30000 })
    end
  end
  for _ = 1, 6 do
    st = pilot.state()
    if st.screen ~= "ContestTotalResult" then
      break
    end
    pilot.log("ContestTotalResult detected, clicking MainButton to return to PvP...")
    pilot.act.invoke_callback({ path = "ScreenHeaderFooterCanvas/ContentArea/MainButton" })
    pilot.sleep(1200)
    pilot.wait.loading_done(15000)
    M.close_modals(4)
  end
  pilot.wait.loading_done(15000)
  return pilot.state()
end

--- Safe screen navigation that respects deep sub-screen rules (e.g. support_detail -> BackButton).
function M.goto_screen(target)
  M.ensure_ready()
  local st = pilot.state()
  if st.screen == target then
    return st
  end
  if st.screen == "support_detail" and target == "home" then
    pilot.act.click_path({ path = "BackButton" })
    pilot.sleep(600)
    pilot.wait.loading_done(10000)
  end
  pilot.nav.goto_screen(target)
  local ok, next_st = pcall(pilot.wait.screen, target, 12000)
  if not ok then
    pilot.wait.loading_done(10000)
    return pilot.state()
  end
  return next_st
end

--- Close any trailing completion / notification modal safely via CancelButton first.
function M.close_modals(max_attempts)
  max_attempts = max_attempts or 4
  for _ = 1, max_attempts do
    local res = pilot.act.sheet_close()
    local msg = res and res.message or ""
    if msg == "NO_ACTIVE_SHEET" or msg == "" then
      break
    end
    pilot.sleep(350)
  end
end

--- Smart work duration selector (borrowed from MaaGakumasu):
--- picks 4h / 8h / 12h index (0=4h, 1=8h, 2=12h) to finish before 23:00 or align with morning.
function M.pick_work_duration_index()
  local now = pilot.time.now_local()
  local h = now.hour
  if h >= 19 or h < 5 then
    return 2 -- 12h overnight
  elseif h >= 15 then
    return 1 -- 8h
  else
    return 0 -- 4h
  end
end

return M
