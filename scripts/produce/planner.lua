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

local function imm_value(action, ps, cfg, t, examTomorrow, S_max, s, rec)
    local kind = action.kind
    local st = action.stepType or ""
    local pp = ps.producePoint or 0

    if kind == "lesson" then
        local param = infer_param(st, action.parameterType)
        local curVal, growth, limit = stat_of(ps, param)
        local maxStat = math.max(ps.vocal or 0, ps.dance or 0, ps.visual or 0, 1)
        local isSp = st:find("Sp") ~= nil
        local isStar = st:find("Star") ~= nil
        local isHard = st:find("Hard") ~= nil
        local isSelf = st:find("SelfLesson") ~= nil

        local val = 50
        if isSp then val = val + (cfg.spLessonBonus or 45) end
        if isStar then val = val + 10 end
        if isHard or isSelf then val = val + 18 end
        val = val + growth * (cfg.growthRateWeight or 0.04)
        val = val + (maxStat - curVal) * (cfg.statDeficitWeight or 0.06)

        -- Stat cap discounting so DP avoids wasting lessons on capped/near-capped stats
        if limit and limit > 0 then
            if curVal >= limit then
                val = val * 0.15
            elseif (limit - curVal) < 80 then
                local factor = 0.15 + 0.85 * ((limit - curVal) / 80)
                val = val * factor
            end
        end
        return val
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
        return val
    elseif kind == "customize" then
        local custMinPP = cfg.customizeMinPP or 100
        local val = (pp >= custMinPP) and 68 or 15
        if t > 0 and pp < custMinPP * 2 then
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

local function describe_action(action, ps)
    local kind = action.kind
    local st = action.stepType or ""
    if kind == "lesson" then
        local param = infer_param(st, action.parameterType)
        local curVal, growth = stat_of(ps, param)
        local isSp = st:find("Sp") ~= nil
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

    -- 6. Backward induction for t = H-1 down to 0, r = 0..R_dim, s = 0..S_max.
    local V = {}
    local policy = {}
    V[H] = {}
    for r = 0, R_dim do
        V[H][r] = {}
        for s = 0, S_max do
            V[H][r][s] = V_terminal(s)
        end
    end

    for t = H - 1, 0, -1 do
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
        local pp = ps.producePoint or 0
        local outingPermil = (pp >= 50) and (cfg.outingRecoveryPermil or 400) or (cfg.outingFreeRecoveryPermil or 250)
        local outingGain = round(S_max * (outingPermil / 1000) * rec_mult)
        if (cfg.outingStaminaGain or 0) > 0 then
            outingGain = round(cfg.outingStaminaGain * rec_mult)
        end
        local presentGain = round((cfg.presentStaminaGain or 0) * rec_mult)
        local lessonNormalCost = round((cfg.lessonStaminaCost or 6) * cost_mult)
        local lessonSpCost = round((cfg.spLessonStaminaCost or 8) * cost_mult)
        local lessonSelfNormalCost = round((cfg.selfLessonStaminaCost or 6) * cost_mult)
        local lessonSelfSpCost = round((cfg.spSelfLessonStaminaCost or 8) * cost_mult)
        local schoolMult = math.max(0.2, (1000 + (ps.eventSchoolStaminaPermil or 0)) / 1000)
        local eventSchoolCost = round((cfg.eventSchoolStaminaCost or 5) * cost_mult * schoolMult)

        V[t] = {}
        policy[t] = {}
        local actions = day.actions or {}
        local day0Candidates = (t == 0) and {} or nil

        for r = 0, R_dim do
            V[t][r] = {}
            policy[t][r] = {}
            for s = 0, S_max do
                local bestQ = nil
                local bestChoice = nil

                for i = 1, #actions do
                    local a = actions[i]
                    local kind = a.kind
                    local legal = true
                    local next_s = s
                    local next_r = r
                    local pen = 0

                    if kind == "interval" then
                        next_s = s
                        next_r = r
                    elseif kind == "refresh" then
                        if s >= S_max or (trackR and r >= R_max) then
                            legal = false
                        else
                            next_s = math.min(S_max, s + refreshRec)
                            next_r = trackR and (r + 1) or 0
                        end
                    elseif kind == "lesson" then
                        local st = a.stepType or ""
                        local cost
                        if st:find("SelfLesson") or st:find("Hard") then
                            cost = st:find("Sp") and lessonSelfSpCost or lessonSelfNormalCost
                        elseif st:find("Sp") then
                            cost = lessonSpCost
                        else
                            cost = lessonNormalCost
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
                        -- EventSchool (授業): choices cost ~4-8 HP for high stats, with a 0-cost fallback for low stats.
                        if s >= eventSchoolCost and s >= avoidBelow then
                            next_s = s - eventSchoolCost
                        else
                            -- Forced into the 0-cost weak option when stamina is too low
                            next_s = s
                            pen = pen - 22
                        end
                    elseif kind == "outing" then
                        -- EventActivity (おでかけ): recovers ~40% (or ~25% free) of maxStamina
                        next_s = math.min(S_max, s + outingGain)
                    elseif kind == "present" then
                        next_s = math.min(S_max, s + presentGain)
                    elseif kind == "exam" then
                        -- Automatic pre-exam stamina recovery (~50% of maxStamina)
                        local examRec = (t < disableTurn) and 0 or preExamAutoRec
                        next_s = math.min(S_max, s + examRec)
                    else
                        next_s = s
                    end

                    if legal then
                        local imm = imm_value(a, ps, cfg, t, examTomorrow, S_max, s, refreshRec)
                        local q = imm + pen + V[t + 1][next_r][next_s]
                        if day0Candidates and r == 0 and s == cur_s then
                            day0Candidates[#day0Candidates + 1] = {
                                stepType = a.stepType,
                                kind = a.kind,
                                label = describe_action(a, ps),
                                q = q,
                                imm = imm,
                                pen = pen,
                                nextStamina = next_s,
                                deltaStamina = next_s - s,
                                chosen = false,
                                _actionIndex = i,
                            }
                        end
                        if bestQ == nil or q > bestQ then
                            bestQ = q
                            bestChoice = {
                                action = a,
                                actionIndex = i,
                                next_s = next_s,
                                next_r = next_r,
                                imm = imm,
                                q = q,
                            }
                        end
                    end
                end

                if bestChoice then
                    V[t][r][s] = bestQ
                    policy[t][r][s] = bestChoice
                else
                    V[t][r][s] = V[t + 1][r][s]
                    policy[t][r][s] = nil
                end
            end
        end
        if day0Candidates then
            policy._day0Candidates = day0Candidates
        end
    end

    -- 7. Extract optimal day 0 action and reconstruct planned multi-day path.
    local p0 = policy[0][0][cur_s]
    if not p0 then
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
            candidates = fbCandidates,
            plan = fbPlan,
        }
    end

    local plan = {}
    local sim_s = cur_s
    local sim_r = 0
    local plannedRefreshes = 0
    local nextParts = {}
    for t = 0, H - 1 do
        local ch = policy[t] and policy[t][sim_r] and policy[t][sim_r][sim_s]
        if ch then
            if ch.action.kind == "refresh" then
                plannedRefreshes = plannedRefreshes + 1
            end
            plan[#plan + 1] = {
                stepNumber = days[t].stepNumber,
                stepType = ch.action.stepType,
                kind = ch.action.kind,
                startStamina = sim_s,
                endStamina = ch.next_s,
                imm = ch.imm,
            }
            if t >= 1 and #nextParts < 3 then
                nextParts[#nextParts + 1] = ch.action.stepType
            end
            sim_s = ch.next_s
            sim_r = ch.next_r
        end
    end

    local nextSuffix = ""
    if #nextParts > 0 then
        nextSuffix = " next=" .. table.concat(nextParts, "->")
    end
    local examTag = endsWithExam and string.format(" examHP=%d", sim_s) or ""
    local reason = string.format(
        "%s [DP H=%d 休=%d V=%.1f HP:%d->%d%s%s]",
        describe_action(p0.action, ps),
        H, plannedRefreshes, p0.q, cur_s, p0.next_s, examTag, nextSuffix
    )

    local candidates = policy._day0Candidates or {}
    for _, cand in ipairs(candidates) do
        if cand._actionIndex == p0.actionIndex then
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
        stepType = p0.action.stepType,
        reason = reason,
        value = p0.q,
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
        candidates = candidates,
        plan = plan,
    }
end

--- Choose the best step from `produce_options` given `produce_state`, `produce_schedule`, and `cfg`.
--- Returns `stepType` (string) and a human-readable `reason`.
function M.choose_step(ps, opts, schedule, cfg)
    local res = M.plan_dp(ps, opts, schedule, cfg)
    return res.stepType, res.reason
end

return M
