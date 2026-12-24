-- Shared policy for Open-GNRPA live exams and the read-only desktop preview.
local M = {}

M.preference = {
    key = "solverEffort",
    label = "思考强度",
    type = "select",
    section = "考试求解器",
    default = "auto",
    options = {
        { value = "auto", label = "自动" },
        { value = "fast", label = "快速" },
        { value = "balanced", label = "均衡" },
        { value = "deep", label = "深入" },
        { value = "max", label = "极致" },
    },
}

M.budget = {
    key = "solverBudgetMs",
    label = "自定义求解时间（毫秒）",
    type = "integer",
    section = "考试求解器",
    description = "0 表示按思考强度调整。设置 50 至 30000 毫秒可固定每次规划的时间预算。",
    default = 0, min = 0, max = 30000, step = 1,
}

local automatic = { lesson = "fast", midterm = "balanced", final = "deep", tower = "deep" }
local phases = { produce = { "lesson", "midterm", "final" }, tower = { "tower" } }

local function preference(value)
    if value == nil then return M.preference.default end
    for _, option in ipairs(M.preference.options) do
        if value == option.value then return value end
    end
    error("无效的思考强度：" .. tostring(value))
end

function M.resolve_phase(value, phase)
    local choice = preference(value)
    local preset = assert(automatic[phase], "未知考试阶段：" .. tostring(phase))
    return choice == "auto" and preset or choice
end

-- An explicit per-run effort supersedes a saved fixed time. An explicit
-- positive budget on the same run still takes priority. Never mutate either input.
function M.resolve(cfg, args)
    args = args or {}
    local choice, budget = cfg.solverEffort, cfg.solverBudgetMs
    if args.solverEffort ~= nil then
        choice, budget = args.solverEffort, nil
    end
    if args.solverBudgetMs ~= nil then budget = args.solverBudgetMs end
    if budget == nil then budget = M.budget.default end
    local ms = type(budget) == "number" and math.tointeger(budget)
    assert(ms and (ms == 0 or (ms >= 50 and ms <= M.budget.max)),
        "自定义求解时间须为 0 或 50 至 30000 的整数")
    return preference(choice), ms
end

function M.options(cfg, phase, args)
    local choice, ms = M.resolve(cfg, args)
    if ms > 0 then return { mode = "open-gnrpa", budgetMs = ms } end
    return {
        mode = "open-gnrpa",
        effort = M.resolve_phase(choice, phase),
        effortPhase = phase,
        -- The blind solver still receives its original fallback budget.
        budgetMs = phase == "tower" and 1500 or 350,
    }
end

function M.preview(snapshot)
    local scope = assert(phases[snapshot.scope], "未知求解场景：" .. tostring(snapshot.scope))
    local pilot = require("pilot")
    local estimates = {}
    for i, phase in ipairs(scope) do
        estimates[i] = pilot.solver.effort_estimate({
            effort = M.resolve_phase(snapshot.solverEffort, phase),
            effortPhase = phase,
        })
    end
    return estimates
end

return M
