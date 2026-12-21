-- New-produce setup flow: enter ProduceTop -> select scenario/difficulty -> select character/P-Idol card.
-- Keeps each screen transition verified via live `produce_prepare_state()` snapshots.

local pilot = require("pilot")

local M = {}

local function now_ms()
    local ts = pilot and pilot.time and pilot.time.now_local and (pilot.time.now_local() or {}).timestampMs
    if type(ts) == "number" then
        return ts
    end
    if os and os.time then
        return os.time() * 1000
    end
    if os and os.clock then
        return math.floor(os.clock() * 1000)
    end
    return 0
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

local function wait_for_prepare(predicate, timeout_ms)
    local limit = timeout_ms or 12000
    local start_ms = now_ms()
    local last_prep = nil
    while (now_ms() - start_ms) < limit do
        local st = pilot.state()
        if st.loading then
            local rem = math.max(0, math.floor(limit - (now_ms() - start_ms)))
            if rem > 0 then
                pcall(pilot.wait.loading_done, math.min(10000, rem))
            end
        end
        last_prep = pilot.read.produce_prepare_state()
        if last_prep and predicate(last_prep, st) then
            return true, last_prep
        end
        local rem = math.max(0, math.floor(limit - (now_ms() - start_ms)))
        if rem <= 0 then
            break
        end
        pilot.sleep(math.min(350, rem))
    end
    return false, last_prep
end

local function trim_lower(v)
    return string.lower(tostring(v or ""):match("^%s*(.-)%s*$"))
end

local function scenario_matches_prepare(cfg, prep)
    if not prep or not prep.idolSelectOpen then
        return false
    end
    local want_pid = trim_lower(cfg.produceId)
    local want_gid = trim_lower(cfg.produceGroupId)
    if want_pid ~= "" then
        return trim_lower(prep.selectedProduceId) == want_pid
    end
    if want_gid ~= "" then
        return trim_lower(prep.selectedProduceGroupId) == want_gid
    end
    return true
end

local skinLayer = "IdolCardSkinNewConfirmSheetPresenter"

-- Keep the chosen version and song when the game offers an alternate skin.
local function keep_idol_version(expected)
    local root = "Canvas/UIContentArea/SheetMoveRoot/SheetRoot/"
    local nodes = {}
    for _, n in ipairs(pilot.read.layout().nodes) do
        if n.active and n.path:sub(1, #root) == root then
            local key = n.path:sub(#root+1)
            if nodes[key] then return false, "切换偶像弹窗重叠" end
            nodes[key] = n
        end
    end
    local function text(key) return nodes[key] and nodes[key].text end
    local cancel = nodes["Buttons/CancelButton"]
    if text("Title") ~= "プロデュースアイドル変更"
        or text("Buttons/CancelButton/ButtonRoot/Main/Text") ~= "切り替えない"
        or not cancel or not cancel.clickable or not cancel.interactable then
        return false, "无法确认保留当前偶像版本"
    end
    local p = pilot.read.produce_prepare_state()
    local s = pilot.state()
    if not p.idolSelectOpen or p.selectedIdolCardId ~= expected.selectedIdolCardId
        or p.selectedProduceId ~= expected.selectedProduceId or s.screen ~= "ProduceIdolSelect"
        or s.topLayer ~= skinLayer or not s.layersActive or not s.sheetReady or s.loading or s.errorSheetActive then
        return false, "剧本、偶像或前台弹窗已变化"
    end
    local reply = pilot.act.sheet_close({expectedLayer=skinLayer})
    return require("lib.ui").requested(reply), reply.message or reply.status
end

local function select_idol(cfg, want_card, want_char, confirm)
    -- Resolve auto-best only once. Confirmation is pinned to that exact instance's card ID.
    local selected, msg
    for attempt = 1, 5 do
        selected = pilot.act.produce_select_idol({
            idolCardId = want_card, characterId = want_char, confirm = false,
        })
        msg = tostring(selected and selected.message or "")
        pilot.log("[prepare] select -> " .. msg)
        if not msg:find("^IDOL_SELECT_NOT_READY:") then break end
        if attempt < 5 then pilot.sleep(250) end
    end
    if not msg:find("^idol selection requested:") and not msg:find("^idol selected:") then
        return false, msg
    end
    local expected = trim_lower(selected.idolCardId)
    if expected == "" or (trim_lower(want_card) ~= "" and trim_lower(want_card) ~= expected) then
        return false, "IDOL_TARGET_UNRESOLVED: " .. msg
    end

    -- Never send a second selection to work around a delayed reactive update.
    -- The bridge rechecks the ID on the game thread immediately before clicking.
    pilot.sleep(200)
    local success = false
    local finished, prep = wait_for_prepare(function(p, st)
        if st.loading or not p.idolSelectOpen then return false end
        if not scenario_matches_prepare(cfg, p) then
            msg = "IDOL_SCENARIO_CHANGED: " .. tostring(p.selectedProduceId)
            return true
        end
        if trim_lower(p.selectedIdolCardId) ~= expected then
            msg = string.format("IDOL_SELECT_NOT_APPLIED: current='%s', expected='%s'",
                tostring(p.selectedIdolCardId or ""), expected)
            return false
        end
        if p.selectedIdolDisabled then
            msg = "IDOL_DISABLED: " .. tostring(p.selectedIdolDisableReason or expected)
            return true
        end
        if not confirm then
            success = true
            return true
        end
        local res = pilot.act.produce_select_idol({
            idolCardId = expected, confirm = true, confirmOnly = true,
        })
        msg = tostring(res and res.message or "")
        pilot.log("[prepare] confirm -> " .. msg)
        if msg:find("^IDOL_CONFIRM_NOT_READY:") or msg:find("^IDOL_ENTER_DISABLED:") then
            return false
        end
        success = msg:find("^idol selected & confirmed:") ~= nil
        return true
    end, 5000)
    if not finished then
        -- Ownership does not imply the card is in this event's restricted list.
        -- Only annotate a failed readback. Never change modes or confirm a substitute.
        if prep and prep.idolSelectOpen and msg:find("^IDOL_SELECT_NOT_APPLIED:") then
            local labels = pilot.read.find({ pattern = "EventTargetOnlyLabel" })
            for _, label in ipairs(labels and labels.matches or {}) do
                if label.active and label.path == "ScreenCanvas/ContentArea/CardListContent/EventTargetOnlyLabel" then
                    return false, "IDOL_EVENT_FILTER: 当前仅显示活动对象。请检查目标卡是否符合条件，或返回培育首页关闭活动模式。"
                        .. " (" .. msg .. ")"
                end
            end
        end
        return false, "IDOL_READY_TIMEOUT: " .. msg
    end
    return success, msg, prep
end

--- Navigate to ProduceTop, select configured scenario/difficulty, then select configured character/P-Idol card.
--- @param cfg table resolved produce config (produceGroupId, produceId, targetCharacterId, targetIdolCardId)
--- @param opts table|nil { confirmIdol = true }
function M.select_scenario_and_idol(cfg, opts)
    opts = opts or {}
    local confirm_idol = opts.confirmIdol ~= false

    local ps, ps_err = read_produce_state_checked(3)
    if ps_err then
        return {
            ok = false,
            stage = "check_produce_state",
            error = "produce_state_read_failed",
            message = "produce_state read failed: " .. ps_err,
        }
    end
    if ps and ps.inProgress then
        return {
            ok = false,
            error = "produce_in_progress",
            message = "当前已有进行中的培育，请先继续或完成当前培育",
        }
    end

    local prep0 = pilot.read.produce_prepare_state() or {}
    if prep0.supportSelectOpen or prep0.memorySelectOpen or prep0.startConfirmOpen then
        local stage = prep0.startConfirmOpen and "start_confirm"
            or (prep0.memorySelectOpen and "memory_select" or "support_select")
        pilot.log("[prepare] already on formation stage=" .. stage .. " -> skipping ProduceTop/idol selection")
        return {
            ok = true,
            alreadyAtFormation = true,
            stage = stage,
            message = "已在编成画面（" .. stage .. "），跳过剧本与角色选择",
        }
    end
    local need_scenario = true
    local current_prep = prep0
    if prep0.idolSelectOpen and scenario_matches_prepare(cfg, prep0) then
        pilot.log(string.format(
            "[prepare] already on ProduceIdolSelect for %s (%s)",
            tostring(prep0.selectedProduceName or ""), tostring(prep0.selectedProduceId or "")
        ))
        need_scenario = false
    end

    -- Step 1: Enter ProduceTop and pick scenario + difficulty
    if need_scenario then
        if not prep0.topOpen then
            pilot.log("[prepare] entering ProduceTop...")
            local enter_res = pilot.act.produce_enter()
            pilot.log("[prepare] produce_enter -> " .. tostring(enter_res and enter_res.message or ""))
            pilot.sleep(700)
            local ok_top, prep_top = wait_for_prepare(function(p) return p.topOpen == true end, 15000)
            if not ok_top then
                return {
                    ok = false,
                    stage = "enter_produce_top",
                    error = "enter_produce_top_timeout",
                    message = "未能进入培育首页 (ProduceTop)，当前画面=" .. tostring(prep_top and prep_top.screenState or "?"),
                }
            end
            pilot.sleep(450)
        end

        pilot.log(string.format(
            "[prepare] selecting scenario (group=%s, produceId=%s)",
            tostring(cfg.produceGroupId or ""), tostring(cfg.produceId or "")
        ))
        local scen_res = pilot.act.produce_select_scenario({
            produceId = tostring(cfg.produceId or ""),
            produceGroupId = tostring(cfg.produceGroupId or ""),
        })
        local scen_msg = tostring(scen_res and scen_res.message or "")
        pilot.log("[prepare] produce_select_scenario -> " .. scen_msg)
        if not scen_msg:find("^scenario selected:") then
            return {
                ok = false,
                stage = "select_scenario",
                error = scen_msg,
                message = "选择剧本失败: " .. scen_msg,
            }
        end

        pilot.sleep(600)
        local ok_idol, prep_idol = wait_for_prepare(function(p, st)
            -- Auto-confirm any informational/tutorial sheet popped on entering a scenario
            if st and st.layersActive and st.topLayer and tostring(st.topLayer):find("SimpleSheet") then
                pilot.act.sheet_confirm({ expectedLayer = st.topLayer })
                pilot.sleep(400)
                return false
            end
            return p.idolSelectOpen == true
        end, 15000)
        if not ok_idol then
            return {
                ok = false,
                stage = "wait_idol_select",
                error = "wait_idol_select_timeout",
                message = "选择剧本后未进入偶像选择画面，当前画面=" .. tostring(prep_idol and prep_idol.screenState or "?"),
            }
        end
        if not scenario_matches_prepare(cfg, prep_idol) then
            local err_detail = string.format(
                "expected(produceId=%s, group=%s) != actual(produceId=%s, group=%s)",
                tostring(cfg.produceId or ""),
                tostring(cfg.produceGroupId or ""),
                tostring(prep_idol and prep_idol.selectedProduceId or ""),
                tostring(prep_idol and prep_idol.selectedProduceGroupId or "")
            )
            pilot.warn("[prepare] scenario mismatch on ProduceIdolSelect: " .. err_detail)
            return {
                ok = false,
                stage = "verify_scenario",
                error = "scenario_mismatch",
                message = "进入的剧本与配置不符，已中止确认偶像: " .. err_detail,
            }
        end
        current_prep = prep_idol
        pilot.sleep(450)
    end

    -- Step 2: Select character / P-Idol card on ProduceIdolSelect
    local is_hif_final = current_prep and current_prep.isHifFinalRound == true
    local want_card = tostring(cfg.targetIdolCardId or "")
    local want_char = tostring(cfg.targetCharacterId or "")
    pilot.log(string.format(
        "[prepare] selecting idol (characterId=%s, idolCardId=%s, confirm=%s, hifFinal=%s)",
        want_char ~= "" and want_char or "(default)",
        want_card ~= "" and want_card or "(auto-best)",
        tostring(confirm_idol and not is_hif_final),
        tostring(is_hif_final)
    ))
    -- H.I.F Main (`produce-008`) selects its 1 Qualifier/Selection Memory on
    -- ProduceIdolSelect BEFORE clicking EnterButton to reach ProduceStart.
    local selected, idol_msg, after_prep = select_idol(cfg, want_card, want_char, confirm_idol and not is_hif_final)
    if not selected then
        return {
            ok = false,
            stage = "select_idol",
            error = idol_msg,
            message = "选择角色/偶像卡失败: " .. idol_msg,
        }
    end

    if is_hif_final or (after_prep and after_prep.isHifFinalRound == true) then
        if confirm_idol then
            return {
                ok = true,
                stage = "selection_memory_select",
                isHifFinalRound = true,
                scenarioResult = (after_prep and after_prep.selectedProduceId) or cfg.produceId,
                idolCardId = after_prep and after_prep.selectedIdolCardId,
                idolResult = idol_msg,
                message = "已完成 H.I.F 本战剧本与角色选择：" .. idol_msg,
            }
        end
        return {
            ok = true,
            stage = "idol_select",
            isHifFinalRound = true,
            produceId = (after_prep and after_prep.selectedProduceId) or cfg.produceId,
            produceName = (after_prep and after_prep.selectedProduceName) or "",
            idolCardId = (after_prep and after_prep.selectedIdolCardId) or want_card,
            idolCardName = (after_prep and after_prep.selectedIdolCardName) or "",
            message = "已选定 H.I.F 本战剧本与偶像卡：" .. idol_msg,
        }
    end

    if confirm_idol then
        pilot.sleep(600)
        local declined, failure
        local ok_next, prep_next = wait_for_prepare(function(p, st)
            if st.topLayer == skinLayer then
                if declined or not st.sheetReady or st.loading then return false end
                local ok, why = keep_idol_version(after_prep)
                if not ok then failure = why or "无法关闭切换偶像提示"; return true end
                declined = true
                return false
            end
            return p.supportSelectOpen == true
                or p.memorySelectOpen == true
                or p.startConfirmOpen == true
        end, 12000)
        if failure then return {ok=false, stage="select_idol", error="skin_prompt", message=failure} end
        local next_stage = (prep_next and prep_next.startConfirmOpen) and "start_confirm"
            or ((prep_next and prep_next.memorySelectOpen) and "memory_select"
                or ((prep_next and prep_next.supportSelectOpen) and "support_select"
                    or tostring(prep_next and prep_next.screenState or "unknown")))
        local diag = string.format(
            "screen=%s, idolSelect=%s, top=%s, support=%s, memory=%s, confirm=%s",
            tostring(prep_next and prep_next.screenState or "?"),
            tostring(prep_next and prep_next.idolSelectOpen),
            tostring(prep_next and prep_next.topOpen),
            tostring(prep_next and prep_next.supportSelectOpen),
            tostring(prep_next and prep_next.memorySelectOpen),
            tostring(prep_next and prep_next.startConfirmOpen)
        )
        return {
            ok = ok_next,
            stage = next_stage,
            error = (not ok_next) and "confirm_idol_timeout" or nil,
            scenarioResult = after_prep.selectedProduceId or cfg.produceId,
            idolCardId = after_prep.selectedIdolCardId,
            idolResult = idol_msg,
            message = ok_next
                and ("已完成剧本与角色选择：" .. idol_msg)
                or ("已点击确认偶像，但未检测到进入编成画面（" .. diag .. "）"),
        }
    end

    return {
        ok = true,
        stage = "idol_select",
        produceId = after_prep.selectedProduceId or cfg.produceId,
        produceName = after_prep.selectedProduceName or "",
        idolCardId = after_prep.selectedIdolCardId or want_card,
        idolCardName = after_prep.selectedIdolCardName or "",
        message = "已选定剧本与偶像卡：" .. idol_msg,
    }
end

function M.run(cfg, allow_start, trace)
    local result = M.select_scenario_and_idol(cfg, { confirmIdol = true })
    if not result.ok then return result end
    return require("produce.formation").run(cfg, result, allow_start, trace)
end

return M
