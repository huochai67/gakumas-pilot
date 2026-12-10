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

M.ui = {
    title = "培育 & 考试",
    subtitle = "Open-GNRPA 实时求解",
    icon = "sparkles",
    placement = "sidebar",
    order = 10,
    pollMs = 2200,
    liveReaders = { "produce_state", "exam_state" },

    render = function(ctx)
        local cfg = ctx.config or {}
        local live = ctx.live or {}
        local ps = type(live.produce_state) == "table" and live.produce_state or nil
        local ex = type(live.exam_state) == "table" and live.exam_state or nil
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
        local stat_cap = math.max(1000, vo, da, vi)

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
                        max = stat_cap,
                        tone = "rose",
                        badge = (ps and tonumber(ps.vocalGrowthRatePermil) and tonumber(ps.vocalGrowthRatePermil) > 0)
                            and string.format("+%.1f%%", tonumber(ps.vocalGrowthRatePermil) / 10)
                            or nil,
                    },
                    {
                        type = "progress",
                        label = "Dance",
                        value = da,
                        max = stat_cap,
                        tone = "sky",
                        badge = (ps and tonumber(ps.danceGrowthRatePermil) and tonumber(ps.danceGrowthRatePermil) > 0)
                            and string.format("+%.1f%%", tonumber(ps.danceGrowthRatePermil) / 10)
                            or nil,
                    },
                    {
                        type = "progress",
                        label = "Visual",
                        value = vi,
                        max = stat_cap,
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

        return {
            type = "column",
            children = {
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
                                    max = 1500,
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
            },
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
            pilot.config.save(M.configNamespace, cfg)
            return { message = "培育剧本已设为 " .. cfg.scenario, tone = "success" }
        end

        if action == "set_budget" then
            local b = math.max(50, math.min(5000, tonumber(payload.value) or 350))
            cfg.solverBudgetMs = b
            pilot.config.save(M.configNamespace, cfg)
            return { message = string.format("求解预算已更新为 %dms", b), tone = "info" }
        end

        if action == "reset_session" then
            pilot.solver.exam_session_reset()
            return { message = "已重置考试求解会话缓存", tone = "info" }
        end

        if action == "solve_preview" then
            local res = pilot.solver.solve_live_exam({
                mode = cfg.solverMode or "open-gnrpa",
                budgetMs = tonumber(cfg.solverBudgetMs) or 350,
            })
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
            return {
                message = res and res.completed and "本局培育已完成！" or "培育流程已结束",
                tone = "success",
                result = res,
            }
        end

        return { message = "未知操作: " .. tostring(action), tone = "error" }
    end,
}

return M
