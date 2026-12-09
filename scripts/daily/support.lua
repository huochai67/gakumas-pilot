local pilot = require("pilot")
local common = require("lib.common")

return {
  id = "daily.support",
  name = "支援卡强化（最低等级 +1）",
  run = function(ctx)
    -- Skip if daily support enhance mission already done (unless forced)
    if not (ctx.args and ctx.args.force) then
      local ml = pilot.read.mission_list({ category = "Daily" })
      for _, m in ipairs(ml.items or {}) do
        if m.title and (m.title:find("サポート") and m.title:find("強化")) and (m.receivable or m.received) then
          pilot.log("Daily support upgrade mission already done; skipping.")
          return { skipped = true, reason = "daily_mission_done" }
        end
      end
    end

    common.goto_screen("support")
    pilot.sleep(800)
    local cards = pilot.read.support_list()
    local list = cards.cards or cards or {}
    local candidate = nil
    for _, c in ipairs(list) do
      if (c.level or 0) < (c.maxLevel or 0) then
        if candidate == nil or (c.level or 0) < (candidate.level or 0) then
          candidate = c
        end
      end
    end
    if candidate == nil then
      pilot.log("No non-maxed support cards to upgrade.")
      return { upgraded = false }
    end

    pilot.log("Opening lowest support card: " .. tostring(candidate.name) .. " Lv." .. tostring(candidate.level))
    -- Step 1: open detail screen
    pilot.act.support_upgrade()
    pilot.sleep(900)
    pilot.wait.loading_done(10000)

    -- Step 2: invoke EnhanceButton on detail screen
    local res = pilot.act.support_upgrade()
    pilot.sleep(700)
    -- Step 3: confirm enhance sheet ExecuteButton
    pilot.act.sheet_confirm()
    pilot.sleep(900)
    pilot.wait.loading_done(10000)
    common.close_modals(3)

    -- Respect support_detail safety rule: exit via BackButton before home jump.
    local st = pilot.state()
    if st.screen == "support_detail" then
      pilot.act.click_path({ path = "BackButton" })
      pilot.sleep(700)
      pilot.wait.loading_done(10000)
    end
    return { upgraded = true, card = candidate.name, detail = res }
  end,
}
