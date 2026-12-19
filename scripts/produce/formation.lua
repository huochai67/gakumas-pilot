local pilot = require("pilot")
local ui = require("lib.ui")

local M = {}
local stages = {
    support_select = { key = "autoSelectSupportCards", deck = "support", label = "支援卡" },
    memory_select = { key = "autoSelectMemoryCards", deck = "memory", label = "回忆卡" },
}
local rental_prompt = "ProduceMemorySelectRentalEnableConfirmSheetPresenter"

local function matches(expected, actual)
    return not expected or expected == "" or expected == actual
end

-- A manual step is a stopping point. On resume the caller reads the new
-- foreground stage, so it never re-enters the scenario or edits a skipped deck.
function M.run(cfg, result, allow_start)
    local stage = result.stage
    local produce = result.scenarioResult or cfg.produceId
    local idol = result.idolCardId or cfg.targetIdolCardId
    local decks = {}
    local auto_start = allow_start and cfg.autoSelectSupportCards == true and cfg.autoSelectMemoryCards == true
    local function fail(reason)
        return { ok = false, stage = stage, error = reason, message = "开局编成失败：" .. reason }
    end
    local function manual()
        result.stage = stage
        local step = stages[stage]
        if step and (cfg.autoSelectSupportCards == true or cfg.autoSelectMemoryCards == true) then
            result.handoff = "请手动编成" .. step.label .. "，进入下一步后继续"
        else
            result.handoff = "请检查阵容并确认开始培育后继续"
        end
        if next(decks) then
            result.message = step and ("已完成自动编成。" .. result.handoff) or "已完成自动编成，停在开局确认页"
        end
        return result
    end
    local function send(f, op)
        local reply = pilot.act.produce_formation({
            op = op, stage = stage, guard = f.guard, expectedLayer = f.layer,
            produceId = produce, idolCardId = idol, apCost = op == "start" and f.apCost or nil,
        })
        pilot.log("[prepare] " .. op .. " -> " .. tostring(reply.message))
        if not ui.requested(reply) then return nil, reply.message or reply.status end
        return reply
    end

    -- Each operation is issued at most once. Only fresh, matching model
    -- observations may advance this state machine.
    local phase, request, continued = "auto", nil, false
    local function advance()
        local step = stages[stage]
        if step and cfg[step.key] ~= true then return manual() end
        if not step and not (stage == "start_confirm" and auto_start) then
            return manual()
        end
        local prep = pilot.read.produce_prepare_state({includeFormation = true})
        local f = prep and prep.formation
        if type(f) ~= "table" then return end
        if not matches(produce, f.produceId) or not matches(idol, f.idolCardId)
            or not matches(cfg.produceGroupId, f.produceGroupId)
            or not matches(cfg.targetCharacterId, f.characterId)
            or not f.produceId or not f.idolCardId or not f.guard then
            return fail("编成剧本或偶像与目标不符")
        end
        produce, idol = f.produceId, f.idolCardId
        if type(f.problem) == "string" then return fail(f.problem) end
        -- Resuming after "prepare" has no local receipts. Only carry forward
        -- earlier slots the game still identifies as unmodified recommendations.
        if auto_start and result.alreadyAtFormation and not next(decks) and stage == f.stage
            and (stage == "memory_select" or stage == "start_confirm") then
            if f.supportRecommended and type(f.support) == "string" then decks.support = f.support end
            if stage == "start_confirm" and f.memoryRecommended and type(f.memory) == "string" then
                decks.memory = f.memory
            end
        end
        for key, deck in pairs(decks) do
            if deck ~= f[key] then return fail("已核对的阵容发生变化：" .. key) end
        end
        if f.stage ~= stage then
            if phase ~= "transition" or not (stages[f.stage] or f.stage == "start_confirm")
                or (stages[f.stage] and decks[stages[f.stage].deck]) then
                return fail("编成画面意外变化：" .. tostring(f.stage))
            end
            stage, phase, request = f.stage, "auto", nil
            return
        end
        if f.layer ~= "(none)" then
            if phase ~= "transition" or stage ~= "memory_select" or f.layer ~= rental_prompt then
                return fail("未预期的编成弹窗：" .. tostring(f.layer))
            end
            if not continued and f.canContinue then
                local reply, reason = send(f, "continue_without_rental")
                if not reply then return fail(reason) end
                continued = true
            end
            return
        end
        if stage == "start_confirm" then
            if not decks.support or not decks.memory or not f.supportRecommended or not f.memoryRecommended then
                return fail("无法核对两组推荐编成，请检查阵容")
            end
            if not f.canStart then return end
            if type(f.apCost) ~= "number" or f.apCost < 0 or type(f.ap) ~= "number" or f.ap < f.apCost then
                return fail("无法核对开局 AP")
            end
            local reply, reason = send(f, "start")
            if not reply then return fail(reason) end
            local confirmed = ui.wait_until(function()
                local ps = pilot.read.produce_state()
                if not ps or not ps.inProgress then return end
                if ps.produceId ~= produce or ps.idolCardId ~= idol then return fail("实际开局与目标不符") end
                if pilot.read.account().ap ~= f.ap - f.apCost then return end
                result.startedState = ps
                result.started, result.stage, result.message = true, "in_progress", "已完成编成并开始培育"
                return result
            end, 30000)
            return confirmed or fail("开局结果或 AP 消耗未确认，请核对游戏状态，未重复提交")
        end
        if phase == "auto" and f.canAuto then
            local reply, reason = send(f, "auto")
            if not reply then return fail(reason) end
            if type(reply.requestId) ~= "string" then return fail("缺少编成请求编号") end
            request, phase = reply.requestId, "verify"
        elseif phase == "verify" and f.requestId == request then
            if type(f.failure) == "string" then return fail(f.failure) end
            if type(f.resultDeck) ~= "string" or f.resultDeck == "" then return end
            if f.resultDeck ~= f[step.deck] then return fail(step.label .. "编成结果不一致") end
            if not f.canNext then return end
            decks[step.deck] = f.resultDeck
            local reply, reason = send(f, "next")
            if not reply then return fail(reason) end
            phase = "transition"
        end
    end
    return ui.wait_until(advance, 45000) or fail("等待编成超时，请检查桥接插件及游戏画面：" .. stage .. "/" .. phase)
end

-- Offline-testable upstream memory-loadout validation, generation & evaluation.
-- Separate from live UI formation clicks so callers and offline tools can rank
-- 4-memory loadouts combining ability stat/rating bonuses + engine-deck skill evaluation.

local function normalize_stat_bonus(src)
    local b = type(src) == "table" and src or {}
    return {
        vocal = tonumber(b.vocal) or 0,
        dance = tonumber(b.dance) or 0,
        visual = tonumber(b.visual) or 0,
        maxStamina = tonumber(b.maxStamina) or 0,
    }
end

--- Validate one candidate memory loadout against slot and conflict constraints.
--- Returns `true` or `false, reason`.
function M.validate_memory_loadout(loadout, opts)
    opts = opts or {}
    if type(loadout) ~= "table" then return false, "loadout must be a table" end
    local maxMemories = tonumber(opts.maxMemories) or 4
    local memoryIds = loadout.memoryIds or {}
    local memoryCards = loadout.memoryCards or {}
    local conflictKeys = loadout.conflictKeys or {}
    if #memoryIds > maxMemories then
        return false, string.format("exceeds max memories (%d > %d)", #memoryIds, maxMemories)
    end
    if #memoryCards > maxMemories then
        return false, string.format("exceeds max memory cards (%d > %d)", #memoryCards, maxMemories)
    end
    local seenIds = {}
    for _, id in ipairs(memoryIds) do
        if type(id) == "string" and id ~= "" then
            if seenIds[id] then return false, "duplicate memoryId: " .. id end
            seenIds[id] = true
        end
    end
    local seenKeys = {}
    for _, key in ipairs(conflictKeys) do
        if type(key) == "string" and key ~= "" then
            if seenKeys[key] then return false, "duplicate conflictKey: " .. key end
            seenKeys[key] = true
        end
    end
    return true
end

--- Build conflict-free K-memory loadouts (default K=4, capped at `maxLoadouts` <= 64)
--- from a pool of candidate memories. Each memory entry may supply:
--- `{ memoryId, conflictKey?, produceCard?, statBonus?, items?, extraRatingBonus? }`.
function M.build_memory_loadouts(memories, opts)
    opts = opts or {}
    memories = memories or {}
    local k = math.min(tonumber(opts.slots) or 4, #memories)
    local maxLoadouts = math.min(tonumber(opts.maxLoadouts) or 64, 64)
    if k <= 0 then return {} end

    local out = {}
    local chosen = {}
    local usedIds = {}
    local usedKeys = {}

    local function combine(startIdx)
        if #out >= maxLoadouts then return end
        if #chosen == k then
            local memoryIds, conflictKeys, memoryCards, items = {}, {}, {}, {}
            local vo, da, vi, hp, extraRating = 0, 0, 0, 0, 0
            for _, m in ipairs(chosen) do
                if m.memoryId and m.memoryId ~= "" then memoryIds[#memoryIds + 1] = m.memoryId end
                if m.conflictKey and m.conflictKey ~= "" then conflictKeys[#conflictKeys + 1] = m.conflictKey end
                if type(m.produceCard) == "table" and m.produceCard.id and m.produceCard.id ~= "" then
                    memoryCards[#memoryCards + 1] = m.produceCard
                end
                local sb = normalize_stat_bonus(m.statBonus)
                vo = vo + sb.vocal
                da = da + sb.dance
                vi = vi + sb.visual
                hp = hp + sb.maxStamina
                extraRating = extraRating + (tonumber(m.extraRatingBonus) or 0)
                for _, item in ipairs(m.items or {}) do
                    items[#items + 1] = item
                end
            end
            local id = (#memoryIds > 0) and table.concat(memoryIds, "+") or ("loadout-" .. tostring(#out + 1))
            out[#out + 1] = {
                id = id,
                memoryIds = memoryIds,
                conflictKeys = conflictKeys,
                memoryCards = memoryCards,
                statBonus = { vocal = vo, dance = da, visual = vi, maxStamina = hp },
                items = items,
                extraRatingBonus = extraRating,
            }
            return
        end
        local need = k - #chosen
        for i = startIdx, #memories - need + 1 do
            if #out >= maxLoadouts then return end
            local m = memories[i]
            local mid = m.memoryId
            local ckey = m.conflictKey
            if not (mid and mid ~= "" and usedIds[mid]) and not (ckey and ckey ~= "" and usedKeys[ckey]) then
                if mid and mid ~= "" then usedIds[mid] = true end
                if ckey and ckey ~= "" then usedKeys[ckey] = true end
                chosen[#chosen + 1] = m
                combine(i + 1)
                chosen[#chosen] = nil
                if mid and mid ~= "" then usedIds[mid] = nil end
                if ckey and ckey ~= "" then usedKeys[ckey] = nil end
            end
        end
    end

    combine(1)
    return out
end

--- Evaluate candidate memory loadouts using `pilot.solver.evaluate_memory_loadouts`.
--- Accepts either pre-built `req.loadouts` or `req.memories` (built via `build_memory_loadouts`).
function M.evaluate_memory_loadouts(req)
    assert(type(req) == "table", "memory evaluation request must be a table")
    local loadouts = req.loadouts
    if not loadouts and type(req.memories) == "table" then
        loadouts = M.build_memory_loadouts(req.memories, {
            slots = req.maxMemories or 4,
            maxLoadouts = req.maxLoadouts or 64,
        })
    end
    assert(type(loadouts) == "table" and #loadouts > 0, "no candidate memory loadouts to evaluate")
    local payload = {}
    for k, v in pairs(req) do
        if k ~= "memories" and k ~= "maxLoadouts" then payload[k] = v end
    end
    payload.loadouts = loadouts
    local result = pilot.solver.evaluate_memory_loadouts(payload)
    if type(result) == "table" and type(result.bestIndex) == "number" then
        result.bestLoadout = loadouts[result.bestIndex]
    end
    return result
end

return M
