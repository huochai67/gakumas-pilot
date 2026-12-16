local pilot = require("pilot")
local dialog = require("lib.dialog")
local ui = require("lib.ui")

local M = {}

function M.count_receivable(category)
  local count = 0
  for _, mission in ipairs(pilot.read.mission_list({ category = category }).items) do
    if mission.receivable then count = count + 1 end
  end
  return count
end

function M.daily_done(matches)
  local items = pilot.read.mission_list({ category = "Daily" }).items
  assert(#items > 0, "Cannot verify daily mission status")
  for _, mission in ipairs(items) do
    if (mission.receivable or mission.received) and matches(mission) then return true end
  end
  return false
end

local function tab_path(label)
  for _, node in ipairs(pilot.read.layout().nodes) do
    if node.active and node.text == label and node.path:find("CampusSimpleTabButtonGroup", 1, true) then
      return node.path:match("^(.-)/ScaleRoot/") or node.path:match("^(.-)/ButtonText$")
    end
  end
end

--- The receive button is shared between tabs. Resolve the visible label,
--- then require the bridge to verify the selected category on submission.
function M.receive(category, label)
  local function active()
    local st = pilot.state()
    return st.screen == "mission" and not st.loading and not st.layersActive
      and pilot.read.mission_list({ category = category }).activeCategory == category
  end
  if not active() then
    local path = ui.wait_until(function() return tab_path(label) end, 4000, label)
    if not path then return false end
    local st = pilot.state()
    if st.screen ~= "mission" or st.loading or st.layersActive then return false end
    local clicked, result = ui.click(path)
    if not clicked and result.status == "unavailable" then
      clicked = ui.requested(pilot.act.invoke_callback({ path = path }))
    end
    if not clicked or not ui.wait_until(active, 5000, "mission category " .. category) then return false end
  end
  local before = M.count_receivable(category)
  if before == 0 then return true end
  local res = pilot.act.mission_receive({ category = category })
  if not ui.requested(res) then
    pilot.warn("Could not submit " .. category .. " missions: " .. tostring(res.message))
    return false
  end
  return dialog.wait_result(function()
    return M.count_receivable(category) < before
  end, 12000) == true
end

return M
