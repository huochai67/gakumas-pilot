-- End-to-End 0-LLM Produce Automation Loop (Hajime / N.I.A / H.I.F).
-- Usage:
--   gkpilot run produce/run_produce.lua
--   gkpilot run produce/run_produce.lua --args '{"solverEffort":"deep"}'
--   gkpilot run produce/run_produce.lua --args '{"solverBudgetMs":400}'
--   gkpilot run produce/run_produce.lua --args '{"mode":"prepare"}'

local config = require("produce.config")
local prepare = require("produce.prepare")
local planner = require("produce.planner")
local handlers = require("produce.handlers")
local exam_loop = require("produce.exam_loop")
local observations = require("produce.observations")
local settlement = require("produce.settlement")
local dialog = require("lib.dialog")
local ui = require("lib.ui")

local M = {
    id = "produce.run",
    name = "培育与考试",
    description = "设置开局阵容、日程规划和考试策略",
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

-- A Live runs outside the regular screen stack. Its controls can remain
-- active in the hierarchy for the whole song, even while invisible.
local function skip_live()
    local first = pilot.read.produce_live_state()
    if first.phase == "inactive" then return false end
    local sent, failure = {}, nil
    local function stop(reason)
        failure = reason
        return true
    end
    local finished = ui.wait_until(function()
        local live = pilot.read.produce_live_state()
        local op = live.phase
        if op == "inactive" then return true end
        if live.sceneId ~= first.sceneId then return stop("Live 场景已切换") end
        if op == "waiting" then return end
        if op == "confirm" then
            if not sent.skip or not live.sheetId or live.sheetId == 0
                or (sent.confirm and sent.confirm ~= live.sheetId) then
                return stop("无法确认 Live 跳过弹窗的来源")
            end
            if sent.confirm then return end
            -- The first Live bridge reports the interface name even after it
            -- verifies the end prompt. Check the concrete foreground separately.
            -- Echo the original token and IDs for the bridge's atomic recheck.
            if live.layer == "IScreenLayer" then
                local st = pilot.state()
                if st.topLayer ~= "SimpleSheetPresenter" or not st.layersActive or st.errorSheetActive then
                    return stop("Live 结束确认弹窗已变化")
                end
                if st.loading or not st.sheetReady then return end
            elseif live.layer ~= "SimpleSheetPresenter" then
                return stop("无法确认 Live 跳过弹窗的来源")
            end
        elseif op == "skip" or op == "show" then
            if live.layer ~= "(none)" then return stop("Live 控件被遮挡") end
            if sent.skip or sent[op] then return end
        else
            return stop("无法自动跳过 Live：" .. tostring(op) .. " / " .. tostring(live.layer))
        end
        local reply = pilot.act.produce_live_action({
            op = op, sceneId = live.sceneId, sheetId = live.sheetId, expectedLayer = live.layer,
        })
        if ui.requested(reply) then
            sent[op] = op == "confirm" and live.sheetId or true
            pilot.log("[produce] Live " .. op .. " -> " .. tostring(reply.message))
        elseif reply.status ~= "pending" then
            return stop(reply.message or reply.status)
        end
    end, 15000, "Live 结束")
    if failure or not finished then
        pilot.handoff("produce_live_stalled", failure or "未确认 Live 结束，请手动处理")
    end
    return true
end

-- H.I.F displays several bonus pages above the audition result. The underlying
-- GoButton stays in the hierarchy even when it cannot receive input.
local rewardAnimations = {
    AuditionStartCharacterInfoAnimOverlayPresenter = {
        screen="AuditionBattleStart", label="Canvas/FrontUIContentArea/NextText", text="タップして次へ",
        button="Canvas/FrontUIContentArea/DismissButton", limit=3,
    },
    AuditionBattleResultHifRewardOverlayPresenter = {
        screen="AuditionBattleResult", otherScreen="AuditionBattleResultHif",
        label="Canvas/UIContentArea/TapText", text="TAP", limit=5,
    },
    CustomItemCustomizeAnimationOverlayPresenter = {
        screen="ScheduleEvent", label="Canvas/UIContentArea/ContentRoot/Title/Title", text="カスタマイズ完了", limit=3,
    },
    DearnessLevelUpReceiveOverlayPresenter = {
        screen="ScheduleStoryPlayer", label="Canvas/UIContentArea/WarningText",
        text="※獲得/強化した親愛度効果は次回のプロデュースから反映されます",
        button="Canvas/UIContentArea/TapButtonRoot/Button", limit=3,
    },
}
local function advance_reward_animation(layer)
    local spec = rewardAnimations[layer]
    -- Like the memory animation, TAP belongs to the shared produce dialog
    -- canvas outside the reward presenter. Its own BackgroundTap is inert.
    local touch = spec.button or "ProduceDialogOverlay/FullScreen/OverlayButton"
    local taps, nextTap = 0, 0
    local failure
    local done = ui.wait_until(function()
        local st = pilot.state()
        if st.topLayer ~= layer then return true end
        if (st.screen ~= spec.screen and (not spec.otherScreen or st.screen ~= spec.otherScreen))
            or not st.layersActive or st.loading
            or taps >= spec.limit or pilot.time.monotonic_ms() < nextTap then return end
        local ready, prompt = false, false
        for _, node in ipairs(pilot.read.layout().nodes) do
            if node.active and node.path == touch then ready = node.interactable end
            if node.active and node.path == spec.label and node.text == spec.text then
                prompt = true
            end
        end
        if not ready or not prompt then return end
        local current = pilot.state()
        if current.screen ~= st.screen or current.topLayer ~= layer or current.loading
            or not current.layersActive or current.errorSheetActive then return end
        local result = pilot.act.invoke_callback({path=touch, expectedLayer=spec.button and layer or nil})
        if ui.requested(result) then
            taps = taps + 1
            -- The first tap can finish the entrance animation without closing
            -- the receipt. Only advance the same verified presentation again.
            nextTap = pilot.time.monotonic_ms() + (spec.screen == "AuditionBattleResult" and 1500 or 3500)
        elseif not ui.path_not_ready(result) then
            failure = result.message or result.status
            return true
        end
    end, 20000, "培育奖励展示结束")
    if failure or not done then
        pilot.handoff("produce_reward_stalled", failure or ("培育奖励展示未结束 " .. layer))
    end
end

-- A completed growth task puts NEXT above the dialogue without opening a
-- screen layer. The story menu underneath stays active but cannot take input.
local growthPanel = "ScreenCanvas/ContentArea/EffectRoot/CharacterGrowthNextView(Clone)"
local function advance_growth(opening)
    local button = "ProduceDialogOverlay/FullScreen/OverlayButton"
    local eventId, submitted, failure
    local done = ui.wait_until(function()
        local st = pilot.state()
        if st.loading then return end
        if st.screen ~= "ScheduleEvent" or not ui.exists(growthPanel) then return true end
        if submitted or st.layersActive or st.topLayer ~= "(none)" or st.errorSheetActive or not st.advActive then return end
        local title, nextLabel
        for _, node in ipairs(pilot.read.layout().nodes) do
            if node.active then
                if node.path == "StoryHeader/ContentArea/TitleRoot/Info/Type" then title = node.text end
                if node.path == growthPanel .. "/BG/Context/ConditionContainer/NextLine/Title" then nextLabel = node.text end
            end
        end
        if title ~= "育成課題達成" or nextLabel ~= "NEXT" or not ui.exists(button) then return end
        local ps = pilot.read.produce_state()
        local ev = pilot.read.produce_event()
        -- Progress status already describes what follows NEXT (another growth
        -- event, a support story or a new step). Match the current step instead.
        if not ps.inProgress or not ps.stepId or ps.stepId == "" or ps.stepId ~= ev.stepId
            or not ps.idolCardId or ps.idolCardId == "" or not ps.produceId or ps.produceId == ""
            or ps.idolCardId ~= opening.idolCardId or ps.produceId ~= opening.produceId
            or not ev.active or not ev.isEventExecuted or ev.choicesReady or not ev.eventId or ev.eventId == "" then return end
        eventId = eventId or ev.eventId
        local current = pilot.state()
        if eventId ~= ev.eventId or current.screen ~= st.screen or current.loading or current.layersActive
            or current.errorSheetActive or not current.advActive or current.topLayer ~= "(none)" then return end
        local result = pilot.act.invoke_callback({path=button, expectedLayer="(none)"})
        if ui.requested(result) then
            submitted = true
        elseif not ui.path_not_ready(result) then
            failure = result.message or result.status
            return true
        end
    end, 8000, "育成课题 NEXT 提示关闭")
    if failure or not done then
        pilot.handoff("produce_growth_stalled", failure or "未确认育成课题 NEXT 提示关闭")
    end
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

-- H.I.F rounds show both the raw exam score and weighted ranking points.
-- The regular exam_result reader does not cover this presenter.
local function advance_hif_round(trace, sent)
    local root = "ScreenHeaderFooterCanvas/ContentArea/"
    local scoreRoot = root .. "AuditionResultHifScoreAnimation/"
    local go = root .. "ResultRoot/ButtonRoot/GoButton"
    local reason
    local nextClickAt = 0
    local done = ui.wait_until(function()
        local st = pilot.state()
        if st.loading then return end
        if st.screen ~= "AuditionBattleResultHif" or st.layersActive then return true end
        local ps = pilot.read.produce_state()
        if ps.produceId ~= "produce-008" or not ps.inProgress then
            reason = "本战试镜对象已改变"
            return true
        end
        if sent[ps.stepNumber] or ps.status ~= "StepAction" then return end
        local nodes = {}
        for _, node in ipairs(pilot.read.layout().nodes) do
            if node.active then nodes[node.path] = node end
        end
        local function label(path) return nodes[path] and nodes[path].text or "" end
        local function number(path) return tonumber((label(scoreRoot .. path):gsub(",", ""))) end
        local score = number("ExamScoreRoot/ExamScore/ExamScoreValue")
        local points = number("EvaluationPointsRoot/ScoreValueRoot/ScoreValue")
        local goNode = nodes[go]
        if label(scoreRoot.."Title/Title") ~= "H.I.F本戦" or not score or not points
            or not goNode or not goNode.interactable or goNode.canvasReady == false
            or label(go.."/ButtonRoot/Main/Text") ~= "次へ" then return end
        local now = pilot.time.monotonic_ms()
        if now < nextClickAt then return end
        local ok, reply = ui.click(go, "(none)")
        if ok then
            sent[ps.stepNumber] = true
            local title = label(scoreRoot.."Title/SubTitle")
            trace:exam_result({
                active = true,
                isComplete = true,
                score = score,
                rankingPoints = points,
                title = title,
                source = "hif_round",
            })
            trace:checkpoint("hif_round", {score=score, points=points, title=title})
        elseif ui.path_not_ready(reply) then
            -- Back off while ResultRoot/ButtonRoot fade-in completes to avoid blocked-click spam.
            nextClickAt = now + 1000
        else
            reason = reply.message or reply.status
            return true
        end
    end, 30000, "本战试镜结果")
    if not done or reason then pilot.handoff("hif_round_stalled", reason or "本战试镜结果未推进") end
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
    local mode = args.mode
    if mode == nil then mode = "produce" end
    if mode == "reset_session" then
        pilot.solver.exam_session_reset()
        return { ok = true }
    elseif mode == "prepare" then
        return prepare.run(config.resolve(args), false)
    elseif mode == "exam" or mode == "solve" then
        local ex = pilot.read.exam_state()
        if not ex or not ex.active then
            return { ok = false, error = "no_active_exam", message = "当前未在考试或课程中" }
        end
        if mode == "exam" then return exam_loop.run(ctx) end
        local opts = exam_loop.build_solve_opts(ex, config.resolve(args), args)
        return pilot.solver.exam_session_step(ex, opts)
    elseif mode == "discard_drinks" then
        local ps = pilot.read.produce_state()
        local ok, message = handlers.handle_drink_max(config.resolve(args, ps), ps)
        return { ok = ok, message = message }
    elseif mode ~= "produce" and mode ~= "settle" then
        error("Unknown produce mode: " .. tostring(mode))
    end

    local initial = config.resolve(args)
    local ps0 = pilot.read.produce_state(initial.recordDeckDecisions and {includeDeckContext = true} or nil)
    local cfg = config.resolve(args, ps0)
    local trace <close> = observations.new(cfg)
    trace:start(mode, cfg, args, ps0)
    if mode == "settle" then
        local st = pilot.state()
        if not settlement.is_result(st.screen) and not settlement.is_ending_story(st, ps0)
            and not settlement.is_finished_selection(st, ps0) then
            trace:finish("incomplete", "not_on_result")
            return {ok = false, completed = false, error = "not_on_result", screen = st.screen}
        end
        return settlement.finish(trace, ps0, args.resumeAnimation, cfg, advance_reward_animation)
    end

    pilot.log(string.format("[produce] starting Open-GNRPA produce loop (maxTicks=%d)", cfg.maxProduceTicks))

    local examsPlayed = 0
    local hifRounds = {}
    local intervalClosed = false
    local stepsChosen = 0
    local started = false
    local stallCount = 0
    local blockedTicks = 0
    local sameAdvSkipCount = 0
    local lastChosenStep = -1
    local lastShopStep = -99
    local lastOutingStep = -99
    local outingRetries = 0
    local outingRetryStep = -99
    local cardSelectRetries = 0
    local pendingSelector
    local lastEventKey = ""
    local training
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
    local function customize(cards, st, tick)
        if not training then
            training = {}
            trace:checkpoint("before_customize")
        end
        local handled, msg = handlers.handle_customize(cards, training, cfg)
        if handled then
            stallCount = 0
            trace:checkpoint("customize", { phase = cards.customizePhase, message = msg,
                cardNumber = cards.selectedCardNumber, cardCount = cards.selectedCustomizeCount,
                remaining = cards.remainingCustomizeCount,
                selectCustomizeIndex = cards.selectCustomizeIndex, recipe = cards.selectedCustomizeId })
        else
            record_stall(st, tick, msg)
        end
    end
    for tick = 1, cfg.maxProduceTicks do
        pilot.recover()

        local st = pilot.state()
        -- The Live scene has no regular screen presenter in the game snapshot.
        local live_scene = st.screen == "" or st.screen == "Live"
        local tap_to_start
        if st.loading then
            -- TAP TO START can appear after loading begins, and loading won't
            -- finish until the player taps. Wake on either condition.
            tap_to_start = ui.wait_until(function()
                local current = pilot.state()
                if not current.loading or current.errorSheetActive then return "changed" end
                if not current.layersActive and has_active_node("TapToStart") then return true end
            end, 12000)
            if tap_to_start ~= true then goto continue_tick end
        elseif live_scene and not st.layersActive and not st.errorSheetActive then
            tap_to_start = has_active_node("TapToStart")
        end
        if tap_to_start then
            -- LiveLoading can still own the foreground while Unity reports loading.
            local ok, reply = ui.click("FrontCanvas/Button", "(none)")
            if ok then
                stallCount = 0
                if not ui.wait_until(function() return not has_active_node("TapToStart") end, 10000) then
                    pilot.handoff("produce_live_loading", "Live 开始画面未关闭")
                end
            else
                record_stall(st, tick, reply.message)
            end
            goto continue_tick
        end
        if st.errorSheetActive then
            -- Recovery may have returned from a handoff without clearing the error.
            pilot.sleep(400)
            goto continue_tick
        end

        if settlement.is_result(st.screen) then
            local result = settlement.finish(trace, ps0, false, cfg, advance_reward_animation)
            result.stepsChosen, result.examsPlayed = stepsChosen, examsPlayed
            return result
        end

        -- Own the skip prompt before the generic story sheet handler.
        if live_scene and skip_live() then
            stallCount = 0
            goto continue_tick
        end

        -- All three presenters use the same card grid. The screen behind it
        -- (including ScheduleCustomize) is not the owner of the input.
        local layer = st.topLayer
        local ex
        if st.screen == "ScheduleEvent" and st.advActive and not st.layersActive and ui.exists(growthPanel) then
            advance_growth(ps0)
            goto continue_tick
        elseif rewardAnimations[layer] then
            advance_reward_animation(layer)
            goto continue_tick
        elseif handlers.customItemLayers[layer] then
            local ok, reason = handlers.handle_custom_item(trace, layer)
            if not ok then pilot.handoff("custom_item_stalled", reason) end
            goto continue_tick
        end
        if layer == "ProduceCardSelectorOverlayPresenter" or layer == "ProduceChangeCardSelectorOverlayPresenter"
            or layer == "ProduceUpgradeCardSelectorOverlayPresenter" then
            ex = pilot.read.exam_state()
            if not (ex and ex.active) then
                training = nil
                local sel = ex and ex.selectOverlay
                if pendingSelector and pendingSelector.layer == layer
                    and (not sel or not sel.active or pendingSelector.id == sel.selectorId) then
                    record_stall(st, tick, "waiting for submitted card selector to close")
                    goto continue_tick
                end
                local sent, reason = handlers.handle_card_selector(layer, sel, cfg, trace)
                if sent then
                    pendingSelector = { layer = layer, id = sel.selectorId }
                    stallCount, cardSelectRetries = 0, 0
                else
                    cardSelectRetries = cardSelectRetries + 1
                    if cardSelectRetries >= 3 then
                        pilot.handoff("card_select", layer .. ": " .. reason)
                        cardSelectRetries = 0
                    else
                        pilot.sleep(600)
                    end
                end
                goto continue_tick
            end
        elseif layer == "ProduceCustomizeCardSelectorOverlayPresenter" then
            local cards = pilot.read.produce_cards()
            if cards and cards.overlayOpen then
                customize(cards, st, tick)
            elseif handlers.handle_card_change(st) then
                stallCount = 0
            else
                record_stall(st, tick, "waiting for customize selector")
            end
            goto continue_tick
        elseif not st.layersActive and (not layer or layer == "" or layer == "(none)") then
            pendingSelector, cardSelectRetries = nil, 0
        end

        if st.screen == "AuditionBattleResultHif" and not st.layersActive then
            advance_hif_round(trace, hifRounds)
            goto continue_tick
        end
        if st.screen == "ScheduleInterval" and not st.layersActive then
            -- H.I.F Main pre-final interval shop (`shopKind == "interval"`).
            -- Use the unified solver-backed shop/PP-refresh handler when the bridge exposes it;
            -- fall back to clean CloseButton exit on older bridges.
            local intervalShop = pilot.read.produce_shop()
            if intervalShop and intervalShop.shopScreenOpen then
                stallCount = 0
                local psNow = handlers.read_decision_state(cfg)
                local stepNum = (psNow and psNow.stepNumber) or -1
                if stepNum == lastShopStep then
                    pilot.log("[produce] interval shop already handled for step " .. tostring(stepNum) .. " -> exiting")
                    pilot.act.produce_shop_exit()
                    pilot.sleep(800)
                    local stEx = pilot.state()
                    if stEx.layersActive and stEx.topLayer and (stEx.topLayer:find("SimpleSheet") or stEx.topLayer:find("^ScheduleShopExit") or stEx.topLayer == "ProduceShopEndWarningSheetPresenter") then
                        dialog.confirm(stEx.topLayer)
                    end
                    pilot.sleep(1000)
                else
                    lastShopStep = stepNum
                    handlers.handle_shop(intervalShop, cfg, psNow, trace)
                end
                goto continue_tick
            elseif intervalShop and intervalShop.shopKind == "interval" then
                -- Wait for ScheduleInterval ContentArea fade-in rather than falling through to legacy CloseButton exit.
                pilot.sleep(300)
                goto continue_tick
            end
            local ps = pilot.read.produce_state()
            local close = "ScreenCanvas/ContentArea/CloseButton"
            local ready, label
            for _, n in ipairs(pilot.read.layout().nodes) do
                if n.active and n.path == close then ready = n.interactable end
                if n.active and n.path == close.."/Title" then label = n.text end
            end
            if not intervalClosed and ps.produceId == "produce-008" and ps.stepType == "Interval"
                and ps.inProgress and ready and label == "終了" then
                local ok, reply = ui.click(close, "(none)")
                if ok then
                    intervalClosed = true
                    trace:checkpoint("interval_exit", {producePoint=ps.producePoint, stamina=ps.stamina})
                elseif not ui.path_not_ready(reply) then
                    pilot.handoff("interval_exit", reply.message or reply.status)
                end
            end
            local changed = ui.wait_until(function()
                local now = pilot.state()
                return now.layersActive or now.screen ~= "ScheduleInterval"
            end, 1500)
            if not changed then record_stall(st, tick, "等待中场结束") end
            goto continue_tick
        end
        if st.screen == "ScheduleInterval" and st.layersActive then
            pilot.handoff("interval_sheet", "待核对中场弹窗 " .. tostring(layer))
            goto continue_tick
        end
        -- 0. Foreground modal/sheet guard (prevents clicking SkipButton behind SimpleSheet!)
        if layer == "ProduceParameterLimitWarningSheetPresenter" then
            pilot.handoff("lesson_limit", "所选课程的属性已达上限，请取消提示并改选课程")
            goto continue_tick
        end
        if st.layersActive and layer and layer ~= "(none)" then
            if layer == "SimpleSheetPresenter" and st.screen == "ScheduleEvent" then
                if not st.sheetReady then
                    record_stall(st, tick, "等待事件提示就绪")
                    goto continue_tick
                end
                local dismissed, why = handlers.close_support_notice()
                if dismissed ~= nil then
                    if not dismissed then pilot.handoff("support_notice", why) end
                    goto continue_tick
                end
            end
            if st.screen == "ProduceSupportCardSelect" or st.screen == "ProduceMemorySelect" or st.screen == "ProduceStart" then
                pilot.handoff("produce_prepare_dialog", "请先处理开局弹窗：" .. layer)
                goto continue_tick
            end
            if layer:find("ProduceDrinkMax") then
                pilot.log("[produce] foreground DrinkMax sheet -> smart discard")
                local ok_dm, dm_msg = handlers.handle_drink_max(cfg, pilot.read.produce_state(), trace)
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
                dialog.confirm(layer)
                pilot.sleep(2000)
                pcall(function() pilot.wait.loading_done(15000) end)
                goto continue_tick
            elseif layer:find("ProduceAuditionContinueWarningSheet") then
                pilot.log("[produce] audition continue warning -> declining continue (プロデュース終了) to proceed to settlement")
                pilot.act.sheet_close({ expectedLayer = layer })
                pilot.sleep(1000)
                pcall(function() pilot.wait.loading_done(12000) end)
                goto continue_tick
            elseif layer:find("ProduceBulkRewardSelector") then
                pilot.log("[produce] foreground ProduceBulkRewardSelector -> selecting first reward & executing")
                trace:checkpoint("before_bulk_reward")
                pilot.sleep(450)
                pilot.act.click_path({ expectedLayer = layer, path = "Canvas/UIContentArea/ContentRoot/ProduceRewardGridList/Scroll/Viewport/Content/ProduceRewardGridListCell(Clone)/ProduceRewardIconButton" })
                pilot.sleep(400)
                pilot.act.click_path({ expectedLayer = layer, path = "Canvas/FrontUIContentArea/ButtonRoot/ExecuteButton" })
                pilot.sleep(700)
                pcall(function() pilot.wait.loading_done(10000) end)
                trace:checkpoint("bulk_reward", { index = 1 })
                goto continue_tick
            elseif layer:find("SimpleSheet") or layer:find("SkipConfirm")
                or layer == "ProduceDrinkConfirmSheetPresenter"
                or layer == "ProduceCustomizeConfirmSheetPresenter"
                or layer == "ProduceReferenceConfirmSheetPresenter" then
                if cfg.skipUnreadStory == false and (layer:find("SimpleSheet") or layer:find("SkipConfirm")) then
                    pilot.handoff("unread_story", "Story skip confirmation requires user input: " .. layer)
                else
                    pilot.log("[produce] confirming foreground sheet (" .. layer .. ")")
                    dialog.confirm(layer)
                    pilot.sleep(700)
                    pcall(function() pilot.wait.loading_done(10000) end)
                end
                goto continue_tick
            end
        end

        -- A resumed run may start on the exchange result with no previous selector.
        local onDifference, differenceError = handlers.handle_card_change(st)
        if onDifference then
            if differenceError then pilot.handoff("card_change_stalled", differenceError) end
            trace:checkpoint("card_change")
            stallCount, training = 0, nil
            goto continue_tick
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
        ex = ex or pilot.read.exam_state()
        if ex and ex.active then
            stallCount = 0
            local exOut = exam_loop.run({ args = cfg, trace = trace })
            examsPlayed = examsPlayed + 1
            pilot.log(string.format("[produce] exam #%d done (actions=%d)", examsPlayed, exOut.actionsTaken or 0))
            pilot.sleep(800)
            goto continue_tick
        end

        -- 1b. Pre-Audition briefing screen (中間試験 / 最終試験 "タップして次へ")
        if st.screen == "AuditionBattleStart" then
            if not trace.briefing then
                trace.briefing = true
                trace:checkpoint("audition_briefing")
            end
            stallCount = 0
            pilot.log("[produce] AuditionBattleStart -> tapping CampusButton to enter audition")
            pilot.act.invoke_callback({ path = "ScreenCanvas/ContentArea/ButtonRoot/CampusButton" })
            pilot.sleep(1500)
            pcall(function() pilot.wait.loading_done(15000) end)
            goto continue_tick
        end
        trace.briefing = nil

        -- 1d. Final Produce Evaluation & Result / Memory Generation sequence
        if st.screen == "ProduceEvaluate" then
            trace:settlement(st.screen)
            stallCount = 0
            pilot.log("[produce] ProduceEvaluate -> clicking OverlayButton")
            pilot.act.invoke_callback({ path = "ProduceDialogOverlay/FullScreen/OverlayButton" })
            pilot.sleep(1500)
            pcall(function() pilot.wait.loading_done(12000) end)
            goto continue_tick
        end

        -- 2. A reward selector can also cover an audition result. Handle it
        -- before advancing either screen; solver errors must stop the run.
        local exRes = pilot.read.exam_result()
        trace:exam_result(exRes)
        local rw = pilot.read.produce_reward()
        if rw and rw.active then
            local psRw = handlers.read_decision_state(cfg, rw)
            local okRw, rwMsg = handlers.handle_reward(rw, cfg, psRw, trace)
            if okRw then
                stallCount = 0
            else
                pilot.warn("[produce] reward not handled: " .. tostring(rwMsg or ""))
                record_stall(st, tick, rwMsg)
            end
            goto continue_tick
        end

        -- 3. Exam / Audition result screen
        if (exRes and exRes.active) or st.screen == "AuditionBattleResult" then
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

        -- 3b. Dismiss any floating RewardGetView acquisition overlay (e.g. after shop purchase)
        -- before attempting to click behind its DialogBackBlocking overlay.
        if has_active_node("RewardGetView") then
            stallCount, training = 0, nil
            blockedTicks = 0
            pilot.log("[produce] clearing RewardGetView overlay")
            pilot.act.produce_advance()
            pilot.sleep(500)
            goto continue_tick
        end

        -- 4. Only choose a ready event that has not yet been submitted.
        local ev = pilot.read.produce_event()
        if handlers.has_ready_event_choice(ev) then
            if st.layersActive or st.errorSheetActive then
                record_stall(st, tick, "选项被弹窗遮挡")
                goto continue_tick
            end
            local ps = pilot.read.produce_state(trace.enabled and {includeDeckContext = true} or nil)
            trace:observe(ps, "before_event")
            local evKey = string.format("%d:%s", tonumber(ps and ps.stepNumber) or -1, tostring(ev.eventId or ""))
            local hard = st.screen == "ScheduleStoryPlayer" and handlers.is_hard_lesson(ps, ev)
            if hard then
                -- Story choices have no eventId. Keep the submission pinned to this week.
                evKey = "lesson:" .. tostring(ps.pendingStepNumber)
                if evKey == lastEventKey then
                    record_stall(st, tick, "等待追赶课程开始")
                    goto continue_tick
                end
            end
            if evKey ~= lastEventKey or tostring(ev.eventId or "") == "" then
                stallCount = 0
                local handle = hard and handlers.handle_hard_lesson or handlers.handle_event
                local okEv, msg, chosen, planning = handle(ev, ps, cfg)
                local action = { eventId = ev.eventId, index = chosen, offer = ev, planning = planning,
                    message = msg, requested = okEv, decisionId = trace:decision_id() }
                trace:event({kind = "event_choice", state = ps, action = action, decisionId = action.decisionId})
                if okEv then trace:checkpoint("event", action) end
                if hard and not okEv then
                    pilot.handoff("hard_lesson", msg)
                elseif okEv and (hard or tostring(ev.eventId or "") ~= "") then
                    lastEventKey = evKey
                end
                goto continue_tick
            end
        end

        -- 5. Produce Shop (相談)
        local shop = pilot.read.produce_shop()
        if shop and shop.shopScreenOpen then
            stallCount = 0
            local psNow = handlers.read_decision_state(cfg)
            local stepNum = (psNow and psNow.stepNumber) or -1
            if stepNum == lastShopStep then
                pilot.log("[produce] shop already handled for step " .. tostring(stepNum) .. " -> exiting")
                pilot.act.produce_shop_exit()
                pilot.sleep(800)
                local stEx = pilot.state()
                if stEx.layersActive and stEx.topLayer and (stEx.topLayer:find("SimpleSheet") or stEx.topLayer:find("^ScheduleShopExit") or stEx.topLayer == "ProduceShopEndWarningSheetPresenter") then
                    dialog.confirm(stEx.topLayer)
                end
                pilot.sleep(1000)
            else
                lastShopStep = stepNum
                handlers.handle_shop(shop, cfg, psNow, trace)
            end
            goto continue_tick
        end

        -- 6. Produce Outing (おでかけ / 営業)
        local outing = pilot.read.produce_outing()
        if outing and outing.outingScreenOpen then
            local ps = pilot.read.produce_state(trace.enabled and {includeDeckContext = true} or nil)
            trace:observe(ps, "before_outing")
            local stepNum = (ps and ps.stepNumber) or -1
            if stepNum ~= lastOutingStep then
                if stepNum ~= outingRetryStep then
                    outingRetryStep = stepNum
                    outingRetries = 0
                end
                local okOut, outMsg, selected = handlers.handle_outing(outing, ps)
                if okOut then
                    trace:checkpoint("outing", { message = outMsg, offer = outing, selected = selected })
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
            customize(cards, st, tick)
            goto continue_tick
        elseif st.screen ~= "ScheduleCustomize" then
            training = nil
        end

        -- 8. Produce Schedule step selection
        local ps, ps_err = read_produce_state_checked(3)
        if ps_err then
            trace:finish("incomplete", ps_err)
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
            if stepsChosen == 0 and examsPlayed == 0 and not started then
                pilot.log("[produce] no active produce run -> running scenario & idol selection")
                local prep_res = prepare.run(cfg, true, trace)
                if not prep_res or not prep_res.ok then
                    local err_msg = tostring(prep_res and prep_res.message or "开局选剧本/角色失败")
                    trace:finish("incomplete", err_msg)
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
                local opening = prep_res.startedState
                if not prep_res.started then
                    pilot.handoff("produce_prepare_ready", prep_res.handoff)
                    opening = pilot.read.produce_state()
                end
                -- At launch the game may still report the previous Finished
                -- run. Pin settlement to this opening, never to the result page.
                if prep_res.started or (opening and opening.inProgress) then
                    if is_produce_state_error(opening) or not opening.inProgress
                        or type(opening.produceId) ~= "string" or opening.produceId == ""
                        or type(opening.idolCardId) ~= "string" or opening.idolCardId == "" then
                        local reason = "无法核对本局培育对象，未重复开局"
                        trace:finish("incomplete", reason)
                        return {ok=false, completed=false, stage="prepare", error=reason, message=reason}
                    end
                    started, ps0 = true, opening
                    cfg = config.resolve(args, opening)
                end
                stallCount = 0
                goto continue_tick
            end
            if st.screen == "home" or st.screen == "produce" then
                pilot.log("[produce] no active produce run in progress (completed or not started)")
                trace:finish("unconfirmed", "no_active_produce")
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
            -- Fetch deckContext on demand when Customize or Shop is offered so DP
            -- can price customization need accurately from uncustomized card count.
            local planPs = ps
            if type(planPs.deckContext) ~= "table" then
                local needDeck = false
                for _, stOpt in ipairs(opts.selectableStepTypes or {}) do
                    if stOpt == "Customize" or stOpt == "Shop" then needDeck = true; break end
                end
                if not needDeck then
                    for _, cell in ipairs(opts.cells or {}) do
                        if cell.selectable and (cell.stepType == "Customize" or cell.stepType == "Shop") then
                            needDeck = true; break
                        end
                    end
                end
                if needDeck then
                    local okFull, fullPs = pcall(pilot.read.produce_state, { includeDeckContext = true })
                    if okFull and type(fullPs) == "table" and fullPs.inProgress then
                        planPs = fullPs
                    end
                end
            end
            local chosen, reason, planning = planner.choose_step(planPs, opts, sched, cfg)
            if chosen then
                pilot.log(string.format(
                    "[produce] W%dD%d (step %d) HP=%d/%d PP=%d Vo/Da/Vi=%d/%d/%d -> %s (%s)",
                    ps.week or 0, ps.day or 0, opts.pendingStepNumber or 0,
                    ps.stamina or 0, ps.maxStamina or 0, ps.producePoint or 0,
                    ps.vocal or 0, ps.dance or 0, ps.visual or 0,
                    chosen, reason
                ))
                trace:schedule(ps, opts, chosen, reason, planning)
                pilot.act.produce_step_choose({ step = chosen, planning = planning })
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
            local ok_dm, dm_msg = handlers.handle_drink_max(cfg, pilot.read.produce_state(), trace)
            if ok_dm then
                stallCount = 0
                pilot.sleep(400)
            else
                pilot.warn("[produce] DrinkMax sheet handling failed: " .. tostring(dm_msg or ""))
                record_stall(st, tick, dm_msg)
            end
        elseif msg:find("SHEET_OPEN") and st.screen == "ScheduleEvent" then
            -- Re-read the foreground sheet before deciding which button it owns.
            record_stall(st, tick, msg)
        elseif msg:find("SHEET_OPEN") then
            stallCount = 0
            if cfg.skipUnreadStory == false and (msg:find("SimpleSheet") or msg:find("SkipConfirm")) then
                pilot.handoff("unread_story", "Story skip confirmation requires user input: " .. msg)
            else
                local pending = pilot.state().topLayer
                if pending and (pending:find("SimpleSheet") or pending:find("SkipConfirm")) then
                    dialog.confirm(pending)
                end
                pilot.sleep(600)
            end
        elseif msg:find("^card change:") then
            -- May appear after the foreground check. Don't mistake a callback
            -- (including one on an inactive prefab) for progress.
            record_stall(st, tick, msg)
        elseif st.screen == "ScheduleEvent" and ev and ev.isEventExecuted
            and msg:find("story skip: blocked: CanvasGroup(VerticalAdvMenu)", 1, true) then
            -- A hidden skip menu after a completed event isn't a loading screen.
            -- Use the normal stall limit and keep the rejection for handoff.
            sameAdvSkipCount, blockedTicks = 0, 0
            record_stall(st, tick, msg)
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

    trace:finish("incomplete", "maxProduceTicks")
    return {
        ok = true,
        completed = false,
        stepsChosen = stepsChosen,
        examsPlayed = examsPlayed,
        note = "reached maxProduceTicks",
    }
end

return M
