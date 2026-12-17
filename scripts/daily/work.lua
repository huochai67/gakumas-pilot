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

local back_button = "Canvas/ContentArea/FooterRoot/FooterTransitionRoot/HorizontalLayout/BackButton"

local function return_to_work_top(work_type)
  -- The model can report Working several seconds before WorkSelect animates out.
  local next_back = pilot.time.monotonic_ms() + 3000
  local sent, blocker
  local arrived = ui.wait_until(function()
    local st = pilot.state()
    if st.loading or st.layersActive or st.errorSheetActive then return nil end
    if st.screenState == "WorkTop" then return true end
    if st.screenState ~= "WorkSelect" or sent or pilot.time.monotonic_ms() < next_back then return nil end

    local ok, result = ui.click(back_button, "(none)")
    if ok then
      sent, blocker = true, nil
    elseif ui.path_not_ready(result) then
      blocker = result.message
      next_back = pilot.time.monotonic_ms() + 750
    else
      error(work_type .. " 返回工作主页失败：" .. tostring(result.message or result.status))
    end
  end, 10000, "WorkTop")
  assert(arrived, work_type .. " 未返回工作主页 WorkTop" .. (blocker and "：" .. blocker or ""))
end

local function select_work(work)
  return_to_work_top(work.workType)
  local current = find_work(common.daily_state().works, work.workType)
  if work.state == "Completed" and current and current.state == "Acceptable" then
    return false -- WorkTop already collected this job.
  end
  assert(current and current.state == work.state, work.workType .. " 工作状态已变化，停止选择")
  local result = pilot.act.work_select({ work = work.workType })
  assert(ui.requested(result), work.workType .. " 选择工作失败：" .. tostring(result.message or result.status))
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
      options = require("lib.characters")("auto", "不指定（优先绝好调人物）"),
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
      local collected, reason = dialog.wait_result(function() return work_is(work.workType, "Acceptable") end)
      assert(collected, reason or "Work completion not verified: " .. work.workType)
    end
  end

  -- Entering WorkTop can settle jobs automatically before we select any.
  -- Count verified transitions for both automatic and manual collections.
  local refreshed = common.daily_state().works
  for _, work in ipairs(refreshed) do
    local before = find_work(works, work.workType)
    if before and before.state == "Completed" and work.state == "Acceptable" then
      finished = finished + 1
    end
  end

  for _, work in ipairs(refreshed) do
    if work.state == "Acceptable" then
      select_work(work)
      local target = work.workType
      assert(wait_screen("WorkSelect"), target .. " 未进入工作选择页")
      assert(work_is(target, "Acceptable"), target .. " 已不可派遣")
      local result = pilot.act.work_start({ durationIndex = duration, characterId = preferred })
      assert(ui.requested(result), target .. " 派遣失败：" .. tostring(result.message or result.status))
      local working, reason = dialog.wait_result(function() return work_is(target, "Working") end,
          12000, "WorkStartConfirmSheetPresenter")
      assert(working, target .. " 未核实派遣成功" .. (reason and "：" .. reason or ""))
      started = started + 1
    end
  end

  return { finished = finished, started = started, durationIndex = duration }
end

return M
