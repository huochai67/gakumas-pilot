-- Live exams and lessons use Open-GNRPA with the live deck and random state.
-- Can be run standalone via `gkpilot run produce/exam_loop.lua` or invoked from `run_produce.lua`.

local config = require("produce.config")
local handlers = require("produce.handlers")
local observations = require("produce.observations")
local ui = require("lib.ui")

local M = {}

local function format_action(action)
    if type(action) ~= "table" then return tostring(action) end
    local op = tostring(action[1] or "?")
    if op == "play" then return "play#" .. tostring(action[2]) end
    if op == "drink" then return "drink#" .. tostring(action[2]) end
    if op == "select" then return "select" end
    return op
end

--- Select the top `reserveCount` (default 2) usable drink slots (0-based) to conserve
--- for H.I.F Round 2 using `handlers.score_drink` mechanical role ranking.
--- Returns `usableCount`, `reservedSlots` (sorted ascending 0-based slot array).
function M.select_reserved_drink_slots(ex, cfg, drinkMetaById, reserveCount)
    local keep = math.max(0, math.floor(tonumber(reserveCount) or 2))
    local usable = {}
    local seenByKey = {}
    for i, d in ipairs((ex and ex.drinks) or {}) do
        if type(d) == "table" and tostring(d.id or "") ~= "" and d.canUse ~= false then
            local slot = i - 1
            local meta = (type(drinkMetaById) == "table") and drinkMetaById[d.id] or nil
            local enriched = {
                id = d.id,
                name = (d.name and d.name ~= "") and d.name or (meta and meta.name) or "",
                rarity = (d.rarity and d.rarity ~= "") and d.rarity or (meta and meta.rarity) or "",
                planType = (d.planType and d.planType ~= "") and d.planType or (meta and meta.planType) or "",
                description = (d.description and d.description ~= "") and d.description or (meta and meta.description) or "",
            }
            local sc = handlers.score_drink(enriched, cfg)
            local key = tostring(enriched.id or enriched.name or "")
            if key ~= "" then
                local prev = seenByKey[key] or 0
                if prev == 1 then sc = sc - 35
                elseif prev == 2 then sc = sc - 110
                elseif prev >= 3 then sc = sc - 180 end
                seenByKey[key] = prev + 1
            end
            usable[#usable + 1] = { slot = slot, score = sc, id = d.id }
        end
    end
    table.sort(usable, function(a, b)
        if a.score ~= b.score then return a.score > b.score end
        return a.slot < b.slot
    end)
    local reserved = {}
    for i = 1, math.min(keep, #usable) do
        reserved[#reserved + 1] = usable[i].slot
    end
    table.sort(reserved)
    return #usable, reserved
end

function M.build_solve_opts(ex, cfg, args, drinkMetaById)
    ex = ex or {}
    cfg = cfg or {}
    args = args or {}

    local is_lesson = (tonumber(ex.vocalBonusPermil) or 0) == 0
        and (tonumber(ex.danceBonusPermil) or 0) == 0
        and (tonumber(ex.visualBonusPermil) or 0) == 0
    local step_type = tostring(ex.stepType or "")
    local phase = "midterm"
    local use_drinks = true
    local excluded_drink_slots = nil
    local target_score = nil

    if is_lesson then
        phase = "lesson"
        use_drinks = cfg.lessonUseDrinks == true
    elseif step_type:find("Final") then
        phase = "final"
        use_drinks = true
        if (tonumber(cfg.finalTargetScore) or 0) > 0 then
            target_score = tonumber(cfg.finalTargetScore)
        end
    else
        phase = "midterm"
        use_drinks = cfg.midtermUseDrinks == true
        if (tonumber(cfg.midtermTargetScore) or 0) > 0 then
            target_score = tonumber(cfg.midtermTargetScore)
        end
        -- H.I.F Main (`produce-008`) Round 1 -> Round 2 drink conservation:
        -- Hard 2-drink reserve floor across ALL turns of Round 1 (never unlock on T8-T9).
        -- When >2 drinks are usable and score < 700k, mask out the top-2 highest-value
        -- drinks via `excludedDrinkSlots` so Turn 1 plans cleanly around only the surplus
        -- drink(s) with zero T1->T2 plan whiplash.
        if use_drinks and ex.produceId == "produce-008"
            and cfg.hifRound1ConserveDrinks ~= false and args.useDrinks == nil then
            local usableCount, reservedSlots = M.select_reserved_drink_slots(ex, cfg, drinkMetaById, 2)
            local score = tonumber(ex.score) or 0
            if score >= 700000 or usableCount <= 2 then
                use_drinks = false
            elseif #reservedSlots > 0 then
                excluded_drink_slots = reservedSlots
            end
        end
    end

    if args.targetScore ~= nil then
        local ov = tonumber(args.targetScore)
        target_score = (ov and ov > 0) and ov or nil
    end
    if args.useDrinks ~= nil then
        use_drinks = args.useDrinks == true
        excluded_drink_slots = nil
    end

    local opts = {
        mode = "open-gnrpa",
        budgetMs = tonumber(cfg.solverBudgetMs) or 350,
        useDrinks = use_drinks,
    }
    if use_drinks and excluded_drink_slots and #excluded_drink_slots > 0 then
        opts.excludedDrinkSlots = excluded_drink_slots
    end
    if target_score then
        opts.targetScore = target_score
    end
    return opts, { phase = phase, isLesson = is_lesson, stepType = step_type }
end

local SKIP_PATH = "ScreenCanvas/ContentArea/ExamUserContents/ExamTurnEndButtonView/FooterImage/SkipButton"

local function same_cards(a, b)
    if a == b then return true end
    if not a or not b or #a ~= #b then return false end
    for i, c in ipairs(a) do
        if c.id ~= b[i].id or c.guid ~= b[i].guid then return false end
    end
    return true
end

-- An event/timeout is not an acknowledgement. Ignore animations and transient
-- button visibility, but allow extra plays, drink use and new selection prompts
-- within a turn even when the score has not changed.
local function same_prompt(a, b)
    if a.currentTurn ~= b.currentTurn or a.turnCardPlayCount ~= b.turnCardPlayCount
        or a.examCardPlayCount ~= b.examCardPlayCount or a.score ~= b.score
        or a.stamina ~= b.stamina or a.block ~= b.block then return false end
    local x, y = a.selectOverlay, b.selectOverlay
    if (x and x.active) ~= (y and y.active) then return false end
    if x and x.active and (x.selectorId ~= y.selectorId or x.description ~= y.description or x.min ~= y.min
        or x.max ~= y.max or not same_cards(x.cards, y.cards)) then return false end
    return same_cards(a.hand, b.hand) and same_cards(a.drinks, b.drinks)
end

-- One solver decision may require focus, selection and a separate confirmation.
-- Never replay a tap without seeing the corresponding change on the same row.
function M.request_selection(expected, indices)
    local sel = expected.selectOverlay
    if not sel or not sel.active or not sel.selectorId or sel.selectorId == 0
        or type(sel.selectionGuard) ~= "string" then
        return false, "考试选卡状态不可用，请更新游戏桥"
    end
    if type(indices) ~= "table" or #indices < sel.min or #indices > sel.max then
        return false, "无效的考试选卡数量"
    end
    local wanted = {}
    for _, i in ipairs(indices) do
        if math.type(i) ~= "integer" or not sel.cards[i+1] or wanted[i] or sel.cards[i+1].restricted then
            return false, "无效的考试选卡位置：" .. tostring(i)
        end
        wanted[i] = true
    end

    local tapped, scrolled, sent = {}, {}, false
    local reason = "等待考试选卡界面就绪"
    local reply = ui.wait_until(function()
        local live = pilot.read.exam_state()
        if not live or not live.active or not same_prompt(expected, live) then
            return "考试选卡界面已变化"
        end
        local grid = live.selectOverlay
        if type(grid.selectionGuard) ~= "string" or grid.selectionGuard == "" then return nil end
        local count = 0
        for pos, card in ipairs(grid.cards) do
            if card.selected == true then
                if not wanted[pos-1] then return "出现非目标选中卡牌" end
                count = count + 1
            end
        end
        if count ~= grid.selectedCount then return nil end
        local next_index
        for _, i in ipairs(indices) do
            local card = grid.cards[i+1]
            if card.restricted then return "目标卡牌已受限" end
            if card.selected ~= true then
                next_index = i
                reason = string.format("等待选中第 %d 号卡（已选 %d/%d）", i, count, #indices)
                if card.selected ~= false or type(card.focused) ~= "boolean" then return nil end
                if tapped[i] and (tapped[i] == "focused" or not card.focused) then return nil end
                if not card.tapReady and (card.bound ~= false or scrolled[i]) then return nil end
                break
            end
        end
        if not next_index and not grid.submitReady then
            reason = "等待考试选卡确认按钮就绪"
            return nil
        end
        local st = pilot.state()
        if st.loading or st.errorSheetActive or not st.layersActive then return nil end
        if st.screen ~= "exam" or st.topLayer ~= "ProduceCardSelectorOverlayPresenter" then
            return "考试选卡前景已变化"
        end
        local out = pilot.act.exam_select_cards({
            selectorId = grid.selectorId, expectedLayer = st.topLayer, selectionGuard = grid.selectionGuard,
            indices = #indices > 0 and indices or nil, index = next_index,
            confirmSelection = next_index == nil, skipSelection = #indices == 0,
        })
        sent = true
        local msg = tostring(out and out.message or "考试选卡无回执")
        if next_index and msg:find("^card select staged:") then
            tapped[next_index] = grid.cards[next_index+1].focused and "focused" or "initial"
        elseif next_index and msg:find("^card select scrolling:") then
            scrolled[next_index] = true
        else
            return msg
        end
    end, 8000, "考试选卡")
    return sent, reply or reason
end

local function request_end(expected)
    -- Planning can take seconds. A turn may have advanced automatically, or
    -- an extra play may now be offered under SKIP instead of the normal end.
    local live = pilot.read.exam_state()
    if not live or not live.active or not live.isInitialized or live.isBusy or live.isCommandPlaying
        or live.isInProgress == false or (live.currentTurn or 0) < 1
        or (live.selectOverlay and live.selectOverlay.active) or not same_prompt(expected, live) then
        return false, "turn not ready or changed while planning", live
    end
    local st = pilot.state()
    if st.loading or st.layersActive or st.screen ~= "exam" then
        return false, "exam not in foreground", live
    end
    if live.isShowTurnEndButton then
        local out = pilot.act.exam_end_turn()
        local msg = tostring(out and out.message or "")
        return msg:find("^ended turn via ") ~= nil, msg
    end
    -- IsShowTurnEndButton=false makes ExamEndTurn reject the request. Only
    -- the active exam footer can substitute; never use an unscoped skip.
    local found = pilot.read.find({ pattern = "SkipButton" })
    for _, node in ipairs(found and found.matches or {}) do
        if node.active and node.path == SKIP_PATH then
            local out = pilot.act.click_path({ path = SKIP_PATH })
            local msg = tostring(out and out.message or "")
            return msg:find("^clicked") ~= nil, msg
        end
    end
    return false, "no active turn end or exam SKIP button", live
end

function M.run(ctx)
    local args = (ctx and ctx.args) or {}
    local cfg = config.resolve(args, nil)
    local standalone <close> = not (ctx and ctx.trace) and observations.new(cfg) or nil
    local trace = standalone or ctx.trace
    if standalone then trace:start("exam", cfg, args) end

    pilot.solver.exam_session_reset()
    pilot.log(string.format("[exam] starting Open-GNRPA (budget=%dms)", cfg.solverBudgetMs))

    local actionsTaken = 0
    local idleTicks = 0
    local waitInitTicks = 0
    local lastTurn = -1
    local finalResult = nil
    local opened = false
    local drinkMetaLoaded = false
    local drinkMetaById = nil
    local lastResult
    local pending, lastOp, lastReply
    local unchanged = 0

    for step = 1, cfg.maxExamActions do
        pilot.recover()

        -- Confirm any foreground exam sheet (e.g. ProduceDrinkConfirmSheetPresenter or TurnEndConfirmSheet)
        local curSt = pilot.state()
        if curSt.layersActive and curSt.topLayer and curSt.topLayer ~= "(none)" then
            local layer = tostring(curSt.topLayer)
            if layer:find("ProduceDrinkConfirmSheet") or layer:find("TurnEndConfirm")
                or (pending and lastOp == "end" and layer:find("SkipConfirm")) or layer:find("SimpleSheet") then
                pilot.log("[exam] confirming foreground sheet: " .. layer)
                pilot.act.sheet_confirm({ expectedLayer = layer })
                pilot.sleep(500)
            end
        end

        -- Check if audition result screen appeared
        local res = pilot.read.exam_result()
        lastResult = res
        if res and res.active then
            finalResult = res
            pilot.log(string.format(
                "[exam] finished! win=%s score=%d (Vo=%d Da=%d Vi=%d border=%d)",
                tostring(res.isWin), res.score or 0, res.scoreVocal or 0, res.scoreDance or 0, res.scoreVisual or 0, res.rankingBorder or 0
            ))
            break
        end

        local ex = pilot.read.exam_state()
        local selectActive = ex and ex.selectOverlay and ex.selectOverlay.active
        local handCount = ex and ex.hand and #ex.hand or 0

        if opened and trace.exam and ex and ex.active and type(ex.score) == "number" then
            trace.exam.lastObservedScore = ex.score
        end
        if not ex or not ex.active then
            if opened then trace:exam_result(res) end
            idleTicks = idleTicks + 1
            if idleTicks >= 4 then
                pilot.log("[exam] exam screen no longer active; exiting exam loop")
                break
            end
            pilot.sleep(400)
        elseif (ex.isBusy or ex.isCommandPlaying) and not selectActive then
            -- Wait for push event `exam_turn_ready` instead of busy polling!
            local ok = pcall(function()
                pilot.wait.exam_turn_ready(1500)
            end)
            if not ok then pilot.sleep(300) end
        elseif (not ex.isInitialized) or ((ex.currentTurn or 0) == 0 and handCount == 0 and not selectActive) then
            -- Let the game's natural opening transition finish without blindly calling IL2CPP OnSkipExamTransition!
            waitInitTicks = waitInitTicks + 1
            if waitInitTicks == 1 then
                pilot.log("[exam] waiting for exam opening transition & Turn 1 draw...")
            end
            local ok = pcall(function()
                pilot.wait.exam_turn_ready(2000)
            end)
            if not ok then pilot.sleep(500) end
            if waitInitTicks >= 12 then
                pilot.handoff("exam_opening_stalled", "考试尚未初始化，请检查开场界面后继续；未点击回合 SKIP。")
                waitInitTicks = 0
            end
        elseif pending and same_prompt(pending, ex) then
            -- Don't advance the cached plan, resubmit an uncertain action or
            -- spend another solver budget on the same unchanged input.
            unchanged = unchanged + 1
            if unchanged >= 8 then
                pilot.handoff("exam_action_stalled", string.format(
                    "第 %d 回合执行 %s 后局面未变化（%s），请手动推进后继续。",
                    ex.currentTurn or 0, lastOp, lastReply))
                -- Resuming alone is not evidence that an uncertain click failed.
                -- Keep the pending prompt until the player or the game advances.
                pilot.solver.exam_session_reset()
                unchanged = 0
            else
                pilot.sleep(300)
            end
        elseif handCount == 0 and not selectActive and not ex.isShowTurnEndButton then
            -- Between turns / drawing animation in progress
            pilot.sleep(400)
        else
            idleTicks = 0
            waitInitTicks = 0
            unchanged = 0
            pending = nil
            if (ex.currentTurn or 0) ~= lastTurn then
                lastTurn = ex.currentTurn or 0
                pilot.log(string.format(
                    "[exam] Turn %d/%d | Score=%d | HP=%d/%d Block=%d | Hand=%d Drinks=%d Stance=%s",
                    lastTurn, ex.limitTurn or 0, ex.score or 0, ex.stamina or 0, ex.maxStamina or 0,
                    ex.block or 0, #(ex.hand or {}), #(ex.drinks or {}), tostring(ex.stanceType or "-")
                ))
            end

            -- Enrich drink descriptions/planTypes once on H.I.F Main so role-based
            -- Round 1 drink conservation ranks drinks accurately (exam_state omits descriptions).
            if not drinkMetaLoaded and ex.produceId == "produce-008" then
                drinkMetaLoaded = true
                if pilot.read and type(pilot.read.produce_state) == "function" then
                    local okPs, psDrinks = pcall(pilot.read.produce_state)
                    if okPs and type(psDrinks) == "table" and type(psDrinks.drinks) == "table" then
                        drinkMetaById = {}
                        for _, d in ipairs(psDrinks.drinks) do
                            if type(d) == "table" and type(d.id) == "string" and d.id ~= "" then
                                drinkMetaById[d.id] = d
                            end
                        end
                    end
                end
            end

            -- Determine objective (`targetScore`) and drink policy (`useDrinks` / `excludedDrinkSlots`)
            local step_opts, meta = M.build_solve_opts(ex, cfg, args, drinkMetaById)
            if not opened then
                trace:exam_start(ex, meta, step_opts)
                opened = true
            end
            local target_score = step_opts.targetScore

            -- Solve via stateful `ExamSession` (upstream `OpenGnrpaSession` with `SearchObjective`)
            local dec = pilot.solver.exam_session_step(ex, step_opts) or {}

            local action = dec.action or {}
            local op = action[1]
            local drift = (type(dec.raw) == "table" and dec.raw.driftReason) and (" drift=" .. tostring(dec.raw.driftReason)) or ""
            local stam_info = (type(dec.raw) == "table" and type(dec.raw.stamina) == "number")
                and string.format(" expHP=%d", dec.raw.stamina) or ""
            local tgt_info = target_score and string.format(" tgt=%d", target_score) or ""
            pilot.log(string.format(
                "[exam] decision=%s source=%s locked=%s exp=%s%s%s (%.1fms, rollouts=%d)%s",
                format_action(action),
                tostring(dec.source or "?"),
                tostring(dec.seedLocked or false),
                type(dec.expectedScore) == "number" and string.format("%.0f", dec.expectedScore) or "-",
                stam_info,
                tgt_info,
                type(dec.elapsedMs) == "number" and dec.elapsedMs or 0,
                type(dec.rollouts) == "number" and dec.rollouts or 0,
                drift
            ))

            pending, lastOp = ex, format_action(action)
            if op == "play" then
                local idx = tonumber(action[2]) or 0
                local out = pilot.act.exam_play({ index = idx })
                actionsTaken = actionsTaken + 1
                lastReply = tostring(out and out.message or "played")
            elseif op == "drink" then
                local idx = tonumber(action[2]) or 0
                local out = pilot.act.exam_drink({ index = idx })
                actionsTaken = actionsTaken + 1
                lastReply = tostring(out and out.message or "drank")
                -- Confirm ProduceDrinkConfirmSheetPresenter if the game opens a drink-use dialog
                pilot.sleep(350)
                local stAfterDrink = pilot.state()
                if stAfterDrink.layersActive and tostring(stAfterDrink.topLayer or ""):find("DrinkConfirm") then
                    pilot.log("[exam] confirming ProduceDrinkConfirmSheet")
                    pilot.act.sheet_confirm({ expectedLayer = stAfterDrink.topLayer })
                    pilot.sleep(400)
                end
            elseif op == "select" then
                local sent
                sent, lastReply = M.request_selection(ex, action[2])
                if sent then
                    actionsTaken = actionsTaken + 1
                else
                    trace:event({kind = "action_not_sent", turn = ex.currentTurn, reason = lastReply, state = ex})
                end
            elseif op == "end" then
                local sent, rejectedState
                sent, lastReply, rejectedState = request_end(ex)
                if sent then
                    actionsTaken = actionsTaken + 1
                elseif rejectedState then
                    trace:event({kind = "action_not_sent", turn = ex.currentTurn, reason = lastReply, state = rejectedState})
                end
                -- Confirm only an observed turn sheet on the next tick.
            else
                lastReply = "unknown action op: " .. tostring(op)
                pilot.warn("[exam] " .. lastReply)
            end
            pilot.log("[exam] -> " .. lastReply)

            -- Wait for animation completion via event push (`exam_turn_ready`)
            local waited = pcall(function()
                pilot.wait.exam_turn_ready(1500)
            end)
            if not waited then
                pilot.sleep(450)
            end
        end
    end

    if opened then
        trace:exam_result(lastResult)
        -- The outer loop can still observe a late result after this screen disappears.
        if not (ctx and ctx.trace) then trace:flush_exam() end
    end
    if standalone then trace:finish("exam_exit", opened and "exam_loop_exit" or "no_exam") end
    return {
        ok = true,
        actionsTaken = actionsTaken,
        lastTurn = lastTurn,
        result = finalResult,
        session = pilot.solver.exam_session_info(),
    }
end

return M
