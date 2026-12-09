-- 0-LLM Produce Schedule Planner (stat-growth & stamina aware, lookahead before exams).

local M = {}

local function stat_of(ps, param)
    if param == "Vocal" then return ps.vocal or 0, ps.vocalGrowthRatePermil or 0 end
    if param == "Dance" then return ps.dance or 0, ps.danceGrowthRatePermil or 0 end
    if param == "Visual" then return ps.visual or 0, ps.visualGrowthRatePermil or 0 end
    return 0, 0
end

local function infer_param(stepType, paramType)
    if paramType and paramType ~= "" and paramType ~= "Unknown" then
        return paramType
    end
    if stepType:find("Vocal") then return "Vocal" end
    if stepType:find("Dance") then return "Dance" end
    if stepType:find("Visual") then return "Visual" end
    return ""
end

local function is_exam_next_day(schedule, pendingStep)
    if not schedule or not schedule.days then return false end
    for _, d in ipairs(schedule.days) do
        if d.stepNumber == pendingStep + 1 then
            for _, st in ipairs(d.stepTypes or {}) do
                if tostring(st):find("|exam") or tostring(st):find("Audition") then
                    return true
                end
            end
        end
    end
    return false
end

--- Choose the best step from `produce_options` given `produce_state`, `produce_schedule`, and `cfg`.
--- Returns `stepType` (string) and a human-readable `reason`.
function M.choose_step(ps, opts, schedule, cfg)
    local stamina = ps.stamina or 0
    local maxStamina = math.max(1, ps.maxStamina or 30)
    local ratio = stamina / maxStamina
    local pp = ps.producePoint or 0
    local pendingStep = opts.pendingStepNumber or ps.pendingStepNumber or ps.stepNumber or 0
    local examTomorrow = is_exam_next_day(schedule, pendingStep)

    local selectable = opts.selectableStepTypes or {}
    local cells = opts.cells or {}

    -- 1. Mandatory exam / audition always takes top priority.
    for _, c in ipairs(cells) do
        if c.selectable and (c.kind == "exam" or tostring(c.stepType):find("Audition")) then
            return c.stepType, "mandatory audition/exam"
        end
    end

    -- 2. Stamina safety check: take Refresh (休む) before exams or when critically low.
    local restThresh = examTomorrow and cfg.preExamRestBelowRatio or cfg.restBelowRatio
    if opts.refreshAvailable and (ratio < restThresh or stamina <= cfg.avoidLessonBelowStamina) then
        for _, st in ipairs(selectable) do
            if st == "Refresh" then
                return "Refresh", string.format("stamina %.0f%% < %.0f%% (examTomorrow=%s)", ratio * 100, restThresh * 100, tostring(examTomorrow))
            end
        end
    end

    -- 3. Score every selectable cell.
    local maxStat = math.max(ps.vocal or 0, ps.dance or 0, ps.visual or 0, 1)
    local bestStep = nil
    local bestScore = -1e9
    local bestReason = ""

    for _, c in ipairs(cells) do
        if c.selectable then
            local st = c.stepType or ""
            local kind = c.kind or ""
            local score = 0
            local reason = kind

            if kind == "lesson" then
                local param = infer_param(st, c.parameterType)
                local curVal, growth = stat_of(ps, param)
                local isSp = st:find("Sp") ~= nil
                local isStar = st:find("Star") ~= nil
                score = 50
                if isSp then score = score + cfg.spLessonBonus end
                if isStar then score = score + 10 end
                -- Prefer idol's high growth-rate stats while keeping stats reasonably balanced
                score = score + growth * cfg.growthRateWeight
                score = score + (maxStat - curVal) * cfg.statDeficitWeight
                -- Penalize lessons when stamina is tight
                if stamina < 10 then score = score - 35 end
                reason = string.format("%s (%s val=%d gr=%d sp=%s)", st, param, curVal, growth, tostring(isSp))
            elseif kind == "shop" then
                if pp >= cfg.shopMinPP then
                    score = 72 + math.min(25, (pp - cfg.shopMinPP) * 0.1)
                    if examTomorrow then score = score + 12 end
                else
                    score = 20
                end
                reason = string.format("shop (pp=%d)", pp)
            elseif kind == "customize" then
                score = pp >= cfg.customizeMinPP and 68 or 15
                reason = string.format("customize (pp=%d)", pp)
            elseif kind == "outing" or kind == "present" then
                -- Outing / present is great when stamina is low or no SP lesson is offered.
                score = ratio < 0.55 and 62 or 42
                reason = string.format("%s (stamina=%.0f%%)", st, ratio * 100)
            elseif kind == "event" then
                score = 55
                reason = "event " .. st
            else
                score = 30
                reason = st
            end

            if score > bestScore then
                bestScore = score
                bestStep = st
                bestReason = reason
            end
        end
    end

    if bestStep then
        return bestStep, string.format("%s [score=%.1f]", bestReason, bestScore)
    end

    -- Fallback: first selectable type
    if #selectable > 0 then
        return selectable[1], "fallback first selectable"
    end
    return nil, "no selectable steps"
end

return M
