# 原生求解器接口（`pilot.solver.*`）

[← 返回总览](./README.md)

`pilot.solver` 将 `pilot-core` 内嵌的原生 Rust 求解器暴露给 Lua 5.4 脚本，覆盖**考试出牌搜索**（Open-GNRPA / Seedlock / ISMCTS）、**思考强度校准**、**培育牌组与商店决策**（`engine-deck` v2）、**回忆卡编成评估**与**竞技场胜率模拟 / 编队优化**（`engine-contest`）。

---

## 全部方法速查

所有方法均注册于 `crates/pilot-lua/src/host.rs`（共 11 个）：

| 方法 | 分类 | 调用方式 | 离线 `eval` | `.gkmp` 依赖 | 用途 |
| --- | --- | --- | :---: | :---: | --- |
| `pilot.solver.require_master()` | 规则包校验 | 异步 | 仅在线 | 必需 | 懒加载并校验本地 `.gkmp` 规则包可用 |
| `pilot.solver.effort_estimate(req)` | 考试思考强度 | 同步 | 离线 & 在线 | 不需要 | 只读估算指定思考强度与考试阶段的搜索预算 |
| `pilot.solver.exam_session_reset()` | 考试出牌（会话） | 同步 | 仅在线 | 不需要 | 重置有状态考试求解会话及考试轨迹捕获缓冲 |
| `pilot.solver.exam_session_info()` | 考试出牌（会话） | 同步 | 仅在线 | 不需要 | 非阻塞读取当前考试会话摘要（`ExamSessionSummary`） |
| `pilot.solver.exam_session_step(examState, opts?)` | 考试出牌（会话） | 异步 | 仅在线 | 推荐（缺失自动降级） | 基于已读取的 `examState` 执行有状态单步求解与计划复用 |
| `pilot.solver.solve_live_exam(opts?)` | 考试出牌（会话） | 异步 | 仅在线 | 推荐（缺失自动降级） | 自动读取实时 `exam_state` 并调用 `exam_session_step`（不执行出牌） |
| `pilot.solver.solve_exam(req)` | 考试出牌（无状态） | 异步 | 仅在线 | 必需 | 无状态单步求解（支持 `openingJson` 或 `obs` + `loadout`） |
| `pilot.solver.choose_card(req)` | 培育牌组决策 | 异步 | 仅在线 | 必需 | 评估技能卡奖励菜单，决策拿取、跳过（Skip）或重抽（Reroll） |
| `pilot.solver.choose_deck_mutation(req)` | 培育牌组决策 | 异步 | 仅在线 | 必需 | 统一评估奖励、强化、删卡、换卡、改造与商店购买/刷新 |
| `pilot.solver.evaluate_memory_loadouts(req)` | 回忆卡编成 | 异步 | 离线 & 在线 | 必需 | 评估多套回忆卡编成（或自动预筛回忆库并生成候选组合） |
| `pilot.solver.contest_simulate(req)` | 竞技场模拟 | 异步 | 离线 & 在线 | 必需（v4 且哈希一致） | 竞技场胜率估算、单局推演、战报回放/预测/校验与编队搜索 |

---

## 离线与在线可用性、规则包依赖与轨迹记录

### 1. 运行环境差异

`pilot-lua` 区分三种 Lua 虚拟机环境：

| 运行环境 | `pilot.solver` 可用范围 | 说明 |
| --- | --- | --- |
| **脚本发现**（`discover_manifests`） | **无**（`pilot.solver == nil`） | 仅构造基础沙箱 `local_vm`，模块顶层加载时禁止调用任何求解器或游戏接口 |
| **离线求值**（`gkpilot eval ... --snapshot <file>`） | 仅 `shared_solvers`（3 个方法） | 仅注入 `effort_estimate`、`contest_simulate`、`evaluate_memory_loadouts`，同时注入全局变量 `snapshot`；不连接游戏桥、不写配置、不创建轨迹目录 |
| **在线任务 / 实时求值**（`gkpilot run`、在线 `eval`、GUI 任务） | 全部 11 个方法 | 在 `shared_solvers` 基础上额外注册 8 个有状态/在线求解方法 |

**离线取消与任务绑定**：
- `effort_estimate` 为纯只读同步调用，不会占用引擎任务槽。
- 离线环境下首次调用异步求解器（`contest_simulate` 或 `evaluate_memory_loadouts`）时，宿主会自动以 `"offline"` 名称占用本地任务槽（`begin_local_task("offline")`）并将任务守卫挂载到当前 Lua VM；即使脚本使用 `pcall` 捕获了求解错误，若任务已被取消，`eval_offline` 仍会返回 `CANCELLED`。
- 所有异步求解器均在 `tokio::task::spawn_blocking` 线程池中运行，并在执行前后检查取消标记；`choose_card`、`choose_deck_mutation` 与 `evaluate_memory_loadouts` 统一由 `run_deck_worker` 施加 **10 秒外层硬超时**（内部求解器自带更短的截止预算）。

### 2. `.gkmp` 规则包与思考强度校准文件

- **规则包路径与懒加载**：默认路径为 `data/master.gkmp`（伴随元数据 `data/master.gkmp.meta.json`）。引擎启动后台任务时若磁盘已有缓存会尝试预加载；调用依赖 Master 的求解器时也会通过 `ensure_master_loaded()` 自动冷加载。若文件缺失、校验和不匹配或版本不兼容，请连接游戏后执行 `gkpilot master-sync`（或 `gkpilot master-sync --force`）。
- **竞技场严格版本校验**：普通培育与考试求解器可兼容旧版 `.gkmp`，但 `contest_simulate` 强制要求：
  1. `dumpVersion == 4`（包含完整必需表及 5 张 Pilot 扩展表：`ProduceStepAuditionDifficulty`、`ProduceCustomizeItem`、`ProduceExamAutoEvaluation`、`ProduceExamAutoGrowEffectEvaluation`、`ProduceExamAutoResourceEvaluation`）；
  2. 已加载规则包的嵌入式 `master_version()` 与 sidecar 的 `masterHash` 均与请求快照的 `masterHash` 完全一致。
- **思考强度校准文件**：保存于 `<data_dir>/open-gnrpa-calibration.json`（默认 `data/open-gnrpa-calibration.json`），不含玩家信息与牌局快照。
  - 版本键格式：`v1-{PILOT_ENGINE_REV}-{ARCH}-{debug_assertions}-{available_parallelism}`；更新引擎、切换构建模式或 CPU 并发数变化后自动失效并重新校准。
  - 按 `(effortPhase, threads)` 分别统计本机 Open-GNRPA 吞吐率（`stepsPerMs`），采用指数平滑：`0.75 * prior + 0.25 * clamp(sample, 0.5 * prior, 2.0 * prior)`。
  - 仅在 `exam_session_step` / `solve_live_exam` 命中 `open-gnrpa:plan-solve` 或 `open-gnrpa:plan-replan`、且 `provenOptimal ~= true`、无 `fallbackReason`、`rollouts > 0`、`steps > 0`、且 `elapsedMs / budgetMs ∈ [0.9, 1.25]` 时记录样本并原子写盘；缓存复用、选卡、降级与异常耗时均不参与校准。

### 3. 求解追踪与偏差记录副作用

各求解器对运行目录（`runs/<runId>/`）和数据目录（`data/`）的写入行为不同：

| 来源 | 自动写入的文件与记录 | 说明 |
| --- | --- | --- |
| `exam_session_step` / `solve_live_exam` | `runs/<runId>/steps.jsonl`（`source = "solver"`, `method = "solver_step"`）<br>`runs/<runId>/manifest.json`（若未通过 `produce_start` 初始化，自动以 `mode = "solver"` 创建）<br>`runs/<runId>/exams/<NN>_<phase>.jsonl`<br>`runs/<runId>/mismatches/<NN>_turn<TT>_action<AAA>_<kind>_<seq>.json`<br>`data/open-gnrpa-calibration.json` | 每次调用自动追加 `solver_step`（含实机输入 `liveState`、`options`、`decision`、`differences`、`versions`）。若前置调用过 `pilot.record_exam_start`，`<phase>` 为 `"lesson"` / `"midterm"` / `"final"`，否则为 `"standalone"`。检测到漂移或降级时自动生成偏差切片（常见 `kind`：`turn_mismatch`、`score_drift`、`stamina_drift`、`plays_drift`、`status_drift`、`rng_drift`、`card_growth_drift`、`hand_mismatch`、`plan_invalidated`、`selection_mismatch`、`action_rejected`、`solver_fallback`）；但目标变更（`objective changed`）、预算增大（`search budget increased`）、饮料策略变更（`drink availability changed`）及缓存桥接动作（`plan-cache-end-turn`、`plan-cache-final-end`、`plan-select`）不会生成偏差切片。 |
| `exam_session_reset` | 无新文件写入 | 清空内存中的 `ExamSessionState` 以及 `TraceRecorder` 的考试捕获窗口（`history`、`plan`、`last_score`；若未处于培育捕获中则关闭当前考试段）。 |
| `choose_card` / `choose_deck_mutation` / `evaluate_memory_loadouts` | **不自动写盘** | 纯计算返回结果。培育脚本（`scripts/produce/handlers.lua`、`formation.lua`）显式调用 `pilot.record_deck_decision(...)`（以 `method = "produce_deck_decision"` 写入 `steps.jsonl` 和 `produce.jsonl`）或 `pilot.record_produce_event({ kind = "memory_solver", ... })`（写入 `produce.jsonl`）持久化决策。 |
| `contest_simulate` / `solve_exam` / `effort_estimate` | **不自动写盘** | 纯计算或无状态单步求解，不写入 `steps.jsonl`、`exams/*.jsonl` 或 `mismatches/*.json`。 |

### 4. 索引基（`0-based` vs `1-based`）速查

Lua 数组为 1-based，但桥接与求解器按业务域使用不同索引基，脚本接入时请严格核对：

| 方法 / 场景 | 字段 | 索引基 / 标识语义 |
| --- | --- | --- |
| `solve_exam` / `exam_session_step` / `solve_live_exam` | `action = {"play", idx}`、`{"drink", slot}`、`{"select", indices}` | **0-based**（对应 Lua `hand[idx + 1]`、`selectOverlay.cards[idx + 1]`；直接传给 `pilot.act.exam_play` / `exam_drink` / `exam_select_cards`） |
| `choose_card` / `choose_deck_mutation(kind="reward")` | `index`、`scores[].index` | **1-based** 奖励槽位（取自输入 `offer.rewards[].index`，`> 0`）；`action == "skip"` 时 `index = 0` |
| `choose_deck_mutation(kind="upgrade"\|"delete"\|"change")` | `index`、`indices[]`、`rankings[].index`、`rankings[].indices[]` | **0-based** `overlay.cards` 下标；`rankings[].deckIndex` 为内部活跃牌组 **0-based** 下标 |
| `choose_deck_mutation(kind="customize")` | `cardNumber`、`customizeIndex` | `cardNumber` 为物理卡牌 `number`（skip 为 `0`）；`customizeIndex` 为配方 **0-based** 下标（skip 为 `-1`） |
| `choose_deck_mutation(kind="shop")` | `index`、`rankings[].index`、`targetCardNumber`、`targetDeckIndex`、`customizeIndex` | `index` 透传 `shop.items[].index`（实机为 **0-based**）；`targetCardNumber` 为物理 `number`；`targetDeckIndex` 与 `customizeIndex` 为 **0-based** |
| `evaluate_memory_loadouts` | `bestIndex`、`baselineIndex`、`rankings[].index`、`rejected[].index` | **1-based** 编成序号（可直接索引 `loadouts[res.bestIndex]`） |
| `contest_simulate` | `stages[].stage`、`position`、`turns[].action` | `stage` 为 **1-based** 舞台 ID（`1..3`）；审计模式 `position` 为 **1-based** 物理席位（`1..3`）；`turns[].action` 为游戏原生指令编码 |

---

## 分组一：规则包准备与考试思考强度

### `pilot.solver.require_master()`

- **可用环境**：仅在线任务（异步）
- **用途**：在提交不可逆操作（如消耗爬塔每日挑战机会或开局）前，主动懒加载并校验本地 `data/master.gkmp` 是否可用。若规则包缺失或损坏，直接抛出 `MASTER_ERROR`。
- **输入参数**：无参数。
- **返回值**：无返回值（`nil`）。
- **错误条件**：`MASTER_ERROR`（未找到缓存、校验和或元数据不匹配、表缺失等）。

```lua
-- 参考 scripts/events/tower.lua：首次进入楼层挑战前先核验规则包
pilot.solver.require_master()
```

---

### `pilot.solver.effort_estimate(req)`

- **可用环境**：离线（`eval --snapshot`）与在线任务均可用（同步、只读）
- **用途**：读取本地校准数据（`data/open-gnrpa-calibration.json`），返回下一场全新 Open-GNRPA 规划在当前机器默认线程数下的预估搜索预算（毫秒）与目标模拟步数。**不启动搜索、不创建会话、不写配置或校准文件**。

**思考强度档位参数表**（来源 `crates/pilot-core/src/solver/effort.rs`）：

| `effort` | 目标步数（`targetSteps`） | 冷启动初始预算 | 校准后预算范围（Clamp） |
| --- | ---: | ---: | ---: |
| `"fast"` | 1,250,000 | 100 ms | 50 – 400 ms |
| `"balanced"` | 5,000,000 | 350 ms | 100 – 1,400 ms |
| `"deep"` | 20,000,000 | 1,500 ms | 350 – 6,000 ms |
| `"max"` | 60,000,000 | 4,500 ms | 1,000 – 12,000 ms |

> `effort_estimate` 不接受 `"auto"`；若需将用户配置的 `"auto"` 映射到阶段默认档位（`lesson -> fast`、`midterm -> balanced`、`final -> deep`、`tower -> deep`），请使用标准库 `require("lib.solver_effort")`（参见 [stdlib.md](./stdlib.md)）。

**输入表 `req`**（必填 table）：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `effort` | `"fast" \| "balanced" \| "deep" \| "max"` | 是 | — | 具体思考强度档位（不接受 `"auto"`） |
| `effortPhase` | `"lesson" \| "midterm" \| "final" \| "tower"` | 是 | — | 考试阶段；不同阶段独立统计吞吐率 |

> 注：`req` 不接受 `threads` 字段，始终使用引擎默认线程数 `min(available_parallelism, 16)`（无法检测时回退 `8`，并限制在 `1..=32`）。

**输出表（`EffortEstimate`）**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `phase` | `"lesson" \| "midterm" \| "final" \| "tower"` | 请求的考试阶段 |
| `effort` | `"fast" \| "balanced" \| "deep" \| "max"` | 请求的思考强度档位 |
| `threads` | `integer` | 估算所用的默认线程数 |
| `budgetMs` | `integer` | 预计单次全新规划的搜索预算（毫秒）；缓存复用无需重新搜索 |
| `targetSteps` | `integer` | 该档位对应的目标模拟步数 |
| `samples` | `integer` | 该 `(phase, threads)` 已累计的有效本机校准样本数；`0` 表示尚未校准（使用冷启动预算） |

**Lua 示例**：

```lua
-- 离线预览：gkpilot eval 'return pilot.solver.effort_estimate({ effort = "deep", effortPhase = "final" })' --snapshot empty.json
local est = pilot.solver.effort_estimate({
    effort = "deep",
    effortPhase = "final",
})
pilot.log(string.format("phase=%s budget=%dms samples=%d", est.phase, est.budgetMs, est.samples))
```

---

## 分组二：考试出牌求解（有状态会话与无状态单步）

### 共用数据结构

#### `LiveExamStepOptions`（`exam_session_step` 与 `solve_live_exam` 的可选参数 `opts`）

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `mode` | `"open-gnrpa" \| "gnrpa" \| "auto" \| "seedlock-fast" \| "ismcts"` | 否 | `"open-gnrpa"` | 求解后端策略：<br>• `"open-gnrpa"` / `"gnrpa"` / `"auto"`：当 `examState.deck` 为数组时优先运行 Open-GNRPA；若不可用或失败则回退到盲算 `seedlock-fast`。<br>• `"seedlock-fast"`：通常使用盲算 Seedlock；但在无 `turnTargets`（课程）或启用 `targetScore > 0` 且存在 `deck` 时会自动转用 Open-GNRPA。<br>• `"ismcts"`：强制走盲算 ISMCTS，**不支持 `targetScore > 0`**。 |
| `budgetMs` | `integer` | 否 | `350` | 无 `effort` 时作为搜索时间预算（内部下限 `50` ms）。同时传入 `effort` 与 `effortPhase` 时，Open-GNRPA 使用校准预算，而 `budgetMs` 保留给盲算回退路径。 |
| `effort` | `"fast" \| "balanced" \| "deep" \| "max"` | 否 | `nil` | 动态校准思考强度。**必须与 `effortPhase` 同时传入且 `mode == "open-gnrpa"`**，否则前置校验直接抛 `SOLVER_ERROR`（不降级）。不接受 `"auto"`。 |
| `effortPhase` | `"lesson" \| "midterm" \| "final" \| "tower"` | 否 | `nil` | 与 `effort` 配对的考试阶段。同一场考试会话内预算会被冻结，直至 `exam_session_reset()` 或 `effort`/`effortPhase`/`threads` 变更。 |
| `threads` | `integer` | 否 | `min(CPUs, 16)`（回退 `8`） | 搜索线程数（最低 `1`，校准表按 `1..=32` 钳制）。 |
| `resetSession` | `boolean` | 否 | `false` | 为 `true` 时在求解前强制重置 `ExamSessionState` 与考试捕获缓冲。 |
| `targetScore` | `integer` | 否 | `nil` | 目标分数；`> 0` 时启用 `SearchObjective::TargetScore`（达标后优先最小化体力消耗）。与 `mode = "ismcts"` 同时使用直接报错；若回退至 `seedlock-fast` 会标注 `raw.targetScoreUnsupported = true`。 |
| `useDrinks` | `boolean` | 否 | `true` | 是否允许在搜索中使用 P 饮料。设为 `false` 时屏蔽所有饮料分支，并禁止输出 `drink` 动作。切换该开关会刷新盲算状态并在需要时重算 Open-GNRPA 计划。 |

#### `ExamSolveResult`（`solve_exam`、`exam_session_step`、`solve_live_exam` 的统一输出表）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `mode` | `"open-gnrpa" \| "seedlock-fast" \| "ismcts" \| "fallback"` | 实际产出该决策的后端模式 |
| `source` | `string` | 决策来源细分标识：<br>• Open-GNRPA：`"open-gnrpa"`（无状态）、`"open-gnrpa:plan-solve"`（首次全盘规划）、`"open-gnrpa:plan-cache"`（0ms 缓存复用或自动结束回合桥接）、`"open-gnrpa:plan-select"`（0ms 预规划二次选牌）、`"open-gnrpa:plan-replan"`（漂移/参数变更重算）<br>• 盲算：`"seedlock-fast:<submode>"` / `"seedlock-fast:public(<cause>)"` / `"ismcts:<submode>"`<br>• 降级：`"select-fallback"` / `"game-forecast"` / `"first-playable"` / `"end-turn-fallback"` |
| `action` | `table` | 推荐动作（**0-based**）：<br>• `{"play", index}`：打出第 `index` 张手牌（`0..#hand-1`）<br>• `{"drink", slot}`：使用第 `slot` 格饮料（`0..#drinks-1`）<br>• `{"end"}`：结束当前回合<br>• `{"select", indices}`：在选牌弹窗中选中 `indices` 列表（`0-based` 整数数组，可为空表 `{}`） |
| `expectedScore` | `number \| nil` | 预计最终得分（降级模式通常为 `nil`） |
| `elapsedMs` | `number` | 求解耗时（浮点毫秒；缓存命中通常为 `0.0`） |
| `rollouts` | `integer` | 本步搜索展开次数（缓存命中或降级为 `0`） |
| `seedLocked` | `boolean` | 是否处于确定性种子/完整牌序锁定状态（Open-GNRPA 恒为 `true`，降级为 `false`） |
| `raw` | `table` | 后端详细元数据，常见字段随 `mode`/`source` 变化：<br>• Open-GNRPA 规划/重算：`score`, `stamina`, `turn`, `capped`, `provenOptimal`, `drinksUsed`, `drinksRemaining`, `targetScore`, `targetAchieved`, `actions`, `selects`, `rollouts`, `steps`, `elapsedMs`, `searchSeed`, `plannedScore`, `plannedStamina`, `scoreDiff`, `staminaDiff`, `plannedConc`, `plannedGood`, `plannedExcellent`, `plannedLessonMult`, `actionCardId`, `effortEstimate?`, `priorExpected?`, `liveRemainingPlays?`, `driftReason?`, `handDrift?`<br>• Open-GNRPA 缓存/选牌：`mode`（`"plan-cache"` / `"plan-cache-end-turn"` / `"plan-cache-final-end"` / `"plan-select"`）, `planScore`, `expectedStamina`, `remainingPlannedMoves`, `remainingSelects?` 等<br>• 盲算：`action`, `meta`, `elapsedMs`, `rollouts`, `earlyStop`, `seedLocked`, `candidates`, `stepIndex?`, `sessionKey?`, `fallbackReason?`, `priorExpected?`, `targetScoreUnsupported?`<br>• 降级：`fallbackReason`, `forecast?`（仅 `game-forecast`） |

---

### `pilot.solver.exam_session_reset()`

- **可用环境**：仅在线任务（同步）
- **用途**：重置进程内有状态考试会话（清空 `OpenGnrpaSession` 缓存队列、盲算 `ObsTracker`/`loadout`、冻结的 `effort` 预算以及统计计数，`rng` 复位为 `0x574f_524c`，`mode` 复位为 `"open-gnrpa"`），同时重置 `TraceRecorder` 的考试捕获上下文。
- **输入参数**：无参数。
- **返回值**：无返回值（`nil`）。

```lua
-- 新考试开打前或人工接管恢复后重置会话
pilot.solver.exam_session_reset()
```

---

### `pilot.solver.exam_session_info()`

- **可用环境**：仅在线任务（同步、非阻塞）
- **用途**：读取当前有状态考试会话的最新摘要（内部使用独立摘要锁，即使后台线程正在求解也不会阻塞）。
- **输入参数**：无参数。
- **输出表（`ExamSessionSummary`）**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `active` | `boolean` | 是否已绑定活跃考试会话（`sessionKey ~= nil`） |
| `sessionKey` | `string \| nil` | 会话键，格式 `"{seed}:{produceId}:{settingId}:{stepType}:{limitTurn}"` |
| `mode` | `string` | 会话初始/当前模式（重置后默认为 `"open-gnrpa"`） |
| `stepCount` | `integer` | 本会话累计已决策步数 |
| `lastTurn` | `integer` | 最近一次决策所在回合（初始为 `0`） |
| `lastAction` | `table \| nil` | 最近一次决策的 `action`（如 `{"play", 0}`） |
| `lastSource` | `string` | 最近一次决策的 `source` |
| `expectedScore` | `number \| nil` | 最近一次非降级预测的最终得分 |
| `lastElapsedMs` | `number` | 最近一步求解耗时（毫秒） |
| `totalComputeMs` | `number` | 本会话累计求解耗时（毫秒，不含 0ms 缓存或降级） |
| `lastRollouts` | `integer` | 最近一步的 `rollouts` |
| `seedLocked` | `boolean` | 最近一步是否已锁定种子 |
| `lastMeta` | `table \| nil` | 最近一步的元数据（Open-GNRPA 为 `raw`，盲算为 `meta`，降级为 `{ fallbackReason = ... }`） |

```lua
local info = pilot.solver.exam_session_info()
pilot.log(string.format("steps=%d compute=%.1fms exp=%s",
    info.stepCount, info.totalComputeMs, tostring(info.expectedScore)))
```

---

### `pilot.solver.exam_session_step(examState, opts?)`

- **可用环境**：仅在线任务（异步）
- **用途**：对调用方已读取的实机 `examState` 执行一步有状态考试求解。会话自动完成：
  1. **会话切换检测**：`opts.resetSession == true`、`sessionKey` 变化或 `currentTurn == 1` 且上步 `lastTurn > 1` 时自动重置；
  2. **0ms 计划复用与漂移重算**：Open-GNRPA 首步一次性求解至终局并缓存 `(actions, selects)` 队列；后续手牌/分数/体力/余下出牌次数吻合时 0ms 回放（含 `selectOverlay` 二次选牌与自动回合结束桥接），发生偏差或目标/预算/饮料策略变更时自动重算；
  3. **多级自动降级**：若 `.gkmp` 未加载或求解器出错（非选项校验错误、非取消），按 `select-fallback -> game-forecast（连接时读取 exam_forecast）-> first-playable -> end-turn-fallback` 依次降级；
  4. **自动追踪与校准**：写入 `steps.jsonl`（`solver_step`）、`exams/*.jsonl`、`mismatches/*.json`（有偏差时）并按条件更新 `open-gnrpa-calibration.json`。

**输入参数**：

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `examState` | `table` | 是 | — | 实机考试状态快照（通常来自 `pilot.read.exam_state()`，爬塔来自 `tower_state().data`）。要求 `active == true`，Open-GNRPA 需要 `deck` 数组与实时手牌/体力/回合/状态字段（详见 [read-api.md](./read-api.md)）。 |
| `opts` | `LiveExamStepOptions` | 否 | `LiveExamStepOptions::default()` | 见上文 `LiveExamStepOptions` 字段表。 |

**返回值**：`ExamSolveResult`（见上文共用结构）。

**错误条件**：
- `SOLVER_ERROR`：`opts` 非法（例如 `effort` 与 `effortPhase` 未成对、`effort` 未搭配 `mode = "open-gnrpa"`、`mode = "ismcts"` 搭配 `targetScore > 0`，或 `opts` 字段类型不合法）——**前置校验直接抛错，不进入降级**。
- `CANCELLED`：任务已取消或在求解阻塞期间被取消。
- 注：当 `examState.active ~= true`、`.gkmp` 缺失或内部搜索失败时，函数**不会抛错**，而是返回 `mode = "fallback"` 的 `ExamSolveResult`（错误原因记在 `raw.fallbackReason`）。若调用方要求必须使用原生搜索（如 `scripts/events/tower.lua`），需主动断言 `dec.mode == "open-gnrpa"`。

```lua
local effort = require("lib.solver_effort")
local ex = pilot.read.exam_state()
local opts = effort.options(cfg, "final", ctx.args)
opts.useDrinks = true
opts.targetScore = 20000

local dec = pilot.solver.exam_session_step(ex, opts)
local op, arg = dec.action[1], dec.action[2]
if op == "play" then
    pilot.act.exam_play({ index = arg })          -- 0-based
elseif op == "drink" then
    pilot.act.exam_drink({ index = arg })         -- 0-based
elseif op == "select" then
    -- arg 为 0-based 候选索引数组，需先核对 selectOverlay.selectionGuard 再提交
elseif op == "end" then
    pilot.act.exam_end_turn()
end
```

---

### `pilot.solver.solve_live_exam(opts?)`

- **可用环境**：仅在线任务（异步）
- **用途**：便捷封装——先以 8 秒超时调用桥接 `exam_state`，确认 `active == true` 后直接委托 `exam_session_step(state, opts)` 返回推荐动作，**不会向游戏发送任何操作**（供 `gkpilot exam-solve`、GUI 预览和调试脚本使用）。

**输入参数**：

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `opts` | `LiveExamStepOptions` | 否 | `LiveExamStepOptions::default()` | 同 `exam_session_step` 的 `opts`。 |

**返回值**：`ExamSolveResult`（同 `exam_session_step`）。

**错误条件**：
- `SOLVER_ERROR`：当前未处于活跃考试画面（`"no active exam screen"`）或 `opts` 校验失败。
- `BRIDGE_DISCONNECTED` / `GAME_TIMEOUT` / `BRIDGE_ERROR`：读取 `exam_state` 失败。
- `CANCELLED`：任务已取消。

```lua
-- 实时预览当前考试一步推荐（不操作游戏）：gkpilot eval 'return pilot.solver.solve_live_exam({ effort = "balanced", effortPhase = "midterm" })'
local dec = pilot.solver.solve_live_exam({
    mode = "open-gnrpa",
    effort = "balanced",
    effortPhase = "midterm",
    useDrinks = true,
})
return { action = dec.action, source = dec.source, expectedScore = dec.expectedScore }
```

---

### `pilot.solver.solve_exam(req)`

- **可用环境**：仅在线任务（异步）
- **用途**：无状态单步考试求解。每次调用独立运行，**不读取也不修改 `ExamSession`**，不自动回退到 `exam_forecast`，也不写入 `steps.jsonl` / `exams/*.jsonl` / `mismatches/*.json` 或校准文件。

**输入表 `req`**（`ExamSolveRequest`）：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `mode` | `string` | 否 | `"open-gnrpa"` | `"open-gnrpa"` 或 `"gnrpa"` 走完整信息开局求解（`Engine::from_json` + `gnrpa_solve_board_with_options`，固定 `level = 2, inner_iter = 20, seed = 1`）；**其他任意值**（如 `"seedlock-fast"`）均走盲算 `seedlock-fast`（`level = 2, inner_iter = 20`，`rng = 0x574f_524c`）。 |
| `budgetMs` | `integer` | 否 | `350` | 搜索时间预算（毫秒）。 |
| `threads` | `integer` | 否 | `min(CPUs, 16)`（回退 `8`） | 搜索线程数（最低 `1`）。 |
| `openingJson` | `table` | 条件必填 | `nil` | `mode` 为 `"open-gnrpa"` / `"gnrpa"` 时必填；`gakumas-engine` `Engine::from_json` 格式的完整牌局 JSON。 |
| `obs` | `table` | 条件必填 | `nil` | 非 open-gnrpa 分支必填；`UIObs v1` 观测 JSON。 |
| `loadout` | `table` | 条件必填 | `nil` | 非 open-gnrpa 分支必填；`engine-bench` 牌组与能力配置 JSON。 |
| `targetScore` | `integer` | 否 | `nil` | 仅 `"open-gnrpa"` / `"gnrpa"` 分支生效；`> 0` 时启用 `SearchObjective::TargetScore`（达标后最小化体力）。 |

**返回值**：`ExamSolveResult`（见上文共用结构）。
- `"open-gnrpa"` / `"gnrpa"` 分支返回 `mode = "open-gnrpa"`、`source = "open-gnrpa"`、`seedLocked = true`，`action` 解码自 `raw.actions[1]`（`-1 -> {"end"}`，`>= 0 -> {"play", code}`，`<= -2 -> {"drink", -2 - code}`）。
- 其他分支返回 `mode = "seedlock-fast"`、`source = "seedlock-fast:<submode>"`、`seedLocked` 取自单步 `SeedTracker`。

**错误条件**：`MASTER_ERROR`（规则包未加载）、`SOLVER_ERROR`（缺少 `openingJson` 或 `obs`/`loadout`、牌局解析失败或搜索错误）。

```lua
local dec = pilot.solver.solve_exam({
    mode = "open-gnrpa",
    budgetMs = 500,
    targetScore = 15000,
    openingJson = opening_board,
})
pilot.log(dec.action[1], dec.action[2], dec.expectedScore)
```

---

## 分组三：培育牌组与商店决策（`engine-deck` v2）

### 共用输入与输出结构

#### 1. 培育牌组状态 `state`

`choose_card` 与 `choose_deck_mutation` 共享同一套 `state` 输入，直接传入 `pilot.read.produce_state({ includeDeckContext = true, includeDeckForecast = true })` 返回的表即可。求解器读取的关键字段如下：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `produceId` | `string` | 是 | — | 培育剧本 ID（支持 `"produce-001"` 至 `"produce-008"`） |
| `idolCardId` | `string` | 是 | — | 偶像卡 ID |
| `stepNumber` | `integer` | 是 | — | 当前日程步号（用于从 `deckContext.remaining` 截取后续日程） |
| `stamina` / `maxStamina` | `integer` | 是 | — | 当前体力与体力上限 |
| `beforeAuditionRefreshRecoveryPermil` | `integer` | 否 | `0` | 考试前自动回复千分比 |
| `vocal` / `dance` / `visual` | `integer` | 是 | — | 当前三属性 |
| `vocalGrowthRatePermil` / `danceGrowthRatePermil` / `visualGrowthRatePermil` | `integer` | 否 | `0` | 三属性成长率千分比（用于终考属性投射） |
| `vocalLimit` / `danceLimit` / `visualLimit` | `integer` | 否 | `0` | 三属性上限（`0` 时使用 `scoreCurve` 最大参数） |
| `produceCardRemainSelectRerollCount` | `integer` | 否 | `nil` | 本局剩余奖励重抽次数（驱动 Reroll 稀缺度计算；`0` 时禁用重抽） |
| `drinkLimit` / `isDrinkMax` | `integer` / `boolean` | 否 | `nil` / `false` | 饮料栏上限与满槽标记（影响商店饮料新增/替换评估） |
| `drinks` | `{ id: string, canUse?: boolean }[]` | 否 | `[]` | 当前持有的 P 饮料列表 |
| `deckContext` | `table` | 是 | — | 完整牌组与日程预测对象（见下表） |

**`state.deckContext` 结构**：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `cards` | `HeldCard[]` | 是 | — | 物理牌组列表（非空且 `number` 不可重复）：每项含 `{ number, id, originType?, deleted?, upgradeCount?, customizeCount?, customizeGrowEffectIds? }` |
| `items` | `{ id: string, fireCount?: integer, fireLimit?: integer }[]` | 否 | `[]` | 当前持有的 P 道具（含 H.I.F 自定义道具） |
| `supportCards` | `{ supportCardId: string, permil?: integer, cardSearchId?: string, filterParameterType?: string }[]` | 否 | `[]` | 支援卡列表 |
| `remaining` | `{ [stepNumber]: string[] }` | 是 | — | 后续可见日程表（键为步号，值含 `"AuditionFinal\|exam"`、`"AuditionMid1\|exam"`、`"Sp\|lesson"`、`"...\|lesson"`、`"...\|shop"`、`"...\|interval"`、`"...\|event"`、`"...\|outing"`、`"...\|customize"` 等标签；必须包含未来 `"AuditionFinal\|exam"`） |
| `errors` | `string[]` | 否 | `[]` | 若非空将直接拒绝求解 |
| `forecast` | `table` | 是 | — | 包含 `producerLevel`（必须 `> 0`）、`excludedCardIds?`、`disabledCardIds?`、`memoryCards?`（`{ slot, phase, valid, id, upgradeCount?, customizeCount?, customizeGrowEffectIds? }[]`）、`finalExam`（`{ gimmickId, turn, vocal, dance, visual, scoreCurve: { parameter, vocal, dance, visual }[] }`）。**注意**：若 `forecast.error` 为任意字符串（非 `nil`），求解器会直接返回错误 `"deck forecast: ..."`。 |

#### 2. 通用求解配置 `options`（`SolveOptions`）

`choose_card`、`choose_deck_mutation` 与 `evaluate_memory_loadouts` 均接受可选的 `options` 表：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `maxSamples` | `integer` | 否 | `144`（回忆卡评估 `72`） | 最大配对 CRN 采样世界数（合法范围 `2..=65536`；多选 `min > 1` 模式下上限钳制为 `72`） |
| `minSamples` | `integer` | 否 | 牌组：`futureSlots >= 8` 时 `48`，否则 `24`；回忆卡：`16` | 触发淘汰竞速前的最少采样数（自动钳制为 `<= maxSamples`） |
| `batchSize` | `integer` | 否 | `0` | 竞速批次大小（`0` 由引擎自动选择） |
| `zElim` | `number` | 否 | `2.2`（回忆卡评估 `2.0`） | 顺序淘汰的 Z 阈值（`>= 0`；`0` 表示禁用提前淘汰；多选 `min > 1` 时强制置 `0`） |
| `seed` | `integer` | 否 | `257761` | CRN 随机种子（`u64`） |
| `objective` | `Objective` | 否 | 按 `produceId` 自动选择 | 目标效用函数（见下表）。默认：`produce-001`..`003`、`produce-006`、`produce-008` 使用对应剧本的 `ratingCurve`；`produce-004`、`produce-005`、`produce-007` 使用 `trimmedMean`（`trimFraction = 0.10`） |
| `completion` | `"conditionedV2" \| "uniformV1"` | 否 | `"conditionedV2"` | 未来牌组补全模型 |
| `evaluator` | `"balanced" \| "legacyV1"` | 否 | `"balanced"` | 单世界终考评估器 |

**`Objective` 枚举（Tagged JSON，`kind` 字段区分）**：
- `{ kind = "rawMean" }`：原始算术均值
- `{ kind = "trimmedMean", trimFraction = 0.10 }`：截尾均值（`trimFraction ∈ [0.0, 0.25]`）
- `{ kind = "ratingCurve", bands = { { upperBound = 5000, slopePermil = 300.0, intercept = 0.0 }, ..., { upperBound = nil, slopePermil = 0.0, intercept = 5250.0 } } }`：分段线性评级曲线（`upperBound` 严格递增，仅最后一段可为 `nil`）
- `{ kind = "riskAdjusted", curve = nil, alpha = 0.25, cvarWeight = 0.30 }`：CVaR 风险调整效用（`alpha ∈ (0.0, 1.0]`，`cvarWeight ∈ [0.0, 1.0]`，可选 `curve`）

#### 3. 通用评分与投射输出结构

**`ArmScore`（各候选臂统计）**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `mean` | `number` | 等同于 `utility`（向后兼容别名） |
| `utility` | `number` | 综合目标效用（含 `utilityOffset`，如 PP 惩罚或属性评级加成） |
| `rawMean` | `number` | 原始终考分均值 |
| `rawStd` | `number` | 原始终考分标准差 |
| `deltaVsBest` | `number` | 与最优臂的配对效用差（`<= 0`） |
| `pairedSe` | `number` | 与最优臂的配对标准误 |
| `samples` | `integer` | 该臂实际完成的采样世界数 |
| `eliminatedAt` | `integer \| nil` | 若中途被淘汰，记录淘汰时的采样数；存活至结束则为 `nil` |
| `guaranteed` | `integer` | 本臂实际生效的保底回忆技能卡数 |

**`RerollEstimate`（奖励重抽期权价值评估）**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `recommend` | `boolean` | 是否建议消耗重抽机会 |
| `utility` | `number` | 重抽后的预期目标效用 |
| `rawMean` | `number` | 重抽后的预期原始终考分均值 |
| `advantage` | `number` | 重抽相对当前最优选项的效用优势 |
| `pairedSe` | `number` | 重抽配对优势标准误 |
| `samples` | `integer` | 参与重抽估计的采样数 |
| `requiredAdvantage` | `number` | 触发推荐所需的动态优势门槛（`option_reserve + eff_z * paired_se`） |
| `scarcity` | `number` | 重抽稀缺度 `clamp(remaining_rewards / remaining_rerolls - 1, 0, 6)` |

**`ProjectedStats`（投射后的终考属性与入场体力）**：
`{ vocal: integer, dance: integer, visual: integer, maxStamina: integer, stamina: integer }`。

---

### `pilot.solver.choose_card(req)`

- **可用环境**：仅在线任务（异步；10s 外层超时，8.7s 内部求解预算）
- **用途**：评估培育中的技能卡三选一（或多选一）奖励菜单，统一决策拿取某张卡（`"take"`）、跳过（`"skip"`）或重抽（`"reroll"`）。

**输入表 `req`**：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `state` | `table` | 是 | — | 含 `deckContext` 与 `forecast` 的 `produce_state`（见共用结构） |
| `offer` | `table` | 是 | — | 来自 `pilot.read.produce_reward()` 的奖励菜单，须满足 `active == true`、`selectStatus == "None"` 且 `rewards` 非空 |
| `options` | `SolveOptions` | 否 | 默认 `SolveOptions` | 可选采样与目标配置 |

**`req.offer` 字段**：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `active` | `boolean` | 是 | — | 必须为 `true` |
| `selectStatus` | `string` | 是 | — | 必须为 `"None"`（仅评估新鲜未选菜单） |
| `rewards` | `table[]` | 是 | — | 每项须满足 `resourceType == "ProduceCard"`、`index > 0` 且不重复，含 `{ index, resourceType, cardId, cardUpgradeCount? }` |
| `skipVisible` | `boolean` | 否 | `false` | 是否显示跳过选项 |
| `skipReady` | `boolean` | 否 | `nil` | `skipVisible == true` 且 `skipReady ~= false` 时自动加入 `Skip` 候选臂 |
| `rerollEnabled` | `boolean` | 否 | `false` | 菜单是否允许重抽（同时受 `state.produceCardRemainSelectRerollCount ~= 0` 约束） |

**输出表（`PilotCardChoice`）**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `action` | `"take" \| "skip" \| "reroll"` | 决策动作 |
| `index` | `integer` | **1-based** 奖励槽位（取自 `offer.rewards[].index`）；`action == "skip"` 时为 `0`；`action == "reroll"` 时保留当前最优卡牌槽位 |
| `cardId` | `string` | 选中卡牌 ID（`action == "skip"` 时为空串 `""`） |
| `upgradeCount` | `integer` | 选中卡牌强化等级（`action == "skip"` 时为 `0`） |
| `samples` | `integer` | 存活臂完成的世界采样数 |
| `scores` | `(ArmScore & { index: integer })[]` | 与 `offer.rewards` 一一对应的各卡评分（含 1-based `index`） |
| `skip` | `ArmScore \| nil` | 纳入跳过候选时的跳过臂评分，否则 `nil` |
| `reroll` | `RerollEstimate \| nil` | 启用重抽评估时的期权价值结果，否则 `nil` |
| `earlyStopped` | `boolean` | 是否因优势显著提前停止采样 |
| `eliminatedArms` | `integer` | 中途被淘汰的候选臂数 |
| `totalWorldEvals` | `integer` | 总世界评估次数 |
| `elapsedMs` | `integer` | 实际耗时（整数毫秒） |
| `futureSlots` | `integer` | 后续预估新增卡槽数 |
| `eligibleFamilies` | `integer` | 参与补全抽样的合法卡牌族数量 |
| `projectedStats` | `ProjectedStats` | 投射到终考的三属性与入场体力 |

**错误条件**：`MASTER_ERROR`、`SOLVER_ERROR`（非新鲜奖励菜单、含非技能卡或非法槽位、不完整 `deckContext`/`forecast`、不支持剧本或 10s 超时）、`CANCELLED`。

```lua
local ps = pilot.read.produce_state({ includeDeckContext = true, includeDeckForecast = true })
local rw = pilot.read.produce_reward()
local choice = pilot.solver.choose_card({ state = ps, offer = rw })

if choice.action == "take" then
    pilot.act.produce_reward_action({ action = "select", index = choice.index }) -- 1-based
elseif choice.action == "skip" then
    pilot.act.produce_reward_action({ action = "skip", index = 0 })
elseif choice.action == "reroll" then
    pilot.act.produce_reward_action({ action = "reroll", index = choice.index })
end
```

---

### `pilot.solver.choose_deck_mutation(req)`

- **可用环境**：仅在线任务（异步；10s 外层超时，8.7s 内部求解预算）
- **用途**：统一评估培育过程中的 6 类牌组变更决策，由 `req.kind` 分发：
  - `"reward"`（缺省默认值）：直接委托 `choose_card`；
  - `"upgrade"` / `"delete"` / `"change"`：牌组选择器弹窗（强化、删卡、换卡）；
  - `"customize"`：技能卡改造（支持指定单卡选配方，或不指定单卡时跨牌组联合选卡+配方）；
  - `"shop"`：商店/中场休息单轮购买评估（技能卡、非 R/N 饮料含满槽替换、可选强化/删卡/换卡/改造服务及 PP 刷新建议）。

**顶层分发字段**：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `kind` | `"reward" \| "upgrade" \| "delete" \| "change" \| "customize" \| "shop"` | 否 | `"reward"` | 决策类型；其他值抛 `SOLVER_ERROR` |
| `state` | `table` | 是 | — | 含 `deckContext` 与 `forecast` 的 `produce_state` |
| `options` | `SolveOptions` | 否 | 默认 `SolveOptions` | 可选采样与目标配置 |

下文按 `kind` 分别说明专属输入与输出结构。

---

#### 分支 A：`kind = "reward"`

输入与输出**完全等同于 `pilot.solver.choose_card(req)`**（返回表中不含 `kind` 字段，包含 `projectedStats` 与 `totalWorldEvals`）。

---

#### 分支 B：`kind = "upgrade" | "delete" | "change"`（选择器弹窗）

**专属输入字段**：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `overlay` | `table` | 是 | — | 卡牌选择器状态（如 `exam_state().selectOverlay`）：<br>• `active: boolean`（必须为 `true`）<br>• `min?: integer`（默认 `1`；`min > 1` 时自动关闭提前淘汰 `zElim = 0` 且 `maxSamples <= 72` 以保证 Top-K 排序精度）<br>• `cards: { id: string, upgradeCount?: integer, restricted?: boolean }[]`（非空，**0-based** 顺序） |
| `allowSkip` | `boolean` | 否 | `false` | 仅在 `kind == "delete"` 时生效，允许纳入 `Skip` 候选臂 |

> 等价卡牌去重：同名、同强化、同改造状态的重复候选会归并为一个臂进行评估，多选时按最优组顺序展开。`upgrade` 会自动过滤已强化或 Master 标记不可强化的卡牌。在自动剔除初始卡的剧本（`produce-004` / `005` / `007`）中，强化/删除将被自动剔除的初始卡会映射为 `Mutation::Skip`。

**输出表**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `kind` | `"upgrade" \| "delete" \| "change"` | 决策类型 |
| `action` | `"select" \| "skip"` | 决策动作（仅 `delete` 且 `allowSkip = true` 时可能为 `"skip"`） |
| `index` | `integer \| nil` | 首选候选的 **0-based** `overlay.cards` 下标（`action == "skip"` 时为 `nil`） |
| `indices` | `integer[]` | 长度为 `min` 的 **0-based** `overlay.cards` 下标数组（`skip` 时为空表 `{}`） |
| `cardId` | `string` | 最优组卡牌 ID（`skip` 时为 `""`） |
| `upgradeCount` | `integer` | 最优组卡牌强化等级（`skip` 时为 `0`） |
| `rankings` | `table[]` | 按效用降序排列的各候选组评分，每项合并 `ArmScore` 与 `{ index, indices, cardId, upgradeCount, deckIndex }`（`deckIndex` 为内部活跃牌组 **0-based** 下标或 `nil`） |
| `skip` | `ArmScore \| nil` | `delete` 且 `allowSkip = true` 时给出跳过臂评分 |
| `samples` / `earlyStopped` / `eliminatedArms` / `elapsedMs` | 见上文 | 通用求解元信息 |

---

#### 分支 C：`kind = "customize"`（技能卡改造）

支持两种模式：
- **单卡模式**：传入 `cardNumber` 或 `card`，只评估该张卡的可用改造配方（优先使用 `customizeOptions`，为空时自动从 Master `ProduceCardCustomize` 枚举合法配方）。
- **多卡联合模式**：同时省略 `cardNumber` 与 `card`，在全牌组（或 `cardNumbers` 白名单）中排除 Trouble 卡、按形态去重并优先高稀有度/已强化卡，展开最多 `62`（`allowSkip = true`）或 `63` 个 `(卡, 配方)` 候选臂联合求解。

**专属输入字段**：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `cardNumber` | `integer` | 否 | `nil` | 单卡模式目标：物理卡牌编号（匹配 `deckContext.cards[].number`） |
| `card` | `{ id, upgradeCount?, customizeCount?, customizeGrowEffectIds? }` | 否 | `nil` | 单卡模式备用目标（未传 `cardNumber` 时按形态匹配） |
| `cardNumbers` | `integer[]` | 否 | `[]` | 多卡模式下的物理编号白名单（为空或 `{}` 时搜索全牌组） |
| `customizeOptions` | `table[]` | 否 | `[]` | 单卡模式可选的 UI 配方列表，每项含 `{ index, customizeCount?, customizePath?, customizeGrowEffectIds?, cost?, available?, locked? }`；`locked == true` 或 `available == false` 的项会被跳过 |
| `allowSkip` | `boolean` | 否 | `false` | 是否允许放弃改造（设为 `true` 时自动计入 PP 机会成本；若无任何可负担配方则直接返回 `action = "skip"` 而不报错） |
| `availablePP` | `integer` | 否 | `nil` | 当前可用 P 点数（过滤 `cost > availablePP` 的配方） |
| `ppPenaltyPerPoint` | `number` | 否 | 自动估算 | 每点 P 点数的效用扣减权重（`allowSkip = false` 且未显式指定时为 `0.0`；`allowSkip = true` 时按目标曲线计算，末期 `futureSpendDays == 0` 乘以 `0.6`） |

**输出表**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `kind` | `"customize"` | 决策类型 |
| `action` | `"customize" \| "skip"` | 决策动作 |
| `customizeIndex` | `integer` | 选中配方的 **0-based** 下标（`skip` 时为 `-1`） |
| `cardNumber` | `integer` | 目标卡牌物理编号（`skip` 时为 `0`） |
| `cardId` | `string` | 目标卡牌 ID（`skip` 时为 `""`） |
| `upgradeCount` | `integer` | 目标卡牌强化等级（`skip` 时为 `0`） |
| `ppPenaltyPerPoint` | `number` | 实际生效的每 PP 惩罚权重 |
| `rankings` | `table[]` | 按效用降序的各 `(卡, 配方)` 评分，每项合并 `ArmScore` 与 `{ cardNumber, cardId, upgradeCount, customizeIndex, cost }` |
| `skip` | `ArmScore \| nil` | `allowSkip = true` 且执行了求解时的跳过臂评分（无可选配方早退时为 `nil`） |
| `samples` / `earlyStopped` / `eliminatedArms` / `elapsedMs` | 见上文 | 通用求解元信息 |

---

#### 分支 D：`kind = "shop"`（商店 / 中场休息）

评估货架上当前可买商品与 `Skip` 的单步最优决策（调用方通常按「求解 -> 购买 -> 重读状态 -> 下一轮」循环执行多轮购买）：
- **技能卡**：跳过已持有且 `noDeckDuplication == true` 的重复卡；
- **P 饮料**：自动过滤 R/N 稀有度饮料；未满槽时评估直接新增，满槽时自动评估替换至多 4 种不同已有饮料的净收益；
- **商店服务**（需 `includeServices = true`）：评估强化（Top 8 高稀有未强化非 Trouble 卡）、删卡（Top 8 最弱/Trouble 卡，跳过自动剔除剧本的初始卡）、换卡（Top 6 低稀有非 Trouble 卡）、改造（最多 12 个可负担 `(卡, 配方)`，对 0 PP 入口的 Interval 改造按实际配方 PP 定价，最低需保留 40 PP 预算）。
- **动态经济与刷新**：当终考前剩余消费天数 `futureSpendDays == 0` 时，未指定 `ppPenaltyPerPoint` 的有效保留 PP 与 PP 惩罚均自动归零；并额外评估 PP 付费刷新（`shopRefresh`）。候选臂总数上限为 63（加 1 个 `Skip` 共 64 臂）。

**专属输入字段**：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `shop` | `table` | 是 | — | 商店快照（来自 `pilot.read.produce_shop()`）：<br>• `producePoint?: integer`（默认 `0`）<br>• `shopKind?: string`（如 `"normal"` / `"interval"`）<br>• `refreshEnabled?: boolean` / `refreshReady?: boolean` / `refreshUsesProducePoint?: boolean` / `refreshPrice?: integer` / `refreshRemainCount?: integer`<br>• `items?: table[]`，每项含 `{ index, resourceType?, resourceId?, upgradeCount?, price?, purchased?, locked?, canBuy?, isExclude?, remainCount?, rarity? }` |
| `reservePP` | `integer` | 否 | `40` | 基础保留 P 点数（末期无后续消费日自动降为 `0`；仅剩 1 个消费日且 `producePoint >= 300` 时减半） |
| `ppPenaltyPerPoint` | `number` | 否 | 动态估算 | 显式覆盖每点 PP 的效用惩罚权重 |
| `includeServices` | `boolean` | 否 | `false` | 是否将商店内的强化、删卡、换卡、改造服务纳入评估 |
| `refreshCount` | `integer` | 否 | `0` | 本次进店已执行的刷新次数 |
| `maxShopRefreshes` | `integer` | 否 | `4` | 单次进店允许的最大刷新次数 |

**输出表**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `kind` | `"shop"` | 决策类型 |
| `action` | `"buy" \| "skip"` | 决策动作 |
| `index` | `integer \| nil` | 推荐购买的 `shop.items[].index`（实机 **0-based**；`skip` 时为 `nil`） |
| `resourceType` | `string` | 推荐商品的 `resourceType`（`skip` 时为 `""`） |
| `resourceId` | `string` | 推荐商品的 `resourceId`（服务类为目标卡牌 ID；`skip` 时为 `""`） |
| `upgradeCount` | `integer` | 目标卡牌强化等级（饮料或 `skip` 为 `0`） |
| `price` | `integer` | 有效价格（Interval 改造为实际配方 PP；`skip` 为 `0`） |
| `targetDeckIndex` | `integer \| nil` | 服务类目标的活跃牌组 **0-based** 下标（非服务或无可买候选早退时为 `nil`） |
| `targetCardNumber` | `integer \| nil` | 服务类目标的物理卡牌 `number` |
| `customizeIndex` | `integer \| nil` | 改造服务的配方 **0-based** 下标 |
| `drinksEvaluated` | `boolean` | 恒为 `true`（表明饮料已纳入同一效用标尺） |
| `effectiveReservePP` | `integer` | 本轮实际生效的保留 PP |
| `ppPenaltyPerPoint` | `number` | 本轮实际生效的每 PP 惩罚权重 |
| `futureSpendDays` | `integer` | 终考前剩余的商店/改造/中场消费天数 |
| `shopRefresh` | `table` | 刷新评估对象：`{ recommend: boolean, reason: string, shopKind: string, usesProducePoint: boolean, refreshPrice: integer, ppAfterRefresh: integer, effectiveReservePP: integer, minAffordableTargetPrice: integer, futureSpendDays: integer, refreshCount: integer, maxRefreshes: integer }`。<br>常见 `reason`：`"pre_final_leftover_pp"`、`"abundant_pp_cheap_refresh"`（推荐刷新）；`"refresh_disabled"`、`"not_pp_refresh"`、`"no_refresh_remaining"`、`"max_refreshes_reached"`、`"buy_current_shelf_first"`、`"insufficient_pp_after_refresh"`、`"conserve_pp_for_future_shops"`（不推荐） |
| `rankings` | `table[]` | 按商店槽位去重后（每槽取最优目标）按效用降序排列的评分列表，每项合并 `ArmScore` 与 `{ index, resourceType, resourceId, upgradeCount, price, targetDeckIndex, targetCardNumber, customizeIndex }` |
| `skip` | `ArmScore \| nil` | 跳过臂评分（无可买候选早退时省略为 `nil`） |
| `samples` / `earlyStopped` / `eliminatedArms` / `elapsedMs` | 见上文 | 通用求解元信息 |

**Lua 示例**：

```lua
-- 1) 删卡/强化/换卡弹窗
local res = pilot.solver.choose_deck_mutation({
    kind = "upgrade",
    state = ps,
    overlay = pilot.read.exam_state().selectOverlay,
})
-- res.indices 为 0-based overlay.cards 下标

-- 2) 商店多轮评估（含服务与刷新建议）
local shopRes = pilot.solver.choose_deck_mutation({
    kind = "shop",
    state = ps,
    shop = pilot.read.produce_shop(),
    reservePP = 40,
    includeServices = true,
    refreshCount = 0,
    maxShopRefreshes = 4,
})
if shopRes.action == "buy" then
    pilot.act.produce_shop_buy({ index = shopRes.index })
elseif shopRes.shopRefresh and shopRes.shopRefresh.recommend then
    pilot.act.produce_shop_refresh({
        expectedPrice = shopRes.shopRefresh.refreshPrice,
        expectedPP = ps.producePoint,
    })
end
```

---

## 分组四：回忆卡编成评估

### `pilot.solver.evaluate_memory_loadouts(req)`

- **可用环境**：离线（`eval --snapshot`）与在线任务均可用（异步；10s 外层超时，6.5s 内部求解预算）
- **用途**：对培育开局的候选回忆卡编成进行配对 CRN 评估，综合考量各编成的**属性/成长率/体力上限加成**、**携带 P 道具与状态附魔**、**开局/期中保底技能卡**以及**额外评级加成**（含 H.I.F 决赛 `produce-008` 预选回忆的 `star * 7.5` 评级加成）。
- **两种输入模式**：
  1. **直评模式（`loadouts` 非空）**：直接评估最多 64 套由调用方拼装好的编成；
  2. **自动预筛模式（`loadouts` 为空、`memories` 非空）**：第一阶段自动过滤租借卡（`isRental`）与不可选卡（`selectable == false`），基于 Master 元数据与投射终考曲线构造多样性候选池并枚举最多 6,000 个无冲突 K 槽组合，强制保留有效基线编成（`baselineMemoryIds` / `recommendedMemoryIds` / `equippedMemoryIds`），选出至多 `maxLoadouts`（默认 20，上限 64）套进入第二阶段 `engine-deck` v2 配对求解。

> Lua 空表兼容：所有数组字段（如 `baseDeck`、`items`、`supportCards`、`drinks`、`future`、`blocked`、`memories`、`loadouts` 及各 `*_ids`）均使用宽松反序列化，直接传入 Lua 空表 `{}` 不会报错。

**输入表 `req`**：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `produceId` | `string` | 是 | — | 培育剧本 ID（`"produce-001"`..`"produce-008"`） |
| `idolCardId` | `string` | 是 | — | 偶像卡 ID |
| `finalExam` | `table` | 是 | — | 终考目标 `{ gimmickId, turn, vocal, dance, visual, scoreCurve: { parameter, vocal, dance, visual }[] }` |
| `producerLevel` | `integer` | 否 | `60` | 制作人等级（决定卡池解锁范围） |
| `baseStats`（别名 `idolStats`） | `StatBlock` | 否 | 全 `0`（回复 `500`） | 基础偶像面板与上限：`{ vocal?, dance?, visual?, maxStamina?, stamina?, vocalGrowthRatePermil?, danceGrowthRatePermil?, visualGrowthRatePermil?, vocalLimit?, danceLimit?, visualLimit?, beforeAuditionRefreshRecoveryPermil?, producePoint? }`。普通模式 `maxStamina` 保底 `20`，预选回忆模式保底 `0` |
| `baseDeck` | `Form[]` | 否 | 偶像固有卡 | 初始牌组 `{ id, upgradeCount?, customizeCount?, customizeGrowEffectIds? }[]`；普通模式下若为空，自动补入 `IdolCard.produceCardId`（+0） |
| `items`（别名 `baseItems`） | `OpenItem[]` | 否 | `[]` | 基础 P 道具 `{ id, fireCount?, fireLimit? }[]` |
| `supportCards` | `OpenSupportCard[]` | 否 | `[]` | 支援卡 `{ supportCardId, permil?, cardSearchId?, filterParameterType? }[]` |
| `drinks` | `OpenDrink[]` | 否 | `[]` | 初始饮料 `{ id, canUse? }[]` |
| `future` | `("lesson" \| "spLesson" \| "event" \| "shop" \| "midterm")[]` | 否 | 按剧本预设全流程 | 终考前日程列表（最多 64 天）；省略或为空表时按 `produceId` 使用内置全流程日程（如 `produce-008` 为 `{"shop", "midterm", "shop"}`） |
| `blocked` | `string[]` | 否 | `[]` | 禁选/排除卡牌 ID 列表 |
| `maxMemories` | `integer` | 否 | `4` | 编成槽位数（H.I.F 预选回忆为 `1`，常规培育为 `4`） |
| `isSelectionMemory` | `boolean` | 否 | `false` | 是否为 H.I.F 预选回忆单槽模式（当任意 `memories[].isSelectionMemory == true` 时也会自动开启） |
| `ratingWeight` | `number` | 否 | `1.0`（评级曲线）或 `15.0`（其他） | 将 `statRatingDelta + extraRatingBonus` 折算进目标效用 `utilityOffset` 的乘数 |
| `poolSize` | `integer` | 否 | `maxMemories == 1` 时 `clamp(maxLoadouts, 16, 24)`，否则 `14` | 自动预筛的多样性候选池大小（钳制在 `[max(maxMemories, 4), 24]`） |
| `maxLoadouts` | `integer` | 否 | `20` | 自动预筛进入第二阶段的最大编成数（钳制在 `1..=64`） |
| `baselineMemoryIds` | `string[]` | 否 | `[]` | 优先保留为基线（`isBaseline = true`）的回忆 ID 组合 |
| `recommendedMemoryIds` | `string[]` | 否 | `[]` | 游戏推荐的回忆 ID 组合（自动加入对比基线） |
| `equippedMemoryIds` | `string[]` | 否 | `[]` | 当前已装备的回忆 ID 组合（自动加入对比基线） |
| `options` | `SolveOptions` | 否 | `maxSamples=72, minSamples=16, zElim=2.0` | 求解器采样与目标配置 |
| `loadouts` | `MemoryLoadoutInput[]` | 二选一 | `[]` | 显式候选编成列表（上限 64 套，非空时优先于 `memories`） |
| `memories` | `MemoryCandidateInput[]` | 二选一 | `[]` | 原始回忆卡候选库（通常来自 `pilot.read.produce_memory_candidates().memories`） |

**`MemoryLoadoutInput`（`req.loadouts[]`）与 `MemoryCandidateInput`（`req.memories[]`）关键字段**：
- `MemoryLoadoutInput`：`{ id?, memoryIds?, conflictKeys?, memoryCards?: MemoryCardSpec[], statBonus?: StatBlock, items?: OpenItem[], examStatusEnchantIds?: string[], extraRatingBonus?: number, isBaseline?: boolean }`
- `MemoryCandidateInput`：`{ memoryId, isRental?: boolean, selectable?: boolean (默认 true), isSelectionMemory?: boolean, star?: integer, conflictKey?: string, statBonus?: StatBlock, produceCards?: MemoryCardSpec[], produceCard?: MemoryCardSpec, items?: OpenItem[], examStatusEnchantIds?: string[], extraRatingBonus?: number }`
- `MemoryCardSpec`：`{ id, phase?: "ProduceStart" | "EndAuditionMid" (默认 "ProduceStart"), valid?: boolean (默认 true), upgradeCount?, customizeCount?, customizeGrowEffectIds? }`

**输出表（`PilotMemoryEvaluation`）**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `bestIndex` | `integer` | 最优编成的 **1-based** 输入序号（可直接索引 `loadouts[res.bestIndex]`） |
| `bestId` | `string` | 最优编成标识（由 `memoryIds` 以 `"+"` 拼接，或 `"loadout-<n>"`） |
| `bestMemoryIds` | `string[]` | 最优编成包含的 `memoryId` 列表 |
| `baselineIndex` | `integer \| nil` | 首个有效基线编成的 **1-based** 序号 |
| `baselineId` | `string \| nil` | 基线编成标识 |
| `baselineDelta` | `number \| nil` | 最优编成相对基线的效用增量（`winnerUtility - baselineUtility`） |
| `eligibleMemoryCount` | `integer \| nil` | 仅自动预筛模式返回：通过过滤与校验的自有回忆数 |
| `prescreenedCount` | `integer \| nil` | 仅自动预筛模式返回：进入组合枚举的多样性池大小 |
| `evaluatedLoadoutCount` | `integer` | 实际进入第二阶段评估的有效编成数 |
| `rankings` | `table[]` | 按效用降序排列的各编成评估结果，每项合并 `ArmScore` 与 `{ index (1-based), id, memoryIds, isBaseline, examUtility, statRatingDelta, extraRatingBonus, utilityOffset, projectedStats }` |
| `rejected` | `{ index: integer, id: string, reason: string }[]` | 未通过冲突或校验的编成列表（`index` 为 **1-based**） |
| `rejectedMemories` | `{ memoryId: string, reason: string }[]` | 自动预筛阶段被剔除的单张回忆卡及原因（直评模式为空表 `{}`） |
| `samples` / `earlyStopped` / `eliminatedArms` / `elapsedMs` | 见上文 | 通用求解元信息 |

**错误条件**：`MASTER_ERROR`、`SOLVER_ERROR`（`loadouts` 与 `memories` 均为空、编成数超过 64、可用回忆少于 `maxMemories`、全部编成被冲突校验拒绝、或 10s 超时）、`CANCELLED`。

```lua
-- 方式 1：已整理为顶层 MemoryEvaluationRequest（含顶层 finalExam）的 JSON 可直接评估：
-- gkpilot eval 'return require("produce.formation").evaluate_memory_loadouts(snapshot)' --snapshot memory_req.json

-- 方式 2：若 --snapshot 传入的是原始 pilot.read.produce_memory_candidates() 导出（memory_candidates.json），
-- 需将嵌套的 forecast / idolStats / baseItems 等字段映射后再调用：
local fc = snapshot.forecast or {}
local blocked = {}
for _, id in ipairs(fc.disabledCardIds or {}) do blocked[#blocked + 1] = id end
for _, id in ipairs(fc.excludedCardIds or {}) do blocked[#blocked + 1] = id end

local res = pilot.solver.evaluate_memory_loadouts({
    produceId = snapshot.produceId,
    idolCardId = snapshot.idolCardId,
    producerLevel = fc.producerLevel or 60,
    isSelectionMemory = snapshot.isSelectionMemory == true or snapshot.stage == "selection_memory_select",
    baseStats = snapshot.idolStats or {},
    finalExam = fc.finalExam,
    baseDeck = snapshot.baseDeck or {},
    items = snapshot.baseItems or {},
    supportCards = snapshot.supportCards or {},
    future = fc.future,
    blocked = blocked,
    maxMemories = snapshot.slotLimitCount or 4,
    recommendedMemoryIds = snapshot.recommendedMemoryIds,
    equippedMemoryIds = snapshot.equippedMemoryIds,
    memories = snapshot.memories,
})
return { best = res.bestMemoryIds, delta = res.baselineDelta, elapsedMs = res.elapsedMs }
```

---

## 分组五：竞技场胜率模拟与编队优化

### `pilot.solver.contest_simulate(req)`

- **可用环境**：离线（`eval --snapshot`）与在线任务均可用（异步、纯 CPU 计算、不访问游戏桥）
- **用途**：基于本机 `.gkmp`（强制 `dumpVersion == 4` 且 `masterHash` 与快照一致）与游戏原生 V2 自动出牌搜索，对竞技场阵容或已完成战报执行 6 种模式的离线分析：
  - `"simulate"`（默认）：蒙特卡洛胜率与分位数估算（可同时评估全部对手，同一轮使用公共随机数 CRN）；
  - `"play"`：按固定种子推演与单个对手的一场完整系列赛，返回逐回合出牌详情；
  - `"replay"`：按战报记录的实录指令逐回合重放，校验得分与结算一致性；
  - `"predict"`：仅使用战报入场数据与角色种子进行独立盲算，事后与实录指令、三属性及胜负比对；
  - `"verify"`：端到端校验——从赛前预览 `preview` 还原入场数据、仅借用战报 `snapshot.battle` 的角色种子盲算，同时核对入场还原精度（`inputExact`）与推演一致性（`aligned`）；
  - `"optimize"`：基于带记忆库（`includeMemories = true`）的预览，对指定对手执行有界坐标搜索，筛选最多 3 支候选编队与原队同种子复评。

> 快照拆包支持：`snapshot`、`preview` 与 `rules` 既可传入裸 `PvpSnapshot` / `PvpRules` 对象，也可直接传入 `gkpilot call pvp_state` 或 `gkpilot eval` 的外层信封（`{ ok = true, data = ... }` / `{ ok = true, data = { result = ... } }`）；`rules` 还支持传入整个带 `rules` 字段的预览对象。若外层信封 `ok == false` 则直接报错。

**输入表 `req`**（`ContestRequest`，拒绝未知字段）：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | :---: | --- | --- |
| `mode` | `"simulate" \| "play" \| "predict" \| "replay" \| "verify" \| "optimize"` | 否 | `"simulate"` | 运行模式 |
| `snapshot` | `PvpSnapshot` | 是 | — | `simulate`/`play`/`optimize` 须为赛前阵容预览（含 `rules`、`own`、`rivals`，不可含 `battle`；`optimize` 额外要求 `own.memories` 与 `own.supportBonusPermyriad`）；`predict`/`replay`/`verify` 须为含 `battle` 的战报快照 |
| `preview` | `PvpSnapshot` | 仅 `verify` 必填 | `nil` | `verify` 专用赛前阵容预览（不可含 `battle`，须含 `rules`、`own`、`rivals`）；其他模式传入会报错 |
| `rules` | `PvpRules` | 否 | `nil` | 仅 `predict` / `replay` 允许传入（用于补齐历史战报缺失的赛季规则，且 `masterHash`、`appVersion`、`configId`、`examSettingId` 须与战报兼容）；`simulate`/`play`/`optimize`/`verify` 传入会报错 |
| `rival` | `"high" \| "middle" \| "low"` | 仅 `verify` 必填 | `simulate` 省略为全部；`play`/`optimize` 默认 `"high"` | 目标对手槽位 |
| `seed` | `integer` (`u32`) | 否 | `1` | 32 位无符号随机种子（相同阵容与场次下可完全复现） |
| `samples` | `integer` | 否 | `128` | 模拟场次（范围 `1..=65536`；`optimize` 初筛阶段固定使用 `min(samples, 32)`，复评使用完整 `samples`） |
| `threads` | `integer` | 否 | `min(CPUs, 12)` | 工作线程数（范围 `1..=64`；`play` 固定 1 线程，审计模式最多 18 线程，`simulate`/`optimize` 不超过 `samples`） |
| `budgetMs` | `integer` | 否 | `60000` | 总时间预算上限（范围 `1..=3600000` 毫秒；超时抛错，不返回不完整批次） |
| `candidateLimit` | `integer` | 否 | `64` | `optimize` 最多评估的候选编队数（范围 `1..=4096`，不含基线） |

**输出表（`ContestResult`）**：

所有模式均包含以下公共顶层字段：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `mode` | `string` | 本次执行的模式 |
| `masterHash` | `string` | 实际校验通过的规则包 `masterHash` |
| `experimental` | `boolean` | 是否为实验性预测/模拟（仅 `"replay"` 为 `false`，其余 5 种模式均为 `true`） |
| `elapsedMs` | `integer` | 总耗时（整数毫秒） |

各模式专属输出字段如下：

- **`mode = "simulate"`**：
  - `seed: integer`、`samples: integer`
  - `rivals: ContestForecast[]`，每项含 `{ slot, name, power, earnedRate, winRate (0..1), expectedPoints (winRate * earnedRate，不含败场扣分), wins, stages: { stage (1-based), winRate, own: Dist, rival: Dist }[] }`，其中 `Dist = { mean, p10, p50, p90 }`。

- **`mode = "play"`**：
  - `seed: integer`、`slot: "high" | "middle" | "low"`、`isWin: boolean`
  - `stages: PlayedStage[]`，每项含 `{ stage (1-based), userBattleScore, rivalBattleScore, userWinBonus, rivalWinBonus, userTotalScore, rivalTotalScore, isWin, own: ContestActor[], rival: ContestActor[] }`。
  - `ContestActor` 含 `{ characterId, idolCardId, seed, score, vocalScore, danceScore, visualScore, turns: { turn, action, cardId, hand: string[], score, evaluation?, searchedNodes }[] }`。

- **`mode = "predict" | "replay" | "verify"`（审计模式）**：
  - `total: integer`（参与校验的角色总数）、`exact: integer`（完全吻合的角色数）、`stageExact: integer`（结算完全吻合的舞台数）、`aligned: boolean`（所有角色、所有舞台结算与整场胜负全部吻合）、`isWin: boolean | nil`、`expectedWin: boolean`
  - 仅 `verify` 额外包含：`inputExact: integer`（赛前还原入场数据吻合的角色数）、`slot: "high" | "middle" | "low"`
  - `stages[]`：每项含 `{ stage (1-based), expectedWin: boolean, isWin: boolean | nil, exact: boolean, settlement?: Settlement, expectedTotals: [userTotal, rivalTotal], own: AuditedActor[], rival: AuditedActor[] }`，其中 `Settlement = { userBattleScore, rivalBattleScore, userWinBonus, rivalWinBonus, userTotalScore, rivalTotalScore, isWin }`。
  - `AuditedActor` 在 `ContestActor` 基础上额外附加：`position`（**1-based** 物理席位）、`exact: boolean`、`expectedScore: integer`、`expectedActions: integer[]`、`expectedAttributes: [vo, da, vi]`、`firstDifference?: string`；`verify` 模式另含 `inputExact: boolean` 与 `simulationDifference?: string`。重放/执行出错时 `score` 与三属性分数可为 `nil`。

- **`mode = "optimize"`**：
  - `slot: "high" | "middle" | "low"`、`seed: integer`、`samples: integer`
  - `searchSeed: integer`（`seed XOR (1 << 22)`）、`searchSamples: integer`（`min(samples, 32)`）
  - `reevaluationSeed: integer`（等于 `seed`）、`reevaluationSamples: integer`（等于 `samples`）、`reevaluated: integer`（复评编队数，含基线，最多 `4`）
  - `baselineWins: integer`、`wins: integer`、`baselineWinRate: number`、`winRate: number`（均为复评结果）
  - `evaluated: integer`（初筛评估的候选数，不含基线）、`excluded: integer`、`unknownStrategyPairs: integer`（因缺少组合策略表而未评估的主副配对数）、`provenOptimal: boolean`（恒为 `false`）
  - `teams: { stage: integer, slots: ({ main: MemoryRef, sub?: MemoryRef, mean: number } | nil)[] }[]`，其中 `MemoryRef = { memoryId, characterId, idolCardId }`，未占用的已解锁槽位为 `nil`。

**错误条件**：`MASTER_ERROR`（未加载、非 v4 规则包或 `masterHash` 不一致）、`SOLVER_ERROR`（参数超界、模式与 `preview`/`rules`/`rival` 组合非法、阵容冲突、不支持非 `V2` 搜索版本或超过 `budgetMs`）、`CANCELLED`。

```lua
-- 离线估算胜率：
-- gkpilot eval 'return pilot.solver.contest_simulate({ mode = "simulate", snapshot = snapshot, seed = 42, samples = 128 })' --snapshot preview.json
local res = pilot.solver.contest_simulate({
    mode = "simulate",
    snapshot = pvp,
    seed = math.random(0, 0xffffffff),
    samples = 128,
})
for _, rival in ipairs(res.rivals) do
    pilot.log(string.format("%s: winRate=%.1f%% (%d/%d) expectedPoints=%.1f",
        rival.slot, rival.winRate * 100, rival.wins, res.samples, rival.expectedPoints))
end
```

---

## 常见错误码速查

在 Lua 中使用 `pcall` 调用 `pilot.solver.*` 时，底层 `PilotError` 会作为错误对象抛出（记录到 `steps.jsonl` 时映射为以下 `errorCode`）：

| `errorCode` | 常见触发场景 |
| --- | --- |
| `MASTER_ERROR` | 本地 `data/master.gkmp` 不存在、校验和不匹配、竞技场规则包非 v4 或 `masterHash` 与快照不一致 |
| `SOLVER_ERROR` | 请求参数缺失/越界、`LiveExamStepOptions` 组合非法、培育快照缺预测/不支持剧本、10s 牌组求解超时、竞技场超时或阵容校验失败、`solve_live_exam` 未处于考试中 |
| `CANCELLED` | 任务被用户停止或离线求解器被取消（**脚本不应吞掉取消并伪装成功**） |
| `BRIDGE_DISCONNECTED` / `GAME_TIMEOUT` / `BRIDGE_ERROR` | 仅 `solve_live_exam` 读取 `exam_state` 时可能触发 |
