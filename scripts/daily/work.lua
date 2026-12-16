local pilot = require("pilot")
local common = require("lib.common")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local ui = require("lib.ui")

local function find_work(works, work_type)
  for _, w in ipairs(works or {}) do
    if w.workType == work_type then
      return w
    end
  end
  return nil
end

local function work_is(work_type, state)
  local work = find_work(common.daily_state().works, work_type)
  return work and work.state == state
end

local function wait_screen(name)
  return ui.wait_until(function()
    local st = pilot.state()
    return not st.loading and not st.layersActive and st.screenState == name
  end, 10000, name)
end

local function select_work(work)
  local st = pilot.state()
  if st.screenState == "WorkSelect" and not st.loading and not st.layersActive then
    if not ui.click("Canvas/ContentArea/FooterRoot/FooterTransitionRoot/HorizontalLayout/BackButton") then
      return false
    end
  end
  if not wait_screen("WorkTop") or not work_is(work.workType, work.state) then return false end
  local result = pilot.act.work_select({ work = work.workType })
  if not ui.requested(result) then
    pilot.warn("Cannot select " .. work.workType .. ": " .. tostring(result.message))
    return false
  end
  return true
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
  local preferred = tostring(cfg.characterId or cfg.preferredCharacter or "auto")
  if preferred == "auto" then preferred = "" end
  local duration = tonumber(cfg.durationIndex) or tonumber(cfg.durationMode) or common.pick_work_duration_index()
  assert(duration == 0 or duration == 1 or duration == 2, "Invalid work duration index")

  nav.goto_screen("home")
  local works = common.daily_state().works
  local needed = false
  for _, work in ipairs(works) do
    if work.state == "Completed" or work.state == "Acceptable" then needed = true end
  end
  if not needed then return { skipped = true } end

  nav.goto_screen("work")
  local finished, started = 0, 0
  for _, work in ipairs(works) do
    if work.state == "Completed" and select_work(work) then
      if not dialog.wait_result(function() return work_is(work.workType, "Acceptable") end) then
        error("Work completion not verified: " .. work.workType)
      end
      finished = finished + 1
    end
  end

  -- Refresh after collecting all completed outings so every character is
  -- available for preference selection. Never submit work_start twice.
  for _, work in ipairs(common.daily_state().works) do
    if work.state == "Acceptable" and select_work(work) then
      assert(wait_screen("WorkSelect"), "Work selection screen did not open")
      if work_is(work.workType, "Acceptable") then
        local result = pilot.act.work_start({ durationIndex = duration, characterId = preferred })
        assert(ui.requested(result), result.message)
        if not dialog.wait_result(function() return work_is(work.workType, "Working") end,
            12000, "WorkStartConfirmSheetPresenter") then
          error("Work start not verified: " .. work.workType)
        end
        started = started + 1
      end
    end
  end

  return { finished = finished, started = started, durationIndex = duration }
end

return M
