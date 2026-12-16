-- Final screens own their inputs. Never submit a second save to probe a timeout.
local pilot = require("pilot")
local ui = require("lib.ui")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local M = {}

local photoLayer = "MemoryCreateConfirmSheetPresenter"
local rankingLayer = "ProducerRankingProduceUpdatedScoreOverlayPresenter"
local rankingOk = "Canvas/FrontUIContentArea/ButtonRoot/ExecuteButton"
local sheet = "Canvas/UIContentArea/SheetMoveRoot/SheetRoot/"
local photo = "ScreenCanvas/MemorySelect/MemorySelectContentArea/"
local closeDetail = "ScreenCanvas/MemoryDetail/MemoryDetailView/FixedHeaderLayout/Canvas/UIContentArea/MemoryDetailCloseButton"
local complete = "ScreenHeaderFooterCanvas/ContentArea/InfoUIRoot/BottomRoot/Button/ProduceCompleteButton"
local create = "ScreenCanvas/MemoryCreate/MemoryCreateRoot/MemoryGenBeforeStartAnimation/Root/Button"
local animation = "ScreenCanvas/MemoryCreate/MemoryCreateRoot/MemoryGenEndAnimation(Clone)/Root/Text_memory/Text_memory"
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

function M.finish(trace, initial, resumeAnimation)
    local sent, last, failure = {}, initial and initial.inProgress and initial or nil, nil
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
        if (ps.status == "Result" or ps.status == "Finished") and ps.evaluation and ps.evaluation.rank
            and (ps.evaluation.source or ""):find("ResultMemory", 1, true) and not sent.observed then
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
    local function advance(st, name, path)
        if sent[name] then return end
        local current = pilot.state()
        if current.screen ~= st.screen or current.loading or current.layersActive or current.errorSheetActive then return end
        local ok, result = ui.click(path)
        if ok then record(name, result)
        elseif not ui.path_not_ready(result) then return fail(result.message or result.status) end
    end
    local seen = {}
    local done = ui.wait_until(function()
        local st = pilot.state()
        if st.loading then return end
        if st.errorSheetActive then return fail("结算时出现错误弹窗，未重新提交") end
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
        if st.screen == "produce" and not st.layersActive and (seen.ProduceResultLast or seen.ProduceResult) then
            local ps = pilot.read.produce_state()
            if ps and ps.inProgress == false and ps.status == "Finished" and not sent.home then
                sent.home = true
                nav.goto_screen("home")
            end
            return
        end
        if st.screen ~= "ProduceResult" and st.screen ~= "ProduceResultLast" then return end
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
            if st.screen == "ProduceResultLast" and st.topLayer == rankingLayer then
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
            if ready(nodes, create) and not sent.create then return advance(st, "create", create) end
            -- Multiple TAP pages share one animation prefab. A tap only advances
            -- presentation. The model and final screen determine completion.
            if sent.create and ready(nodes, overlay) and nodes[animation] and
                nodes[animation].text == "メモリー生成完了" and pilot.time.monotonic_ms() >= nextTap then
                if taps >= 24 then return fail("回忆生成动画未结束") end
                if current.produceId == last.produceId and current.idolCardId == last.idolCardId then
                    taps = taps + 1
                    nextTap = pilot.time.monotonic_ms() + 1200
                    return advance(st, "animation_" .. taps, overlay)
                end
            end
            return
        end
        if current.status == "Finished" and current.inProgress == false then
            local label = nodes[reward .. "/ButtonRoot/Main/Text"]
            if ready(nodes, reward) and label and label.text == "次へ" and not sent.reward then
                return advance(st, "reward", reward)
            end
            if ready(nodes, achievement) then return advance(st, "achievement", achievement) end
        end
    end, 75000, "保存回忆并返回主页")
    if done ~= "home" then
        local st = pilot.state()
        local why = failure or ("等待结算超时 " .. tostring(st.screen) .. " / " .. tostring(st.topLayer))
        trace:finish("incomplete",why)
        return {ok=false,completed=false,stage="settlement",error=why,message=why,screen=st.screen}
    end
    trace:finish("completed","home")
    return {ok=true,completed=true,screen="home",memoryObserved=sent.observed == true,
        produceScore=last and last.produceScore,
        vocal=last and last.vocal,dance=last and last.dance,visual=last and last.visual}
end

return M
