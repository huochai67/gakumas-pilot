use mlua::Lua;
use std::path::Path;

#[test]
fn recovery_requires_a_fresh_order_and_both_inventory_and_ap_receipts() {
    let lua = Lua::new();
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/?.lua");
    lua.globals()
        .get::<mlua::Table>("package")
        .unwrap()
        .set("path", scripts.to_str().unwrap())
        .unwrap();
    lua.load(r#"
        local now,mode,layer,sent,opened
        local pick="ActionPointRecoveryItemSelectSheetPresenter"
        local consume="ActionPointRecoveryItemConsumeSheetPresenter"
        local cell="Canvas/UIContentArea/SheetMoveRoot/SheetRoot/ContentRoot/ActionPointRecoveryItemSelectList/"
            .."Scroll/Viewport/Content/ActionPointRecoveryItemSelectListCell(Clone)/"
        local requested={status="requested"}
        local pilot={act={},read={},time={},wait={}}
        package.loaded.pilot=pilot
        pilot.time.monotonic_ms=function() return now end
        pilot.wait.change=function(ms)
            now=now+ms
            if mode=="cancelled" then error("cancelled") end
            if sent==1 and layer==consume and now>=1250 then layer=pick end
        end
        pilot.state=function()
            return {screen="home",layersActive=layer~=nil,topLayer=layer or "(none)",sheetReady=true}
        end
        pilot.read.account=function()
            return {ap=(mode=="full" or mode=="regen" and opened>0 or sent==1 and now>=1000) and 25 or 5}
        end
        pilot.read.produce_state=function() return {inProgress=false} end
        pilot.read.layout=function()
            return {nodes={
                {active=true,path=cell.."ItemName",text="APドリンク"},
                {active=true,path=cell.."ItemThumbnail/Button/FrontRoot/ThumbnailQuantity/QuantityText",text="8"},
                {active=true,path=cell.."ExecuteButtton",interactable=true},
                {active=mode=="duplicate",path=cell.."ItemName",text="APドリンク"},
            }}
        end
        pilot.act.click_path=function(p)
            assert(p.expectedLayer==(layer or "(none)"))
            if not layer then
                assert(p.path:match("ActionPoint/Content/PlusButton$"))
                layer=pick
                opened=opened+1
            else
                assert(layer==pick and p.path==cell.."ExecuteButtton")
                layer=consume
            end
            return requested
        end
        pilot.read.ap_recovery_state=function(p)
            local stock=8
            if mode=="stale" or sent==1 and now>=750 and mode~="ap_only" then stock=7 end
            local ap=mode=="item_only" and 5 or pilot.read.account().ap
            return {name=mode=="wrong" and "other" or "APドリンク",stock=stock,itemId="drink",
                recovery=20,ap=ap,apMax=100,selected=true,sheetId=14}
        end
        pilot.act.ap_recover_item=function(p)
            assert(p.expectedLayer==consume and p.quantity==1 and p.ap==5 and p.stock==8
                and p.sheetId==14 and p.recovery==20 and p.itemId=="drink" and sent==0)
            sent=sent+1
            if mode=="rejected" then return {status="blocked",message="stale item"} end
            return requested
        end
        pilot.act.sheet_close=function(p)
            assert(p.expectedLayer==layer and (layer==pick or mode=="regen"))
            layer=nil
            return requested
        end
        local ap=require("lib.ap")
        local q={ap=2,apMax=100,stock=3,recovery=10}
        assert(ap.plan(q,20,2)==2)
        assert(not pcall(ap.plan,q,20,1) and not pcall(ap.plan,q,20,1.5))
        assert(not pcall(ap.plan,q,40,5))
        for _,case in ipairs({"normal","full","regen","wrong","duplicate","stale","rejected","ap_only","item_only","cancelled"}) do
            mode,now,layer,sent,opened=case,0,nil,0,0
            local ok,value=pcall(ap.recover,20,1)
            if mode=="normal" then
                assert(ok and value==1 and sent==1 and not layer and now>=1250,tostring(value))
            elseif mode=="full" or mode=="regen" then
                assert(ok and value==0 and sent==0 and not layer)
                if mode=="full" then assert(opened==0) end
            else
                assert(not ok,mode)
                local before=mode=="wrong" or mode=="duplicate" or mode=="stale"
                assert(sent==(before and 0 or 1),mode)
                if mode=="rejected" then assert(value:find("stale item",1,true)) end
                if mode=="cancelled" then assert(value:find("cancelled",1,true)) end
            end
        end
    "#).exec().unwrap();
}
