local pilot = require("pilot")
local nav = require("lib.nav")
local effort = require("lib.solver_effort")
local ui = require("lib.ui")
local characters = require("lib.characters")("", "请选择角色")
table.insert(characters, 2, { value = "all", label = "全角色" })

local M = {
  id = "events.tower",
  name = "偶像之路",
  description = "从最低的未满 3 星楼层开始，自动组卡挑战。全角色模式下，当前角色挑战结束后自动换人。",
  configSchema = {
    { key = "characterId", type = "select", label = "挑战角色", default = "", options = characters,
      description = "游戏自动组卡会替换当前编队，原编队不会保留。" },
    { key = "maxFloors", type = "integer", label = "单次最多挑战层数（全角色合计，0 表示不限）",
      default = 0, min = 0, step = 1 },
    { key = "autoRetire", type = "boolean", label = "首回合预计无法增加星数时自动弃考", default = true,
      description = "预测可能有误。弃考会清除本场进度，当天不再挑战该层。全角色模式会继续下一位。" },
    effort.preference,
    effort.budget,
  },
}

local RANKING = "ProducerRankingProduceUpdatedScoreOverlayPresenter"
local NAV_OPTIONS = { recoverError = true, timeoutMs = 30000 }

local function integer(n)
  return type(n) == "number" and math.tointeger(n)
end

-- Never assume list order, or skip an unobserved/locked floor.
function M.plan(stage, attempted)
  assert(integer(stage.total) and stage.total > 0, "楼层总数未知")
  local byFloor = {}
  for _, row in ipairs(stage.floors) do
    local n = integer(row.floor)
    assert(n and n > 0 and n <= stage.total and not byFloor[n]
      and integer(row.clearRank) and row.clearRank >= 0 and row.clearRank <= 3, "楼层记录无效")
    byFloor[n] = row
  end
  local skipped
  for n = 1, stage.total do
    local row = assert(byFloor[n], "缺少第 " .. n .. " 层记录")
    if row.clearRank < 3 then
      if attempted and attempted[tostring(n)] then
        -- A cleared floor can be skipped without bypassing a progression gate.
        if row.clearRank == 0 then return { reason = "already_attempted", floor = n } end
        skipped = skipped or n
      else
        if row.available ~= true then return { reason = "locked", floor = n } end
        return { floor = n, clearRank = row.clearRank }
      end
    end
  end
  if skipped then return { reason = "already_attempted", floor = skipped } end
  return { reason = "complete" }
end

local function send(s, op, params, onRejected)
  local p = params or {}
  p.op, p.phase, p.towerId, p.characterId = op, s.phase, s.towerId, s.characterId
  p.floor, p.guard, p.accountDay = s.floor, s.guard, s.accountDay
  if s.layer ~= "" then p.expectedLayer = s.layer end
  local ok, reply = pcall(pilot.act.tower_action, p)
  if ok and ui.requested(reply) then return end
  if ok and (reply.status == "blocked" or reply.status == "unavailable") then
    if onRejected then onRejected() end
  else
    -- Delivery may have happened. Record the foreground, never replay the input.
    pilot.wait.change(0)
    local observed, live = pcall(pilot.read.tower_state, { characterId = s.characterId })
    if observed then pilot.warn("操作结果不确定，当前界面 " .. tostring(live.phase)) end
    if not ok then error(reply, 0) end
  end
  error(op .. " 未确认：" .. tostring(reply.message))
end

local function report(task, phase, ex)
  local row = task.summary
  row.phase, row.floor, row.prediction = phase, task.floor, task.prediction
  row.turn, row.turns = ex and ex.currentTurn, ex and ex.limitTurn
  row.liveScore = ex and ex.score
  if pilot.progress then pilot.progress(task.batch) end
end

local function await(task, what, predicate, allowUnavailable, timeout)
  return assert(ui.wait_until(function()
    local s = pilot.read.tower_state({ characterId = task.characterId })
    if s.phase == "waiting" then return end
    assert(s.characterId == task.characterId and type(s.accountDay) == "string" and s.accountDay ~= "",
      "无法确认角色或游戏日期")
    assert(not task.day or s.accountDay == task.day, "账号或游戏日期已改变，停止爬塔")
    if s.phase == "blocked" then error("未处理的弹窗：" .. tostring(s.layer)) end
    assert(s.phase ~= "unfinished", "已有未结束的偶像之路考试，请先手动处理")
    assert(s.phase ~= "wrong_character", "当前楼层与目标角色不符，已停止爬塔")
    if allowUnavailable and s.phase == "unavailable" then return s end
    assert(s.phase ~= "unavailable" and s.phase ~= "ambiguous",
      "无法唯一选择已解锁的目标角色：" .. s.phase)
    if s.phase ~= "home" then
      assert(type(s.towerId) == "string" and s.towerId ~= "" and (not task.tower or task.tower == s.towerId),
        "偶像之路目标已改变")
      if s.phase ~= "stage" and s.phase ~= "top" then
        assert(task.floor and s.floor == task.floor, "非本次挑战的楼层或考试，请手动处理")
      end
    end
    if predicate(s) then return s end
  end, timeout or 30000, what), "未确认" .. what .. "，停止且不重复操作")
end

local recover_result
local function enter_tower(task)
  -- A previous run can leave a different idol's stage list in the foreground.
  -- Only reset navigation at startup, never during an exam or its settlement.
  local st = assert(ui.wait_until(function()
    local current = pilot.state()
    if current.errorSheetActive then return current end
    if not current.loading then return current end
  end, 15000, "启动界面加载完成"), "游戏仍在加载，未开始爬塔")
  if (st.screenState or st.screen) == "TowerResult" and not task.day then
    assert(not st.errorSheetActive and not st.advActive and (not st.layersActive or st.topLayer == RANKING),
      "请先处理结算页上的未知弹窗")
    st = recover_result(task)
  end
  assert(not st.layersActive and not st.errorSheetActive and not st.advActive,
    "请先处理当前弹窗或剧情，再开始爬塔")
  local screen = st.screenState or st.screen
  assert(screen == "HomeTop" or screen == "TowerTop" or screen == "TowerStage" or screen == "home",
    "请从主页、偶像之路选人页或楼层列表启动，当前界面：" .. tostring(screen))

  nav.goto_screen("home", NAV_OPTIONS)
  local home = await(task, "游戏主页", function(s) return s.phase == "home" end)
  task.day = home.accountDay
  nav.goto_screen("TowerTop", NAV_OPTIONS)
  local top = await(task, "选人界面", function(s) return s.phase == "top" and s.ready end, task.batch.characterId == "all")
  if top.phase == "unavailable" then return nil end
  task.tower = top.towerId
  send(top, "choose")
  return await(task, "角色楼层列表", function(s)
    return s.phase == "stage" and s.data.inProgress ~= true
  end)
end

local function prepare(task, stage)
  local function prepare_action(s, op, number)
    send(s, op, { number = number, expectedClearRank = task.clearRank })
  end
  prepare_action(stage, "open", task.floor)
  local battle = await(task, "组卡界面", function(s)
    return s.phase == "battle" and s.data.canAuto
  end)
  prepare_action(battle, "auto")
  local function formation_ready(s)
    if s.phase ~= "formation" then return end
    assert(s.layer == "TowerAutoConfirmSheetPresenter", "自动组卡弹窗已改变")
    return type(s.guard) == "string" and s.guard ~= "" and s.ready
  end
  local formation = await(task, "自动组卡确认", function(s)
    return (s.phase == "auto_prompt" and s.ready) or formation_ready(s)
  end)
  if formation.phase == "auto_prompt" then
    assert(formation.layer == "SimpleSheetPresenter" and formation.guard ~= "", "自动组卡确认已改变")
    prepare_action(formation, "confirm_auto")
    formation = await(task, "完整的游戏自动组卡结果", formation_ready)
  end
  prepare_action(formation, "close_formation")
  return await(task, "组卡结果已生效", function(s)
    return s.phase == "battle" and s.guard == formation.guard and s.data.canStart
  end)
end

-- Extra triggers can prevent a star even when the rank suffices. Only a
-- missed required placement proves that the forecast cannot add a star.
function M.predict(ex, decision, clearRank)
  if clearRank == nil then clearRank = 0 end
  if not integer(clearRank) or clearRank < 0 or clearRank >= 3 then return end
  local target = clearRank + 1
  local info, turns = ex.opponents, integer(ex.limitTurn)
  local score, border = integer(decision.expectedScore), integer(ex.clearBorder)
  if ex.currentTurn ~= 1 or ex.examCardPlayCount ~= 0 or decision.mode ~= "open-gnrpa"
    or decision.seedLocked ~= true or not score or score < 0 or not turns or turns < 1
    or type(info) ~= "table" or info.isStaticNpcScore ~= false
    or type(info.npcs) ~= "table" or type(info.ranks) ~= "table"
    or not border or border < 1 or border > #info.npcs then return end
  local rules = {}
  for _, rule in ipairs(info.ranks) do
    local stars, place = integer(rule.rank), integer(rule.examBattleRank)
    if not stars or stars < 1 or stars > 3 or rules[stars] or type(rule.conditions) ~= "table"
      or not place or place < 1 or place > #info.npcs then return end
    rules[stars] = rule
  end
  if not rules[1] or rules[1].examBattleRank ~= border or next(rules[1].conditions) ~= nil
    or not rules[target] then return end
  for stars = 2, 3 do
    local rule, lower = rules[stars], rules[stars - 1]
    if rule and (not lower or rule.examBattleRank > lower.examBattleRank) then return end
  end
  local required = rules[target].examBattleRank

  local scores, seen, rank = {}, {}, 1
  for _, npc in ipairs(info.npcs) do
    if not integer(npc.number) or seen[npc.number] or npc.currentScore ~= 0
      or type(npc.scoreList) ~= "table" or #npc.scoreList ~= turns then return end
    seen[npc.number] = true
    local total = 0
    for i = 1, turns do
      local delta = integer(npc.scoreList[i])
      if not delta or delta < 0 then return end
      total = total + delta
    end
    if total == score then return end -- tie-breaking is not established
    if total > score then rank = rank + 1 end
    scores[#scores+1] = total
  end
  table.sort(scores, function(a, b) return a > b end)
  return { expectedScore = score, expectedRank = rank, passingRank = border, predictedWin = rank <= border,
    clearRank = clearRank, targetStars = target, requiredRank = required, canImprove = rank <= required,
    opponentScore = scores[required], opponentScores = scores }
end

local function retire(task, opening)
  report(task, "retiring", opening.data)
  send(opening, "request_retire", { opening = opening.opening })
  local prompt = await(task, "本场弃考确认", function(s)
    assert(s.phase == "exam" or s.phase == "retire_confirm", "弃考确认界面已改变")
    assert(s.opening == opening.opening, "弃考前考试局面已改变")
    if s.phase == "retire_confirm" then
      assert(s.layer == "SimpleSheetPresenter" and type(s.guard) == "string" and s.guard ~= "",
        "无法确认弃考弹窗")
      return s.ready
    end
  end)
  send(prompt, "confirm_retire", { opening = opening.opening })
  await(task, "弃考并返回原角色楼层列表", function(s)
    if s.phase ~= "stage" or s.data.inProgress ~= false or not integer(s.data.lastFloor) then return end
    assert(s.data.lastFloor == task.floor and s.data.retired == true, "弃考结算与本次挑战不符")
    for _, row in ipairs(s.data.floors) do
      if row.floor == task.floor then return row.clearRank == task.clearRank end
    end
  end)
end

local function solve(task, s, opening)
  local ex = s.data
  local decision = pilot.solver.exam_session_step(ex, task.solveOpts)
  assert(decision.mode == "open-gnrpa", "Open-GNRPA 求解失败，已停止："
    .. tostring(decision.raw and decision.raw.fallbackReason or decision.source))
  if opening then
    task.prediction = M.predict(ex, decision, task.clearRank)
    local forecast = task.prediction
    if forecast then
      pilot.log(string.format("第 %d 层已有 %d 星，预计 %d 分、第 %d 名，%d 星需进前 %d 名（对手 %d 分）",
        task.floor, task.clearRank, forecast.expectedScore, forecast.expectedRank,
        forecast.targetStars, forecast.requiredRank, forecast.opponentScore))
      if task.autoRetire and not forecast.canImprove then
        if s.layer == "" and type(s.opening) == "string" and s.opening ~= "" then
          retire(task, s)
          return "retired"
        end
        pilot.warn("无法确认本场首回合状态，继续考试。请检查游戏桥版本。")
      end
    else
      pilot.log("本层无法可靠预判，等待游戏结算")
    end
  end
  report(task, "exam", ex)
  local action = decision.action
  local op, arg = action[1], action[2]
  if op == "play" then
    local card = integer(arg) and arg >= 0 and ex.hand[arg + 1]
    assert(card and type(card.guid) == "string" and card.guid ~= "", "无效的手牌位置")
    send(s, op, { index = arg, cardGuid = card.guid })
  elseif op == "select" then
    local sel = ex.selectOverlay
    assert(sel and sel.active and sel.selectorId and type(arg) == "table", "选牌框已改变")
    if next(arg) == nil then
      assert(sel.min == 0, "必选卡牌时不能跳过")
      send(s, "skip_select", { selectorId = sel.selectorId })
    else
      send(s, op, { selectorId = sel.selectorId, indices = arg })
    end
  elseif op == "end" then
    send(s, op)
  else
    error("无法执行考试动作：" .. tostring(op))
  end
  return op
end

local function exam(task)
  pilot.solver.exam_session_reset()
  task.prediction = nil
  local pending, endTurn, confirmed
  for _ = 1, 300 do
    local s = await(task, "考试推进或结算", function(st)
      if st.phase == "result" or st.phase == "ranking_update"
          or st.phase == "score" or st.phase == "rank" then return true end
      if st.phase == "turn_confirm" then
        assert(endTurn and st.guard == tostring(endTurn) and st.layer == "ExamTurnEndConfirmSheetPresenter",
          "非本次结束回合确认")
        return not confirmed and st.ready
      end
      if st.phase ~= "exam" or not st.ready or st.guard == pending then return end
      local ex = st.data
      local selecting = ex.selectOverlay and ex.selectOverlay.active
      return ex.active and ex.isInitialized and (selecting or
        (st.layer == "" and ex.isInProgress and not ex.isBusy and not ex.isCommandPlaying
          and ex.currentTurn > 0 and (#ex.hand > 0 or ex.isShowTurnEndButton)))
    end)
    if s.phase == "turn_confirm" then
      send(s, "confirm_end")
      confirmed = true
    elseif s.phase == "exam" then
      local op = solve(task, s, not pending)
      if op == "retired" then return {phase = "retired"} end
      pending, endTurn, confirmed = s.guard, op == "end" and s.data.currentTurn, false
    else
      return s
    end
  end
  error("考试动作超过上限，已停止")
end

local function settle(task, result)
  local receipt = result.data
  assert(type(result.guard) == "string" and result.guard ~= ""
    and type(receipt.isWin) == "boolean" and integer(receipt.clearRank) and integer(receipt.score),
    "考试结算数据不完整")
  local win = receipt.isWin and receipt.clearRank > 0
  local function exited(s)
    if s.phase == "stage" and s.data.inProgress == true then return false end
    if not win then return s.phase == "stage" or s.phase == "top" or s.phase == "home" end
    if s.phase ~= "stage" then return false end
    for _, row in ipairs(s.data.floors) do
      if row.floor == task.floor then return row.clearRank == math.max(task.clearRank, receipt.clearRank) end
    end
  end
  local sent = {}
  -- Each of score, ranking update and rank may appear once. A closing
  -- presenter can remain visible, so wait for progression without replay.
  for _ = 1, 4 do
    local view = await(task, "本层结算按钮就绪或楼层刷新", function(s)
      if exited(s) then return true end
      if s.phase ~= "score" and s.phase ~= "rank" and s.phase ~= "ranking_update" then return end
      assert(s.guard == result.guard, "考试结算已改变")
      if s.phase == "ranking_update" then
        assert(s.layer == RANKING and integer(s.rankingId) and s.rankingId ~= 0
          and (not sent.ranking_update or sent.ranking_update == s.rankingId), "排名更新弹窗已改变")
      end
      return s.ready and not sent[s.phase] and not (s.phase == "score" and sent.rank)
    end, false, 60000)
    if exited(view) then return view, win, receipt.score end
    if view.phase == "ranking_update" then
      send(view, "close_ranking", { rankingId = view.rankingId })
      sent.ranking_update = view.rankingId
    else
      send(view, "confirm_" .. view.phase)
      sent[view.phase] = true
    end
  end
  error("未确认退出本层结算")
end

recover_result = function(task)
  local result = assert(ui.wait_until(function()
    local s = pilot.read.tower_state({characterId = ""})
    if s.phase ~= "waiting" then return s end
  end, 15000, "上次爬塔结算"), "无法识别上次爬塔结算，请手动处理")
  assert((result.phase == "result" or result.phase == "score" or result.phase == "rank"
      or result.phase == "ranking_update") and integer(result.floor) and result.floor > 0
      and type(result.characterId) == "string" and result.characterId ~= ""
      and type(result.accountDay) == "string" and result.accountDay ~= ""
      and type(result.towerId) == "string" and result.towerId ~= "", "无法核对上次爬塔结算")
  local key = result.accountDay .. "/" .. result.characterId .. "/" .. result.towerId
  local attempts = pilot.config.read(M.id .. ".attempts") or {}
  local previous = attempts[key] and attempts[key][tostring(result.floor)]
  assert(previous == true or previous == 1 or previous == 2,
    "未找到当天该角色和楼层的挑战记录，请手动处理结算")
  pilot.log("继续处理上次爬塔结算：" .. result.characterId .. " 第 " .. result.floor .. " 层")
  settle({day = result.accountDay, characterId = result.characterId,
    tower = result.towerId, floor = result.floor, clearRank = previous == true and 0 or previous}, result)
  task.day = result.accountDay
  return pilot.state()
end

local function observe_stage(summary, stage)
  local completed, stars = 0, 0
  for _, row in ipairs(stage.data.floors) do
    if row.clearRank > 0 then completed = completed + 1 end
    stars = stars + row.clearRank
  end
  summary.completed, summary.total, summary.stars = completed, stage.data.total, stars
end

local function climb(task, chosen, stage)
  local summary, batch = task.summary, task.batch
  if not stage then
    summary.reason = "unavailable"
    pilot.log(chosen.label .. " 暂不可选，已跳过")
    return summary
  end
  local ns = M.id .. ".attempts"
  local history = pilot.config.read(ns) or {}
  local key = task.day .. "/" .. task.characterId .. "/" .. task.tower
  local attempted = history[key] or {}

  for _ = 1, stage.data.total + 1 do
    observe_stage(summary, stage)
    local plan = M.plan(stage.data, attempted)
    if plan.reason then
      summary.reason, summary.floor = plan.reason, task.floor or plan.floor
      if plan.reason == "complete" then pilot.log(chosen.label .. " 所有楼层均已 3 星")
      elseif plan.reason == "already_attempted" then pilot.warn("第 " .. plan.floor .. " 层今日已提交过挑战，不再重试")
      else pilot.log("第 " .. plan.floor .. " 层尚不可挑战") end
      return summary
    end
    assert(not task.floor or plan.floor > task.floor, "下一层进度异常，已停止")
    if batch.limit > 0 and batch.attempts >= batch.limit then
      summary.reason, summary.nextFloor = "limit", plan.floor
      return summary
    end
    if not task.floor then pilot.solver.require_master() end
    task.floor, task.clearRank, task.prediction = plan.floor, plan.clearRank, nil
    summary.score = nil
    report(task, "preparing")
    pilot.log(chosen.label .. " 第 " .. task.floor .. " 层，使用游戏自动组卡")
    local battle = prepare(task, stage)
    -- Persist before dispatch. A lost reply or cancelled run must not cause
    -- a second attempt with the same daily seed on restart.
    -- Keep the previous best for interrupted replay settlements. Legacy true
    -- entries always denote a first-clear attempt.
    attempted[tostring(task.floor)] = task.clearRank > 0 and task.clearRank or true
    history[key] = attempted
    pilot.config.save(ns, history)
    send(battle, "start", { expectedClearRank = task.clearRank }, function()
      attempted[tostring(task.floor)] = nil
      if not next(attempted) then history[key] = nil end
      if next(history) then pilot.config.save(ns, history) else pilot.config.delete(ns) end
    end)
    batch.attempts = batch.attempts + 1
    summary.attempts = summary.attempts + 1
    report(task, "starting")
    local result = exam(task)
    if result.phase == "retired" then
      summary.reason, summary.status, summary.floor = "retired", "retired", task.floor
      summary.score, summary.prediction = nil, task.prediction
      pilot.record_exam_result({ source = "tower_retired", phase = "tower", towerId = task.tower,
        floor = task.floor, prediction = task.prediction, retired = true })
      pilot.warn("第 " .. task.floor .. " 层预计无法增加星数，已弃考并返回楼层列表，今天不再挑战该层")
      return summary
    end
    report(task, "settling", result.data)
    pilot.record_exam_result({ source = "tower_result", phase = "tower", towerId = task.tower,
      floor = task.floor, score = result.data.score, prediction = task.prediction, result = result.data })
    local win, score
    stage, win, score = settle(task, result)
    summary.floor, summary.score, summary.prediction = task.floor, score, task.prediction
    if not win then
      pilot.warn("第 " .. task.floor .. " 层未通过，得分 " .. score .. "，已退出，不再重试")
      summary.ok, summary.reason = false, "defeat"
      return summary
    end
    summary.cleared = summary.cleared + 1
    batch.cleared = batch.cleared + 1
    pilot.log(string.format("第 %d 层已通过，得分 %d，最佳星数 %d → %d",
      task.floor, score, task.clearRank, math.max(task.clearRank, result.data.clearRank)))
  end
  error("超出楼层总数，已停止")
end

function M.run(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
  local queue = {}
  for _, c in ipairs(characters) do
    if c.value ~= "" and c.value ~= "all" and (cfg.characterId == "all" or c.value == cfg.characterId) then
      queue[#queue + 1] = c
    end
  end
  assert(#queue > 0, "请先在「偶像之路」选择挑战角色")
  local limit = integer(cfg.maxFloors)
  assert(limit and limit >= 0, "单次最多挑战层数须为非负整数")
  local solveOpts = effort.options(cfg, "tower", ctx and ctx.args)
  solveOpts.useDrinks = false
  assert(cfg.autoRetire ~= true or pilot.tower_retire_allowed == true,
    "本次未授权自动弃考，请在新版桌面端确认，或使用 CLI 的 --confirm-danger")

  local batch = { characterId = cfg.characterId, count = #queue, limit = limit, attempts = 0,
    cleared = 0, results = {}, ok = true }
  local day
  for index, chosen in ipairs(queue) do
    local row = { characterId = chosen.value, cleared = 0, attempts = 0, ok = true }
    batch.results[index] = row
    local task = { characterId = chosen.value, solveOpts = solveOpts, autoRetire = cfg.autoRetire == true,
      day = day, summary = row, batch = batch }
    report(task, "selecting")
    local stage = enter_tower(task)
    day = task.day
    -- Only verified terminal outcomes may advance the queue. Rejections,
    -- cancellation and uncertain deliveries propagate out of the entire run.
    climb(task, chosen, stage)
    row.phase, row.turn, row.turns, row.liveScore = "finished", nil, nil, nil
    if cfg.characterId ~= "all" then return row end
    if limit > 0 and batch.attempts >= limit then
      batch.reason = "limit"
      break
    end
  end
  batch.reason = batch.reason or "finished"
  pilot.log(string.format("全角色爬塔结束，已处理 %d/%d 位，挑战 %d 层，通过 %d 层",
    #batch.results, batch.count, batch.attempts, batch.cleared))
  return batch
end

return M
