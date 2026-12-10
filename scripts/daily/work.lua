local pilot = require("pilot")
local common = require("lib.common")

local function find_work(works, work_type)
  for _, w in ipairs(works or {}) do
    if w.workType == work_type then
      return w
    end
  end
  return nil
end

local function wait_work_state(work_type, want_state, timeout_ms)
  local elapsed = 0
  while elapsed < (timeout_ms or 10000) do
    local st = pilot.state()
    if st.loading then
      pcall(pilot.wait.loading_done, 8000)
    end
    local d = pilot.read.daily_state()
    local w = find_work(d.works, work_type)
    if w and w.state == want_state then
      return true, w
    end
    pilot.sleep(400)
    elapsed = elapsed + 400
  end
  return false, nil
end

local function dismiss_work_overlay_or_sheet()
  local st = pilot.state()
  if not st.layersActive then
    return false
  end
  local layer = tostring(st.topLayer or "")
  if layer:find("WorkStartConfirm") then
    return false
  end
  -- WorkResultOverlayPresenter & other overlays are NOT SheetPresenters, so sheet_close() ignores them!
  if layer:find("Overlay") or layer:find("Result") then
    local lay = pilot.read.layout()
    for _, n in ipairs((lay and lay.nodes) or {}) do
      if n.active and n.clickable and type(n.path) == "string" then
        local nm = tostring(n.name or "")
        if nm:find("CloseButton") or nm:find("NextButton") or nm:find("ExecuteButton")
          or nm:find("MainButton") or nm:find("OkButton") or nm:find("BackgroundTap")
          or nm:find("TapArea") then
          pilot.log("[work] dismissing overlay " .. layer .. " -> " .. n.path)
          pilot.act.click_path({ path = n.path })
          pilot.sleep(600)
          return true
        end
      end
    end
    pilot.log("[work] tapping overlay " .. layer .. " fallback")
    pilot.act.tap_at({ x = 0.5, y = 0.85 })
    pilot.sleep(600)
    return true
  end
  pilot.act.sheet_close()
  pilot.sleep(450)
  return true
end

local function ensure_work_top(timeout_ms)
  local elapsed = 0
  while elapsed < (timeout_ms or 12000) do
    local st = pilot.state()
    if st.loading then
      pcall(pilot.wait.loading_done, 8000)
    elseif st.layersActive and st.topLayer and not tostring(st.topLayer):find("WorkStartConfirm") then
      dismiss_work_overlay_or_sheet()
    elseif st.screenState == "WorkTop" and not st.layersActive then
      return true
    elseif st.screenState == "WorkSelect" then
      pilot.act.click_path({ path = "Canvas/ContentArea/FooterRoot/FooterTransitionRoot/HorizontalLayout/BackButton" })
      pilot.sleep(700)
    else
      local f = pilot.read.find({ pattern = "WorkTopScreen" })
      if f and f.matches then
        for _, m in ipairs(f.matches) do
          if m.active then return true end
        end
      end
      pilot.sleep(350)
    end
    elapsed = elapsed + 350
  end
  return false
end

local function confirm_work_start_sheet(work_type)
  local sheet_seen_once = false
  local clicks = 0
  for _ = 1, 14 do
    pilot.sleep(350)
    local cur = find_work((pilot.read.daily_state() or {}).works, work_type)
    if cur and cur.state == "Working" then
      return true
    end
    local st = pilot.state()
    if st.loading then
      pcall(pilot.wait.loading_done, 8000)
    elseif st.layersActive then
      local layer = tostring(st.topLayer or "")
      if layer:find("WorkStartConfirm") or layer:find("Confirm") or layer:find("SheetPresenter") then
        if not sheet_seen_once then
          -- Let the confirm sheet open-transition animation finish so ExecuteButton is interactable!
          sheet_seen_once = true
          pilot.sleep(550)
        end
        if clicks < 4 then
          clicks = clicks + 1
          local r = pilot.act.click_path({
            path = "Canvas/UIContentArea/SheetMoveRoot/SheetRoot/Buttons/ExecuteButton"
          })
          local msg = tostring(r and r.message or "")
          pilot.log(string.format("[work] confirm %s click #%d -> %s", layer, clicks, msg))
          if not msg:find("clicked") then
            pilot.act.sheet_confirm()
          end
          pilot.sleep(800)
          pcall(pilot.wait.loading_done, 10000)
        end
      end
    elseif clicks > 0 then
      -- Confirm sheet closed after clicking; check state on next poll
      pilot.sleep(400)
    end
  end
  local final = find_work((pilot.read.daily_state() or {}).works, work_type)
  return final ~= nil and final.state == "Working"
end

local M = {
  id = "daily.work",
  name = "外出工作收发",
  description = "自动收取已完成的外出工作并按偏好人物与设定时长重新派遣（未选择偏好人物时优先选择绝好调人物）",
  configSchema = {
    {
      key = "preferredCharacter",
      label = "偏好派遣人物",
      type = "select",
      section = "人物选择",
      description = "未选择偏好人物时优先选择绝好调人物；若偏好人物已在执行另一项外出，也将自动优先选择绝好调人物。",
      default = "auto",
      options = {
        { value = "auto", label = "不指定（优先绝好调人物）" },
        { value = "hski", label = "花海 咲季 (hski)" },
        { value = "ttmr", label = "月村 手毬 (ttmr)" },
        { value = "fktn", label = "藤田 ことね (fktn)" },
        { value = "amao", label = "有村 麻央 (amao)" },
        { value = "kllj", label = "葛城 リーリヤ (kllj)" },
        { value = "kcna", label = "倉本 千奈 (kcna)" },
        { value = "ssmk", label = "紫雲 清夏 (ssmk)" },
        { value = "shro", label = "篠澤 広 (shro)" },
        { value = "hrnm", label = "姫崎 莉波 (hrnm)" },
        { value = "hume", label = "花海 佑芽 (hume)" },
        { value = "jsna", label = "十王 星南 (jsna)" },
        { value = "hmsz", label = "秦谷 美鈴 (hmsz)" },
        { value = "atbm", label = "雨夜 燕 (atbm)" },
        { value = "hkne", label = "氷渡 香名江 (hkne)" },
      },
    },
    {
      key = "durationMode",
      label = "派遣时长档位",
      type = "select",
      section = "外出设置",
      description = "auto 会根据当前本地时段自动选择最合适的时长档位。",
      default = "auto",
      options = {
        { value = "auto", label = "按时段自动选择 (推荐)" },
        { value = "0", label = "第 1 档 (4 小时)" },
        { value = "1", label = "第 2 档 (8 小时)" },
        { value = "2", label = "第 3 档 (12 小时)" },
      },
    },
  },
}

M.run = function(ctx)
    local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
    local pref_char = tostring(cfg.characterId or cfg.preferredCharacter or "auto")
    if pref_char == "auto" then pref_char = "" end
    common.goto_screen("home")
    local d = pilot.read.daily_state()
    local works = d.works or {}
    local finished = 0
    local started = 0
    local duration_idx = tonumber(cfg.durationIndex)
    if duration_idx == nil then
      if cfg.durationMode and cfg.durationMode ~= "auto" then
        duration_idx = tonumber(cfg.durationMode)
      end
    end
    if duration_idx == nil then
      duration_idx = common.pick_work_duration_index()
    end

    local need_work_screen = false
    for _, w in ipairs(works) do
      if w.state == "Completed" or w.state == "Acceptable" then
        need_work_screen = true
      end
    end
    if not need_work_screen then
      pilot.log("All outings are currently in progress.")
      return { skipped = true }
    end

    common.goto_screen("work")
    pilot.sleep(600)

    -- 1. Finish all completed outings first, verifying state transitions out of Completed.
    for _, w in ipairs(works) do
      if w.state == "Completed" then
        ensure_work_top(10000)
        pilot.log("Finishing completed work: " .. tostring(w.workType))
        local sel = pilot.act.work_select({ work = w.workType })
        local sel_msg = tostring(sel and sel.message or "")
        if sel_msg:find("work_selected") then
          pilot.sleep(900)
          pcall(pilot.wait.loading_done, 10000)
          for _ = 1, 6 do
            if not dismiss_work_overlay_or_sheet() then break end
          end
          common.close_modals(3)
          wait_work_state(w.workType, "Acceptable", 8000)
          finished = finished + 1
        else
          pilot.warn("work_select failed for completed " .. tostring(w.workType) .. ": " .. sel_msg)
        end
      end
    end

    -- 2. Refresh and start each Acceptable outing cleanly (never fire work_start twice!).
    d = pilot.read.daily_state()
    for _, w in ipairs(d.works or {}) do
      if w.state == "Acceptable" then
        -- Re-verify live state before selecting so we never double-start an already-Working outing.
        local live = find_work((pilot.read.daily_state() or {}).works, w.workType)
        if not live or live.state ~= "Acceptable" then
          pilot.log("Skipping " .. tostring(w.workType) .. " (already " .. tostring(live and live.state) .. ")")
        else
          if not ensure_work_top(10000) then
            pilot.warn("Could not return to WorkTop before starting " .. tostring(w.workType))
          else
            pilot.log("Starting work: " .. tostring(w.workType) .. " durationIndex=" .. tostring(duration_idx))

            local sel = pilot.act.work_select({ work = w.workType })
            local sel_msg = tostring(sel and sel.message or "")
            if not sel_msg:find("work_selected") then
              pilot.sleep(800)
              ensure_work_top(5000)
              sel = pilot.act.work_select({ work = w.workType })
              sel_msg = tostring(sel and sel.message or "")
            end

            if not sel_msg:find("work_selected") then
              pilot.warn("work_select failed for " .. tostring(w.workType) .. ": " .. sel_msg .. "; skipping work_start")
            else
              -- Wait for WorkSelect screen to settle, then invoke work_start strictly ONCE.
              pilot.sleep(700)
              pilot.wait.loading_done(10000)
              local ws = pilot.act.work_start({ durationIndex = duration_idx, characterId = pref_char })
              local ws_msg = tostring(ws and ws.message or "")
              pilot.log("work_start -> " .. ws_msg)
              if not ws_msg:find("work_started") then
                pilot.warn("work_start returned: " .. ws_msg)
              else
                confirm_work_start_sheet(w.workType)
                -- Wait for server to confirm Working before closing any trailing modal or moving to next outing!
                pilot.sleep(600)
                local ok_working = wait_work_state(w.workType, "Working", 12000)
                pilot.log("Work " .. tostring(w.workType) .. " Working=" .. tostring(ok_working))
                if ok_working then
                  started = started + 1
                end
                pilot.sleep(500)
                common.close_modals(3)
              end
            end
          end
        end
      end
    end

    return { finished = finished, started = started, durationIndex = duration_idx }
end

return M
