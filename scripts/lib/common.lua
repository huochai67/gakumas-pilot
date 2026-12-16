local pilot = require("pilot")

local M = {}

function M.daily_state()
  local state = pilot.read.daily_state()
  if state.error and state.error ~= "" then error(state.error) end
  return state
end

--- Pick a duration that finishes before 23:00 or aligns with morning.
function M.pick_work_duration_index()
  local h = pilot.time.now_local().hour
  if h >= 19 or h < 5 then
    return 2 -- 12h overnight
  elseif h >= 15 then
    return 1 -- 8h
  else
    return 0 -- 4h
  end
end

return M
