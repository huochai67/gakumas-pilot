local pilot = require("pilot")
local common = require("lib.common")

return {
  id = "daily.club",
  name = "社团求助与捐赠",
  run = function(_ctx)
    common.goto_screen("guild")
    pilot.sleep(700)
    common.close_modals(3)

    local club = pilot.read.club_state()
    if not club.inClub then
      pilot.log("Not in a club; skipping.")
      return { skipped = true }
    end

    local received = false
    local requested = false
    local donated = 0

    if club.requestReceivable then
      pilot.log("Claiming completed club note request...")
      pilot.act.club_receive()
      pilot.sleep(600)
      pilot.wait.loading_done(10000)
      common.close_modals(3)
      received = true
      club = pilot.read.club_state()
    end

    if not club.requestActive then
      pilot.log("Starting a new club note request...")
      pilot.act.club_request()
      pilot.sleep(600)
      pilot.wait.loading_done(10000)
      common.close_modals(3)
      requested = true
    end

    local rem = club.remainingDonations or 0
    for _ = 1, rem do
      local res = pilot.act.club_donate()
      local msg = res and res.message or ""
      if msg:find("NO_DONATABLE") or msg:find("LIMIT") then
        break
      end
      donated = donated + 1
      pilot.sleep(450)
      pilot.wait.loading_done(8000)
      common.close_modals(2)
    end

    return { received = received, requested = requested, donated = donated }
  end,
}
