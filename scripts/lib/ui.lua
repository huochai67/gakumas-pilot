local pilot = require("pilot")

local M = {}

--- Check immediately, then wake on game transitions. Poll as well: model and
--- layout changes don't necessarily emit events. Predicate errors propagate.
---@generic T
---@param predicate fun():T?
---@param timeout_ms? integer
---@param description? string
---@return T?
function M.wait_until(predicate, timeout_ms, description)
  local deadline = pilot.time.monotonic_ms() + (timeout_ms or 10000)
  while true do
    local value = predicate()
    if value then return value end
    local remaining = deadline - pilot.time.monotonic_ms()
    if remaining <= 0 then
      if description then pilot.warn("Timed out waiting for " .. description) end
      return nil
    end
    pilot.wait.change(math.min(250, remaining))
  end
end

--- Delivery is not evidence that the game accepted a transaction.
function M.requested(result)
  return result.status == "requested" or result.status == "completed"
end

-- PathInput checks the active hierarchy and overlay before dispatching input.
-- Only for non-spending transitions, after rechecking the foreground each time.
function M.path_not_ready(result)
  local message = result.message or ""
  if result.status == "blocked" then
    return message:find("^blocked: CanvasGroup%(") ~= nil or message:find("^blocked: CampusBlocking%(") ~= nil
      or message:find("^blocked: GraphicRaycaster%(") ~= nil or message == "blocked: LoadingManager"
      or message:find("^blocked: disabled ") ~= nil
  end
  return result.status == "unavailable"
    and (message:find("^not found: ") ~= nil or message:find("^inactive: ") ~= nil)
end

---@param path string
---@param expected_layer? string
---@return boolean, ActionResult
function M.click(path, expected_layer)
  local result = pilot.act.click_path({ path = path, expectedLayer = expected_layer })
  return M.requested(result), result
end

local function active_match(pattern)
  -- find matches node names, not paths. Check path suffixes locally.
  local name = pattern:match("[^/]+$")
  assert(name, "expected a nonempty node name or path")
  for _, node in ipairs(pilot.read.find({ pattern = name }).matches) do
    if node.active and (name == pattern or ("/" .. node.path):sub(-#pattern - 1) == "/" .. pattern) then
      return node
    end
  end
end

function M.exists(pattern)
  return active_match(pattern) ~= nil
end

---@param pattern string
---@param timeout_ms? integer
---@return LayoutNode?
function M.wait_for(pattern, timeout_ms)
  return M.wait_until(function() return active_match(pattern) end, timeout_ms, timeout_ms ~= 0 and pattern)
end

--- Resolve a visible label to its nearest button. Never pick one of several
--- equally labelled buttons on behalf of the caller.
function M.click_text(text)
  assert(type(text) == "string" and text ~= "", "expected nonempty label")
  local nodes = pilot.read.layout().nodes
  local buttons = {}
  for _, node in ipairs(nodes) do
    if node.active and node.clickable then
      -- Two active siblings can have identical paths. A path click cannot disambiguate them.
      buttons[node.path] = buttons[node.path] == nil and node.interactable ~= false
    end
  end
  local target
  for _, node in ipairs(nodes) do
    if node.active and node.text == text then
      local path = node.path
      while path and buttons[path] == nil do path = path:match("^(.*)/[^/]+$") end
      if path then
        if not buttons[path] or (target and target ~= path) then return false end
        target = path
      end
    end
  end
  if not target then return false end
  return M.click(target)
end

return M
