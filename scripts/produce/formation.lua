local pilot = require("pilot")
local ui = require("lib.ui")

local M = {}
local stages = {
    support_select = { key = "autoSelectSupportCards", deck = "support", label = "支援卡" },
    memory_select = { key = "autoSelectMemoryCards", deck = "memory", label = "回忆卡" },
    selection_memory_select = { key = "autoSelectMemoryCards", deck = "memory", label = "预选回忆" },
}
local rental_prompt = "ProduceMemorySelectRentalEnableConfirmSheetPresenter"

local function is_memory_stage(stage)
    return stage == "memory_select" or stage == "selection_memory_select"
end

local function matches(expected, actual)
    return not expected or expected == "" or expected == actual
end

local function same_id_set(a, b)
    if type(a) ~= "table" or type(b) ~= "table" or #a ~= #b or #a == 0 then
        return false
    end
    local counts = {}
    for _, id in ipairs(a) do
        counts[id] = (counts[id] or 0) + 1
    end
    for _, id in ipairs(b) do
        local n = counts[id]
        if not n or n <= 0 then return false end
        counts[id] = n - 1
    end
    return true
end

local function concat_arrays(a, b)
    local out = {}
    if type(a) == "table" then
        for _, v in ipairs(a) do out[#out + 1] = v end
    end
    if type(b) == "table" then
        for _, v in ipairs(b) do out[#out + 1] = v end
    end
    return out
end

local function count_eligible_memories(memories)
    if type(memories) ~= "table" then return 0 end
    local count = 0
    for _, m in ipairs(memories) do
        if type(m) == "table" and type(m.memoryId) == "string" and m.memoryId ~= ""
            and not m.isRental and m.selectable ~= false then
            count = count + 1
        end
    end
    return count
end

local function build_live_memory_request(cand, baseline_ids)
    local fc = type(cand.forecast) == "table" and cand.forecast or {}
    local fe = fc.finalExam
    if type(fe) ~= "table" or type(fe.turn) ~= "number" or fe.turn <= 0
        or type(fe.scoreCurve) ~= "table" or #fe.scoreCurve < 2 then
        return nil, "unsupported scenario or missing finalExam forecast"
    end
    local is_selection = cand.isSelectionMemory == true or cand.stage == "selection_memory_select"
    local slots = tonumber(cand.slotLimitCount) or (is_selection and 1 or 4)
    local eligible = count_eligible_memories(cand.memories)
    if eligible < slots then
        return nil, string.format("only %d/%d eligible owned memories", eligible, slots)
    end
    local blocked = concat_arrays(fc.disabledCardIds, fc.excludedCardIds)
    return {
        produceId = cand.produceId,
        idolCardId = cand.idolCardId,
        producerLevel = fc.producerLevel or 60,
        isSelectionMemory = is_selection,
        baseStats = cand.idolStats or {},
        finalExam = fe,
        baseDeck = cand.baseDeck or {},
        items = cand.baseItems or {},
        supportCards = cand.supportCards or {},
        future = fc.future,
        blocked = blocked,
        maxMemories = slots,
        baselineMemoryIds = baseline_ids,
        recommendedMemoryIds = cand.recommendedMemoryIds,
        equippedMemoryIds = cand.equippedMemoryIds,
        memories = cand.memories,
    }
end

-- A manual step is a stopping point. On resume the caller reads the new
-- foreground stage, so it never re-enters the scenario or edits a skipped deck.
function M.run(cfg, result, allow_start, trace)
    local stage = result.stage
    local produce = result.scenarioResult or cfg.produceId
    local idol = result.idolCardId or cfg.targetIdolCardId
    local decks = {}
    local is_hif_final = result.isHifFinalRound == true
    local function auto_start_allowed()
        return allow_start and cfg.autoSelectMemoryCards == true
            and (is_hif_final or cfg.autoSelectSupportCards == true)
    end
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
    local function send(f, op, extra)
        local params = {
            op = op, stage = stage, guard = f.guard, expectedLayer = f.layer,
            produceId = produce, idolCardId = idol, apCost = op == "start" and f.apCost or nil,
        }
        if type(extra) == "table" then
            for k, v in pairs(extra) do params[k] = v end
        end
        local reply = pilot.act.produce_formation(params)
        pilot.log("[prepare] " .. op .. " -> " .. tostring(reply.message))
        if not ui.requested(reply) then return nil, reply.message or reply.status end
        return reply
    end

    -- Each operation is issued at most once. Only fresh, matching model
    -- observations may advance this state machine.
    local phase, request, continued = "auto", nil, false
    local memory_chosen_by_solver, memory_solver_fallback = false, false
    local baseline_captured, baseline_ids, baseline_deck = false, nil, nil
    local expected_memory_deck, memory_solver_summary = nil, nil
    local pinned_selection_id = (type(cfg.selectionMemoryId) == "string" and cfg.selectionMemoryId ~= "")
        and cfg.selectionMemoryId or nil

    local function memory_solver_enabled()
        return is_memory_stage(stage)
            and not memory_solver_fallback
            and cfg.useMemorySolver ~= false
            and cfg.useDeckSolver ~= false
            and type(pilot.read) == "table"
            and type(pilot.read.produce_memory_candidates) == "function"
            and type(pilot.solver) == "table"
            and type(pilot.solver.evaluate_memory_loadouts) == "function"
    end

    local function finish_memory_with_baseline(f)
        if not f.canNext then return end
        decks.memory = baseline_deck
        local reply, reason = send(f, "next")
        if not reply then return fail(reason) end
        phase = "transition"
    end

    local function advance()
        local step = stages[stage]
        if step and cfg[step.key] ~= true then return manual() end
        if not step and (stage ~= "start_confirm" or not allow_start or cfg.autoSelectMemoryCards ~= true) then
            return manual()
        end
        local prep = pilot.read.produce_prepare_state({includeFormation = true})
        local f = prep and prep.formation
        if type(f) ~= "table" then return end
        if f.isHifFinalRound == true then is_hif_final = true end
        if not step and not auto_start_allowed() then
            return manual()
        end
        if not matches(produce, f.produceId) or not matches(idol, f.idolCardId)
            or not matches(cfg.produceGroupId, f.produceGroupId)
            or not matches(cfg.targetCharacterId, f.characterId)
            or not f.produceId or not f.idolCardId or not f.guard then
            return fail("编成剧本或偶像与目标不符")
        end
        produce, idol = f.produceId, f.idolCardId
        if type(f.problem) == "string" then return fail(f.problem) end
        -- Resuming after "prepare" has no local receipts. Only carry forward
        -- earlier slots the game still identifies as unmodified recommendations
        -- or bridge-verified solver memory decks.
        if auto_start_allowed() and result.alreadyAtFormation and not next(decks) and stage == f.stage
            and (is_memory_stage(stage) or stage == "start_confirm") then
            if f.supportRecommended and type(f.support) == "string" then decks.support = f.support end
            if stage == "start_confirm" and type(f.memory) == "string"
                and (f.memoryRecommended or f.memorySelectedBySolver == true) then
                decks.memory = f.memory
                if f.memorySelectedBySolver == true and not f.memoryRecommended then
                    memory_chosen_by_solver = true
                end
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
            local support_ok = is_hif_final or (decks.support and f.supportRecommended)
            local memory_ok = decks.memory and (f.memoryRecommended
                or (memory_chosen_by_solver and f.memorySelectedBySolver == true))
            if not support_ok or not memory_ok then
                return fail(is_hif_final
                    and "无法核对预选回忆编成，请检查阵容"
                    or "无法核对两组推荐编成，请检查阵容")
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

        -- Memory solver flow on `memory_select` and `selection_memory_select` (H.I.F Main 1-slot).
        if phase == "baseline_verify" and f.requestId == request then
            if type(f.failure) == "string" then return fail(f.failure) end
            if type(f.resultDeck) ~= "string" or f.resultDeck == "" then return end
            if f.resultDeck ~= f.memory then return fail("回忆卡编成结果不一致") end
            baseline_captured, baseline_deck, request, phase = true, f.resultDeck, nil, "auto"
            return
        elseif phase == "solver_verify" then
            if type(f.memory) ~= "string" or f.memory == "" or f.memory ~= expected_memory_deck then
                return fail("回忆卡编成结果不一致")
            end
            if not f.canNext then return end
            decks.memory = f.memory
            result.memorySolver = memory_solver_summary
            local reply, reason = send(f, "next")
            if not reply then return fail(reason) end
            phase = "transition"
            return
        elseif phase == "auto" and stage == "selection_memory_select" and pinned_selection_id then
            if type(pilot.read) ~= "table" or type(pilot.read.produce_memory_candidates) ~= "function" then
                return fail("无法读取预选回忆候选以核对指定预选回忆")
            end
            local ok_read, cand = pcall(pilot.read.produce_memory_candidates)
            if not ok_read or type(cand) ~= "table" or cand.active ~= true then
                return fail("无法读取预选回忆候选：" .. tostring(type(cand) == "table" and cand.error or cand))
            elseif cand.produceId ~= produce or cand.idolCardId ~= idol or cand.layer ~= "(none)" then
                return fail("预选回忆候选与当前编成画面不符")
            elseif cand.guard ~= f.guard then
                return
            end
            local matched_memory = nil
            for _, m in ipairs(cand.memories or {}) do
                if type(m) == "table" and m.memoryId == pinned_selection_id then
                    matched_memory = m
                    break
                end
            end
            if not matched_memory
                or matched_memory.isRental == true
                or matched_memory.selectable == false
                or matched_memory.isSelectionMemory == false
                or (matched_memory.idolCardId ~= nil and matched_memory.idolCardId ~= "" and matched_memory.idolCardId ~= idol)
                or (matched_memory.characterId ~= nil and matched_memory.characterId ~= "" and not matches(cfg.targetCharacterId, matched_memory.characterId)) then
                return fail("指定的预选回忆不可用或不匹配：" .. pinned_selection_id)
            end
            -- Optionally run memory_solver telemetry for audit/comparison while strictly selecting the pinned memory.
            if memory_solver_enabled() then
                local eval_req = build_live_memory_request(cand, cand.recommendedMemoryIds or cand.equippedMemoryIds)
                if eval_req then
                    local ok_solve, eval_res = pcall(pilot.solver.evaluate_memory_loadouts, eval_req)
                    if ok_solve and type(eval_res) == "table" and type(eval_res.bestMemoryIds) == "table" then
                        memory_solver_summary = {
                            pinnedMemoryId = pinned_selection_id,
                            bestId = eval_res.bestId,
                            bestMemoryIds = eval_res.bestMemoryIds,
                            baselineId = eval_res.baselineId,
                            baselineDelta = eval_res.baselineDelta,
                            eligibleMemoryCount = eval_res.eligibleMemoryCount,
                            prescreenedCount = eval_res.prescreenedCount,
                            evaluatedLoadoutCount = eval_res.evaluatedLoadoutCount,
                            samples = eval_res.samples,
                            elapsedMs = eval_res.elapsedMs,
                        }
                        local solver_event = {
                            kind = "memory_solver",
                            stage = stage,
                            produceId = produce,
                            idolCardId = idol,
                            pinnedMemoryId = pinned_selection_id,
                            bestId = memory_solver_summary.bestId,
                            bestMemoryIds = memory_solver_summary.bestMemoryIds,
                            baselineId = memory_solver_summary.baselineId,
                            baselineDelta = memory_solver_summary.baselineDelta,
                            eligibleMemoryCount = memory_solver_summary.eligibleMemoryCount,
                            prescreenedCount = memory_solver_summary.prescreenedCount,
                            evaluatedLoadoutCount = memory_solver_summary.evaluatedLoadoutCount,
                            samples = memory_solver_summary.samples,
                            elapsedMs = memory_solver_summary.elapsedMs,
                        }
                        if trace and trace.event then
                            trace:event(solver_event)
                        elseif cfg.recordDeckDecisions ~= false and type(pilot.record_produce_event) == "function" then
                            pcall(pilot.record_produce_event, solver_event)
                        end
                    end
                end
            end
            pilot.log("[prepare] selectionMemoryId pin verified -> selecting " .. pinned_selection_id)
            local prep2 = pilot.read.produce_prepare_state({includeFormation = true})
            local f2 = prep2 and prep2.formation
            if type(f2) ~= "table" or f2.stage ~= stage or f2.layer ~= "(none)"
                or f2.produceId ~= produce or f2.idolCardId ~= idol or type(f2.problem) == "string" then
                return fail("预选回忆核对期间编成画面发生变化")
            end
            for key, deck in pairs(decks) do
                if deck ~= f2[key] then return fail("已核对的阵容发生变化：" .. key) end
            end
            local reply, reason = send(f2, "select_memories", { memoryIds = { pinned_selection_id } })
            if not reply then return fail(reason or "select_memories failed") end
            if type(reply.selectedDeck) ~= "string" or reply.selectedDeck == "" then
                return fail("缺少预选回忆核对摘要")
            end
            expected_memory_deck = reply.selectedDeck
            memory_chosen_by_solver = true
            phase = "solver_verify"
            return
        elseif phase == "auto" and memory_solver_enabled() then
            local ok_read, cand = pcall(pilot.read.produce_memory_candidates)
            if not ok_read or type(cand) ~= "table" or cand.active ~= true then
                pilot.warn("[prepare] produce_memory_candidates unavailable, falling back to auto: "
                    .. tostring(type(cand) == "table" and cand.error or cand))
                memory_solver_fallback = true
                if baseline_deck and baseline_deck == f.memory and f.memoryRecommended then
                    return finish_memory_with_baseline(f)
                end
            elseif cand.produceId ~= produce or cand.idolCardId ~= idol or cand.layer ~= "(none)" then
                return fail("回忆卡候选与当前编成画面不符")
            elseif cand.guard ~= f.guard then
                return
            else
                local eval_req, req_err = build_live_memory_request(cand, baseline_ids)
                if not eval_req then
                    pilot.log("[prepare] memory solver skipped (" .. tostring(req_err) .. "), falling back to auto")
                    memory_solver_fallback = true
                    if baseline_deck and baseline_deck == f.memory and f.memoryRecommended then
                        return finish_memory_with_baseline(f)
                    end
                else
                    local has_rec = (type(cand.recommendedMemoryIds) == "table" and #cand.recommendedMemoryIds > 0)
                        or (f.memoryRecommended and not cand.equippedHasRental
                            and type(cand.equippedMemoryIds) == "table" and #cand.equippedMemoryIds > 0)
                    if not has_rec and not baseline_captured and f.canAuto then
                        local reply, reason = send(f, "auto")
                        if not reply then return fail(reason) end
                        if type(reply.requestId) ~= "string" then return fail("缺少编成请求编号") end
                        request, phase = reply.requestId, "baseline_verify"
                        return
                    end
                    if not baseline_ids then
                        if type(cand.recommendedMemoryIds) == "table" and #cand.recommendedMemoryIds > 0 then
                            baseline_ids = cand.recommendedMemoryIds
                        elseif f.memoryRecommended and not cand.equippedHasRental
                            and type(cand.equippedMemoryIds) == "table" and #cand.equippedMemoryIds > 0 then
                            baseline_ids = cand.equippedMemoryIds
                        elseif stage == "selection_memory_select"
                            and type(cand.equippedMemoryIds) == "table" and #cand.equippedMemoryIds > 0 then
                            baseline_ids = cand.equippedMemoryIds
                        end
                        eval_req.baselineMemoryIds = baseline_ids
                    end

                    local ok_solve, eval_res = pcall(pilot.solver.evaluate_memory_loadouts, eval_req)
                    if not ok_solve or type(eval_res) ~= "table"
                        or type(eval_res.bestMemoryIds) ~= "table" or #eval_res.bestMemoryIds == 0 then
                        pilot.warn("[prepare] memory solver failed, falling back to auto: " .. tostring(eval_res))
                        memory_solver_fallback = true
                        if baseline_deck and baseline_deck == f.memory and f.memoryRecommended then
                            return finish_memory_with_baseline(f)
                        end
                    else
                        local best_ids = eval_res.bestMemoryIds
                        local delta_str = type(eval_res.baselineDelta) == "number"
                            and string.format("%+.1f", eval_res.baselineDelta) or "n/a"
                        pilot.log(string.format(
                            "[prepare] memory solver: eligible=%s pool=%s loadouts=%s samples=%s elapsed=%sms best=%s deltaVsBaseline=%s",
                            tostring(eval_res.eligibleMemoryCount or "?"),
                            tostring(eval_res.prescreenedCount or "?"),
                            tostring(eval_res.evaluatedLoadoutCount or "?"),
                            tostring(eval_res.samples or "?"),
                            tostring(eval_res.elapsedMs or "?"),
                            table.concat(best_ids, ","),
                            delta_str
                        ))
                        memory_solver_summary = {
                            bestId = eval_res.bestId,
                            bestMemoryIds = best_ids,
                            baselineId = eval_res.baselineId,
                            baselineDelta = eval_res.baselineDelta,
                            eligibleMemoryCount = eval_res.eligibleMemoryCount,
                            prescreenedCount = eval_res.prescreenedCount,
                            evaluatedLoadoutCount = eval_res.evaluatedLoadoutCount,
                            samples = eval_res.samples,
                            elapsedMs = eval_res.elapsedMs,
                        }
                        local solver_event = {
                            kind = "memory_solver",
                            stage = stage,
                            produceId = produce,
                            idolCardId = idol,
                            bestId = memory_solver_summary.bestId,
                            bestMemoryIds = memory_solver_summary.bestMemoryIds,
                            baselineId = memory_solver_summary.baselineId,
                            baselineDelta = memory_solver_summary.baselineDelta,
                            eligibleMemoryCount = memory_solver_summary.eligibleMemoryCount,
                            prescreenedCount = memory_solver_summary.prescreenedCount,
                            evaluatedLoadoutCount = memory_solver_summary.evaluatedLoadoutCount,
                            samples = memory_solver_summary.samples,
                            elapsedMs = memory_solver_summary.elapsedMs,
                        }
                        if trace and trace.event then
                            trace:event(solver_event)
                        elseif cfg.recordDeckDecisions ~= false and type(pilot.record_produce_event) == "function" then
                            pcall(pilot.record_produce_event, solver_event)
                        end

                        -- Re-read fresh formation snapshot after multi-second solve before any write.
                        local prep2 = pilot.read.produce_prepare_state({includeFormation = true})
                        local f2 = prep2 and prep2.formation
                        if type(f2) ~= "table" or f2.stage ~= stage or f2.layer ~= "(none)"
                            or f2.produceId ~= produce or f2.idolCardId ~= idol or type(f2.problem) == "string" then
                            return fail("回忆卡求解期间编成画面发生变化")
                        end
                        for key, deck in pairs(decks) do
                            if deck ~= f2[key] then return fail("已核对的阵容发生变化：" .. key) end
                        end

                        if stage == "memory_select"
                            and not cand.equippedHasRental
                            and same_id_set(best_ids, cand.equippedMemoryIds)
                            and type(f2.memory) == "string" and f2.memory ~= ""
                            and (f2.memoryRecommended == true or f2.memorySelectedBySolver == true) then
                            expected_memory_deck = f2.memory
                            memory_chosen_by_solver = (f2.memorySelectedBySolver == true and not f2.memoryRecommended)
                            phase = "solver_verify"
                            return
                        end

                        local reply, reason = send(f2, "select_memories", { memoryIds = best_ids })
                        if not reply then return fail(reason or "select_memories failed") end
                        if type(reply.selectedDeck) ~= "string" or reply.selectedDeck == "" then
                            return fail("缺少回忆卡编成核对摘要")
                        end
                        expected_memory_deck = reply.selectedDeck
                        memory_chosen_by_solver = true
                        phase = "solver_verify"
                        return
                    end
                end
            end
        end

        if phase == "auto" and stage == "memory_select" and memory_solver_fallback
            and baseline_deck and baseline_deck == f.memory and f.memoryRecommended then
            return finish_memory_with_baseline(f)
        end

        -- H.I.F Main `selection_memory_select` has no `auto` button; if solver is
        -- disabled or fell back, verify & stamp the game's default selection memory.
        if phase == "auto" and stage == "selection_memory_select" and not memory_solver_enabled() then
            if type(f.selectionMemoryId) ~= "string" or f.selectionMemoryId == "" then
                return fail("无法确定默认预选回忆")
            end
            local reply, reason = send(f, "select_memories", { memoryIds = { f.selectionMemoryId } })
            if not reply then return fail(reason or "select_memories failed") end
            if type(reply.selectedDeck) ~= "string" or reply.selectedDeck == "" then
                return fail("缺少预选回忆核对摘要")
            end
            expected_memory_deck = reply.selectedDeck
            memory_chosen_by_solver = true
            phase = "solver_verify"
            return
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
    return ui.wait_until(advance, 60000) or fail("等待编成超时，请检查桥接插件及游戏画面：" .. stage .. "/" .. phase)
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
        vocalGrowthRatePermil = tonumber(b.vocalGrowthRatePermil) or 0,
        danceGrowthRatePermil = tonumber(b.danceGrowthRatePermil) or 0,
        visualGrowthRatePermil = tonumber(b.visualGrowthRatePermil) or 0,
        producePoint = tonumber(b.producePoint) or 0,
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
    if #memoryIds == 0 and #memoryCards > maxMemories then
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
--- `{ memoryId, conflictKey?, produceCard?, produceCards?, statBonus?, items?, examStatusEnchantIds?, extraRatingBonus? }`.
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
            local memoryIds, conflictKeys, memoryCards, items, enchants = {}, {}, {}, {}, {}
            local vo, da, vi, hp, voG, daG, viG, pp, extraRating = 0, 0, 0, 0, 0, 0, 0, 0, 0
            for _, m in ipairs(chosen) do
                if m.memoryId and m.memoryId ~= "" then memoryIds[#memoryIds + 1] = m.memoryId end
                if m.conflictKey and m.conflictKey ~= "" then conflictKeys[#conflictKeys + 1] = m.conflictKey end
                if type(m.produceCard) == "table" and m.produceCard.id and m.produceCard.id ~= "" then
                    memoryCards[#memoryCards + 1] = m.produceCard
                end
                for _, pc in ipairs(m.produceCards or {}) do
                    if type(pc) == "table" and pc.id and pc.id ~= "" and pc.valid ~= false then
                        memoryCards[#memoryCards + 1] = pc
                    end
                end
                local sb = normalize_stat_bonus(m.statBonus)
                vo = vo + sb.vocal
                da = da + sb.dance
                vi = vi + sb.visual
                hp = hp + sb.maxStamina
                voG = voG + sb.vocalGrowthRatePermil
                daG = daG + sb.danceGrowthRatePermil
                viG = viG + sb.visualGrowthRatePermil
                pp = pp + sb.producePoint
                extraRating = extraRating + (tonumber(m.extraRatingBonus) or 0)
                for _, item in ipairs(m.items or {}) do
                    items[#items + 1] = item
                end
                for _, eid in ipairs(m.examStatusEnchantIds or {}) do
                    enchants[#enchants + 1] = eid
                end
            end
            local id = (#memoryIds > 0) and table.concat(memoryIds, "+") or ("loadout-" .. tostring(#out + 1))
            out[#out + 1] = {
                id = id,
                memoryIds = memoryIds,
                conflictKeys = conflictKeys,
                memoryCards = memoryCards,
                statBonus = {
                    vocal = vo, dance = da, visual = vi, maxStamina = hp,
                    vocalGrowthRatePermil = voG, danceGrowthRatePermil = daG,
                    visualGrowthRatePermil = viG, producePoint = pp,
                },
                items = items,
                examStatusEnchantIds = enchants,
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
--- Accepts pre-built `req.loadouts` or raw `req.memories` (small pools <= 8 built
--- locally unless `req.prescreen == true`; larger pools delegated to Rust pre-screen).
function M.evaluate_memory_loadouts(req)
    assert(type(req) == "table", "memory evaluation request must be a table")
    local loadouts = req.loadouts
    if not loadouts and type(req.memories) == "table" then
        if req.prescreen == true or #req.memories > 8 then
            local payload = {}
            for k, v in pairs(req) do
                if k ~= "prescreen" then payload[k] = v end
            end
            return pilot.solver.evaluate_memory_loadouts(payload)
        end
        loadouts = M.build_memory_loadouts(req.memories, {
            slots = req.maxMemories or 4,
            maxLoadouts = req.maxLoadouts or 64,
        })
    end
    assert(type(loadouts) == "table" and #loadouts > 0, "no candidate memory loadouts to evaluate")
    local payload = {}
    for k, v in pairs(req) do
        if k ~= "memories" and k ~= "maxLoadouts" and k ~= "prescreen" then payload[k] = v end
    end
    payload.loadouts = loadouts
    local result = pilot.solver.evaluate_memory_loadouts(payload)
    if type(result) == "table" and type(result.bestIndex) == "number" then
        result.bestLoadout = loadouts[result.bestIndex]
    end
    return result
end

return M
