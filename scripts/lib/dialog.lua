local pilot = require("pilot")
local ui = require("lib.ui")

local M = {}

-- Only known receipts can use Execute when they have no Cancel button.
local reward_sheets = {
  HomeMoneyReceivedSheetPresenter = true,
  HomeFriendCoinReceivedSheetPresenter = true,
  MissionReceiveResultSheetPresenter = true,
  MissionReceiveStoryEventResultSheetPresenter = true,
  MissionSpecialReceiveResultSheetPresenter = true,
  PresentReceiveResultSheetPresenter = true,
  WorkResultSheetPresenter = true,
  GuildDonationReceiveSheetPresenter = true,
  ContestResultRateRewardSheetPresenter = true,
  ShopPurchaseResultSheetPresenter = true,
  ExchangeTicketRewardSheetPresenter = true,
}

local background = "Canvas/FullScreen/BackgroundRoot/BackgroundTap"
local overlay_paths = {
  MissionReceiveRewardOverlayPresenter = { "Canvas/UIContentArea/CloseButton", "CloseButton", background },
  -- FrontButton belongs to the entrance animation. The settled receipt owns BackgroundTap.
  ContestMatchResultAllSkipOverlayPresenter = { background },
}

-- Allow the open animation to finish, but never follow a layer switch. The
-- bridge rechecks the exact foreground presenter atomically with delivery.
---@param expected_layer string
---@param guards? table
---@return boolean, ActionResult?
function M.confirm(expected_layer, guards)
  assert(type(expected_layer) == "string" and expected_layer ~= "", "expected a sheet presenter")
  local ready = ui.wait_until(function()
    local st = pilot.state()
    if not st.layersActive or st.topLayer ~= expected_layer then return "changed" end
    if not st.loading and st.sheetReady ~= false then return "ready" end
  end, 2500, expected_layer)
  if ready ~= "ready" then return false end
  local params = { expectedLayer = expected_layer }
  for k, v in pairs(guards or {}) do
    assert(k ~= "expectedLayer", "layer guard cannot be overridden")
    params[k] = v
  end
  local result = pilot.act.sheet_confirm(params)
  return ui.requested(result), result
end

local function close_reward(layer)
  if reward_sheets[layer] then
    local result = pilot.act.sheet_close({ expectedLayer = layer })
    -- A one-button receipt has no Cancel control. This fallback is confined
    -- to the allowlist and only runs when no input could have been delivered.
    if result.status == "unavailable" then return M.confirm(layer) end
    return ui.requested(result), result
  end
  local paths = overlay_paths[layer]
  if not paths then return false end
  for i, path in ipairs(paths) do
    local ok, result = ui.click(path, layer)
    if ok then return true end
    if result.status ~= "unavailable" or i == #paths then return false, result end
  end
end

--- Wait for a verified model transition and drain chained result popups.
--- A specified confirmation may be submitted at most once. An unknown modal
--- or a rejected action stops the sequence without clicking through it.
---@generic T
---@param predicate fun(state: GameSnapshot): T?
---@param timeout_ms? integer
---@param confirm_layer? string
---@param guards? table
---@return T?, string? reason
function M.wait_result(predicate, timeout_ms, confirm_layer, guards)
  local closing, quiet_since, value, reason
  local can_confirm = confirm_layer ~= nil
  local done = ui.wait_until(function()
    local st = pilot.state()
    if st.loading then
      quiet_since = nil
    elseif st.layersActive then
      quiet_since = nil
      local layer = st.topLayer
      if not layer or layer == "" then return "blocked" end
      -- Each outing plays its own animation before the receipt. Two receipts
      -- can follow one another without ever exposing an empty layer stack.
      if layer == "WorkResultOverlayPresenter" then
        if closing == "WorkResultSheetPresenter" then closing = nil end
        reason = "等待外出工作结算动画结束"
        return nil
      end
      if layer == closing then return nil end
      if (reward_sheets[layer] or layer == confirm_layer) and st.sheetReady == false then
        reason = layer .. " 尚不可交互"
        return nil
      end
      reason = nil
      if layer == confirm_layer then
        if not can_confirm then return "blocked" end
        local sent, result = M.confirm(layer, guards)
        if not sent then
          reason = layer .. ": " .. (result and (result.message or result.status) or "确认窗已变化或未就绪")
          return "blocked"
        end
      else
        local sent, result = close_reward(layer)
        if not sent then
          reason = "无法关闭前景弹窗：" .. layer .. (result and result.message and "：" .. result.message or "")
          if overlay_paths[layer] and result and ui.path_not_ready(result) then return nil end
          pilot.warn(reason)
          return "blocked"
        end
      end
      can_confirm = false
      closing = layer
      reason = "等待弹窗关闭：" .. layer
    else
      closing, reason = nil, nil
      -- A transitioning presenter can briefly expose an empty list. Observe
      -- the model again after the quiet period before accepting that change.
      local now = pilot.time.monotonic_ms()
      if not quiet_since or now - quiet_since >= 500 then
        value = predicate(st)
        if value then can_confirm = false end
        if value and quiet_since then return "verified" end
        quiet_since = value and now or nil
      end
    end
  end, timeout_ms, "result and reward dialogs")
  if done == "verified" then return value end
  return nil, reason
end

function M.dismiss_rewards()
  local dismissed, reason = M.wait_result(function() return true end, 12000)
  return dismissed == true, reason
end

return M
