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

return M
