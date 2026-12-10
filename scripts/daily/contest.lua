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

local function has_active_node(pattern)
  local res = pilot.read.find({ pattern = pattern })
  if not res or not res.matches then return false, nil end
  for _, m in ipairs(res.matches) do
    if m.active then return true, m.path end
  end
  return false, nil
end

--- Reads the live `X/5` counter rendered on PvpRateTop (more up-to-date than UserDataManager cache
--- right after returning from ContestTotalResult) and reconciles with `pvp_state().remainingChallenges`.
local function read_live_remaining_challenges(pvp)
  local mem_rem = (pvp and pvp.remainingChallenges) or 0
  local l = pilot.read.layout()
  for _, n in ipairs((l and l.nodes) or {}) do
    if n.active and n.name == "ValueText" and type(n.text) == "string" then
      local cur, tot = n.text:match("^(%d+)%s*/%s*(%d+)$")
      if cur and tot and tonumber(tot) <= 10 then
        return tonumber(cur)
      end
    end
  end
  return mem_rem
end

--- Handles an active Contest match (ContestPreparation -> Skip -> AllSkipOverlay -> ContestTotalResult -> RateRewardSheet -> pvp).
local function finish_active_contest_match()
  for _ = 1, 60 do
    local st = pilot.state()
    if st.loading then
      pcall(function() pilot.wait.loading_done(15000) end)
      pilot.sleep(300)
    elseif st.screen == "pvp" then
      if st.layersActive then
        pilot.log("[contest] closing post-match modal on pvp: " .. tostring(st.topLayer))
        pilot.act.sheet_close()
        pilot.sleep(700)
      else
        return true
      end
    elseif st.layersActive and tostring(st.topLayer or ""):find("AllSkipOverlay") then
      pilot.log("[contest] dismissing ContestMatchResultAllSkipOverlay -> BackgroundTap")
      pilot.act.click_path({ path = "Canvas/FullScreen/BackgroundRoot/BackgroundTap" })
      pilot.sleep(1000)
    elseif st.layersActive and tostring(st.topLayer or ""):find("SheetPresenter") then
      pilot.log("[contest] closing foreground sheet: " .. tostring(st.topLayer))
      pilot.act.sheet_close()
      pilot.sleep(900)
      pcall(function() pilot.wait.loading_done(15000) end)
    elseif st.screen == "ContestTotalResult" then
      pilot.log("[contest] ContestTotalResult -> MainButton")
      pilot.act.invoke_callback({ path = "ScreenHeaderFooterCanvas/ContentArea/MainButton" })
      pilot.sleep(1200)
      pcall(function() pilot.wait.loading_done(15000) end)
    elseif st.screen == "ContestPreparation" then
      pilot.log("[contest] ContestPreparation -> ScreenCanvas/ContentArea/ButtonRoot/SkipButton")
      local sr = pilot.act.invoke_callback({ path = "ScreenCanvas/ContentArea/ButtonRoot/SkipButton" })
      local smsg = tostring(sr and sr.message or "")
      if not smsg:find("invoked") then
        pilot.act.click_path({ path = "ScreenCanvas/ContentArea/ButtonRoot/SkipButton" })
      end
      pilot.sleep(1200)
    else
      local bg_ok, bg_path = has_active_node("BackgroundTap")
      local sk_ok, sk_path = has_active_node("/SkipButton")
      if bg_ok and bg_path then
        pilot.log("[contest] tapping active BackgroundTap")
        pilot.act.click_path({ path = bg_path })
        pilot.sleep(900)
      elseif sk_ok and sk_path then
        pilot.log("[contest] skipping fight -> " .. sk_path)
        pilot.act.invoke_callback({ path = sk_path })
        pilot.sleep(900)
      else
        pilot.sleep(700)
      end
    end
  end
  return false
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
    local only_for_mission = cfg.onlyForMission == true
    local raw_max = tonumber(cfg.maxMatches) or 0
    local max_matches_arg = raw_max > 0 and raw_max or nil

    if only_for_mission and daily_contest_mission_done() then
      pilot.log("[contest] Daily contest mission already completed/receivable; skipping.")
      return { skipped = true, reason = "daily_mission_done" }
    end

    local challenged = 0
    local st0 = pilot.state()

    -- If already inside an active Contest match/result screen, finish it cleanly first!
    if st0.screen == "ContestPreparation" or st0.screen == "ContestTotalResult" then
      pilot.log("[contest] resuming active contest screen: " .. tostring(st0.screen))
      if finish_active_contest_match() then
        challenged = challenged + 1
      else
        return { challenged = challenged, warning = "failed to finish active match" }
      end
    elseif st0.screen ~= "pvp" then
      common.goto_screen("pvp")
      pilot.sleep(1000)
    end
    pcall(function() pilot.wait.loading_done(12000) end)
    common.close_modals(3)

    local pvp = pilot.read.pvp_state()
    local remaining = read_live_remaining_challenges(pvp)
    local need_more = max_matches_arg and math.max(0, max_matches_arg - challenged) or remaining
    local target_matches = math.min(remaining, need_more)

    if target_matches <= 0 then
      pilot.log(string.format("[contest] done (challenged=%d, remaining=%d).", challenged, remaining))
      local st_done = pilot.state()
      if st_done.screen == "pvp" and not st_done.loading then
        common.goto_screen("home")
      end
      return { challenged = challenged, remaining = remaining }
    end

    pilot.log(string.format("[contest] remaining=%d, running %d more match(es) (policy=%s)", remaining, target_matches, policy))

    for i = 1, target_matches do
      pvp = pilot.read.pvp_state()
      local rem_now = read_live_remaining_challenges(pvp)
      if rem_now <= 0 then
        pilot.log("[contest] remaining reached 0; stopping.")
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

      pilot.log(string.format("[contest] Match %d/%d (rem=%d) -> challenging rival=%s", i, target_matches, rem_now, target_slot))
      local chal_res = pilot.act.pvp_challenge({ rival = target_slot })
      pilot.log("[contest] pvp_challenge -> " .. tostring(chal_res and chal_res.message))
      pilot.sleep(1000)
      pcall(function() pilot.wait.loading_done(12000) end)

      local started = false
      for _ = 1, 8 do
        local st_pre = pilot.state()
        if st_pre.screen == "ContestPreparation" or st_pre.screen == "ContestTotalResult" then
          started = true
          break
        end
        local start_res = pilot.act.invoke_callback({ path = "MainButton_120px" })
        local smsg = tostring(start_res and start_res.message or "")
        if smsg:find("invoked") or smsg:find("clicked") then
          pilot.log("[contest] battle start -> " .. smsg)
          started = true
          break
        end
        pilot.sleep(600)
      end
      if not started then
        pilot.warn("[contest] failed to start match; aborting loop safely")
        break
      end
      pilot.sleep(1200)
      pcall(function() pilot.wait.loading_done(15000) end)

      if not finish_active_contest_match() then
        pilot.warn("[contest] did not return to pvp screen after match " .. tostring(i))
        break
      end

      challenged = challenged + 1
      pilot.sleep(600)
    end

    local st_end = pilot.state()
    if st_end.screen == "pvp" and not st_end.loading then
      pilot.act.loading_hide()
      common.goto_screen("home")
    end

    local final_rem = read_live_remaining_challenges(pilot.read.pvp_state())
    return { challenged = challenged, remaining = final_rem }
end

return M
