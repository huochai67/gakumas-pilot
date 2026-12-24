-- Bounded forward search, replanned from live data at every schedule decision.
local evaluation = require("produce.evaluation")
local defaults = require("produce.config").defaults

local M = {}

local function clamp(x, lo, hi)
    if x < lo then return lo end
    if x > hi then return hi end
    return x
end

local function round(x)
    return math.floor(x + 0.5)
end

local function first_pos(...)
    local n = select("#", ...)
    for i = 1, n do
        local raw = select(i, ...)
        local v = tonumber(raw)
        if v and v > 0 then
            return v
        end
    end
    return 0
end

local function stat_of(ps, param)
    if param == "Vocal" then
        return ps.vocal or 0, ps.vocalGrowthRatePermil or 0, ps.vocalLimit or 0
    elseif param == "Dance" then
        return ps.dance or 0, ps.danceGrowthRatePermil or 0, ps.danceLimit or 0
    elseif param == "Visual" then
        return ps.visual or 0, ps.visualGrowthRatePermil or 0, ps.visualLimit or 0
    end
    return 0, 0, 0
end

local function infer_param(stepType, paramType)
    if paramType and paramType ~= "" and paramType ~= "Unknown" then
        return paramType
    end
    local st = tostring(stepType or "")
    if st:find("Vocal") then return "Vocal" end
    if st:find("Dance") then return "Dance" end
    if st:find("Visual") then return "Visual" end
    return ""
end

local function infer_kind(stepType, explicitKind)
    local st = tostring(stepType or "")
    local ek = tostring(explicitKind or "")
    if st == "Interval" or ek == "interval" then
        return "interval"
    end
    if st == "Refresh" or ek == "refresh" then
        return "refresh"
    end
    if ek == "exam" or st:find("Audition") then
        return "exam"
    end
    if ek == "shop" or st == "Shop" then
        return "shop"
    end
    if ek == "customize" or st == "Customize" then
        return "customize"
    end
    if st == "Present" or st == "FanPresent" or st:find("Present") then
        return "present"
    end
    if st == "Business" or st == "EventBusiness" then
        return "business"
    end
    if st == "EventActivity" then
        return "outing"
    end
    if ek == "lesson" or st:find("Lesson") then
        return "lesson"
    end
    if ek == "outing" then
        return "outing"
    end
    if ek == "event" or st:find("Event") then
        return "event"
    end
    return ek ~= "" and ek or "other"
end

local function is_exam_next_day(schedule, stepNumber)
    if not schedule or not schedule.days or not stepNumber or stepNumber <= 0 then
        return false
    end
    for _, d in ipairs(schedule.days) do
        if d.stepNumber == stepNumber + 1 then
            for _, entry in ipairs(d.stepTypes or {}) do
                local s = tostring(entry)
                if s:find("|exam") or s:find("Audition") then
                    return true
                end
            end
            for _, entry in ipairs(d.stepData or {}) do
                if tostring(entry):find("Audition") then
                    return true
                end
            end
        end
    end
    return false
end

local function find_schedule_day(schedule, stepNumber)
    if not schedule or not schedule.days or not stepNumber then return nil end
    for _, d in ipairs(schedule.days) do
        if d.stepNumber == stepNumber then
            return d
        end
    end
    return nil
end

local function parse_future_day(d)
    local kindHint = {}
    local examStepType = nil
    local hasRefreshInTypes = false
    local hasIntervalInTypes = false

    for _, entry in ipairs(d.stepTypes or {}) do
        local s = tostring(entry or "")
        local st, k = s:match("^([^|]+)|?(.*)$")
        if st and st ~= "" and st ~= "Unknown" then
            if k and k ~= "" then
                kindHint[st] = k
            end
            local kind = infer_kind(st, k)
            if kind == "exam" and not examStepType then
                examStepType = st
            elseif kind == "refresh" then
                hasRefreshInTypes = true
            elseif kind == "interval" then
                hasIntervalInTypes = true
            end
        end
    end

    local actions = {}
    local seen = {}
    local function add_action(st, kind, param)
        if not st or st == "" or st == "Unknown" then return end
        local k = infer_kind(st, kind)
        local p = infer_param(st, param)
        local dedupKey = st .. "|" .. p
        if not seen[dedupKey] then
            seen[dedupKey] = true
            actions[#actions + 1] = {
                stepType = st,
                kind = k,
                parameterType = p,
            }
        end
        if k == "exam" and not examStepType then
            examStepType = st
        end
    end

    local stepData = d.stepData or {}
    if #stepData > 0 then
        for _, entry in ipairs(stepData) do
            local s = tostring(entry or "")
            local st, pt = s:match("^([^|]+)|?(.*)$")
            if st and st ~= "" and st ~= "Unknown" then
                add_action(st, kindHint[st], pt)
            end
        end
        if hasRefreshInTypes and not seen["Refresh|"] then
            add_action("Refresh", "refresh", "")
        end
        if hasIntervalInTypes and not seen["Interval|"] then
            add_action("Interval", "interval", "")
        end
    else
        for _, entry in ipairs(d.stepTypes or {}) do
            local s = tostring(entry or "")
            local st, k = s:match("^([^|]+)|?(.*)$")
            if st and st ~= "" and st ~= "Unknown" then
                add_action(st, k, "")
            end
        end
    end

    if examStepType then
        return {
            stepNumber = d.stepNumber or 0,
            isExam = true,
            refreshStamina = d.refreshStamina or 0,
            actions = {
                { stepType = examStepType, kind = "exam", parameterType = "" },
            },
        }
    end

    return {
        stepNumber = d.stepNumber or 0,
        isExam = false,
        refreshStamina = d.refreshStamina or 0,
        actions = actions,
    }
end

local function resolve_exam_targets(ps, schedule, dangerStamina)
    local nextT = schedule and schedule.nextExamTarget or nil
    local finalT = schedule and schedule.finalExamTarget or nil

    local function normalize_target(t)
        if type(t) ~= "table" then return nil end
        local vo = tonumber(t.vocal) or 0
        local da = tonumber(t.dance) or 0
        local vi = tonumber(t.visual) or 0
        if vo <= 0 and da <= 0 and vi <= 0 then return nil end
        local curve = {}
        for _, point in ipairs(t.scoreCurve or {}) do curve[#curve + 1] = point end
        table.sort(curve, function(a, b) return a.parameter < b.parameter end)
        return {
            vocal = vo, dance = da, visual = vi,
            stepType = t.stepType,
            baseScore = tonumber(t.baseScore) or 0,
            scoreCurve = curve,
            rivals = t.rivals,
        }
    end

    nextT = normalize_target(nextT)
    finalT = normalize_target(finalT)

    local voG = math.max(0, tonumber(ps.vocalGrowthRatePermil) or 0)
    local daG = math.max(0, tonumber(ps.danceGrowthRatePermil) or 0)
    local viG = math.max(0, tonumber(ps.visualGrowthRatePermil) or 0)
    local voLim = tonumber(ps.vocalLimit) or 0
    local daLim = tonumber(ps.danceLimit) or 0
    local viLim = tonumber(ps.visualLimit) or 0

    -- The final audition identifies the specialist attribute. Resolve ties
    -- by growth rate; without either signal don't invent a preferred axis.
    local target = finalT or nextT
    local primary, best, growth = nil, -1, -1
    local function consider(attr, reference, rate)
        if reference > best or (reference == best and rate > growth) then
            primary, best, growth = attr, reference, rate
        elseif reference == best and rate == growth then
            primary = nil
        end
    end
    consider("Vocal", target and target.vocal or 0, voG)
    consider("Dance", target and target.dance or 0, daG)
    consider("Visual", target and target.visual or 0, viG)

    local upcoming = schedule.nextExamTarget or schedule.finalExamTarget
    local produceId = ps.produceId or schedule.produceId or ""
    local equalWeights = produceId == "produce-007" or not target
        or (target.vocal == target.dance and target.dance == target.visual)
    local targetMean = target and ((target.vocal + target.dance + target.visual) / 3) or 0
    local axisTilt = { Vocal = 0, Dance = 0, Visual = 0 }
    if not equalWeights and targetMean > 0 then
        axisTilt.Vocal = target.vocal / targetMean - 1
        axisTilt.Dance = target.dance / targetMean - 1
        axisTilt.Visual = target.visual / targetMean - 1
    end
    local ctx = {
        produceId = produceId,
        next = nextT,
        final = finalT,
        primary = primary,
        equalWeights = equalWeights,
        axisTilt = axisTilt,
        dangerStamina = dangerStamina,
        -- This is the game's planning baseline, not a score multiplier.
        baseline = math.max(0, tonumber(upcoming and upcoming.parameterBaseLine) or 0),
        limits = {
            Vocal = voLim,
            Dance = daLim,
            Visual = viLim,
        },
        growth = {
            Vocal = voG,
            Dance = daG,
            Visual = viG,
        },
    }
    ctx.evaluate, ctx.unit = evaluation.build(ps, schedule, ctx)
    ctx.hasScoreCurve = ctx.evaluate ~= nil
        and produceId ~= "produce-004"
        and produceId ~= "produce-005"
        and produceId ~= "produce-007"
    return ctx
end

local function baseline_gap(ctx, vo, da, vi)
    local floor = ctx.baseline
    if floor == 0 then return 0 end
    return math.max(0, floor - vo)
        + math.max(0, floor - da)
        + math.max(0, floor - vi)
end

-- Older bridge or an unrevealed lesson: estimate only when no actual row exists.
local function estimate_lesson_gain(action, statCtx)
    local st = action.stepType or ""
    local param = infer_param(st, action.parameterType)
    if param == "" then return "", 0 end
    local isSp = st:find("Sp") ~= nil
    local isLegend = st:find("Legend") ~= nil
    local isHard = st:find("Hard") ~= nil
    local isSelf = st:find("SelfLesson") ~= nil
    local isStar = st:find("Star") ~= nil

    local base
    if isLegend then
        base = isSp and 145 or 85
    elseif isHard or isSelf then
        base = isSp and 140 or 105
    else
        base = isSp and 110 or 65
    end
    if isStar then base = base + 12 end

    local gr = (statCtx.growth and statCtx.growth[param]) or 0
    return param, round(base * (1.0 + gr / 1000.0))
end

local function bounded(x, limit)
    return clamp(x, 0, limit > 0 and limit or math.huge)
end

-- The bridge passes the condition suffix of the live ProduceTrigger ID.
-- Decode only minimum-only conditions. Do not grant an unknown bonus.
local function bonus_check(condition)
    if condition == "" then return function() return true end end
    if type(condition) ~= "string" then return end
    local metric, raw = condition:match("^([a-z_]+)%-(%d+)_0000$")
    local minimum = tonumber(raw)
    if not minimum then return end
    if metric == "vocal" then return function(vo) return vo >= minimum end end
    if metric == "dance" then return function(_, da) return da >= minimum end end
    if metric == "visual" then return function(_, _, vi) return vi >= minimum end end
    if metric == "stamina_ratio" then
        return function(_, _, _, hp, maxHp) return hp * 1000 >= minimum * maxHp end
    end
end

local function prepare_gain(action, reward, ctx)
    action.reward = reward
    if reward then
        if reward.bonuses then
            -- Parse once per offer outside the beam, keeping snapshots serializable.
            action.bonusChecks = {}
            for i, bonus in ipairs(reward.bonuses) do
                action.bonusChecks[i] = bonus_check(bonus.condition)
            end
        end
        local function adjusted(value, attr)
            value = value or 0
            if reward.includesGrowth == false and value > 0 then
                value = value * (1 + ctx.growth[attr] / 1000)
            end
            return round(value)
        end
        action.vo = adjusted(reward.vocal, "Vocal")
        action.da = adjusted(reward.dance, "Dance")
        action.vi = adjusted(reward.visual, "Visual")
    elseif action.kind == "lesson" then
        local attr, value = estimate_lesson_gain(action, ctx)
        action.vo = attr == "Vocal" and value or 0
        action.da = attr == "Dance" and value or 0
        action.vi = attr == "Visual" and value or 0
    end
end

-- For beam pruning only: an optimistic envelope of the remaining weeks.
-- An option is not a guaranteed gain. Take per-axis maxima within each day;
-- only real transitions may spend the same activation or select an event.
local function remaining_gains(days, horizon)
    local remaining = {}
    local vo, da, vi = 0, 0, 0
    for t = horizon - 1, 1, -1 do
        local v, d, i = 0, 0, 0
        for _, a in ipairs(days[t].actions) do
            local av, ad, ai = a.vo or 0, a.da or 0, a.vi or 0
            if a.reward and a.reward.bonuses then
                for _, b in ipairs(a.reward.bonuses) do
                    if b.stat == "Vocal" then av = av + b.amount
                    elseif b.stat == "Dance" then ad = ad + b.amount
                    elseif b.stat == "Visual" then ai = ai + b.amount end
                end
            end
            v, d, i = math.max(v, av), math.max(d, ad), math.max(i, ai)
        end
        vo, da, vi = vo + v, da + d, vi + i
        if vo + da + vi > 0 then remaining[t - 1] = {vo, da, vi} end
    end
    return remaining
end

-- Limited support skills / P-items are counted per route, not per future week.
-- All effects of a single activation share a key. The immutable byte string
-- also keeps otherwise identical DP states with different charges distinct.
local function apply_bonuses(action, spent, vo, da, vi, hp, maxHp)
    local nextSpent = spent
    local bv, bd, bi = 0, 0, 0
    for i, b in ipairs(action.reward.bonuses) do
        local check = action.bonusChecks[i]
        local used = spent:byte(b.key) or 0
        if check and check(vo, da, vi, hp, maxHp) and (b.remaining == 0 or used < b.remaining) then
            if b.stat == "Vocal" then bv = bv + b.amount
            elseif b.stat == "Dance" then bd = bd + b.amount
            elseif b.stat == "Visual" then bi = bi + b.amount end
            if b.remaining > 0 then
                nextSpent = nextSpent:sub(1, b.key - 1) .. string.rep(string.char(0), math.max(0, b.key - #nextSpent - 1))
                    .. string.char(used + 1) .. nextSpent:sub(b.key + 1)
            end
        end
    end
    return vo + bv, da + bd, vi + bi, nextSpent
end

local GAP_WEIGHT = 1.55

local function gap_penalty(gap)
    if gap <= 0 then return 0 end
    return gap * GAP_WEIGHT
end

-- Use the true scenario rating curve when available (zero extra primary bias on
-- equal-weight scenarios like produce-007; only a tiny tie-break elsewhere).
-- Strongly penalize any shortfall below parameterBaseLine across all three attributes.
local function stat_utility(vo, da, vi, ctx, votes, star, hp)
    local value = vo + da + vi
    local bias = 0
    local main = ctx.primary == "Vocal" and vo or ctx.primary == "Dance" and da
        or ctx.primary == "Visual" and vi or 0
    if ctx.evaluate then
        value = ctx.evaluate(vo, da, vi, hp, votes, star) / ctx.unit
        if not ctx.equalWeights then
            if ctx.hasScoreCurve then
                bias = 0.02 * main
            elseif ctx.axisTilt then
                bias = 0.15 * (vo * ctx.axisTilt.Vocal + da * ctx.axisTilt.Dance + vi * ctx.axisTilt.Visual)
            end
        end
    else
        if not ctx.equalWeights and ctx.axisTilt then
            bias = 0.30 * (vo * ctx.axisTilt.Vocal + da * ctx.axisTilt.Dance + vi * ctx.axisTilt.Visual)
        elseif ctx.primary then
            bias = 0.02 * main
        end
    end
    local gap = baseline_gap(ctx, vo, da, vi)
    return value + bias - gap_penalty(gap), gap
end

local function inspect_deck_customization(ps)
    local dc = ps and ps.deckContext
    if type(dc) ~= "table" or type(dc.cards) ~= "table" then
        return nil
    end
    local customizable, uncustomized, customized = 0, 0, 0
    for _, c in ipairs(dc.cards) do
        if type(c) == "table" and not c.deleted then
            local cc = tonumber(c.customizeCount) or 0
            if cc > 0 then
                customized = customized + 1
            end
            local eligible
            if type(c.canCustomize) == "boolean" then
                eligible = c.canCustomize
            else
                local cat = tostring(c.category or "")
                local origin = tostring(c.originType or "")
                local isTrouble = cat == "Trouble"
                local isIdolCard = origin == "IdolCard"
                local isStarter = origin == "Produce"
                    and (c.rarity == "N" or tostring(c.id or ""):find("%-0_", 1, false) ~= nil)
                eligible = not isTrouble and not isIdolCard and not isStarter
            end
            if eligible then
                customizable = customizable + 1
                if cc == 0 then
                    uncustomized = uncustomized + 1
                end
            end
        end
    end
    return { customizable = customizable, uncustomized = uncustomized, customized = customized }
end

local function resolve_run_progress(ps, schedule, pendingStep)
    local total = tonumber(schedule and schedule.totalSteps) or 0
    local rem = tonumber(schedule and schedule.remainingSteps) or 0
    if total <= 0 and rem > 0 and pendingStep > 0 then
        total = pendingStep + rem - 1
    end
    if total > 0 and pendingStep > 0 then
        return clamp(pendingStep / total, 0, 1)
    end
    local pid = (ps and ps.produceId) or (schedule and schedule.produceId) or ""
    if pid == "produce-006" or pid == "produce-007" then
        return clamp((pendingStep > 0 and pendingStep or 8) / 18, 0, 1)
    elseif pid == "produce-004" or pid == "produce-005" then
        return clamp((pendingStep > 0 and pendingStep or 10) / 22, 0, 1)
    elseif pid ~= "" then
        return clamp((pendingStep > 0 and pendingStep or 8) / 18, 0, 1)
    end
    return 0.5
end

local function action_value(action, pp, cfg, t, examTomorrow, S_max, s, rec, effective, econ)
    local kind = action.kind
    if kind == "lesson" then
        if effective <= 0 then return 0 end
        local raw = action.vo + action.da + action.vi
        return action.stepType:find("Sp") and (cfg.spLessonBonus or 45) * 0.35 * math.min(1, effective / math.max(1, raw)) or 0
    elseif action.reward and action.reward.choiceValue then
        return action.reward.choiceValue
    elseif kind == "shop" then
        local shopMinPP = cfg.shopMinPP or 150
        local val
        if pp >= shopMinPP then
            local excess = pp - shopMinPP
            local lateBonus = (econ and econ.progress and econ.progress >= 0.65 and pp >= shopMinPP + 150) and 30 or 0
            val = 105 + math.min(200, excess * 0.45) + (examTomorrow and 20 or 0) + lateBonus
        else
            val = 22
        end
        if t > 0 then
            val = val * 0.85
        end
        return val
    elseif kind == "customize" then
        local deck = econ and econ.deck
        if t == 0 and deck and deck.customizable == 0 then
            return 0
        end
        local custMinPP = cfg.customizeMinPP or 100
        if pp < custMinPP then
            return 18
        end
        if deck and deck.uncustomized == 0 then
            return t > 0 and 25.5 or 30
        end
        local pid = (econ and econ.produceId) or ""
        local highValueScenario = (pid == "produce-006" or pid == "produce-007"
            or pid == "produce-004" or pid == "produce-005" or pid == "produce-008")
        local progress = (econ and econ.progress) or 0.5
        local base = highValueScenario and 140 or 115
        local ppScale = math.min(95, (pp - custMinPP) * 0.35)
        local progressMult = 0.78 + 0.42 * progress
        local priorCust = (deck and deck.customized or 0) + (econ and econ.custVisits or 0) * 2
        local needAdj = 0
        if deck then
            if priorCust == 0 and deck.uncustomized >= 2 then
                needAdj = 35
            elseif priorCust == 1 then
                needAdj = 10
            elseif priorCust >= 2 then
                needAdj = -math.min(90, 25 * (priorCust - 1))
            end
        else
            if priorCust == 0 then
                needAdj = highValueScenario and 20 or 8
            elseif priorCust >= 2 then
                needAdj = -math.min(80, 25 * (priorCust - 1))
            end
        end
        local val = math.max(30, (base + ppScale) * progressMult + needAdj)
        if t > 0 then
            val = val * 0.85
        end
        return val
    elseif kind == "outing" then
        return 46
    elseif kind == "business" then
        return 54
    elseif kind == "present" then
        return 48
    elseif kind == "event" then
        -- 56 was the proxy for an unknown event, not a bonus on top of real gains.
        if action.reward then return action.reward.hasReward and 14 or 0 end
        return 56
    elseif kind == "interval" then
        return 58
    elseif kind == "refresh" then
        local basePen = -math.abs(cfg.refreshPenalty or 12)
        if rec > 0 and (S_max - s) < (rec * 0.5) then
            return basePen - 2.0
        end
        return basePen
    elseif kind == "exam" then
        return 0
    else
        return 30
    end
end

local function describe_action(action, ps, statCtx)
    local kind = action.kind
    local st = action.stepType or ""
    if kind == "lesson" then
        local param = infer_param(st, action.parameterType)
        local curVal, growth = stat_of(ps, param)
        local isSp = st:find("Sp") ~= nil
        if statCtx and param == statCtx.primary then
            return string.format("%s(主%s=%d gr=%d sp=%s)", st, param, curVal, growth, tostring(isSp))
        end
        return string.format("%s(%s=%d gr=%d sp=%s)", st, param, curVal, growth, tostring(isSp))
    elseif kind == "shop" then
        return string.format("shop(pp=%d)", ps.producePoint or 0)
    elseif kind == "customize" then
        return string.format("customize(pp=%d)", ps.producePoint or 0)
    end
    return st
end

--- Forward DP up to the next exam/audition or `cfg.dpHorizonDays`.
--- Returns `{ stepType, reason, value, horizon, endsWithExam, plan }`.
function M.plan_dp(ps, opts, schedule, cfg)
    ps = ps or {}
    opts = opts or {}
    schedule = schedule or {}
    cfg = cfg or {}

    local selectable = opts.selectableStepTypes or {}
    local cells = opts.cells or {}
    local pendingStep = first_pos(opts.pendingStepNumber, ps.pendingStepNumber, ps.offeredStepNumber, ps.stepNumber)

    -- Stamina & recovery parameters shared across all return paths (including early exam / fallback returns).
    local S_max = math.max(1, math.floor(ps.maxStamina or 30))
    local cur_s = clamp(math.floor(ps.stamina or 0), 0, S_max)
    local base_rec_mult = math.max(0, (1000 + (ps.staminaRecoverRatePermil or 0)) / 1000)
    local cost_mult = math.max(0.2, (1000 + (ps.staminaReduceRatePermil or 0)) / 1000)
    local disableTurn = ps.staminaRecoverDisableTurn or 0
    local function observed(key)
        local v = tonumber(schedule[key])
        if v and v >= 0 then return v end
        v = tonumber(ps[key])
        if v and v >= 0 then return v end
    end
    local refreshPermil = observed("refreshRecoveryPermil") or 500
    local preExamAutoPermil = observed("beforeAuditionRefreshRecoveryPermil")
        or tonumber(cfg.preExamAutoRecoveryPermil) or defaults.preExamAutoRecoveryPermil
    local outingPermil = observed("outingRecoveryPermil")
        or tonumber(cfg.outingRecoveryPermil) or defaults.outingRecoveryPermil
    local outingFreePermil = observed("outingFreeRecoveryPermil")
        or tonumber(cfg.outingFreeRecoveryPermil) or defaults.outingFreeRecoveryPermil
    local schoolBaseCost = observed("eventSchoolStaminaCost")
        or tonumber(cfg.eventSchoolStaminaCost) or defaults.eventSchoolStaminaCost
    local preExamAutoRec = round(S_max * (preExamAutoPermil / 1000) * base_rec_mult)
    local avoidBelow = cfg.avoidLessonBelowStamina or defaults.avoidLessonBelowStamina

    local function make_exam_result(stepType)
        local examRec = (0 < disableTurn) and 0 or preExamAutoRec
        local end_s = math.min(S_max, cur_s + examRec)
        return {
            stepType = stepType,
            reason = "mandatory audition/exam",
            value = 0,
            horizon = 1,
            endsWithExam = true,
            maxStamina = S_max,
            currentStamina = cur_s,
            targetStamina = 0,
            dangerStamina = avoidBelow,
            preExamAutoRecovery = preExamAutoRec,
            preExamAutoRecoveryPermil = preExamAutoPermil,
            outingRecoveryPermil = outingPermil,
            eventSchoolStaminaCost = schoolBaseCost,
            plannedRefreshes = 0,
            remainRefreshCount = schedule.remainRefreshCount,
            refreshLimitReached = schedule.refreshLimitReached == true,
            candidates = {
                {
                    stepType = stepType,
                    kind = "exam",
                    label = stepType,
                    q = 0,
                    imm = 0,
                    pen = 0,
                    nextStamina = end_s,
                    deltaStamina = end_s - cur_s,
                    chosen = true,
                },
            },
            plan = {
                {
                    stepNumber = pendingStep,
                    stepType = stepType,
                    kind = "exam",
                    startStamina = cur_s,
                    endStamina = end_s,
                    imm = 0,
                },
            },
        }
    end

    -- 1. Mandatory exam / audition on day 0 always takes top priority.
    for _, c in ipairs(cells) do
        if c.selectable and (c.kind == "exam" or tostring(c.stepType):find("Audition")) then
            return make_exam_result(c.stepType)
        end
    end
    for _, st in ipairs(selectable) do
        if tostring(st):find("Audition") then
            return make_exam_result(st)
        end
    end

    -- 2. Build day 0 actions from live produce_options.
    local day0Actions = {}
    local seen0 = {}
    for _, c in ipairs(cells) do
        if c.selectable then
            local st = tostring(c.stepType or "")
            if st ~= "" then
                local k = infer_kind(st, c.kind)
                local p = infer_param(st, c.parameterType)
                local key = st .. "|" .. p .. "|" .. tostring(c.choiceIndex or "")
                if not seen0[key] then
                    seen0[key] = true
                    day0Actions[#day0Actions + 1] = {
                        stepType = st,
                        kind = k,
                        parameterType = p,
                        choiceIndex = c.choiceIndex,
                        reward = c.reward,
                    }
                end
            end
        end
    end

    -- Fallback if cells had no selectable entries but selectableStepTypes had entries.
    if #day0Actions == 0 and #selectable > 0 then
        for _, st in ipairs(selectable) do
            local s = tostring(st or "")
            if s ~= "" then
                local k = infer_kind(s, "")
                if k ~= "refresh" or opts.refreshAvailable ~= false then
                    local p = infer_param(s, "")
                    local key = s .. "|" .. p .. "|"
                    if not seen0[key] then
                        seen0[key] = true
                        day0Actions[#day0Actions + 1] = {
                            stepType = s,
                            kind = k,
                            parameterType = p,
                        }
                    end
                end
            end
        end
    end

    -- Add Refresh if available on day 0.
    local refreshStepName = nil
    for _, st in ipairs(selectable) do
        if st == "Refresh" then
            refreshStepName = "Refresh"
            break
        end
    end
    if opts.refreshAvailable and not refreshStepName and #selectable == 0 then
        refreshStepName = "Refresh"
    end
    if refreshStepName and opts.refreshAvailable ~= false then
        local key = refreshStepName .. "||"
        if not seen0[key] then
            seen0[key] = true
            day0Actions[#day0Actions + 1] = {
                stepType = refreshStepName,
                kind = "refresh",
                parameterType = "",
            }
        end
    end

    -- Add Interval if present in selectableStepTypes (independent of refreshAvailable).
    for _, st in ipairs(selectable) do
        if st == "Interval" then
            local key = "Interval||"
            if not seen0[key] then
                seen0[key] = true
                day0Actions[#day0Actions + 1] = {
                    stepType = "Interval",
                    kind = "interval",
                    parameterType = "",
                }
            end
            break
        end
    end

    if #day0Actions == 0 then
        if #selectable > 0 then
            local fbStep = selectable[1]
            local fbKind = infer_kind(fbStep, "")
            return {
                stepType = fbStep,
                reason = "fallback first selectable",
                value = 0,
                horizon = 1,
                endsWithExam = false,
                maxStamina = S_max,
                currentStamina = cur_s,
                targetStamina = 0,
                dangerStamina = avoidBelow,
                preExamAutoRecovery = preExamAutoRec,
                plannedRefreshes = 0,
                remainRefreshCount = schedule.remainRefreshCount,
                refreshLimitReached = schedule.refreshLimitReached == true,
                candidates = {
                    {
                        stepType = fbStep,
                        kind = fbKind,
                        label = fbStep,
                        q = 0,
                        imm = 0,
                        pen = 0,
                        nextStamina = cur_s,
                        deltaStamina = 0,
                        chosen = true,
                    },
                },
                plan = {
                    {
                        stepNumber = pendingStep,
                        stepType = fbStep,
                        kind = fbKind,
                        startStamina = cur_s,
                        endStamina = cur_s,
                        imm = 0,
                    },
                },
            }
        end
        return {
            stepType = nil,
            reason = "no selectable steps",
            value = 0,
            horizon = 0,
            endsWithExam = false,
            maxStamina = S_max,
            currentStamina = cur_s,
            targetStamina = 0,
            dangerStamina = avoidBelow,
            preExamAutoRecovery = preExamAutoRec,
            preExamAutoRecoveryPermil = preExamAutoPermil,
            outingRecoveryPermil = outingPermil,
            eventSchoolStaminaCost = schoolBaseCost,
            plannedRefreshes = 0,
            remainRefreshCount = schedule.remainRefreshCount,
            refreshLimitReached = schedule.refreshLimitReached == true,
            candidates = {},
            plan = {},
        }
    end

    -- 3. Build horizon days[0..H-1], stopping inclusive at the next exam/audition day or dpHorizonDays.
    local schedDay0 = find_schedule_day(schedule, pendingStep)
    local days = {}
    days[0] = {
        stepNumber = pendingStep,
        isExam = false,
        refreshStamina = (schedDay0 and schedDay0.refreshStamina) or 0,
        actions = day0Actions,
    }
    local H = 1
    local maxHorizon = math.max(1, math.floor(cfg.dpHorizonDays or 10))
    local endsWithExam = false

    local futureRaw = {}
    for _, d in ipairs(schedule.days or {}) do
        if (d.stepNumber or 0) > pendingStep then
            futureRaw[#futureRaw + 1] = d
        end
    end
    table.sort(futureRaw, function(a, b)
        return (a.stepNumber or 0) < (b.stepNumber or 0)
    end)

    for _, d in ipairs(futureRaw) do
        if H >= maxHorizon then break end
        local parsed = parse_future_day(d)
        days[H] = parsed
        H = H + 1
        if parsed.isExam then
            endsWithExam = true
            break
        end
    end

    local noMoreSteps = false
    if not endsWithExam then
        local remSteps = schedule.remainingSteps
        local totalSteps = schedule.totalSteps or 0
        if remSteps and remSteps > 0 and H >= remSteps then
            noMoreSteps = true
        elseif totalSteps > 0 and days[H - 1].stepNumber > 0 and days[H - 1].stepNumber >= totalSteps then
            noMoreSteps = true
        end
    end

    -- 4. Refresh budget dimension.
    local trackR = false
    local R_max = 0
    if schedule.remainRefreshCount == 0
        or ((schedule.remainRefreshCount == nil or schedule.remainRefreshCount < 0) and schedule.refreshLimitReached == true) then
        trackR = true
        R_max = 0
    elseif schedule.remainRefreshCount and schedule.remainRefreshCount > 0 then
        trackR = true
        R_max = math.min(H, math.floor(schedule.remainRefreshCount))
    end

    -- 5. Terminal utility V_terminal(s): no artificial HP target; prioritize 0-refresh routes.
    -- Use the same script policy as the preview, after automatic recovery.
    local function V_terminal(s)
        if endsWithExam then
            if s < avoidBelow then
                return -(avoidBelow - s) * 6.0
            end
            return s * 0.1
        elseif noMoreSteps then
            return s * 0.1
        else
            if s < avoidBelow then
                return -(avoidBelow - s) * 8.0
            end
            return s * 0.4
        end
    end

    -- 6. Prepare per-action rewards once, not for every state in the beam.
    local statCtx = resolve_exam_targets(ps, schedule, avoidBelow)
    local initVo = math.floor(ps.vocal or 0)
    local initDa = math.floor(ps.dance or 0)
    local initVi = math.floor(ps.visual or 0)

    local dayParams = {}
    for t = 0, H - 1 do
        local day = days[t]
        local raw = find_schedule_day(schedule, day.stepNumber) or {}
        local expanded = {}
        for _, a in ipairs(day.actions) do
            local rewards = raw.eventRewards
            if a.kind == "lesson" then rewards = raw.lessonRewards end
            local reward = a.reward or (type(rewards) == "table" and rewards[a.stepType])
            if reward and reward.choices and #reward.choices > 0 then
                for _, choice in ipairs(reward.choices) do
                    local variant = { stepType = a.stepType, parameterType = a.parameterType, kind = a.kind }
                    prepare_gain(variant, choice, statCtx)
                    expanded[#expanded + 1] = variant
                end
            else
                prepare_gain(a, reward, statCtx)
                expanded[#expanded + 1] = a
            end
        end
        day.actions = expanded
        local rec_mult = (t < disableTurn) and 0 or base_rec_mult
        local examTomorrow = (t + 1 < H and days[t + 1].isExam == true)
            or (t == H - 1 and not endsWithExam and is_exam_next_day(schedule, day.stepNumber))
        local refreshRec
        if day.refreshStamina and day.refreshStamina > 0 then
            refreshRec = round(day.refreshStamina * rec_mult)
        else
            refreshRec = round(S_max * (refreshPermil / 1000) * rec_mult)
        end
        local function outing_gain(permil)
            local flat = cfg.outingStaminaGain or 0
            return round((flat > 0 and flat or S_max * permil / 1000) * rec_mult)
        end
        local schoolMult = math.max(0.2, (1000 + (ps.eventSchoolStaminaPermil or 0)) / 1000)
        dayParams[t] = {
            examTomorrow = examTomorrow,
            refreshRec = refreshRec,
            outingGain = outing_gain(outingPermil),
            freeOutingGain = outing_gain(outingFreePermil),
            presentGain = round((cfg.presentStaminaGain or 0) * rec_mult),
            lessonNormalCost = round((cfg.lessonStaminaCost or defaults.lessonStaminaCost) * cost_mult),
            lessonSpCost = round((cfg.spLessonStaminaCost or defaults.spLessonStaminaCost) * cost_mult),
            lessonSelfNormalCost = round((cfg.selfLessonStaminaCost or defaults.selfLessonStaminaCost) * cost_mult),
            lessonSelfSpCost = round((cfg.spSelfLessonStaminaCost or defaults.spSelfLessonStaminaCost) * cost_mult),
            eventSchoolCost = round(schoolBaseCost * cost_mult * schoolMult),
            examRec = (t < disableTurn) and 0 or preExamAutoRec,
        }
    end

    local width = clamp(math.floor(cfg.dpBeamWidth or 64), 4, 256)
    local remaining
    local deckCust = inspect_deck_customization(ps)
    local runProgress = resolve_run_progress(ps, schedule, pendingStep)
    local initial = {
        s = cur_s, r = 0, vo = initVo, da = initDa, vi = initVi,
        pp = ps.producePoint or 0, votes = ps.voteCount or 0, star = ps.star or 0,
        cust = 0, val = 0, spent = "",
    }
    initial.utility, initial.gap = stat_utility(initVo, initDa, initVi, statCtx, initial.votes, initial.star)
    local function step_transition(a, t, node)
        local dp = dayParams[t]
        local r, s, pp = node.r, node.s, node.pp
        local reward = a.reward
        local next_pp = pp
        local next_cust = node.cust or 0
        if reward then
            if pp < (reward.producePointCost or 0) then return nil end
            next_pp = pp - (reward.producePointCost or 0) + (reward.producePointGain or 0)
        end
        local kind = a.kind
        local next_s = s
        local next_r = r
        local pen, fraction = 0, 1

        if kind == "refresh" then
            if s >= S_max or (trackR and r >= R_max) then
                return false
            end
            next_s = math.min(S_max, s + dp.refreshRec)
            next_r = trackR and (r + 1) or 0
        elseif kind == "lesson" then
            local st = a.stepType or ""
            local cost
            -- The resolved reward already includes modifiers. Zero is a valid
            -- cost. Card-play lessons without a fixed cost use the UI settings.
            if reward and type(reward.staminaCost) == "number" and reward.staminaCost >= 0 then
                cost = reward.staminaCost
            elseif st:find("SelfLesson") then
                cost = st:find("Sp") and dp.lessonSelfSpCost or dp.lessonSelfNormalCost
            elseif st:find("Sp") then
                cost = dp.lessonSpCost
            else
                cost = dp.lessonNormalCost
            end
            next_s = math.max(0, s - cost)
            if s < cost then
                fraction = s / cost
                pen = pen - 90
            end
            if s < avoidBelow then
                pen = pen - 15 * (avoidBelow - s)
            end
        elseif reward and (reward.staminaCost or reward.staminaRecoverFlat or reward.staminaRecoverPermil) then
            local cost = reward.staminaCost or 0
            if cost > s then return nil end
            local heal = (reward.staminaRecoverFlat or 0) + round(S_max * (reward.staminaRecoverPermil or 0) / 1000)
            next_s = clamp(s - cost + heal, 0, S_max)
        elseif kind == "event" then
            if s >= dp.eventSchoolCost and s >= avoidBelow then
                next_s = s - dp.eventSchoolCost
            else
                next_s = s
                pen = pen - 22
            end
        elseif kind == "outing" then
            next_s = math.min(S_max, s + (pp >= 50 and dp.outingGain or dp.freeOutingGain))
            if not reward and pp >= 50 then next_pp = pp - 50 end
        elseif kind == "shop" and not reward and pp >= (cfg.shopMinPP or 150) then
            -- Reserve one purchase budget (and spend excess PP realistically so DP doesn't double-count).
            local reserve = cfg.shopReservePP or 40
            local spend = math.max(cfg.shopMinPP or 150, math.floor(pp * 0.65))
            next_pp = math.max(reserve, pp - spend)
            next_pp = math.min(pp, next_pp)
        elseif kind == "customize" and not reward and pp >= (cfg.customizeMinPP or 100) then
            if not (t == 0 and deckCust and deckCust.customizable == 0) then
                local custMin = cfg.customizeMinPP or 100
                local spend = math.min(pp, math.max(custMin, math.min(200, math.floor(pp * 0.55))))
                next_pp = pp - spend
                next_cust = next_cust + 1
            end
        elseif kind == "present" then
            next_s = math.min(S_max, s + dp.presentGain)
        elseif kind == "exam" then
            next_s = math.min(S_max, s + dp.examRec)
        else
            next_s = s
        end

        local vo, da, vi = node.vo, node.da, node.vi
        local votes, star = node.votes, node.star
        if reward then
            votes = votes + (reward.voteCountGain or 0)
            star = star + (reward.starGain or 0)
        end
        local spent = node.spent
        if a.vo then
            local lim = statCtx.limits
            vo, da, vi = vo + round(a.vo * fraction), da + round(a.da * fraction), vi + round(a.vi * fraction)
            if reward and reward.bonuses and fraction == 1 then
                vo, da, vi, spent = apply_bonuses(a, spent, vo, da, vi, next_s, S_max)
            end
            vo, da, vi = bounded(vo, lim.Vocal), bounded(da, lim.Dance), bounded(vi, lim.Visual)
        end
        local u, gap = node.utility, node.gap
        if vo ~= node.vo or da ~= node.da or vi ~= node.vi or votes ~= node.votes or star ~= node.star or kind == "exam" then
            u, gap = stat_utility(vo, da, vi, statCtx, votes, star, kind == "exam" and next_s or nil)
        end
        local effective = vo + da + vi - node.vo - node.da - node.vi
        local econ = (kind == "shop" or kind == "customize") and {
            produceId = statCtx.produceId,
            progress = runProgress,
            deck = deckCust,
            custVisits = node.cust or 0,
        } or nil
        local imm = action_value(a, pp, cfg, t, dp.examTomorrow, S_max, s, dp.refreshRec, effective, econ)
            + (u - node.utility)
        return {
            s = next_s, r = next_r, pp = next_pp, vo = vo, da = da, vi = vi, votes = votes, star = star,
            cust = next_cust, utility = u, gap = gap, val = node.val + imm + pen, imm = imm, pen = pen, spent = spent,
            prev = node, action = a, stepNumber = days[t].stepNumber,
        }
    end

    -- States with the same stamina but different stats are not equivalent.
    -- Merge exact matches only, then bound the entire layer per first action.
    -- When the upcoming exam is in view, strictly prioritize minimizing total
    -- shortfall below parameterBaseLine across all three attributes before score.
    local function prefer(gap, score, otherGap, otherScore)
        if endsWithExam and gap ~= otherGap then
            return gap < otherGap
        end
        return score > otherScore
    end
    local function better(a, b)
        if a.priority == b.priority and (not endsWithExam or a.minGap == b.minGap) then
            return a.order < b.order
        end
        return prefer(a.minGap, a.priority, b.minGap, b.priority)
    end
    local function solve_from_day0(a0, actionIdx)
        local first = step_transition(a0, 0, initial)
        if not first then return nil end
        local layer = {first}
        for t = 1, H - 1 do
            local nextLayer, indices = {}, {}
            local function offer(n)
                local key = string.pack("iiiiiiiii", n.s, n.r, n.pp, n.vo, n.da, n.vi, n.votes, n.star, n.cust or 0) .. n.spent
                local idx = indices[key]
                if not idx then
                    idx = #nextLayer + 1
                    indices[key] = idx
                elseif n.val <= nextLayer[idx].val then
                    return
                end
                n.order = idx
                nextLayer[idx] = n
            end
            for _, node in ipairs(layer) do
                local expanded = false
                for _, action in ipairs(days[t].actions) do
                    local child = step_transition(action, t, node)
                    if child then
                        offer(child)
                        expanded = true
                    end
                end
                if not expanded then offer(node) end
            end
            if #nextLayer > width then
                if statCtx.baseline > 0 and not remaining then
                    remaining = remaining_gains(days, H)
                end
                local future = remaining and remaining[t]
                for _, n in ipairs(nextLayer) do
                    n.minGap = future and baseline_gap(statCtx, n.vo + future[1], n.da + future[2], n.vi + future[3]) or n.gap
                    n.priority = n.val + V_terminal(n.s) + (gap_penalty(n.gap) - gap_penalty(n.minGap))
                end
                table.sort(nextLayer, better)
                for i = #nextLayer, width + 1, -1 do nextLayer[i] = nil end
            end
            layer = nextLayer
        end
        local bestEnd, bestTotal
        for _, node in ipairs(layer) do
            local total = node.val + V_terminal(node.s)
            if not bestEnd or prefer(node.gap, total, bestEnd.gap, bestTotal) then
                bestEnd, bestTotal = node, total
            end
        end
        return {
            action = a0, actionIndex = actionIdx, next_s = first.s, imm = first.imm, pen = first.pen,
            q = bestTotal, end_s = bestEnd.s, end_vo = bestEnd.vo, end_da = bestEnd.da, end_vi = bestEnd.vi,
            first = first, last = bestEnd,
        }
    end

    -- Keep the unweighted game rating estimate separate from route utility.
    local initialRating = statCtx.evaluate and statCtx.evaluate(
        initVo, initDa, initVi, nil, initial.votes, initial.star)
    local function rating_delta(node)
        if not initialRating then return end
        local rating = statCtx.evaluate(node.vo, node.da, node.vi,
            endsWithExam and node.s or nil, node.votes, node.star)
        return round(rating - initialRating)
    end

    -- 7. Evaluate all day-0 candidates and pick the optimal trajectory.
    day0Actions = days[0].actions
    local candidates = {}
    local bestSol = nil
    for i = 1, #day0Actions do
        local a0 = day0Actions[i]
        local sol = solve_from_day0(a0, i)
        if sol then
            candidates[#candidates + 1] = {
                stepType = a0.stepType,
                kind = a0.kind,
                label = describe_action(a0, ps, statCtx),
                choiceIndex = a0.choiceIndex,
                source = a0.reward and a0.reward.source or (a0.kind == "lesson" and "estimate" or nil),
                gain = {vocal = sol.first.vo - initVo, dance = sol.first.da - initDa, visual = sol.first.vi - initVi},
                projected = {vocal = sol.end_vo, dance = sol.end_da, visual = sol.end_vi},
                secondaryGap = sol.last.gap,
                ratingDelta = rating_delta(sol.last),
                q = sol.q,
                imm = sol.imm,
                pen = sol.pen,
                nextStamina = sol.next_s,
                deltaStamina = sol.next_s - cur_s,
                chosen = false,
                _actionIndex = i,
            }
            if not bestSol or prefer(sol.last.gap, sol.q, bestSol.last.gap, bestSol.q) then
                bestSol = sol
            end
        end
    end

    if not bestSol then
        local fallback = day0Actions[1] and day0Actions[1].stepType or selectable[1]
        local fbKind = (day0Actions[1] and day0Actions[1].kind) or infer_kind(fallback, "")
        local fbPlan = {}
        local fbCandidates = {}
        if fallback then
            fbPlan[1] = {
                stepNumber = pendingStep,
                stepType = fallback,
                kind = fbKind,
                startStamina = cur_s,
                endStamina = cur_s,
                imm = 0,
                vocal = initVo,
                dance = initDa,
                visual = initVi,
            }
            fbCandidates[1] = {
                stepType = fallback,
                kind = fbKind,
                label = fallback,
                q = 0,
                imm = 0,
                pen = 0,
                nextStamina = cur_s,
                deltaStamina = 0,
                chosen = true,
            }
        end
        return {
            stepType = fallback,
            reason = "fallback first selectable",
            value = 0,
            horizon = H,
            endsWithExam = endsWithExam,
            maxStamina = S_max,
            currentStamina = cur_s,
            targetStamina = 0,
            dangerStamina = avoidBelow,
            preExamAutoRecovery = preExamAutoRec,
            preExamAutoRecoveryPermil = preExamAutoPermil,
            outingRecoveryPermil = outingPermil,
            eventSchoolStaminaCost = schoolBaseCost,
            plannedRefreshes = 0,
            remainRefreshCount = schedule.remainRefreshCount,
            refreshLimitReached = schedule.refreshLimitReached == true,
            statTargets = { next = statCtx.next, final = statCtx.final },
            projectedStats = { vocal = initVo, dance = initDa, visual = initVi },
            candidates = fbCandidates,
            plan = fbPlan,
        }
    end

    local plan = {}
    local last = bestSol.last
    local node = last
    while node.prev do
        local a = node.action
        table.insert(plan, 1, {
            stepNumber = node.stepNumber, stepType = a.stepType, kind = a.kind,
            startStamina = node.prev.s, endStamina = node.s, imm = node.imm,
            vocal = node.vo, dance = node.da, visual = node.vi, producePoint = node.pp,
            source = a.reward and a.reward.source or (a.kind == "lesson" and "estimate" or nil),
        })
        node = node.prev
    end
    local projectedExam
    if statCtx.evaluate then
        local rating, score, rank, mid = statCtx.evaluate(last.vo, last.da, last.vi,
            endsWithExam and last.s or nil, last.votes, last.star)
        projectedExam = { finalScore = score, expectedRank = rank, midScore = mid,
            ratingDelta = round(rating - initialRating) }
    end
    local plannedRefreshes = 0
    local nextParts = {}
    for idx, step in ipairs(plan) do
        if step.kind == "refresh" then
            plannedRefreshes = plannedRefreshes + 1
        end
        if idx >= 2 and #nextParts < 3 then
            nextParts[#nextParts + 1] = step.stepType
        end
    end

    local nextSuffix = ""
    if #nextParts > 0 then
        nextSuffix = " next=" .. table.concat(nextParts, "->")
    end
    local examTag = endsWithExam and string.format(" examHP=%d", bestSol.end_s) or ""
    local statTag = ""
    if statCtx.next then
        statTag = string.format(" Vo/Da/Vi:%d/%d/%d->%d/%d/%d",
            initVo, initDa, initVi, bestSol.end_vo, bestSol.end_da, bestSol.end_vi)
    end
    if statCtx.primary then statTag = statTag .. " 主=" .. statCtx.primary end
    if statCtx.baseline > 0 then
        statTag = statTag .. string.format(" 保底%d 缺口%d->%d", statCtx.baseline, initial.gap, last.gap)
    end
    local current = plan[1]
    if current.source then
        statTag = statTag .. string.format(" 本周%+d/%+d/%+d[%s]", current.vocal - initVo,
            current.dance - initDa, current.visual - initVi, current.source)
    end
    if projectedExam then
        statTag = statTag .. string.format(" 评价Δ%+d", projectedExam.ratingDelta)
        if projectedExam.finalScore then
            statTag = statTag .. string.format(" 期末估分%d", projectedExam.finalScore)
        end
        if projectedExam.expectedRank then
            statTag = statTag .. string.format(" 估计第%.1f名", projectedExam.expectedRank)
        end
    end
    local reason = string.format(
        "%s [DP H=%d 休=%d V=%.1f HP:%d->%d%s%s%s]",
        describe_action(bestSol.action, ps, statCtx),
        H, plannedRefreshes, bestSol.q, cur_s, bestSol.next_s, examTag, statTag, nextSuffix
    )

    for _, cand in ipairs(candidates) do
        if cand._actionIndex == bestSol.actionIndex then
            cand.chosen = true
            break
        end
    end
    table.sort(candidates, function(a, b)
        if a.q ~= b.q or (endsWithExam and a.secondaryGap ~= b.secondaryGap) then
            return prefer(a.secondaryGap, a.q, b.secondaryGap, b.q)
        end
        if a.chosen ~= b.chosen then return a.chosen == true end
        return (a._actionIndex or 0) < (b._actionIndex or 0)
    end)
    for _, cand in ipairs(candidates) do
        cand._actionIndex = nil
    end

    return {
        stepType = bestSol.action.stepType,
        choiceIndex = bestSol.action.choiceIndex,
        primary = statCtx.primary,
        baseline = statCtx.baseline,
        secondaryGap = initial.gap,
        projectedExam = projectedExam,
        reason = reason,
        value = bestSol.q,
        horizon = H,
        endsWithExam = endsWithExam,
        maxStamina = S_max,
        currentStamina = cur_s,
        targetStamina = 0,
        dangerStamina = avoidBelow,
        preExamAutoRecovery = preExamAutoRec,
        preExamAutoRecoveryPermil = preExamAutoPermil,
        outingRecoveryPermil = outingPermil,
        eventSchoolStaminaCost = schoolBaseCost,
        plannedRefreshes = plannedRefreshes,
        remainRefreshCount = schedule.remainRefreshCount,
        refreshLimitReached = schedule.refreshLimitReached == true,
        statTargets = { next = statCtx.next, final = statCtx.final },
        projectedStats = { vocal = bestSol.end_vo, dance = bestSol.end_da, visual = bestSol.end_vi },
        candidates = candidates,
        plan = plan,
    }
end

-- Keep diagnostics on the same steps.jsonl row as the action, without
-- serializing the entire schedule, score curves, or search tree.
function M.decision_trace(ps, result)
    local targets = result.statTargets
    local target = targets and (targets.final or targets.next)
    return {
        current = {vocal = ps.vocal, dance = ps.dance, visual = ps.visual},
        stepNumber = ps.stepNumber, pendingStepNumber = ps.pendingStepNumber,
        week = ps.week, day = ps.day, stamina = ps.stamina, maxStamina = ps.maxStamina,
        producePoint = ps.producePoint,
        target = target and {vocal = target.vocal, dance = target.dance, visual = target.visual},
        primary = result.primary,
        baseline = result.baseline,
        secondaryGap = result.secondaryGap,
        endsWithExam = result.endsWithExam,
        horizon = result.horizon,
        exam = result.projectedExam,
        candidates = result.candidates,
    }
end

--- Choose the best step from `produce_options` given `produce_state`, `produce_schedule`, and `cfg`.
--- Returns `stepType`, a human-readable `reason`, and compact action diagnostics.
function M.choose_step(ps, opts, schedule, cfg)
    local res = M.plan_dp(ps, opts, schedule, cfg)
    return res.stepType, res.reason, M.decision_trace(ps or {}, res)
end

return M
