-- End-to-End 0-LLM Produce Automation Loop (Hajime / N.I.A / H.I.F).
-- Usage:
--   gkpilot run produce/run_produce.lua
--   gkpilot run produce/run_produce.lua --args '{"scenario":"nia","solverBudgetMs":400}'

local config = require("produce.config")
local planner = require("produce.planner")
local handlers = require("produce.handlers")
local exam_loop = require("produce.exam_loop")

local M = {
    id = "produce.run",
    name = "0-LLM 培育自动闭环",
    description = "完整培育日程规划 + Open-GNRPA 考试求解器配置",
    configNamespace = config.namespace,
    configSchema = config.schema,
}

local function has_active_node(pattern)
    local res = pilot.read.find({ pattern = pattern })
    if not res or not res.matches then return false end
    for _, m in ipairs(res.matches) do
        if m.active then return true end
    end
    return false
end

function M.run(ctx)
    local args = (ctx and ctx.args) or {}
    local ps0 = pilot.read.produce_state()
    local cfg = config.resolve(args, ps0)

    pilot.log(string.format(
        "[produce] starting 0-LLM produce loop (scenario=%s, solver=%s, maxTicks=%d)",
        cfg.scenario, cfg.solverMode, cfg.maxProduceTicks
    ))

    local examsPlayed = 0
    local stepsChosen = 0
    local stallCount = 0
    local sameAdvSkipCount = 0
    local lastChosenStep = -1
    local lastShopStep = -99

    for tick = 1, cfg.maxProduceTicks do
        pilot.recover()

        local st = pilot.state()
        if st.loading then
            -- LiveLoading(Clone) sits inside LoadingCanvas while waiting for "TAP TO START"!
            if has_active_node("TapToStart") then
                stallCount = 0
                pilot.log("[produce] LiveLoading TAP TO START detected -> clicking FrontCanvas/Button")
                pilot.act.click_path({ path = "FrontCanvas/Button" })
                pilot.sleep(1000)
                goto continue_tick
            end
            pcall(function() pilot.wait.loading_done(12000) end)
        end

        -- 0. Foreground modal/sheet guard (prevents clicking SkipButton behind SimpleSheet!)
        if st.layersActive and st.topLayer and st.topLayer ~= "(none)" then
            stallCount = 0
            local layer = tostring(st.topLayer)
            if layer:find("ProduceDrinkMax") then
                pilot.log("[produce] foreground DrinkMax sheet -> discarding slot 0")
                pilot.act.produce_drink_max_discard({ index = 0 })
                pilot.sleep(600)
                goto continue_tick
            elseif layer:find("HomeProduceProgressSheet") then
                pilot.log("[produce] resuming active produce via HomeProduceProgressSheet (再開する)")
                pilot.act.sheet_confirm()
                pilot.sleep(2000)
                pcall(function() pilot.wait.loading_done(15000) end)
                goto continue_tick
            elseif layer:find("SimpleSheet") or layer:find("SkipConfirm") then
                if cfg.skipUnreadStory == false then
                    pilot.handoff("unread_story", "SimpleSheet confirmation requires user input: " .. layer)
                else
                    pilot.log("[produce] confirming foreground sheet (" .. layer .. ")")
                    pilot.act.sheet_confirm()
                    pilot.sleep(500)
                end
                goto continue_tick
            end
        end

        -- 0b. If an active produce run exists while we are on Home or ProduceTop, resume it via HomePageProduceButton
        -- (never reuse the start-new-produce flow for resuming!)
        if st.screen == "home" or st.screen == "produce" then
            local psCheck = pilot.read.produce_state()
            if psCheck and psCheck.inProgress then
                stallCount = 0
                if st.screen ~= "home" then
                    pilot.log("[produce] in-progress produce detected on " .. tostring(st.screen) .. " -> going home to resume")
                    pilot.nav.go_home()
                    pilot.sleep(1200)
                    pcall(function() pilot.wait.loading_done(12000) end)
                else
                    pilot.log("[produce] opening HomeProduceProgressSheet via HomePageProduceButton")
                    pilot.act.invoke_callback({ path = "HomePageProduceButton" })
                    pilot.sleep(1000)
                end
                goto continue_tick
            end
        end

        -- 1. Live Exam / Lesson screen
        local ex = pilot.read.exam_state()
        if ex and ex.active then
            stallCount = 0
            local exOut = exam_loop.run({ args = cfg })
            examsPlayed = examsPlayed + 1
            pilot.log(string.format("[produce] exam #%d done (actions=%d)", examsPlayed, exOut.actionsTaken or 0))
            pilot.sleep(800)
            goto continue_tick
        end

        -- 1b. Pre-Audition briefing screen (中間試験 / 最終試験 "タップして次へ")
        if st.screen == "AuditionBattleStart" then
            stallCount = 0
            pilot.log("[produce] AuditionBattleStart -> tapping CampusButton to enter audition")
            pilot.act.invoke_callback({ path = "ScreenCanvas/ContentArea/ButtonRoot/CampusButton" })
            pilot.sleep(1500)
            pcall(function() pilot.wait.loading_done(15000) end)
            goto continue_tick
        end

        -- 1c. Final Victory Live Concert cutscene -> tap TAP TO START if on LiveLoading, then skip via LiveControllButtons/SkipButton
        if has_active_node("TapToStart") then
            stallCount = 0
            pilot.log("[produce] LiveLoading TAP TO START -> clicking FrontCanvas/Button")
            pilot.act.click_path({ path = "FrontCanvas/Button" })
            pilot.sleep(1000)
            goto continue_tick
        end
        if has_active_node("LiveControllButtons") then
            stallCount = 0
            pilot.log("[produce] Live performance detected -> skipping via LiveControllButtons/SkipButton")
            pilot.act.click_path({ path = "LiveHorizontalRoot/Root/UICanvasGroup/LiveOverlayContent/LiveControllButtons/SkipButton" })
            pilot.sleep(700)
            local stLive = pilot.state()
            if stLive.layersActive then
                pilot.act.sheet_confirm()
                pilot.sleep(800)
            end
            goto continue_tick
        end

        -- 1d. Final Produce Evaluation & Result / Memory Generation sequence
        if st.screen == "ProduceEvaluate" then
            stallCount = 0
            pilot.log("[produce] ProduceEvaluate -> clicking OverlayButton")
            pilot.act.invoke_callback({ path = "ProduceDialogOverlay/FullScreen/OverlayButton" })
            pilot.sleep(1500)
            pcall(function() pilot.wait.loading_done(12000) end)
            goto continue_tick
        end

        if st.screen == "ProduceResult" then
            stallCount = 0
            local resultButtons = {
                "ScreenCanvas/MemoryDetail/MemoryDetailView/FixedHeaderLayout/Canvas/UIContentArea/MemoryDetailCloseButton",
                "ScreenCanvas/ContentArea/RewardContent/Button/RewardGoNextButton",
                "ScreenCanvas/MemorySelect/MemorySelectContentArea/SelectButton",
                "ScreenCanvas/MemoryCreate/MemoryCreateRoot/MemoryGenBeforeStartAnimation/Root/Button",
                "ProduceDialogOverlay/FullScreen/OverlayButton",
            }
            for _, p in ipairs(resultButtons) do
                local r = pilot.act.click_path({ path = p })
                local msg = tostring(r and r.message or "")
                if msg:find("clicked") or msg:find("invoked") then
                    pilot.log("[produce] ProduceResult -> " .. p)
                    pilot.sleep(1000)
                    local stMid = pilot.state()
                    if stMid.layersActive and stMid.topLayer ~= "(none)" then
                        pilot.log("[produce] confirming ProduceResult sheet: " .. tostring(stMid.topLayer))
                        pilot.act.sheet_confirm()
                        pilot.sleep(1200)
                    end
                    -- Only fire ONE ProduceResult button per tick so we never double-submit API calls (Error 1001)!
                    break
                end
            end
            pcall(function() pilot.wait.loading_done(12000) end)
            goto continue_tick
        end

        if st.screen == "ProduceResultLast" then
            stallCount = 0
            local psFinal = pilot.read.produce_state()
            if psFinal and (not psFinal.inProgress) and psFinal.status == "Finished" then
                pilot.log(string.format("[produce] produce Finished! score=%d Vo/Da/Vi=%d/%d/%d",
                    psFinal.produceScore or 0, psFinal.vocal or 0, psFinal.dance or 0, psFinal.visual or 0))
                return {
                    ok = true,
                    completed = true,
                    stepsChosen = stepsChosen,
                    examsPlayed = examsPlayed,
                    produceScore = psFinal.produceScore,
                    vocal = psFinal.vocal,
                    dance = psFinal.dance,
                    visual = psFinal.visual,
                    screen = st.screen,
                }
            end
            -- Close MemoryDetail overlay if still open before clicking ProduceCompleteButton
            local closeMem = pilot.act.invoke_callback({
                path = "ScreenCanvas/MemoryDetail/MemoryDetailView/FixedHeaderLayout/Canvas/UIContentArea/MemoryDetailCloseButton"
            })
            if tostring(closeMem and closeMem.message or ""):find("invoked") then
                pilot.log("[produce] closed MemoryDetail overlay on ProduceResultLast")
                pilot.sleep(800)
            end
            pilot.log("[produce] ProduceResultLast -> clicking ProduceCompleteButton")
            pilot.act.invoke_callback({ path = "ScreenHeaderFooterCanvas/ContentArea/InfoUIRoot/BottomRoot/Button/ProduceCompleteButton" })
            pilot.sleep(1500)
            local stPost = pilot.state()
            if stPost.layersActive and stPost.topLayer ~= "(none)" then
                pilot.act.sheet_confirm()
                pilot.sleep(1000)
            end
            pcall(function() pilot.wait.loading_done(15000) end)
            goto continue_tick
        end

        -- 2. Exam / Audition result screen
        local exRes = pilot.read.exam_result()
        if (exRes and exRes.active) or st.screen == "AuditionBattleResult" then
            -- First check if post-audition reward selector or RewardGetView overlay is on top!
            local rwOnTop = pilot.read.produce_reward()
            if rwOnTop and rwOnTop.active then
                stallCount = 0
                handlers.handle_reward(rwOnTop, cfg)
                goto continue_tick
            end
            if has_active_node("RewardGetView") then
                stallCount = 0
                pilot.log("[produce] clearing RewardGetView overlay on AuditionBattleResult")
                pilot.act.produce_advance()
                pilot.sleep(700)
                goto continue_tick
            end
            stallCount = 0
            pilot.log(string.format(
                "[produce] clearing AuditionBattleResult (score=%d win=%s complete=%s)",
                (exRes and exRes.score) or 0, tostring(exRes and exRes.isWin), tostring(exRes and exRes.isComplete)
            ))
            if exRes and exRes.isComplete then
                local adv = pilot.act.produce_advance()
                if tostring(adv and adv.message or "") == "nothing to advance" then
                    pilot.act.click_path({ path = "ScreenHeaderFooterCanvas/ContentArea/ResultRoot/ButtonRoot/GoButton" })
                end
            else
                pilot.act.click_path({ path = "ScreenHeaderFooterCanvas/ContentArea/ResultRoot/ButtonRoot/GoButton" })
            end
            pilot.sleep(1000)
            goto continue_tick
        end

        -- 3. Produce Reward selection screen
        local rw = pilot.read.produce_reward()
        if rw and rw.active then
            stallCount = 0
            handlers.handle_reward(rw, cfg)
            goto continue_tick
        end

        -- 4. Produce Event choice screen (only when UI choice buttons are actually rendered, index >= 1)
        local ev = pilot.read.produce_event()
        if handlers.has_ready_event_choice(ev) then
            stallCount = 0
            local ps = pilot.read.produce_state()
            handlers.handle_event(ev, ps)
            goto continue_tick
        end

        -- 5. Produce Shop (相談)
        local shop = pilot.read.produce_shop()
        if shop and shop.shopScreenOpen then
            stallCount = 0
            local psNow = pilot.read.produce_state()
            local stepNum = (psNow and psNow.stepNumber) or -1
            if stepNum == lastShopStep then
                pilot.log("[produce] shop already handled for step " .. tostring(stepNum) .. " -> exiting")
                pilot.act.produce_shop_exit()
                pilot.sleep(800)
                local stEx = pilot.state()
                if stEx.layersActive then pilot.act.sheet_confirm() end
                pilot.sleep(1000)
            else
                lastShopStep = stepNum
                handlers.handle_shop(shop, cfg)
            end
            goto continue_tick
        end

        -- 6. Produce Outing (おでかけ / 営業)
        local outing = pilot.read.produce_outing()
        if outing and outing.outingScreenOpen then
            stallCount = 0
            local ps = pilot.read.produce_state()
            handlers.handle_outing(outing, ps)
            goto continue_tick
        end

        -- 7. Produce Customize (特別指導)
        local cards = pilot.read.produce_cards()
        if cards and cards.customizeScreenOpen then
            stallCount = 0
            handlers.handle_customize(cards)
            goto continue_tick
        end

        -- 8. Produce Schedule step selection
        local ps = pilot.read.produce_state()
        if not ps or not ps.inProgress then
            if st.screen == "home" or st.screen == "produce" then
                pilot.log("[produce] no active produce run in progress (completed or not started)")
                return {
                    ok = true,
                    completed = true,
                    stepsChosen = stepsChosen,
                    examsPlayed = examsPlayed,
                    screen = st.screen,
                }
            end
        end

        local opts = pilot.read.produce_options()
        if opts and opts.scheduleScreenOpen and (opts.pendingStepNumber or 0) > 0 and opts.pendingStepNumber ~= lastChosenStep then
            stallCount = 0
            local sched = pilot.read.produce_schedule()
            local chosen, reason = planner.choose_step(ps, opts, sched, cfg)
            if chosen then
                pilot.log(string.format(
                    "[produce] W%dD%d (step %d) HP=%d/%d PP=%d Vo/Da/Vi=%d/%d/%d -> %s (%s)",
                    ps.week or 0, ps.day or 0, opts.pendingStepNumber or 0,
                    ps.stamina or 0, ps.maxStamina or 0, ps.producePoint or 0,
                    ps.vocal or 0, ps.dance or 0, ps.visual or 0,
                    chosen, reason
                ))
                pilot.act.produce_step_choose({ step = chosen })
                lastChosenStep = opts.pendingStepNumber
                stepsChosen = stepsChosen + 1
                -- Wait for screen transition out of produce_schedule so we never double-invoke decide!
                pcall(function() pilot.wait.event("state_changed", { timeout_ms = 6000 }) end)
                pcall(function() pilot.wait.loading_done(12000) end)
                pilot.sleep(800)
                goto continue_tick
            end
        end

        -- 9. Generic advance (ADV skip, reward panels, acquisition overlays, DrinkMax sheet, SimpleSheet)
        local adv = pilot.act.produce_advance()
        local msg = tostring(adv and adv.message or "")
        if msg == "DRINK_MAX_SHEET_OPEN" then
            stallCount = 0
            pilot.log("[produce] DrinkMax sheet open -> discarding slot 0")
            pilot.act.produce_drink_max_discard({ index = 0 })
            pilot.sleep(600)
        elseif msg:find("SHEET_OPEN") then
            stallCount = 0
            pilot.act.sheet_confirm()
            pilot.sleep(600)
        elseif msg ~= "nothing to advance" and msg ~= "" then
            stallCount = 0
            if msg:find("story skip") then
                sameAdvSkipCount = sameAdvSkipCount + 1
                if sameAdvSkipCount >= 3 then
                    pilot.log("[produce] story skip did not advance -> tapping screen to step unskippable ADV")
                    pilot.act.tap_at({ x = 0.5, y = 0.5 })
                    sameAdvSkipCount = 0
                    pilot.sleep(500)
                else
                    pilot.log("[produce] advance -> " .. msg)
                    pilot.sleep(500)
                end
            else
                sameAdvSkipCount = 0
                pilot.log("[produce] advance -> " .. msg)
                pilot.sleep(500)
            end
        else
            sameAdvSkipCount = 0
            stallCount = stallCount + 1
            if stallCount >= 18 then
                pilot.handoff("produce_stalled", string.format(
                    "produce loop stalled on screen=%s layer=%s (tick=%d)",
                    tostring(st.screen), tostring(st.topLayer), tick
                ))
                stallCount = 0
            else
                pilot.sleep(600)
            end
        end

        ::continue_tick::
    end

    return {
        ok = true,
        completed = false,
        stepsChosen = stepsChosen,
        examsPlayed = examsPlayed,
        note = "reached maxProduceTicks",
    }
end

return M
