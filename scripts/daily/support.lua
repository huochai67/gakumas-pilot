local pilot = require("pilot")
local dialog = require("lib.dialog")
local mission = require("lib.mission")
local nav = require("lib.nav")
local ui = require("lib.ui")

local function support_mission(m)
  return m.title and m.title:find("サポート", 1, true) and m.title:find("強化", 1, true)
end

local function lowest_card()
  local best
  for _, card in ipairs(pilot.read.support_list().cards) do
    if card.level < card.maxLevel and (not best or card.level < best.level) then best = card end
  end
  return best
end

return {
  id = "daily.support",
  name = "支援卡强化（最低等级 +1）",
  run = function(ctx)
    nav.ensure_ready()
    if not (ctx.args and ctx.args.force) and mission.daily_done(support_mission) then
      return { skipped = true, reason = "daily_mission_done" }
    end
    nav.goto_screen("support")
    local card = lowest_card()
    if not card then return { upgraded = false } end

    local function upgrade(execute)
      return pilot.act.support_upgrade({ cardId = card.id, level = card.level, execute = execute })
    end
    local function wait_detail(enhance)
      return ui.wait_until(function()
        local st = pilot.state()
        if st.screen ~= "support_detail" or st.loading or st.layersActive then return false end
        local detail = pilot.read.support_list()
        return detail.detailCardId == card.id and (not enhance or detail.enhanceReady)
      end, 8000, enhance and "support enhancement" or "support detail")
    end

    local result = upgrade(false) -- open the selected card
    local upgraded = false
    if ui.requested(result) and wait_detail(false) then
      result = upgrade(false) -- open the enhancement controls
      if ui.requested(result) and wait_detail(true) then
        -- The bridge checks card identity, +1 level and ordinary materials at
        -- the point of execution. Never accept a generic resource dialog.
        result = upgrade(true)
        upgraded = ui.requested(result) and dialog.wait_result(function()
          for _, current in ipairs(pilot.read.support_list().cards) do
            if current.id == card.id then return current.level == card.level + 1 end
          end
        end) == true
      end
    end
    local st = pilot.state()
    if st.screen == "support_detail" and not st.loading and not st.layersActive then
      nav.leave_support_detail()
    end
    return { upgraded = upgraded, card = card.name, detail = result }
  end,
}
