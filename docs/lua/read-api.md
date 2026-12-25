[← 返回总览](./README.md)

# 只读桥接接口与数据模型 (`pilot.read.*`)

本文档涵盖 `require("pilot")` 中暴露的全部 **35 个**只读桥接接口（与 `crates/pilot-core/src/guard.rs` 中的 `READ_METHODS` 一一对应），以及状态快照 `GameSnapshot` 和桥接推送事件 `BridgeEvent` 的完整数据模型。

相关文档：[总览与核心运行时](./README.md) · [操作桥接接口与安全护栏](./act-api.md) · [原生求解器接口](./solver-api.md) · [内置 Lua 工具库](./stdlib.md)

---

## 目录与方法速查

| 业务域 | 方法 | 参数 | 主要用途 | 前置页面 / 负载提醒 |
| --- | --- | --- | --- | --- |
| **通用状态与 UI 检查** | [`pilot.read.state()`](#pilotreadstate) | 无 | 实时读取游戏核心状态快照并更新 `StateStore` | 任意页面（未登录可读） |
| | [`pilot.read.layout(params?)`](#pilotreadlayoutparams) | `includeInactive?` | 导出当前场景可点击/含文本 UI 节点树 | 任意页面；**大负载**（上限 1200 节点） |
| | [`pilot.read.find(params)`](#pilotreadfindparams) | `pattern` | 按节点名子串搜索 Canvas 下的 UI 对象 | 任意页面（上限 200 条） |
| | [`pilot.read.screenshot()`](#pilotreadscreenshot) | 无 | 截取游戏当前画面 PNG Base64 | 任意页面；**大负载** |
| **账号、日常与社团** | [`pilot.read.account()`](#pilotreadaccount) | 无 | 读取玩家账号、金币、宝石、AP 等基础信息 | 需登录；任意页面 |
| | [`pilot.read.ap_recovery_state(params?)`](#pilotreadap_recovery_stateparams) | `itemId?` | 读取 AP 回复饮料报价、库存与消费弹窗状态 | 需登录；无参需打开 AP 消费弹窗 |
| | [`pilot.read.daily_state()`](#pilotreaddaily_state) | 无 | 读取日常打工进度、待领金币与宝石余额 | 需登录；任意页面 |
| | [`pilot.read.gift_list()`](#pilotreadgift_list) | 无 | 读取当前礼物箱列表（上限 200 条） | 需停留礼物箱页（`PresentTop`） |
| | [`pilot.read.mission_list(params?)`](#pilotreadmission_listparams) | `category?` | 读取任务列表（上限 400 条）与当前任务标签 | 需登录；`activeCategory` 需停留任务页 |
| | [`pilot.read.achievement_list(params?)`](#pilotreadachievement_listparams) | `category?`, `characterId?`, `id?` | 按条件筛选当前账号可见的成就与分档进度 | 需登录；任意页面 |
| | [`pilot.read.club_state()`](#pilotreadclub_state) | 无 | 读取社团请求/捐赠状态与道具选择器状态 | 完整状态需停留社团页（`GuildTop`） |
| | [`pilot.read.capsule_state()`](#pilotreadcapsule_state) | 无 | 读取 4 台日常硬币扭蛋机解锁、余额与可抽次数 | 需停留硬币扭蛋页（`CoinGashaTop`） |
| | [`pilot.read.support_list()`](#pilotreadsupport_list) | 无 | 读取自有支援卡列表与详情页强化就绪态 | 需登录；强化态需停留支援卡详情页 |
| **商店与兑换所** | [`pilot.read.shop_list()`](#pilotreadshop_list) | 无 | 读取礼包商店或宝石商店商品列表与免费校验 | 需停留 `ShopList` 或 `ShopJewel` |
| | [`pilot.read.exchange_items()`](#pilotreadexchange_items) | 无 | 读取并核验当前每日/活动兑换所全部商品报价 | 需停留每日/活动兑换所商品页 |
| **培育准备与编成** | [`pilot.read.produce_catalog()`](#pilotreadproduce_catalog) | 无 | 读取可见剧本、可用角色与全部自有 P-Idol 卡 | 需登录；**大负载**（内建 30s 缓存） |
| | [`pilot.read.produce_prepare_state(params?)`](#pilotreadproduce_prepare_stateparams) | `includeFormation?` | 读取开局准备流所在页与可选编成校验信息 | 任意页面 |
| | [`pilot.read.produce_memory_candidates()`](#pilotreadproduce_memory_candidates) | 无 | 读取全部可选自有回忆卡/HIF 预选回忆及属性牌组 | 需停留回忆卡/预选回忆选择页；**大负载** |
| **培育主流程与子页** | [`pilot.read.produce_state(params?)`](#pilotreadproduce_stateparams) | `includeDeckContext?`, `includeDeckForecast?`, `includeEvaluation?` | 读取培育宏观状态、三围、饮料及可选牌组/预测/结算评分 | 需登录；开启扩展参数为**大负载** |
| | [`pilot.read.produce_schedule()`](#pilotreadproduce_schedule) | 无 | 读取全周期每日日程、课程/事件收益预测与考试目标 | 需进行中培育；**大负载** |
| | [`pilot.read.produce_options()`](#pilotreadproduce_options) | 无 | 读取当前待选日程可选格子与休息可用性 | 需进行中培育 |
| | [`pilot.read.produce_event()`](#pilotreadproduce_event) | 无 | 读取培育事件选项文本、数值收益与点击就绪态 | 需停留培育事件页 |
| | [`pilot.read.produce_reward()`](#pilotreadproduce_reward) | 无 | 读取奖励三选一列表、重抽/排除/跳过与领取按钮状态 | 需停留奖励选择页 |
| | [`pilot.read.produce_shop()`](#pilotreadproduce_shop) | 无 | 读取普通商店或幕间商店商品列表、价格与刷新状态 | 需停留培育商店/幕间页 |
| | [`pilot.read.produce_outing()`](#pilotreadproduce_outing) | 无 | 读取外出/营业候选项的体力、P 点与粉丝数 | 需停留外出页或处于外出步 |
| | [`pilot.read.produce_cards()`](#pilotreadproduce_cards) | 无 | 读取当前培育牌组及技能卡改造页/浮层状态 | 需进行中培育 |
| | [`pilot.read.produce_drink_max()`](#pilotreadproduce_drink_max) | 无 | 读取 P 饮料溢出选择弹窗中的持有/新增饮料 | 需处于饮料溢出弹窗 |
| | [`pilot.read.produce_live_state()`](#pilotreadproduce_live_state) | 无 | 读取培育结算 Live 演出播放与跳过确认状态 | 任意页面（演出外返回 `inactive`） |
| **考试与实时牌局** | [`pilot.read.exam_state()`](#pilotreadexam_state) | 无 | 读取实时考试全量局面（供求解器）与选牌浮层 | 需处于考试中（选牌浮层课外亦可）; **大负载** |
| | [`pilot.read.exam_hand()`](#pilotreadexam_hand) | 无 | 读取考试当前手牌、饮料与选牌浮层（轻量版） | 需处于考试中 |
| | [`pilot.read.exam_forecast()`](#pilotreadexam_forecast) | 无 | 调用游戏原生单步预测评估当前每张手牌 | 需处于考试中 |
| | [`pilot.read.exam_result()`](#pilotreadexam_result) | 无 | 读取试镜结算成绩或课程实际目标分 | 需处于试镜/课程结算页 |
| **偶像之路（爬塔）** | [`pilot.read.tower_progress()`](#pilotreadtower_progress) | 无 | 读取账号各角色爬塔总层数、通关数与总星数 | 需登录；任意页面 |
| | [`pilot.read.tower_state(params?)`](#pilotreadtower_stateparams) | `characterId?` | 读取爬塔全流程状态机、防变 `guard` 与阶段数据 | 需登录；考试阶段含完整 `exam_state` |
| **竞技场 PvP** | [`pilot.read.pvp_state(params?)`](#pilotreadpvp_stateparams) | `includeLineups?`, `includeMemories?`, `includeResult?` | 读取竞技场摘要、赛前双方编队与规则，或赛后详细战报 | 详单/战报需停留对应无遮挡页面；**大负载** |

---

## 基础数据模型

### `GameSnapshot`

核心实时游戏快照，定义见 `crates/pilot-protocol/src/snapshot.rs`，归约逻辑见 `crates/pilot-core/src/state.rs`，桥接采集见 `plugin/GakumasPilotBridge/GameReaders.cs`。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `source` | `"memory" \| "screen" \| "inferred"` | 观测来源，按信任等级排序：`memory > screen > inferred`。C# 桥接采集固定返回 `"memory"`。 |
| `userId` | `string?` | 服务器账号 ID（`UserDataManager.User.ServerUserId`），未登录时为 `""` 或未观测。 |
| `userName` | `string?` | 制作人昵称（`UserDataManager.UserProfile.Name`）。 |
| `screen` | `string?` | 规范化画面别名（见下方映射说明）；不在映射表中时回退为 `screenState`。 |
| `screenState` | `string?` | 游戏原生 `ScreenState.Id` 或前台 `ScreenPresenter` 类名去除 `ScreenPresenter` 后缀（如 `"HomeTop"`、`"ExchangeDailyList"`、`"Schedule"`、`"ProduceIdolSelect"`）。 |
| `topLayer` | `string?` | 顶层浮层/弹窗的 IL2CPP 类型名（如 `"ExchangeItemSheetPresenter"`、`"SimpleSheetPresenter"`）；无活跃浮层时为 `"(none)"`。 |
| `layersActive` | `boolean?` | `ScreenLayerManager.Instance.HasActive`，表示是否存在活动浮层。 |
| `sheetReady` | `boolean?` | 当前顶层是否为以 `SheetPresenter` 结尾的弹窗且已完成打开动画、未在关闭、未被 `DialogFrontBlocking` 阻挡且按钮命中测试通过。 |
| `loading` | `boolean?` | 是否处于加载/繁忙态（综合 `LoadingManager.IsActive`、场景 `IsBusy`/`IsBusyTree`、`OutGameScenePresenter` 加载指示器与关闭中浮层）。 |
| `errorSheetActive` | `boolean?` | 通信错误弹窗 `ErrorSheet(Clone)` 是否激活。为 `true` 时 `SafetyGuard` 会拦截所有非恢复类写操作（只读接口不受影响）。 |
| `advActive` | `boolean?` | 是否存在激活中的剧情演出组件 `Campus.ADV.ADVEngine`。 |
| `maintenance` | `string?` | 维护信息文本（正常为 `""`；C# 读状态异常时为 `"state read failed: ..."`）。 |
| `masterHash` | `string?` | 当前客户端加载的 Master 版本哈希（`MasterManager.MasterVersion`）。 |
| `frameCount` | `integer?` | Unity 主线程 `MainThreadPump.FrameCounter` 累计帧数。 |
| `tsMs` | `integer` | 观测时间戳（UTC 毫秒）。归约时取 `max(prev.tsMs, incoming.tsMs)`。 |

**常见 `screen` 规范化别名**（来源 `GameActions.ScreenStateToAlias` 与 `GameReaders.DetectHomePageAlias`）：

- 位于 `HomeTop` 时，按主页底栏分页映射为 `"home"`、`"gasha"`、`"pvp"`、`"story"`、`"card"`。
- 其余已知映射：`ShopTop -> shop`、`ShopJewel -> jewel`、`ShopList -> shop_list`、`ExchangeItemSelect / ExchangeItemList -> exchange`、`ExchangeDailyList -> exchange_daily`、`PresentTop -> present`、`MissionTop -> mission`、`WorkTop / WorkSelect -> work`、`ProduceTop -> produce`、`PvpRateTop -> pvp`、`GashaAnimation -> gasha`、`CoinGashaTop -> coin_gasha`、`GuildTop -> guild`、`CardSupportCardList -> support`、`CardSupportCardDetail -> support_detail`、`CardIdolCardList -> card`、`ItemTop -> item`、`StoryMainPart -> story`、`Exam -> exam`、`Schedule -> produce_schedule`。其余页面（如 `TowerTop`、`TowerStage`、`ScheduleShop`）保持原 `screenState`。

**状态归约核心语义（`crates/pilot-core/src/state.rs`）**：

1. **缺失观测不等于 `false`**：Rust 端除 `source` 与 `tsMs` 外所有字段均为 `Option<T>`。当一次增量更新或事件未包含某字段（`None`）时，归约函数保留先前值，不会把缺失误判为 `false` 或空串。
2. **信任级别单调覆盖**：仅当 `incoming.source >= prev.source`（或首次快照 `prev.tsMs == 0`）时，新观测才覆盖旧值；低信任源仅可补齐此前未观测（`None`）的字段。
3. **`sheetReady` 仅属于当前层**：当可信观测显示 `topLayer` 发生变化（`incoming.topLayer` 非空且与 `prev.topLayer` 不同）时，`sheetReady` 会直接重置为 `incoming.sheetReady`（若该观测未上报则为 `nil`），绝不沿用上一弹窗的 `sheetReady = true`。
4. **`pilot.state()` 与 `pilot.read.state()` 的区别**：
   - `pilot.state()` 调用 `PilotEngine::refresh_state()`（默认超时 **5,000 ms**），向游戏桥请求 `state` 后与本地 `StateStore` 归约并返回合并后的 `GameSnapshot`。
   - `pilot.read.state()` 走 `pilot.read` 通道（默认超时 **10,000 ms**），同样会触发 `StateStore.update`，但直接返回本次桥接实读的原始 JSON（未混入旧快照字段）。

---

### `BridgeEvent`

游戏桥 `MainThreadPump.Update()` 每 4 帧（60 FPS 下约 15 Hz）比对状态差异并沿 TCP NDJSON 主动推送 `BridgeEvent`，用于消除忙轮询、实时驱动 `StateStore` 更新并唤醒 `pilot.wait.*`（详见 [总览 — `pilot.wait.*`](./README.md)）。

传输帧格式（`crates/pilot-protocol/src/wire.rs`）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `seq` | `integer` | 桥接连接内单调递增事件序号。 |
| `tsMs` | `integer` | 事件推送时间戳（UTC 毫秒）。 |
| `kind` | `string` (`snake_case`) | 事件种类，见下表 `BridgeEventKind`。 |
| `payload` | `table` | 随事件类型变化的 JSON 负载。 |

**全部 `BridgeEventKind` 枚举与负载结构**：

| `kind` | 触发时机 | `payload` 字段 | 对 `GameSnapshot` 的归约影响 |
| --- | --- | --- | --- |
| `state_changed` | `screen` 或 `screenState` 变化 | 完整 `GameSnapshot`（`StateSnapshotDto`） | 按信任规则合并全部观测字段 |
| `loading_changed` | `loading` 布尔值变化 | `{ loading: boolean }` | 更新 `loading` |
| `layer_changed` | `topLayer`、`layersActive` 或 `sheetReady` 变化 | `{ topLayer: string, layersActive: boolean, sheetReady: boolean }` | 更新三者；若 `topLayer` 变化则重置 `sheetReady` |
| `error_sheet` | `errorSheetActive` 变化 | `{ active: boolean }` | 更新 `errorSheetActive` |
| `adv_changed` | `advActive` 变化 | `{ active: boolean }` | 更新 `advActive` |
| `exam_turn_ready` | 考试等待玩家输入（非动画/非繁忙）或选牌浮层就绪，且回合/出牌/手牌/饮料/分数签名变化 | `{ turn, limitTurn, playCount, examPlayCount, handCount, drinkCount, score, selectActive, isShowTurnEndButton }` | 仅在含 `frameCount` 时更新帧号；用于唤醒 `pilot.wait.exam_turn_ready()` |
| `heartbeat` | 协议保留心跳事件（当前 C# 桥接使用 `ping`/`pong`，不主动广播） | `{ frameCount?: integer }` | 更新 `frameCount`；**被 `pilot.wait.change()` 自动忽略** |

> **注意**：`BridgeEvent` 仅用于唤醒等待（如 `lib.ui.wait_until`），**事件到达本身不证明业务操作成功**。每次唤醒后必须重新读取最新状态并用新鲜谓词核实。

---

### `pilot.read.*` 通用调用约定

- **完整范围**：`pilot.read` 表严格绑定 `crates/pilot-core/src/guard.rs` 中 `READ_METHODS` 的 35 个方法。`BridgeDispatch.cs` 中的 `master_dump` 会向磁盘写入 JSON 文件，因此不属于 `READ_METHODS`，不会暴露在 `pilot.read` 上（由 `gkpilot master-sync` 内部调用）。
- **只读无副作用与安全放行**：所有 `pilot.read.*` 方法在 `SafetyGuard::check` 中始终放行（`Allow`），即便 `errorSheetActive == true` 时也可调用以排查现场。**离线 `gkpilot eval` 与脚本清单发现阶段不提供 `pilot.read`**（仅在线运行可用）。
- **超时与参数**：
  - 所有 `pilot.read.<method>(params?)` 默认超时为 **10,000 ms**（底层 TCP 请求最小有效超时 200 ms）。如需自定义超时，可改用 `pilot.call("<method>", params, { timeout_ms = 20000 })`。
  - 无参数或全部参数取默认值时可省略参数表；传入 `nil` 与传入 `{}` 等价。
  - 桥接主线程每帧最多出队处理 4 条请求；若在主线程开始执行前超时，错误边界为 `not_started`，执行中超时为 `dispatched`。
- **错误与软失败约定**：
  - **Lua 异常（可 `pcall`）**：桥接抛出 C# 异常（`EXEC_ERROR`）、通信断开（`BRIDGE_DISCONNECTED`）、超时（`GAME_TIMEOUT` / `EXECUTION_UNKNOWN`）或任务取消（`CANCELLED`）均会抛出 Lua 错误。
  - **结构化软失败**：多数界面读取接口在页面未就绪时不抛错，而是返回以下约定之一：
    - `status = "completed" | "unavailable"`（见 `exchange_items`，未就绪时附 `message` 与空数组）；
    - `active = false` 与/或非空 `error` 字符串（见 `produce_state`、`produce_event`、`produce_reward`、`produce_cards`、`produce_memory_candidates`、`exam_*`）；
    - `phase` + `ready` 状态机字段（见 `tower_state`、`produce_live_state`）。
- **JSON `null` 在 Lua 中的真值陷阱（重要）**：`mlua` 反序列化 JSON `null` 时会保留为 `lightuserdata`（`type(v) == "userdata"`），在 Lua 中 `if v then` 判定为 **true**！读取可空字段（如 `ap_recovery_state().sheetId`、`pvp_state().own.teams[i].slots[j]`、`produce_prepare_state({ includeFormation = true }).formation`、`produce_state({ includeEvaluation = true }).evaluation.rank`）时，请使用 `type(v) == "table"` / `type(v) == "string"` / `type(v) == "number"` 或 `v ~= nil and type(v) ~= "userdata"` 进行判空。

---

## 通用状态与 UI 检查

### `pilot.read.state()`

实时读取游戏核心状态快照（对应 `GameReaders.ReadStateSnapshot()`），同时刷新 Rust 端 `StateStore`，并返回本次桥接原始响应。

- **前置条件**：已连接游戏桥；未登录亦可调用。
- **参数**：无参数。
- **返回值**：完整 [`GameSnapshot`](#gamesnapshot) 表（本次实读原始值，不与旧快照合并）。
- **注意事项**：日常等待循环推荐使用 `pilot.state()`（5s 超时并返回归约快照）；需要确认单次实读中 `masterHash` 等字段是否真实存在时，使用 `pilot.read.state()`。

---

### `pilot.read.layout(params?)`

遍历场景中所有 `Canvas`，导出全部可点击控件（含 `CampusButton` 或 `UnityEngine.UI.Button`）及含非空 `TMP_Text` 文本的 UI 节点。

- **前置条件**：任意页面。**大负载提醒**：遍历整棵 UI 树，单次上限 **1,200 个节点**、最大层级深度 **14**，不建议高频轮询；有对应类型化读接口时应优先使用类型化接口。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `includeInactive` | `boolean` | 否 | `false` | 为 `true` 时包含未激活的 `Canvas` 与节点。 |

- **返回值**：`{ count: integer, nodes: LayoutNode[] }`

| `LayoutNode` 字段 | 类型 | 说明 |
| --- | --- | --- |
| `path` | `string` | 从所属 `Canvas` 根起的 `/` 分隔相对路径。 |
| `name` | `string` | 节点 `GameObject.name`。 |
| `active` | `boolean` | `gameObject.activeInHierarchy`。 |
| `text` | `string` | 该节点 `TMP_Text.text`（无文本组件时为 `""`）。 |
| `clickable` | `boolean` | 是否挂载 `CampusButton` 或 `UnityEngine.UI.Button`。 |
| `interactable` | `boolean` | `active` 且按钮启用、未禁用、可交互。 |
| `canvasReady` | `boolean` | `active` 且整条祖先 `CanvasGroup` 链满足 `alpha >= 0.99`、`interactable` 与 `blocksRaycasts`（遵循 `ignoreParentGroups`）。 |

```lua
local layout = pilot.read.layout()
for _, node in ipairs(layout.nodes) do
  if node.active and node.clickable and node.interactable and node.canvasReady then
    pilot.log(node.path, node.text)
  end
end
```

---

### `pilot.read.find(params)`

按节点名称子串（忽略大小写）在场景所有 `Canvas` 下检索匹配的 UI 对象。

- **前置条件**：任意页面；会遍历**包含未激活对象**在内的整棵 Canvas 树，最大深度 **24**，最多返回 **200** 条。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `pattern` | `string` | 是 | `""` | 按 `Transform.name` 做忽略大小写的子串匹配；空串直接返回 0 条。 |

- **返回值**：`{ count: integer, matches: FindMatch[] }`

| `FindMatch` 字段 | 类型 | 说明 |
| --- | --- | --- |
| `path` | `string` | 从所属 `Canvas` 根起的 `/` 分隔相对路径。 |
| `name` | `string` | 节点名称。 |
| `active` | `boolean` | 节点在层级中是否激活（结果包含 `active = false` 的对象，使用前需检查）。 |
| `text` | `string` | 该节点上的 `TMP_Text.text`（无组件时为 `""`）。 |

- **注意事项**：只返回上述 4 个字段，**不包含** `clickable`、`interactable`、`canvasReady`（若需判定可点击性请改用 `pilot.read.layout()`）。

```lua
local res = pilot.read.find({ pattern = "SkipButton" })
for _, m in ipairs(res.matches) do
  if m.active then pilot.log("found:", m.path) end
end
```

---

### `pilot.read.screenshot()`

截取游戏当前帧画面并编码为 PNG Base64 字符串。

- **前置条件**：游戏画面处于可截帧状态。**大负载提醒**：单次返回完整 PNG Base64，数据量较大，仅用于排障或按需抓图。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `width` | `integer` | 图像宽度（像素）。 |
| `height` | `integer` | 图像高度（像素）。 |
| `bytes` | `integer` | PNG 原始字节数；当该帧无法截图时为 `0`。 |
| `pngBase64` | `string` | PNG 数据的 Base64 编码；无法截图时为 `""`。 |
| `note` | `string?` | 仅在无法截图回退时存在，值为 `"screenshot capture unavailable on this frame"`。 |

---

## 账号、日常、任务、成就与社团

### `pilot.read.account()`

直接从游戏内存 `UserDataManager` 读取账号基础资料、金币、宝石与 AP 余额。

- **前置条件**：需已登录，**无需停留特定页面**（未登录时数值字段为 `0`、字符串为空）。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `userId` | `string` | 账号 ID（`ServerUserId`）。 |
| `name` | `string` | 制作人昵称。 |
| `level` | `integer` | 制作人等级（P-Lv）。 |
| `exp` | `integer` | 经验值。 |
| `fanCount` | `integer` | 总粉丝数。 |
| `money` | `integer` | 当前持有金币（マニー）。 |
| `jewelFree` | `integer` | 免费宝石余额。 |
| `jewelPaid` | `integer` | 付费宝石余额。 |
| `jewelTotal` | `integer` | 宝石总余额。 |
| `ap` | `integer` | 当前 AP。 |
| `apMax` | `integer` | AP 最大上限（`MasterManager.Setting.ActionPointMaxValue`）。 |

---

### `pilot.read.ap_recovery_state(params?)`

读取指定或当前选中的 AP 回复道具（如 AP 饮料）的回复量、背包库存、当前 AP 及消费弹窗绑定信息。

- **前置条件**：
  - 需已登录且 Master 表已加载。
  - **不传 `itemId` 时**，必须已打开 `ActionPointRecoveryItemConsumeSheetPresenter` 弹窗（自动取弹窗当前选中道具）。
  - **显式传入 `itemId` 时**，可在弹窗关闭后直接读取最新 `stock` 与 `ap`，用于 `pilot.act.ap_recover_item` 后的回执核实。
  - 若找不到合法的 `ItemType.ActionPointRecovery`（或 `recovery <= 0` / 未登录），**抛出错误** `"AP recovery item unavailable"`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `itemId` | `string` | 否 | `""` | 目标 AP 回复道具 ID；留空则从前台消费弹窗读取。 |

- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `itemId` | `string` | 道具 ID。 |
| `name` | `string` | 道具名称（来自 `ItemMaster`）。 |
| `recovery` | `integer` | 单瓶 AP 回复量（`EffectValue`）。 |
| `stock` | `integer` | 当前背包持有数量。 |
| `ap` | `integer` | 当前 AP。 |
| `apMax` | `integer` | AP 最大值。 |
| `selected` | `boolean` | 当前前台消费弹窗是否正选中该 `itemId`。 |
| `sheetId` | `integer \| null` | 前台消费弹窗实例 ID；弹窗未打开时为 `null`。 |
| `quantity` | `integer \| null` | 弹窗模型当前 `UseCount`；弹窗未打开时为 `null`。 |
| `sliderCount` | `integer \| null` | 弹窗滑块当前值；弹窗未打开时为 `null`。 |

```lua
-- 弹窗打开时读取报价
local q = pilot.read.ap_recovery_state()
assert(q.selected and type(q.sheetId) == "number", "AP 消费弹窗未就绪")

-- 提交消费后在弹窗关闭状态下复查库存与 AP（需显式传入 itemId）
local after = pilot.read.ap_recovery_state({ itemId = q.itemId })
assert(after.stock == q.stock - 1 and after.ap == q.ap + q.recovery)
```

---

### `pilot.read.daily_state()`

读取每日打工状态（迷你 Live 与直播）、自动累积金币领取状态及宝石余额。

- **前置条件**：需已登录，**无需停留特定页面**。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `works` | `WorkStatus[]` | 固定包含两项，顺序为 `MiniLive`、`LiveStreaming`。 |
| `moneyUnreceived` | `integer` | 未领取的累积金币数量。 |
| `moneyUnreceivedElapsedSeconds` | `integer` | 距上次领取已过去秒数。 |
| `moneyLastReceivedTime` | `integer` | 上次领取时间戳（毫秒）。 |
| `moneyReceivable` | `boolean` | 当前是否满足可领取条件（`UserMoney.IsReceivable()`）。 |
| `jewelFree` / `jewelPaid` / `jewelTotal` | `integer` | 免费 / 付费 / 总宝石余额。 |
| `error` | `string` | 正常为 `""`，异常时为错误信息。 |

`works[]` 元素结构：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `workType` | `"MiniLive" \| "LiveStreaming"` | 打工类型。 |
| `name` | `string` | 打工名称。 |
| `state` | `string` | 状态枚举（如 `"Acceptable"`、`"Working"`、`"Completed"`）。 |
| `characterId` / `characterName` | `string` | 当前派遣角色 ID 与名称（未派遣为空串）。 |
| `level` | `integer` | 打工等级。 |
| `durationMinutes` | `integer` | 时长（分钟）。 |
| `startedTime` | `integer` | 开始时间戳（毫秒）。 |
| `remainingSeconds` | `integer` | 剩余完成秒数（已完成或未开始为 `0`）。 |
| `skipCount` | `integer` | 已跳过次数。 |
| `totalFinishCount` | `integer` | 累计完成次数。 |
| `fixedIsExcellent` | `boolean` | 是否必定大成功。 |

---

### `pilot.read.gift_list()`

读取礼物箱界面的待领礼物列表。

- **前置条件**：**需处于礼物箱页面**（存在 `PresentTopScreenPresenter` 及其模型数据）；否则返回 `{ count = 0, items = {} }`。单次最多读取前 **200** 条。
- **参数**：无参数。
- **返回值**：`{ count: integer, items: GiftItem[] }`

| `GiftItem` 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `string` | 礼物唯一 ID（`UserGiftId`）。 |
| `title` | `string` | 礼物说明文本（优先 `Message`，为空时回退 `ResourceId`）。 |
| `quantity` | `integer` | 数量。 |
| `received` | `boolean` | 列表仅含待领项，恒为 `false`。 |

---

### `pilot.read.mission_list(params?)`

从 `MissionMaster` 读取任务列表与可领/已领状态，并附带当前任务页激活标签。

- **前置条件**：需已登录（`items` 可在任意页面读取，上限 **400** 条）；`activeCategory` 仅在当前前台为 `MissionTopScreenPresenter` 时返回标签名，其余页面为 `""`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `category` | `string` | 否 | `""` | 按任务分类过滤（忽略大小写，如 `"Daily"`、`"Weekly"`）；留空返回全部分类（截断至 400 条）。 |

- **返回值**：`{ count: integer, items: MissionItem[], activeCategory: string }`

| `MissionItem` 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `string` | 任务 ID。 |
| `category` | `string` | 任务分类枚举名（如 `"Daily"`、`"Weekly"`）。 |
| `title` | `string` | 任务名称。 |
| `receivable` | `boolean` | 是否已完成且可领奖（`IsReceivable()`）。 |
| `received` | `boolean` | 是否已全部完成并领奖（`IsAllClearAndReceived()`）。 |

- **注意事项**：实际返回不含 `progress` / `target` 数值字段。

---

### `pilot.read.achievement_list(params?)`

查询当前账号全部可见成就的解锁状态、当前进度与各档位达成/领奖情况。只读查询，不会领取奖励。

- **前置条件**：需已登录且 Master 表已加载，**无需打开成就页面**。登录前或数据未就绪时**抛出错误**（如 `"achievement progress unavailable before login"`）。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `category` | `string` | 否 | `""` | 成就分类过滤（忽略大小写，常见值 `"Idol"`、`"Produce"`、`"Other"`）。 |
| `characterId` | `string` | 否 | `""` | 角色 ID 精确过滤（区分大小写，如 `"hski"`）。 |
| `id` | `string` | 否 | `""` | 成就 ID 精确过滤（区分大小写）。 |

- **返回值**：`{ count: integer, completedCount: integer, items: AchievementItem[] }`
  - `count`：匹配条数；`completedCount`：所有档位均已达成（`completed == true`）的条数。

| `AchievementItem` 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `string` | 成就 ID。 |
| `name` | `string` | 成就名称。 |
| `category` | `string` | 成就分类。 |
| `characterId` | `string` | 关联角色 ID（非角色成就为空串）。 |
| `description` | `string` | 首个未达成档位的条件描述；全部达成后显示最后一档描述。 |
| `unlocked` | `boolean` | 成就本身是否已解锁。 |
| `progress` | `integer` | 当前账号累计进度值。 |
| `completed` | `boolean` | 是否已达成全部档位（`completedTiers == #tiers`）。 |
| `completedTiers` | `integer` | 已达成档位数。 |
| `tiers` | `{ threshold: integer, completed: boolean, received: boolean }[]` | 各档门槛、是否达成、是否已领奖（达成与领奖相互独立）。 |

```lua
local res = pilot.read.achievement_list({ category = "Idol", characterId = "hski" })
pilot.log(("匹配 %d 条，全部达成 %d 条"):format(res.count, res.completedCount))
```

---

### `pilot.read.club_state()`

读取社团（サークル）所属状态、道具请求/领取/捐赠次数，以及请求道具选择浮层（`GuildRequestItemSelectOverlayPresenter`）的就绪与选中态。

- **前置条件**：
  - `inClub` 可在任意页读取；
  - `requestReceivable`、`requestActive`、`requestState`、`requestItemId`、`remainingDonations` 需停留在社团主页（`GuildTopScreenPresenter` 在前台）；
  - `pickerReady`、`pickerId`、`selectedItemId` 及带当前选中态的 `requestItems` 需打开请求道具选择浮层；浮层未开时 `requestItems` 回退读取 `GuildDonationItemMaster`（最多 64 条，且 `selected = false`）。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `inClub` | `boolean` | 玩家是否已加入社团。 |
| `requestReceivable` | `boolean` | 是否有可领取的社团捐赠物品。 |
| `requestActive` | `boolean` | 当前请求状态是否不为 `CanRequest`（注意：不在社团主页时 `requestState` 为 `null`，此字段也会为 `true`，使用前应确认已在 `guild` 页）。 |
| `requestState` | `string \| null` | `UserDonationRequestStateType` 枚举名（如 `"CanRequest"`、`"Requesting"`、`"RequestingAndCanReceive"`）；不在社团页时为 `null`。 |
| `requestItemId` | `string \| null` | 当前正在请求的道具 ID（无请求或不在社团页时为 `null`）。 |
| `remainingDonations` | `integer` | 当日剩余可捐赠次数（不在社团页时为 `0`）。 |
| `pickerReady` | `boolean` | 请求道具选择浮层是否在前台、列表已加载且确认按钮可点。 |
| `pickerId` | `integer \| null` | 选择浮层实例 ID（用于绑定 `club_select_item` / `sheet_confirm`）；未打开时为 `null`。 |
| `selectedItemId` | `string` | 选择浮层中当前选中的道具 ID（未选中或未开时为 `""`）。 |
| `requestItems` | `{ index: integer, itemId: string, name: string, selected: boolean }[]` | 可请求道具列表（`index` 为 **0-based**）。 |

---

### `pilot.read.capsule_state()`

读取硬币扭蛋页面中 4 台标准日常扭蛋机的解锁状态、对应硬币余额、单抽消耗与当前单次可抽上限。

- **前置条件**：**需停留在硬币扭蛋页**（`CoinGashaTopScreenPresenter` 在前台且列表已初始化完毕）；否则返回 `{ machines = {} }`。自动忽略活动箱池，仅识别 4 台标准日常扭蛋机。
- **参数**：无参数。
- **返回值**：`{ machines: CapsuleMachine[] }`

| `CapsuleMachine` 字段 | 类型 | 说明 |
| --- | --- | --- |
| `kind` | `"friend" \| "sense" \| "logic" \| "anomaly"` | 扭蛋机标识（按按钮 ID 固定映射，不依赖列表顺序）。 |
| `unlocked` | `boolean` | 是否已解锁（`!item.IsLock`）。 |
| `coinBalance` | `integer` | 该扭蛋机对应硬币当前余额。 |
| `drawCost` | `integer` | 单次抽取消耗硬币数。 |
| `maxDrawCount` | `integer` | 当前单次确认允许抽取的最大次数（不可抽时为 `0`）。 |

---

### `pilot.read.support_list()`

读取账号持有的全部支援卡及其等级/上限，以及支援卡详情页强化模块就绪状态。

- **前置条件**：需已登录（`cards` 任意页面可读）；`detailCardId` 与 `enhanceReady` 仅在当前前台为 `CardSupportCardDetailScreenPresenter` 时反映当前打开的支援卡。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `count` | `integer` | 持有支援卡总数。 |
| `cards` | `{ id: string, name: string, level: integer, maxLevel: integer }[]` | 支援卡列表。 |
| `detailCardId` | `string` | 当前详情页打开的支援卡 ID（不在详情页时为 `""`）。 |
| `enhanceReady` | `boolean` | 详情页强化面板是否已展开、无动画遮挡且执行按钮就绪。 |

---

## 商店与兑换所

### `pilot.read.shop_list()`

读取商店礼包页或宝石商店页的当前商品列表，并提供严格的免费校验字段。

- **前置条件**：**需停留在 `ShopListScreenPresenter`（礼包商店）或 `ShopJewelScreenPresenter`（宝石商店）且商品列表初始化完成**；否则返回 `{ source = "", count = 0, items = {} }`。
- **参数**：无参数。
- **返回值**：`{ source: "ShopList" | "ShopJewel" | "", count: integer, items: ShopProduct[] }`

| `ShopProduct` 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `string` | 商品 ID（`ShopItem.Id`）。 |
| `name` | `string` | 商品名称。 |
| `isFree` | `boolean` | 严格免费标识：要求 `IsFree == true` 且现金价、总宝石、付费宝石、其他资源消耗全部为 `0`。 |
| `price` | `integer` | 各项标价（现金/宝石/消耗资源）中的最大值。 |
| `jewelCost` | `integer` | `TotalJewelQuantity + PaidOnlyJewelQuantity`。 |
| `soldOut` | `boolean` | 是否已售罄。 |
| `unlocked` | `boolean` | 是否已解锁。 |
| `pending` | `boolean` | 是否处于待处理/不可购状态。 |
| `purchasedCount` | `integer` | 已购买次数。 |
| `recommended` | `boolean` | 当前固定返回 `false`。 |

---

### `pilot.read.exchange_items()`

解析并校验当前前台每日兑换所或活动兑换所的全部商品报价。桥接端会核对货币类型（禁止误把宝石识别为免费库存货币）、钱包余额与逐行阶梯单价，任一条件不满足则返回 `status = "unavailable"`。

- **前置条件**：**需停留在每日兑换所（`ExchangeDailyListScreenPresenter`）或活动兑换所商品页（`ExchangeItemListScreenPresenter`）**，且当前分页已初始化、未锁定/未维护。
- **参数**：无参数。
- **返回值**：

| 顶层字段 | 类型 | 说明 |
| --- | --- | --- |
| `status` | `"completed" \| "unavailable"` | 仅 `"completed"` 表示全部报价通过校验；`"unavailable"` 时 `items` 为空数组并附带 `message`。 |
| `message` | `string?` | 仅 `status == "unavailable"` 时存在，说明具体未就绪原因。 |
| `exchangeId` | `string` | 当前兑换所 ID（未就绪时为 `""`）。 |
| `type` | `"daily" \| "event"` | 仅 `status == "completed"` 时存在，区分每日兑换所与活动兑换所。 |
| `count` | `integer` | 商品条数。 |
| `items` | `ExchangeItem[]` | 经核验的商品报价数组。 |

`ExchangeItem` 字段：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `string` | 兑换商品 ID（`ExchangeItem.Id`）。 |
| `name` | `string` | 商品名称。 |
| `price` | `integer` | 当前阶梯单价（售罄项可能为 `0`）。 |
| `currencyId` | `string` | 消耗货币道具 ID（每日为金币，活动为对应活动代币/素材）。 |
| `balance` | `integer` | 该货币当前背包余额。 |
| `limit` | `integer` | 限购上限；`0` 表示不限购。 |
| `exchangedCount` | `integer` | 已兑换数量。 |
| `maxQuantity` | `integer` | 当前单价下单次确认被桥接授权的最大购买数量。仅**每日限购**商品允许 `> 1`（受剩余限额、余额及阶梯调价点限制）；活动与不限购商品最高为 `1`；售罄/未解锁/余额不足为 `0`。 |
| `recommended` | `boolean` | 是否带有推荐标签。 |
| `soldOut` | `boolean` | 是否售罄。 |
| `unlocked` | `boolean` | 是否已解锁。 |

- **注意事项**：购买请复用 `require("lib.exchange")`（见 [内置工具库](./stdlib.md)），并在下单后核实同一商品与钱包的 `exchangedCount + quantity` 与 `balance - price * quantity` 同时吻合。

```lua
local snap = pilot.read.exchange_items()
if snap.status == "completed" then
  local plan = require("lib.exchange").plan(snap, {
    exchangeId = snap.exchangeId,
    priority = { snap.items[1].id },
    reserve = 10000,
    buyUntilLimit = true,
  })
  pilot.log("计划条目数:", #plan)
end
```

---

## 培育准备与编成

### `pilot.read.produce_catalog()`

读取当前账号可见的全部培育剧本分组、难度剧本、可用角色及已持有的全部 P-Idol 卡清单，并附带当前准备流实时快照。

- **前置条件**：需已登录且 Master 表已加载，任意页面可读。**大负载提醒**：返回全量已持有偶像卡；桥接内部对 `groups`/`characters`/`idolCards` 做了 **30 秒缓存**（当持有卡数或已解锁剧本数变化时自动刷新），`prepare` 每次均实时读取。
- **参数**：无参数。
- **返回值**：`{ groups, characters, idolCards, prepare, error }`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `groups[]` | `table[]` | 可见剧本分组：`{ id, name, produceType, scenarioKey ("hajime"\|"nia"\|"hif"\|...), unlocked, lockDescription, order, produces }`。其中 `produces[]` 为 `{ id, name, produceGroupId, produceType, scenarioKey, difficultyRank, splitType, steps, actionPoint, unlocked, order }`。 |
| `characters[]` | `table[]` | 仅含玩家至少拥有 1 张 P-Idol 卡的可用角色：`{ id, name, ownedCardCount, order }`。 |
| `idolCards[]` | `table[]` | 已持有 P-Idol 卡（按角色顺序、稀有度、才能开花、特训等级、ID 排序）：`{ idolCardId, characterId, characterName, name, rarity, planType, planLabel ("Sense"\|"Logic"\|"Anomaly"\|"Common"), levelLimitRank, potentialRank, vocal, dance, visual, stamina }`。 |
| `prepare` | `table` | 实时准备态快照，结构同 `pilot.read.produce_prepare_state({ includeFormation = false })`。 |
| `error` | `string` | 正常为 `""`。 |

---

### `pilot.read.produce_prepare_state(params?)`

读取培育开局准备流（剧本顶页 → 偶像选择 → 支援卡选择 → 回忆卡选择 → 开局确认）的实时页面状态，以及可选的编成安全校验对象 `formation`。

- **前置条件**：任意页面均可调用；未处于准备流页面时各 `*Open` 字段为 `false`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `includeFormation` | `boolean` | 否 | `false` | 为 `true` 且当前停留在支援卡选择、回忆卡选择、开局确认，或 HIF 本战预选回忆选择页时，附带 `formation` 详情与 `guard` 摘要。 |

- **返回值**：

| 顶层字段 | 类型 | 说明 |
| --- | --- | --- |
| `screenState` | `string` | 当前 `DetectScreenState()` 值。 |
| `topOpen` | `boolean` | `ProduceTopScreenPresenter` 是否激活。 |
| `currentProduceGroupId` | `string` | 培育顶页当前选中的剧本分组 ID。 |
| `idolSelectOpen` | `boolean` | `ProduceIdolSelectScreenPresenter` 是否激活。 |
| `selectedProduceGroupId` / `selectedScenarioKey` / `selectedProduceId` / `selectedProduceName` | `string` | 选人页当前绑定的剧本分组、简码（`hajime`/`nia`/`hif`）、剧本 ID 与名称。 |
| `selectedIdolCardId` / `selectedCharacterId` / `selectedIdolCardName` | `string` | 选人页当前实选偶像卡 ID、角色 ID 与卡名。 |
| `selectedIdolDisabled` / `selectedIdolDisableReason` | `boolean` / `string` | 当前角色是否被本剧本禁用及原因文案。 |
| `isHifFinalRound` | `boolean` | 当前是否为 HIF 本战（使用预选回忆而非普通 4 张回忆卡）。 |
| `selectedSelectionMemoryId` | `string` | HIF 本战当前选中的预选回忆 ID。 |
| `supportSelectOpen` / `memorySelectOpen` / `startConfirmOpen` | `boolean` | 支援卡选择 / 回忆卡选择 / 开局确认页是否位于前台。 |
| `formation` | `ProduceFormation \| null` | 仅 `includeFormation = true` 且处于支持页面且无加载/无错误弹窗/无进行中培育时非空。 |

`formation` 结构（用于绑定 [`pilot.act.produce_formation`](./act-api.md)）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `stage` | `"support_select" \| "memory_select" \| "selection_memory_select" \| "start_confirm"` | 当前编成阶段。 |
| `produceId` / `produceGroupId` / `idolCardId` / `characterId` | `string` | 目标剧本与偶像身份。 |
| `guard` | `string` | 绑定窗口实例、阶段、编成卡组、推荐标志、AP 及消耗的 SHA-256 摘要。 |
| `layer` | `string` | 当前顶层浮层类名，无浮层时为 `"(none)"`。 |
| `isHifFinalRound` / `slotLimitCount` / `selectionMemoryId` | `boolean` / `integer` / `string` | HIF 本战标识、回忆槽位上限（HIF 为 1）、已选预选回忆 ID。 |
| `support` / `memory` | `string \| null` | 有效支援卡组 / 有效自有回忆卡组（不含租借卡）的 SHA-256 摘要；无效或含租借回忆时为 `null`。 |
| `ap` / `apCost` | `integer` | 仅 `start_confirm` 阶段采集当前 AP 与剧本 AP 消耗（其余阶段为 `0`）。 |
| `supportRecommended` / `memoryRecommended` | `boolean` | 支援卡/回忆卡是否处于游戏「推荐编成」状态。 |
| `memorySelectedBySolver` | `boolean` | 当前回忆卡摘要是否与本次会话中求解器 `select_memories` 写入并核验的卡组一致。 |
| `canAuto` / `canNext` / `canContinue` / `canStart` | `boolean` | 自动推荐、下一步、跳过租借提示继续、消耗 AP 开局等按钮是否就绪。 |
| `problem` | `string \| null` | 阻挡开局或未处理弹窗的中文说明（正常为 `null`）。 |
| `requestId` / `resultDeck` / `failure` | `string \| null` | 最近一次异步推荐编成请求 ID、完成的卡组摘要与失败原因。 |

---

### `pilot.read.produce_memory_candidates()`

读取当前培育回忆卡选择页（普通 `memory_select`）或 HIF 本战预选回忆页（`selection_memory_select`）的完整候选回忆列表、初始基础牌组/道具、偶像基础三围与期末考配置，供 [`pilot.solver.evaluate_memory_loadouts`](./solver-api.md) 进行离线或在线编成评估。

- **前置条件**：**必须停留在无遮挡的回忆卡选择页或 HIF 本战预选回忆页**，且当前无加载、无 `ErrorSheet`、无进行中培育；否则返回 `{ active = false, error = "..." }`。**大负载提醒**：遍历账号全部自有回忆卡及其携带技能卡/效果。
- **参数**：无参数。
- **返回值**（`active == true` 时）：

| 顶层字段 | 类型 | 说明 |
| --- | --- | --- |
| `active` / `error` | `boolean` / `string \| null` | 成功时 `active = true, error = null`。 |
| `stage` | `"memory_select" \| "selection_memory_select"` | 当前编成阶段。 |
| `isSelectionMemory` | `boolean` | 是否为 HIF 预选回忆模式。 |
| `produceId` / `produceGroupId` / `produceType` / `idolCardId` / `characterId` / `planType` | `string` | 剧本与偶像基础标识。 |
| `guard` / `layer` | `string` | 与 `produce_prepare_state({ includeFormation = true })` 一致的编成防变摘要与顶层名。 |
| `slotLimitCount` | `integer` | 回忆槽位上限（普通通常为 4，HIF 本战为 1）。 |
| `currentMemoryDeck` | `string \| null` | 当前装备回忆卡组摘要。 |
| `equippedMemoryIds` | `string[]` | 当前已装备回忆 ID 列表（按槽位排序）。 |
| `equippedHasRental` | `boolean` | 当前装备中是否包含租借回忆卡。 |
| `recommendedMemoryIds` | `string[] \| null` | 游戏推荐的自有回忆 ID 列表（用作评估基线）。 |
| `supportCards` | `{ number: integer, supportCardId: string, permil: integer }[]` | 当前已装备支援卡及其升级概率加成（HIF 本战为空数组）。 |
| `baseDeck` | `{ id, upgradeCount, customizeCount, customizeGrowEffectIds }[]` | 初始基础牌组（HIF 本战为空数组）。 |
| `baseItems` | `{ id: string, fireCount: integer }[]` | 初始 P 道具列表（HIF 本战为空数组）。 |
| `idolStats` | `table` | 偶像不含回忆卡的基础属性：`{ vocal, dance, visual, maxStamina, vocalGrowthRatePermil, danceGrowthRatePermil, visualGrowthRatePermil, vocalLimit, danceLimit, visualLimit, beforeAuditionRefreshRecoveryPermil }`。 |
| `forecast` | `table` | `{ producerLevel, disabledCardIds, excludedCardIds, finalExam: { gimmickId, turn, vocal, dance, visual, scoreCurve }, future = null }`。 |
| `memories` | `ProduceMemoryCandidate[]` | 账号全部自有回忆候选列表（不含租借卡）。 |

`memories[]` 单条结构：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `memoryId` | `string` | 自有回忆 ID（或预选回忆 ID）。 |
| `idolCardId` / `characterId` / `planType` / `rarity` / `rank` | `string` | 偶像卡、角色、流派、稀有度与评级。 |
| `evaluationValue` | `integer` | 评价分（普通模式为 `Power`，HIF 预选为 `vocal + dance + visual`）。 |
| `isRental` | `boolean` | 恒为 `false`（仅导出自有回忆）。 |
| `selectable` | `boolean` | 是否满足当前剧本/活动模式的可选条件。 |
| `equippedSlot` | `integer \| null` | 已装备时为 **1-based** 槽位号，否则 `null`。 |
| `conflictKey` | `null` | 保留字段，当前为 `null`。 |
| `statBonus` | `table` | `{ vocal, dance, visual, maxStamina, vocalGrowthRatePermil, danceGrowthRatePermil, visualGrowthRatePermil, producePoint }`。 |
| `produceCards` | `table[]` | `{ id, upgradeCount, customizeCount, customizeGrowEffectIds, phase ("ProduceStart"\|"EndAuditionMid"), valid, noDeckDuplication, fromMemory? (仅 HIF 预选回忆) }`。 |
| `items` | `{ id: string, fireCount: integer }[]` | 回忆自带的 P 道具（HIF 含合成道具）。 |
| `examStatusEnchantIds` | `string[]` | 回忆附加的考试状态附魔 ID 列表（HIF 为空数组）。 |
| `isSelectionMemory` / `sourceProduceId` / `star` / `clearedTime` / `isProtected` / `isEasyMode` | 各类（仅 HIF） | 仅 `stage == "selection_memory_select"` 时存在。 |

---

## 培育主流程与现场子页

### `pilot.read.produce_state(params?)`

读取当前进行中培育的宏观进度、三围属性、体力/P 点、持有饮料、当前日程选项，以及按需扩展的牌组上下文（`deckContext`）、牌组预测（`deckContext.forecast`）和结算评价（`evaluation`）。

- **前置条件**：需已登录，任意页面可读。无进行中培育时返回 `inProgress = false`、`error = "no produce in progress"` 及默认零值。**大负载提醒**：开启 `includeDeckContext` 或 `includeDeckForecast` 会遍历完整培育牌组、道具与剩余日程表，仅在需要牌组决策或轨迹记录时开启。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `includeDeckContext` | `boolean` | 否 | `false` | 附带 `deckContext`（牌组、P 道具、支援卡、剩余未选日程映射）。 |
| `includeDeckForecast` | `boolean` | 否 | `false` | 附带 `deckContext.forecast`（制作人等级、禁用/排除卡、各阶段回忆卡与期末考配置）。**设为 `true` 会自动启用 `includeDeckContext`**。 |
| `includeEvaluation` | `boolean` | 否 | `false` | 附带培育结算评价 `evaluation`（仅当传入 `true` 时响应才包含 `evaluation` 键）。 |

- **返回值**（核心字段）：

| 分组 | 字段 | 类型 | 说明 |
| --- | --- | --- | --- |
| **身份与进度** | `inProgress` / `inProgressStep` | `boolean` | 是否有进行中培育 / 是否正处于某一步骤中。 |
| | `produceId` / `produceName` / `produceType` | `string` | 剧本 ID、名称与类型（如 `"FirstStar"`、`"NextIdolAudition"`、`"HatsuboshiIdolFestival"`）。 |
| | `characterId` / `characterName` / `idolCardId` / `idolCardName` | `string` | 角色与 P-Idol 卡信息。 |
| | `status` | `string` | 培育状态机枚举（如 `"SelectNextStep"`、`"InProgress"`、`"Result"`、`"Finished"`）。 |
| | `stepType` / `stepKind` / `stepId` | `string` | 当前步枚举名、归类（`"exam"\|"shop"\|"outing"\|"customize"\|"refresh"\|"interval"\|"lesson"\|"event"\|"other"\|""`）与步详情 ID。 |
| | `stepNumber` / `pendingStepNumber` / `offeredStepNumber` | `integer` | 当前步号 / 首个未选日程步号 / 当前提供选项对应的步号。 |
| | `week` / `day` | `integer` | 当前周次与天次。 |
| **属性与资源** | `stamina` / `maxStamina` | `integer` | 当前体力与体力上限。 |
| | `producePoint` / `produceScore` / `voteCount` / `star` | `integer` | P 点、培育分、粉丝投票数（NIA）、星数（HIF）。 |
| | `vocal` / `dance` / `visual` | `integer` | 当前 Vo / Da / Vi 数值。 |
| | `vocalGrowthRatePermil` / `danceGrowthRatePermil` / `visualGrowthRatePermil` | `integer` | 对应属性成长率（千分比）。 |
| | `vocalLimit` / `danceLimit` / `visualLimit` | `integer` | 当前三围成长上限（含附加突破上限）。 |
| **商店与修正** | `shopProduceCardUpgradePrice` / `shopProduceCardDeletePrice` | `integer` | 商店当前强化/删卡价格。 |
| | `shopRemainRerollCount` / `intervalRerollPrice` | `integer` | 普通商店剩余重抽次数 / 幕间商店刷新 PP 价格。 |
| | `produceCardRemainSelectRerollCount` / `produceCardRemainExcludeCount` | `integer` | 选卡剩余重抽次数 / 排除次数。 |
| | `userSelectionMemoryId` | `string` | HIF 本战绑定的预选回忆 ID。 |
| | `staminaRecoverRatePermil` / `staminaReduceRatePermil` / `eventSchoolStaminaPermil` / `staminaRecoverDisableTurn` | `integer` | 体力回复/消耗千分比修正与禁回剩余回合。 |
| | `refreshRecoveryPermil` / `beforeAuditionRefreshRecoveryPermil` | `integer` | 休息回复千分比 / 考试前自动回复千分比。 |
| | `outingRecoveryPermil` / `outingFreeRecoveryPermil` / `eventSchoolStaminaCost` | `integer \| null` | 按剧本事件表推算的外出回复/免费外出回复中位数与授课体力消耗中位数。 |
| **日程与饮料** | `currentOptions` / `selectableOptions` | `string[]` | 当前日程所有选项与过滤掉不可用 `Refresh` 后的可选列表，格式 `"<StepType>\|<stepKind>"`。 |
| | `refreshAvailable` | `boolean` | 当前是否允许选择休息（体力未满且未达休息次数上限）。 |
| | `drinkLimit` / `isDrinkMax` | `integer` / `boolean` | 饮料携带上限（默认 3）与是否已满。 |
| | `drinks` | `{ index, id, name, rarity, planType, description }[]` | 当前持有 P 饮料列表（`index` 为 **0-based**）。 |
| **扩展字段** | `deckContext` | `table \| null` | 仅启用 `includeDeckContext` / `includeDeckForecast` 时填充（无进行中培育时省略该键）。 |
| | `evaluation` | `table` | 仅 `includeEvaluation = true` 时存在。 |
| **错误** | `error` | `string` | 正常为 `""`；无培育时为 `"no produce in progress"`。 |

**`deckContext` 结构**：
- `cards[]`：`{ number (培育内唯一牌号), id, upgradeCount, originType, customizing, deleted, canCustomize (bool|null), customizeCount (int|null), customizeGrowEffectIds (string[]|null), customizes: { id, customizeCount }[]|null }`
- `items[]`：`{ id, fireCount }`（HIF 剧本会自动合并自订合成道具槽位的 `fireCount`）
- `supportCards[]`：`{ number, supportCardId, permil }`
- `remaining`：`{ [stepNumber]: string[] } | null`（剩余未选日程的选项列表，格式 `"<StepType>|<stepKind>"`）
- `errors`：`string[]`（采集过程中单条容错错误，不中断主状态返回）
- `forecast`（仅 `includeDeckForecast = true` 时非空）：`{ producerLevel, excludedCardIds, disabledCardIds, memoryCards: { slot, phase, valid, id, upgradeCount, customizeCount, customizeGrowEffectIds }[], finalExam: { gimmickId, turn, vocal, dance, visual, scoreCurve } }`，失败时为 `{ error: string }`。

**`evaluation` 结构**（仅 `includeEvaluation = true` 时存在）：
- `{ score: integer | null, rank: string | null, source: string | null, missingReason: string | null }`
- **注意**：试镜失败直接进入 `Finished` 时，`score`/`rank`/`source` 可能为 JSON `null`（Lua 中为真值 `userdata`），判断有效评级需检查 `type(ev.rank) == "string" and ev.rank ~= ""`。

```lua
-- 仅在需要选卡/商店求解时拉取完整牌组与预测上下文
local ps = pilot.read.produce_state({ includeDeckContext = true, includeDeckForecast = true })
if ps.inProgress and type(ps.deckContext) == "table" then
  pilot.log("牌数:", #ps.deckContext.cards, "PP:", ps.producePoint)
end
```

---

### `pilot.read.produce_schedule()`

读取整局培育的全周期日程表，并为未完成日程计算课程/事件收益预测及各场试镜/期末考目标曲线。

- **前置条件**：需有进行中培育（无培育时返回 `{ inProgress = false, days = {}, error = "no produce in progress" }`）。**大负载提醒**：汇总整局所有天次、收益预测与考试配置。
- **参数**：无参数。
- **返回值**：

| 顶层字段 | 类型 | 说明 |
| --- | --- | --- |
| `inProgress` / `produceId` / `produceName` | `boolean` / `string` | 培育基本信息。 |
| `currentStepNumber` / `pendingStepNumber` / `totalSteps` / `remainingSteps` | `integer` | 当前步、首个未选步、总步数与剩余步数。 |
| `maxRefreshCount` / `remainRefreshCount` / `refreshLimitReached` | `integer` / `boolean` | 休息上限、剩余次数（无上限时为 `-1`）及是否耗尽。 |
| `navigation` | `string` | 游戏自带日程导航提示文案。 |
| `refreshRecoveryPermil` / `beforeAuditionRefreshRecoveryPermil` / `outingRecoveryPermil` / `outingFreeRecoveryPermil` / `eventSchoolStaminaCost` | `integer` / `integer \| null` | 各类回复/消耗参数。 |
| `examStaminaThreshold` | `integer` | 开考体力警告阈值（默认 `10`）。 |
| `nextExamTarget` / `finalExamTarget` / `auditionTargets` | `ExamTarget \| null` / `table` | 下一场试镜目标、期末目标及按 `stepType` 索引的全部试镜目标映射。 |
| `days` | `ScheduleDay[]` | 按 `stepNumber` 升序排列的每日日程。 |
| `error` | `string` | 正常为 `""`。 |

`ExamTarget` 结构：`{ stepType, number, auditionType, parameterBaseLine, baseScore, forceEndScore, voteCountBaseLine, rankThreshold, scoreCurve: { parameter, vocal, dance, visual }[], rivals: { min, max }[], vocal, dance, visual, turn }`。

`days[]` 单日结构：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `stepNumber` / `addStepLevel` | `integer` | 步号与步等级加成。 |
| `selectedStepType` / `examResultType` | `string` | 已选日程枚举名（未选为 `"Unknown"`）与考试结果枚举名。 |
| `refreshStamina` / `auditionRank` | `integer` | 休息体力值 / 试镜名次。 |
| `isCurrent` / `isNext` / `refreshAvailable` | `boolean` | 是否当前待选步、下一步及休息是否可选。 |
| `stepTypes` / `selectableStepTypes` | `string[]` | 当日全部/可选日程，格式 `"<StepType>\|<stepKind>"`。 |
| `stepData` | `string[]` | 格式 `"<StepType>\|<ParameterType>"`（用于区分课程/授课侧重属性）。 |
| `lessonRewards` | `table \| null` | 仅 `stepNumber >= pendingStepNumber` 非空；键为 `StepType` 名，值为 `{ vocal, dance, visual, includesGrowth (true), source ("self:..."\|"open:..."\|"perfect:..."), staminaCost?, starGain?, bonuses?: { key, remaining, condition, stat, amount }[] }`。 |
| `eventRewards` | `table \| null` | 仅 `stepNumber >= pendingStepNumber` 非空；键为 `StepType` 名，值为单项 `{ vocal, dance, visual, includesGrowth, source, staminaCost?, bonuses? }` 或多项 `{ choices: [...] }`。 |

---

### `pilot.read.produce_options()`

读取当前待选日程（首个未选步）的可选日程格子与界面就绪态。

- **前置条件**：需有进行中培育；`scheduleScreenOpen` 仅当唯一 `ScheduleScreenView` 在前台且完全淡入（`alpha >= 0.99`）时为 `true`。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `scheduleScreenOpen` | `boolean` | 日程选择画面是否已在前台就绪。 |
| `currentStepNumber` / `pendingStepNumber` | `integer` | 当前步号与待选步号。 |
| `refreshAvailable` | `boolean` | 休息是否可选。 |
| `selectableStepTypes` | `string[]` | 全部可选的 `StepType` 名称（含可用的 `"Refresh"` 和 `"Interval"`）。 |
| `cells` | `{ index: integer, stepType: string, kind: string, parameterType: string, selectable: boolean }[]` | 界面展示的日程格子（不含 `Refresh` / `Interval`），`index` 为 **1-based**。 |
| `error` | `string` | 正常为 `""`。 |

---

### `pilot.read.produce_event()`

读取培育事件画面中的事件说明、附加效果与全部选项的文本、折算消耗/收益及可点状态。

- **前置条件**：需处于培育事件页面（存在 `ScheduleEventScreenPresenter` 或 `ProduceChoicesView`）；否则返回 `active = false, choicesReady = false, error = "no produce event screen"`。
- **参数**：无参数。
- **返回值**：

| 顶层字段 | 类型 | 说明 |
| --- | --- | --- |
| `active` | `boolean` | 是否检测到事件界面。 |
| `eventId` / `stepId` | `string` | 事件详情 ID（`StepEventDetailId`）与当前步 ID。 |
| `description` / `eventDescription` | `string` | UI 展示文本与 Master 事件描述文本。 |
| `source` | `"model" \| "master" \| "ui" \| ""` | 选项数据来源。 |
| `selectedIndex` | `integer` | 当前高亮/已选的 **1-based** 选项索引，未选为 `0`。 |
| `isEventExecuting` / `isEventExecuted` / `isBusy` | `boolean` | 事件是否正在执行/已执行完毕/Presenter 繁忙。 |
| `choicesReady` | `boolean` | 选项面板及至少一个按钮是否已完成淡入且非繁忙/非加载（等待此值为 `true` 再调用 `produce_event_choose`）。 |
| `eventEffects` | `{ id, type, valueMin, valueMax, resource }[]` | 事件固有效果列表。 |
| `choices` | `ProduceEventChoice[]` | 选项列表（`index` 为 **1-based**）。 |
| `error` | `string` | 正常为 `""`。 |

`choices[]` 关键字段：`index`（1-based）、`id`、`text`、`cost`、`badge`、`stamina`、`producePoint`、`staminaCost`（已计入授课体力倍率修正）、`producePointCost`、`staminaRecoverFlat`、`staminaRecoverPermil`、`producePointGain`、`statGain`、`includesGrowth`、`vocal`、`dance`、`visual`、`voteCountGain`、`starGain`、`hasReward`、`produceCardId`、`produceCardUpgradeCount`、`alwaysSuccessful`、`successProbabilityPermyriad`、`description`、`selected`、`disabled`、`valid`、`active`、`ready`、`bonuses?`（授课/外出/活动事件有额外支援卡或道具加成时附带）。

---

### `pilot.read.produce_reward()`

读取培育技能卡/P 饮料/道具奖励选择页的候选列表与按钮可用状态。

- **前置条件**：需处于奖励选择界面（`ProduceSelectRewardView` 可见、CanvasGroup 链完全就绪且未被 `RewardGetView(Clone)` 遮挡）；否则返回 `{ active = false, rewards = {}, error = "no ready produce reward screen" }`。
- **参数**：无参数。
- **返回值**：

| 顶层字段 | 类型 | 说明 |
| --- | --- | --- |
| `active` | `boolean` | 奖励选择视图是否就绪。 |
| `rewardType` / `selectStatus` | `string` | 资源类型枚举名（如 `"ProduceCard"`、`"ProduceDrink"`）与选择状态（如 `"None"`、`"Selected"`、`"Skip"`）。 |
| `selectedIndex` | `integer` | 已选中项的 **1-based** 序号，未选为 `0`。 |
| `receiveEnabled` / `receiveReady` | `boolean` | 领取按钮逻辑可用 / 物理可点（无遮挡且完成淡入）。 |
| `rerollEnabled` / `excludeEnabled` | `boolean` | 重抽按钮 / 排除按钮是否可点。 |
| `skipVisible` / `skipReady` / `skipChecked` | `boolean` | 跳过按钮可见、可点及勾选状态（游戏仅在饮料已满且为饮料奖励时显示跳过）。 |
| `drinkLimitWarning` | `boolean` | 饮料已满警告条是否可见。 |
| `receiveText` / `rerollText` / `excludeText` | `string` | 各按钮当前展示文本。 |
| `rewards` | `table[]` | 候选奖励列表，元素含 `{ index (1-based), selected, id, name, resourceType, cardId, cardUpgradeCount, cardRarity, cardCategory, itemId, drinkId, drinkRarity, drinkPlanType, addParameter, quantity, isNew, recommended, isEvent, description }`。 |
| `error` | `string` | 正常为 `""`。 |

---

### `pilot.read.produce_shop()`

统一读取普通培育商店（`ScheduleShopScreenPresenter`）及 NIA/HIF 幕间商店（`ScheduleIntervalScreenPresenter`）的商品列表、价格、购买状态与刷新可用性。

- **前置条件**：需处于培育商店或幕间页面，或事务表中仍存有当步商品列表；否则返回 `shopScreenOpen = false, error = "not in produce shop"`。
- **参数**：无参数。
- **返回值**：

| 顶层字段 | 类型 | 说明 |
| --- | --- | --- |
| `inProgress` / `shopScreenOpen` | `boolean` | 培育是否进行中 / 商店视图是否在前台就绪且商品列表非空。 |
| `shopKind` | `"shop" \| "interval" \| ""` | 区分普通商店与幕间商店。 |
| `producePoint` | `integer` | 当前持有 P 点。 |
| `upgradePrice` / `deletePrice` | `integer` | 商店强化 / 删卡价格。 |
| `remainRerollCount` | `integer` | 普通商店剩余重抽次数；幕间商店为 `-1`。 |
| `refreshAvailable` / `refreshEnabled` / `refreshReady` | `boolean` | 刷新按钮存在 / 未禁用且余额足够 / 无遮挡可安全调用 `produce_shop_refresh`。 |
| `refreshPrice` / `refreshUsesProducePoint` / `refreshRemainCount` | `integer` / `boolean` / `integer` | 刷新费用（普通商店为 `0`，幕间为实时 PP 费用）、是否消耗 PP、剩余免费刷新次数（幕间为 `-1`）。 |
| `intervalUpgradeRemainCount` / `intervalCustomizeRemainCount` | `integer` | 幕间商店剩余可强化/可改造次数（普通商店为 `-1`）。 |
| `selectIndex` / `selectedName` / `buyDisabled` | `integer` / `string` / `boolean` | 当前选中槽位（**0-based**，未选为 `-1`）、商品名与购买按钮禁用态。 |
| `items` | `ProduceShopItem[]` | 商品数组（`index` 为 **0-based**）。 |
| `error` | `string` | 正常为 `""`。 |

`items[]` 元素结构：`{ index (0-based), position, name, resourceId, resourceType, rarity, planType, description, price, nextPrice, purchased, locked, upgradeCount, discount, canBuy, isExclude, remainCount (普通商店 -1), staminaRecoverValue, slotCategory ("shop"|"buy_card"|"change_card"|"buy_drink"|"card_upgrade"|"card_customize"|"recover_stamina"|"interval") }`。

---

### `pilot.read.produce_outing()`

读取培育外出/营业（おでかけ / 営業）页面的各候选项数据。

- **前置条件**：需处于外出页面（`ScheduleBusinessScreenPresenter`）或事务表 `UserProduceProgressBusinessList` 存在候选项；否则 `outingScreenOpen = false, error = "no outing options"`。
- **参数**：无参数。
- **返回值**：`{ outingScreenOpen: boolean, options: OutingOption[], error: string }`

| `OutingOption` 字段 | 类型 | 说明 |
| --- | --- | --- |
| `index` | `integer` | **1-based** 选项序号。 |
| `type` | `string` | `BusinessType` 枚举名（可用于 `produce_outing_choose({ businessType = ... })`）。 |
| `name` | `string` | 选项名称。 |
| `stamina` | `integer` | 体力变化/消耗值。 |
| `producePoint` | `integer` | P 点变化/获得值。 |
| `fanVoteValue` | `integer` | 粉丝/投票收益。 |
| `number` | `integer` | 游戏内部选项编号。 |

---

### `pilot.read.produce_cards()`

读取当前培育持有牌组，并在处于技能卡改造全屏页（`ScheduleCustomizeScreenPresenter`）或改造选卡浮层（`ProduceCustomizeCardSelectorOverlayPresenter`）时，返回改造阶段、可执行卡号与改造配方列表。

- **前置条件**：需有进行中培育（任意页面可读 `cards`；改造字段仅在改造页/改造浮层位于前台且无加载/无 `ErrorSheet` 时有效）。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `customizeScreenOpen` / `overlayOpen` | `boolean` | 改造页或改造浮层是否就绪 / 是否为浮层模式。 |
| `upgradePending` | `boolean` | 仅全屏改造页检测到下一个待结算效果为 `ProduceCardUpgrade` 时为 `true`。 |
| `customizePhase` | `"none" \| "select_card" \| "select_option" \| "transition"` | 当前改造子阶段。 |
| `remainingCustomizeCount` | `integer` | 剩余可新选改造卡张数（非改造状态或不可读时为 `-1`）。 |
| `selectCustomizeIndex` | `integer` | 已选配方下标（**0-based**，未选为 `-1`）。 |
| `selectedCardNumber` / `selectedCustomizeCount` / `selectedCustomizeId` | `integer` / `integer` / `string` | 当前选中卡牌的培育牌号、已改造次数与已选改造 ID。 |
| `executeReady` / `customizeListReady` / `overlayDidCustomized` | `boolean` | 确认改造按钮就绪 / 选卡网格就绪 / 浮层是否已执行过改造。 |
| `affordableCardCount` / `selectableOptionCount` | `integer` | 满足费用与上限条件的候选卡数量 / 当前卡可用配方数。 |
| `eligibleCardNumbers` | `integer[]` | 符合改造条件的卡牌 `number` 列表（`select_card` 阶段填充）。 |
| `customizeOptions` | `{ index: integer, customizeId: string, cost: integer, lackCost: boolean, available: boolean, locked: boolean }[]` | 当前卡的全部改造配方（`select_option` 阶段填充，`index` 为 **0-based**）。 |
| `cards` | `{ number, produceCardId, name, rarity, category, upgradeCount, customizing, deleted, canCustomize }[]` | 当前培育牌组（按 `number` 唯一区分同名牌）。 |
| `error` | `string` | 正常为 `""`；无牌时为 `"no produce cards"`。 |

---

### `pilot.read.produce_drink_max()`

读取 P 饮料超出携带上限时弹出的丢弃/保留选择弹窗（`ProduceDrinkMaxSheetPresenter`）状态。

- **前置条件**：需当前弹出饮料上限弹窗；否则返回 `active = false, ready = false, error = "no drink max sheet active"`。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `active` / `ready` | `boolean` | 弹窗是否激活 / 动画完成、无加载且 `items` 非空。 |
| `drinkLimitCount` | `integer` | 饮料携带上限。 |
| `hasCount` / `addCount` / `discardCount` / `selectedCount` | `integer` | 原持有数 / 新获得数 / 需丢弃数（`max(0, hasCount + addCount - drinkLimitCount)`）/ 当前已勾选数。 |
| `selectionMode` | `"keep"` | 固定为 `"keep"`，表示弹窗中勾选的是要保留的饮料。 |
| `items` | `{ slot: integer, isGetDrink: boolean, drinkIndex: integer, isSelected: boolean, isNew: boolean, id: string, name: string, rarity: string, planType: string, description: string }[]` | 全部饮料槽位（`slot` 为 **0-based**）。 |
| `error` | `string` | 正常为 `""`。 |

---

### `pilot.read.produce_live_state()`

读取培育结算阶段 Live 演出的播放状态与跳过控制可用性，供 [`pilot.act.produce_live_action`](./act-api.md) 绑定。

- **前置条件**：任意页面均可调用（非 Live 演出时返回 `phase = "inactive"`）。仅对来自培育且非教程的 Live 演出开放跳过操作。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `phase` | `"inactive" \| "waiting" \| "show" \| "skip" \| "confirm" \| "blocked" \| "unsupported"` | 当前演出控制状态机阶段。 |
| `sceneId` | `integer` | `LiveScenePresenter` 实例 ID（未在 Live 中为 `0`）。 |
| `sheetId` | `integer` | Live 跳过确认 `SimpleSheetPresenter` 实例 ID（非 `confirm` 阶段为 `0`）。 |
| `layer` | `string` | 顶层浮层类名，无浮层时为 `"(none)"`。 |

**`phase` 含义**：`inactive`（不在演出或已结束）、`unsupported`（非培育/教程 Live）、`waiting`（加载/暂停/拍照/弹窗淡入中）、`show`（控件已自动隐藏，需先调用 `op="show"`）、`skip`（`AllSkipButton` 可点，可调用 `op="skip"`）、`confirm`（确认跳过弹窗就绪，可调用 `op="confirm"`）、`blocked`（顶层为未知弹窗）。

---

## 考试与实时牌局

### `pilot.read.exam_state()`

读取实时考试/课程/爬塔考试的完整全信息牌局状态，直接作为 [`pilot.solver.exam_session_step`](./solver-api.md) / `solve_live_exam` 的输入，同时附带当前任意活动选牌浮层 `selectOverlay`。

- **前置条件**：
  - 需处于活跃考试画面（`ExamScreenPresenter` 活跃且未触发强制结束 `IsExamForceEnd`）；否则返回 `{ active = false, selectOverlay = ..., error = "no exam screen active" }`。
  - 即使不在考试画面，仍会实时读取 `selectOverlay`（课外商店/事件的强化、删卡、换卡浮层均依赖此字段）。
  - **大负载提醒**：导出全部 5 个牌区、状态效果列表、随机数与对手逐回合分。
- **参数**：无参数。
- **返回值**（`active == true` 时）：

| 分组 | 字段 | 类型 | 说明 |
| --- | --- | --- | --- |
| **执行与控制** | `active` / `isInProgress` / `isCommandPlaying` / `isBusy` / `isInitialized` / `isShowTurnEndButton` / `isTurnCardPlayEnd` | `boolean` | 牌局运行、动画与回合结束按钮状态。 |
| | `statusType` | `string` | 考试模型 `StatusType` 枚举名。 |
| **种子与标识** | `seed` / `randomState` | `integer` | 初始随机种子与当前 PRNG 状态（无符号 32 位整数）。 |
| | `settingId` / `produceId` / `idolCardId` / `planType` / `stepType` | `string` | 考试设置、剧本（爬塔时为 `""`）、偶像卡（爬塔取 `TowerIdolCardId`）、流派与步类型。 |
| **回合与得分** | `currentTurn` / `limitTurn` / `remainTurn` | `integer` | 当前回合、总回合数、剩余回合数。 |
| | `score` / `scoreVocal` / `scoreDance` / `scoreVisual` | `integer` | 总分与三属性分项得分。 |
| | `clearBorder` / `limitBorder` | `integer` | 过关线与完美/上限线。 |
| **体力与指针** | `stamina` / `maxStamina` / `block` | `integer` | 体力、上限与元气（护盾）。 |
| | `turnCardPlayCount` / `examCardPlayCount` / `playableValueAddCount` | `integer` | 本回合出牌数 / 全场出牌数 / 额外出牌次数。 |
| | `fullPowerPoint` / `fullPowerPointSum` / `totalConsumeStamina` | `integer` | 全力值、累计获得全力值、累计消耗体力。 |
| | `stanceType` / `stanceStep` / `stanceChangeCount` / `stanceConcentrationCount` / `stancePreservationCount` / `stanceFullPowerCount` | `string` / `integer` | 指针类型（强气/温存/全力等）、阶段与全场切换次数统计。 |
| **属性倍率** | `vocalBonusPermil` / `danceBonusPermil` / `visualBonusPermil` | `integer` | 三属性得分倍率（千分比）。 |
| | `vocalConfigParameter` / `danceConfigParameter` / `visualConfigParameter` | `integer` | 考场三属性基础参数权重。 |
| **考场与对手** | `turnTargets` | `{ turn: integer, type: "vocal"\|"dance"\|"visual"\|"unknown", permil: integer }[]` | 逐回合流行属性与对应倍率（`turn` 为 1-based）。 |
| | `opponents` | `ExamOpponents \| null` | `{ isStaticNpcScore, npcScoreMultiplePermil, npcs: { id, number, scoreMin, scoreMax, currentScore, scoreList: integer[]\|null }[]\|null, ranks: { rank, examBattleRank, conditions: { examTriggerId, count }[] }[]\|null }`。 |
| | `gimmicks` | `{ turn, id, startTurn, remainingTurn, isPositive, text }[]` | 考场逐回合特殊机制（P 物品/场地效果）。 |
| **五大牌区** | `hand` / `deck` / `grave` / `lost` / `hold` | `ExamCard[]` | 手牌、牌库、弃牌、消耗、保留区（按游戏顺序 0-based，每张卡结构见下）。 |
| **资源与效果** | `drinks` | `{ index: integer, id, name, rarity, canUse: boolean }[]` | 持有饮料列表（`index` 为 **0-based**）。 |
| | `items` | `{ id, name, fireCount, fireLimit, enchantIds: string[] }[]` | 生效 P 道具及已触发次数。 |
| | `supportCards` / `supportCardSource` / `turnUsedSupportCardIds` | `table[]` / `string` / `string[]` | 支援卡考试效果（`{ supportCardId, permil, cardSearchId, filterParameterType }`）、来源（`"exam"\|"examList"\|"produceProgress"\|"progressReadFailed"\|"none"`）及本回合已触发 ID。 |
| | `statusValues` | `table` | 关键状态聚合字典（`lessonBuff`、`review`、`aggressive`、`enthusiastic`、`parameterBuffTurn`、`slumpTurn`、`uplifting`、`antiDebuff`、`staminaConsumptionDownFix`、`staminaConsumptionAddTurn`、`blockAddDown`、`blockAddDownFix`、`staminaRecoverAdd`、`lessonParameterMultiple`、`lessonBuffMultiple`、`playableValueAddCount`、`fullPowerPoint`）。 |
| | `statusEffects` | `table[]` | 完整逐条状态效果数组（含 `type`、`name`、`turn`、`iconValue`、`value`、`uses`、`turnCount`、`isTurnLimited`、`isPassingTurnStart`、`isCountLimited`、`isCountInTurnLimited`、`limitCountInTurn`、`limitCountInTurnRemain`、`isEncoreEnchant`、`fromItem`、`className`、`originId`、`triggerId`、`statusEnchantId`、`searchId`、`effects`、`fromExamEffectIds`、`initialPhaseCounts`）。 |
| | `triggeredEnchants` | `string[]` | 已触发附魔日志列表。 |
| **选牌与错误** | `selectOverlay` | `table` | 选牌浮层快照（见下方说明）。 |
| | `error` | `string` | 正常为 `""`。 |

**`ExamCard` 结构**：`{ id, guid, name, rarity, upgradeCount, baseUpgradeCount, effectUpgradeLevels, isMoveEffectUsedInTurn, customizeCount, evaluation, staminaCost, category, planType, fixedDeckOrder, playable (仅手牌且 HandView 对齐时为 boolean，其余为 null), customizeGrowEffectIds, dynamicGrowEffectIds, dynamicGrowEffects: { id, effectType, value }[], lessonValueAdd, lessonHitAdd, blockValueAdd, costValueAdd, costFullPowerPointAdd, supportUpgradeIds, growthProgress?: { id, spendCount, phaseCount } }`。

**`selectOverlay` 三种形态**：
1. **未激活**：`{ active = false, min = 0, max = 0, description = "", cards = {} }`。
2. **课外选牌**（强化/删卡/换卡等，非 `ExamCardData`）：`{ active = true, selectorId, min, max, description, cards: { id, name, upgradeCount, restricted, selected }[], upgradeReady, changeReady }`。
3. **考试内选牌**（`ExamCardData`）：在形态 2 基础上，每条 `cards[]` 包含完整 `ExamCard` 字段 + `restricted`、`selected`、`focused`、`bound`、`tapReady`，且顶层额外包含 `selectionGuard`（SHA-256，供 `exam_select_cards` 绑定）、`selectedCount`、`submitReady`。

---

### `pilot.read.exam_hand()`

轻量读取当前活跃考试的手牌、饮料、基础数值与选牌浮层，避免读取牌库/弃牌区与全部状态效果。

- **前置条件**：需处于活跃考试画面；否则返回 `{ active = false, hand = {}, drinks = {}, error = "no exam screen active" }`。
- **参数**：无参数。
- **返回值**（`active == true` 时）：`{ active = true, currentTurn, limitTurn, stamina, block, score, isBusy, isShowTurnEndButton, hand, drinks, selectOverlay, error = "" }`（`hand`/`drinks`/`selectOverlay` 结构与 `exam_state()` 相同）。

---

### `pilot.read.exam_forecast()`

调用游戏原生 `ExamScreenPresenter.GetCardForecast` 逐张计算当前手牌的单步收益预测，并选出原生评分最高的可出手牌索引。

- **前置条件**：需处于活跃考试画面；否则返回 `{ active = false, recommendIndex = -1, recommendSource = "none", cards = {}, error = "no exam screen active" }`。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `active` | `boolean` | 是否在考试中。 |
| `handCount` | `integer` | 当前手牌数量（仅 `active = true`）。 |
| `recommendIndex` | `integer` | 原生单步预测最优可出手牌的 **0-based** 下标；无推荐时为 `-1`。 |
| `recommendSource` | `"forecast" \| "none"` | 推荐来源。 |
| `cards` | `{ index: integer, card: ExamCard, playable: boolean, forecast: { parameter, stamina, block, evaluateScore, fullPowerPoint, isTurnEnd } \| null, error: string }[]` | 逐张手牌预测结果（`index` 为 **0-based**）。 |
| `error` | `string` | 正常为 `""`。 |

---

### `pilot.read.exam_result()`

读取试镜/期末考结算画面数据，或在非试镜结算画面时尝试读取当前课程（Lesson）的实际目标得分。

- **前置条件**：需处于试镜结算页（`AuditionBattleResultScreenPresenter`）或课程结算页（`ExamResultScreenPresenter`）。
- **参数**：无参数。
- **返回值**：

**形态 A：试镜结算页（`active == true`）**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `active` | `true` | 严格表示当前为试镜结算页。 |
| `isComplete` / `isWin` | `boolean` | 结算是否完成 / 是否胜出合格。 |
| `score` / `scoreVocal` / `scoreDance` / `scoreVisual` | `integer` | 总得分及三属性分项得分。 |
| `rankingBorder` | `integer` | 名次及格线。 |
| `error` | `string` | `""`。 |

**形态 B：非试镜结算页（含课程结算页，`active == false`）**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `active` | `false` | 不在试镜结算页（课程结算页亦返回 `false`）。 |
| `error` | `string` | `"no audition result screen active"`（或异常信息）。 |
| `lessonScore` | `integer \| null` | 处于匹配课程结算页时返回实际目标值 `ExamEndResult.ResultTargetValue`，否则为 `null`。 |
| `lessonMissingReason` | `string \| null` | 无法读取 `lessonScore` 时的原因。 |
| `lessonScoreSource` | `"UserProduceProgress.ExamEndResult.ResultTargetValue" \| null` | 成功读取 `lessonScore` 时的来源标识。 |

---

## 偶像之路（爬塔）

### `pilot.read.tower_progress()`

从账号内存读取所有有效角色的偶像之路（爬塔）进度摘要。

- **前置条件**：需已登录，**无需进入偶像之路页面**。登录前**抛出错误** `"tower progress unavailable before login"`。
- **参数**：无参数。
- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `userId` | `string` | 当前账号 ID。 |
| `towers` | `{ characterId: string, towerId: string, total: integer, completed: integer, stars: integer }[]` | 各角色塔进度；`total` 为总层数，`completed` 为已通关层数，`stars` 为累计星数（全满星条件 `stars == total * 3`）。 |

---

### `pilot.read.tower_state(params?)`

读取偶像之路全流程（主页 → 选人 → 楼层列表 → 编队与开战确认 → 考试 → 结算与排名更新）的统一状态机、防变校验令牌 `guard` 与阶段载荷 `data`。

- **前置条件**：需已登录且无加载/无关闭中浮层。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `characterId` | `string` | 否* | `""` | 目标角色 ID（如 `"hski"`）。传空串 `""` 或省略参数表时，**仅用于发现前台中断结算页（`TowerResultScreenPresenter`）的所属角色**；其他页面传空串将直接返回 `phase = "waiting"`。 |

- **返回值**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `phase` | `string` | 状态机阶段名（见下表）。 |
| `accountDay` | `string` | 基于 `(userId, nextResetDayTime)` 的 SHA-256，用于每日重置隔离。 |
| `characterId` | `string` | 当前绑定的角色 ID（发现中断结算时由桥接自动回填）。 |
| `towerId` | `string` | 目标塔 ID（未确定时为 `""`）。 |
| `floor` | `integer` | 当前楼层号（1-based，无楼层时为 `0`）。 |
| `layer` | `string` | 顶层浮层类名；**无浮层时为空串 `""`**（注意与 `GameSnapshot.topLayer` 的 `"(none)"` 不同）。 |
| `guard` | `string` | 当前阶段的防变令牌（SHA-256 或回合号），供 [`pilot.act.tower_action`](./act-api.md) 核验。 |
| `opening` | `string` | 仅在爬塔考试第 1 回合、尚未出牌且无选牌浮层时生成 SHA-256，用于把未操作开局绑定至弃考请求与弃考确认。 |
| `rankingId` | `integer` | 仅 `phase == "ranking_update"` 时为排名更新浮层实例 ID，其余为 `0`。 |
| `ready` | `boolean` | 当前阶段是否有可直接提交的 `tower_action` 动作。 |
| `data` | `table` | 随 `phase` 变化的载荷数据（默认空表 `{}`）。 |

**`phase` 阶段与 `data` 对应关系**：

| `phase` | 含义 | `data` 内容 |
| --- | --- | --- |
| `waiting` | 未就绪 / 加载中 / 未登录 / 位于其他页 | `{}` |
| `home` / `unfinished` | 位于主页且无未完成考试 / 主页或选人页检测到未完成爬塔考试 | `{}` |
| `top` | 选人页且目标角色已找到并解锁（支持 `op = "choose"`） | `{}` |
| `unavailable` / `ambiguous` / `wrong_character` / `blocked` | 角色缺失或锁定 / 匹配不唯一 / 当前塔不属于指定角色 / 顶层存在未识别浮层 | `{}`（`wrong_character` 时保留原页已读 `data`，但 `ready = false`） |
| `stage` | 楼层列表页（支持 `op = "open"`） | `{ floors: { floor, clearRank, available }[], total, inProgress, lastFloor: integer\|null, retired: boolean\|null }` |
| `battle` | 楼层开战确认页（`guard` 为当前主副记忆摘要，支持 `op = "auto"` / `"start"`） | `{ canAuto: boolean, canStart: boolean }` |
| `auto_prompt` | 自动组卡覆盖确认弹窗（`SimpleSheetPresenter`，支持 `op = "confirm_auto"`） | `{}` |
| `formation` | 自动组卡结果回执弹窗（`guard` 为推荐编队摘要，支持 `op = "close_formation"`） | `{}` |
| `exam` | 爬塔考试等待输入或选牌浮层就绪（支持 `play` / `end` / `select` / `skip_select` / `request_retire`） | 完整 [`exam_state()`](#pilotreadexam_state) 对象（含 `opponents.npcs` 与 `opponents.ranks`） |
| `turn_confirm` | 回合结束确认弹窗（`guard` 为当前回合号字符串，支持 `op = "confirm_end"`） | `{}` |
| `retire_confirm` | 弃考二次确认弹窗（仅 `opening` 有效且本地化文案匹配时进入，支持 `op = "confirm_retire"`） | `{}` |
| `result` / `score` / `rank` | 结算动画中 / 得分确认就绪 / 评级确认就绪（支持 `confirm_score` / `confirm_rank`） | `{ isWin, score, clearRank, battleRank, rankingBorder, npcs }` |
| `ranking_update` | 同角色制作人排名更新浮层（`rankingId ~= 0`，支持 `op = "close_ranking"`） | 同 `result` |

```lua
-- 1. 探测中断在结算页的爬塔场次归属角色
local interrupted = pilot.read.tower_state({ characterId = "" })
if interrupted.characterId ~= "" then
  pilot.log("发现待结算角色:", interrupted.characterId, "phase:", interrupted.phase)
end

-- 2. 读取指定角色当前爬塔状态
local st = pilot.read.tower_state({ characterId = "hski" })
if st.phase == "stage" and st.ready then
  pilot.log("总层数:", st.data.total, "当前楼层条目:", #st.data.floors)
end
```

---

## 竞技场 PvP

### `pilot.read.pvp_state(params?)`

读取竞技场（コンテスト）摘要、赛前完整双方阵容与赛季规则（供胜率估算/编队优化），或已完成对战的详细战报（供回放/一致性核验）。

- **前置条件与互斥约束（不满足将抛出 Lua 错误）**：
  - `includeMemories = true` **必须**同时传 `includeLineups = true`，否则抛出 `"pvp_state: includeMemories requires includeLineups"`。
  - `includeLineups = true` 与 `includeResult = true` **严格互斥**，同时为 `true` 抛出 `"pvp_state: select lineups or result, not both"`。
  - **摘要模式**（无参或三者均为 `false`）：可在任意页读取基础计数（停留在 `PvpRateTopScreenPresenter` 时读取实时对手与挑战次数，否则 `rivals` 为空并回退登录快照）。
  - **赛前阵容模式**（`includeLineups = true`）：**必须停留在无加载、无浮层遮挡的竞技场对手列表页**（`PvpRateTopScreenPresenter`），否则抛出 `"pvp_state: wait for the unobstructed PvpRateTop screen"`。**大负载提醒**（叠加 `includeMemories = true` 时会导出账号全部可用竞技场记忆库）。
  - **赛后战报模式**（`includeResult = true`）：**必须停留在无加载、无浮层遮挡的对战结果/历史详情页**（`ContestHistoryResultScreenPresenter`、`ContestTotalResultScreenPresenter` 或 `ContestLogTopScreenPresenter`），否则抛出 `"pvp_state: open a completed contest result"`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `includeLineups` | `boolean` | 否 | `false` | 读取赛季规则 `rules`、我方阵容 `own`、各对手舞台编队 `rivals[].teams` 与挑战绑定令牌 `rivals[].lineupGuard`。 |
| `includeMemories` | `boolean` | 否 | `false` | 需配合 `includeLineups = true`；在 `own.memories` 中附带账号全部可用于竞技场的记忆库（普通胜率估算无需开启）。 |
| `includeResult` | `boolean` | 否 | `false` | 读取已完成比赛的详细战报 `battle` 及匹配的当前 `rules`（若为旧版本/旧赛季战报则 `rules = null`）。与 `includeLineups` 互斥。 |

- **返回值**（按模式区分）：

| 模式 | 顶层字段 |
| --- | --- |
| **摘要模式**（默认） | `{ remainingChallenges, rank, rate, rivals: { slot ("high"\|"middle"\|"low"), userId (""), name, power }[] }` |
| **赛前阵容模式**（`includeLineups = true`） | `{ remainingChallenges, rank, rate, grade, rules: PvpRules, own: PvpUnit, rivals: PvpRivalFull[] }` |
| **赛后战报模式**（`includeResult = true`） | `{ remainingChallenges, rank, rate, rivals: [], battle: PvpBattle, rules: PvpRules \| null }` |

**关键嵌套结构**：

- **`PvpRules`**：`{ appVersion, masterHash, configId, examSettingId, examBattleFirstRankBonusPermil, searchVersion, commonDecks: { planType, cards: PvpCard[], searchTurns, searchCommands }[], stages: { stage (1-based), unlockedSlots, planType, turn, vocal, dance, visual, scoreConfigId, scoreTable: { parameter, vocalPermil, dancePermil, visualPermil }[], itemIds, penaltyMinPermil, penaltyMaxPermil, gimmickId }[] }`。
- **`PvpUnit` (`own`)**：`{ power, conversions: { beforeProduceCardId, afterProduceCardId }[], teams: { stage (1-based), slots: (PvpSlot | null)[] }[], supportBonusPermyriad, allowSameCharacter, memories?: PvpMemory[] (仅 includeMemories = true) }`。
- **`PvpRivalFull` (`rivals[]`)**：`{ slot, userId (""), name, power, earnedRate, isNpc, teams: { stage (1-based), slots: (PvpSlot | null)[] }[], lineupGuard (64 位十六进制 SHA-256 或 null) }`。
- **`PvpSlot`**：`{ main: PvpMemory, sub: PvpMemory | null, isDefault: boolean | null (对手非空), conversions: { beforeProduceCardId, afterProduceCardId }[] | null (对手非空), power, supportBonusPermyriad, examEffectType, vocal, dance, visual, stamina, memoryCards: { id, upgradeCount, customizeCount, customizeGrowEffectIds }[], memoryItemIds: string[], vocalBonusPermil, danceBonusPermil, visualBonusPermil }`。
- **`PvpMemory`**：`{ memoryId (我方非空，对手为空串 ""), examEffectType, characterId, idolCardId, planType, power, idolCardLevelLimitRank, idolCardPotentialRank, isPrimaStella, vocal, dance, visual, stamina, cards: PvpCard[], itemIds: string[] }`。
- **`PvpCard`**：`{ id, upgradeCount, customizes: { id, customizeCount }[], freeCustomizes: { id, customizeCount }[], customizeCount, customizeGrowEffectIds: string[] }`。
- **`PvpBattle` (`battle`)**：`{ appVersion, masterVersion, masterHash, examSettingId, vocal, dance, visual, isValidVersion, isHistory, isRehearsal, isWin, stages: { stage (1-based), limitTurn, vocal, dance, visual, gimmickId, own: (PvpPlayer | null)[], rival: (PvpPlayer | null)[], userBattleScore, rivalBattleScore, userWinBonus, rivalWinBonus, userTotalScore, rivalTotalScore, isWin }[] }`。
- **`PvpPlayer`**：`{ characterId, idolCardId, planType, examEffectType, power, seed, vocal, dance, visual, maxStamina, vocalBonusPermil, danceBonusPermil, visualBonusPermil, cards: PvpCard[], itemIds, customizeItemIds, selections: integer[] | null, rank, score, vocalScore, danceScore, visualScore }`。

- **注意事项**：
  1. `teams` 应按每个元素的 `stage` 字段（1-based）匹配舞台，不要假设与数组下标严格相等；`slots` 中空位是 JSON `null`（Lua `type(seat) == "userdata"`）。
  2. `memoryCards` 与 `memoryItemIds` 是游戏原生主副记忆合并结果（不含公共牌与舞台道具），不要手动拼接 `main` 与 `sub`；赛前三属性倍率（`*BonusPermil`）为预览值，入场后还会取整。
  3. `rivals[].lineupGuard` 绑定当前账号、匹配批次、赛季、剩余次数、规则与双方编队，发起挑战（`pvp_challenge`）与开战（`pvp_start`）必须原样传入该值。
  4. 快照包含玩家昵称与记忆标识，外发排障前应注意脱敏。

```lua
-- 1. 仅读取剩余次数与对手摘要
local summary = pilot.read.pvp_state()

-- 2. 读取赛前完整阵容用于胜率模拟（不可同时开启 includeResult）
local preview = pilot.read.pvp_state({ includeLineups = true })
local sim = pilot.solver.contest_simulate({
  mode = "simulate",
  snapshot = preview,
  samples = 128,
})

-- 3. 编队优化时附加记忆库
local inventory = pilot.read.pvp_state({ includeLineups = true, includeMemories = true })

-- 4. 在「対戦履歴 → 対戦詳細」页面读取已完成战报
local history = pilot.read.pvp_state({ includeResult = true })
```
