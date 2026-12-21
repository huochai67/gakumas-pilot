-- One observer per produce run. Only compare progress inventories; cards in an
-- exam's hand/grave may have temporary modifiers and are not inventory changes.
local M = {}
M.__index = M

function M.new(cfg)
    return setmetatable({ enabled = cfg.recordDeckDecisions == true, examNumber = 0, serial = 0 }, M)
end

-- The analytics stream is local. Never pass diagnostic fields to an action.
function M:event(row)
    if not self.enabled or not self.started then return end
    local ok, id = pcall(pilot.record_produce_event, row)
    if ok then return id end
    pilot.warn("[produce.trace] " .. tostring(id))
end

function M:start(mode, cfg, args, ps)
    if not self.enabled then return end
    self.started = true
    self.runId = self:event({ kind = "produce_start", mode = mode, config = cfg, state = ps,
        produceRunId = type(args.produceRunId) == "string" and args.produceRunId or nil })
    if ps and ps.inProgress then
        self:observe(ps, (mode == "settle" or ps.status == "End" or ps.status == "Result") and "settlement" or "start")
    end
end

function M:decision_id()
    if not self.started then return end
    self.serial = self.serial + 1
    return tostring(self.runId) .. ":produce:" .. self.serial
end

-- Seal only observations known to belong to this step. A transition can skip
-- an automatic audition, or attach midway through a day after a restart.
function M:close_day(ps, boundary)
    local row = self.day
    if not row then return end
    self.day = nil
    row.kind, row.boundary = "produce_day", boundary
    local after = ps and ps.stepNumber == row.stepNumber and ps or nil
    -- Automatic transitions have no selectable schedule screen. Keep the
    -- first next-step observation explicit, never attribute its gains to the
    -- previous action as if an exact end-of-day receipt had been observed.
    if not after and ps and ps.stepNumber == row.stepNumber + 1 then
        row.nextObservation = ps
        local last = self.lastState
        -- The audition briefing can expose the completed previous step just
        -- before the game automatically enters the next one.
        if last and last.stepNumber == row.stepNumber and last.status == "SelectNextStep"
            and last.offeredStepNumber == ps.stepNumber and last.produceId == ps.produceId
            and last.idolCardId == ps.idolCardId and last.deckContext then
            after, row.afterSource = last, "before_auto_step"
        end
    end
    row.after = after
    local entered = row.entered or (after and after.stepType)
    if entered and entered ~= "Unknown" then row.confirmed = entered == row.choice.step end
    if after then
        row.delta = {}
        for _, key in ipairs({"vocal","dance","visual","stamina","maxStamina","producePoint","voteCount","star"}) do
            if type(after[key]) == "number" and type(row.before[key]) == "number" then
                row.delta[key] = after[key] - row.before[key]
            end
        end
    else
        row.lastObserved = self.lastState
    end
    self:event(row)
end

function M:begin_day(ps, number, choice, options, origin)
    local row = { kind = "day_start", stepNumber = number, week = ps.week, day = ps.day,
        before = ps, choice = choice, options = options, origin = origin, decisionId = self:decision_id() }
    self.day = row
    self.lastState = nil
    self:event(row)
end

function M:schedule(ps, opts, chosen, reason, planning)
    if not self.started then return end
    local full = self:checkpoint("schedule")
    if full and full.stepNumber == ps.stepNumber and full.pendingStepNumber == opts.pendingStepNumber
        and full.produceId == ps.produceId and full.idolCardId == ps.idolCardId and
        (not full.error or full.error == "") then
        ps = full
    end
    self:close_day(ps, "next_schedule")
    self:begin_day(ps, opts.pendingStepNumber, { step = chosen, reason = reason, planning = planning },
        opts, "schedule")
end

function M:finish(status, reason)
    if not self.started then return end
    self:flush_exam()
    self:close_day(nil, status)
    self:event({kind = "produce_end", status = status, reason = reason, score = self.lastScore, rank = self.lastRank})
    self.started = false
end

function M:__close(err)
    if self.started then
        -- Async host errors may unwind as a Lua function. Its address isn't
        -- a useful diagnostic. The host records a typed script_error separately.
        local reason = type(err) == "string" and err or (err and "script_error" or "early return")
        self:finish(err and "interrupted" or "incomplete", reason)
    end
end

local function emit(fn, row)
    row.version = 2
    local ok, err = pcall(fn, row)
    if not ok then pilot.warn("[produce.trace] " .. tostring(err)) end
end

local function customized(a, b)
    -- `customizing` is a transient flag. A swap of recipes can keep the
    -- total count unchanged, so compare the actual branches as well.
    if type(a.customizeCount) ~= "number" or type(b.customizeCount) ~= "number" then return false end
    if a.customizeCount ~= b.customizeCount then return true end
    if type(a.customizes) ~= "table" or type(b.customizes) ~= "table" then return false end
    if #a.customizes ~= #b.customizes then return true end
    for _, old in ipairs(a.customizes) do
        local same = false
        for _, new in ipairs(b.customizes) do
            if old.id == new.id and old.customizeCount == new.customizeCount then same = true; break end
        end
        if not same then return true end
    end
    return false
end

function M:observe(ps, source, action)
    if not self.enabled or not ps then return end
    if self.started and not self.initial and ps.inProgress and ps.deckContext and
        (not ps.error or ps.error == "") then
        self.initial = true
        self:event({kind = "produce_initial", source = source, state = ps,
            fromBeginning = ps.stepNumber == 0})
    end
    if self.started and type(ps.stepNumber) == "number" and ps.stepNumber > 0 and
        (not ps.error or ps.error == "") then
        if self.day and ps.stepNumber > self.day.stepNumber then
            self:close_day(ps, "step_advanced")
        end
        if not self.day and source ~= "schedule" and source ~= "settlement" and
            (ps.inProgressStep or source == "exam_start" or ps.inProgress and ps.status ~= "SelectNextStep") then
            self:begin_day(ps, ps.stepNumber, {step = ps.stepType}, ps.currentOptions, "first_observation")
        end
        if self.day and self.day.stepNumber == ps.stepNumber then
            self.lastState = ps
            if not self.day.entered and ps.stepType and ps.stepType ~= "Unknown" then
                self.day.entered = ps.stepType
                self:event({kind = "day_entered", decisionId = self.day.decisionId, stepNumber = ps.stepNumber,
                    stepType = ps.stepType, matches = ps.stepType == self.day.choice.step, state = ps})
            end
        end
        if self.pendingCard and self.pendingCard.stepNumber and self.pendingCard.stepNumber ~= ps.stepNumber then
            self.pendingCard = nil
        end
    end
    if type(ps.deckContext) ~= "table" then return end
    local ctx = ps.deckContext
    if type(ctx.cards) ~= "table" or #ctx.cards == 0 then return end
    for _, message in ipairs(ctx.errors or {}) do
        if message:find("^cards:") then return end -- not a mass deletion
    end
    local current = {}
    for _, c in ipairs(ctx.cards) do
        if not c.number or current[c.number] then return end
        current[c.number] = c
    end
    local previous = self.cards
    self.cards = current
    if not previous then
        emit(pilot.record_deck_change, {
            source = source, kind = "baseline", stepNumber = ps.stepNumber,
            produceId = ps.produceId, idolCardId = ps.idolCardId, cards = ctx.cards,
        })
        return
    end
    local changes = {}
    local function add(kind, before, after)
        changes[#changes + 1] = { kind = kind, before = before, after = after }
    end
    for _, c in ipairs(ctx.cards) do
        local old = previous[c.number]
        if not old then
            add("acquire", nil, c)
        elseif c.id ~= old.id then
            add("replace", old, c)
        else
            if old.upgradeCount ~= c.upgradeCount then add("upgrade", old, c) end
            if customized(old, c) then add("customize", old, c) end
            if old.deleted ~= c.deleted then add(c.deleted and "delete" or "restore", old, c) end
        end
    end
    for number, old in pairs(previous) do
        if not current[number] and not old.deleted then add("removed", old, nil) end
    end
    if #changes > 0 then
        local pending = self.pendingCard
        if pending then
            local matches, observed, changed = {}, {}, false
            for _, change in ipairs(changes) do
                if change.kind == "acquire" and change.after.id == pending.resourceId then
                    matches[#matches + 1] = change.after.number
                    observed[#observed + 1] = {number = change.after.number, upgradeCount = change.after.upgradeCount,
                        originType = change.after.originType}
                    -- A support effect can strengthen a newly awarded card before
                    -- the next read. Retain both levels and flag an uncertain match.
                    if pending.upgradeCount ~= nil and change.after.upgradeCount ~= pending.upgradeCount then
                        changed = true
                    end
                end
            end
            if #matches > 0 then
                self:event({kind = "card_observed", decisionId = pending.decisionId,
                    stepNumber = ps.stepNumber, source = source, resourceId = pending.resourceId,
                    numbers = matches, observed = observed, offeredUpgradeCount = pending.upgradeCount,
                    upgradeMismatch = changed, ambiguous = changed or #matches > 1 or #changes > 1})
                self.pendingCard = nil
            end
        end
        -- source names the observation point, not necessarily the cause. Multiple
        -- rewards and automatic support effects can resolve in the same interval.
        emit(pilot.record_deck_change, {
            source = source, kind = "delta", stepNumber = ps.stepNumber, stepType = ps.stepType,
            relatedAction = action, changes = changes, errors = ctx.errors,
        })
    end
end

-- Additional reads for attribution must never replay or block a game action on failure.
function M:checkpoint(source, action)
    if not self.enabled then return end
    if action then
        action.decisionId = action.decisionId or self:decision_id()
        self:event({kind = "checkpoint", source = source, decisionId = action.decisionId, action = action})
        if action.resourceType == "ProduceCard" and action.resourceId and
            (action.requested or action.buyClicked) then
            self.pendingCard = {resourceId = action.resourceId, upgradeCount = action.upgradeCount,
                decisionId = action.decisionId, stepNumber = action.stepNumber or (self.day and self.day.stepNumber)}
        end
    end
    local ok, ps = pcall(pilot.read.produce_state, { includeDeckContext = true })
    if not ok then
        self:event({kind = "observation_missing", source = source, reason = tostring(ps)})
        pilot.warn("[produce.trace] " .. tostring(ps))
        return
    end
    self:observe(ps, source, action)
    if source == "before_bulk_reward" or source == "before_selector" or source == "before_customize" then
        self:event({kind = "checkpoint_state", source = source, state = ps})
    end
    if action then
        self:event({kind = "checkpoint_state", source = source, decisionId = action.decisionId, state = ps})
    end
    return ps
end

function M:exam_start(ex, meta, opts)
    if not self.enabled then return end
    self:flush_exam()
    local ps = self:checkpoint("exam_start")
    self.examNumber = self.examNumber + 1
    self.exam = { examNumber = self.examNumber, phase = meta.phase, stepType = ex.stepType,
        stepNumber = ps and ps.stepNumber, lastObservedScore = ex.score }
    emit(pilot.record_exam_start, {
        source = "exam_state", examNumber = self.examNumber, phase = meta.phase,
        stepNumber = self.exam.stepNumber, state = ps, exam = ex, options = opts,
        -- A resumed exam must not be treated as a fresh opening by offline consumers.
        opening = ex.currentTurn == 1 and (ex.examCardPlayCount or 0) == 0,
    })
end

function M:exam_result(result)
    local exam = self.exam
    if not exam or not result then return end
    if exam.phase == "lesson" then
        if type(result.lessonScore) ~= "number" then
            exam.missingReason = result.lessonMissingReason
            return
        end
        exam.score = result.lessonScore
        exam.source = result.lessonScoreSource
    elseif result.active then
        exam.audition = result
        if result.isComplete == false or type(result.score) ~= "number" then return end
        exam.score = result.score
        exam.source = (type(result.source) == "string" and result.source ~= "") and result.source or "exam_result"
    else
        return
    end
    exam.missingReason = nil
    self:flush_exam()
end

function M:flush_exam()
    local exam = self.exam
    if not exam then return end
    self.exam = nil
    if exam.score == nil then
        exam.source = "unconfirmed"
        exam.missingReason = exam.missingReason or "no completed exam result observed"
    end
    emit(pilot.record_exam_result, exam)
end

function M:settlement(screen, ps)
    if not self.enabled then return end
    self:flush_exam()
    if self.settlementScreen == screen and self.lastScore ~= nil and self.lastRank then return end
    if not ps then
        local ok, value = pcall(pilot.read.produce_state, {includeEvaluation = true, includeDeckContext = true})
        if not ok then pilot.warn("[produce.trace] " .. tostring(value)); return end
        ps = value
    end
    if not ps then return end
    self:observe(ps, "settlement")
    if not ps.error or ps.error == "" then
        self:close_day(ps, "settlement")
        if self.settlementScreen ~= screen then
            self.settlementScreen = screen
            self:event({kind = "settlement", screen = screen, state = ps})
        end
    end
    local evaluation = ps.evaluation
    if type(evaluation) ~= "table" then evaluation = {missingReason = "evaluation unavailable"} end
    local score = tonumber(evaluation.score)
    local rank = type(evaluation.rank) == "string" and evaluation.rank or nil
    -- The score and grade can appear on different screens. Keep their
    -- provenance separate and carry only observed values within this run.
    if rank == "" then rank = nil end
    if score ~= nil then self.scoreSource = evaluation.source end
    if rank then self.rankScreen = screen end
    score, rank = score or self.lastScore, rank or self.lastRank
    if self.lastScreen and self.lastScore == score and self.lastRank == rank then return end
    self.lastScreen, self.lastScore, self.lastRank = screen, score, rank
    emit(pilot.record_produce_evaluation, {
        source = screen, score = score, rank = rank, scoreSource = self.scoreSource, rankScreen = self.rankScreen,
        evaluation = evaluation, produceId = ps.produceId, idolCardId = ps.idolCardId,
        produceScore = ps.produceScore, vocal = ps.vocal, dance = ps.dance, visual = ps.visual,
    })
end

return M
