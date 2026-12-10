local pilot = require("pilot")
local common = require("lib.common")

local PICKER_EXECUTE = "Canvas/FrontUIContentArea/ButtonRoot/ExecuteButton"
local SHEET_EXECUTE = "SheetRoot/Buttons/ExecuteButton"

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

local function click_or_invoke(path)
  local r = pilot.act.click_path({ path = path })
  local msg = tostring(r and r.message or "")
  if msg:find("clicked") then
    return true, msg
  end
  local r2 = pilot.act.invoke_callback({ path = path })
  local msg2 = tostring(r2 and r2.message or "")
  return msg2:find("invoked") ~= nil, msg2
end

local function wait_club_request_active(timeout_ms)
  local elapsed = 0
  while elapsed < (timeout_ms or 10000) do
    local st = pilot.state()
    if st.loading then
      pcall(pilot.wait.loading_done, 8000)
    end
    local c = pilot.read.club_state()
    if c and c.requestActive then
      return true, c
    end
    pilot.sleep(400)
    elapsed = elapsed + 400
  end
  return false, pilot.read.club_state()
end

local function resolve_request_target(cfg)
  local mode = tostring(cfg.requestItem or "auto")
  if mode == "auto" or mode == "" then
    return nil
  end
  if mode == "custom" then
    local custom = tostring(cfg.customRequestItem or ""):gsub("^%s+", ""):gsub("%s+$", "")
    return custom ~= "" and custom or nil
  end
  return ITEM_KEYWORDS[mode] or mode
end

M.run = function(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
  common.goto_screen("guild")
  pilot.sleep(800)
  pilot.wait.loading_done(10000)
  common.close_modals(3)

  local club = pilot.read.club_state()
  if not club.inClub then
    pilot.log("Not in a club; skipping.")
    return { skipped = true }
  end

  local received = false
  local requested = false
  local selected_item = nil
  local donated = 0

  -- 1. Claim completed note request if receivable.
  if club.requestReceivable then
    pilot.log("Claiming completed club note request...")
    pilot.act.club_receive()
    pilot.sleep(800)
    pilot.wait.loading_done(10000)
    common.close_modals(4)
    received = true
    pilot.sleep(400)
    club = pilot.read.club_state()
  end

  -- 2. Start a new note request (open picker -> select configured item -> click picker 決定 -> confirm).
  if not club.requestActive then
    pilot.log("Starting a new club note request...")
    local req_res = pilot.act.club_request()
    pilot.log("club_request -> " .. tostring(req_res and req_res.message))

    -- Wait for GuildRequestItemSelectOverlayPresenter to open.
    local picker_open = false
    for _ = 1, 10 do
      pilot.sleep(300)
      local st = pilot.state()
      if st.layersActive and tostring(st.topLayer or ""):find("GuildRequestItemSelect") then
        picker_open = true
        break
      end
      local f = pilot.read.find({ pattern = "GuildRequestItemList" })
      if f and f.matches then
        for _, m in ipairs(f.matches) do
          if m.active then picker_open = true; break end
        end
      end
      if picker_open then break end
    end

    if not picker_open then
      pilot.warn("Club item picker overlay did not open; skipping request.")
    else
      local target = resolve_request_target(cfg)
      if target then
        local sel = pilot.act.club_select_item({ name = target, itemId = target })
        local sel_msg = tostring(sel and sel.message or "")
        pilot.log("club_select_item(" .. target .. ") -> " .. sel_msg)
        selected_item = sel_msg
        pilot.sleep(350)
      end

      -- Click picker 決定 (`Canvas/FrontUIContentArea/ButtonRoot/ExecuteButton`) ONCE.
      local ok_pick, pick_msg = click_or_invoke(PICKER_EXECUTE)
      pilot.log("picker ExecuteButton -> " .. tostring(pick_msg))

      if ok_pick then
        -- Wait for confirm sheet (`SheetRoot/Buttons/ExecuteButton`, never bare ExecuteButton!) and confirm.
        local confirmed = false
        for _ = 1, 10 do
          pilot.sleep(350)
          local st = pilot.state()
          local c_now = pilot.read.club_state()
          if c_now and c_now.requestActive then
            confirmed = true
            break
          end
          if st.layersActive and not tostring(st.topLayer or ""):find("GuildRequestItemSelect") then
            local ok_cf, cf_msg = click_or_invoke(SHEET_EXECUTE)
            pilot.log("confirm sheet ExecuteButton -> " .. tostring(cf_msg))
            if ok_cf then
              confirmed = true
              break
            end
          end
        end

        if not confirmed then
          -- Fallback: check if confirm sheet is active even if topLayer string matched picker.
          local f = pilot.read.find({ pattern = "SheetRoot/Buttons/ExecuteButton" })
          if f and f.matches then
            for _, m in ipairs(f.matches) do
              if m.active then
                click_or_invoke(SHEET_EXECUTE)
                break
              end
            end
          end
        end

        pilot.sleep(600)
        local ok_req = wait_club_request_active(10000)
        requested = ok_req
        pilot.log("Club requestActive=" .. tostring(ok_req))
        pilot.sleep(400)
        common.close_modals(3)
      end
    end
  end

  -- 3. Donate to club members (confirm donate sheet before closing any result popup).
  if cfg.donateEnabled ~= false then
    club = pilot.read.club_state()
    local rem = club.remainingDonations or 0
    for _ = 1, rem do
      local res = pilot.act.club_donate()
      local msg = res and res.message or ""
      if msg:find("NO_DONATABLE") or msg:find("LIMIT") then
        break
      end
      pilot.sleep(500)
      local st = pilot.state()
      if st.layersActive then
        click_or_invoke(SHEET_EXECUTE)
        pilot.sleep(600)
      end
      pilot.wait.loading_done(8000)
      common.close_modals(2)
      donated = donated + 1
    end
  end

  local final_club = pilot.read.club_state()
  return {
    received = received,
    requested = requested,
    selectedItem = selected_item,
    requestActive = final_club and final_club.requestActive or false,
    donated = donated,
  }
end

return M
