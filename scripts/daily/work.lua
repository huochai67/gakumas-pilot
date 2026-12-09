local pilot = require("pilot")
local common = require("lib.common")

return {
  id = "daily.work",
  name = "外出工作收发",
  run = function(ctx)
    common.goto_screen("home")
    local d = pilot.read.daily_state()
    local works = d.works or {}
    local finished = 0
    local started = 0
    local duration_idx = (ctx.args and ctx.args.durationIndex) or common.pick_work_duration_index()

    local need_work_screen = false
    for _, w in ipairs(works) do
      if w.state == "Completed" or w.state == "Acceptable" then
        need_work_screen = true
      end
    end
    if not need_work_screen then
      pilot.log("All outings are currently in progress.")
      return { skipped = true }
    end

    common.goto_screen("work")
    pilot.sleep(500)

    for _, w in ipairs(works) do
      if w.state == "Completed" then
        pilot.log("Finishing completed work: " .. tostring(w.workType))
        pilot.act.work_select({ work = w.workType })
        pilot.sleep(700)
        pilot.wait.loading_done(10000)
        common.close_modals(4)
        finished = finished + 1
      end
    end

    -- Refresh after finishing completed outings.
    d = pilot.read.daily_state()
    for _, w in ipairs(d.works or {}) do
      if w.state == "Acceptable" then
        pilot.log("Starting work: " .. tostring(w.workType) .. " durationIndex=" .. tostring(duration_idx))
        pilot.act.work_select({ work = w.workType })
        pilot.sleep(600)
        pilot.act.work_start({ durationIndex = duration_idx })
        pilot.sleep(600)
        pilot.act.sheet_confirm()
        pilot.wait.loading_done(10000)
        common.close_modals(3)
        started = started + 1
      end
    end

    return { finished = finished, started = started, durationIndex = duration_idx }
  end,
}
