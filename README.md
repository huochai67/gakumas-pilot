# gakumas-pilot

面向《学园偶像大师》（Gakumas）的 **0-LLM 高速自动化自动驾驶仪**：
- **Rust 单核引擎（`pilot-core`）**：统一 `State/Action` 抽象契约、不可绕过 `SafetyGuard` 安全护栏、轻量 `steps.jsonl` + 异常环形快照、直链 [`gakumas-engine`](https://github.com/huochai67/gakumas-engine)（Zero-NN `seedlock` 求解器与 `.gkmp` MasterPack 增量自编）。
- **Tauri 2 桌面 GUI + 同源 CLI（`gkpilot`）**：单核直嵌；GUI 运行时开放本地控制口（支持最小化到托盘），`gkpilot` CLI 自动附着复用会话避免并发抢占，未开 GUI 时独立无头直连游戏桥，适合外部 AI Agent 直接调用。
- **Lua 5.4 任务脚本**：日常、活动和策略修改后下次运行生效。`configSchema` 自动生成配置表单；商店与培育实况由桌面端直接展示，不再读取脚本的 `ui` 字段。
- **BepInEx 6 游戏桥（`GakumasPilotBridge.dll`）**：推送界面变化，提供游戏数据和操作。任务通过状态变化和限时复查确认结果。

---

## 快速构建

### 1. 编译薄桥插件（`GakumasPilotBridge.dll`）

本版需要 **协议 v2**。请同时更新游戏桥、桌面端、CLI 和脚本。游戏更新后，先启动一次新版游戏，让 BepInEx 生成该版本的 `interop`。用同一游戏目录编译和部署插件，再重启游戏。旧版 DLL 不校验交易目标，新客户端会拒绝连接。

```powershell
Copy-Item Directory.Build.props.example Directory.Build.props
# 编辑 Directory.Build.props 指向你的 DMM 游戏根目录（含 BepInEx/core 与 BepInEx/interop）
dotnet build plugin/GakumasPilotBridge/GakumasPilotBridge.csproj -c Release
Copy-Item plugin/bin/Release/net6.0/GakumasPilotBridge.dll "<GakumasRoot>\BepInEx\plugins\"
```

### 2. 构建前端与 Rust 工作区

Cargo 从 GitHub 拉取 `gakumas-engine` 与 `gakumas-deck`（`engine-deck`）的 `main` 分支，具体提交由 `Cargo.lock` 锁定，无需在本项目同级克隆引擎。首次升级后请更新桥接插件（`GakumasPilotBridge.dll`）并运行 `gkpilot master-sync` 刷新规则包。培育中的选卡决策由内置 `engine-deck` v2 求解器统一驱动：支持技能卡奖励的拿取 / 跳过（Skip）/ 动态重抽（Reroll 期权价值），以及强化、删卡、换卡、改造与商店多轮购买（含商店强化与删卡，依赖新版游戏桥）；同时提供离线的回忆卡编成评估接口（`pilot.solver.evaluate_memory_loadouts` / `scripts/produce/formation.lua`），决策记录随 `produce_deck_decision` 写入 `steps.jsonl`，不需要外部选卡程序或排行榜文件。

```powershell
# 构建 React + Tailwind + CodeMirror 6 UI
npm --prefix ui install
npm --prefix ui run build

# 运行全仓单元测试
cargo test --workspace

# 编译 CLI (gkpilot) 与 Tauri 2 GUI (gakumas-pilot)
cargo build --release --workspace
```

### 3. 常用 CLI 命令（供人工或外部 AI Agent）

```powershell
# 查看状态（若 GUI 在线自动附着，离线自动直连游戏桥）
.\target\release\gkpilot.exe status
.\target\release\gkpilot.exe state

# 列出与运行热重载 Lua 脚本
.\target\release\gkpilot.exe scripts
.\target\release\gkpilot.exe run daily/run_all.lua

# 秒测单段 Lua 5.4 调试代码
.\target\release\gkpilot.exe eval 'return pilot.read.daily_state()'

# 同步最新内存 Master 表并重编 .gkmp
.\target\release\gkpilot.exe master-sync

# 导出某次运行的排障包 JSON
.\target\release\gkpilot.exe export-bundle
```

## 考试思考强度

在「培育 → 考试策略」或「偶像之路 → 挑战设置」选择思考强度。培育会自动保存，爬塔只有点击「保存配置」才会改变下次的设置。两处也可以在「脚本配置」中修改。

新配置默认选「自动」，课程使用快速，期中使用均衡，期末和爬塔使用深入。手动选择其余四档时，该任务的所有考试沿用同一档。**界面显示的是每次重新规划的预计时间**，已有计划可以复用时，出牌无需重新搜索。

| 档位 | `solverEffort` | 目标模拟步数 | 初始预算 | 校准后的预算范围 |
| --- | --- | ---: | ---: | ---: |
| 快速 | `fast` | 125 万 | 100 ms | 50–400 ms |
| 均衡 | `balanced` | 500 万 | 350 ms | 100–1,400 ms |
| 深入 | `deep` | 2,000 万 | 1,500 ms | 350–6,000 ms |
| 极致 | `max` | 6,000 万 | 4,500 ms | 1,000–12,000 ms |

Pilot 根据本机实际搜索的模拟步数和用时估计速度，按考试阶段和线程数分别校准。缓存回放、选卡、降级、提前结束及用时异常的结果不参与校准。同一场考试保持预算稳定，新样本用于后续考试。预算限制的是求解器的搜索时间，实际步数、总耗时和得分会随局面及机器负载变化。各档沿用相同的 Open-GNRPA 搜索层级，Seedlock 使用原有参数。

校准统计保存在数据目录的 `open-gnrpa-calibration.json`，不包含玩家信息和考试快照。离线预览只读取统计，不运行考试或写入配置。更新引擎或切换构建模式后将重新校准。

旧配置中的正数 `solverBudgetMs` 继续生效，界面显示「自定义」。可以输入 50 至 30000 的整数毫秒，或点选任意档位恢复自动校准（`solverBudgetMs = 0`）。CLI 单次传入 `solverEffort` 可覆盖已保存的固定时间，同时传入正数 `solverBudgetMs` 时优先使用固定时间。单次参数不会改写偏好。

```powershell
# 离线预览。effort.json 的内容为 {"scope":"produce","solverEffort":"auto"}，爬塔使用 "tower"
.\target\release\gkpilot.exe eval 'return require("lib.solver_effort").preview(snapshot)' --snapshot .\effort.json

# 仅本次运行使用指定档位
.\target\release\gkpilot.exe run produce/run_produce.lua --args '{"solverEffort":"balanced"}'
.\target\release\gkpilot.exe run events/tower.lua --args '{"characterId":"hski","solverEffort":"deep","maxFloors":1,"autoRetire":false}'
```

## 培育轨迹与求解偏差

在「培育」的开局设置中可分别开启「自动选择支援卡」和「自动选择回忆卡」，默认均关闭。游戏会用推荐编成替换对应卡组，回忆卡只用自有卡。手动步骤可在游戏中完成并进入下一页后继续。**两项都开启时，点击「开始培育」会先核对两组编成，再直接消耗 AP 开局，无需再次确认。**「仅准备阵容」始终停在开局前。需更新桥接插件和运行端，临时试用可执行 `gkpilot run produce/run_produce.lua --args '{"mode":"prepare","autoSelectSupportCards":true,"autoSelectMemoryCards":true}'`。

完整培育会将游戏当前选中的照片保存为回忆。**游戏会删除其余未保存的照片**。脚本仅确认匹配的回忆保存弹窗，等待生成、关闭详情、处理奖励和成就、关闭已识别的排名提示并返回主页。保存请求只提交一次，未确认回忆或未回到主页会返回未完成。仅续跑结算时使用 `gkpilot run produce/run_produce.lua --args '{"mode":"settle","produceRunId":"原局号"}'`，此模式不会开新局。已经点过「生成」且正停在回忆展示动画时，增加参数 `"resumeAnimation":true`。

使用新版 CLI 或桌面端运行 `produce/run_produce.lua`。脚本配置中的「记录培育轨迹和牌组决策」默认开启。双击 [tools/produce-report.html](tools/produce-report.html)，在浏览器中选择 `runs/<runId>` 单次运行目录，或导入「运行记录」导出的排障包。点击每日行动查看选项、属性、牌组、选卡评分与后续观测。页面在本地解析文件，旧版日志仅按原有字段显示。

| 文件 | 内容 |
| --- | --- |
| `manifest.json` | 格式版本、构建时 Pilot 提交、锁定的引擎提交、已知的 Master 版本、有效配置、运行状态与退出原因 |
| `produce.jsonl` | 按发生顺序追加的日程、事件、奖励、商店、改造、牌组增量、考试和结算 |
| `exams/01_lesson.jsonl` 等 | 每次求解的实机输入、参数、输出、二次选牌候选和实际发出的动作及回复 |
| `mismatches/*.json` | 偏差现场，每份独立保存对应的原计划起点、最近至多四次决策及动作回执、当前观测与差异 |
| `steps.jsonl` 与 `incident_*.json` | 原有调用与排障记录。`solver_step.params.mismatch` 指向对应的偏差文件 |

**关联规则**

- `runId` 对应一次脚本执行。`produceRunId` 默认等于首次运行的 `runId`。同一次人工接管后继续执行会保留关联。另起脚本续跑时，在本次运行参数中传 `{"produceRunId":"上一段的 produceRunId"}`。游戏进度没有可靠的全局局号，程序不会根据角色和剧本猜测归属。使用 `python tools/produce_report.py runs/<首段> runs/<续跑段>` 将同局多段已结束的记录按时间汇总，在首段目录生成带数据的 `produce-report.html`。原始日志不会改写。
- `stepNumber` 对应培育进度。`day_start` 在提交日程前写入，`produce_day` 在观察到下一日程、自动推进、结算或退出时写入。用 `choice`、`options`、`before`、`after`、`delta` 分析决策和收益。日程选择时 `before.stepNumber` 可能是上一步，外层编号取待选日程。`origin=first_observation` 表示自动步骤或中途接管。没有同一步结束快照时只保留可用的 `lastObserved` 或 `nextObservation`，缺失值不能当作零。牌组在状态的 `deckContext.cards`，按 `number` 区分同名牌。
- 用 `decisionId` 关联候选、决策、请求和观测。奖励和商店的 `produce_deck_decision.data` 包含 `offer`、`scores`、`mean`（如有）和 `decision`。按 `indexBase` 解读索引。`card_observed` 表示后续观察到相符的新卡，多个同时变化会标注 `ambiguous`。自动效果也可能增加同名牌，不能仅凭请求或观测点认定因果。
- 考试按 `runId + examNumber + actionNumber` 关联，每个决策可有多条动作回复。检查偏差时先读 `differences`、`expected` 和 `current.liveState`，再查 `history` 与 `planOrigin`。旧计划中的回合、分数、体力、余下出牌次数和手牌直接来自求解器队列，随机数与部分状态来自原动作和选牌序列的确定性回放。重规划后的 `current.decision.raw.scoreDiff` 可能为零。只比较实际可观测字段，预算或目标变化引起的重新规划单独处理。动作拒绝、投递不确定、求解降级和已确认的终局分差也会单独留档。
- `recordDeckDecisions=false` 关闭培育观察器及额外检查点。独立的求解输入、动作与偏差诊断仍记录。排障包 v2 的 `capture` 按相对路径包含这些文件，JSONL 转为数组。完整快照会增加磁盘占用，外发前请检查其中的配置、游戏数据和排障信息。

### 离线复现偏差

在仓库根目录运行 `cargo run --locked -p pilot-core --example replay_mismatch -- <切片文件> data/master.gkmp [对应的考试.jsonl]`。工具读取匹配的本地规则包，不连接游戏。对含原计划的偏差切片，工具重放原动作和选牌序列，并将重建的预测与切片中的旧预测比较。若指定对应考试文件，会对整个计划期间的缓存命中步骤比较手牌、牌库、弃牌区等卡牌 ID 和强化等级，输出从零开始的首个差异索引。否则只比较切片中的历史窗口。降级切片会从当时的实机局面独立尝试一次 Open-GNRPA 求解。只有动作回复或结算信息的切片不适用于此工具。

## 成就进度

更新游戏桥及 CLI 或桌面端，重启游戏并登录后即可读取，无需打开成就页面。查询只返回当前账号可见的成就，不会领取奖励。

```powershell
.\target\release\gkpilot.exe call achievement_list
.\target\release\gkpilot.exe eval 'return pilot.read.achievement_list({category="Idol", characterId="hski"})'
```

`pilot.read.achievement_list()` 默认返回全部可见成就。可组合传入 `category`（`Idol`、`Produce`、`Other`）、`characterId` 和成就 `id`。结果中的 `count` 是匹配条数，`completedCount` 是所有档位均已达成的条数。登录前或数据未就绪时查询报错。

每条 `items[]` 包含名称、分类、角色 ID、解锁状态 `unlocked` 和当前进度 `progress`。`completedTiers` 是已达成档数，`completed` 表示全部达成。`description` 显示首个未达成档位的条件，全部达成后显示最后一档。每档 `tiers[]` 分别给出门槛 `threshold`、是否达成 `completed` 和是否已领奖 `received`。

## 偶像之路

更新游戏桥、桌面端或 CLI 及脚本，重启游戏并确保本地规则包已同步。从侧栏打开「偶像之路」，在进度列表选择角色或「全角色」，点击「开始爬塔」。面板与「脚本配置」共用设置，未保存的改动仅用于本次运行。可以从游戏主页、偶像之路选人页或任意角色的楼层列表启动。任务开始时先返回主页，再进入偶像之路选择目标角色。此任务不参加一键日常。

进度条显示已通关层数与总层数，皇冠表示所有楼层都已取得 3 星。面板通过 `tower_progress` 读取账号记录，进入角色后用实际楼层列表核实进度。考试时显示当前回合、得分、开局预测和目标星级对应的对手分数。缺失的进度显示为「—」。

选择「全角色」按面板名单顺序轮流爬塔。当前角色没有可挑战的楼层、未通过或弃考时，换下一位。不可选的角色会跳过。单次层数上限由所有角色共享，补星、失败和弃考也计入，跳过不计入。取消、断线、目标改变或无法确认结果时停止整批任务。CLI 示例为 `gkpilot run events/tower.lua --args '{"characterId":"all","maxFloors":3,"autoRetire":false}'`。

脚本从最低的未满 3 星楼层开始，按楼层号升序补星和挑战新楼层，跳过满星层和今天已经尝试过的补星层。每层使用游戏自带的自动组卡。**自动组卡会替换当前编队，游戏不会保留原编队。** 脚本核对组卡结果与实际装备的主副记忆后开考。自动档采用「深入」强度。胜利后核对楼层记录是否保留历史最佳星数，再继续挑战。未通过时结束结算并停止该角色的挑战，不点击重试。

同一账号、角色、楼层在同一游戏日的种子固定。脚本在本地 `config/events.tower.attempts.json` 记录已提交的挑战。重启任务也会跳过当天已尝试的楼层，按游戏每日重置时间恢复。若开考后连接中断或结果不明，请手动核对当前进度。记录仅覆盖使用该配置目录发起的自动挑战。

如果任务中断时已进入结算页，可以从该页重新启动。脚本会核对当天的账号、角色、塔和楼层记录，完成原场次的结算，再返回主页开始所选任务。结算时会处理同一角色的制作人排名更新弹窗。未匹配到挑战记录、遇到未知弹窗或考试仍在进行时，需要手动处理。

开考后、首次出牌前，脚本汇总每名对手的逐回合得分，用 Open-GNRPA 首次求解的预计总分估算名次。未通关时以 1 星为目标，已有 1 星或 2 星时分别以 2 星或 3 星为目标。可在 `exams/*.jsonl` 的首条 `solver_step` 查看 `liveState.opponents` 和 `decision.expectedScore`，在 `steps.jsonl` 的 `produce_exam_result` 中查看预测和实际结果。

**自动弃考默认开启，已保存的开关设置优先。** 桌面端启动任务时仍需确认本次授权。预计名次达不到下一颗星的要求时，脚本会在出第一张牌前弃考。预测可能有误，弃考会清除本场进度。确认已返回同一角色的楼层列表、游戏已结束该场考试且原有星数未变后，该角色的结果标记为 `status = "retired"`，当天不重试。数据不完整、同分或未锁定种子时继续考试。若名次达标但目标星级另有触发条件，也会继续考试，以实际结算为准。

CLI 启用自动弃考时需授权，例如 `gkpilot run events/tower.lua --args '{"characterId":"hski","autoRetire":true}' --confirm-danger`。此标志为整次脚本运行授权，仅用于可信脚本。无需关闭全局破坏性操作护栏。

「单次最多挑战层数」默认为 0，表示不设上限。例如只挑战花海咲季的一层，使用以下命令，参数不会覆盖保存的选择。

```powershell
gkpilot run events/tower.lua --args '{"characterId":"hski","maxFloors":1,"autoRetire":false}'
```

## 竞技场

「竞技场」页面提供胜率估算、最优编成计算和自动挑战。连接游戏，打开游戏中的竞技场对手列表或编成页面并关闭弹窗，页面会自动同步当前赛季规则、阵容、排名、积分和剩余挑战次数。点击「估算胜率」或「计算最优编成」只在本机模拟，不修改游戏编队也不消耗挑战次数。断开连接或离开页面后暂停同步，阵容、对手或规则变化后原结果失效。

「最优编成计算」会读取自有竞技场记忆库，先按舞台规则、属性倍率曲线和技能卡去重质量初筛各角色的主副记忆组合，再通过游戏桥只读接口 `pvp_resolve_pairs` 解析每个候选主副组合的原生出牌策略与合算战力，随后使用原生自动出牌引擎并行多阶段筛选，并在满足全部编成约束（物理记忆唯一、主位偶像卡唯一、同舞台角色唯一、跨舞台同角色限制及舞台流派限制）的前提下全局求解三舞台编成，最后用独立种子复评并输出与当前编成的分数、战力及对手胜率对比。支持「赛季总分最优（通用编成）」与「针对上位/中位/下位对手最高胜率」两种目标；在编成页面（`PvpRateUnitEdit`）也可直接计算赛季总分最优。计算完成后可在确认后一键「应用推荐编成」（或应用任意备选方案），游戏桥在写入前会重新核验全部记忆、赛季规则与编成约束，保存后自动重读实机编队核验所有槽位。旧版游戏桥缺少 `pvp_resolve_pairs` 或 `pvp_apply_formation` 时默认拒绝执行，需更新并重启游戏桥。

「自动挑战」使用日常竞技场脚本，确认开始后会消耗游戏内挑战次数。每场重新读取阵容和次数，按所选策略决定对手，不直接使用上次估算结果。场次上限为 0 表示使用全部剩余次数。面板启动的任务正常结束后停留在对手列表，显示已核实的胜负和剩余次数。若提示需要人工核对，请先检查游戏现场，不要重复提交。

面板修改只用于本次运行，点击「保存为日常策略」才会更新一键日常使用的配置。实验性预测与手动估算共用页面上的模拟场次，按预测挑战至少需要 2 场并单独开启授权。

页面估算和日常任务的实验性预测每次都会重新随机抽样，同一轮的对手共用一组样本。重复估算时结果可能略有波动，增加模拟场次可以减小波动。估算不能预知下一场胜负。

升级后请更新游戏桥、重启游戏并运行 `gkpilot master-sync --force`。旧缓存无法证明资源条件评分表已读取，不能用于新版竞技场估算；若发现不支持的规则，估算会停止。

### 离线 CLI

离线 CLI 可用 `--seed` 指定种子，在阵容和场次相同时复现估算结果。编队搜索仅比较有限候选，不保证全局最优。回放使用实录动作；独立预测只使用初始信息与种子，模拟结束后再比较实录。旧战报缺少规则时通过 `--rules` 指定同版本的赛前阵容。

```powershell
gkpilot contest preview.json --mode simulate --seed 42 --samples 128
gkpilot contest preview.json --mode play --seed 42 --rival middle
gkpilot contest inventory.json --mode optimize --rival high --samples 32 --candidate-limit 64
gkpilot contest inventory.json --mode optimize_formation --objective season_score --samples 64 --pair-limit 96 --pair-strategies pairs.json
gkpilot contest inventory.json --mode optimize_formation --objective season_score --samples 64 --pair-limit 96 --allow-inferred-strategy
gkpilot contest-optimize --objective season_score --samples 64 --pair-limit 256
gkpilot contest-optimize --objective rival_win_rate --rival high --samples 64
gkpilot contest-apply opt_result.json
gkpilot contest-apply opt_result.json --alternative 1
gkpilot contest battle.json --mode replay
gkpilot contest battle.json --mode predict --rules preview.json
```

`verify` 用于核对一次实际对战的完整链路：先保存赛前阵容，对战后保存对应战报，指定当时对手所在的位置，例如 `gkpilot contest battle.json --mode verify --preview preview.json --rival high`。它从预览还原双方各位置的入场数据，只取战报中的角色种子进行盲算，再核对指令、三属性、结算和整场胜负。`inputExact` 是入场数据吻合的角色数，`aligned` 表示全部吻合；校验有差异时 CLI 返回非零退出码并保留报告。

编队搜索只考虑能确认出牌策略的组合。先按独立种子初筛，最多选 3 支候选队与原队用请求指定的种子和场次重新比较。`winRate` 与 `baselineWinRate` 都是复评值，`unknownStrategyPairs` 列出因缺少组合策略而未评估的配对数。

Lua 使用 `pilot.solver.contest_simulate({mode="simulate", snapshot=snapshot, seed=42, samples=128})`。日常任务默认仍按最低战力选择；可选最高胜率、最高期望胜奖或满足最低胜率后积分最高。模拟失败、未达到阈值或阵容变化时不改选其他人挑战。若发现上次未处理的对局，或无法核实本场结果和扣次，日常任务停止并保留当前界面，请手动核对后再运行。

### 采集快照

离线 CLI 使用的快照包含玩家名和记忆标识，分享前请脱敏。更新游戏桥并停留在竞技场对手列表，关闭弹窗后执行：

```powershell
.\target\release\gkpilot.exe eval 'return pilot.read.pvp_state({includeLineups=true})'
```

只读取当前编队，不发起挑战。`rules` 包含赛季舞台、倍率表、公共牌和自动出牌搜索参数，`own.teams` 与 `rivals[].teams` 按 `stage` 对应舞台，保留各位置的主副记忆、技能卡改造、P 道具和能力倍率。我方启用的卡牌转换在 `own.conversions`，对手的转换在各位置的 `conversions`。缺少 `rules` 时不要用综合力代替阵容。无参数的 `pvp_state()` 仍只读摘要。快照不包含下一场的实际随机种子或预测胜率。

`memoryCards` 和 `memoryItemIds` 是每个位置的记忆合并结果，不含公共牌和舞台道具。不要直接拼接主副记忆。赛前的三属性倍率是预览值，入场时还会取整。

编队搜索用 `pilot.read.pvp_state({includeLineups=true,includeMemories=true})`，普通胜率模拟不需要读取记忆库。

在「対戦履歴 → 対戦詳細」的比赛结果页执行 `return pilot.read.pvp_state({includeResult=true})`，可读取 `battle`，核对已完成比赛的入场牌组、倍率、各位置种子、出牌下标和分数。不能同时请求赛前和赛后数据。

## 每日商店

「商店 → 按最大数量购买」默认开启。每种符合筛选规则的限购商品按剩余限额、当前单价和金币余额一次购买，关闭后每种只买 1 份。不限次商品每次运行最多买 1 份。免费礼包领取规则不变。首次使用批量购买前请更新游戏桥并重启游戏。

## 硬币扭蛋

在「脚本配置 → 硬币扭蛋机」设置**每台抽取数量**（`drawCount`，正整数，默认 1）。例如选中两台并设为 5，每台最多抽 5 次；余额不足或游戏单次上限更低时按较小值抽取，不会自动分批。需要更新支持数量校验的游戏桥并重启游戏。单独运行和一键日常使用同一份配置。

## 适配活动

自定义活动脚本可以在 `run(ctx)` 中调用 `require("lib.exchange").run(opts)`，用 `exchangeId` 指定兑换所，`priority` 列出按顺序兑换的商品 ID 或完整名称，`reserve` 指定每种货币的保留数量。

在「游戏检查器」读取 `exchange_items` 并保存为 JSON。将示例中的兑换所和商品 ID 替换为快照中的值，即可离线预览购买计划，不调用游戏，也不写入脚本配置。

```powershell
.\target\release\gkpilot.exe eval 'return require("lib.exchange").plan(snapshot, {exchangeId="winter", priority={"ticket"}, reserve=20})' --snapshot exchange.json
```

**新流程**：开启开发者模式后，在 Lua 编辑器新建活动，或在 `scripts/events/` 下添加 `.lua` 文件。返回带 `id`、`name`、`run(ctx)` 的表；参数表单 `configSchema` 可选。辅助模块放 `scripts/lib/`。例如，只读取当前活动商品：

```lua
local pilot = require("pilot")
return {
  id = "events.catalog",
  name = "查看活动商品",
  run = function()
    return pilot.read.exchange_items()
  end,
}
```

检查器支持采集控件、复制 Lua 代码和对比两次状态。在 Lua 编辑器中，「执行选段」只运行选中的代码。没有选中代码时，「执行全文」运行整个文件，不会自动调用 `run`。要执行已保存的任务，请点「运行任务」。在线操作用 `lib.nav.goto_screen`、`lib.ui.wait_until`、`lib.dialog.dismiss_rewards` 等标准库能力。`status = "requested"` 仅表示输入已发出，不代表已到账。失败时在「运行记录」查看 Lua 行号、画面、顶层弹窗和前序操作。

## Lua 脚本与接口文档

完整的 Lua 5.4 脚本开发规范、运行时与桥接 API 参考位于 `docs/lua/`：

- [总览、脚本规范与核心运行时 API](docs/lua/README.md)（目录布局、热重载、`configSchema` 与 `pilot.config.*`、`pilot.wait.*`、`pilot.nav.*` 及安全/投递模型）
- [只读桥接接口与快照模型](docs/lua/read-api.md)（`pilot.read.*`、`GameSnapshot` 与 `BridgeEvent`）
- [操作桥接接口与安全护栏](docs/lua/act-api.md)（`pilot.act.*`、`SafetyGuard` 与 `ActionResult`）
- [原生求解器接口](docs/lua/solver-api.md)（`pilot.solver.*` 在线与离线求解 API）
- [内置工具库与开发实战](docs/lua/stdlib.md)（`scripts/lib/*.lua` 全部标准模块参考与脚本示例）
