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
