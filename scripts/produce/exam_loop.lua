-- 0-LLM Live Exam & Lesson Loop powered by `gakumas-engine` (`open-gnrpa` direct memory full-info by default).
-- Can be run standalone via `gkpilot run produce/exam_loop.lua` or invoked from `run_produce.lua`.

local config = require("produce.config")

local M = {}

local function format_action(action)
    if type(action) ~= "table" then return tostring(action) end
    local op = tostring(action[1] or "?")
    if op == "play" then return "play#" .. tostring(action[2]) end
    if op == "drink" then return "drink#" .. tostring(action[2]) end
    if op == "select" then return "select" end
    return op
end

function M.run(ctx)
    local args = (ctx and ctx.args) or {}
    local cfg = config.resolve(args, nil)

    pilot.solver.exam_session_reset()
    pilot.log(string.format("[exam] starting 0-LLM exam loop (mode=%s, budget=%dms)", cfg.solverMode, cfg.solverBudgetMs))

    local actionsTaken = 0
    local idleTicks = 0
    local waitInitTicks = 0
    local lastTurn = -1
    local finalResult = nil

    for step = 1, cfg.maxExamActions do
        pilot.recover()

        -- Confirm any foreground exam sheet (e.g. ProduceDrinkConfirmSheetPresenter or TurnEndConfirmSheet)
        local curSt = pilot.state()
        if curSt.layersActive and curSt.topLayer and curSt.topLayer ~= "(none)" then
            local layer = tostring(curSt.topLayer)
            if layer:find("ProduceDrinkConfirmSheet") or layer:find("TurnEndConfirm") or layer:find("SimpleSheet") then
                pilot.log("[exam] confirming foreground sheet: " .. layer)
                pilot.act.sheet_confirm()
                pilot.sleep(500)
            end
        end

        -- Check if audition result screen appeared
        local res = pilot.read.exam_result()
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

        if not ex or not ex.active then
            idleTicks = idleTicks + 1
            if idleTicks >= 4 then
                pilot.log("[exam] exam screen no longer active; exiting exam loop")
                break
            end
            pilot.sleep(400)
        elseif ex.isBusy or ex.isCommandPlaying then
            -- Wait for push event `exam_turn_ready` instead of busy polling!
            local ok = pcall(function()
                pilot.wait.exam_turn_ready(4000)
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
                pilot.warn("[exam] opening transition stalled >12 ticks; tapping SkipButton if present")
                pilot.act.click_path({ path = "ScreenCanvas/ContentArea/ExamUserContents/ExamTurnEndButtonView/FooterImage/SkipButton" })
                waitInitTicks = 0
                pilot.sleep(800)
            end
        elseif handCount == 0 and not selectActive and not ex.isShowTurnEndButton then
            -- Between turns / drawing animation in progress
            pilot.sleep(400)
        else
            idleTicks = 0
            waitInitTicks = 0
            if (ex.currentTurn or 0) ~= lastTurn then
                lastTurn = ex.currentTurn or 0
                pilot.log(string.format(
                    "[exam] Turn %d/%d | Score=%d | HP=%d/%d Block=%d | Hand=%d Drinks=%d Stance=%s",
                    lastTurn, ex.limitTurn or 0, ex.score or 0, ex.stamina or 0, ex.maxStamina or 0,
                    ex.block or 0, #(ex.hand or {}), #(ex.drinks or {}), tostring(ex.stanceType or "-")
                ))
            end

            -- Solve via stateful `ExamSession` (`seedlock-fast` Zero-NN -> game-forecast fallback)
            local dec = pilot.solver.exam_session_step(ex, {
                mode = cfg.solverMode,
                budgetMs = cfg.solverBudgetMs,
            })

            local action = dec and dec.action or { "end" }
            local op = action[1]
            local drift = (type(dec.raw) == "table" and dec.raw.driftReason) and (" drift=" .. tostring(dec.raw.driftReason)) or ""
            pilot.log(string.format(
                "[exam] decision=%s source=%s locked=%s exp=%s (%.1fms, rollouts=%d)%s",
                format_action(action),
                tostring(dec.source or "?"),
                tostring(dec.seedLocked or false),
                type(dec.expectedScore) == "number" and string.format("%.0f", dec.expectedScore) or "-",
                type(dec.elapsedMs) == "number" and dec.elapsedMs or 0,
                type(dec.rollouts) == "number" and dec.rollouts or 0,
                drift
            ))

            if op == "play" then
                local idx = tonumber(action[2]) or 0
                local out = pilot.act.exam_play({ index = idx })
                actionsTaken = actionsTaken + 1
                pilot.log("[exam] -> " .. tostring(out and out.message or "played"))
            elseif op == "drink" then
                local idx = tonumber(action[2]) or 0
                local out = pilot.act.exam_drink({ index = idx })
                actionsTaken = actionsTaken + 1
                pilot.log("[exam] -> " .. tostring(out and out.message or "drank"))
                -- Confirm ProduceDrinkConfirmSheetPresenter if the game opens a drink-use dialog
                pilot.sleep(350)
                local stAfterDrink = pilot.state()
                if stAfterDrink.layersActive and tostring(stAfterDrink.topLayer or ""):find("DrinkConfirm") then
                    pilot.log("[exam] confirming ProduceDrinkConfirmSheet")
                    pilot.act.sheet_confirm()
                    pilot.sleep(400)
                end
            elseif op == "select" then
                local indices = action[2] or { 0 }
                local out = pilot.act.exam_select_cards({ indices = indices })
                actionsTaken = actionsTaken + 1
                pilot.log("[exam] -> " .. tostring(out and out.message or "selected"))
            elseif op == "end" then
                local out = pilot.act.exam_end_turn()
                actionsTaken = actionsTaken + 1
                pilot.log("[exam] -> " .. tostring(out and out.message or "end turn"))
                -- If a turn-end confirmation sheet pops up, confirm it cleanly
                pilot.sleep(350)
                pilot.act.sheet_confirm()
            else
                pilot.warn("[exam] unknown action op: " .. tostring(op))
                pilot.sleep(500)
            end

            -- Wait for animation completion via event push (`exam_turn_ready`)
            local waited = pcall(function()
                pilot.wait.exam_turn_ready(4500)
            end)
            if not waited then
                pilot.sleep(450)
            end
        end
    end

    return {
        ok = true,
        actionsTaken = actionsTaken,
        lastTurn = lastTurn,
        result = finalResult,
        session = pilot.solver.exam_session_info(),
    }
end

return M
