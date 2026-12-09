-- 0-LLM Produce & Exam strategy configuration.
-- Edit freely in the GUI Lua editor; changes take effect immediately on next run.

local M = {}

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

    local scen = "hajime"
    if args and args.scenario then
        scen = string.lower(tostring(args.scenario))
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
    if args then
        for k, v in pairs(args) do
            if cfg[k] ~= nil then cfg[k] = v end
        end
    end
    cfg.scenario = scen
    return cfg
end

return M
