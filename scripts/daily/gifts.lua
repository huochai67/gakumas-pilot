local pilot = require("pilot")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local ui = require("lib.ui")

return {
  id = "daily.gifts",
  name = "领取礼物箱",
  run = function(_ctx)
    nav.goto_screen("present")
    local items = pilot.read.gift_list().items
    if #items == 0 then return { received = 0 } end

    local ids = {}
    for _, gift in ipairs(items) do ids[gift.id] = true end
    local result = pilot.act.gift_receive({})
    local received = ui.requested(result) and dialog.wait_result(function(st)
      if st.screen ~= "present" then return nil end
      local missing = #items
      for _, gift in ipairs(pilot.read.gift_list().items) do
        if ids[gift.id] then missing = missing - 1 end
      end
      if missing > 0 then return missing end
    end)
    return { received = received or 0, detail = result }
  end,
}
