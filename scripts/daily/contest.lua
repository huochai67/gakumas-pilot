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
  local mem_rem = pvp.remainingChallenges
  assert(type(mem_rem) == "number" and math.tointeger(mem_rem) and mem_rem >= 0, "无法核对竞技场剩余次数")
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
  return st.screenState == "ContestPreparation" or st.screenState == "ContestMatchResult"
    or st.screenState == "ContestTotalResult"
end

local slots = { low = true, middle = true, high = true }
local experimental = {
  max_win_rate = true,
  max_expected_points = true,
  max_reward_above_threshold = true,
}

local function integer_in_range(n, lo, hi)
  return type(n) == "number" and math.tointeger(n) and n >= lo and n <= hi
end

local function forecast(pvp, cfg)
  local seed = math.random(0, 0xffffffff)
  local result = pilot.solver.contest_simulate({
    mode = "simulate", snapshot = pvp, seed = seed, samples = cfg.simulationSamples,
  })
  assert(result.mode == "simulate" and result.seed == seed
    and result.samples == cfg.simulationSamples and #result.rivals == #pvp.rivals,
    "竞技场模拟未完整返回，已停止挑战")
  local by_slot = {}
  for _, row in ipairs(result.rivals) do
    assert(slots[row.slot] and not by_slot[row.slot]
      and integer_in_range(row.wins, 0, result.samples), "竞技场模拟结果无效")
    by_slot[row.slot] = row
  end
  return by_slot
end

-- Compare equal-size samples by integer counts. In particular, an exact
-- threshold or expected-points tie must not depend on floating-point rounding.
local function scores(row, cfg)
  local wins, points = row.wins, row.earnedRate
  if cfg.rivalPolicy == "max_win_rate" then return wins, points end
  if cfg.rivalPolicy == "max_expected_points" then return wins * points, wins end
  if wins * 100 >= cfg.minWinRatePercent * cfg.simulationSamples then return points, wins end
end

local function choose_rival(pvp, cfg)
  local policy = cfg.rivalPolicy
  local seen, best = {}, nil
  assert(pvp.rules and #pvp.rivals > 0, "无法读取竞技场规则或对手，请检查游戏桥版本")
  for _, rival in ipairs(pvp.rivals) do
    assert(slots[rival.slot] and not seen[rival.slot], "竞技场对手位置无效或重复")
    seen[rival.slot] = rival
    assert(type(rival.lineupGuard) == "string" and rival.lineupGuard ~= "",
      "无法核对竞技场阵容，请更新 GakumasPilotBridge.dll 并重启游戏")
    if policy == "min_power" and (not best or rival.power < best.power) then best = rival end
  end
  if policy == "min_power" then return best end
  if slots[policy] then return assert(seen[policy], "指定的竞技场对手不可用") end

  local rows = forecast(pvp, cfg)
  local primary, secondary
  -- Iterate the original preview (not worker completion order). Remaining
  -- ties prefer lower power, then the first displayed opponent.
  for _, rival in ipairs(pvp.rivals) do
    local row = rows[rival.slot]
    assert(row and row.power == rival.power and row.earnedRate == rival.earnedRate
      and integer_in_range(row.earnedRate, 0, 2147483647), "模拟结果与竞技场对手不符")
    local a, b = scores(row, cfg)
    if a and (not best or a > primary or (a == primary and
        (b > secondary or (b == secondary and rival.power < best.power)))) then
      best, primary, secondary = rival, a, b
    end
  end
  if best then
    pilot.log(("实验性预测：%s 获胜 %d/%d，获胜积分 %d"):format(
      best.slot, rows[best.slot].wins, cfg.simulationSamples, best.earnedRate))
  end
  return best
end

local function ready_at_top(st)
  return st.screenState == "PvpRateTop" and not st.loading and not st.layersActive and not st.errorSheetActive
end

local function nonempty(value)
  return type(value) == "string" and value ~= ""
end

-- Config rows and rival formations need not be in request order. Index by the
-- actual stage number; keep the original tables, not a second copy of the decks.
local function by_stage(rows, count)
  assert(type(rows) == "table" and #rows == count, "竞技场舞台数量不符")
  local indexed = {}
  for i = 1, count do
    local row = rows[i]
    assert(integer_in_range(row.stage, 1, count) and not indexed[row.stage], "竞技场舞台编号无效或重复")
    indexed[row.stage] = row
  end
  return indexed
end

-- mlua preserves JSON null as lightuserdata, including interior empty seats.
-- The two presenters can omit different amounts of trailing empty padding.
local function empty(seat)
  return seat == nil or type(seat) == "userdata"
end

local function check_lineup(team)
  local populated = false
  for i = 1, #team.slots do
    local seat = team.slots[i]
    if not empty(seat) then
      local main = seat.main
      assert(type(main) == "table" and nonempty(main.characterId) and nonempty(main.idolCardId),
        "竞技场预览缺少角色或偶像卡身份")
      populated = true
    end
  end
  assert(populated, "竞技场预览阵容为空")
end

local function prepare_match(pvp, rival)
  local rules = pvp.rules
  assert(nonempty(rules.appVersion) and nonempty(rules.masterHash) and nonempty(rules.examSettingId),
    "竞技场预览缺少版本或考试设置")
  local count = #rules.stages
  assert(count > 0, "竞技场预览缺少舞台")
  local stages = by_stage(rules.stages, count)
  local own = by_stage(pvp.own.teams, count)
  local opponent = by_stage(rival.teams, count)
  for i, stage in ipairs(stages) do
    assert(integer_in_range(stage.turn, 1, 2147483647) and type(stage.gimmickId) == "string"
      and type(stage.vocal) == "number" and type(stage.dance) == "number" and type(stage.visual) == "number",
      "竞技场预览舞台规则不完整")
    check_lineup(own[i])
    check_lineup(opponent[i])
  end
  return { rules = rules, stages = stages, own = own, rival = opponent }
end

local function same_lineup(team, players)
  local seats = team.slots
  for i = 1, math.max(#seats, #players) do
    local seat, player = seats[i], players[i]
    if empty(seat) then
      if not empty(player) then return false end
    elseif type(player) ~= "table" or player.characterId ~= seat.main.characterId
        or player.idolCardId ~= seat.main.idolCardId then
      return false
    end
  end
  return true
end

local function verify_battle(preview, battle)
  assert(type(battle) == "table" and battle.isHistory == false and battle.isRehearsal == false
    and type(battle.isWin) == "boolean", "未取得本场正式对战结果")
  local rules = preview.rules
  assert(battle.isValidVersion == true and battle.appVersion == rules.appVersion
    and battle.masterHash == rules.masterHash and battle.examSettingId == rules.examSettingId,
    "竞技场结算版本或考试设置与预览不符")
  assert(#battle.stages == #preview.stages, "竞技场结算舞台数量与预览不符")
  for i, stage in ipairs(preview.stages) do
    local match = battle.stages[i]
    assert(match.stage == i and match.limitTurn == stage.turn and match.gimmickId == stage.gimmickId
      and match.vocal == stage.vocal and match.dance == stage.dance and match.visual == stage.visual,
      "竞技场结算舞台规则与预览不符：" .. i)
    assert(same_lineup(preview.own[i], match.own) and same_lineup(preview.rival[i], match.rival),
      "竞技场结算阵容与预览不符：" .. i)
  end
end

local function require_submission(action, result)
  if not ui.requested(result) then
    error(action .. ": " .. tostring(result.status) .. " " .. tostring(result.message or ""), 0)
  end
end

local function match_state()
  local st = pilot.state()
  assert(not st.errorSheetActive, "竞技场出现通信错误，未自动重试")
  return st
end

-- Loading can finish before ButtonRoot accepts input. Never retry challenge or start.
local function transition_sent(action, result)
  if ui.path_not_ready(result) then return nil, action .. "：" .. result.message end
  require_submission(action, result)
  return true
end

-- ContestTotalResult reuses one button for the match report and the rewards.
-- An accepted advance is not permission to press it again on the same page.
local result_button = "ScreenHeaderFooterCanvas/ContentArea/MainButton"
local result_label = result_button .. "/ButtonRoot/Main/Text"

local function result_step()
  local ready, label
  for _, node in ipairs(pilot.read.layout().nodes) do
    if node.active and node.path == result_button then
      ready = node.clickable and node.interactable == true
    elseif node.active and node.path == result_label then
      label = node.text
    end
  end
  if ready and nonempty(label) then return label == "終了" and "rewards" or "report" end
end

-- Each transition is submitted once. Only a verified result may be closed,
-- and only a verified single debit may authorize another challenge.
local function finish_match(preview, before)
  local handled = {}
  local waiting, won
  local finished = ui.wait_until(function()
    local st = match_state()
    if st.loading then return nil end
    if st.layersActive then
      local dismissed, reason = dialog.dismiss_rewards()
      assert(dismissed, reason or "竞技场弹窗未关闭：" .. tostring(st.topLayer))
      return nil
    end
    if won ~= nil and ready_at_top(st) then return true end
    local screen = st.screenState
    if handled[screen] then return nil end
    if screen == "ContestPreparation" then
      local path = "ScreenCanvas/ContentArea/ButtonRoot/SkipButton"
      local res = pilot.act.invoke_callback({ path = path, expectedLayer = "(none)" })
      if res.status == "unavailable" and res.message == "no wired callback on SkipButton" then
        local _, click = ui.click(path, "(none)")
        res = click
      end
      handled[screen], waiting = transition_sent("跳过准备", res)
    elseif screen == "ContestMatchResult" then
      for _, name in ipairs({ "BackgroundTap", "SkipButton" }) do
        local node = ui.wait_for(name, 0)
        if node then
          local _, res = ui.click(node.path, "(none)")
          handled[screen], waiting = transition_sent("跳过舞台结算", res)
          break
        end
      end
    elseif screen == "ContestTotalResult" then
      local step = result_step()
      if not step or handled[step] then return nil end
      local battle = pilot.read.pvp_state({ includeResult = true }).battle
      verify_battle(preview, battle)
      assert(won == nil or won == battle.isWin, "竞技场结算结果已变化")
      local current = match_state()
      assert(current.screenState == screen and not current.loading and not current.layersActive, "竞技场结算页面已变化")
      local res = pilot.act.invoke_callback({ path = result_button, expectedLayer = "(none)" })
      handled[step], waiting = transition_sent("推进竞技场结算", res)
      if handled[step] then
        won = battle.isWin
        return step == "rewards"
      end
    end
  end, 60000, "contest result")
  assert(finished, "等待竞技场结算超时" .. (waiting and "：" .. waiting or ""))
  local closed, reason = dialog.wait_result(function(s)
    assert(not s.errorSheetActive, "竞技场结算后出现通信错误，未自动重试")
    return ready_at_top(s)
  end, 15000)
  assert(closed, reason or "结算后未回到 PvpRateTop")
  local expected = before - 1
  assert(ui.wait_until(function()
    if ready_at_top(match_state()) then
      local remaining = read_live_remaining_challenges(pilot.read.pvp_state())
      assert(remaining >= expected, "竞技场剩余次数扣减超过一次")
      return remaining == expected
    end
  end, 5000, "contest challenge count"), "未核实竞技场剩余次数扣减一次")
  return expected, won
end

local function play_match(progress, pvp, rival, before)
  local preview = prepare_match(pvp, rival)
  local quote = { rival = rival.slot, lineupGuard = rival.lineupGuard }
  progress.status = "not_started"
  assert(ready_at_top(match_state()), "已离开竞技场对手页面")
  require_submission("pvp_challenge", pilot.act.pvp_challenge(quote))
  assert(ui.wait_until(function()
    local st = match_state()
    if st.loading then return nil end
    assert(not st.layersActive, "竞技场确认被弹窗遮挡：" .. tostring(st.topLayer))
    return st.screenState == "PvpRateBattleConfirm"
  end, 10000, "contest confirmation"), "等待竞技场确认超时")
  -- Mark the debit as uncertain *before* dispatch: a transport exception
  -- doesn't tell us whether the game executed the guarded request.
  progress.status = "unverified"
  require_submission("pvp_start", pilot.act.pvp_start(quote))
  assert(ui.wait_until(function() return in_match(match_state()) end, 15000, "active contest"),
    "等待竞技场入场超时")
  local remaining, won = finish_match(preview, before)
  progress.challenged = progress.challenged + 1
  if won then progress.wins = progress.wins + 1 end
  progress.status = "interrupted"
  return remaining
end

local M = {
  id = "daily.contest",
  name = "竞技场 (Contest)",
  description = "按战力、固定位置或实验性模拟选择对手，自动挑战并核对结果",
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
        { value = "max_win_rate", label = "最高胜率（实验）" },
        { value = "max_expected_points", label = "最高期望获胜积分（实验）" },
        { value = "max_reward_above_threshold", label = "胜率达标后选获胜积分最高的对手（实验）" },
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
    {
      key = "allowExperimentalPredictions",
      label = "允许按实验性预测自动挑战",
      type = "boolean",
      section = "实验性预测",
      description = "模拟与实战可能不一致。期望获胜积分为胜率 × 获胜积分，不计败场损失。关闭时实验策略将跳过挑战。",
      default = false,
    },
    {
      key = "minWinRatePercent",
      label = "最低胜率 (%)",
      type = "integer",
      section = "实验性预测",
      description = "仅用于胜率达标策略，包含等于该值。无人达标则停止挑战。",
      default = 80,
      min = 0,
      max = 100,
      step = 1,
    },
    {
      key = "simulationSamples",
      label = "每位对手的模拟场次",
      type = "integer",
      section = "实验性预测",
      default = 128,
      min = 2,
      max = 65536,
      step = 1,
    },
  },
}

local function run(ctx, progress)
  local args = (ctx and ctx.args) or {}
  local cfg = pilot.config.from_schema(M.id, M.configSchema, args)
  local policy = cfg.rivalPolicy
  assert(policy == "min_power" or slots[policy] or experimental[policy], "未知的竞技场对手策略")
  if experimental[policy] then
    if cfg.allowExperimentalPredictions ~= true then
      pilot.warn("尚未允许按实验性预测自动挑战，已跳过竞技场")
      return { ok = true, skipped = true, challenged = 0, reason = "predictions_disabled" }
    end
    assert(integer_in_range(cfg.simulationSamples, 2, 65536), "模拟场次须为 2 至 65536 的整数")
    if policy == "max_reward_above_threshold" then
      assert(integer_in_range(cfg.minWinRatePercent, 0, 100), "最低胜率须为 0 至 100 的整数")
    end
  end
  local limit = cfg.maxMatches
  assert(integer_in_range(limit, 0, 10), "单次最多挑战场次须为 0 至 10 的整数")
  local _, pending = nav.prepare_daily()
  if pending then return pending end
  if cfg.onlyForMission and mission.daily_done(contest_mission) then
    return { ok = true, skipped = true, challenged = 0, reason = "daily_mission_done" }
  end

  assert(ready_at_top(nav.goto_screen("PvpRateTop")), "竞技场页面尚未就绪")
  local remaining = read_live_remaining_challenges(pilot.read.pvp_state())
  local target = limit > 0 and math.min(remaining, limit) or remaining
  local reason
  for _ = 1, target do
    assert(ready_at_top(pilot.state()), "竞技场页面已变化")
    local pvp = pilot.read.pvp_state({ includeLineups = true })
    local available = read_live_remaining_challenges(pvp)
    remaining = available
    if available <= 0 then break end
    local rival = choose_rival(pvp, cfg)
    if not rival then
      reason = "below_min_win_rate"
      pilot.log("没有对手达到最低胜率，停止挑战")
      break
    end
    remaining = play_match(progress, pvp, rival, available)
    if cfg.onlyForMission and mission.daily_done(contest_mission) then break end
  end

  if args.returnHomeAfter ~= false and ready_at_top(pilot.state()) then nav.goto_screen("home") end
  return { ok = true, challenged = progress.challenged, wins = progress.wins, remaining = remaining, reason = reason }
end

M.run = function(ctx)
  local progress = { challenged = 0, wins = 0 }
  local ok, result = pcall(run, ctx, progress)
  if ok then return result end
  if not progress.status then error(result, 0) end
  pilot.wait.change(0) -- Preserve cancellation, including cancellation during dispatch.
  progress.ok = false
  progress.requiresHandoff = true
  progress.reason = tostring(result)
  pilot.warn("竞技场已停止，请手动核实，不会重复提交：" .. progress.reason)
  return progress
end

return M
