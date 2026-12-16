-- Evaluate one captured schedule and drink inventory without touching the game or saved settings.
local pilot = require("pilot")
local config = require("produce.config")
local handlers = require("produce.handlers")
local planner = require("produce.planner")

local function example()
    local state = {
        stamina = 11, maxStamina = 30, producePoint = 160, pendingStepNumber = 4,
        vocal = 360, dance = 290, visual = 310,
        vocalGrowthRatePermil = 200, danceGrowthRatePermil = 120, visualGrowthRatePermil = 80,
        vocalLimit = 1500, danceLimit = 1500, visualLimit = 1500,
    }
    local schedule = {
        refreshRecoveryPermil = 500, remainRefreshCount = 2,
        days = {
            { stepNumber = 4, stepTypes = { "LessonVocalSp|lesson", "EventActivity|outing", "Shop|shop", "Refresh|refresh" } },
            { stepNumber = 5, stepTypes = { "EventSchool|event" } },
            { stepNumber = 6, stepTypes = { "LessonDanceNormal|lesson", "EventActivity|outing", "Refresh|refresh" } },
            { stepNumber = 7, stepTypes = { "AuditionMid1|exam" } },
        },
    }
    return state, schedule
end

-- Between schedule screens the selectable cells may be absent. Recover the pending
-- day's choices from produce_state or the schedule, never from the example run.
local function pending_options(ps, opts, schedule)
    if #(opts.cells or {}) > 0 or #(opts.selectableStepTypes or {}) > 0 then return opts end
    local pending = 0
    for _, n in ipairs({ opts.pendingStepNumber or 0, ps.pendingStepNumber or 0,
            ps.offeredStepNumber or 0, ps.stepNumber or 0, schedule.pendingStepNumber or 0 }) do
        if n > 0 then pending = n; break end
    end
    local choices = ps.selectableOptions or {}
    local refresh = ps.refreshAvailable == true
    if #choices == 0 then
        for _, day in ipairs(schedule.days or {}) do
            if day.stepNumber == pending or (pending == 0 and day.selectedStepType == "Unknown") then
                pending = day.stepNumber
                choices = day.selectableStepTypes or day.stepTypes or {}
                refresh = refresh or day.refreshAvailable == true
                break
            end
        end
    end
    local selectable, cells = {}, {}
    for i, entry in ipairs(choices) do
        local step, kind = entry:match("^([^|]+)|?(.*)$")
        if step and step ~= "Unknown" then
            selectable[#selectable + 1] = step
            if step == "Refresh" then
                refresh = true
            else
                cells[#cells + 1] = { index = i, stepType = step, kind = kind, selectable = true }
            end
        end
    end
    return { pendingStepNumber = pending, refreshAvailable = refresh, selectableStepTypes = selectable, cells = cells }
end

local function overflow_plan(dm, cfg, ps)
    if not dm or not dm.active or #(dm.items or {}) == 0 then return end
    local count = math.max(1, math.floor(dm.discardCount or 1))
    local slots, discarded, kept = handlers.pick_drinks_to_discard(dm.items, count, cfg, ps)
    -- Preserve the duplicate adjustments from the ranking, in original slot order.
    local scores = {}
    for _, entry in ipairs(discarded) do scores[entry.item] = entry.score end
    for _, entry in ipairs(kept) do scores[entry.item] = entry.score end
    local result = { discardSlots = slots, scores = {} }
    for i, item in ipairs(dm.items) do result.scores[i] = scores[item] end
    return result
end

return function(snapshot)
    local ps = snapshot.produce_state or {}
    local live = ps.inProgress == true
    local cfg = config.resolve(nil, ps, snapshot.config or {})
    local state, schedule, options = ps, snapshot.produce_schedule or {}, snapshot.produce_options or {}
    if not live then
        state, schedule = example()
        options = {}
    end
    local dp = planner.plan_dp(state, pending_options(state, options, schedule), schedule, cfg)
    pilot.config.array(dp.plan)
    pilot.config.array(dp.candidates)
    local scores = pilot.config.array()
    for i, drink in ipairs(ps.drinks or {}) do scores[i] = handlers.score_drink(drink, cfg, ps) end
    return {
        live = live,
        dp = dp,
        drinkScores = scores,
        overflow = overflow_plan(snapshot.produce_drink_max, cfg, ps),
    }
end
