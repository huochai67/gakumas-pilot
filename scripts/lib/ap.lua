-- Explicitly called by a task with a recovery item budget. Ordinary produce
-- runs never invoke this helper or get permission to consume items implicitly.
local pilot = require("pilot")
local ui = require("lib.ui")
local M = {}

local selectLayer = "ActionPointRecoveryItemSelectSheetPresenter"
local consumeLayer = "ActionPointRecoveryItemConsumeSheetPresenter"
local plus = "OutGameHeader/FullScreen/ContentArea/Root/Items/Line 1/ActionPoint/Content/PlusButton"
local cell = "Canvas/UIContentArea/SheetMoveRoot/SheetRoot/ContentRoot/ActionPointRecoveryItemSelectList/"
    .. "Scroll/Viewport/Content/ActionPointRecoveryItemSelectListCell(Clone)/"

local function whole(n)
    return type(n) == "number" and n >= 0 and n < math.huge and n == math.floor(n)
end

function M.plan(quote, required, limit)
    assert(whole(required) and whole(limit), "AP 目标或道具上限无效")
    assert(whole(quote.ap) and whole(quote.apMax) and whole(quote.stock)
        and whole(quote.recovery) and quote.recovery > 0, "AP 道具数据不完整")
    local count = math.ceil(math.max(0, required - quote.ap) / quote.recovery)
    assert(count <= limit and count <= quote.stock, "AP 道具不足或超过授权上限")
    assert(count == 0 or quote.ap + count * quote.recovery <= quote.apMax, "回复后将超过 AP 上限")
    return count
end

local function wait_sheet(layer)
    assert(ui.wait_until(function()
        local s = pilot.state()
        return s.screen == "home" and s.topLayer == layer and s.layersActive and s.sheetReady
            and not s.loading and not s.errorSheetActive
    end, 8000), "未确认 AP 弹窗：" .. layer)
end

-- Only the regular AP drink is allowed. Never select a jewel option, a
-- different consumable or an ambiguous row in a recycled list.
function M.recover(required, limit)
    assert(whole(required) and whole(limit), "AP 目标或道具上限无效")
    local a = pilot.read.account()
    if a.ap >= required then return 0 end
    local s = pilot.state()
    assert(limit > 0 and s.screen == "home" and not s.layersActive and not s.loading
        and not s.errorSheetActive and pilot.read.produce_state().inProgress == false, "当前不能使用 AP 饮料")
    local opened, r = ui.click(plus, "(none)")
    assert(opened, r.message)
    wait_sheet(selectLayer)
    local name, stock, button
    for _, n in ipairs(pilot.read.layout().nodes) do
        if n.active and n.path == cell .. "ItemName" then
            assert(not name, "AP 道具行不唯一")
            name = n.text
        elseif n.active and n.path == cell .. "ItemThumbnail/Button/FrontRoot/ThumbnailQuantity/QuantityText" then
            stock = tonumber((n.text:gsub(",", "")))
        elseif n.active and n.path == cell .. "ExecuteButtton" and n.interactable then
            assert(not button, "AP 道具按钮不唯一")
            button = n.path
        end
    end
    assert(name == "APドリンク" and stock and stock > 0 and button, "未找到唯一可用的 AP 饮料")
    local selected, reply = ui.click(button, selectLayer)
    assert(selected, reply.message)
    wait_sheet(consumeLayer)
    local q = pilot.read.ap_recovery_state()
    assert(q.selected and q.sheetId and q.name == name and q.stock == stock and q.itemId and q.itemId ~= "",
        "AP 饮料或库存已变化")
    local count = M.plan(q, required, limit)
    if count > 0 then
        local result = pilot.act.ap_recover_item({expectedLayer=consumeLayer, sheetId=q.sheetId,
            itemId=q.itemId, recovery=q.recovery, ap=q.ap, stock=q.stock, quantity=count})
        assert(ui.requested(result), result.message or result.status)
        assert(ui.wait_until(function()
            local after = pilot.read.ap_recovery_state({itemId=q.itemId})
            return after.itemId == q.itemId and after.stock == q.stock - count
                and after.ap == q.ap + count * q.recovery
        end, 12000), "未确认 AP 与饮料库存同时变化，未重试")
    else
        local close = pilot.act.sheet_close({expectedLayer=consumeLayer})
        assert(ui.requested(close), close.message)
    end
    local closed
    assert(ui.wait_until(function()
        local st = pilot.state()
        if st.screen ~= "home" or st.loading or st.errorSheetActive then return end
        if not st.layersActive then return pilot.read.account().ap >= required end
        if not closed and st.topLayer == selectLayer and st.sheetReady then
            local close = pilot.act.sheet_close({expectedLayer=selectLayer})
            assert(ui.requested(close), close.message)
            closed = true
        end
    end, 8000), "AP 回复后未确认返回主页")
    return count
end

return M
