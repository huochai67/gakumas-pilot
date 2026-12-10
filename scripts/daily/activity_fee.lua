local pilot = require("pilot")
local common = require("lib.common")

local MONEY_BUTTON_PATH =
  "ScreenCanvas/FullScreen/HomePageGroup/UIContentArea/Pages/HomePage/PageRoot/ContentRoot/LeftRoot/LeftButtons/ButtonsRoot/MoneyButtonRoot/MoneyButton"

local function wait_money_collected(prev_last_time, timeout_ms)
  local elapsed = 0
  while elapsed < (timeout_ms or 8000) do
    local st = pilot.state()
    if st.loading then
      pcall(pilot.wait.loading_done, 8000)
    end
    local d = pilot.read.daily_state()
    if d then
      local new_last = d.moneyLastReceivedTime or 0
      if (prev_last_time and new_last > prev_last_time) or (not d.moneyReceivable and (d.moneyUnreceived or 0) <= 0) then
        return true, d
      end
    end
    pilot.sleep(350)
    elapsed = elapsed + 350
  end
  return false, pilot.read.daily_state()
end

return {
  id = "daily.activity_fee",
  name = "收取活动费",
  run = function(_ctx)
    common.goto_screen("home")
    pilot.sleep(500)
    common.close_modals(2)

    local d = pilot.read.daily_state()
    local unreceived = d.moneyUnreceived or 0
    local receivable = d.moneyReceivable == true
    local prev_last = d.moneyLastReceivedTime or 0
    local now_ms = (pilot.time.now_local() or {}).timestampMs or 0
    local elapsed_sec = (prev_last > 0 and now_ms > prev_last) and math.floor((now_ms - prev_last) / 1000) or -1

    if not receivable and unreceived <= 0 then
      pilot.log(string.format(
        "Activity fee not receivable yet (receivable=false, lastCollected=%ds ago; game requires >=60s); skipping.",
        elapsed_sec
      ))
      return {
        skipped = true,
        moneyReceivable = false,
        moneyUnreceived = 0,
        elapsedSinceLastSec = elapsed_sec,
      }
    end

    pilot.log(string.format(
      "Collecting activity fee (receivable=%s, unreceived=%d, lastTime=%d)...",
      tostring(receivable), unreceived, prev_last
    ))

    -- 1. Try bridge ReceiveMoneyAsync / MoneyButton invoke first
    local res = pilot.act.daily_collect_money()
    pilot.log("daily_collect_money -> " .. tostring(res and res.message))
    pilot.sleep(800)
    pcall(pilot.wait.loading_done, 10000)

    -- 2. If a receive confirmation sheet opened, confirm it; otherwise verify server updated lastReceivedTime
    local st = pilot.state()
    if st.layersActive then
      pilot.log("Foreground layer after collect: " .. tostring(st.topLayer))
      local cf = pilot.act.click_path({ path = "SheetRoot/Buttons/ExecuteButton" })
      if not tostring(cf and cf.message or ""):find("clicked") then
        pilot.act.sheet_confirm()
      end
      pilot.sleep(700)
      pcall(pilot.wait.loading_done, 10000)
    end

    local ok_collected, after = wait_money_collected(prev_last, 4000)

    -- 3. Fallback: click the Home MoneyButton directly via pointer click if IL2CPP invoke didn't submit
    if not ok_collected then
      pilot.log("Fallback: clicking Home MoneyButton via click_path...")
      local clk = pilot.act.click_path({ path = MONEY_BUTTON_PATH })
      pilot.log("MoneyButton click -> " .. tostring(clk and clk.message))
      pilot.sleep(900)
      pcall(pilot.wait.loading_done, 10000)

      local st2 = pilot.state()
      if st2.layersActive then
        local cf = pilot.act.click_path({ path = "SheetRoot/Buttons/ExecuteButton" })
        if not tostring(cf and cf.message or ""):find("clicked") then
          pilot.act.sheet_confirm()
        end
        pilot.sleep(700)
        pcall(pilot.wait.loading_done, 10000)
      end

      ok_collected, after = wait_money_collected(prev_last, 6000)
    end

    common.close_modals(4)
    return {
      collected = ok_collected,
      prevLastReceivedTime = prev_last,
      newLastReceivedTime = after and after.moneyLastReceivedTime or 0,
      moneyReceivableAfter = after and after.moneyReceivable or false,
      detail = res,
    }
  end,
}
