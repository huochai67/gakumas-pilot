-- End-to-End 0-LLM Produce Automation Loop (Hajime / N.I.A / H.I.F).
-- Usage:
--   gkpilot run produce/run_produce.lua
--   gkpilot run produce/run_produce.lua --args '{"scenario":"nia","solverBudgetMs":400}'

local config = require("produce.config")
local prepare = require("produce.prepare")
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

local function is_produce_state_error(ps)
    if not ps then
        return true, "empty response"
    end
    local err = ps.error
    if err ~= nil and tostring(err) ~= "" and not tostring(err):find("no produce in progress", 1, true) then
        return true, tostring(err)
    end
    return false, nil
end

local function read_produce_state_checked(attempts)
    local tries = attempts or 3
    local last_err = "unknown error"
    for i = 1, tries do
        local ps = pilot.read.produce_state()
        local failed, err_msg = is_produce_state_error(ps)
        if not failed then
            return ps, nil
        end
        last_err = err_msg or last_err
        if i < tries then
            pilot.sleep(300)
        end
    end
    return nil, last_err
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
    local sawProduceResult = false
    local stallCount = 0
    local blockedTicks = 0
    local sameAdvSkipCount = 0
    local lastChosenStep = -1
    local lastShopStep = -99
    local lastOutingStep = -99
    local outingRetries = 0
    local outingRetryStep = -99
    local cardSelectRetries = 0
    local lastEventKey = ""
    local customizeTicks = 0
    local function record_stall(st, tick, detail)
        stallCount = stallCount + 1
        if stallCount >= 18 then
            local suffix = (detail and detail ~= "") and (" (" .. tostring(detail) .. ")") or ""
            pilot.handoff("produce_stalled", string.format(
                "produce loop stalled on screen=%s layer=%s (tick=%d)%s",
                tostring(st.screen), tostring(st.topLayer), tick, suffix
            ))
            stallCount = 0
        else
            pilot.sleep(600)
        end
    end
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
            local layer = tostring(st.topLayer)
            if layer:find("ProduceDrinkMax") then
                pilot.log("[produce] foreground DrinkMax sheet -> smart discard")
                local ok_dm, dm_msg = handlers.handle_drink_max(cfg, pilot.read.produce_state())
                if ok_dm then
                    stallCount = 0
                    pilot.sleep(400)
                else
                    pilot.warn("[produce] foreground DrinkMax sheet failed: " .. tostring(dm_msg or ""))
                    record_stall(st, tick, dm_msg)
                end
                goto continue_tick
            end
            stallCount = 0
            if layer:find("HomeProduceProgressSheet") then
                pilot.log("[produce] resuming active produce via HomeProduceProgressSheet (再開する)")
                pilot.act.sheet_confirm()
                pilot.sleep(2000)
                pcall(function() pilot.wait.loading_done(15000) end)
                goto continue_tick
            elseif layer:find("ProduceAuditionContinueWarningSheet") then
                pilot.log("[produce] audition continue warning -> declining continue (プロデュース終了) to proceed to settlement")
                pilot.act.sheet_close()
                pilot.sleep(1000)
                pcall(function() pilot.wait.loading_done(12000) end)
                goto continue_tick
            elseif layer:find("ProduceBulkRewardSelector") then
                pilot.log("[produce] foreground ProduceBulkRewardSelector -> selecting first reward & executing")
                pilot.sleep(450)
                pilot.act.click_path({ path = "Canvas/UIContentArea/ContentRoot/ProduceRewardGridList/Scroll/Viewport/Content/ProduceRewardGridListCell(Clone)/ProduceRewardIconButton" })
                pilot.sleep(400)
                pilot.act.click_path({ path = "Canvas/FrontUIContentArea/ButtonRoot/ExecuteButton" })
                pilot.sleep(700)
                pcall(function() pilot.wait.loading_done(10000) end)
                goto continue_tick
            elseif layer:find("ProduceCardSelectorOverlay") then
                local exChk = pilot.read.exam_state()
                if not exChk or not exChk.active then
                    local sel = exChk and exChk.selectOverlay
                    local cards = (sel and sel.cards) or {}
                    local minK = math.max(1, tonumber(sel and sel.min) or 1)
                    if sel and sel.active and #cards >= minK then
                        local indices = {}
                        for i = 0, minK - 1 do
                            indices[#indices + 1] = i
                        end
                        pilot.log(string.format("[produce] foreground non-exam ProduceCardSelectorOverlay -> selecting %d/%d cards", minK, #cards))
                        pilot.sleep(500)
                        local selRes = pilot.act.exam_select_cards({ indices = indices })
                        local selMsg = tostring(selRes and selRes.message or "")
                        pilot.log("[produce] exam_select_cards -> " .. selMsg)
                        if selMsg:find("NOT confirmed") or string.lower(selMsg):find("failed") then
                            cardSelectRetries = cardSelectRetries + 1
                            if cardSelectRetries >= 3 then
                                pilot.handoff("card_select", "ProduceCardSelectorOverlay selection failed: " .. selMsg)
                                cardSelectRetries = 0
                            end
                        else
                            cardSelectRetries = 0
                        end
                        pilot.sleep(700)
                        pcall(function() pilot.wait.loading_done(10000) end)
                    else
                        cardSelectRetries = cardSelectRetries + 1
                        pilot.warn(string.format(
                            "[produce] ProduceCardSelectorOverlay unreadable/insufficient cards (active=%s, cards=%d, min=%d, attempt=%d/3)",
                            tostring(sel and sel.active), #cards, minK, cardSelectRetries
                        ))
                        if cardSelectRetries >= 3 then
                            pilot.handoff("card_select", "ProduceCardSelectorOverlay could not be resolved automatically")
                            cardSelectRetries = 0
                        else
                            pilot.sleep(600)
                        end
                    end
                    goto continue_tick
                end
            elseif layer:find("SimpleSheet") or layer:find("SkipConfirm")
                or (layer:find("ConfirmSheet") and not layer:find("GiveUp") and not layer:find("Retire") and not layer:find("Suspend") and not layer:find("Interrupt") and not layer:find("Error")) then
                if cfg.skipUnreadStory == false and (layer:find("SimpleSheet") or layer:find("SkipConfirm")) then
                    pilot.handoff("unread_story", "Story skip confirmation requires user input: " .. layer)
                else
                    pilot.log("[produce] confirming foreground sheet (" .. layer .. ")")
                    pilot.act.sheet_confirm()
                    pilot.sleep(700)
                    pcall(function() pilot.wait.loading_done(10000) end)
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
            sawProduceResult = true
            local resultButtons = {
                "ScreenCanvas/MemoryDetail/MemoryDetailView/FixedHeaderLayout/Canvas/UIContentArea/MemoryDetailCloseButton",
                "ScreenCanvas/ContentArea/RewardContent/Button/AchievementGoNextButton",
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
                local psRwTop = pilot.read.produce_state()
                local okRw, rwMsg = handlers.handle_reward(rwOnTop, cfg, psRwTop)
                if okRw then
                    stallCount = 0
                else
                    pilot.warn("[produce] reward on AuditionBattleResult not handled: " .. tostring(rwMsg or ""))
                    record_stall(st, tick, rwMsg)
                end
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
            local psRw = pilot.read.produce_state()
            local okRw, rwMsg = handlers.handle_reward(rw, cfg, psRw)
            if okRw then
                stallCount = 0
            else
                pilot.warn("[produce] reward not handled: " .. tostring(rwMsg or ""))
                record_stall(st, tick, rwMsg)
            end
            goto continue_tick
        end
        -- 3b. Dismiss any floating RewardGetView acquisition overlay (e.g. after shop purchase)
        -- before attempting to click behind its DialogBackBlocking overlay.
        if has_active_node("RewardGetView") then
            stallCount = 0
            blockedTicks = 0
            pilot.log("[produce] clearing RewardGetView overlay")
            pilot.act.produce_advance()
            pilot.sleep(500)
            goto continue_tick
        end

        -- 4. Produce Event choice screen (only when UI choice buttons are actually rendered, ready, and not yet submitted)
        local ev = pilot.read.produce_event()
        if handlers.has_ready_event_choice(ev) then
            local ps = pilot.read.produce_state()
            local evKey = string.format("%d:%s", tonumber(ps and ps.stepNumber) or -1, tostring(ev.eventId or ""))
            if evKey ~= lastEventKey or tostring(ev.eventId or "") == "" then
                stallCount = 0
                local okEv = handlers.handle_event(ev, ps)
                if okEv and tostring(ev.eventId or "") ~= "" then
                    lastEventKey = evKey
                end
                goto continue_tick
            end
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
                handlers.handle_shop(shop, cfg, psNow)
            end
            goto continue_tick
        end

        -- 6. Produce Outing (おでかけ / 営業)
        local outing = pilot.read.produce_outing()
        if outing and outing.outingScreenOpen then
            local ps = pilot.read.produce_state()
            local stepNum = (ps and ps.stepNumber) or -1
            if stepNum ~= lastOutingStep then
                if stepNum ~= outingRetryStep then
                    outingRetryStep = stepNum
                    outingRetries = 0
                end
                local okOut, outMsg = handlers.handle_outing(outing, ps)
                if okOut then
                    stallCount = 0
                    lastOutingStep = stepNum
                    outingRetries = 0
                else
                    outingRetries = outingRetries + 1
                    pilot.warn(string.format("[produce] outing failed (attempt %d/3): %s", outingRetries, tostring(outMsg or "")))
                    if outingRetries >= 3 then
                        pilot.handoff("outing_failed", "おでかけ/営業选择多次失败: " .. tostring(outMsg or ""))
                        outingRetries = 0
                    else
                        pilot.sleep(800)
                    end
                end
                goto continue_tick
            end
        end

        -- 7. Produce Customize (特別指導)
        local cards = pilot.read.produce_cards()
        if cards and cards.customizeScreenOpen then
            stallCount = 0
            customizeTicks = customizeTicks + 1
            handlers.handle_customize(cards, customizeTicks > 12)
            goto continue_tick
        else
            customizeTicks = 0
        end

        -- 8. Produce Schedule step selection
        local ps, ps_err = read_produce_state_checked(3)
        if ps_err then
            pilot.warn("[produce] produce_state read failed: " .. ps_err)
            return {
                ok = false,
                completed = false,
                stage = "check_produce_state",
                error = "produce_state_read_failed",
                message = "produce_state read failed: " .. ps_err,
            }
        end
        if not ps or not ps.inProgress then
            if stepsChosen == 0 and examsPlayed == 0 and not sawProduceResult then
                pilot.log("[produce] no active produce run -> running scenario & idol selection")
                local prep_res = prepare.select_scenario_and_idol(cfg, { confirmIdol = true })
                if not prep_res or not prep_res.ok then
                    local err_msg = tostring(prep_res and prep_res.message or "开局选剧本/角色失败")
                    pilot.warn("[produce] prepare failed: " .. err_msg)
                    return {
                        ok = false,
                        completed = false,
                        stage = prep_res and prep_res.stage or "prepare",
                        error = prep_res and prep_res.error or err_msg,
                        message = err_msg,
                    }
                end
                pilot.log("[produce] " .. tostring(prep_res.message))
                pilot.handoff("produce_prepare_ready", "已完成剧本与角色选择，请在支援卡/回忆编成确认开始培育后继续")
                stallCount = 0
                goto continue_tick
            end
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
            pilot.log("[produce] DrinkMax sheet open -> smart discard")
            local ok_dm, dm_msg = handlers.handle_drink_max(cfg, pilot.read.produce_state())
            if ok_dm then
                stallCount = 0
                pilot.sleep(400)
            else
                pilot.warn("[produce] DrinkMax sheet handling failed: " .. tostring(dm_msg or ""))
                record_stall(st, tick, dm_msg)
            end
        elseif msg:find("SHEET_OPEN") then
            stallCount = 0
            if cfg.skipUnreadStory == false and (msg:find("SimpleSheet") or msg:find("SkipConfirm")) then
                pilot.handoff("unread_story", "Story skip confirmation requires user input: " .. msg)
            else
                pilot.act.sheet_confirm()
                pilot.sleep(600)
            end
        elseif msg:find("blocked:", 1, true) then
            -- Screen is currently covered by CampusBlocking / Loading (e.g. ExamResult CompleteResultAsync).
            -- Wait passively instead of double-clicking behind the blocker (which triggers Error 1001).
            sameAdvSkipCount = 0
            blockedTicks = blockedTicks + 1
            if blockedTicks >= 60 then
                blockedTicks = 0
                record_stall(st, tick, msg)
            else
                pilot.sleep(400)
            end
        elseif msg ~= "nothing to advance" and msg ~= "" then
            stallCount = 0
            blockedTicks = 0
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
            blockedTicks = 0
            record_stall(st, tick)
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

local function format_action_label(action)
    if type(action) ~= "table" or #action == 0 then
        return "等待首次求解"
    end
    local op = tostring(action[1] or "")
    if op == "play" then
        return "打出手牌 #" .. tostring(action[2] or 0)
    elseif op == "drink" then
        return "使用饮料 #" .. tostring(action[2] or 0)
    elseif op == "end" then
        return "结束回合"
    elseif op == "select" then
        return "选择卡牌"
    end
    return op
end

local function attr_pill_style(attr)
    local t = string.lower(tostring(attr or ""))
    if t:find("vocal") or t == "vo" then
        return "Vo", "rose"
    elseif t:find("dance") or t == "da" then
        return "Da", "sky"
    else
        return "Vi", "amber"
    end
end

local function rarity_tone(rarity)
    local r = string.upper(tostring(rarity or ""))
    if r == "SSR" then return "amber"
    elseif r == "SR" then return "indigo"
    else return "neutral" end
end

local function plan_tone(plan)
    local p = string.lower(tostring(plan or ""))
    if p:find("sense") or p == "plan1" then return "rose"
    elseif p:find("logic") or p == "plan2" then return "sky"
    elseif p:find("anomaly") or p == "plan3" then return "indigo"
    else return "neutral" end
end

local function build_setup_card(cfg, cat)
    local groups = (cat and type(cat.groups) == "table") and cat.groups or {}
    local chars = (cat and type(cat.characters) == "table") and cat.characters or {}
    local cards = (cat and type(cat.idolCards) == "table") and cat.idolCards or {}
    local prep = (cat and type(cat.prepare) == "table") and cat.prepare or nil
    local has_catalog = (#groups > 0 or #chars > 0)

    local sel_group_id = tostring(cfg.produceGroupId or "")
    local sel_prod_id = tostring(cfg.produceId or "")
    local sel_scen = tostring(cfg.scenario or "auto")
    local sel_char_id = tostring(cfg.targetCharacterId or "")
    local sel_card_id = tostring(cfg.targetIdolCardId or "")

    -- Resolve active group & produce from live catalog
    local active_group = nil
    local active_prod = nil
    for _, g in ipairs(groups) do
        if sel_prod_id ~= "" and type(g.produces) == "table" then
            for _, p in ipairs(g.produces) do
                if tostring(p.id) == sel_prod_id then
                    active_group = g
                    active_prod = p
                    break
                end
            end
        end
        if active_group then break end
    end
    if not active_group then
        for _, g in ipairs(groups) do
            if sel_group_id ~= "" and tostring(g.id) == sel_group_id then
                active_group = g
                break
            end
        end
    end
    if not active_group and sel_scen ~= "auto" and sel_scen ~= "" then
        for _, g in ipairs(groups) do
            if tostring(g.scenarioKey or "") == sel_scen then
                active_group = g
                break
            end
        end
    end

    -- Resolve active character & card from live catalog
    local active_card = nil
    if sel_card_id ~= "" then
        for _, c in ipairs(cards) do
            if tostring(c.idolCardId) == sel_card_id then
                active_card = c
                if sel_char_id == "" then
                    sel_char_id = tostring(c.characterId or "")
                end
                break
            end
        end
    end
    local active_char = nil
    if sel_char_id ~= "" then
        for _, ch in ipairs(chars) do
            if tostring(ch.id) == sel_char_id then
                active_char = ch
                break
            end
        end
    end

    -- Header summary badges
    local badges = {}
    if active_group then
        local lbl = tostring(active_group.name or active_group.id)
        if active_prod then
            lbl = lbl .. " · " .. tostring(active_prod.name or active_prod.id)
        else
            lbl = lbl .. " · 最高难度"
        end
        table.insert(badges, { text = lbl, tone = "indigo" })
    elseif sel_scen ~= "auto" then
        table.insert(badges, { text = "剧本 " .. sel_scen, tone = "indigo" })
    else
        table.insert(badges, { text = "剧本 自动", tone = "neutral" })
    end

    if active_card then
        table.insert(badges, {
            text = string.format("%s · %s", tostring(active_card.characterName or sel_char_id), tostring(active_card.name or sel_card_id)),
            tone = "rose",
        })
    elseif active_char then
        table.insert(badges, {
            text = tostring(active_char.name or sel_char_id) .. " · 自动最强卡",
            tone = "rose",
        })
    elseif sel_char_id ~= "" then
        table.insert(badges, { text = "角色 " .. sel_char_id, tone = "rose" })
    else
        table.insert(badges, { text = "角色 游戏默认", tone = "neutral" })
    end

    local children = {}

    if not has_catalog then
        table.insert(children, {
            type = "notice",
            tone = "sky",
            title = "等待同步游戏剧本与角色目录",
            text = "连接游戏并部署最新 GakumasPilotBridge 插件后，此处将实时加载全部培育剧本/难度与已拥有的 P 偶像卡供一键点选。",
        })
    else
        -- 1. Scenario group selector
        local group_opts = {
            { value = "", label = "自动（跟随当前）" },
        }
        for _, g in ipairs(groups) do
            local label = tostring(g.name or g.id)
            if g.unlocked == false then
                label = label .. " [未解锁]"
            end
            table.insert(group_opts, {
                value = tostring(g.id),
                label = label,
            })
        end
        table.insert(children, {
            type = "select",
            label = "1. 培育剧本",
            value = active_group and tostring(active_group.id) or "",
            action = "set_produce_group",
            options = group_opts,
        })

        -- 2. Difficulty / specific produce selector for active group
        if active_group and type(active_group.produces) == "table" and #active_group.produces > 0 then
            local prod_opts = {
                { value = "", label = "自动（最高已解锁难度）" },
            }
            for _, p in ipairs(active_group.produces) do
                local ap = tonumber(p.actionPoint) or 0
                local lbl = tostring(p.name or p.id)
                if ap > 0 then
                    lbl = string.format("%s (AP %d)", lbl, ap)
                end
                if p.unlocked == false then
                    lbl = lbl .. " [未解锁]"
                end
                table.insert(prod_opts, {
                    value = tostring(p.id),
                    label = lbl,
                })
            end
            table.insert(children, {
                type = "select",
                label = "2. 难度 / 路线",
                value = active_prod and tostring(active_prod.id) or "",
                action = "set_produce_id",
                payload = {
                    produceGroupId = tostring(active_group.id),
                    scenarioKey = tostring(active_group.scenarioKey or "auto"),
                },
                options = prod_opts,
            })
        end

        table.insert(children, { type = "divider" })

        -- 3. Character filter pills
        local char_pills = {
            {
                text = "不指定（沿用默认）",
                tone = (sel_char_id == "" and sel_card_id == "") and "rose" or "neutral",
                highlight = (sel_char_id == "" and sel_card_id == ""),
                action = "set_target_character",
                payload = { characterId = "" },
            },
        }
        for _, ch in ipairs(chars) do
            local cid = tostring(ch.id or "")
            local is_sel = (cid == sel_char_id)
            table.insert(char_pills, {
                text = tostring(ch.name or cid),
                sub = tostring(tonumber(ch.ownedCardCount) or 0),
                tone = is_sel and "rose" or "neutral",
                highlight = is_sel,
                action = "set_target_character",
                payload = { characterId = cid },
            })
        end
        table.insert(children, {
            type = "pills",
            label = string.format("3. 选择培育角色（已拥有 %d 名角色 · %d 张 P 偶像卡）", #chars, #cards),
            pills = char_pills,
        })

        -- 4. P-Idol card picker for selected character
        if sel_char_id ~= "" then
            local card_tiles = {
                {
                    tag = "AUTO",
                    title = "自动选择最强卡",
                    subtitle = "按稀有度 > 特训 > 才能开花自动选取",
                    tone = (sel_card_id == "") and "indigo" or "neutral",
                    highlight = (sel_card_id == ""),
                    action = "set_target_idol_card",
                    payload = { characterId = sel_char_id, idolCardId = "" },
                },
            }
            for _, c in ipairs(cards) do
                if tostring(c.characterId or "") == sel_char_id then
                    local cid = tostring(c.idolCardId or "")
                    local is_sel = (cid == sel_card_id)
                    local rar = string.upper(tostring(c.rarity or ""))
                    local plan = tostring(c.planLabel or c.planType or "")
                    local badges_c = {
                        { text = rar, tone = rarity_tone(rar) },
                    }
                    if plan ~= "" then
                        table.insert(badges_c, { text = plan, tone = plan_tone(plan) })
                    end
                    if is_sel then
                        table.insert(badges_c, { text = "已选", tone = "emerald" })
                    end
                    table.insert(card_tiles, {
                        tag = string.format("★%d · 特训%d", tonumber(c.levelLimitRank) or 0, tonumber(c.potentialRank) or 0),
                        title = tostring(c.name or cid),
                        subtitle = string.format("Vo %d / Da %d / Vi %d · HP %d",
                            tonumber(c.vocal) or 0, tonumber(c.dance) or 0, tonumber(c.visual) or 0, tonumber(c.stamina) or 0),
                        badges = badges_c,
                        tone = is_sel and "indigo" or "neutral",
                        highlight = is_sel,
                        action = "set_target_idol_card",
                        payload = { characterId = sel_char_id, idolCardId = cid },
                    })
                end
            end
            table.insert(children, {
                type = "tile_grid",
                columns = 3,
                label = string.format("4. 选择 %s 的 P 偶像卡（点击即保存）", tostring(active_char and active_char.name or sel_char_id)),
                tiles = card_tiles,
            })
        end
    end

    -- Live preparation state banner when currently on setup screens
    if prep and (prep.topOpen or prep.idolSelectOpen or prep.supportSelectOpen or prep.memorySelectOpen or prep.startConfirmOpen) then
        local stage_text = tostring(prep.screenState or "")
        if prep.idolSelectOpen then
            stage_text = string.format(
                "偶像选择画面 · %s · 当前选中 [%s]",
                tostring(prep.selectedProduceName or prep.selectedProduceId or ""),
                tostring(prep.selectedIdolCardName or prep.selectedIdolCardId or "-")
            )
            if prep.selectedIdolDisabled then
                stage_text = stage_text .. " (不可用: " .. tostring(prep.selectedIdolDisableReason or "") .. ")"
            end
        elseif prep.topOpen then
            stage_text = "培育首页 ProduceTop · 当前聚焦 " .. tostring(prep.currentProduceGroupId or "-")
        elseif prep.supportSelectOpen then
            stage_text = "支援卡编成画面（剧本与角色已确认）"
        elseif prep.memorySelectOpen then
            stage_text = "回忆编成画面"
        elseif prep.startConfirmOpen then
            stage_text = "最终培育确认画面"
        end
        table.insert(children, {
            type = "banner",
            label = "当前游戏准备进度：",
            text = stage_text,
        })
    end

    return {
        type = "card",
        title = "开局剧本 & 角色选择",
        subtitle = "配置开新局时自动选中的剧本、难度与 P 偶像卡（点选即自动保存）",
        badges = badges,
        children = children,
    }
end

local function step_short_label(stepType, kind)
    local st = tostring(stepType or "")
    local k = tostring(kind or "")
    if k == "interval" or st == "Interval" then return "休整" end
    if k == "refresh" or st == "Refresh" then return "休息" end
    if k == "exam" or st:find("Audition") then
        if st:find("Final") then return "期末考" end
        return "考试"
    end
    if k == "shop" or st == "Shop" then return "商店" end
    if k == "customize" or st == "Customize" then return "强化" end
    if k == "business" or st == "Business" or st == "EventBusiness" then return "营业" end
    if k == "outing" or st == "EventActivity" then return "外出" end
    if k == "present" or st:find("Present") then return "支給" end
    if k == "event" or st == "EventSchool" then return "授業" end
    if k == "lesson" or st:find("Lesson") then
        local attr = st:find("Vocal") and "Vo" or (st:find("Dance") and "Da" or (st:find("Visual") and "Vi" or ""))
        if st:find("Sp") then return "SP" .. attr end
        if st:find("Hard") then return "追" .. attr end
        if st:find("SelfLesson") then return "自" .. attr end
        return attr ~= "" and (attr .. "课") or "课程"
    end
    return st ~= "" and st:sub(1, 6) or "-"
end

local function drink_rarity_style(rarity)
    local r = string.upper(tostring(rarity or ""))
    if r == "SSR" then return "SSR", "amber" end
    if r == "SR" then return "SR", "indigo" end
    if r == "R" then return "R", "sky" end
    if r == "N" then return "N", "neutral" end
    return r ~= "" and r or "?", "neutral"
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

local function synthesize_live_opts(ps, opts, sched)
    if opts and type(opts.cells) == "table" and (#opts.cells > 0 or #(opts.selectableStepTypes or {}) > 0) then
        return opts
    end
    local pending = first_pos(
        opts and opts.pendingStepNumber,
        ps and ps.pendingStepNumber,
        ps and ps.offeredStepNumber,
        ps and ps.stepNumber
    )
    local selectable = {}
    local cells = {}
    local refreshAvail = (ps and ps.refreshAvailable == true) or false
    local srcList = (ps and type(ps.selectableOptions) == "table" and #ps.selectableOptions > 0) and ps.selectableOptions or nil
    if not srcList and sched and type(sched.days) == "table" then
        for _, d in ipairs(sched.days) do
            if (tonumber(d.stepNumber) or 0) == pending or (pending == 0 and d.selectedStepType == "Unknown") then
                pending = tonumber(d.stepNumber) or pending
                srcList = d.selectableStepTypes or d.stepTypes
                if d.refreshAvailable == true then refreshAvail = true end
                break
            end
        end
    end
    for idx, entry in ipairs(srcList or {}) do
        local s = tostring(entry or "")
        local st, kind = s:match("^([^|]+)|?(.*)$")
        if st and st ~= "" and st ~= "Unknown" then
            selectable[#selectable + 1] = st
            if st == "Refresh" then
                refreshAvail = true
            else
                cells[#cells + 1] = {
                    index = idx,
                    stepType = st,
                    kind = (st == "Interval") and "interval" or (kind or ""),
                    parameterType = "",
                    selectable = true,
                }
            end
        end
    end
    return {
        pendingStepNumber = pending,
        refreshAvailable = refreshAvail,
        selectableStepTypes = selectable,
        cells = cells,
    }
end

local function build_dp_visual_card(cfg, ps, opts, sched)
    local resolved = config.resolve(cfg, ps)
    local is_live = ps and ps.inProgress == true
    local dp_res
    local badge_text
    local badge_tone
    local subtitle

    if is_live then
        local eff_opts = synthesize_live_opts(ps, opts, sched)
        dp_res = planner.plan_dp(ps, eff_opts, sched or { days = {} }, resolved)
        local ref_n = tonumber(dp_res.plannedRefreshes) or 0
        badge_text = (ref_n == 0)
            and ("实况规划 · 全程0休 (H=" .. tostring(dp_res.horizon or 1) .. ")")
            or string.format("实况规划 · 计划休%d次 (H=%d)", ref_n, tonumber(dp_res.horizon or 1))
        badge_tone = (ref_n == 0) and "emerald" or "amber"
        local tgtStr = ""
        if dp_res.statTargets and dp_res.statTargets.next and dp_res.projectedStats then
            local nt = dp_res.statTargets.next
            local pj = dp_res.projectedStats
            tgtStr = string.format(
                " · 预计三围 %d/%d/%d (考试标 %d/%d/%d)",
                pj.vocal or 0, pj.dance or 0, pj.visual or 0,
                nt.vocal or 0, nt.dance or 0, nt.visual or 0
            )
        end
        subtitle = string.format(
            "当前 HP %d/%d · 考前自动回体 +%d%s · %s",
            tonumber(dp_res.currentStamina) or tonumber(ps.stamina) or 0,
            tonumber(dp_res.maxStamina) or tonumber(ps.maxStamina) or 30,
            tonumber(dp_res.preExamAutoRecovery) or 0,
            tgtStr,
            tostring(dp_res.reason or "")
        )
    else
        local demo_ps = {
            stamina = 11,
            maxStamina = 30,
            producePoint = 160,
            vocal = 360,
            dance = 290,
            visual = 310,
            vocalGrowthRatePermil = 200,
            danceGrowthRatePermil = 120,
            visualGrowthRatePermil = 80,
            vocalLimit = 1500,
            danceLimit = 1500,
            visualLimit = 1500,
            pendingStepNumber = 4,
        }
        local demo_opts = {
            pendingStepNumber = 4,
            refreshAvailable = true,
            selectableStepTypes = { "LessonVocalSp", "EventActivity", "Shop", "Refresh" },
            cells = {
                { index = 1, stepType = "LessonVocalSp", kind = "lesson", parameterType = "Vocal", selectable = true },
                { index = 2, stepType = "EventActivity", kind = "outing", parameterType = "", selectable = true },
                { index = 3, stepType = "Shop", kind = "shop", parameterType = "", selectable = true },
            },
        }
        local demo_sched = {
            refreshRecoveryPermil = 500,
            remainRefreshCount = 2,
            days = {
                { stepNumber = 4, stepTypes = { "LessonVocalSp|lesson", "EventActivity|outing", "Shop|shop", "Refresh|refresh" } },
                { stepNumber = 5, stepTypes = { "EventSchool|event" } },
                { stepNumber = 6, stepTypes = { "LessonDanceNormal|lesson", "EventActivity|outing", "Refresh|refresh" } },
                { stepNumber = 7, stepTypes = { "AuditionMid1|exam" } },
            },
        }
        dp_res = planner.plan_dp(demo_ps, demo_opts, demo_sched, resolved)
        badge_text = "配置预演 · 进局后切换实况"
        badge_tone = "sky"
        subtitle = string.format(
            "优先全程0休（授業 -%d / 外出 +%.0f%% / 考前 +%.0f%%）模拟 4 步进考场轨迹",
            tonumber(resolved.eventSchoolStaminaCost) or 5,
            (tonumber(resolved.outingRecoveryPermil) or 400) / 10,
            (tonumber(resolved.preExamAutoRecoveryPermil) or 500) / 10
        )
    end

    local chart_steps = {}
    for _, st in ipairs(dp_res.plan or {}) do
        chart_steps[#chart_steps + 1] = {
            stepNumber = st.stepNumber,
            stepType = st.stepType,
            kind = st.kind,
            shortLabel = step_short_label(st.stepType, st.kind),
            startStamina = st.startStamina,
            endStamina = st.endStamina,
            imm = st.imm,
        }
    end

    local chart_candidates = {}
    for _, c in ipairs(dp_res.candidates or {}) do
        chart_candidates[#chart_candidates + 1] = {
            stepType = c.stepType,
            kind = c.kind,
            label = step_short_label(c.stepType, c.kind) .. " · " .. tostring(c.stepType),
            q = c.q,
            imm = c.imm,
            pen = c.pen,
            nextStamina = c.nextStamina,
            deltaStamina = c.deltaStamina,
            chosen = c.chosen == true,
        }
    end

    return {
        type = "card",
        title = "体力动态规划（DP）轨迹可视化",
        subtitle = subtitle,
        badge = badge_text,
        tone = badge_tone,
        children = {
            {
                type = "stamina_chart",
                maxStamina = dp_res.maxStamina or (is_live and tonumber(ps.maxStamina)) or 30,
                currentStamina = dp_res.currentStamina or (is_live and tonumber(ps.stamina)) or 0,
                targetStamina = dp_res.targetStamina or 0,
                dangerStamina = dp_res.dangerStamina or 0,
                plannedRefreshes = dp_res.plannedRefreshes or 0,
                endsWithExam = dp_res.endsWithExam == true,
                remainRefreshCount = dp_res.remainRefreshCount,
                dpValue = dp_res.value or 0,
                steps = chart_steps,
                candidates = chart_candidates,
                emptyText = "进入日程选择后将展示多步体力规划轨迹",
            },
        },
    }
end

local function build_drink_max_card(dm, cfg, ps)
    if not dm or dm.active ~= true or type(dm.items) ~= "table" or #dm.items == 0 then
        return nil
    end
    local resolved = config.resolve(cfg, ps)
    local discardCount = math.max(1, math.min(#dm.items, math.floor(tonumber(dm.discardCount) or 1)))
    local discardSlots, discardedItems, keptItems = handlers.pick_drinks_to_discard(dm.items, discardCount, resolved, ps)
    local discardSet = {}
    for _, s in ipairs(discardSlots) do discardSet[s] = true end
    local scoreBySlot = {}
    for _, entry in ipairs(discardedItems or {}) do
        scoreBySlot[entry.slot] = entry.score
    end
    for _, entry in ipairs(keptItems or {}) do
        scoreBySlot[entry.slot] = entry.score
    end

    local tiles = {}
    for i, it in ipairs(dm.items) do
        local slot = (it.slot ~= nil) and it.slot or (i - 1)
        local isDiscard = discardSet[slot] == true
        local rText, rTone = drink_rarity_style(it.rarity)
        local sc = scoreBySlot[slot]
        if sc == nil then
            sc = handlers.score_drink(it, resolved, ps)
        end
        local badges = {
            { text = rText, tone = rTone },
            { text = isDiscard and "将丢弃" or "保留", tone = isDiscard and "rose" or "emerald" },
        }
        if it.isGetDrink then
            table.insert(badges, { text = "新获", tone = "sky" })
        end
        table.insert(tiles, {
            tag = string.format("#%d · %.0f分", slot, sc),
            title = tostring(it.name or it.id or "Drink"),
            subtitle = tostring(it.description or ""),
            badges = badges,
            tone = isDiscard and "rose" or rTone,
            highlight = not isDiscard and rText == "SSR",
            muted = isDiscard,
            strikethrough = isDiscard,
        })
    end

    return {
        type = "card",
        title = "饮料超限智能丢弃预览（DrinkMax）",
        subtitle = string.format("上限 %d 瓶 · 需丢弃 %d 瓶 · 自动按品质（SSR > SR > R > N + 效用）保留最优组合", tonumber(dm.drinkLimitCount) or 3, discardCount),
        badge = "超限待处理",
        tone = "rose",
        children = {
            {
                type = "tile_grid",
                columns = 4,
                tiles = tiles,
            },
            {
                type = "row",
                children = {
                    {
                        type = "button",
                        label = "按品质执行丢弃",
                        tone = "rose",
                        action = "drink_max_auto_discard",
                        needsGame = true,
                    },
                },
            },
        },
    }
end

M.ui = {
    title = "培育 & 考试",
    subtitle = "Open-GNRPA 实时求解",
    icon = "sparkles",
    placement = "sidebar",
    order = 10,
    pollMs = 2200,
    liveReaders = { "produce_state", "exam_state", "produce_catalog", "produce_schedule", "produce_options", "produce_drink_max" },

    render = function(ctx)
        local cfg = ctx.config or {}
        local live = ctx.live or {}
        local ps = type(live.produce_state) == "table" and live.produce_state or nil
        local ex = type(live.exam_state) == "table" and live.exam_state or nil
        local cat = type(live.produce_catalog) == "table" and live.produce_catalog or nil
        local sched = type(live.produce_schedule) == "table" and live.produce_schedule or nil
        local opts = type(live.produce_options) == "table" and live.produce_options or nil
        local dm = type(live.produce_drink_max) == "table" and live.produce_drink_max or nil
        local sess = type(ctx.examSession) == "table" and ctx.examSession or {}
        local all_scripts = type(ctx.scripts) == "table" and ctx.scripts or {}
        local solver_mode = tostring(cfg.solverMode or "open-gnrpa")
        local scenario = tostring(cfg.scenario or "auto")
        local budget_ms = tonumber(cfg.solverBudgetMs) or 350

        -- Active recommendation index from latest solver session decision
        local last_act = sess.lastAction
        local rec_play_idx = (type(last_act) == "table" and last_act[1] == "play") and tonumber(last_act[2]) or -1
        local rec_drink_idx = (type(last_act) == "table" and last_act[1] == "drink") and tonumber(last_act[2]) or -1

        -- Produce stats
        local vo = tonumber(ps and ps.vocal) or 0
        local da = tonumber(ps and ps.dance) or 0
        local vi = tonumber(ps and ps.visual) or 0
        local vo_cap = (tonumber(ps and ps.vocalLimit) and tonumber(ps.vocalLimit) > 0) and tonumber(ps.vocalLimit) or math.max(1000, vo, da, vi)
        local da_cap = (tonumber(ps and ps.danceLimit) and tonumber(ps.danceLimit) > 0) and tonumber(ps.danceLimit) or math.max(1000, vo, da, vi)
        local vi_cap = (tonumber(ps and ps.visualLimit) and tonumber(ps.visualLimit) > 0) and tonumber(ps.visualLimit) or math.max(1000, vo, da, vi)
        local produce_subtitle = "连接游戏后自动同步培育数据"
        if ps and type(ps.idolCardName) == "string" and ps.idolCardName ~= "" then
            produce_subtitle = string.format("%s · [%s]", tostring(type(ps.characterName) == "string" and ps.characterName or ""), ps.idolCardName)
        end

        local produce_point = tonumber(ps and ps.producePoint)
        local produce_score = tonumber(ps and ps.produceScore)
        local max_stamina = tonumber(ps and ps.maxStamina)
        local left_children = {
            {
                type = "grid",
                columns = 3,
                children = {
                    {
                        type = "stat",
                        label = "剧本 / 进度",
                        value = (ps and ps.inProgress == true)
                            and string.format("W%d D%d", tonumber(ps.week) or 0, tonumber(ps.day) or 0)
                            or tostring((ps and type(ps.produceName) == "string" and ps.produceName ~= "" and ps.produceName) or "-"),
                        sub = string.format("Step %d · %s", tonumber(ps and ps.stepNumber) or 0, tostring((ps and type(ps.produceName) == "string" and ps.produceName ~= "" and ps.produceName) or "-")),
                    },
                    {
                        type = "stat",
                        label = "P 点数",
                        value = produce_point and tostring(produce_point) or "-",
                        sub = (produce_score and produce_score > 0)
                            and ("评价分 " .. tostring(produce_score))
                            or "商店 / 强化货币",
                        tone = "amber",
                    },
                    {
                        type = "stat",
                        label = "体力",
                        value = (max_stamina and max_stamina > 0)
                            and string.format("%d/%d", tonumber(ps.stamina) or 0, max_stamina)
                            or "-",
                        sub = tostring((ps and type(ps.stepType) == "string" and ps.stepType ~= "" and ps.stepType) or "-"),
                        tone = "emerald",
                    },
                },
            },
            {
                type = "card",
                title = "三维属性与成长倍率",
                badge = "SUM " .. tostring(vo + da + vi),
                children = {
                    {
                        type = "progress",
                        label = "Vocal",
                        value = vo,
                        max = vo_cap,
                        tone = "rose",
                        badge = (ps and tonumber(ps.vocalGrowthRatePermil) and tonumber(ps.vocalGrowthRatePermil) > 0)
                            and string.format("+%.1f%%", tonumber(ps.vocalGrowthRatePermil) / 10)
                            or nil,
                    },
                    {
                        type = "progress",
                        label = "Dance",
                        value = da,
                        max = da_cap,
                        tone = "sky",
                        badge = (ps and tonumber(ps.danceGrowthRatePermil) and tonumber(ps.danceGrowthRatePermil) > 0)
                            and string.format("+%.1f%%", tonumber(ps.danceGrowthRatePermil) / 10)
                            or nil,
                    },
                    {
                        type = "progress",
                        label = "Visual",
                        value = vi,
                        max = vi_cap,
                        tone = "amber",
                        badge = (ps and tonumber(ps.visualGrowthRatePermil) and tonumber(ps.visualGrowthRatePermil) > 0)
                            and string.format("+%.1f%%", tonumber(ps.visualGrowthRatePermil) / 10)
                            or nil,
                    },
                },
            },
        }

        -- Selectable schedule options
        if ps and type(ps.selectableOptions) == "table" and #ps.selectableOptions > 0 then
            local opt_pills = {}
            for _, opt in ipairs(ps.selectableOptions) do
                table.insert(opt_pills, { text = tostring(opt), tone = "neutral" })
            end
            table.insert(left_children, {
                type = "pills",
                label = "今日可选日程",
                pills = opt_pills,
            })
        end

        -- Held P-Drinks with quality scores
        local held_drinks = (ps and type(ps.drinks) == "table") and ps.drinks or {}
        if ps and ps.inProgress == true then
            local resolved_for_drinks = config.resolve(cfg, ps)
            local held_tiles = {}
            for i, d in ipairs(held_drinks) do
                local rText, rTone = drink_rarity_style(d.rarity)
                local sc = handlers.score_drink(d, resolved_for_drinks, ps)
                table.insert(held_tiles, {
                    tag = string.format("#%d · %.0f分", tonumber(d.index) or (i - 1), sc),
                    title = tostring(d.name or d.id or "Drink"),
                    subtitle = tostring(d.description or ""),
                    badges = { { text = rText, tone = rTone } },
                    tone = rTone,
                })
            end
            local drink_lim = tonumber(ps.drinkLimit) or 3
            table.insert(left_children, {
                type = "tile_grid",
                columns = 3,
                label = string.format("持有 P 饮料 & 品质评分（%d/%d）", #held_drinks, drink_lim),
                rightText = (ps.isDrinkMax == true) and "已满 · 触发超限自动丢弃最低分" or "按 SSR > SR > R > N 排序",
                emptyText = "当前未持有 P 饮料",
                tiles = held_tiles,
            })
        end

        -- Hot-reload Lua modules shortcut pills
        local produce_script_pills = {}
        for _, sc in ipairs(all_scripts) do
            if sc.category == "produce" and sc.relPath then
                table.insert(produce_script_pills, {
                    text = tostring(sc.relPath):gsub("^produce/", ""),
                    openLua = tostring(sc.relPath),
                })
            end
        end
        if #produce_script_pills > 0 then
            table.insert(left_children, { type = "divider" })
            table.insert(left_children, {
                type = "pills",
                label = "培育 Lua 热重载策略模块（点击跳转源码）",
                pills = produce_script_pills,
            })
        end

        -- Right: Live Exam Tactical Board
        local ex_active = ex and ex.active == true
        local ex_score = tonumber(ex and ex.score) or 0
        local ex_border = tonumber(ex and (ex.clearBorder or ex.limitBorder)) or 0
        local cur_turn = tonumber(ex and ex.currentTurn) or 0
        local lim_turn = tonumber(ex and ex.limitTurn) or 0

        local exam_badges = {}
        if sess.seedLocked then
            local src = tostring(sess.lastSource or "")
            local tag = "Seed Locked"
            if src:find("^open%-gnrpa:plan%-cache") then
                tag = "Plan Cache (0ms)"
            elseif src:find("^open%-gnrpa") then
                tag = "Full-Info Memory"
            end
            table.insert(exam_badges, { text = tag, tone = "indigo" })
        end
        table.insert(exam_badges, {
            text = ex_active and string.format("Turn %d/%d", cur_turn, lim_turn) or "未在考试",
            tone = ex_active and "rose" or "neutral",
        })

        local exp_score = tonumber(sess.expectedScore)
        local right_children = {
            {
                type = "grid",
                columns = 4,
                children = {
                    {
                        type = "stat",
                        label = "当前分数",
                        value = ex_active and tostring(ex_score) or "-",
                        sub = ex_border > 0 and ("目标线 " .. tostring(ex_border)) or "无上限目标",
                        tone = "rose",
                    },
                    {
                        type = "stat",
                        label = "体力 / 元气",
                        value = ex_active
                            and string.format("%d/%d", tonumber(ex.stamina) or 0, tonumber(ex.maxStamina) or 0)
                            or "-",
                        sub = ex_active and ("元气 Block " .. tostring(tonumber(ex.block) or 0)) or "-",
                        tone = "emerald",
                    },
                    {
                        type = "stat",
                        label = "指针 / 全力值",
                        value = ex_active and tostring(type(ex.stanceType) == "string" and ex.stanceType ~= "" and ex.stanceType or "None") or "-",
                        sub = ex_active and ("FPP " .. tostring(tonumber(ex.fullPowerPoint) or 0)) or "-",
                        tone = "sky",
                    },
                    {
                        type = "stat",
                        label = "预期终分",
                        value = exp_score and tostring(math.floor(exp_score + 0.5)) or "-",
                        sub = (tonumber(sess.stepCount) or 0) > 0
                            and string.format("%.1fms · %d rollouts", tonumber(sess.lastElapsedMs) or 0, tonumber(sess.lastRollouts) or 0)
                            or "等待求解",
                        tone = "indigo",
                    },
                },
            },
        }

        if ex_active and ex_border > 0 then
            local pct = math.min(999, math.floor((ex_score / ex_border) * 100 + 0.5))
            table.insert(right_children, {
                type = "progress",
                label = "通关进度",
                value = ex_score,
                max = ex_border,
                tone = "indigo",
                badge = tostring(pct) .. "%",
            })
        end

        -- Turn Targets Ribbon
        if ex and type(ex.turnTargets) == "table" and #ex.turnTargets > 0 then
            local turn_pills = {}
            for i, t in ipairs(ex.turnTargets) do
                local tnum = tonumber(t.turn) or i
                local short, tone = attr_pill_style(t.type)
                table.insert(turn_pills, {
                    sub = "T" .. tostring(tnum),
                    text = short,
                    tone = tone,
                    highlight = (tnum == cur_turn),
                    muted = (tnum < cur_turn),
                })
            end
            table.insert(right_children, {
                type = "pills",
                label = "回合审查流行顺序（当前高亮）",
                pills = turn_pills,
            })
        end

        -- Hand cards visualizer
        local hand = (ex and type(ex.hand) == "table") and ex.hand or {}
        local hand_tiles = {}
        for i, c in ipairs(hand) do
            local idx0 = i - 1
            local playable = c.playable ~= false
            local is_rec = (idx0 == rec_play_idx)
            local badges = {}
            if (tonumber(c.upgradeCount) or 0) > 0 then
                table.insert(badges, { text = "+" .. tostring(c.upgradeCount), tone = "amber" })
            end
            if is_rec then
                table.insert(badges, { text = "推荐", tone = "indigo" })
            end
            table.insert(hand_tiles, {
                tag = "#" .. tostring(idx0),
                title = tostring(c.name or c.id or "Card"),
                badges = badges,
                tone = is_rec and "indigo" or (playable and "emerald" or "neutral"),
                highlight = is_rec,
                muted = not playable,
                strikethrough = not playable,
            })
        end
        table.insert(right_children, {
            type = "tile_grid",
            columns = 3,
            label = string.format("当前手牌（%d）", #hand),
            rightText = ex_active
                and string.format(
                    "牌库 %d · 弃牌 %d · 除外 %d",
                    type(ex.deck) == "table" and #ex.deck or 0,
                    type(ex.grave) == "table" and #ex.grave or 0,
                    type(ex.lost) == "table" and #ex.lost or 0
                )
                or nil,
            emptyText = ex_active and "手牌为空或正在抽牌动画中…" or "当前未在考试中",
            tiles = hand_tiles,
        })

        -- P Drinks
        local drinks = (ex and type(ex.drinks) == "table") and ex.drinks or {}
        if #drinks > 0 then
            local drink_tiles = {}
            for i, d in ipairs(drinks) do
                local idx0 = i - 1
                local is_rec = (idx0 == rec_drink_idx)
                local can_use = d.canUse ~= false
                local badges = {}
                if is_rec then
                    table.insert(badges, { text = "推荐", tone = "indigo" })
                end
                table.insert(drink_tiles, {
                    tag = "[" .. tostring(idx0) .. "]",
                    title = tostring(d.name or d.id or "Drink"),
                    badges = badges,
                    tone = is_rec and "indigo" or (can_use and "sky" or "neutral"),
                    highlight = is_rec,
                    muted = not can_use,
                })
            end
            table.insert(right_children, {
                type = "tile_grid",
                columns = 3,
                label = "P 饮料栏",
                tiles = drink_tiles,
            })
        end

        local last_src = (type(sess.lastSource) == "string" and sess.lastSource ~= "") and sess.lastSource or solver_mode
        -- Solver telemetry banner
        table.insert(right_children, {
            type = "banner",
            label = "最近决策：",
            text = (tonumber(sess.stepCount) or 0) > 0 and format_action_label(sess.lastAction) or "等待首次求解",
            rightText = string.format(
                "%s · 累计 %.0fms",
                last_src,
                tonumber(sess.totalComputeMs) or 0
            ),
        })

        local root_children = {
            -- Top Control Deck
            {
                type = "card",
                title = "求解器控制台",
                subtitle = "所有参数修改自动保存至 config/produce.run.json",
                children = {
                    {
                        type = "row",
                        children = {
                            {
                                type = "select",
                                value = solver_mode,
                                action = "set_solver_mode",
                                options = {
                                    { value = "open-gnrpa", label = "Open-GNRPA" },
                                    { value = "seedlock-fast", label = "Seedlock-Fast" },
                                    { value = "ismcts", label = "ISMCTS" },
                                },
                            },
                            {
                                type = "select",
                                value = scenario,
                                action = "set_scenario",
                                options = {
                                    { value = "auto", label = "自动识别" },
                                    { value = "hajime", label = "初 (Hajime)" },
                                    { value = "nia", label = "N.I.A" },
                                    { value = "hif", label = "H.I.F" },
                                },
                            },
                            {
                                type = "slider",
                                label = "预算",
                                value = budget_ms,
                                min = 50,
                                max = 30000,
                                step = 50,
                                unit = "ms",
                                action = "set_budget",
                            },
                        },
                    },
                    { type = "divider" },
                    {
                        type = "row",
                        children = {
                            {
                                type = "button",
                                label = "启动培育闭环",
                                tone = "rose",
                                action = "run_produce",
                                needsGame = true,
                                exclusive = true,
                            },
                            {
                                type = "button",
                                label = "选剧本 & 角色",
                                tone = "sky",
                                action = "prepare_select",
                                needsGame = true,
                                exclusive = true,
                            },
                            {
                                type = "button",
                                label = "仅打当前考试",
                                tone = "emerald",
                                action = "run_exam",
                                needsGame = true,
                                exclusive = true,
                            },
                            {
                                type = "button",
                                label = "单步预览",
                                tone = "indigo",
                                action = "solve_preview",
                                needsGame = true,
                            },
                            {
                                type = "button",
                                label = "重置求解会话",
                                tone = "neutral",
                                action = "reset_session",
                            },
                        },
                    },
                },
            },
            -- Scenario & Character/Idol Setup Card
            build_setup_card(cfg, cat),
            -- 5 + 7 Split: Produce State + Exam Tactical Board
            {
                type = "split",
                leftSpan = 5,
                rightSpan = 7,
                left = {
                    type = "card",
                    title = "培育实况面板",
                    subtitle = produce_subtitle,
                    badge = (ps and ps.inProgress == true) and "进行中" or tostring((ps and type(ps.status) == "string" and ps.status ~= "" and ps.status) or "未在培育"),
                    tone = (ps and ps.inProgress == true) and "emerald" or "neutral",
                    children = left_children,
                },
                right = {
                    type = "card",
                    title = "实时考试战术板 & 求解器遥测",
                    subtitle = ex_active
                        and string.format("%s · Seed %s", tostring(ex.stepType or "Exam"), tostring(ex.seed or "-"))
                        or "进入课程或审查后自动展示手牌、饮料与回合属性",
                    badges = exam_badges,
                    children = right_children,
                },
            },
            -- Full-width Stamina DP Trajectory & Candidate Comparison Visualization
            build_dp_visual_card(cfg, ps, opts, sched),
        }

        local dm_card = build_drink_max_card(dm, cfg, ps)
        if dm_card then
            table.insert(root_children, dm_card)
        end

        return {
            type = "column",
            children = root_children,
        }
    end,

    on_action = function(_ctx, action, payload)
        local cfg = pilot.config.from_schema(M.configNamespace, M.configSchema)

        if action == "set_solver_mode" then
            cfg.solverMode = tostring(payload.value or "open-gnrpa")
            pilot.config.save(M.configNamespace, cfg)
            return { message = "求解器已切换为 " .. cfg.solverMode, tone = "success" }
        end

        if action == "set_scenario" then
            cfg.scenario = tostring(payload.value or "auto")
            cfg.produceGroupId = ""
            cfg.produceId = ""
            pilot.config.save(M.configNamespace, cfg)
            return { message = "培育剧本已设为 " .. cfg.scenario, tone = "success" }
        end

        if action == "set_produce_group" then
            local gid = tostring(payload.value or "")
            cfg.produceGroupId = gid
            cfg.produceId = ""
            if gid == "" then
                cfg.scenario = "auto"
            else
                local ok_c, cat = pcall(pilot.read.produce_catalog)
                if ok_c and type(cat) == "table" and type(cat.groups) == "table" then
                    for _, g in ipairs(cat.groups) do
                        if tostring(g.id) == gid and type(g.scenarioKey) == "string" and g.scenarioKey ~= "" then
                            cfg.scenario = g.scenarioKey
                            break
                        end
                    end
                end
            end
            pilot.config.save(M.configNamespace, cfg)
            return { message = gid ~= "" and ("已选择剧本组 " .. gid) or "已切换为自动剧本", tone = "success" }
        end

        if action == "set_produce_id" then
            local pid = tostring(payload.value or "")
            cfg.produceId = pid
            if type(payload.produceGroupId) == "string" and payload.produceGroupId ~= "" then
                cfg.produceGroupId = payload.produceGroupId
            end
            if type(payload.scenarioKey) == "string" and payload.scenarioKey ~= "" then
                cfg.scenario = payload.scenarioKey
            end
            pilot.config.save(M.configNamespace, cfg)
            return { message = pid ~= "" and ("已选定难度/剧本 " .. pid) or "已设为自动最高难度", tone = "success" }
        end

        if action == "set_target_character" then
            local cid = tostring(payload.characterId or payload.value or "")
            if cid == "" or cfg.targetCharacterId ~= cid then
                cfg.targetCharacterId = cid
                cfg.targetIdolCardId = ""
            end
            pilot.config.save(M.configNamespace, cfg)
            return { message = cid ~= "" and ("目标角色已设为 " .. cid) or "已取消指定角色（沿用默认）", tone = "success" }
        end

        if action == "set_target_idol_card" then
            local cid = tostring(payload.characterId or cfg.targetCharacterId or "")
            local card_id = tostring(payload.idolCardId or payload.value or "")
            cfg.targetCharacterId = cid
            cfg.targetIdolCardId = card_id
            pilot.config.save(M.configNamespace, cfg)
            return {
                message = card_id ~= "" and ("目标 P 偶像卡已设为 " .. card_id) or "已设为该角色自动最强卡",
                tone = "success",
            }
        end

        if action == "prepare_select" then
            local resolved = config.resolve(nil, nil)
            local res = prepare.select_scenario_and_idol(resolved, { confirmIdol = true })
            return {
                message = tostring(res and res.message or (res and res.ok and "已完成剧本与角色选择" or "选择剧本/角色失败")),
                tone = (res and res.ok) and "success" or "error",
                result = res,
            }
        end

        if action == "set_budget" then
            local b = math.max(50, math.min(30000, tonumber(payload.value) or 350))
            cfg.solverBudgetMs = b
            pilot.config.save(M.configNamespace, cfg)
            return { message = string.format("求解预算已更新为 %dms", b), tone = "info" }
        end

        if action == "reset_session" then
            pilot.solver.exam_session_reset()
            return { message = "已重置考试求解会话缓存", tone = "info" }
        end

        if action == "drink_max_auto_discard" then
            local ps_now = pilot.read.produce_state()
            local resolved = config.resolve(cfg, ps_now)
            local ok_dm, msg_dm = handlers.handle_drink_max(resolved, ps_now)
            return {
                message = (msg_dm and msg_dm ~= "") and tostring(msg_dm) or (ok_dm and "已按品质完成饮料丢弃" or "饮料丢弃失败"),
                tone = ok_dm and "success" or "error",
            }
        end

        if action == "solve_preview" then
            local ex = pilot.read.exam_state()
            local resolved = config.resolve(cfg, nil)
            local solve_opts = exam_loop.build_solve_opts(ex, resolved)
            local res = pilot.solver.solve_live_exam(solve_opts)
            return {
                message = string.format(
                    "求解建议: %s · %.1fms",
                    format_action_label(res and res.action),
                    tonumber(res and res.elapsedMs) or 0
                ),
                tone = "success",
                result = res,
            }
        end

        if action == "run_exam" then
            local run_args = {
                solverMode = cfg.solverMode or "open-gnrpa",
                solverBudgetMs = tonumber(cfg.solverBudgetMs) or 350,
            }
            if cfg.scenario and cfg.scenario ~= "auto" then
                run_args.scenario = cfg.scenario
            end
            local res = exam_loop.run({ args = run_args })
            return {
                message = "当前考试执行完成",
                tone = "success",
                result = res,
            }
        end

        if action == "run_produce" then
            local run_args = {
                solverMode = cfg.solverMode or "open-gnrpa",
                solverBudgetMs = tonumber(cfg.solverBudgetMs) or 350,
            }
            if cfg.scenario and cfg.scenario ~= "auto" then
                run_args.scenario = cfg.scenario
            end
            local res = M.run({ args = run_args })
            local ok = res and res.ok ~= false
            return {
                message = (not ok)
                    and tostring(res and res.message or "培育流程失败")
                    or (res and res.completed and "本局培育已完成！" or "培育流程已结束"),
                tone = ok and "success" or "error",
                result = res,
            }
        end

        return { message = "未知操作: " .. tostring(action), tone = "error" }
    end,
}

return M
