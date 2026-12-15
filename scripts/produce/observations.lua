-- One observer per produce run. Only compare progress inventories; cards in an
-- exam's hand/grave may have temporary modifiers and are not inventory changes.
local M = {}
M.__index = M

function M.new(cfg)
    return setmetatable({ enabled = cfg.recordDeckDecisions == true, examNumber = 0 }, M)
end

local function emit(fn, row)
    row.version = 2
    local ok, err = pcall(fn, row)
    if not ok then pilot.warn("[produce.trace] " .. tostring(err)) end
end

local function customized(a, b)
    -- `customizing` is a transient UI flag. A swap of recipes can keep the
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
    if not self.enabled or not ps or type(ps.deckContext) ~= "table" then return end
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
    local ok, ps = pcall(pilot.read.produce_state, { includeDeckContext = true })
    if not ok then pilot.warn("[produce.trace] " .. tostring(ps)); return end
    self:observe(ps, source, action)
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
        exam.source = "exam_result"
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
    if self.lastScreen == screen and self.lastScore ~= nil and self.lastRank then return end
    if not ps then
        local ok, value = pcall(pilot.read.produce_state, {includeEvaluation = true, includeDeckContext = true})
        if not ok then pilot.warn("[produce.trace] " .. tostring(value)); return end
        ps = value
    end
    if not ps then return end
    self:observe(ps, "settlement")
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
