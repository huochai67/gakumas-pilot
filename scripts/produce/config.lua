-- 0-LLM Produce & Exam strategy configuration.
-- Edit freely in the GUI Lua editor; changes take effect immediately on next run.

local pilot = require("pilot")

local M = {}

M.namespace = "produce.run"

M.schema = {
    {
        key = "scenario",
        label = "目标培育剧本",
        type = "select",
        section = "考试求解器",
        description = "选择 auto 将自动根据当前进行中的培育识别初 / N.I.A / H.I.F 预设参数。",
        default = "auto",
        options = {
            { value = "auto", label = "自动识别" },
            { value = "hajime", label = "初 (Hajime)" },
            { value = "nia", label = "N.I.A" },
            { value = "hif", label = "H.I.F" },
        },
    },
    {
        key = "solverMode",
        label = "考试求解器后端",
        type = "select",
        section = "考试求解器",
        description = "open-gnrpa 直接读取全知牌库与随机态，开局一次性求解并 0ms 回放；seedlock-fast 为盲扫种子锁。",
        default = "open-gnrpa",
        options = {
            { value = "open-gnrpa", label = "Open-GNRPA (推荐)" },
            { value = "seedlock-fast", label = "Seedlock Fast" },
            { value = "ismcts", label = "ISMCTS" },
        },
    },
    {
        key = "solverBudgetMs",
        label = "求解时间预算 (ms)",
        type = "integer",
        section = "考试求解器",
        description = "12 回合 N.I.A / H.I.F 建议 1200-1500ms 以解锁 Level 3 GNRPA。",
        default = 350,
        min = 100,
        max = 5000,
        step = 50,
    },
    {
        key = "skipUnreadStory",
        label = "自动跳过未读培育剧情",
        type = "boolean",
        section = "培育流程",
        default = true,
    },
    {
        key = "maxProduceTicks",
        label = "单局最大步进循环上限",
        type = "integer",
        section = "培育流程",
        default = 600,
        min = 100,
        max = 2000,
        step = 50,
    },
    {
        key = "restBelowRatio",
        label = "常规休息体力阈值比例",
        type = "number",
        section = "体力与经济策略",
        default = 0.35,
        min = 0.1,
        max = 0.8,
        step = 0.01,
    },
    {
        key = "preExamRestBelowRatio",
        label = "考试前休息体力阈值比例",
        type = "number",
        section = "体力与经济策略",
        default = 0.55,
        min = 0.2,
        max = 0.9,
        step = 0.01,
    },
    {
        key = "shopMinPP",
        label = "进培育商店最低 P 点数",
        type = "integer",
        section = "体力与经济策略",
        default = 150,
        min = 0,
        max = 600,
        step = 10,
    },
    {
        key = "shopReservePP",
        label = "培育商店保留 P 点数",
        type = "integer",
        section = "体力与经济策略",
        default = 40,
        min = 0,
        max = 300,
        step = 10,
    },
    {
        key = "customizeMinPP",
        label = "强化/自定义最低 P 点数",
        type = "integer",
        section = "体力与经济策略",
        default = 100,
        min = 0,
        max = 400,
        step = 10,
    },
    {
        key = "spLessonBonus",
        label = "SP 课程优先加权分",
        type = "integer",
        section = "体力与经济策略",
        default = 45,
        min = 0,
        max = 200,
        step = 5,
    },
}

M.defaults = {
    -- Exam solver backend:
    --   "open-gnrpa" (default, direct live-memory full-info board via exact randomState + deck, zero seed scan)
    --   "seedlock-fast" (Zero-NN blind seed-locking on Auditions + auto open-gnrpa on Lessons)
    --   "ismcts"
    solverMode = "open-gnrpa",
    solverBudgetMs = 350,
    maxExamActions = 160,
    maxProduceTicks = 600,
    skipUnreadStory = true,

    -- Stamina management thresholds (fraction of maxStamina)
    restBelowRatio = 0.35,
    preExamRestBelowRatio = 0.55,
    avoidLessonBelowStamina = 6,

    -- Economy & shop thresholds
    shopMinPP = 150,
    shopReservePP = 40,
    customizeMinPP = 100,

    -- Prefer SP lessons strongly over normal lessons
    spLessonBonus = 45,
    growthRateWeight = 0.04,
    statDeficitWeight = 0.06,

    -- Reward scoring weights (0-LLM heuristic)
    rarityScore = {
        Ssr = 40,
        Sr = 24,
        R = 12,
        N = 4,
    },
    preferRecommendedBonus = 18,
    preferUpgradeBonus = 12,
    preferNewBonus = 5,
    drinkBaseScore = 22,
}

M.scenarios = {
    hajime = {
        restBelowRatio = 0.34,
        preExamRestBelowRatio = 0.55,
        shopMinPP = 140,
    },
    nia = {
        restBelowRatio = 0.36,
        preExamRestBelowRatio = 0.60,
        shopMinPP = 160,
    },
    hif = {
        restBelowRatio = 0.38,
        preExamRestBelowRatio = 0.60,
        shopMinPP = 180,
    },
}

function M.resolve(args, produceState)
    local cfg = {}
    for k, v in pairs(M.defaults) do cfg[k] = v end

    local saved = nil
    if pilot and pilot.config and pilot.config.read then
        local ok, s = pcall(pilot.config.read, M.namespace)
        if ok and type(s) == "table" then
            saved = s
        end
    end

    local scen = "hajime"
    local explicit_scen = (args and args.scenario) or (saved and saved.scenario)
    if explicit_scen and explicit_scen ~= "" and explicit_scen ~= "auto" then
        scen = string.lower(tostring(explicit_scen))
    elseif produceState and produceState.produceName then
        local nm = string.lower(produceState.produceName)
        if nm:find("n.i.a") or nm:find("nia") then
            scen = "nia"
        elseif nm:find("h.i.f") or nm:find("hif") then
            scen = "hif"
        end
    end

    local preset = M.scenarios[scen]
    if preset then
        for k, v in pairs(preset) do cfg[k] = v end
    end

    -- Overlay persisted user overrides from config/produce.run.json (if present)
    if saved then
        for k, v in pairs(saved) do
            if k ~= "scenario" and cfg[k] ~= nil then cfg[k] = v end
        end
    end

    if args then
        for k, v in pairs(args) do
            if cfg[k] ~= nil then cfg[k] = v end
        end
    end
    cfg.scenario = scen
    return cfg
end

return M
