local pilot = require("pilot")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local ui = require("lib.ui")

local PICKER_EXECUTE = "Canvas/FrontUIContentArea/ButtonRoot/ExecuteButton"
local PICKER = "GuildRequestItemSelectOverlayPresenter"

local ITEM_KEYWORDS = {
  vocal = "ボーカル",
  dance = "ダンス",
  visual = "ビジュアル",
}

local M = {
  id = "daily.club",
  name = "社团求助与捐赠",
  description = "领取已完成募集、选择指定募集物品发起新求助，并自动捐赠社团成员",
  configSchema = {
    {
      key = "requestItem",
      label = "募集物品选择",
      type = "select",
      section = "社团募集",
      description = "发起新募集时在物品选择弹窗中自动选中的道具；选「自定义关键词」时使用下方输入项匹配。",
      default = "auto",
      options = {
        { value = "auto", label = "默认选中（不切换）" },
        { value = "vocal", label = "Vocal 笔记 (ボーカル)" },
        { value = "dance", label = "Dance 笔记 (ダンス)" },
        { value = "visual", label = "Visual 笔记 (ビジュアル)" },
        { value = "custom", label = "自定义物品名 / ID" },
      },
    },
    {
      key = "customRequestItem",
      label = "自定义募集物品名或 ID",
      type = "string",
      section = "社团募集",
      description = "仅当「募集物品选择」为「自定义物品名 / ID」时生效，支持商品名关键词或 ItemId 匹配。",
      placeholder = "例如：ボーカルレッスンノート 或道具 ID…",
      default = "",
    },
    {
      key = "donateEnabled",
      label = "自动捐赠社团成员请求",
      type = "boolean",
      section = "社团捐赠",
      default = true,
    },
  },
}

local function resolve_request_target(cfg)
  local mode = tostring(cfg.requestItem or "auto")
  if mode == "auto" or mode == "" then
    return nil
  end
  if mode == "custom" then
    local custom = tostring(cfg.customRequestItem or ""):gsub("^%s+", ""):gsub("%s+$", "")
    assert(custom ~= "", "Missing custom club request item")
    return custom
  end
  return ITEM_KEYWORDS[mode] or mode
end

local function request_item(target)
  local result = pilot.act.club_request()
  if not ui.requested(result) then return false end
  if not ui.wait_until(function()
    local st = pilot.state()
    return not st.loading and st.layersActive and st.topLayer == PICKER
  end, 5000, "club request picker") then return false end

  local selected
  if target then
    local selection = pilot.act.club_select_item({ name = target, itemId = target })
    if not ui.requested(selection) then
      pilot.warn("Cannot select club request item: " .. tostring(selection.message))
      return false
    end
    selected = ui.wait_until(function()
      for _, item in ipairs(pilot.read.club_state().requestItems) do
        if item.selected and (item.itemId:lower():find(target:lower(), 1, true)
            or item.name:lower():find(target:lower(), 1, true)) then return item.itemId end
      end
    end, 3000, "selected club item")
    if not selected then return false end
  end

  if not ui.click(PICKER_EXECUTE, PICKER) then return false, selected end
  if not ui.wait_until(function()
    local st = pilot.state()
    return not st.loading and st.topLayer ~= PICKER
  end, 5000, "club picker exit") then return false, selected end
  local active = dialog.wait_result(function()
    return pilot.read.club_state().requestActive
  end, 10000, "GuildRequestItemConfirmSheetPresenter")
  return active == true, selected
end

M.run = function(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
  nav.goto_screen("guild")
  local club = pilot.read.club_state()
  if not club.inClub then return { skipped = true } end

  local received, requested, selected_item, donated = false, false, nil, 0
  if club.requestReceivable then
    local result = pilot.act.club_receive()
    received = ui.requested(result) and dialog.wait_result(function()
      local current = pilot.read.club_state()
      return current.inClub and current.requestReceivable == false
    end) == true
    if received then club = pilot.read.club_state() end
  end

  if not club.requestReceivable and club.requestActive == false then
    requested, selected_item = request_item(resolve_request_target(cfg))
  end

  if cfg.donateEnabled ~= false and not pilot.state().layersActive then
    local remaining = pilot.read.club_state().remainingDonations
    for _ = 1, remaining do
      local st = pilot.state()
      if st.screen ~= "guild" or st.loading or st.layersActive then break end
      local result = pilot.act.club_donate()
      if not ui.requested(result) then break end
      local updated = dialog.wait_result(function()
        local current = pilot.read.club_state()
        if current.inClub and current.remainingDonations == remaining - 1 then return current end
      end, 10000, "GuildDonationItemSheetPresenter")
      if not updated then break end
      donated = donated + 1
      remaining = updated.remainingDonations
    end
  end

  return {
    received = received,
    requested = requested,
    selectedItem = selected_item,
    requestActive = pilot.read.club_state().requestActive,
    donated = donated,
  }
end

return M
