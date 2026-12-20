-- Final screens own their inputs. Never submit a second save to probe a timeout.
local pilot = require("pilot")
local ui = require("lib.ui")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local M = {}

local photoLayer = "MemoryCreateConfirmSheetPresenter"
local slotLayer = "ProduceResultChallengeSlotUnlockOverlayPresenter"
local slotClose = "Canvas/FrontUIContentArea/ButtonRoot/CircleCloseButton"
local rankingLayer = "ProducerRankingProduceUpdatedScoreOverlayPresenter"
local rankingOk = "Canvas/FrontUIContentArea/ButtonRoot/ExecuteButton"
local sheet = "Canvas/UIContentArea/SheetMoveRoot/SheetRoot/"
local photo = "ScreenCanvas/MemorySelect/MemorySelectContentArea/"
local closeDetail = "ScreenCanvas/MemoryDetail/MemoryDetailView/FixedHeaderLayout/Canvas/UIContentArea/MemoryDetailCloseButton"
local complete = "ScreenHeaderFooterCanvas/ContentArea/InfoUIRoot/BottomRoot/Button/ProduceCompleteButton"
local hifComplete = "ScreenHeaderFooterCanvas/ContentArea/PaperArea/BottomRoot/Button/ProduceCompleteButton"
local hifMainComplete = "ScreenHeaderFooterCanvas/ContentArea/BottomRoot/Button/ProduceCompleteButton"
local hifTag = "ScreenHeaderFooterCanvas/ContentArea/Base/InfoUIRoot/Root/NameHeader/CharacterNameBg/CharacterNameTag/Title"
local hifFromResult = "ScreenCanvas/ContentArea/HeaderContent/ProducePrepareProgressTitle/HifFinalRoundFromResultTitle/Background/Confirm/TItle"
local hifHome = "Canvas/ContentArea/FooterRoot/FooterTransitionRoot/HorizontalLayout/HomeButtonRoot/HomeButton"
local create = "ScreenCanvas/MemoryCreate/MemoryCreateRoot/MemoryGenBeforeStartAnimation/Root/Button"
local animation = "ScreenCanvas/MemoryCreate/MemoryCreateRoot/MemoryGenEndAnimation(Clone)/Root/Text_memory/Text_memory"
local hifAnimation = "ScreenCanvas/MemoryCreate/MemoryCreateRoot/MemoryGenEndAnimationMidtermExam(Clone)/Root/"
local selection = "ScreenCanvas/SelectionMemoryCreate/MemoryCreateRoot/"
local selectionStart = selection .. "SelectionMemoryGenBeforeStartAnimation(Clone)/Root/"
local selectionEnd = selection .. "SelectMemoryGenStartAnimation(Clone)/Root/ResultAnimationRoot/"
local selectionDetail = "ScreenCanvas/SelectionMemoryDetail/SelectionMemoryDetailView/ScreenHeaderFooterCanvas/ContentArea/SelectionMemoryDetailCloseButton"
local overlay = "ProduceDialogOverlay/FullScreen/OverlayButton"
local reward = "ScreenCanvas/ContentArea/RewardContent/Button/RewardGoNextButton"
local achievement = "ScreenCanvas/ContentArea/RewardContent/Button/AchievementGoNextButton"

local function controls()
    local map = {}
    for _, node in ipairs(pilot.read.layout().nodes or {}) do
        if node.active and node.path then
            if map[node.path] ~= nil then map[node.path] = false else map[node.path] = node end
        end
    end
    return map
end

local function ready(nodes, path)
    local button = nodes[path]
    return button and button.clickable and button.interactable
end

local function is_photo_dialog(nodes)
    local function text(path) return nodes[path] and nodes[path].text end
    return text(sheet .. "ContentRoot/Description") == "選択したフォトをメモリーとして保存しますか？"
        and text(sheet .. "ContentRoot/Warning") == "※保存していないフォトは削除されます"
        and text(sheet .. "Buttons/ExecuteButton/ButtonRoot/Main/Text") == "決定"
        and text(photo .. "txt_pagetitle") == "メモリーにするフォトを選んでください"
        and ready(nodes, sheet .. "Buttons/ExecuteButton")
end

function M.is_result(screen)
    return screen == "ProduceResult" or screen == "ProduceResultLast"
        or screen == "ProduceResultLastHif" or screen == "ProduceResultLastHifQualify"
end

function M.is_ending_story(st, ps)
    return st.screen == "ScheduleStoryPlayer" and ps and ps.produceId == "produce-007"
        and ps.status == "EndingCharacterDearnessStory" and ps.inProgress == true
end

function M.is_finished_selection(st, ps)
    return st.screen == "ProduceStart" and ps and ps.produceId == "produce-007"
        and ps.status == "Finished" and ps.inProgress == false
end

function M.finish(trace, initial, resumeAnimation, cfg, advance_reward_animation)
    local sent, last, failure = {}, initial, nil
    sent.create = resumeAnimation == true
    local taps, nextTap = 0, 0
    local function fail(reason)
        failure = reason
        return "failed"
    end
    local function same_run(ps)
        return not last or not last.produceId or last.produceId == "" or
            (ps.produceId == last.produceId and ps.idolCardId == last.idolCardId)
    end
    local function observe(st)
        local ps = pilot.read.produce_state({includeEvaluation=true,includeDeckContext=trace.enabled})
        if not ps or (ps.error and ps.error ~= "" and ps.error ~= "no produce in progress") then
            return nil
        end
        if ps.error ~= "no produce in progress" and not same_run(ps) then return nil end
        if ps.produceId and ps.produceId ~= "" then last = ps end
        -- A failed audition can go straight to Finished with JSON nulls
        -- (truthy userdata in Lua) for the memory grade and its source.
        local ev = ps.evaluation
        if (ps.status == "Result" or ps.status == "Finished" or ps.status == "EndingCharacterDearnessStory")
            and not sent.observed
            and type(ev) == "table" and type(ev.rank) == "string" and ev.rank ~= ""
            and type(ev.source) == "string" and ev.source:find(
                ps.produceId == "produce-007" and "ResultSelectionMemory" or "ResultMemory", 1, true) then
            sent.observed = true
            trace:event({kind="memory_observed", state=ps})
        end
        trace:settlement(st.screen, ps)
        return ps
    end
    local function record(name, result)
        sent[name] = true
        trace:event({kind="settlement_action",action=name,reply=result})
        pilot.log("[produce.result] " .. name .. " " .. tostring(result and result.message))
    end
    local pendingButton
    local function advance(st, name, path)
        if sent[name] then return end
        local current = pilot.state()
        if current.screen ~= st.screen or current.loading or current.layersActive or current.errorSheetActive then return end
        local now = pilot.time.monotonic_ms()
        if pendingButton and pendingButton.path == path and now < pendingButton.nextCheck then return end
        local ok, result = ui.click(path, "(none)")
        if ok then
            pendingButton = nil
            record(name, result)
        elseif not ui.path_not_ready(result) and not (path == hifComplete and result.status == "blocked"
            and (result.message or ""):find("^blocked: qualification button not hit:")) then
            return fail(result.message or result.status)
        else
            -- A visible result button can still be gated by its parent CanvasGroup.
            -- Keep the actual rejection if the transition never finishes.
            if not pendingButton or pendingButton.path ~= path then
                pendingButton = {path=path, since=now, reason=result.message or result.status}
            end
            pendingButton.nextCheck = now + 750
            if path == hifComplete and now - pendingButton.since >= 10000 then
                return fail(path .. " " .. pendingButton.reason)
            end
        end
    end
    local seen = {}
    local done = ui.wait_until(function()
        local st = pilot.state()
        if st.loading then return end
        if st.errorSheetActive then return fail("结算时出现错误弹窗，未重新提交") end
        -- A successful qualifier leads directly to a paid final-round start
        -- page. Only the result-specific header identifies this transition.
        if st.screen == "ProduceStart" then
            if sent.hif_home then return end
            if st.layersActive then return fail("本战准备页存在未识别弹窗") end
            local ps = pilot.read.produce_state()
            if not M.is_finished_selection(st, ps) or not same_run(ps) then
                return fail("未确认选拔试验结束，不操作开局页")
            end
            local nodes = controls()
            local header = nodes[hifFromResult]
            if not header or header.text ~= "開始確認" or not ready(nodes, hifHome) then return end
            if not sent.observed and (not observe(st) or not sent.observed) then
                return fail("无法核对选拔回忆")
            end
            return advance(st, "hif_home", hifHome)
        end
        -- A restart can restore the closing story instead of the qualification
        -- paper. Keep this path inside settlement so it can never open a run.
        if st.screen == "ScheduleStoryPlayer" then
            local ps = pilot.read.produce_state()
            if not ps or not same_run(ps) then return fail("培育对象已变化") end
            if st.topLayer == "DearnessLevelUpReceiveOverlayPresenter" and ps.produceId == "produce-007" then
                advance_reward_animation(st.topLayer)
                return
            end
            if not M.is_ending_story(st, ps) then return end
            if not sent.observed then
                if not observe(st) or not sent.observed then return fail("无法核对选拔回忆") end
            end
            if cfg.skipUnreadStory == false then return fail("等待手动阅读结尾剧情") end
            if st.layersActive then
                if st.topLayer ~= "SimpleSheetPresenter" or not sent.skip_ending then
                    return fail("未识别的结尾剧情弹窗 " .. tostring(st.topLayer))
                end
                if sent.confirm_ending or not st.sheetReady then return end
                local nodes = controls()
                local title = nodes[sheet .. "Title"]
                local description = nodes[sheet .. "ContentRoot/Description"]
                if not title or title.text ~= "スキップ確認" or not description
                    or description.text ~= "未読のコミュです\nスキップしますか？" then
                    return fail("结尾剧情跳过确认内容不匹配")
                end
                local ok, reply = dialog.confirm(st.topLayer)
                if not ok then return fail(reply and reply.message or "剧情确认窗已变化") end
                record("confirm_ending", reply)
            elseif st.advActive and not sent.skip_ending then
                local path = "Canvas/Root/VerticalAdvMenu/SkipButton"
                local nodes = controls()
                local label = nodes[path .. "/ButtonRoot/CampusText"]
                if ready(nodes, path) and label and label.text == "SKIP" then
                    return advance(st, "skip_ending", path)
                end
            end
            return
        end
        if st.screen == "home" and not st.layersActive then
            local ps = pilot.read.produce_state()
            if ps and ps.inProgress == false and ((ps.status == "Finished" and same_run(ps))
                or ps.error == "no produce in progress") then
                if sent.save_photo and not sent.observed then
                    return fail("已返回主页，但未确认回忆生成结果，不会重复保存")
                end
                trace:event({kind="home_observed",screen=st.screen,status=ps.status,inProgress=ps.inProgress})
                return "home"
            end
            return
        end
        if st.screen == "produce" and not st.layersActive and next(seen) then
            local ps = pilot.read.produce_state()
            if ps and ps.inProgress == false and ps.status == "Finished" and not sent.home then
                sent.home = true
                nav.goto_screen("home")
            end
            return
        end
        if not M.is_result(st.screen) then return end
        -- A single presenter spans End -> Result -> Finished. Child objects
        -- remain active behind the foreground panel through all three stages.
        local current = pilot.read.produce_state()
        if not current then return end
        if current.error ~= "no produce in progress" and not same_run(current) then return fail("培育对象已变化") end
        if not seen[st.screen] or not last or current.status ~= last.status then
            current = observe(st)
            if not current then return fail("无法核对培育结算状态") end
            seen[st.screen] = true
        end
        if st.layersActive then
            if st.screen == "ProduceResult" and st.topLayer == slotLayer then
                -- A single result can unlock several slots under the same presenter.
                local nodes = controls()
                local title = nodes["Canvas/UIContentArea/ContentRoot/Title"]
                local slot = nodes["Canvas/UIContentArea/ContentRoot/info/SlotName"]
                local index = slot and (slot.text or ""):match("^チャレンジPアイテム([1-9]%d*)枠目$")
                if current.status ~= "Finished" or current.inProgress ~= false or not sent.observed
                    or not ready(nodes, slotClose) or not title or title.text ~= "チャレンジPアイテム枠解放"
                    or not index or sent["slot_unlocked_" .. index] then return end
                local ok, result = ui.click(slotClose, slotLayer)
                if ok then record("slot_unlocked_" .. index, result)
                elseif not ui.path_not_ready(result) then return fail(result.message or result.status) end
                return
            end
            if (st.screen == "ProduceResultLast" or st.screen == "ProduceResultLastHif") and st.topLayer == rankingLayer then
                if sent.ranking then return end
                local nodes = controls()
                local score = nodes["Canvas/UIContentArea/ContentRoot/ScoreRoot/TotalScoreRoot/ScoreLabel"]
                local label = nodes[rankingOk .. "/ButtonRoot/Main/Text"]
                if current.status ~= "Finished" or current.inProgress ~= false or not ready(nodes, rankingOk)
                    or not label or label.text ~= "OK" or not score or score.text ~= "合計プロデューサーランキングPt" then
                    return
                end
                local ok, result = ui.click(rankingOk, rankingLayer)
                if ok then record("ranking", result)
                elseif not ui.path_not_ready(result) then return fail(result.message or result.status) end
                return
            end
            if st.screen ~= "ProduceResult" or st.topLayer ~= photoLayer then
                return fail("未识别的结算弹窗 " .. tostring(st.topLayer))
            end
            if sent.save_photo or not st.sheetReady then return end
            local ps = observe(st)
            if not ps or ps.status ~= "End" or not ps.inProgress or not ps.idolCardId or ps.idolCardId == ""
                or not ps.produceId or ps.produceId == "" then return fail("回忆与本局培育不匹配") end
            if not is_photo_dialog(controls()) then return fail("回忆照片确认内容不匹配") end
            local ok, result = dialog.confirm(photoLayer)
            if not ok then return fail(result and result.message or "保存弹窗已变化") end
            record("save_photo", result)
            return
        end
        local nodes = controls()
        if st.screen == "ProduceResultLastHifQualify" then
            local label = nodes[hifComplete .. "/ButtonRoot/Main/Text"]
            if current.produceId == "produce-007" and sent.observed and ready(nodes, hifComplete)
                and label and label.text == "完了する" and nodes[hifTag] and nodes[hifTag].text == "選抜試験突破者" then
                return advance(st, "complete", hifComplete)
            end
            return
        end
        if current.produceId == "produce-007" and ready(nodes, selectionDetail) then
            local label = nodes[selectionDetail .. "/ButtonRoot/Main/Text"]
            if not label or label.text ~= "次へ" then return end
            return advance(st, st.screen == "ProduceResultLast" and "last_detail" or "detail", selectionDetail)
        end
        if st.screen == "ProduceResultLastHif" then
            local label = nodes[hifMainComplete .. "/ButtonRoot/Main/Text"]
            if ready(nodes, hifMainComplete) and label and label.text == "完了する"
                and current.status == "Finished" and current.inProgress == false then
                return advance(st, "complete", hifMainComplete)
            end
            return
        end
        if st.screen == "ProduceResultLast" then
            if ready(nodes, closeDetail) then return advance(st, "last_detail", closeDetail) end
            if ready(nodes, complete) and current.status == "Finished" and current.inProgress == false then
                return advance(st, "complete", complete)
            end
            return
        end
        if current.status == "End" then
            if sent.save_photo or sent.select_photo then return end
            local title = nodes[photo .. "txt_pagetitle"]
            if current.inProgress and title and title.text == "メモリーにするフォトを選んでください"
                and ready(nodes, photo .. "SelectButton") then
                return advance(st, "select_photo", photo .. "SelectButton")
            end
            return
        end
        if ready(nodes, closeDetail) then return advance(st, "detail", closeDetail) end
        if last and current.status == "Result" then
            local isSelection = current.produceId == "produce-007"
            local start = isSelection and selectionStart .. "Button" or create
            if ready(nodes, start) and not sent.create then
                if isSelection then
                    local title = nodes[selectionStart .. "Text_memory"]
                    local label = nodes[start .. "/Button_Outline/Button_Idol_color/Name"]
                    if not title or title.text ~= "SELECTION MEMORY" or not label or label.text ~= "生成" then return end
                end
                return advance(st, "create", start)
            end
            -- Multiple TAP pages share one animation prefab. A tap only advances
            -- presentation. The model and final screen determine completion.
            local ending = nodes[isSelection and selectionEnd .. "Text_memory/Text_memory" or animation]
            if current.produceId == "produce-008" and sent.observed and not ending then
                local prompt = nodes[hifAnimation .. "Text_TAP"]
                if prompt and prompt.text == "TAP" then ending = nodes[hifAnimation .. "Text_memory/Text_memory"] end
            end
            local expected = isSelection and "選抜試験メモリー\n生成完了" or "メモリー生成完了"
            if sent.create and ready(nodes, overlay) and ending and ending.text == expected
                and pilot.time.monotonic_ms() >= nextTap then
                if taps >= 24 then return fail("回忆生成动画未结束") end
                if current.produceId == last.produceId and current.idolCardId == last.idolCardId then
                    taps = taps + 1
                    nextTap = pilot.time.monotonic_ms() + 1200
                    return advance(st, "animation_" .. taps, overlay)
                end
            end
            return
        end
        -- H.I.F can show rewards before its closing dearness story finishes.
        local endingStory = current.produceId == "produce-007" and sent.observed
            and current.status == "EndingCharacterDearnessStory"
        if endingStory or (current.status == "Finished" and current.inProgress == false) then
            local label = nodes[reward .. "/ButtonRoot/Main/Text"]
            if ready(nodes, reward) and label and label.text == "次へ" and not sent.reward then
                return advance(st, "reward", reward)
            end
            if ready(nodes, achievement) then return advance(st, "achievement", achievement) end
        end
    end, 75000, "保存回忆并返回主页")
    if done ~= "home" then
        local st = pilot.state()
        local why = failure or (pendingButton and pendingButton.path .. " " .. pendingButton.reason)
            or ("等待结算超时 " .. tostring(st.screen) .. " / " .. tostring(st.topLayer))
        trace:finish("incomplete",why)
        return {ok=false,completed=false,stage="settlement",error=why,message=why,screen=st.screen}
    end
    trace:finish("completed","home")
    return {ok=true,completed=true,screen="home",memoryObserved=sent.observed == true,
        produceScore=last and last.produceScore,
        vocal=last and last.vocal,dance=last and last.dance,visual=last and last.visual}
end

return M
