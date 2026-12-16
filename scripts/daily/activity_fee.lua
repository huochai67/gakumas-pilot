local pilot = require("pilot")
local common = require("lib.common")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local ui = require("lib.ui")

local MONEY_BUTTON_PATH =
  "ScreenCanvas/FullScreen/HomePageGroup/UIContentArea/Pages/HomePage/PageRoot/ContentRoot/LeftRoot/LeftButtons/ButtonsRoot/MoneyButtonRoot/MoneyButton"

return {
  id = "daily.activity_fee",
  name = "收取活动费",
  run = function(_ctx)
    nav.goto_screen("home")
    local before = common.daily_state()
    local prev = before.moneyLastReceivedTime
    if not before.moneyReceivable and before.moneyUnreceived <= 0 then
      local now = pilot.time.now_local().timestampMs
      return {
        skipped = true,
        moneyReceivable = false,
        moneyUnreceived = 0,
        elapsedSinceLastSec = (prev > 0 and now > prev) and math.floor((now - prev) / 1000) or -1,
      }
    end

    local result = pilot.act.daily_collect_money()
    -- Only a definitive absence of a target permits alternate delivery. A
    -- timeout after a request can still mean the server is processing it.
    if result.status == "unavailable" then
      local st = pilot.state()
      if st.screen == "home" and not st.loading and not st.layersActive then
        local _, clicked = ui.click(MONEY_BUTTON_PATH)
        result = clicked
      end
    end
    local after = before
    local collected = ui.requested(result) and dialog.wait_result(function()
      after = common.daily_state()
      return after.moneyLastReceivedTime > prev
        or (prev > 0 and after.moneyReceivable == false and after.moneyUnreceived == 0
          and after.moneyLastReceivedTime == prev)
    end, 10000)
    return {
      collected = collected == true,
      prevLastReceivedTime = prev,
      newLastReceivedTime = after.moneyLastReceivedTime,
      moneyReceivableAfter = after.moneyReceivable,
      detail = result,
    }
  end,
}
