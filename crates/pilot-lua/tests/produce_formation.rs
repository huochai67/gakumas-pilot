use mlua::Lua;
use std::path::Path;

#[test]
fn opening_uses_only_verified_recommendations_and_starts_once() {
    let lua = Lua::new();
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/?.lua");
    lua.globals()
        .get::<mlua::Table>("package")
        .unwrap()
        .set("path", scripts.to_str().unwrap())
        .unwrap();
    lua.load(r#"
        local now, f, calls, sent, started, test, home, atResult
        local function empty() return {} end
        pilot = {
            log = empty, warn = empty, recover = empty,
            handoff = function() error("unexpected handoff") end,
            time = {monotonic_ms = function() return now end},
            wait = {change = function(ms)
                if test=="cancel" then error("cancelled") end
                now = now + ms
            end},
            state = function()
                if home then return {screen="home"} end
                if started and now>=started+750 then
                    atResult=true
                    return {screen="ProduceResultLast"}
                end
                return {screen="ProduceSupportCardSelect"}
            end,
            read = { exam_state=empty, exam_result=empty, produce_cards=empty, produce_event=empty,
                produce_shop=empty, produce_outing=empty, produce_reward=empty, find=empty,
                account=function() return {ap = test == "wrong_ap" and 40 or 20} end,
                produce_state=function()
                    if not started then return {inProgress=false,status="Finished",produceId="previous",idolCardId="i"} end
                    if atResult then
                        return {inProgress=false,status="Finished",produceId=test=="switch" and "previous" or "p",idolCardId="i"}
                    end
                    local active = started and now >= started + 750
                    return {inProgress=active, produceId="p", idolCardId=test=="wrong_run" and "other" or "i"}
                end,
                produce_prepare_state=function()
                    if sent and now >= sent + 500 then
                        if test ~= "timeout" then f.resultDeck = f.stage=="support_select" and "s" or "m" end
                        if test == "changed" then f.support = "other" end
                        if test == "stale" then f.requestId = "old" end
                        if test == "failed" then f.failure = "no valid recommended deck" end
                    end
                    return {formation=f, supportSelectOpen=f.stage=="support_select",
                        memorySelectOpen=f.stage=="memory_select",startConfirmOpen=f.stage=="start_confirm"}
                end,
            },
            act = {produce_formation=function(p)
                assert(p.guard==f.guard and p.stage==f.stage and p.produceId=="p" and p.idolCardId=="i")
                assert(p.expectedLayer==f.layer)
                calls[#calls+1] = p.op
                if p.op=="auto" then
                    assert(not sent)
                    if test=="blocked" then return {status="blocked",message="deck changed"} end
                    sent,f.requestId,f.resultDeck=now,f.stage,nil
                elseif p.op=="next" then
                    assert(sent and now>=sent+500)
                    sent=nil
                    if f.stage=="support_select" then
                        f.stage="memory_select"
                        if test=="changed_later" then f.support="other" end
                        if test=="wrong_layer" then f.layer="SimpleSheetPresenter" end
                    else
                        f.layer="ProduceMemorySelectRentalEnableConfirmSheetPresenter"
                    end
                elseif p.op=="continue_without_rental" then
                    assert(f.layer=="ProduceMemorySelectRentalEnableConfirmSheetPresenter")
                    f.stage,f.layer="start_confirm","(none)"
                    if test=="boost" then f.problem="boost item selected" end
                    if test=="low_ap" then f.ap=10 end
                    if test=="manual_change" then f.supportRecommended=false end
                elseif p.op=="start" then
                    assert(not started and p.apCost==20 and f.stage=="start_confirm")
                    started=now
                else error(p.op) end
                return {status="requested",requestId=f.requestId}
            end},
        }
        package.loaded.pilot = pilot
        local config = require("produce.config")
        local prepare = require("produce.prepare")
        local run = require("produce.run_produce")
        local saved = {autoSelectSupportCards=true, autoSelectMemoryCards=true}
        local defaults = config.resolve({},nil,{})
        assert(defaults.autoSelectSupportCards==false and defaults.autoSelectMemoryCards==false)
        local override = config.resolve({autoSelectMemoryCards=false},nil,saved)
        assert(override.autoSelectSupportCards and not override.autoSelectMemoryCards and saved.autoSelectMemoryCards)

        local function scenario(case, support, memory, stage)
            now,calls,sent,started,test,home,atResult=0,{},nil,nil,case,false,false
            f={stage=stage or "support_select",produceId="p",idolCardId=case=="wrong" and "x" or "i",
                support="s",memory="m",supportRecommended=case~="manual_deck",memoryRecommended=true,
                layer="(none)",guard="g",ap=40,apCost=20,
                canAuto=true,canNext=true,canContinue=true,canStart=true}
            local args={autoSelectSupportCards=support,autoSelectMemoryCards=memory,produceId="p",
                targetIdolCardId="i",maxProduceTicks=1,recordDeckDecisions=false}
            local throughResult = case=="settle" or case=="switch"
            if case=="prepare" or case=="loop" or throughResult then
                if throughResult then args.maxProduceTicks=2 end
                if case=="prepare" then args.mode="prepare" end
                return run.run({args=args})
            end
            return prepare.run(args,true)
        end
        assert(scenario("manual",false,false).stage=="support_select" and #calls==0)
        assert(scenario("support",true,false).stage=="memory_select" and #calls==2)
        assert(scenario("memory",false,true).stage=="support_select" and #calls==0)
        assert(scenario("memory",false,true,"memory_select").stage=="start_confirm" and #calls==3)
        local prepared = scenario("prepare",true,true)
        assert(prepared.stage=="start_confirm" and #calls==5 and not started and prepared.message:find("停在开局确认页"))
        assert(scenario("resume",true,true,"start_confirm").started and #calls==1)
        assert(scenario("resume",true,true,"memory_select").started and #calls==4)
        assert(not scenario("manual_deck",true,true,"start_confirm").ok and #calls==0)
        assert(scenario("loop",true,true).ok and started and now>=started+750)
        assert(table.concat(calls,",")=="auto,next,auto,next,continue_without_rental,start")
        local complete="ScreenHeaderFooterCanvas/ContentArea/InfoUIRoot/BottomRoot/Button/ProduceCompleteButton"
        pilot.read.layout=function()
            return {nodes={{path=complete,active=true,clickable=true,interactable=true}}}
        end
        pilot.act.click_path=function(p)
            assert(p.path==complete and p.expectedLayer=="(none)" and not home and test=="settle")
            home=true
            return {status="requested"}
        end
        assert(scenario("settle",true,true).completed and home)
        assert(scenario("switch",true,true).error=="培育对象已变化" and not home)
        for case,count in pairs({wrong=0,wrong_layer=2,changed=1,changed_later=2,timeout=1,
            stale=1,failed=1,blocked=1,boost=5,low_ap=5,manual_change=5,wrong_ap=6,wrong_run=6}) do
            local out = scenario(case,true,true)
            assert(not out.ok and #calls==count,case)
            if case=="blocked" then assert(out.error=="deck changed") end
        end
        local ok,err=pcall(scenario,"cancel",true,true)
        assert(not ok and err:find("cancelled") and #calls==1)
    "#)
    .exec()
    .unwrap();
}

#[test]
fn memory_solver_equips_verified_loadout_starts_without_memory_recommended_and_falls_back_safely() {
    let lua = Lua::new();
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/?.lua");
    lua.globals()
        .get::<mlua::Table>("package")
        .unwrap()
        .set("path", scripts.to_str().unwrap())
        .unwrap();
    lua.load(r#"
        local now, f, calls, sent, started, test, selectedIds, solverCalls
        local function empty() return {} end
        local function make_memories(count)
            local out = {}
            for i = 1, count do
                out[i] = {
                    memoryId = "mem_" .. i,
                    isRental = false,
                    selectable = true,
                    conflictKey = nil,
                    statBonus = { vocal = 10 * i, dance = 5 * i, visual = 20 * i, visualGrowthRatePermil = 50 },
                    produceCards = {},
                    items = {},
                    examStatusEnchantIds = {},
                }
            end
            return out
        end

        pilot = {
            log = empty, warn = empty, recover = empty,
            handoff = function() error("unexpected handoff") end,
            time = { monotonic_ms = function() return now end },
            wait = { change = function(ms) now = now + ms end },
            state = function() return { screen = "ProduceMemorySelect" } end,
            read = {
                exam_state = empty, exam_result = empty, produce_cards = empty, produce_event = empty,
                produce_shop = empty, produce_outing = empty, produce_reward = empty, find = empty,
                account = function() return { ap = 20 } end,
                produce_state = function()
                    if not started then return { inProgress = false, status = "Finished" } end
                    return { inProgress = now >= started + 250, produceId = "produce-006", idolCardId = "idol_1" }
                end,
                produce_prepare_state = function()
                    if sent and now >= sent + 250 then
                        sent = nil
                        if f.stage == "support_select" then
                            f.resultDeck = "sup_rec"
                            f.support = "sup_rec"
                            f.supportRecommended = true
                        else
                            f.resultDeck = "mem_rec"
                            f.memory = "mem_rec"
                            f.memoryRecommended = true
                            f.memorySelectedBySolver = false
                        end
                    end
                    return {
                        formation = f,
                        supportSelectOpen = f.stage == "support_select",
                        memorySelectOpen = f.stage == "memory_select",
                        startConfirmOpen = f.stage == "start_confirm",
                    }
                end,
                produce_memory_candidates = function()
                    if test == "read_err" then error("bridge disconnected") end
                    if test == "inactive" then return { active = false, error = "not on memory_select" } end
                    local count = test == "too_few" and 3 or 6
                    local fe = nil
                    if test ~= "no_exam" then
                        fe = {
                            gimmickId = "", turn = 12, vocal = 1, dance = 2, visual = 4,
                            scoreCurve = {
                                { parameter = 100, vocal = 1500, dance = 2000, visual = 3500 },
                                { parameter = 1500, vocal = 4500, dance = 6000, visual = 9500 },
                            },
                        }
                    end
                    local rec_ids = nil
                    if test ~= "need_baseline" and test ~= "solve_err_after_baseline" then
                        rec_ids = { "mem_1", "mem_2", "mem_3", "mem_4" }
                    end
                    return {
                        active = true,
                        produceId = "produce-006",
                        produceGroupId = "grp-1",
                        idolCardId = "idol_1",
                        characterId = "chr-1",
                        planType = "Plan1",
                        guard = f.guard,
                        layer = f.layer,
                        slotLimitCount = 4,
                        currentMemoryDeck = f.memory,
                        equippedMemoryIds = f.memoryRecommended and { "mem_1", "mem_2", "mem_3", "mem_4" }
                            or { "mem_1", "mem_2", "mem_3", "mem_5" },
                        equippedHasRental = false,
                        recommendedMemoryIds = rec_ids,
                        supportCards = {},
                        baseDeck = {},
                        baseItems = {},
                        idolStats = { vocal = 200, dance = 200, visual = 200, maxStamina = 30 },
                        forecast = { producerLevel = 60, disabledCardIds = {}, excludedCardIds = {}, finalExam = fe },
                        memories = make_memories(count),
                    }
                end,
            },
            solver = {
                evaluate_memory_loadouts = function(req)
                    solverCalls = solverCalls + 1
                    assert(req.produceId == "produce-006" and req.idolCardId == "idol_1")
                    assert(type(req.memories) == "table" and #req.memories >= 4)
                    if test == "solve_err" or test == "solve_err_after_baseline" then
                        error("master pack missing")
                    end
                    if test == "same_as_rec" then
                        return {
                            bestIndex = 1,
                            bestId = "mem_1+mem_2+mem_3+mem_4",
                            bestMemoryIds = { "mem_1", "mem_2", "mem_3", "mem_4" },
                            baselineDelta = 0.0,
                            eligibleMemoryCount = 6,
                            prescreenedCount = 6,
                            evaluatedLoadoutCount = 4,
                            samples = 16,
                            elapsedMs = 45,
                        }
                    end
                    return {
                        bestIndex = 2,
                        bestId = "mem_3+mem_4+mem_5+mem_6",
                        bestMemoryIds = { "mem_3", "mem_4", "mem_5", "mem_6" },
                        baselineId = "mem_1+mem_2+mem_3+mem_4",
                        baselineDelta = 128.5,
                        eligibleMemoryCount = 6,
                        prescreenedCount = 6,
                        evaluatedLoadoutCount = 8,
                        samples = 24,
                        elapsedMs = 120,
                    }
                end,
            },
            act = {
                produce_formation = function(p)
                    assert(p.guard == f.guard and p.stage == f.stage)
                    assert(p.produceId == "produce-006" and p.idolCardId == "idol_1")
                    assert(p.expectedLayer == f.layer)
                    calls[#calls + 1] = p.op
                    if p.op == "auto" then
                        sent, f.requestId, f.resultDeck = now, f.stage .. "_" .. #calls, nil
                        return { status = "requested", requestId = f.requestId }
                    elseif p.op == "select_memories" then
                        assert(f.stage == "memory_select")
                        assert(type(p.memoryIds) == "table" and #p.memoryIds == 4)
                        if test == "select_blocked" then
                            return { status = "blocked", message = "memory deck changed" }
                        end
                        selectedIds = p.memoryIds
                        f.memory = (test == "deck_mismatch") and "wrong_digest" or "mem_solver_digest"
                        f.memoryRecommended = false
                        f.memorySelectedBySolver = (test ~= "bridge_unverified")
                        f.guard = "g_after_select"
                        return {
                            status = "completed",
                            message = "selected 4 memories",
                            selectedDeck = "mem_solver_digest",
                            memoryIds = p.memoryIds,
                        }
                    elseif p.op == "next" then
                        sent = nil
                        if f.stage == "support_select" then
                            f.stage = "memory_select"
                        else
                            f.layer = "ProduceMemorySelectRentalEnableConfirmSheetPresenter"
                        end
                        return { status = "requested" }
                    elseif p.op == "continue_without_rental" then
                        f.stage, f.layer = "start_confirm", "(none)"
                        if test == "tamper_at_confirm" then
                            f.memory = "tampered_digest"
                        end
                        return { status = "requested" }
                    elseif p.op == "start" then
                        assert(f.stage == "start_confirm" and p.apCost == 20)
                        assert(f.supportRecommended and (f.memoryRecommended or f.memorySelectedBySolver))
                        started = now
                        return { status = "requested" }
                    else
                        error("unexpected op: " .. tostring(p.op))
                    end
                end,
            },
        }
        package.loaded.pilot = pilot
        local config = require("produce.config")
        local prepare = require("produce.prepare")

        local defaults = config.resolve({}, nil, {})
        assert(defaults.useMemorySolver == true)
        local disabled = config.resolve({ useMemorySolver = false }, nil, {})
        assert(disabled.useMemorySolver == false)

        local function run_case(case, extra_cfg, init_stage, init_mem_rec, init_mem_solver)
            now, calls, sent, started, test, selectedIds, solverCalls = 0, {}, nil, nil, case, nil, 0
            f = {
                stage = init_stage or "support_select",
                produceId = "produce-006",
                produceGroupId = "grp-1",
                idolCardId = "idol_1",
                characterId = "chr-1",
                support = "sup_rec",
                memory = "mem_init",
                supportRecommended = true,
                memoryRecommended = init_mem_rec or false,
                memorySelectedBySolver = init_mem_solver or false,
                layer = "(none)",
                guard = "g0",
                ap = 40,
                apCost = 20,
                canAuto = true,
                canNext = true,
                canContinue = true,
                canStart = true,
            }
            local cfg = {
                autoSelectSupportCards = true,
                autoSelectMemoryCards = true,
                useMemorySolver = true,
                useDeckSolver = true,
                produceId = "produce-006",
                targetIdolCardId = "idol_1",
            }
            for k, v in pairs(extra_cfg or {}) do cfg[k] = v end
            return prepare.run(cfg, extra_cfg == nil or extra_cfg.allowStart ~= false)
        end

        -- 1. Full solver path (recommendedMemoryIds already present) -> select_memories -> start without memoryRecommended!
        local r1 = run_case("solver_direct")
        assert(r1.ok and r1.started, "expected full solver run to start: " .. tostring(r1.error))
        assert(table.concat(calls, ",") == "auto,next,select_memories,next,continue_without_rental,start", table.concat(calls, ","))
        assert(selectedIds and table.concat(selectedIds, ",") == "mem_3,mem_4,mem_5,mem_6")
        assert(r1.memorySolver and r1.memorySolver.baselineDelta == 128.5)
        assert(solverCalls == 1)

        -- 2. Baseline capture path (no recommendedMemoryIds and memoryRecommended=false) -> auto once -> solver -> select_memories -> start!
        local r2 = run_case("need_baseline")
        assert(r2.ok and r2.started, "expected baseline capture + solver run to start: " .. tostring(r2.error))
        assert(table.concat(calls, ",") == "auto,next,auto,select_memories,next,continue_without_rental,start", table.concat(calls, ","))
        assert(solverCalls == 1)

        -- 3. Solver agrees with already-equipped recommendation -> skips redundant select_memories!
        local r3 = run_case("same_as_rec", nil, "memory_select", true, false)
        assert(r3.ok and r3.started)
        assert(table.concat(calls, ",") == "next,continue_without_rental,start", table.concat(calls, ","))

        -- 4. useMemorySolver=false disables solver cleanly and uses legacy auto!
        local r4 = run_case("disabled", { useMemorySolver = false })
        assert(r4.ok and r4.started)
        assert(solverCalls == 0)
        assert(table.concat(calls, ",") == "auto,next,auto,next,continue_without_rental,start")

        -- 5. Clean fallbacks to game recommendation on read error, inactive, <4 memories, missing finalExam, or solver error.
        for _, case in ipairs({ "read_err", "inactive", "too_few", "no_exam", "solve_err" }) do
            local rf = run_case(case)
            assert(rf.ok and rf.started, "expected clean fallback for " .. case .. ": " .. tostring(rf.error))
            assert(table.concat(calls, ",") == "auto,next,auto,next,continue_without_rental,start",
                case .. ": " .. table.concat(calls, ","))
        end

        -- 6. Solver error AFTER baseline auto reuses already-verified baseline without duplicate auto!
        local r6 = run_case("solve_err_after_baseline")
        assert(r6.ok and r6.started, "expected baseline reuse after solver error: " .. tostring(r6.error))
        assert(table.concat(calls, ",") == "auto,next,auto,next,continue_without_rental,start", table.concat(calls, ","))

        -- 7. Strict safety failures: deck mismatch, blocked select_memories, unverified bridge flag, tamper at start_confirm.
        for _, case in ipairs({ "deck_mismatch", "select_blocked", "bridge_unverified", "tamper_at_confirm" }) do
            local fail_res = run_case(case)
            assert(not fail_res.ok and not started, "expected strict failure for " .. case)
        end

        -- 8. Resume at start_confirm: bridge-verified solver memory deck succeeds; unverified manual deck fails!
        local res_ok = run_case("resume_solver", nil, "start_confirm", false, true)
        assert(res_ok.ok and res_ok.started and #calls == 1)
        local res_bad = run_case("resume_manual", nil, "start_confirm", false, false)
        assert(not res_bad.ok and #calls == 0)
    "#)
    .exec()
    .unwrap();
}
