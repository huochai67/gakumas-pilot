local pilot = require("pilot")
local common = require("lib.common")

local function daily_contest_mission_done()
  local ml = pilot.read.mission_list({ category = "Daily" })
  for _, m in ipairs(ml.items or {}) do
    if m.id and (m.id:find("pvp") or m.id:find("contest") or (m.title and m.title:find("コンテスト"))) then
      if m.receivable or m.received then
        return true
      end
    end
  end
  return false
end

return {
  id = "daily.contest",
  name = "竞技场 (Contest)",
  run = function(ctx)
    local policy = (ctx.args and ctx.args.rivalPolicy) or "min_power"
    local max_matches = (ctx.args and ctx.args.maxMatches) or 1

    if daily_contest_mission_done() and not (ctx.args and ctx.args.forceAll) then
      pilot.log("Daily contest mission already completed/receivable; skipping.")
      return { skipped = true, reason = "daily_mission_done" }
    end

    common.goto_screen("pvp")
    pilot.sleep(900)
    common.close_modals(3)

    local pvp = pilot.read.pvp_state()
    local remaining = pvp.remainingChallenges or 0
    if remaining <= 0 then
      pilot.log("No remaining Contest challenges today.")
      return { challenged = 0 }
    end

    local target_matches = math.min(remaining, max_matches)
    local challenged = 0
    for i = 1, target_matches do
      pvp = pilot.read.pvp_state()
      if (pvp.remainingChallenges or 0) <= 0 then
        break
      end

      local target_slot = "low"
      if policy == "min_power" and pvp.rivals and #pvp.rivals > 0 then
        local best = pvp.rivals[1]
        for _, r in ipairs(pvp.rivals) do
          if (r.power or 0) < (best.power or 0) then
            best = r
          end
        end
        target_slot = best.slot or "low"
      elseif policy == "high" or policy == "middle" or policy == "low" then
        target_slot = policy
      end

      pilot.log("Contest challenge " .. tostring(i) .. "/" .. tostring(target_matches) .. " -> " .. target_slot)
      pilot.act.pvp_challenge({ rival = target_slot })
      pilot.sleep(1000)
      pilot.wait.loading_done(12000)

      -- Battle confirm screen -> 挑戦開始 (MainButton_120px)
      local start_res = pilot.act.invoke_callback({ path = "MainButton_120px" })
      pilot.log("Battle start: " .. tostring(start_res and start_res.message))
      pilot.sleep(1500)
      pilot.wait.loading_done(15000)

      -- Skip fight and advance result overlays until back on pvp screen
      for _ = 1, 45 do
        local st = pilot.state()
        if st.screen == "pvp" and not st.loading then
          break
        end
        if st.screen == "ContestTotalResult" then
          pilot.act.invoke_callback({ path = "ScreenHeaderFooterCanvas/ContentArea/MainButton" })
          pilot.sleep(1000)
          pilot.wait.loading_done(15000)
        else
          local sk = pilot.read.find({ pattern = "SkipButton" })
          if sk and sk.count and sk.count > 0 then
            pilot.act.invoke_callback({ path = "SkipButton" })
            pilot.sleep(800)
          else
            pilot.act.tap_at({ x = 270, y = 140 })
            pilot.sleep(700)
          end
        end
        common.close_modals(2)
      end

      challenged = challenged + 1
    end

    pilot.act.loading_hide()
    common.goto_screen("home")
    return { challenged = challenged }
  end,
}
