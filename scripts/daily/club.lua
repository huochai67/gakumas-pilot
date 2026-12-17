local pilot = require("pilot")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local ui = require("lib.ui")

local CONFIRM = "GuildRequestItemConfirmSheetPresenter"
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

local function require_sent(result)
  if not ui.requested(result) then error(result.message or result.status, 0) end
end

local function wait_picker(picker_id, item_id)
  local seen = picker_id
  return assert(ui.wait_until(function()
    local st = pilot.state()
    if st.loading then return end
    assert(st.screen == "guild" and not st.errorSheetActive, "社团界面已改变")
    if not st.layersActive and not seen then return end
    assert(st.topLayer == PICKER, "募集选物弹窗已改变：" .. tostring(st.topLayer))
    local club = pilot.read.club_state()
    if type(club.pickerId) ~= "number" then return end
    seen = seen or club.pickerId
    assert(seen == club.pickerId, "募集选物弹窗已更换")
    if not club.pickerReady then return end
    for _, item in ipairs(club.requestItems) do
      if item.selected and item.itemId ~= "" and item.itemId == club.selectedItemId
          and (not item_id or item.itemId == item_id) then return club end
    end
  end, 5000, "募集物品和确定按钮就绪"), "未能确认募集物品或按钮仍被遮挡")
end

local function request_item(target)
  require_sent(pilot.act.club_request())
  local picker = wait_picker()
  local selected = picker.selectedItemId
  if target then
    local key = target:lower()
    local match
    for _, item in ipairs(picker.requestItems) do
      if item.itemId:lower() == key or item.name:lower() == key then match = item; break end
      if not match and (item.itemId:lower():find(key, 1, true) or item.name:lower():find(key, 1, true)) then
        match = item
      end
    end
    assert(match and match.itemId ~= "", "找不到募集物品：" .. target)
    if selected ~= match.itemId then
      require_sent(pilot.act.club_select_item({ itemId = match.itemId, pickerId = picker.pickerId }))
      selected = wait_picker(picker.pickerId, match.itemId).selectedItemId
    end
  end

  -- Opening the confirmation and publishing the request are separate inputs.
  -- The picker can remain visible briefly while the confirmation closes.
  local guards = { itemId = selected, pickerId = picker.pickerId }
  require_sent(pilot.act.sheet_confirm({ expectedLayer = PICKER, itemId = selected, pickerId = picker.pickerId }))
  assert(ui.wait_until(function()
    local st = pilot.state()
    if st.loading then return end
    assert(st.screen == "guild" and not st.errorSheetActive, "募集确认界面已改变")
    if st.topLayer == PICKER then return end
    assert(st.topLayer == CONFIRM, "未找到募集确认弹窗：" .. tostring(st.topLayer))
    return st.sheetReady == true
  end, 5000, "募集确认弹窗"), "募集确认弹窗未就绪")
  local sent, reply = dialog.confirm(CONFIRM, guards)
  assert(sent, reply and reply.message or "募集确认弹窗已改变")
  local active = ui.wait_until(function()
    local st = pilot.state()
    if st.loading then return end
    assert(st.screen == "guild" and not st.errorSheetActive, "求助提交后社团界面已改变")
    if st.layersActive then
      assert(st.topLayer == PICKER or st.topLayer == CONFIRM, "求助后出现未知弹窗：" .. tostring(st.topLayer))
      return
    end
    local club = pilot.read.club_state()
    if club.inClub and club.requestActive and club.requestItemId == selected
        and (club.requestState == "Requesting" or club.requestState == "RequestingAndCanReceive") then return true end
  end, 10000, "社团求助生效")
  assert(active, "未核实募集物品 " .. selected .. "，请手动检查，不会重复提交")
  return selected
end

M.run = function(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
  nav.goto_screen("guild")
  local club = assert(ui.wait_until(function()
    local current = pilot.read.club_state()
    if not current.inClub or current.requestState then return current end
  end, 5000, "社团募集状态"), "无法读取社团募集状态，请检查游戏界面及游戏桥版本")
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
    local ok, item = pcall(function()
      assert(club.requestState == "CanRequest" and club.pickerReady ~= nil,
        "无法确认社团募集状态，请更新游戏桥并重启游戏")
      return request_item(resolve_request_target(cfg))
    end)
    if not ok then
      pilot.wait.change(0) -- Preserve cancellation before returning a handoff.
      -- A lost reply may follow a successful publication. Observe only;
      -- never issue another input to find out or continue into donations.
      local read, current = pcall(pilot.read.club_state)
      pilot.wait.change(0)
      local reason = "社团求助未完成：" .. tostring(item)
      pilot.warn(reason)
      return { ok = false, status = "request_unverified", reason = reason, requiresHandoff = true,
        received = received, requested = false, donated = 0,
        requestState = read and current and current.requestState or nil }
    end
    requested, selected_item = true, item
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
