local pilot = require("pilot")
local common = require("lib.common")

return {
  id = "daily.gifts",
  name = "领取礼物箱",
  run = function(_ctx)
    common.goto_screen("present")
    pilot.sleep(500)
    local gifts = pilot.read.gift_list()
    local items = gifts.items or gifts or {}
    if #items == 0 then
      pilot.log("Gift box is empty.")
      return { received = 0 }
    end
    pilot.log("Receiving " .. tostring(#items) .. " gifts...")
    local res = pilot.act.gift_receive({})
    pilot.sleep(700)
    pilot.wait.loading_done(10000)
    common.close_modals(4)
    return { received = #items, detail = res }
  end,
}
