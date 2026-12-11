-- 0-LLM Produce Schedule Planner (stamina-aware backward Dynamic Programming into next exam).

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

local function resolve_exam_targets(ps, schedule)
    local nextT = schedule and schedule.nextExamTarget or nil
    local finalT = schedule and schedule.finalExamTarget or nil

    local function normalize_target(t)
        if type(t) ~= "table" then return nil end
        local vo = tonumber(t.vocal) or 0
        local da = tonumber(t.dance) or 0
        local vi = tonumber(t.visual) or 0
        if vo <= 0 and da <= 0 and vi <= 0 then return nil end
        return {
            vocal = vo,
            dance = da,
            visual = vi,
            stepType = t.stepType,
            baseScore = tonumber(t.baseScore) or 0,
            parameterBaseLine = tonumber(t.parameterBaseLine) or 0,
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

    local function compute_weights(t)
        if t then
            local sum = t.vocal + t.dance + t.visual
            if sum > 0 then
                return {
                    Vocal = t.vocal / sum,
                    Dance = t.dance / sum,
                    Visual = t.visual / sum,
                }
            end
        end
        local wVo = 1.0 + voG / 1000.0
        local wDa = 1.0 + daG / 1000.0
        local wVi = 1.0 + viG / 1000.0
        local sum = wVo + wDa + wVi
        return {
            Vocal = wVo / sum,
            Dance = wDa / sum,
            Visual = wVi / sum,
        }
    end

    return {
        next = nextT,
        final = finalT,
        nextW = compute_weights(nextT or finalT),
        finalW = compute_weights(finalT or nextT),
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
end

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

local function apply_stat_gain(vo, da, vi, param, gain, limits)
    if gain <= 0 or param == "" then
        return vo, da, vi, 0
    end
    if param == "Vocal" then
        local lim = limits.Vocal or 0
        local nxt = (lim > 0) and math.min(lim, vo + gain) or (vo + gain)
        return nxt, da, vi, nxt - vo
    elseif param == "Dance" then
        local lim = limits.Dance or 0
        local nxt = (lim > 0) and math.min(lim, da + gain) or (da + gain)
        return vo, nxt, vi, nxt - da
    elseif param == "Visual" then
        local lim = limits.Visual or 0
        local nxt = (lim > 0) and math.min(lim, vi + gain) or (vi + gain)
        return vo, da, nxt, nxt - vi
    end
    return vo, da, vi, 0
end

--- Telescoping utility over `(vo, da, vi)` combining:
--- 1. Direct evaluation-score value (Vo+Da+Vi up to stat limit),
--- 2. Next-exam target deficit closure weighted by exact Master audition ratios,
--- 3. Final-exam target deficit closure weighted by final audition ratios,
--- 4. Fallback growth-weighted balance when Master targets are absent.
local function stat_utility(vo, da, vi, statCtx, cfg)
    local u = (vo + da + vi) * 0.42
    local nextT = statCtx.next
    local finalT = statCtx.final
    local nextW = statCtx.nextW
    local finalW = statCtx.finalW

    if nextT then
        local dVo = math.max(0, nextT.vocal - vo)
        local dDa = math.max(0, nextT.dance - da)
        local dVi = math.max(0, nextT.visual - vi)
        u = u - dVo * (0.45 + 0.65 * nextW.Vocal)
              - dDa * (0.45 + 0.65 * nextW.Dance)
              - dVi * (0.45 + 0.65 * nextW.Visual)
    end
    if finalT then
        local dVo = math.max(0, finalT.vocal - vo)
        local dDa = math.max(0, finalT.dance - da)
        local dVi = math.max(0, finalT.visual - vi)
        u = u - dVo * (0.18 + 0.34 * finalW.Vocal)
              - dDa * (0.18 + 0.34 * finalW.Dance)
              - dVi * (0.18 + 0.34 * finalW.Visual)
    end
    if not nextT and not finalT then
        local wSum = nextW.Vocal * vo + nextW.Dance * da + nextW.Visual * vi
        u = u + wSum * 0.25
        local deficitW = tonumber(cfg.statDeficitWeight) or 0.06
        local spread = math.max(vo, da, vi) - math.min(vo, da, vi)
        u = u - spread * deficitW * 0.35
    end
    return u
end

local function imm_value(action, ps, cfg, t, examTomorrow, S_max, s, rec, vo, da, vi, statCtx)
    local kind = action.kind
    local st = action.stepType or ""
    local pp = ps.producePoint or 0

    if kind == "lesson" then
        local param, rawGain = estimate_lesson_gain(action, statCtx)
        local nvo, nda, nvi, effGain = apply_stat_gain(vo, da, vi, param, rawGain, statCtx.limits)
        if effGain <= 0 then
            return 8.0, vo, da, vi
        end
        local deltaU = stat_utility(nvo, nda, nvi, statCtx, cfg) - stat_utility(vo, da, vi, statCtx, cfg)
        local isSp = st:find("Sp") ~= nil
        local spBonus = isSp and ((cfg.spLessonBonus or 45) * 0.35 * (effGain / math.max(1, rawGain))) or 0
        return deltaU + spBonus, nvo, nda, nvi
    elseif kind == "shop" then
        local shopMinPP = cfg.shopMinPP or 150
        local val
        if pp >= shopMinPP then
            val = 72 + math.min(25, (pp - shopMinPP) * 0.1) + (examTomorrow and 12 or 0)
        else
            val = 20
        end
        if t > 0 then
            val = val * 0.85
        end
        return val, vo, da, vi
    elseif kind == "customize" then
        local custMinPP = cfg.customizeMinPP or 100
        local val = (pp >= custMinPP) and 68 or 15
        if t > 0 and pp < custMinPP * 2 then
            val = val * 0.85
        end
        return val, vo, da, vi
    elseif kind == "outing" then
        return 46, vo, da, vi
    elseif kind == "business" then
        return 54, vo, da, vi
    elseif kind == "present" then
        return 48, vo, da, vi
    elseif kind == "event" then
        return 56, vo, da, vi
    elseif kind == "interval" then
        return 58, vo, da, vi
    elseif kind == "refresh" then
        local basePen = -math.abs(cfg.refreshPenalty or 12)
        if rec > 0 and (S_max - s) < (rec * 0.5) then
            return basePen - 2.0, vo, da, vi
        end
        return basePen, vo, da, vi
    elseif kind == "exam" then
        return 0, vo, da, vi
    else
        return 30, vo, da, vi
    end
end

local function describe_action(action, ps, statCtx)
    local kind = action.kind
    local st = action.stepType or ""
    if kind == "lesson" then
        local param = infer_param(st, action.parameterType)
        local curVal, growth = stat_of(ps, param)
        local isSp = st:find("Sp") ~= nil
        local tgt = nil
        if statCtx and statCtx.next then
            if param == "Vocal" then tgt = statCtx.next.vocal
            elseif param == "Dance" then tgt = statCtx.next.dance
            elseif param == "Visual" then tgt = statCtx.next.visual end
        end
        if tgt and tgt > 0 then
            return string.format("%s(%s=%d/%d gr=%d sp=%s)", st, param, curVal, tgt, growth, tostring(isSp))
        end
        return string.format("%s(%s=%d gr=%d sp=%s)", st, param, curVal, growth, tostring(isSp))
    elseif kind == "shop" then
        return string.format("shop(pp=%d)", ps.producePoint or 0)
    elseif kind == "customize" then
        return string.format("customize(pp=%d)", ps.producePoint or 0)
    end
    return st
end

--- Backward Dynamic Programming over stamina & refresh budget up to the next exam/audition or `cfg.dpHorizonDays`.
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
    local refreshPermil = first_pos(schedule.refreshRecoveryPermil, ps.refreshRecoveryPermil)
    if refreshPermil == 0 then refreshPermil = 500 end
    local preExamAutoPermil = first_pos(schedule.beforeAuditionRefreshRecoveryPermil, ps.beforeAuditionRefreshRecoveryPermil)
    if preExamAutoPermil == 0 then
        if cfg.preExamAutoRecoveryPermil ~= nil then
            preExamAutoPermil = tonumber(cfg.preExamAutoRecoveryPermil) or 0
        else
            preExamAutoPermil = 500
        end
    end
    local preExamAutoRec = round(S_max * (preExamAutoPermil / 1000) * base_rec_mult)
    local avoidBelow = cfg.avoidLessonBelowStamina or 6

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
                local key = st .. "|" .. p
                if not seen0[key] then
                    seen0[key] = true
                    day0Actions[#day0Actions + 1] = {
                        stepType = st,
                        kind = k,
                        parameterType = p,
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
                    local key = s .. "|" .. p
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
        local key = refreshStepName .. "|"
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
            local key = "Interval|"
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
    local R_dim = trackR and R_max or 0

    -- 5. Terminal utility V_terminal(s): no artificial HP target; prioritize 0-refresh routes.
    -- When `endsWithExam`, pre-exam automatic recovery (~50%) is applied on the exam transition.
    local function V_terminal(s)
        if endsWithExam then
            if s < 8 then
                return -(8 - s) * 6.0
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

    -- 6. Joint Stamina + Refresh + Multi-Attribute Forward DP.
    -- Evaluate every legal day-0 candidate independently by running forward DP over t = 1..H-1,
    -- tracking exact evolving (vo, da, vi) along every surviving (r, s) path so mid-horizon
    -- target completion and stat caps automatically pivot subsequent days to the next attribute.
    local statCtx = resolve_exam_targets(ps, schedule)
    local initVo = math.floor(ps.vocal or 0)
    local initDa = math.floor(ps.dance or 0)
    local initVi = math.floor(ps.visual or 0)

    local pp = ps.producePoint or 0
    local dayParams = {}
    for t = 0, H - 1 do
        local day = days[t]
        local rec_mult = (t < disableTurn) and 0 or base_rec_mult
        local examTomorrow = (t + 1 < H and days[t + 1].isExam == true)
            or (t == H - 1 and not endsWithExam and is_exam_next_day(schedule, day.stepNumber))
        local refreshRec
        if day.refreshStamina and day.refreshStamina > 0 then
            refreshRec = round(day.refreshStamina * rec_mult)
        else
            refreshRec = round(S_max * (refreshPermil / 1000) * rec_mult)
        end
        local outingPermil = (pp >= 50) and (cfg.outingRecoveryPermil or 400) or (cfg.outingFreeRecoveryPermil or 250)
        local outingGain = round(S_max * (outingPermil / 1000) * rec_mult)
        if (cfg.outingStaminaGain or 0) > 0 then
            outingGain = round(cfg.outingStaminaGain * rec_mult)
        end
        local schoolMult = math.max(0.2, (1000 + (ps.eventSchoolStaminaPermil or 0)) / 1000)
        dayParams[t] = {
            examTomorrow = examTomorrow,
            refreshRec = refreshRec,
            outingGain = outingGain,
            presentGain = round((cfg.presentStaminaGain or 0) * rec_mult),
            lessonNormalCost = round((cfg.lessonStaminaCost or 6) * cost_mult),
            lessonSpCost = round((cfg.spLessonStaminaCost or 8) * cost_mult),
            lessonSelfNormalCost = round((cfg.selfLessonStaminaCost or 6) * cost_mult),
            lessonSelfSpCost = round((cfg.spSelfLessonStaminaCost or 8) * cost_mult),
            eventSchoolCost = round((cfg.eventSchoolStaminaCost or 5) * cost_mult * schoolMult),
            examRec = (t < disableTurn) and 0 or preExamAutoRec,
        }
    end

    local function step_transition(a, t, r, s, vo, da, vi)
        local dp = dayParams[t]
        local kind = a.kind
        local next_s = s
        local next_r = r
        local pen = 0

        if kind == "interval" then
            next_s = s
            next_r = r
        elseif kind == "refresh" then
            if s >= S_max or (trackR and r >= R_max) then
                return false
            end
            next_s = math.min(S_max, s + dp.refreshRec)
            next_r = trackR and (r + 1) or 0
        elseif kind == "lesson" then
            local st = a.stepType or ""
            local cost
            if st:find("SelfLesson") or st:find("Hard") then
                cost = st:find("Sp") and dp.lessonSelfSpCost or dp.lessonSelfNormalCost
            elseif st:find("Sp") then
                cost = dp.lessonSpCost
            else
                cost = dp.lessonNormalCost
            end
            if s < cost then
                pen = pen - 90
                next_s = 0
            else
                next_s = s - cost
            end
            if s < avoidBelow then
                pen = pen - 15 * (avoidBelow - s)
            end
        elseif kind == "event" then
            if s >= dp.eventSchoolCost and s >= avoidBelow then
                next_s = s - dp.eventSchoolCost
            else
                next_s = s
                pen = pen - 22
            end
        elseif kind == "outing" then
            next_s = math.min(S_max, s + dp.outingGain)
        elseif kind == "present" then
            next_s = math.min(S_max, s + dp.presentGain)
        elseif kind == "exam" then
            next_s = math.min(S_max, s + dp.examRec)
        else
            next_s = s
        end

        local imm, nvo, nda, nvi = imm_value(a, ps, cfg, t, dp.examTomorrow, S_max, s, dp.refreshRec, vo, da, vi, statCtx)
        return true, next_r, next_s, imm, pen, nvo, nda, nvi
    end

    local function solve_from_day0(a0, actionIdx)
        local ok0, r1, s1, imm0, pen0, vo1, da1, vi1 = step_transition(a0, 0, 0, cur_s, initVo, initDa, initVi)
        if not ok0 then return nil end

        local layers = {}
        layers[1] = {}
        layers[1][r1] = {}
        layers[1][r1][s1] = {
            val = imm0 + pen0,
            vo = vo1, da = da1, vi = vi1,
            step = {
                stepNumber = days[0].stepNumber,
                stepType = a0.stepType,
                kind = a0.kind,
                startStamina = cur_s,
                endStamina = s1,
                imm = imm0,
                vocal = vo1,
                dance = da1,
                visual = vi1,
            },
            prev = nil,
        }

        for t = 1, H - 1 do
            local curLayer = layers[t]
            local nxtLayer = {}
            layers[t + 1] = nxtLayer
            local actions = days[t].actions or {}

            for r = 0, R_dim do
                local rMap = curLayer and curLayer[r]
                if rMap then
                    for s, node in pairs(rMap) do
                        local expanded = false
                        for i = 1, #actions do
                            local a = actions[i]
                            local ok, nr, ns, imm, pen, nvo, nda, nvi = step_transition(a, t, r, s, node.vo, node.da, node.vi)
                            if ok then
                                expanded = true
                                local nval = node.val + imm + pen
                                local nrMap = nxtLayer[nr]
                                if not nrMap then
                                    nrMap = {}
                                    nxtLayer[nr] = nrMap
                                end
                                local prevBest = nrMap[ns]
                                if not prevBest or nval > prevBest.val then
                                    nrMap[ns] = {
                                        val = nval,
                                        vo = nvo, da = nda, vi = nvi,
                                        step = {
                                            stepNumber = days[t].stepNumber,
                                            stepType = a.stepType,
                                            kind = a.kind,
                                            startStamina = s,
                                            endStamina = ns,
                                            imm = imm,
                                            vocal = nvo,
                                            dance = nda,
                                            visual = nvi,
                                        },
                                        prev = node,
                                    }
                                end
                            end
                        end
                        if not expanded then
                            local nrMap = nxtLayer[r]
                            if not nrMap then
                                nrMap = {}
                                nxtLayer[r] = nrMap
                            end
                            local prevBest = nrMap[s]
                            if not prevBest or node.val > prevBest.val then
                                nrMap[s] = {
                                    val = node.val,
                                    vo = node.vo, da = node.da, vi = node.vi,
                                    step = nil,
                                    prev = node,
                                }
                            end
                        end
                    end
                end
            end
        end

        local finalLayer = layers[H]
        local bestEnd = nil
        local bestTotal = nil
        local bestEndS = s1
        for r = 0, R_dim do
            local rMap = finalLayer and finalLayer[r]
            if rMap then
                for s, node in pairs(rMap) do
                    local total = node.val + V_terminal(s)
                    if bestTotal == nil or total > bestTotal then
                        bestTotal = total
                        bestEnd = node
                        bestEndS = s
                    end
                end
            end
        end
        if not bestEnd then return nil end

        local revPlan = {}
        local cur = bestEnd
        while cur do
            if cur.step then
                revPlan[#revPlan + 1] = cur.step
            end
            cur = cur.prev
        end
        local plan = {}
        for k = #revPlan, 1, -1 do
            plan[#plan + 1] = revPlan[k]
        end

        return {
            action = a0,
            actionIndex = actionIdx,
            next_s = s1,
            imm = imm0,
            pen = pen0,
            q = bestTotal,
            end_s = bestEndS,
            end_vo = bestEnd.vo,
            end_da = bestEnd.da,
            end_vi = bestEnd.vi,
            plan = plan,
        }
    end

    -- 7. Evaluate all day-0 candidates and pick the optimal trajectory.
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
                q = sol.q,
                imm = sol.imm,
                pen = sol.pen,
                nextStamina = sol.next_s,
                deltaStamina = sol.next_s - cur_s,
                chosen = false,
                _actionIndex = i,
            }
            if bestSol == nil or sol.q > bestSol.q then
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
            plannedRefreshes = 0,
            remainRefreshCount = schedule.remainRefreshCount,
            refreshLimitReached = schedule.refreshLimitReached == true,
            statTargets = { next = statCtx.next, final = statCtx.final },
            projectedStats = { vocal = initVo, dance = initDa, visual = initVi },
            candidates = fbCandidates,
            plan = fbPlan,
        }
    end

    local plannedRefreshes = 0
    local nextParts = {}
    for idx, step in ipairs(bestSol.plan) do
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
        statTag = string.format(
            " Vo/Da/Vi:%d/%d/%d->%d/%d/%d(标%d/%d/%d)",
            initVo, initDa, initVi,
            bestSol.end_vo, bestSol.end_da, bestSol.end_vi,
            statCtx.next.vocal, statCtx.next.dance, statCtx.next.visual
        )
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
        if a.q ~= b.q then return a.q > b.q end
        if a.chosen ~= b.chosen then return a.chosen == true end
        return (a._actionIndex or 0) < (b._actionIndex or 0)
    end)
    for _, cand in ipairs(candidates) do
        cand._actionIndex = nil
    end

    return {
        stepType = bestSol.action.stepType,
        reason = reason,
        value = bestSol.q,
        horizon = H,
        endsWithExam = endsWithExam,
        maxStamina = S_max,
        currentStamina = cur_s,
        targetStamina = 0,
        dangerStamina = avoidBelow,
        preExamAutoRecovery = preExamAutoRec,
        plannedRefreshes = plannedRefreshes,
        remainRefreshCount = schedule.remainRefreshCount,
        refreshLimitReached = schedule.refreshLimitReached == true,
        statTargets = { next = statCtx.next, final = statCtx.final },
        projectedStats = { vocal = bestSol.end_vo, dance = bestSol.end_da, visual = bestSol.end_vi },
        candidates = candidates,
        plan = bestSol.plan,
    }
end

--- Choose the best step from `produce_options` given `produce_state`, `produce_schedule`, and `cfg`.
--- Returns `stepType` (string) and a human-readable `reason`.
function M.choose_step(ps, opts, schedule, cfg)
    local res = M.plan_dp(ps, opts, schedule, cfg)
    return res.stepType, res.reason
end

return M
