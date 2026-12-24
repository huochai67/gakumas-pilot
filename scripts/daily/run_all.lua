local pilot = require("pilot")
local nav = require("lib.nav")

local ALL_STEPS = {
  { value = "daily.activity_fee", label = "收取活动费" },
  { value = "daily.work", label = "外出工作" },
  { value = "daily.gifts", label = "领取礼物箱" },
  { value = "daily.shop", label = "商店采购" },
  { value = "daily.contest", label = "竞技场" },
  { value = "daily.club", label = "社团求助与捐赠" },
  { value = "daily.support", label = "支援卡强化" },
  { value = "daily.capsule", label = "硬币扭蛋机" },
  { value = "daily.missions", label = "领取任务奖励" },
}

local DEFAULT_STEPS = {
  "daily.activity_fee",
  "daily.work",
  "daily.gifts",
  "daily.shop",
  "daily.contest",
  "daily.club",
  "daily.support",
  "daily.missions",
}

local M = {
  id = "daily.run_all",
  name = "一键日常",
  description = "按顺序执行日常模块；普通异常会尝试恢复，竞技场未核实或需人工处理时停止",
  configSchema = {
    {
      key = "enabledSteps",
      label = "日常步骤",
      type = "multiselect",
      section = "步骤编排",
      description = "按列表顺序运行选中的任务。",
      default = DEFAULT_STEPS,
      options = ALL_STEPS,
    },
    {
      key = "runCapsule",
      label = "始终抽取硬币扭蛋（旧设置）",
      type = "boolean",
      section = "步骤编排",
      description = "开启时会忽略上方的扭蛋选项。关闭并保存后，只按上方选择执行。",
      default = false,
    },
    {
      key = "returnHomeAfter",
      label = "全部完成后返回主页",
      type = "boolean",
      section = "收尾行为",
      default = true,
    },
  },
}

local function list_has(list, target)
  for _, v in ipairs(list or {}) do
    if v == target then return true end
  end
  return false
end

local function stop(summary, name, result)
  local reason = result.reason or result.error or result.message or "步骤未完成"
  summary[name] = { ok = false, error = reason, result = result }
  summary.ok = false
  summary.status = result.status or "failed"
  summary.requiresHandoff = result.requiresHandoff == true
  summary.reason = reason
  pilot.warn("停止日常：" .. name .. ": " .. reason)
  return summary
end

-- The desktop preview and execution must agree, including older saved settings.
function M.plan(cfg)
  local enabled = cfg.enabledSteps or DEFAULT_STEPS
  local steps = pilot.config.array()
  for _, s in ipairs(ALL_STEPS) do
    local want = list_has(enabled, s.value)
    if s.value == "daily.capsule" and cfg.runCapsule == true then
      want = true
    end
    if want then
      table.insert(steps, s.value)
    end
  end
  return steps
end

M.run = function(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
  local _, pending = nav.prepare_daily()
  if pending then return stop({}, "daily.contest", pending) end

  local summary = {}
  for _, mod_name in ipairs(M.plan(cfg)) do
    local mod = require(mod_name)
    pilot.log("=== Running " .. (mod.name or mod_name) .. " ===")
    local ok, res = pcall(mod.run, { args = {}, script = mod_name })
    if ok then
      if type(res) == "table" and (res.ok == false or res.requiresHandoff == true) then
        return stop(summary, mod_name, res)
      end
      summary[mod_name] = { ok = true, result = res }
    else
      pilot.wait.change(0) -- Propagate cancellation before starting recovery.
      if mod_name == "daily.contest" then
        -- Never send an escaped contest exception through communication retry.
        return stop(summary, mod_name, {
          ok = false, status = "interrupted", requiresHandoff = true, reason = tostring(res),
        })
      end
      pilot.warn("Step " .. mod_name .. " failed: " .. tostring(res))
      summary[mod_name] = { ok = false, error = tostring(res) }
      local recovered, err = pcall(pilot.recover)
      if not recovered then
        pilot.wait.change(0)
        pilot.warn("Daily recovery failed: " .. tostring(err))
      end
    end
  end
  if cfg.returnHomeAfter ~= false then
    local ok, err = pcall(nav.goto_screen, "home")
    if not ok then
      pilot.wait.change(0)
      pilot.warn("Could not return home: " .. tostring(err))
      summary.returnHome = { ok = false, error = tostring(err) }
    end
  end
  pilot.log("=== Daily routine complete ===")
  return summary
end

return M
