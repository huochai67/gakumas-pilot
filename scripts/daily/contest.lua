local pilot = require("pilot")
local dialog = require("lib.dialog")
local mission = require("lib.mission")
local nav = require("lib.nav")
local ui = require("lib.ui")

local function contest_mission(m)
  return (m.id and (m.id:find("pvp") or m.id:find("contest")))
    or (m.title and m.title:find("コンテスト", 1, true))
end

--- Reads the live `X/5` counter rendered on PvpRateTop (more up-to-date than UserDataManager cache
--- right after returning from ContestTotalResult) and reconciles with `pvp_state().remainingChallenges`.
local function read_live_remaining_challenges(pvp)
  local mem_rem = (pvp and pvp.remainingChallenges) or 0
  local l = pilot.read.layout()
  for _, n in ipairs((l and l.nodes) or {}) do
    if n.active and n.name == "ValueText" and type(n.text) == "string" then
      local cur, tot = n.text:match("^(%d+)%s*/%s*(%d+)$")
      if cur and tot == "5" then
        return math.min(mem_rem, tonumber(cur))
      end
    end
  end
  return mem_rem
end

local function in_match(st)
  return st.screen == "ContestPreparation" or st.screen == "ContestMatchResult"
    or st.screen == "ContestTotalResult"
end

local function start_match(slot)
  local result = pilot.act.pvp_challenge({ rival = slot })
  if not ui.requested(result) then return false end
  local st = ui.wait_until(function()
    local current = pilot.state()
    if current.loading or current.layersActive then return nil end
    if in_match(current) then return current end
    if (current.screen == "PvpRateBattleConfirm" or current.screen == "PvpRatePrepare")
        and ui.exists("MainButton_120px") then return current end
  end, 10000, "contest confirmation")
  if not st then return false end
  if in_match(st) then return true end
  local start = pilot.act.invoke_callback({ path = "MainButton_120px" })
  return ui.requested(start) and ui.wait_until(function()
    return in_match(pilot.state())
  end, 15000, "active contest")
end

-- Each transition is submitted once. A delayed request, a warning sheet or
-- an unchanged PvP top screen must never be counted as a completed match.
local function finish_match()
  local handled = {}
  local result = ui.wait_until(function()
    local st = pilot.state()
    if st.loading then return nil end
    if st.layersActive then
      if not dialog.dismiss_rewards() then return "blocked" end
      return nil
    end
    if st.screen == "ContestTotalResult" then return "result" end
    if handled[st.screen] then return nil end
    if st.screen == "ContestPreparation" then
      local path = "ScreenCanvas/ContentArea/ButtonRoot/SkipButton"
      local res = pilot.act.invoke_callback({ path = path })
      if not ui.requested(res) and not (res.status == "unavailable" and ui.click(path)) then
        return "blocked"
      end
      handled[st.screen] = true
    elseif st.screen == "ContestMatchResult" then
      for _, name in ipairs({ "BackgroundTap", "SkipButton" }) do
        local node = ui.wait_for(name, 0)
        if node then
          if not ui.click(node.path) then return "blocked" end
          handled[st.screen] = true
          break
        end
      end
    end
  end, 60000, "contest result")
  if result ~= "result" then return false end
  return nav.ensure_ready().screen == "pvp"
end

local M = {
  id = "daily.contest",
  name = "竞技场 (Contest)",
  description = "自动挑战竞技场对手并跳过演出，支持选择战力策略与每日次数上限",
  configSchema = {
    {
      key = "rivalPolicy",
      label = "对手选择策略",
      type = "select",
      section = "挑战策略",
      default = "min_power",
      options = {
        { value = "min_power", label = "最低战力优先 (推荐)" },
        { value = "low", label = "固定下位对手 (low)" },
        { value = "middle", label = "固定中位对手 (middle)" },
        { value = "high", label = "固定上位对手 (high)" },
      },
    },
    {
      key = "onlyForMission",
      label = "仅在日常任务未完成时挑战",
      type = "boolean",
      section = "挑战策略",
      description = "开启后若每日竞技场任务已达成/已领取，将直接跳过。",
      default = false,
    },
    {
      key = "maxMatches",
      label = "单次最多挑战场次 (0 = 打完所有剩余次数)",
      type = "integer",
      section = "挑战策略",
      default = 0,
      min = 0,
      max = 10,
      step = 1,
    },
  },
}

M.run = function(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
  local policy = cfg.rivalPolicy or "min_power"
  local limit = tonumber(cfg.maxMatches) or 0
  local challenged = 0
  if in_match(pilot.state()) then
    if not finish_match() then return { challenged = 0, warning = "failed to finish active match" } end
    challenged = 1
  else
    nav.ensure_ready()
  end
  if cfg.onlyForMission and mission.daily_done(contest_mission) then
    return { skipped = challenged == 0, challenged = challenged, reason = "daily_mission_done" }
  end

  nav.goto_screen("pvp")
  local remaining = read_live_remaining_challenges(pilot.read.pvp_state())
  local target = limit > 0 and math.min(remaining, limit - challenged) or remaining
  for _ = 1, target do
    local st = pilot.state()
    if st.screen ~= "pvp" or st.loading or st.layersActive then break end
    local pvp = pilot.read.pvp_state()
    local available = read_live_remaining_challenges(pvp)
    if available <= 0 then break end
    local slot = policy
    if policy == "min_power" then
      local best
      for _, rival in ipairs(pvp.rivals) do
        if not best or rival.power < best.power then best = rival end
      end
      slot = best and best.slot or "low"
    end
    assert(slot == "high" or slot == "middle" or slot == "low", "Unknown rival policy")
    if not start_match(slot) or not finish_match() then
      pilot.warn("Contest match not verified; stopping")
      break
    end
    challenged = challenged + 1
    if cfg.onlyForMission and mission.daily_done(contest_mission) then break end
  end

  local st = pilot.state()
  if st.screen == "pvp" and not st.loading and not st.layersActive then
    remaining = read_live_remaining_challenges(pilot.read.pvp_state())
    nav.goto_screen("home")
  end
  return { challenged = challenged, remaining = remaining }
end

return M
