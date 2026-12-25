[← 返回总览](./README.md) · [只读接口 (`pilot.read.*`)](./read-api.md) · [求解器接口 (`pilot.solver.*`)](./solver-api.md) · [内置工具库 (`scripts/lib/*`)](./stdlib.md)

# 操作桥接接口 (`pilot.act.*`) 与安全护栏

本文档是 `gakumas-pilot` Lua 5.4 运行时全部操作接口 `pilot.act.*` 以及 `SafetyGuard` 安全护栏、投递语义与核实契约的完整参考。所有接口定义、参数校验与返回格式均以当前运行时源码（`crates/pilot-lua/src/host.rs`、`crates/pilot-core/src/guard.rs`、`crates/pilot-core/src/engine.rs`、`crates/pilot-core/src/backend.rs`、`crates/pilot-protocol/src/wire.rs` 及 `plugin/GakumasPilotBridge/*.cs`）为准。

> [!IMPORTANT]
> `pilot.act` **仅在在线运行模式**（`gkpilot run` / `gkpilot eval` 在线模式 / 桌面端任务与策略台）下注入；离线发现与 `gkpilot eval --snapshot` 沙箱中不存在 `pilot.act`。所有 `pilot.act.*` 调用的默认 RPC 超时均为 **`12,000 ms`**，无参数方法可省略参数表直接调用（如 `pilot.act.daily_collect_money()`）。

---

## 目录与方法速查表

`crates/pilot-lua/src/host.rs` 共向 `pilot.act` 绑定了 **52** 个操作方法。导航快捷方法 `screen_goto` 暴露在 `pilot.nav.goto_screen` / `pilot.nav.go_home`（详见 [总览](./README.md)），不位于 `pilot.act` 下。

### 1. 通用 UI、弹窗与加载遮罩（7）

| 方法 | 简述 | SafetyGuard 级别 / 授权 | 返回结构 |
| --- | --- | --- | --- |
| [`click_path`](#pilotactclick_pathparams) | 按层级路径点击 UI（先指针事件，回退回调） | 普通（受 `ErrorSheet`、关键词与 `CommerceSheet` 限制） | `ActionResult` |
| [`tap_path`](#pilotacttap_pathparams) | 按层级路径仅发送指针点击事件（不回退回调） | 普通（受 `ErrorSheet`、关键词与 `CommerceSheet` 限制） | `ActionResult` |
| [`invoke_callback`](#pilotactinvoke_callbackparams) | 按层级路径直接调用按钮回调（不发指针事件） | 普通（受 `ErrorSheet`、关键词与 `CommerceSheet` 限制） | `ActionResult` |
| [`tap_at`](#pilotacttap_atparams) | 按屏幕像素坐标射线点击顶层 UI | 普通（受 `ErrorSheet` 与 `CommerceSheet` 限制） | `ActionResult` |
| [`sheet_confirm`](#pilotactsheet_confirmparams) | 确认顶层弹窗（高危/交易弹窗强制绑定校验） | 普通（高危弹窗桥接端强制校验报价/层） | `ActionResult` |
| [`sheet_close`](#pilotactsheet_closeparams) | 取消/关闭顶层弹窗（仅点 `CancelButton`） | 普通 | `ActionResult` |
| [`loading_hide`](#pilotactloading_hide) | 立即隐藏卡死的加载遮罩 | 普通 | `ActionResult` |

### 2. 日常事务、AP 回复、社团、扭蛋与支援卡（15）

| 方法 | 简述 | SafetyGuard 级别 / 授权 | 返回结构 |
| --- | --- | --- | --- |
| [`ap_recover_item`](#pilotactap_recover_itemparams) | 使用 AP 道具回复（强绑定道具/库存/AP/数量） | 普通（桥接端强校验，禁止使用宝石） | `ActionResult` |
| [`daily_collect_money`](#pilotactdaily_collect_money) | 主页领取活动费（金币） | 普通 | `ActionResult` |
| [`work_select`](#pilotactwork_selectparams) | 工作主页选择工作类型（领取或进入派遣） | 普通 | `ActionResult` |
| [`work_start`](#pilotactwork_startparams) | 选择角色与时长并发起外出工作 | 普通 | `ActionResult` |
| [`gift_receive`](#pilotactgift_receiveparams) | 礼物箱一键领取或单条领取 | 普通 | `ActionResult` |
| [`mission_receive`](#pilotactmission_receiveparams) | 任务页一键领取当前标签页奖励 | 普通 | `ActionResult` |
| [`club_enter`](#pilotactclub_enter) | 导航至社团主页（`GuildTop`） | 导航（豁免宝石关键词扫描） | `ActionResult` |
| [`club_receive`](#pilotactclub_receive) | 社团领取已完成募集的道具 | 普通 | `ActionResult` |
| [`club_request`](#pilotactclub_request) | 社团打开募集道具选择弹窗 | 普通 | `ActionResult` |
| [`club_select_item`](#pilotactclub_select_itemparams) | 在社团募集选择弹窗中选中目标道具 | 普通 | `ActionResult` |
| [`club_donate`](#pilotactclub_donate) | 向社团成员的当前求助发起捐赠 | 普通 | `ActionResult` |
| [`capsule_enter`](#pilotactcapsule_enter) | 导航至硬币扭蛋机页（`CoinGashaTop`） | 导航（豁免宝石关键词扫描） | `ActionResult` |
| [`capsule_draw`](#pilotactcapsule_drawparams) | 打开指定日常硬币扭蛋机的抽取确认弹窗 | 普通（确认弹窗需配合 `sheet_confirm`） | `ActionResult` |
| [`support_enter`](#pilotactsupport_enter) | 导航至支援卡列表（`CardSupportCardList`） | 导航（豁免宝石关键词扫描） | `ActionResult` |
| [`support_upgrade`](#pilotactsupport_upgradeparams) | 分步打开支援卡详情/强化并执行 +1 级强化 | 普通（桥接端校验 +1 级且不消耗通用素材） | `ActionResult` |

### 3. 商店与兑换所（4）

| 方法 | 简述 | SafetyGuard 级别 / 授权 | 返回结构 |
| --- | --- | --- | --- |
| [`shop_enter`](#pilotactshop_enterparams) | 导航至商店（`ShopTop` / `ShopList` / `ShopJewel`） | 导航（豁免宝石关键词扫描） | `ActionResult` |
| [`shop_buy_item`](#pilotactshop_buy_itemparams) | 发起商店商品购买（默认仅放行免费礼包） | **宝石消费护栏**：仅 `freeOnly=true` 且（无 `price` 或 `price=0`）免确认；否则需 `confirm_danger`（且桥接端仍硬拒非免费项） | `ActionResult` |
| [`exchange_enter`](#pilotactexchange_enterparams) | 导航并切换至每日或活动兑换所 | 导航（豁免宝石关键词扫描） | `ActionResult` |
| [`exchange_buy`](#pilotactexchange_buyparams) | 按完整报价发起兑换所商品兑换（打开确认弹窗） | 普通（桥接端强校验 `ExchangeQuote`） | `ActionResult` |

### 4. 竞技场 PvP（4）

| 方法 | 简述 | SafetyGuard 级别 / 授权 | 返回结构 |
| --- | --- | --- | --- |
| [`pvp_enter`](#pilotactpvp_enter) | 导航至竞技场对手列表（`PvpRateTop`） | 导航（豁免宝石关键词扫描） | `ActionResult` |
| [`pvp_auto_set`](#pilotactpvp_auto_set) | 进入编队页或触发自动编队按钮 | 普通 | `ActionResult` |
| [`pvp_challenge`](#pilotactpvp_challengeparams) | 在对手列表选中指定对手进入战前确认 | 普通（传入 `lineupGuard` 时校验阵容摘要） | `ActionResult` |
| [`pvp_start`](#pilotactpvp_startparams) | 在战前确认页按 `lineupGuard` 发起挑战 | 普通（强制 64 位 `lineupGuard` 校验） | `ActionResult` |

### 5. 偶像之路（爬塔）（1）

| 方法 | 简述 | SafetyGuard 级别 / 授权 | 返回结构 |
| --- | --- | --- | --- |
| [`tower_action`](#pilotacttower_actionparams) | 偶像之路全阶段状态机操作（选人/选层/组卡/开考/出牌/选卡/结算/弃考） | **条件破坏性**：`op="request_retire"` 与 `op="confirm_retire"` 需 `confirm_danger` 或定向授权 `tower_retire`；其余 `op` 为普通 | `ActionResult` |

### 6. 培育准备、日程、事件、奖励、商店、改造与演出（16）

| 方法 | 简述 | SafetyGuard 级别 / 授权 | 返回结构 |
| --- | --- | --- | --- |
| [`produce_enter`](#pilotactproduce_enter) | 导航至培育主页（`ProduceTop`） | 导航（豁免宝石关键词扫描） | `{ message }` |
| [`produce_select_scenario`](#pilotactproduce_select_scenarioparams) | 在培育主页选择剧本/难度并进入下一步 | 普通 | `{ message }` |
| [`produce_select_idol`](#pilotactproduce_select_idolparams) | 在偶像选择页选择或确认培育偶像卡 | 普通 | `{ message, idolCardId }` |
| [`produce_formation`](#pilotactproduce_formationparams) | 培育开局编成状态机（推荐/求解器选回忆/下一步/开局） | 普通（桥接端强绑定 `guard`/`expectedLayer`/`apCost`） | `ProduceFormationResult` / `ActionResult` |
| [`produce_step_choose`](#pilotactproduce_step_chooseparams) | 在培育日程页选择当日行动（课程/外出/商谈/休息等） | 普通（`planning` 仅写入轨迹，不发送至游戏） | `{ message }` |
| [`produce_event_choose`](#pilotactproduce_event_chooseparams) | 在培育事件页选择事件选项 | 普通（`planning` 仅写入轨迹，不发送至游戏） | `{ message }` |
| [`produce_reward_action`](#pilotactproduce_reward_actionparams) | 培育奖励选择界面操作（选中/领取/重抽/排除/跳过） | 普通 | `{ message }` |
| [`produce_advance`](#pilotactproduce_advance) | 推进培育过场、对话、收货与差异展示（不触碰通用确认弹窗） | 普通 | `{ message }` |
| [`produce_live_action`](#pilotactproduce_live_actionparams) | 培育演出画面控制（显隐按钮/跳过/确认跳过） | 普通（桥接端绑定 `sceneId`/`sheetId`/`expectedLayer`） | `ActionResult` |
| [`produce_shop_buy`](#pilotactproduce_shop_buyparams) | 培育商谈/中场商店购买商品或打开服务选卡 | 普通 | `{ message }` |
| [`produce_shop_reroll`](#pilotactproduce_shop_reroll) | 旧版直接调用普通商店刷新（无守卫校验） | 普通（推荐改用 `produce_shop_refresh`） | `{ message }` |
| [`produce_shop_refresh`](#pilotactproduce_shop_refreshparams) | 守卫式刷新培育普通商店或中场商店 | 普通（校验价格、PP、商店类型与遮挡） | `ActionResult` |
| [`produce_shop_exit`](#pilotactproduce_shop_exit) | 退出培育商店/中场商店/改造界面 | 普通 | `{ message }` |
| [`produce_outing_choose`](#pilotactproduce_outing_chooseparams) | 在培育外出页选择外出选项 | 普通 | `{ message }` |
| [`produce_customize_choose`](#pilotactproduce_customize_chooseparams) | 在技能卡改造页或改造浮层选卡、选配方、执行或退出 | 普通（校验阶段、卡号、剩余次数与改造计数） | `{ message }` |
| [`produce_drink_max_discard`](#pilotactproduce_drink_max_discardparams) | 处理 P 饮料上限弹窗（指定弃置或保留槽位并确认） | 普通（校验原生元组列表后点击确认） | `{ message }` |

### 7. 考试出牌、饮料与选卡（5）

| 方法 | 简述 | SafetyGuard 级别 / 授权 | 返回结构 |
| --- | --- | --- | --- |
| [`exam_start`](#pilotactexam_start) | 跳过考试开场过场动画 | 普通 | `{ message }` |
| [`exam_play`](#pilotactexam_playparams) | 打出指定下标手牌（或按原生预测自动选牌） | 普通 | `{ message }` |
| [`exam_drink`](#pilotactexam_drinkparams) | 使用指定槽位的 P 饮料 | 普通 | `{ message }` |
| [`exam_end_turn`](#pilotactexam_end_turn) | 结束当前考试回合 | 普通 | `{ message }` |
| [`exam_select_cards`](#pilotactexam_select_cardsparams) | 处理考试中或培育中的选卡浮层（支持守卫式逐张选卡与跳过） | 普通（传入 `selectionGuard` 时启用严格守卫步进） | `{ message }` |

---

## 安全护栏与执行语义

### 1. 返回结构：`ActionResult` 与旧式培育/考试返回体

桥接层 `BridgeDispatch.cs` 将操作分为两类返回形态：

1. **标准 `ActionResult`**：全部 L1/L3 原子操作（`ExecuteInput` 中的 31 个 `pilot.act` 方法，以及 `pilot.nav` 对应的 `screen_goto`）以及 `produce_formation`、`produce_live_action`、`produce_shop_refresh` 返回带 `status` 与 `message` 的表（`produce_formation` 部分分支会附带扩展字段）：

   ```lua
   ---@class ActionResult
   ---@field status "requested"|"completed"|"pending"|"unavailable"|"blocked"|"failed"
   ---@field message string
   ```

   | `status` | 含义 | 是否已触发游戏输入 | 推荐处理方式 |
   | --- | --- | --- | --- |
   | `"requested"` | 已向游戏控件或异步方法派发输入 | 是（输入已发出，**绝不是业务回执**） | 必须配合 `lib.ui.wait_until` 重读业务状态（如余额、次数、等级、层变化）确认到账 |
   | `"completed"` | 桥接层已当场观测到后置条件满足（如已在目标页、加载遮罩本就空闲、回忆卡组已完成原子写入并回读核对） | 视方法而定（幂等命中或同步落盘） | 可继续下一步；关键路径仍建议核对外部业务状态 |
   | `"pending"` | 中间过渡态（如 `exchange_enter` 刚触发页面跳转尚未到列表，或 `produce_live_action` 控件正在淡入淡出） | 仅触发前置跳转或未发送最终输入 | 等待状态稳定后重新观测并继续，不视为失败 |
   | `"unavailable"` | 目标控件/界面未就绪、找不到或已失活（如未打开目标页、列表未初始化） | 否（在触发动作前退出） | 仅当确定无副作用时，等待界面就绪或重新导航 |
   | `"blocked"` | 桥接层前置守卫拒绝（如 `expectedLayer` 不匹配、报价/数量/库存变化、按钮被遮挡或禁用、`CommerceSheet` 隔离） | 否（未向游戏派发目标动作） | **立即停止或重新读取完整状态规划**，保留原始拒绝原因；禁止用通用点击绕过 |
   | `"failed"` | 调用游戏原生回调时捕获了 `Il2CppException` / `TargetInvocationException` 或写入后校验失败 | **可能已经产生副作用** | 绝不当作 `unavailable` 重试；必须重新读取状态确认实际结果，不明则停止 |

   > [!CAUTION]
   > `status == "requested"` **仅表示输入已送达游戏端**，不代表服务器已处理或物品已到账。`status` 为 `"blocked"` / `"unavailable"` / `"failed"` 时，RPC 层本身 `ok = true`，**不会抛出 Lua 异常**，而是返回上述表（`PilotEngine` 会在 `steps.jsonl` 中自动记为 `ACTION_BLOCKED` / `ACTION_UNAVAILABLE` / `ACTION_FAILED`）。调用方必须显式检查返回值。

2. **消息表 `{ message }`（旧式培育/考试动作）**：除 `produce_formation`、`produce_live_action`、`produce_shop_refresh` 外，`ExecuteProduce` 下的其余 18 个培育/考试动作返回 `{ message = "..." }`（其中 `produce_select_idol` 额外返回 `idolCardId`）。这类接口没有 `status` 字段，调用方必须结合后续的 `pilot.read.*` 状态变化（以及必要的 `message` 前缀检查）来判定推进是否生效。`PilotEngine` 会对 `produce_select_scenario` 和 `produce_select_idol` 检查 `message` 前缀以写入轨迹错误码，但仍把完整表返回给 Lua。

---

### 2. 投递边界（`ExecutionBoundary`）：`not_started` vs `dispatched`

当命令在传输层或 Unity 主线程发生超时、断开或未捕获异常时，桥接层与 Rust 引擎严格区分**执行边界**（定义见 `crates/pilot-protocol/src/wire.rs`、`crates/pilot-core/src/backend.rs`、`plugin/GakumasPilotBridge/BridgeServer.cs` 与 `MainThreadPump.cs`）：

- Unity 主线程每帧最多从队列消费 4 条请求；每条请求拥有原子状态 `0 = queued (not_started)` → `1 = running (dispatched)` → `2 = done`。
- Rust 客户端等待时长为 `timeout_ms + 1500 ms`（`pilot.act.*` 即 `13.5 s`），略大于桥接端超时（`12 s`），以便优先收到桥接端精确回报的边界。

| 错误场景 | `ExecutionBoundary` | Rust 错误码（`PilotError::code`） | 语义与处理要求 |
| --- | --- | --- | --- |
| 排队期间超时，主线程从未开始执行 | `not_started` | `GAME_TIMEOUT` | **保证没有任何 Unity 输入执行过**；可在重新检查状态后决定是否继续 |
| 主线程已出队开始执行，但超过 `timeoutMs` 未返回 | `dispatched` | `EXECUTION_UNKNOWN` | **副作用可能已经发生**；禁止盲目重试 |
| Rust 侧等待响应超时（桥接未在 `timeout_ms + 1500 ms` 内回包） | `dispatched` | `EXECUTION_UNKNOWN` | **副作用可能已经发生**；禁止盲目重试 |
| 主线程执行期间抛出未捕获异常（`EXEC_ERROR`） | `dispatched` | `BRIDGE_ERROR` | **副作用可能已经发生**；禁止盲目重试 |
| TCP 连接断开或写入失败 | — | `BRIDGE_DISCONNECTED` | 若在发出后断线，同样按结果不确定处理 |
| 被 `SafetyGuard` 拦截 | 未发送 | `SAFETY_BLOCKED` | 未触达游戏；修复前置条件或由外部调用者显式授权 |
| 任务已被取消 | 未发送 | `CANCELLED` | 必须向上传播取消，禁止吞掉异常 |

> [!WARNING]
> 只要发生 `EXECUTION_UNKNOWN`、`BRIDGE_ERROR`、`BRIDGE_DISCONNECTED` 或 `ActionResult.status == "failed"`，**严禁重放任何消费、购买、抽卡、领取、强化、弃考、开局等不可逆操作**去“探测”是否成功。正确做法是：只读重查业务状态（如钱包余额、`exchangedCount`、库存、楼层记录）；若无法明确核实结果，立即停止任务并提示人工核对。

---

### 3. `SafetyGuard` 分级与授权机制

所有经由 `PilotEngine::call` / `call_raw`（包括 `pilot.act.*`、`pilot.nav.*`、`pilot.call`、`gkpilot call` 和桌面端操作）的非只读调用，在发送至游戏桥之前都会强制经过 `crates/pilot-core/src/guard.rs` 中的 `SafetyGuard::check`。

#### 四条硬性拦截规则

1. **错误弹窗锁定（不可通过 `confirm_danger` 绕过）**：
   - 当最新 `GameSnapshot.errorSheetActive == true` 时，**拦截一切非恢复写操作**（`ErrorSheet is active; only error recovery actions are allowed`）。
   - 仅引擎内部 `pilot.recover()`（`try_recover_if_needed`）与 `handoff` 设置 `is_recovery_action = true`；Lua 脚本无法设置该标记。
2. **宝石与付费消费护栏**（`safety.block_jewel_spend`，默认 `true`；仅 `confirm_danger = true` 可放行）：
   - **方法级拦截**：
     - `shop_buy_item`：仅当 `freeOnly == true` **且**（未传 `price` 或 `price == 0`）时放行；其他组合一律拦截（单独传 `price = 0` 不足以排除独立宝石标价）。
     - `gasha_draw`、`ap_recover_jewel`：无条件拦截（未注册到 `pilot.act`，通过 `pilot.call` 调用同样拦截）。
   - **参数关键词扫描**（递归检查 `params` 中所有字符串值，忽略大小写）：
     - 拦截关键词：`ジュエル`、`有償`、`課金`、`jewel`、`paid`、`purchase_jewel`、`recover_ap_jewel`。
     - **纯导航方法豁免关键词扫描**（`is_navigation_only_method`）：`screen_goto`、`shop_enter`、`exchange_enter`、`pvp_enter`、`club_enter`、`capsule_enter`、`support_enter`、`produce_enter`（因此 `shop_enter({ target = "jewel" })` 允许导航，但真正购买会被拦截）。
3. **破坏性操作护栏**（`safety.block_destructive`，默认 `true`；需 `confirm_danger = true` 或定向授权）：
   - **方法级拦截**：`produce_retire`、`produce_discard`、`account_delete`（未注册到 `pilot.act`，经 `pilot.call` 仍拦截）。
   - **条件拦截**：`tower_action` 且 `op` 为 `"request_retire"` 或 `"confirm_retire"`（`is_tower_retire`）。
   - **参数关键词扫描**（递归检查 `params` 中所有字符串值，忽略大小写，**无导航豁免**）：
     - 拦截关键词：`リタイア`、`破棄`、`削除`、`retire`、`discard`、`delete_save`、`abandon`。
     - 注意：扫描的是 `params` 字符串值而非方法名本身，因此 `click_path({ path = ".../リタイアButton" })` 会被拦截，而 `produce_drink_max_discard` 的参数仅为整数索引数组，不触发关键词拦截。
4. **深层子页面防崩溃护栏（不可通过 `confirm_danger` 绕过）**：
   - 当 `state.screen == "support_detail"` 时，拦截 `screen_goto` 跳转到 `"home"`（忽略大小写），必须先通过返回按钮退出支援卡详情页（如 `lib.nav.leave_support_detail()`）。

#### 授权模型（`RunApproval`）与不可提权约束

`crates/pilot-lua/src/host.rs` 通过 `RunApproval { confirm_danger: bool, tower_retire: bool }` 向单次 Lua 执行授予权限：

| 入口 | 授权方式 | 作用范围 |
| --- | --- | --- |
| CLI `gkpilot run` / `eval` / `call` | `--confirm-danger`（`eval` 时与 `--snapshot` 互斥） | 将该次运行的 `confirm_danger` 设为 `true`，放行宝石消费与破坏性操作护栏 |
| 桌面端 Tauri `run_script` | `confirm_danger` / `confirm_tower_retire` | `confirm_tower_retire = true` 仅向 `pilot.act.tower_action` 的 `request_retire` / `confirm_retire` 授予局部放行，**不会**解锁 `shop_buy_item`、`produce_retire` 或 `pilot.call` |
| 桌面端 Tauri `eval_lua` / `call_bridge` | `confirm_danger` | 放行当次执行或单次桥接调用 |
| 全局配置 `SafetyConfig`（`config.toml`） | `block_jewel_spend` / `block_destructive` | 默认均为 `true`；生产环境应保持开启，只使用单次运行授权 |

- **脚本内绝对不可自行提权**：
  - `pilot.act.*` 直接使用宿主传入的 `approval`，不接受脚本覆盖 `confirm_danger`。
  - `pilot.call(method, params, opts)` 使用 `default_confirm && opts.confirm_danger.unwrap_or(default_confirm)`：脚本只能把 `true` 降级为 `false`，无法把 `false` 提升为 `true`；且 `pilot.call` 不继承 `approval.tower_retire`。
  - 脚本可通过只读布尔字段 `pilot.tower_retire_allowed`（等价于 `approval.confirm_danger || approval.tower_retire || !config.safety.block_destructive`）提前判断是否已获得偶像之路弃考授权。
- **严禁绕过拒绝**：当 `SafetyGuard` 或桥接守卫拒绝操作时，绝不能改用 `click_path` / `tap_at` 等通用输入尝试点击同类按钮。桥接端对高危交易弹窗本身也会阻断通用输入。

---

### 4. 通用防误触契约与核实规范

1. **协议 v2 握手强制校验**：客户端在建立 TCP 连接时会校验桥接 `hello.protocolVersion == 2`，旧版 DLL 会直接被拒绝连接，防止缺少目标校验的旧桥执行动作。
2. **`expectedLayer` 校验规则**：
   - 由于 `BridgeDispatch.Execute` 先进入 `ExecuteAction` / `ExecuteInput` 再回退至 `ExecuteProduce`，在 `ExecuteInput` 入口处执行的 `expectedLayer` 校验覆盖**全部 52 个 `pilot.act.*` 方法（含 `produce_formation`、`produce_live_action`、`exam_select_cards` 等）以及 `screen_goto`**：**只要参数表中包含 `expectedLayer` 键**，其值必须为非空且非纯空白字符串，否则直接返回 `blocked: "invalid expectedLayer"`。
   - **重要差异**：
     - 对 `click_path` / `tap_path` / `invoke_callback` / `produce_formation` / `produce_live_action`，无弹窗时顶层名为 **`"(none)"`**（因此传 `expectedLayer = "(none)"` 表示断言当前无弹窗覆盖）。
     - 对 `tower_action`，无弹窗时 `tower_state().layer` 为 **`""`**，此时必须**省略** `expectedLayer` 字段，切勿传入空字符串 `""`（否则触发 `invalid expectedLayer`）。
3. **`CommerceSheet` 隔离**：当顶层弹窗属于以下 9 类交易/消费弹窗之一时，`click_path`、`tap_path`、`invoke_callback`、`tap_at` 全部被硬阻断（`use guarded sheet_confirm or sheet_close for <layer>`）：
   - `ShopProductConfirmSheetPresenter`
   - `ExchangeItemSheetPresenter`
   - `ShopCommonConfirmSheetPresenter`
   - `ShopProductPassConfirmSheetPresenter`
   - `ExchangeConsumptionChangeSheetPresenter`
   - `ExchangeItemListUpdateSheetPresenter`
   - `ExchangeDailyDefaultMaxSettingConfirmSheetPresenter`
   - `HomeGashaItemConfirmSheetPresenter`
   - `ActionPointRecoveryItemConsumeSheetPresenter`
4. **前台模型逐帧重解析**：任何报价、目标对象或句柄都不会跨 RPC 缓存。每次请求都在 Unity 主线程当帧重新解析前台 Presenter、Model、按钮可见性、CanvasGroup 链（`alpha >= 0.99`、`interactable`、`blocksRaycasts`）以及 `CampusBlockingView` / `LoadingManager` 遮挡。
5. **消费类报价与双指标回执核实**：
   - 发起消费/兑换/回复/扭蛋前，Lua 必须从最新读取结果中计算精确数量与总价，并将身份、币种、单价、数量、库存/余额、保留值一并传入桥接；若桥接移动了游戏滑块/计数器，会在点击确认前同步回读控件值与绑定订单值。
   - 提交后**不得仅凭弹窗消失或奖励提示判断成功**，必须用 `lib.ui.wait_until` 重读同一对象与钱包确认双指标变化（例如兑换 2 份单价 4,500 的商品，须同时核实 `exchangedCount + 2` 与 `balance - 9000`）。

---

## 通用 UI、弹窗与加载遮罩

### `pilot.act.click_path(params)`

- **简介**：在 Unity 活跃 Canvas 中查找指定路径/名称的 UI 对象并执行点击。优先派发完整指针事件（`PointerDown` → `PointerUp` → `PointerClick`），若无指针处理器则回退调用 `CampusButton.onClickedCallback`（或长按手势回调）或 uGUI `Button.onClick`。
- **安全级别 / 授权**：普通（受 `ErrorSheet`、宝石/破坏性关键词扫描及 `CommerceSheet` 阻断限制）。
- **前置条件**：非加载中且目标对象处于活跃状态、未被更高层级的 `CampusBlockingView` / `LoadingManager` / 非交互 `CanvasGroup` 遮挡、且关联按钮未禁用。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `path` | `string` | 是 | `""` | UI 路径（含 `/` 时匹配完整路径或 `/path` 后缀）或对象名（不含 `/` 时先精确名匹配，再子串匹配） |
| `expectedLayer` | `string` | 否 | `""` | 期望顶层弹窗类型名（如 `"SimpleSheetPresenter"`），或 `"(none)"` 表示断言无弹窗。若传此键则不可为空白字符串 |

- **桥接端校验与特例**：
  - 若当前顶层弹窗属于 `CommerceSheet`，直接返回 `blocked`。
  - 当传入非空 `expectedLayer` 且当前存在顶层弹窗 `layer` 时（除 `ProduceDialogOverlay/...` 与 `ProduceCardDifferenceView(Clone)/...` 这两个独立根 Canvas 回执路径外），**仅在当前顶层弹窗子树内执行精确匹配**，防止穿透点到下层界面的同名按钮。
  - **H.I.F 选拔赛结纸特例**：当 `expectedLayer == "(none)"` 且 `path == "ScreenHeaderFooterCanvas/ContentArea/PaperArea/BottomRoot/Button/ProduceCompleteButton"` 时，走专用守卫 `CompleteQualification`，核验 `ProduceResultLastHifQualifyScreenPresenter`、剧本 `produce-007`、偶像 ID、晋级成功、无加载/无弹窗，并以 `EventSystem.RaycastAll` 命中测试后的真实接收者派发指针事件（不走回调）。
- **返回值**：`ActionResult`（成功派发返回 `status = "requested"`）。
- **推荐核实方式**：点击后使用 `lib.ui.wait_until` 等待预期的画面、层或业务数据变化；建议通过 `lib.ui.click(path, expectedLayer)` 包装调用。

### `pilot.act.tap_path(params)`

- **简介**：与 `click_path` 使用相同的目标查找与层守卫，但**仅派发指针事件**（`tapOnly = true`），若目标没有指针事件处理器不会回退到 `CampusButton` / `Button` 回调，直接返回 `unavailable`。
- **安全级别 / 授权**：普通（受 `ErrorSheet`、关键词扫描及 `CommerceSheet` 阻断限制）。
- **前置条件**：同 `click_path`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `path` | `string` | 是 | `""` | UI 路径或对象名 |
| `expectedLayer` | `string` | 否 | `""` | 期望顶层弹窗类型名或 `"(none)"`（若传此键不可为空白） |

- **桥接端校验与返回**：执行 `InputLayer`（拦截 `CommerceSheet` 与层不匹配）、遮挡与禁用检查；返回 `ActionResult`。

### `pilot.act.invoke_callback(params)`

- **简介**：与 `click_path` 共享目标解析与层守卫，但**跳过指针事件**（`callbackOnly = true`），直接查找目标子节点中的 `CampusButton` 或 uGUI `Button` 并调用其点击回调。适合在动画或射线接收区域不规则但按钮回调明确的场景下触发。
- **安全级别 / 授权**：普通（受 `ErrorSheet`、关键词扫描及 `CommerceSheet` 阻断限制）。
- **前置条件**：同 `click_path`，且目标自身或子节点存在可用的 `CampusButton` / `Button`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `path` | `string` | 是 | `""` | UI 路径或对象名 |
| `expectedLayer` | `string` | 否 | `""` | 期望顶层弹窗类型名或 `"(none)"`（若传此键不可为空白） |

- **桥接端校验与返回**：执行 `InputLayer`（拦截 `CommerceSheet` 与层不匹配）、遮挡检查、按钮启用状态检查；返回 `ActionResult`。

### `pilot.act.tap_at(params)`

- **简介**：在屏幕像素坐标 `(x, y)` 处执行 `EventSystem.RaycastAll` 射线命中，并向命中的首个顶层 UI 对象派发指针点击事件。
- **安全级别 / 授权**：普通（受 `ErrorSheet` 与 `CommerceSheet` 阻断限制）。
- **前置条件**：`EventSystem.current` 存在、无 `CommerceSheet` 弹窗且命中对象未被遮挡。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `x` | `number` | 是 | `-1` | Unity 屏幕空间 X 像素坐标（原点左下角，须 `>= 0`） |
| `y` | `number` | 是 | `-1` | Unity 屏幕空间 Y 像素坐标（原点左下角，须 `>= 0`） |

- **桥接端校验与返回**：`x < 0` 或 `y < 0` 返回 `unavailable`；调用 `InputLayer("")` 阻断 `CommerceSheet` 并检测遮挡；返回 `ActionResult`。
- **注意**：优先使用类型化接口或带 `expectedLayer` 的路径操作，仅在无控件路径可用的过场点击兜底时使用坐标点击。

### `pilot.act.sheet_confirm(params?)`

- **简介**：确认当前顶层弹窗（触发其 `ExecuteButton`）。对于涉及资源消耗、购买、扭蛋、体力回复、社团求助、商店刷新等高危弹窗，桥接端会在当帧执行严格的目标与报价校验。
- **安全级别 / 授权**：普通（受 `ErrorSheet` 与关键词扫描限制；所有受管交易/消费弹窗由桥接端按字段强制校验）。
- **前置条件**：顶层存在已就绪（`sheetReady == true`，即展开进度 `>= 0.999` 且无 `DialogFrontBlocking` 遮挡）的 `*SheetPresenter`（或社团募集选物浮层 `GuildRequestItemSelectOverlayPresenter`）。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `expectedLayer` | `string` | 条件必填 | `""` | 期望顶层弹窗类型名；**所有受管弹窗必须传入且与实际完全一致**（普通弹窗可选但强烈建议始终传入） |
| `itemId` | `string` | 条件必填 | `""` | 免费礼包（`ShopProductConfirmSheetPresenter`）、兑换所（`ExchangeItemSheetPresenter`）或社团募集（`GuildRequestItemSelectOverlayPresenter` / `GuildRequestItemConfirmSheetPresenter`）的目标道具 ID |
| `pickerId` | `integer` | 条件必填 | `0` | 社团募集确认时绑定 `club_state().pickerId`（Unity 实例 ID，非零） |
| `exchangeId` | `string` | 条件必填 | `""` | 兑换所确认时绑定目标兑换所 ID |
| `currencyId` | `string` | 条件必填 | `""` | 兑换所确认时绑定货币道具 ID |
| `price` | `integer` | 条件必填 | `0` | 兑换所确认时绑定单价（`> 0`） |
| `quantity` | `integer` | 条件必填 | `0` | 兑换所确认时绑定本次购买份数（`> 0`，桥接会设置计数器并回读核验） |
| `reserve` | `integer` | 条件必填 | — | 兑换所确认时绑定最低余额保留线（须为非负整数） |
| `kind` | `string` | 条件必填 | `""` | 硬币扭蛋确认（`HomeGashaItemConfirmSheetPresenter`）时绑定机器类型（`"friend"` / `"sense"` / `"logic"` / `"anomaly"`） |
| `drawCount` | `integer` | 条件必填 | `0` | 硬币扭蛋确认时绑定抽取次数（`>= 1`，多抽模式下桥接会设置滑块并回读核验） |
| `drawCost` | `integer` | 条件必填 | `0` | 硬币扭蛋确认时绑定单次硬币消耗（`>= 1`） |
| `expectedPrice` | `integer` | 条件必填 | `-1` | 培育中场刷新确认（可选校验）或培育体力回复确认（**必填**，非负单价） |
| `expectedPP` | `integer` | 条件必填 | `-1` | 培育中场刷新确认（可选校验）或培育体力回复确认（**必填**，当前 P 点余额） |
| `count` | `integer` | 条件必填 | — | 培育体力回复确认（`ProduceStaminaRecoverSheetPresenter`）**必填**，显式整数回复次数（`1..maxCount`） |
| `expectedTotalCost` | `integer` | 否 | — | 培育体力回复确认时可选校验总 P 点消耗（必须等于 `GetConsumeProducePoint(count)`） |

- **桥接端校验规则（按顶层弹窗分流）**：
  1. `ActionPointRecoveryItemConsumeSheetPresenter`：**始终拒绝**（`blocked: "use ap_recover_item with a fresh item quote"`）。
  2. 偶像之路考试中的 `SimpleSheetPresenter`：**始终拒绝**（`blocked: "tower exam requires a target-bound confirmation"`，须使用 `tower_action`）。
  3. `GuildRequestItemSelectOverlayPresenter` / `GuildRequestItemConfirmSheetPresenter`：强制核对 `expectedLayer`、非零 `pickerId`、`itemId`、社团仍处于 `CanRequest` 且选中道具名称一致。
  4. `HomeGashaItemConfirmSheetPresenter`：强制核对 `expectedLayer`、`kind`、`drawCount`、`drawCost`、确为标准硬币机且消耗为道具、余额足够；多抽模式下调整滑块并回读 `slider.Model.Count` 与 `model.CurrentDrawCount`。
  5. `ExchangeItemSheetPresenter`：复用 `ShopBridge.ExchangeBuy` 校验全部 6 项 `ExchangeQuote` 字段、服务端当前商品条目与 `model.Item.Pointer`，同步调整计数器并双回读可见计数器与 `model.CurrentExchangeCount`。
  6. `ScheduleIntervalRerollConfirmSheetPresenter`：核对 `expectedLayer`、可选的 `expectedPrice` / `expectedPP`，且 `ProducePoint >= RerollPrice`。
  7. `ProduceStaminaRecoverSheetPresenter`：强制核对 `expectedLayer`、`count`、`expectedPrice`、`expectedPP`、可选 `expectedTotalCost`，拒绝信任游戏预设滑块，设置后重验前台实例、模型计数与滑块计数均等于 `count`。
  8. `ShopProductConfirmSheetPresenter`：强制核对 `expectedLayer` 与 `itemId`，且该商品必须是免费礼包（`IsFree`、未售罄、未缺货、与前台列表匹配）。
  9. 其他未专门适配的 `CommerceSheet`：**一律拒绝**（`blocked: "unsupported purchase confirmation: <actual>"`）。
- **返回值**：`ActionResult`。
- **示例（硬币扭蛋确认）**：
  ```lua
  local res = pilot.act.sheet_confirm({
    expectedLayer = "HomeGashaItemConfirmSheetPresenter",
    kind = "friend",
    drawCount = 5,
    drawCost = 100,
  })
  assert(res.status == "requested", res.message)
  ```

### `pilot.act.sheet_close(params?)`

- **简介**：取消或关闭当前顶层弹窗。**只点击 `CancelButton`，绝不回退到 `ExecuteButton`**，避免在单按钮确认框上误触发购买或提交。
- **安全级别 / 授权**：普通。
- **前置条件**：顶层存在已就绪的 `*SheetPresenter` 且存在可用的 `CancelButton`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `expectedLayer` | `string` | 否 | `""` | 期望关闭的顶层弹窗类型名（若传此键不可为空白；与实际不符则返回 `blocked`） |

- **桥接端校验与返回**：校验 `expectedLayer`、`*SheetPresenter` 后缀与 `IsSheetReady`；若无 `CancelButton` 返回 `unavailable: "NO_ACTIVE_SHEET"`；返回 `ActionResult`。

### `pilot.act.loading_hide()`

- **简介**：强制立即隐藏正在显示的全局 `LoadingManager` 加载遮罩，用于排查或从异常卡死的加载覆盖层恢复。
- **安全级别 / 授权**：普通。
- **前置条件**：无（正常加载过程中请使用 `pilot.wait.loading_done()` 等待，不要随意调用此方法）。
- **参数**：无参数。
- **桥接端校验与返回**：若 `LoadingManager.IsActive == true`，调用 `HideImmediate()` 并返回 `ActionResult { status = "requested", message = "hid loading overlay" }`；若本就未激活，返回 `status = "completed"`。

---

## 日常事务、AP 回复、社团、扭蛋与支援卡

### `pilot.act.ap_recover_item(params)`

- **简介**：在主页 AP 道具消耗确认弹窗中，按最新读取的道具报价使用指定数量的 AP 回复道具（禁止使用宝石回复）。
- **安全级别 / 授权**：普通（桥接端校验目标 `ItemType.ActionPointRecovery` 与数量上限，不接触宝石）。
- **前置条件**：前台画面为 `HomeTopScreenPresenter`、无进行中的培育（`IsInProgress == false`）、非加载中、顶层弹窗为已就绪的 `ActionPointRecoveryItemConsumeSheetPresenter`。建议优先复用 [内置库 `lib.ap`](./stdlib.md)。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `expectedLayer` | `string` | 是 | `""` | 必须为 `"ActionPointRecoveryItemConsumeSheetPresenter"` |
| `sheetId` | `integer` | 是 | `0` | 来自 `pilot.read.ap_recovery_state().sheetId` 的弹窗实例 ID |
| `itemId` | `string` | 是 | `""` | 目标 AP 回复道具 ID |
| `recovery` | `integer` | 是 | `-1` | 单件道具回复 AP 值（须 `> 0` 且等于 Master `EffectValue`） |
| `stock` | `integer` | 是 | `-1` | 消耗前背包该道具库存（须等于当前 `UserItemList.GetItemQuantity(itemId)`） |
| `ap` | `integer` | 是 | `-1` | 消耗前当前 AP（须等于 `UserActionPoint.CurrentQuantity`） |
| `quantity` | `integer` | 是 | `-1` | 使用数量（须 `>= 1`、不超过库存与滑块范围，且 `ap + quantity * recovery <= ActionPointMaxValue`） |

- **桥接端校验与返回**：设置 `CountSlider` 后再次核对 `slider.Model.Count.Value`、`sheet.Model.UseCount`、`ItemId`、`ExpiryTime`、弹窗实例、AP 与库存均未变化，然后点击 `ExecuteButton`。返回 `ActionResult`。
- **推荐核实方式**：调用后使用 `lib.ui.wait_until` 重读 `pilot.read.ap_recovery_state({ itemId = q.itemId })`，**同时核实** `after.stock == q.stock - count` 且 `after.ap == q.ap + count * q.recovery`；若超时未确认，禁止重试。

### `pilot.act.daily_collect_money()`

- **简介**：在游戏主页调用 `HomeTopScreenPresenter.ReceiveMoneyAsync` 领取累计的活动费（金币）。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为 `HomeTopScreenPresenter`，非加载中且无任何活动弹窗（`layersActive == false`）。
- **参数**：无参数。
- **桥接端校验与返回**：不在主页返回 `unavailable: "not found: MoneyButton"`；加载中或有弹窗覆盖返回 `blocked`；返回 `ActionResult`。
- **推荐核实方式**：重读 `pilot.read.daily_state()` 核实 `moneyReceivable == false`（或 `moneyUnreceived` 下降），并清理可能弹出的收获提示弹窗。

### `pilot.act.work_select(params?)`

- **简介**：在工作主页（`WorkTopScreenPresenter`）点击选择指定工作项（已完成工作触发领取结算，可派遣工作进入 `WorkSelect` 页面）。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为 `WorkTopScreenPresenter`（可先 `pilot.nav.goto_screen("work")`）。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `work` | `string` | 否 | `""` | 工作类型名（如 `"MiniLive"`、`"LiveStreaming"`）。包含 `"stream"`（忽略大小写）选择 `LiveStreaming`，其余（含省略）选择 `MiniLive` |

- **桥接端校验与返回**：不在 `WorkTop` 返回 `unavailable: "WORK_SHEET_NOT_OPEN"`；返回 `ActionResult`。
- **推荐核实方式**：领取场景等待 `daily_state().works` 中对应条目变为 `"Acceptable"`；派遣场景等待 `screenState == "WorkSelect"`。

### `pilot.act.work_start(params?)`

- **简介**：在工作派遣配置页（`WorkSelectScreenPresenter`）选定偶像与工作时长，并调用 `WorkStartRequestAsync` 发起外出工作（可能随后弹出 `WorkStartConfirmSheetPresenter` 确认弹窗）。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为 `WorkSelectScreenPresenter` 且目标工作可派遣。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `durationIndex` | `integer` | 否 | `-1` | 时长档位索引：`0`（4 小时）、`1`（8 小时）、`2`（12 小时）；负值/省略则沿用游戏当前选中时长；`> 2` 返回 `blocked` |
| `characterId` | `string` | 否 | `""` | 优先派遣的角色 ID 或名称子串（忽略大小写，`"auto"` 等同于 `""`）。未指定或目标正在工作时，优先选空闲的绝好调（`IsFine`）角色 |

- **桥接端校验与返回**：校验选中后 `model.CurrentCharacterId`、`model.SelectTime.DurationMinutes > 0` 与设置值一致，不符则返回 `blocked`；无空闲角色返回 `unavailable: "NO_AVAILABLE_CHARACTER"`；返回 `ActionResult`。
- **推荐核实方式**：如弹出 `WorkStartConfirmSheetPresenter` 则调用 `sheet_confirm({ expectedLayer = "WorkStartConfirmSheetPresenter" })`，并重读 `daily_state().works` 确认该工作状态变为 `"Working"`。

### `pilot.act.gift_receive(params?)`

- **简介**：在礼物箱页面（`PresentTopScreenPresenter`）一键领取全部礼物或领取单条指定礼物。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为 `PresentTopScreenPresenter`（`pilot.nav.goto_screen("present")`）。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `giftId` | `string` | 否 | `""` | 留空或省略时调用 `ReceiveAllGiftAsync` 一键领取；非空时精确匹配 `UserGiftId` 并调用 `ReceiveSingleGiftAsync` |

- **桥接端校验与返回**：不在礼物箱返回 `unavailable: "PRESENT_NOT_OPEN"`；指定 `giftId` 未找到返回 `unavailable: "GIFT_NOT_FOUND"`；返回 `ActionResult`。
- **推荐核实方式**：清理收获弹窗并重读 `pilot.read.gift_list()` 核实待领数量下降或目标 `giftId` 消失。

### `pilot.act.mission_receive(params?)`

- **简介**：在任务页面（`MissionTopScreenPresenter`）点击当前标签页的一键领取按钮（`ReceiveAllButton`）。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为 `MissionTopScreenPresenter` 且已切换至目标分类标签页。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `category` | `string` | 否 | `""` | 期望当前激活的任务分类标签名（如 `"Daily"`、`"Weekly"` 等，忽略大小写）。非空时若与当前激活标签不符则返回 `blocked`；留空则不校验标签 |

- **桥接端校验与返回**：不在任务页或无有效标签返回 `unavailable: "MISSION_RECEIVE_NOT_FOUND"`；标签不匹配返回 `blocked: "mission tab changed: <active>"`；按钮禁用或被遮挡返回 `blocked`；返回 `ActionResult`。
- **推荐核实方式**：清理奖励弹窗后重读 `pilot.read.mission_list({ category = ... })` 核实 `receivable` 条目归零。

### `pilot.act.club_enter()`

- **简介**：导航至社团主页（内部调用 `GameActions.ScreenGoto("guild")` → `GuildTop`）。
- **安全级别 / 授权**：导航（豁免宝石关键词扫描）。
- **前置条件**：非加载中。
- **参数**：无参数。
- **返回值**：`ActionResult`（已在 `GuildTop` 返回 `completed`，发起跳转返回 `requested`）。

### `pilot.act.club_receive()`

- **简介**：在社团主页调用 `GuildTopScreenPresenter.ReceiveDonationAndOpenSheetAsync` 领取已完成募集的道具。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为 `GuildTopScreenPresenter` 且 `club_state().requestReceivable == true`。
- **参数**：无参数。
- **桥接端校验与返回**：不在社团主页返回 `unavailable: "GUILD_NOT_OPEN"`；返回 `ActionResult`。
- **推荐核实方式**：关闭回执弹窗后重读 `pilot.read.club_state()` 核实 `requestReceivable == false`。

### `pilot.act.club_request()`

- **简介**：在社团主页发起新的道具募集流程，打开募集物品选择浮层（`GuildRequestItemSelectOverlayPresenter`）。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为无弹窗覆盖的 `GuildTopScreenPresenter`、非加载中、`requestState == "CanRequest"` 且无未领回执。
- **参数**：无参数。
- **桥接端校验与返回**：若不再处于 `CanRequest` 或仍有未领回执返回 `blocked`；返回 `ActionResult`。
- **推荐核实方式**：等待 `topLayer == "GuildRequestItemSelectOverlayPresenter"` 且 `club_state().pickerReady == true`，之后使用 `club_select_item` 与两次 `sheet_confirm`（先确认选物浮层，再确认 `GuildRequestItemConfirmSheetPresenter`）完成发布。

### `pilot.act.club_select_item(params?)`

- **简介**：在社团募集物品选择浮层（`GuildRequestItemSelectOverlayPresenter`）中按索引、道具 ID 或名称选中目标募集道具。
- **安全级别 / 授权**：普通。
- **前置条件**：顶层为活跃的 `GuildRequestItemSelectOverlayPresenter`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `itemId` | `string` | 否 | `""` | 精确匹配道具 ID（忽略大小写） |
| `name` | `string` | 否 | `""` | 匹配道具名称或 ID 子串（忽略大小写） |
| `index` | `integer` | 否 | `-1` | 0-based 列表下标；若 `>= 0` 则优先按索引直接命中 |
| `pickerId` | `integer` | 否 | `0` | 来自 `club_state().pickerId` 的选物浮层实例 ID；非零时强制校验实例一致且 `ClubPickerReady == true` |

- **桥接端校验与返回**：单条目匹配顺序为 `index >= 0` → 精确 `itemId` → `name`（精确或子串匹配名称/ID）；未命中返回 `unavailable: "CLUB_ITEM_NOT_FOUND(...)"`；返回 `ActionResult`。
- **推荐核实方式**：重读 `pilot.read.club_state()` 确认 `selectedItemId` 已变为目标 ID，再分步调用 `sheet_confirm` 提交。

### `pilot.act.club_donate()`

- **简介**：在社团主页向当前选中的成员求助发起一次捐赠（`DonateAsync`）。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为 `GuildTopScreenPresenter` 且存在可捐赠请求（`club_state().remainingDonations > 0`）。
- **参数**：无参数。
- **桥接端校验与返回**：无当前可捐赠目标返回 `unavailable: "NO_DONATABLE"`；返回 `ActionResult`。
- **推荐核实方式**：如弹出 `GuildDonationItemSheetPresenter` 则调用 `sheet_confirm({ expectedLayer = "GuildDonationItemSheetPresenter" })`，重读 `pilot.read.club_state()` 核实 `remainingDonations` 减少 1。

### `pilot.act.capsule_enter()`

- **简介**：导航至硬币扭蛋机页面（内部调用 `ScreenGoto("coin_gasha")` → `CoinGashaTop`）。
- **安全级别 / 授权**：导航（豁免宝石关键词扫描）。
- **前置条件**：非加载中。
- **参数**：无参数。
- **返回值**：`ActionResult`。

### `pilot.act.capsule_draw(params?)`

- **简介**：在硬币扭蛋机页点击指定标准日常扭蛋机的抽取按钮，打开抽取确认弹窗（`HomeGashaItemConfirmSheetPresenter`）。真正消耗硬币与指定抽取数量发生在随后的 `sheet_confirm` 中。
- **安全级别 / 授权**：普通（仅识别 4 台标准日常硬币机，不匹配活动箱或宝石抽卡）。
- **前置条件**：前台为无弹窗覆盖、非加载中的 `CoinGashaTopScreenPresenter`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `kind` | `string` | 否 | `"friend"` | 扭蛋机标识（忽略大小写），仅接受标准日常机：`"friend"`（友情）、`"sense"`（感性）、`"logic"`（逻辑）、`"anomaly"`（异常） |

- **桥接端校验与返回**：依次校验非遮挡、未锁定（`CAPSULE_LOCKED`）、余额足 1 抽（`CAPSULE_INSUFFICIENT_COINS`）、可抽次数 `>= 1`（`CAPSULE_NOT_DRAWABLE`）；未找到机器返回 `unavailable: "CAPSULE_NOT_FOUND"`；返回 `ActionResult`。
- **推荐核实方式**：随后调用 `sheet_confirm({ expectedLayer = "HomeGashaItemConfirmSheetPresenter", kind = ..., drawCount = ..., drawCost = ... })`，并在返回 `coin_gasha` 后重读 `pilot.read.capsule_state()` 核实 `coinBalance == before - drawCount * drawCost`。

### `pilot.act.support_enter()`

- **简介**：导航至支援卡列表页（内部调用 `ScreenGoto("support")` → `CardSupportCardList`）。
- **安全级别 / 授权**：导航（豁免宝石关键词扫描）。
- **前置条件**：非加载中。
- **参数**：无参数。
- **返回值**：`ActionResult`。

### `pilot.act.support_upgrade(params)`

- **简介**：三阶段受守卫支援卡 +1 级强化操作：在列表页打开指定卡片详情 → 在详情页展开强化面板 → 在强化面板确认执行恰好 +1 级且不消耗通用突破素材的强化。
- **安全级别 / 授权**：普通（桥接端强制核对等级 +1 且 `IsUseCommonResource == false`）。
- **前置条件**：非加载中且无活动弹窗；目标卡片未满级且当前等级等于 `level`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `cardId` | `string` | 是 | `""` | 目标支援卡 ID（来自 `pilot.read.support_list().cards[].id`） |
| `level` | `integer` | 是 | `0` | 期望当前等级（须 `>= 1`，且必须与账号实时 `card.Level` 一致并 `< card.LevelLimit`） |
| `execute` | `boolean` | 否 | `false` | `false`：在列表页打开详情，或在详情页展开强化面板；`true`：在详情页强化面板点击执行强化 |

- **桥接端校验与返回**：
  - `execute = false` 且在 `CardSupportCardListScreenPresenter`：打开该卡详情（`requested`）。
  - `execute = false` 且在 `CardSupportCardDetailScreenPresenter`：核对当前展示卡片与等级、非预览、已解锁强化；若强化面板已展开返回 `completed`，否则点击 `EnhanceButton`（`requested`）。
  - `execute = true`：要求 `EnhanceReady` 为真，并核对 `BeforeStep == level`、`AfterStep == level + 1`、`!IsUseCommonResource`、`IsExecutable()`，否则返回 `blocked`。
  - 返回 `ActionResult`。
- **推荐核实方式**：执行 `execute = true` 后重读 `pilot.read.support_list()` 核实目标卡 `level == before + 1`；退出详情页时请用 `lib.nav.leave_support_detail()` 而非直接 `go_home()`（`SafetyGuard` 会拦截 `support_detail` 直跳 `home`）。

---

## 商店与兑换所

### `pilot.act.shop_enter(params?)`

- **简介**：导航至商店入口或指定子页。
- **安全级别 / 授权**：导航（豁免 `JEWEL_KEYWORDS` 扫描）。
- **前置条件**：非加载中。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `target` | `string` | 否 | `"top"` | 商店子页（忽略大小写）：`"jewel"` → `ShopJewel`；`"list"` 或 `"pack"` → `ShopList`（礼包页）；其他值 → `ShopTop` |

- **返回值**：`ActionResult`。

### `pilot.act.shop_buy_item(params)`

- **简介**：在礼包商店（`ShopList`）或宝石商店（`ShopJewel`）发起**免费礼包**购买请求（打开确认弹窗或直接完成）。
- **安全级别 / 授权**：**宝石消费护栏**。
  - `SafetyGuard` 仅在 `freeOnly == true` **且**（未提供 `price` 或 `price == 0`）时免确认放行；否则在 `block_jewel_spend = true` 下必须提供 `confirm_danger = true`。
  - **桥接端双重兜底**：即使调用方传入 `confirm_danger = true` 绕过了 Rust 护栏，C# `ShopBridge.ShopBuyItem` 仍硬性检查 `if (!freeOnly) return Blocked("only free shop packs are supported")` 与 `IsFree(item)`，当前版本**仅支持领取免费礼包**。
- **前置条件**：前台为无弹窗覆盖、非加载、无 `ErrorSheet` 的 `ShopListScreenPresenter` 或 `ShopJewelScreenPresenter`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `itemId` | `string` | 推荐必填 | `""` | 商品精确 ID（来自 `pilot.read.shop_list().items[].id`）；强烈建议始终传精确 ID |
| `name` | `string` | 否 | `""` | 仅当 `itemId` 为空时作为商品名子串匹配（命中多个商品将返回 `blocked: "ambiguous shop item"`） |
| `freeOnly` | `boolean` | 是 | `true`（C#） | **必须显式传 `true`**（省略时 Rust `SafetyGuard` 会拦截，尽管 C# 默认为 `true`） |
| `price` | `integer` | 否（建议传 `0`） | — | 仅由 Rust `SafetyGuard` 校验：若传入则必须为 `0`；C# 端不读取该字段 |

- **桥接端校验与返回**：重新扫描前台商品网格，核验商品唯一、`IsFree`（`IsFree && Price==0 && TotalJewelQuantity==0 && PaidOnlyJewelQuantity==0 && ConsumptionResourceQuantity==0`）、已解锁、未售罄、非 pending 后调用 `ShopProductPurchaseAsync`；返回 `ActionResult`。
- **推荐核实方式**：若弹出 `ShopProductConfirmSheetPresenter`，调用 `sheet_confirm({ expectedLayer = "ShopProductConfirmSheetPresenter", itemId = item.id })`，然后重读 `pilot.read.shop_list()` 确认 `soldOut == true` 或 `purchasedCount == before + 1`。

### `pilot.act.exchange_enter(params)`

- **简介**：导航至每日兑换所或活动兑换所，并在已在兑换所界面时切换到指定 `exchangeId` 标签页。
- **安全级别 / 授权**：导航（豁免 `JEWEL_KEYWORDS` 扫描）。
- **前置条件**：非加载中、无活动弹窗、无 `ErrorSheet`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `type` | `"daily" \| "event"` | 是 | `""` | 兑换所类型；传入其他值返回 `blocked` |
| `exchangeId` | `string` | `type="event"` 时必填 | `""` | 目标兑换所 ID。若传入此键则不可为空白字符串（`BridgeDispatch` 直接拦截 `"invalid exchangeId"`）；`type="daily"` 时可省略以停留当前每日页 |

- **桥接端校验与返回**：
  - 若当前不在对应兑换所页面，会触发页面跳转并将底层的 `requested` 包装为 **`status = "pending"`** 返回——调用方须等待页面进入 `ExchangeDailyList` 或 `ExchangeItemSelect` 后再调用一次 `exchange_enter` 完成选页。
  - 若目标兑换所已锁定或维护中返回 `blocked`；已在目标页返回 `completed`；触发切页返回 `requested`。
  - 返回 `ActionResult`。

### `pilot.act.exchange_buy(params)`

- **简介**：在已打开的每日或活动兑换所中，按完整报价（`ExchangeQuote`）点击目标商品打开确认弹窗（`ExchangeItemSheetPresenter`）。实际扣款由随后的 `sheet_confirm` 执行。
- **安全级别 / 授权**：普通（桥接端强制校验全部报价字段、服务端当前 offer 及货币类型，仅允许背包道具货币，不接触宝石）。
- **前置条件**：前台为无弹窗覆盖的 `ExchangeDailyListScreenPresenter` 或 `ExchangeItemListScreenPresenter`，且已通过 `pilot.read.exchange_items()` 获取最新报价。日常/活动开发优先复用 [`lib.exchange`](./stdlib.md)。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `exchangeId` | `string` | 是 | `""` | 当前兑换所 ID（须与前台一致） |
| `itemId` | `string` | 是 | `""` | 商品精确 ID（须唯一匹配） |
| `currencyId` | `string` | 是 | `""` | 货币道具 ID（每日兑换所须为 `ItemType.Money`，活动兑换所须为对应的 `ExchangeMaterial`/`Coin`/`Medal`） |
| `price` | `integer` | 是 | `0` | 当前单价（须 `> 0` 且等于当前档位单价） |
| `quantity` | `integer` | 是 | `0` | 本次提交份数（须 `>= 1` 且 `<= quote.maxQuantity`；仅限购每日商品允许批量 `> 1`，活动与不限购商品 `maxQuantity <= 1`） |
| `reserve` | `integer` | 是 | — | 保留余额底线（须为非负整数；校验 `balance - price * quantity >= reserve`） |

- **桥接端校验与返回**：重解析前台兑换页，核对 `TryQuote` 与服务端 `active.Info.Items` 中商品名称、资源类型/ID/数量、已兑换次数、限额与当前单价完全一致后触发 `onItemClickedCallback`。返回 `ActionResult`。
- **推荐核实方式**：确认弹窗就绪后，将**完全相同的 6 个报价字段**加上 `expectedLayer = "ExchangeItemSheetPresenter"` 传给 `sheet_confirm`，随后重读 `pilot.read.exchange_items()`，**同时验证** `after.exchangedCount == before.exchangedCount + quantity` 与 `after.balance == before.balance - price * quantity`。

---

## 竞技场（PvP）

### `pilot.act.pvp_enter()`

- **简介**：导航至竞技场对手列表页（内部调用 `ScreenGoto("pvp")` → `PvpRateTop`）。
- **安全级别 / 授权**：导航（豁免宝石关键词扫描）。
- **前置条件**：非加载中。
- **参数**：无参数。
- **返回值**：`ActionResult`。

### `pilot.act.pvp_auto_set()`

- **简介**：竞技场编队辅助：若当前不在编队编辑页（`PvpRateUnitEditScreenPresenter`），则导航至 `PvpRateUnitEdit`；若已在编队页，则触发 `InvokeButtonCallback("AutoButton")`。
- **安全级别 / 授权**：普通。
- **前置条件**：非加载中。
- **参数**：无参数。
- **返回值**：`ActionResult`。

### `pilot.act.pvp_challenge(params?)`

- **简介**：在竞技场对手列表页（`PvpRateTopScreenPresenter`）点击指定对手进入战前确认页（`PvpRateBattleConfirmScreenPresenter`）。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为无弹窗覆盖、非加载中的 `PvpRateTopScreenPresenter`，且赛季处于 `InTerm`、阶段为 `MatchedRivals`、剩余挑战次数 `> 0`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `rival` | `"high" \| "middle" \| "low"` | 传 `lineupGuard` 时必填 | 未传 `lineupGuard` 且未传 `rival` 时默认 `"low"` | 对手槽位；传入非法值返回 `blocked: "invalid rival"` |
| `lineupGuard` | `string` | 否（推荐必传） | `nil` | 来自 `pilot.read.pvp_state({ includeLineups = true }).rivals[].lineupGuard` 的 64 位 SHA-256 十六进制摘要。若传入此键，长度必须恰好为 64 且 `rival` 不可省略 |

- **桥接端校验与返回**：重新计算当前我方与目标对手的完整阵容摘要并校验赛季、剩余次数、双方阵容未发生变化（`PvpBridge.MatchesLineup`），通过后点击对应 `RivalInfoViews[index].Button`；返回 `ActionResult`。
- **推荐核实方式**：等待进入 `PvpRateBattleConfirm` 后再调用 `pvp_start`。

### `pilot.act.pvp_start(params)`

- **简介**：在竞技场战前确认页（`PvpRateBattleConfirmScreenPresenter`）核对双方阵容摘要后点击开战按钮（`BattleStartButton`），消耗 1 次挑战次数。
- **安全级别 / 授权**：普通（强制阵容摘要校验）。
- **前置条件**：前台为无弹窗覆盖、非加载中的 `PvpRateBattleConfirmScreenPresenter`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `rival` | `"high" \| "middle" \| "low"` | 是 | `""` | 与前一步相同的目标对手槽位 |
| `lineupGuard` | `string` | 是 | `""` | 与前一步相同的 64 位十六进制 `lineupGuard`（不可省略，长度必须为 64） |

- **桥接端校验与返回**：校验未在启动中（`!_isBattleStarting`）、未阻塞（`!model.IsBlocked`）、`model.RivalType` 与 `rival` 一致，且 `PvpBridge.MatchesLineup(model.OwnUnit, opponent, lineupGuard)` 为真，否则返回 `blocked`。返回 `ActionResult`。
- **推荐核实方式**：等待对局结束并核实赛果与 `remainingChallenges` 减少 1；若超时未确认，禁止重复提交。

---

## 偶像之路（爬塔）

### `pilot.act.tower_action(params)`

- **简介**：偶像之路（`TowerBridge`）统一状态机操作接口，覆盖选角色、进楼层、自动组卡、确认替换、关闭组卡回执、开考、出牌、选卡/跳过选卡、结束回合、确认结算、关闭排名更新以及首回合弃考的全部交互。
- **安全级别 / 授权**：
  - **普通**：除弃考外的 14 种 `op`。
  - **破坏性操作（需授权）**：`op == "request_retire"` 与 `op == "confirm_retire"` 均被 `SafetyGuard` 标记为 `is_tower_retire`，在 `safety.block_destructive = true` 时需要宿主传入 `confirm_danger = true`（CLI `--confirm-danger`）或桌面端定向授权 `confirm_tower_retire = true`（脚本可读 `pilot.tower_retire_allowed` 预检）。
- **前置条件**：已登录、非加载中，且刚通过 `pilot.read.tower_state({ characterId = ... })` 读取到 `ready == true` 的有效快照 `s`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `op` | `string` | 是 | `""` | 操作名（共 16 种，见下表） |
| `phase` | `string` | 是 | `""` | 必须等于当前 `s.phase` |
| `accountDay` | `string` | 是 | `""` | 必须等于当前 `s.accountDay`（绑定账号与当前游戏重置日） |
| `characterId` | `string` | 是 | `""` | 目标角色 ID（必须非空且等于 `s.characterId`；动作不可像只读那样留空探测） |
| `towerId` | `string` | 是 | `""` | 目标塔 ID（必须非空且等于 `s.towerId`） |
| `floor` | `integer` | 是 | `-1` | 当前楼层号（`top`/`stage` 阶段为 `0`，须与 `s.floor` 一致） |
| `guard` | `string` | 是 | `""` | 必须等于当前 `s.guard`（绑定当帧局面/卡组/弹窗状态） |
| `expectedLayer` | `string` | 有弹窗时必填 | `""` | **当 `s.layer ~= ""` 时必须传 `s.layer`；当 `s.layer == ""` 时必须省略此键**（不可传 `""`，否则被 `BridgeDispatch` 拦截） |
| `number` | `integer` | `op="open"` 时必填 | `0` | 要打开的楼层号 |
| `expectedClearRank` | `integer` | 条件必填 | `0` | 开层前/组卡/开考时的历史最佳星数（`0..2`）；在 `stage(open)`、`battle`、`auto_prompt`、`formation` 阶段强制核验 |
| `index` | `integer` | `op="play"` 时必填 | `-1` | 0-based 手牌索引 |
| `cardGuid` | `string` | `op="play"` 时必填 | `""` | 对应手牌的精确 `guid`（防手牌顺序变化） |
| `selectorId` | `integer` | `op="select"` / `"skip_select"` 时必填 | `0` | 当前选卡浮层实例 ID |
| `indices` | `integer[]` | `op="select"` 时必填 | `[]` | 0-based 选中卡牌索引数组；**`op="skip_select"` 时禁止传入此键** |
| `opening` | `string` | `op="request_retire"` / `"confirm_retire"` 时必填 | `""` | 绑定首回合未出牌开局状态的 `s.opening` 摘要 |
| `rankingId` | `integer` | `op="close_ranking"` 时必填 | `0` | 绑定 `ProducerRankingProduceUpdatedScoreOverlayPresenter` 实例 ID（`s.rankingId`） |

**全部 16 种 `op` 与对应阶段：**

| `op` | 允许的 `phase` | 额外必填参数 | 行为说明 |
| --- | --- | --- | --- |
| `"choose"` | `top` | — | 选人页进入目标角色楼层列表 |
| `"open"` | `stage` | `number`, `expectedClearRank` | 打开指定可挑战楼层（且当前无进行中考试） |
| `"auto"` | `battle` | `expectedClearRank` | 点击自动组卡按钮 |
| `"confirm_auto"` | `auto_prompt` | `expectedLayer="SimpleSheetPresenter"`, `expectedClearRank` | 确认「おまかせ編成」替换编队弹窗（核对日语标题与正文） |
| `"close_formation"` | `formation` | `expectedLayer="TowerAutoConfirmSheetPresenter"`, `expectedClearRank` | 关闭自动组卡结果回执弹窗（点 `CancelButton`） |
| `"start"` | `battle` | `expectedClearRank` | 核对完整主副记忆组卡与历史星数后开考 |
| `"play"` | `exam` | `index`, `cardGuid` | 按精确手牌索引与 GUID 出牌 |
| `"end"` | `exam` | — | 点击回合结束按钮 |
| `"select"` | `exam`（选卡浮层） | `selectorId`, `indices` | 严格模式确认选卡（张数须在 `min..max` 内） |
| `"skip_select"` | `exam`（`min==0` 浮层） | `selectorId`（**不得传 `indices`**） | 跳过可选空选（必要时点 `CancelButton`，绝不回退 `ExecuteButton`） |
| `"confirm_end"` | `turn_confirm` | `expectedLayer="ExamTurnEndConfirmSheetPresenter"` | 确认提前结束回合弹窗 |
| `"request_retire"` | `exam`（首回合未动） | `opening` | 打开弃考确认弹窗（需破坏性/弃考授权） |
| `"confirm_retire"` | `retire_confirm` | `expectedLayer="SimpleSheetPresenter"`, `opening` | 确认弃考弹窗（核对 i18n 弃考标题与正文；需授权） |
| `"confirm_score"` | `score` | — | 结算页确认得分按钮（绝不暴露重试按钮） |
| `"confirm_rank"` | `rank` | — | 结算页确认星级/排名按钮 |
| `"close_ranking"` | `ranking_update` | `expectedLayer="ProducerRankingProduceUpdatedScoreOverlayPresenter"`, `rankingId` | 关闭同角色的制作人排名更新浮层 |

- **返回值**：`ActionResult`。
- **示例（带弃考授权检查的封装调用）**：
  ```lua
  local s = pilot.read.tower_state({ characterId = "hski" })
  local p = {
    op = "open", phase = s.phase, towerId = s.towerId, characterId = s.characterId,
    floor = s.floor, guard = s.guard, accountDay = s.accountDay,
    number = 12, expectedClearRank = 0,
  }
  if s.layer ~= "" then p.expectedLayer = s.layer end
  local res = pilot.act.tower_action(p)
  assert(res.status == "requested", res.message)
  ```

---

## 培育准备、日程、事件、奖励、商店、改造与演出

### `pilot.act.produce_enter()`

- **简介**：导航至培育剧本选择主页（`ProduceTop`）。
- **安全级别 / 授权**：导航（豁免宝石关键词扫描）。
- **前置条件**：无进行中培育的干扰加载。
- **参数**：无参数。
- **返回值**：`{ message: string }`（成功返回 `"opened ProduceTop"`）。

### `pilot.act.produce_select_scenario(params?)`

- **简介**：在培育主页（`ProduceTopScreenPresenter`）按严格优先级选择剧本与难度并进入偶像选择页。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为 `ProduceTopScreenPresenter`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `produceId` | `string` | 否 | `""` | 优先级 1：精确匹配单个剧本/难度 ID（失败不回退） |
| `produceGroupId` | `string` | 否 | `""` | 优先级 2：精确匹配剧本组 ID，并在组内挑选默认最高已解锁难度（失败不回退） |
| `scenario` | `string` | 否 | `""` | 优先级 3：剧本简称（`"hajime"` / `"nia"` / `"hif"`）或 `ProduceType` 枚举名；`"auto"` 视为空 |

- **桥接端校验与返回**：三项均为空时回退到轮播当前焦点组。校验剧本组解锁、剧本解锁及 H.I.F 本战是否拥有选拔回忆（`IsHifFinalBlocked`）。返回 `{ message: string }`；成功消息以 `"scenario selected: "` 开头，否则返回如 `NOT_ON_PRODUCE_TOP`、`SCENARIO_NOT_FOUND: ...`、`SCENARIO_LOCKED: ...`、`PRODUCE_LOCKED: ...`。

### `pilot.act.produce_select_idol(params?)`

- **简介**：在偶像选择页（`ProduceIdolSelectScreenPresenter`）选定目标 P 偶像卡，并按选项点击确认按钮进入下一步。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为 `ProduceIdolSelectScreenPresenter`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `idolCardId` | `string` | 否（`confirmOnly=true` 时必填） | `""` | 精确选择已拥有的偶像卡 ID |
| `characterId` | `string` | 否 | `""` | `idolCardId` 为空时，按该角色已拥有卡的稀有度 → 才能开花 → 特训排序自动择优 |
| `confirm` | `boolean` | 否 | `true` | 是否在核实选中目标后点击 `EnterButton` |
| `confirmOnly` | `boolean` | 否 | `false` | `true` 时只确认当前已选中卡片与 `idolCardId` 一致并点击确认，不重新切换卡片（要求 `confirm = true` 且 `idolCardId` 非空） |

- **桥接端校验与返回**：H.I.F 本战模式下额外校验目标偶像是否存在可用 `SelectionMemory`；检查该角色是否被当前剧本禁用（`IDOL_DISABLED`）；确认前验证屏幕非过渡中且 `EnterButton` 可点击。
- **返回值**：`{ message: string, idolCardId: string }`（成功消息以 `"idol selected:"`、`"idol selection requested:"` 或 `"idol selected & confirmed:"` 开头）。

### `pilot.act.produce_formation(params)`

- **简介**：培育开局编成统一守卫状态机，支持支援卡推荐、回忆卡推荐、求解器直选自有回忆卡（含普通 4 槽与 H.I.F 本战单槽 `selection_memory_select`）、跳过租借提示、进入下一步以及消耗 AP 正式开局。
- **安全级别 / 授权**：普通（桥接端强制核验 AP 消耗、推荐/求解器卡组摘要、无租借回忆卡与无额外道具）。
- **前置条件**：前台位于编成 4 阶段之一，无进行中培育、非加载、无 `ErrorSheet`，且刚通过 `pilot.read.produce_prepare_state({ includeFormation = true })` 读取到 `formation` 对象 `f`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `op` | `"auto" \| "select_memories" \| "next" \| "continue_without_rental" \| "start"` | 是 | `""` | 要执行的编成动作 |
| `stage` | `"support_select" \| "memory_select" \| "selection_memory_select" \| "start_confirm"` | 是 | `""` | 必须等于当前 `f.stage` |
| `guard` | `string` | 是 | `""` | 必须等于当前 `f.guard` |
| `expectedLayer` | `string` | 是 | `""` | 必须等于当前 `f.layer`（无弹窗时为 `"(none)"`，租借提示时为 `"ProduceMemorySelectRentalEnableConfirmSheetPresenter"`） |
| `produceId` | `string` | 是 | `""` | 必须等于当前 `f.produceId` |
| `idolCardId` | `string` | 是 | `""` | 必须等于当前 `f.idolCardId` |
| `apCost` | `integer` | `op="start"` 时必填 | `-1` | 必须等于剧本消耗 `f.apCost`（开局前还核对画面显示 AP 差值与无额外道具） |
| `memoryIds` | `string[]` | `op="select_memories"` 时必填 | — | 要装备的自有回忆卡 ID 数组：`memory_select` 需 `1..slotLimitCount` 个不重复自有 ID；`selection_memory_select` 需恰好 1 个自有预选回忆 ID |

- **桥接端校验与返回**：
  - `op = "auto"`：异步触发游戏推荐编成（30 s 超时，结果由 `MainThreadPump` 轮询写入 `formation.resultDeck` / `formation.failure`），返回 `{ status = "requested", message = "auto formation requested", requestId = string }`。
  - `op = "select_memories"`：仅允许无弹窗时在 `memory_select` 或 `selection_memory_select` 执行；校验所有卡均为自有且本剧本可选，失败时原子回滚原卡组，成功后在桥接内记录求解器选卡摘要供 `start_confirm` 核验。返回：
    - `memory_select`：`{ status = "completed", message, selectedDeck, memoryIds }`
    - `selection_memory_select`：`{ status = "completed", message, selectedDeck, selectionMemoryId, memoryIds }`
  - `op = "next"` / `"continue_without_rental"` / `"start"`：点击对应受守卫按钮，返回标准 `ActionResult`。其中 `"start"` 要求非 H.I.F 本战时支援卡已推荐且回忆卡为推荐或桥接验证的求解器编成、H.I.F 本战时预选回忆已由 `select_memories` 验证、AP 充足且无额外道具。
- **推荐核实方式**：`op = "start"` 发出后，重读 `pilot.read.produce_state()` 与 `pilot.read.account()`，同时核实 `inProgress == true`、`produceId` / `idolCardId` 匹配且 `ap == beforeAp - apCost`。

### `pilot.act.produce_step_choose(params?)`

- **简介**：在培育日程选择页选择当日行动（课程、商谈、外出、休息、中场、考试等）。若日程视图尚未展开，会尝试点击展开按钮（`ProduceNavi/Button` / `DestinationButton` / `MenuButtonList/MenuButton`）。
- **安全级别 / 授权**：普通。
- **前置条件**：存在进行中的培育及待选日程日。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `step` | `string` | 否 | `""` | 目标步骤类型名，支持 `"StepType"` 或 `"StepType\|kind"`（如 `"LessonVocalSp"`、`"Refresh"`、`"Shop\|shop"`，忽略大小写）；非空时优先按类型匹配 |
| `index` | `integer` | 否 | `0` | 当 `step` 为空时的 1-based 候选格索引（对应 `produce_options().cells`，不含 `Refresh` 与 `Interval`） |
| `planning` | `table` | 否 | `nil` | **仅用于诊断追踪**：`PilotEngine` 在 `SafetyGuard` 与发送至桥接前会剥离此字段，仅原样写入 `steps.jsonl` |

- **返回值**：`{ message: string }`（成功触发后返回 `"<StepType> decision requested"`）。

### `pilot.act.produce_event_choose(params?)`

- **简介**：在培育事件选择视图（`ProduceChoicesView`）中选择指定选项并触发执行。
- **安全级别 / 授权**：普通。
- **前置条件**：非加载中、`ScheduleEventScreenPresenter` 非忙碌/未执行，且 `produce_event().choicesReady == true`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `index` | `integer` | 否 | `1` | 1-based 选项按钮下标（`1..#choices`） |
| `planning` | `table` | 否 | `nil` | **仅用于诊断追踪**：`PilotEngine` 在进入护栏与发往桥接前剥离，仅写入 `steps.jsonl` |

- **桥接端校验与返回**：检查 `DetectLoading`、`_isBusy`、`IsEventExecuting`、`IsEventExecuted`、视图与目标按钮 CanvasGroup 就绪且未禁用；调用 `OnIndexSelected` + `OnExecuteAsync`。返回 `{ message: string }`。

### `pilot.act.produce_reward_action(params?)`

- **简介**：在培育奖励选择视图（`ProduceSelectRewardView`，如课程/事件后的选卡、选饮料）中执行选中槽位、领取、重抽、排除或跳过操作。
- **安全级别 / 授权**：普通。
- **前置条件**：非加载中且 `produce_reward().active == true`（无 `RewardGetView` 遮挡且 CanvasGroup 链已就绪）。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `action` | `"select" \| "receive" \| "reroll" \| "exclude" \| "skip"` | 否 | `"select"` | 操作类型（忽略大小写）。**请勿传入这 5 个以外的值**（未知字符串在桥接中会落入 `exclude` 分支） |
| `index` | `integer` | 否 | `0` | 1-based 奖励槽位号；当 `1 <= index <= count` 时先调用 `SelectReward(index - 1)`，随后执行 `action` |

- **桥接端校验与返回**：执行 `receive` / `reroll` / `exclude` / `skip` 前校验对应按钮处于活跃、未禁用且 CanvasGroup 就绪；返回 `{ message: string }`。

### `pilot.act.produce_advance()`

- **简介**：安全推进培育中的收货展示、过场、卡牌变化对比、已完成外出的结尾对白与 ADV 剧情。**遇到 `ProduceDrinkMaxSheet` 或 `SimpleSheet` 时会主动让出而不点击确认**，由调用方按具体弹窗处理。
- **安全级别 / 授权**：普通。
- **前置条件**：培育流程中。
- **参数**：无参数。
- **桥接端按顺序处理**：
  1. 若存在 `ProducePresentSkipConfirmSheet` 则自动点击确认。
  2. 若存在 `ProduceDrinkMaxSheet` 返回 `"DRINK_MAX_SHEET_OPEN"`；若存在 `SimpleSheet` 返回 `"SHEET_OPEN: ..."`（不点击）。
  3. 依次处理 `RewardGetView`、`ProduceRewardPanelPresenter`、`ProduceCardDifferenceView`、已完成事件的残余 ADV 对白、`VerticalAdvMenu/SkipButton`、`ADVEngine.Timeline.EndWait(true)`、`AdvPresenterBase.Skip()`，最后尝试点击屏幕触摸区（`ScreenButton`、`ScreenTouchButton`、`UI Layer/Touch Screen`、`Touch Screen`）。
- **返回值**：`{ message: string }`（无可推进项时返回 `"nothing to advance"`）。

### `pilot.act.produce_live_action(params)`

- **简介**：培育演出（Live）阶段专用控制接口，用于唤醒自动隐藏的 HUD、触发全部跳过（`AllSkipButton`）或确认跳过弹窗。不支持非培育 Live 或教程 Live。
- **安全级别 / 授权**：普通。
- **前置条件**：已通过 `pilot.read.produce_live_state()` 读取到有效 `sceneId`、`sheetId`、`layer` 与 `phase`（`"show"` / `"skip"` / `"confirm"`）。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `op` | `"show" \| "skip" \| "confirm"` | 是 | `""` | 必须匹配当前 `phase`：`show` 显露控制栏、`skip` 点击全部跳过、`confirm` 确认跳过弹窗 |
| `sceneId` | `integer` | 是 | `0` | 来自 `produce_live_state().sceneId`（非零） |
| `sheetId` | `integer` | 是 | `0` | 来自 `produce_live_state().sheetId`（无弹窗时为 `0`，确认弹窗时为弹窗实例 ID） |
| `expectedLayer` | `string` | 是 | `""` | 必须匹配 `produce_live_state().layer`（无弹窗时为 `"(none)"`，确认时为 `"SimpleSheetPresenter"`） |

- **桥接端校验与返回**：确认阶段核验 `model.IsSkipLiveConfirm` 与弹窗说明包含「ライブを終了」或「ライブをスキップ」；若 `show`/`skip` 期间控件正在淡入淡出，返回 `status = "pending"`（未发送输入，可安全重读）；返回 `ActionResult`。

### `pilot.act.produce_shop_buy(params?)`

- **简介**：在培育普通商谈（`ScheduleShopScreenPresenter`）或中场商店（`ScheduleIntervalScreenPresenter`）购买指定商品，或打开强化/删卡/换卡/改造/体力回复服务界面。
- **安全级别 / 授权**：普通。
- **前置条件**：非加载中、无 `ErrorSheet`、无活动弹窗，且前台为普通商店或中场商店（已就绪）。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `index` | `integer` | 否 | `0` | 0-based 商品索引（对应 `pilot.read.produce_shop().items[].index`） |

- **桥接端校验与返回**：
  - 校验未购买、未锁定、未排除、剩余次数 `> 0`、当前 `ProducePoint >= price`（体力回复还会检查未满体力）。
  - 服务类条目（普通商店的 `CardUpgrade` / `CardDelete`；中场商店的 `CardUpgrade` / `CardCustomize` / `CardDelete` / `Stamina`）直接点击服务按钮打开对应选卡浮层或 `ProduceStaminaRecoverSheetPresenter`；普通商品先选中条目再点击 `BuyButton` / `ExecuteButton`。
  - 返回 `{ message: string }`（成功消息以 `"produce shop buy clicked"` 开头）。
- **推荐核实方式**：若弹出确认框（如 `ProduceStaminaRecoverSheetPresenter` 或商店确认框），使用带参数守卫的 `sheet_confirm`；然后重读 `produce_shop()` / `produce_state()` 核实 `purchased`、PP 与卡组变化。

### `pilot.act.produce_shop_reroll()`

- **简介**：旧版培育商店刷新接口，直接查找 `ScheduleShopScreenPresenter` 并调用 `RerollShopAsync`（不支持中场商店，且不做遮挡/价格/PP 校验）。
- **安全级别 / 授权**：普通（**新脚本请优先使用 [`produce_shop_refresh`](#pilotactproduce_shop_refreshparams)**）。
- **前置条件**：存在 `ScheduleShopScreenPresenter`。
- **参数**：无参数。
- **返回值**：`{ message: string }`。

### `pilot.act.produce_shop_refresh(params?)`

- **简介**：受守卫的培育商店刷新接口，同时支持普通商谈（消耗免费重抽次数）与中场商店（消耗 P 点），并在点击 `RerollButton` 前核验商店类型、价格、P 点余额与遮挡状态。
- **安全级别 / 授权**：普通。
- **前置条件**：非加载中、无 `ErrorSheet`、无活动弹窗、培育进行中，且前台为 `ScheduleShopScreenPresenter` 或 `ScheduleIntervalScreenPresenter`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `expectedPrice` | `integer` | 否 | — | 期望刷新价格（非负整数）；普通商店必须为 `0`，中场商店必须等于当前 `RerollPrice` |
| `expectedPP` | `integer` | 否 | — | 期望当前 P 点余额（非负整数）；须等于实时 `UserProduceProgress.ProducePoint` |
| `expectedShopKind` | `"shop" \| "interval"` | 否 | `""` | 期望商店类型（忽略大小写）；与前台不符则返回 `blocked` |

- **桥接端校验与返回**：普通商店检查未隐藏刷新按钮且 `ShopRemainRerollCount > 0`；中场商店检查 `pp >= price`；按钮须启用、CanvasGroup 就绪且无遮挡。返回 `ActionResult`。
- **推荐核实方式**：若弹出 `ScheduleIntervalRerollConfirmSheetPresenter`，使用 `sheet_confirm({ expectedLayer = ..., expectedPrice = ..., expectedPP = ... })`，然后核实 P 点或剩余刷新次数下降以及商品列表刷新。

### `pilot.act.produce_shop_exit()`

- **简介**：退出培育普通商店、中场商店或技能卡改造界面。
- **安全级别 / 授权**：普通。
- **前置条件**：非加载中、无 `ErrorSheet`、无活动弹窗。
- **参数**：无参数。
- **桥接端校验与返回**：优先点击前台 `ScheduleIntervalScreenPresenter` / `ScheduleShopScreenView` / `ScheduleIntervalScreenView` 的 `CloseButton` 或 `ScheduleCustomizeScreenView.GoNextButton`，最后回退查找 `GoNextButton` / `EndButton` / `CloseButton` / `BackButton` / `FinishButton`。返回 `{ message: string }`。

### `pilot.act.produce_outing_choose(params?)`

- **简介**：在培育外出界面（`ScheduleBusinessScreenPresenter`）选择指定外出方案。
- **安全级别 / 授权**：普通。
- **前置条件**：前台为 `ScheduleBusinessScreenPresenter`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `businessType` | `string` | 否 | `""` | `ProduceStepBusinessType` 枚举名（来自 `produce_outing().options[].type`，忽略大小写）；合法时优先使用 |
| `index` | `integer` | 否 | `1` | 1-based 回退索引（当 `businessType` 为空或无法解析时，取 `UserProduceProgressBusinessList` 第 `index` 项） |

- **返回值**：`{ message: string }`（成功返回 `"outing <BusinessType> requested"`）。

### `pilot.act.produce_customize_choose(params?)`

- **简介**：在培育技能卡改造页面（`ScheduleCustomizeScreenPresenter`）或商店内改造浮层（`ProduceCustomizeCardSelectorOverlayPresenter`）执行选卡、进入配方页、选配方、执行改造、返回选卡页或完成退出。
- **安全级别 / 授权**：普通。
- **前置条件**：非加载中、无 `ErrorSheet`、改造界面或改造浮层处于前景且非过渡态；在常规改造页上无待处理的卡牌强化效果（`upgradePending == false`）。参数均应来自最新的 `pilot.read.produce_cards()`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `customizeIndex` | `integer` | 否 | `0` | `>= 0`：选卡阶段用于选卡/进入配方，选配方阶段作为 0-based 目标配方索引；**`< 0`（如 `-1`）**：表示退出改造（`select_card` 阶段点击退出/结束，`select_option` 阶段点击返回） |
| `phase` | `"select_card" \| "select_option" \| "overlay"` | 是 | `""` | 必须匹配当前 `produce_cards().customizePhase`（`"overlay"` 仅作浮层旧兼容值保留） |
| `cardNumber` | `integer` | 是 | `0` | 当前已选中卡牌的 `number`（来自 `produce_cards().selectedCardNumber`，须与实时一致） |
| `remaining` | `integer` | 常规页必填 | `-1` | 剩余可改造卡位数（`produce_cards().remainingCustomizeCount`）。常规页须 `>= 0` 且一致；浮层下传 `>= 0` 时校验一致 |
| `cardCount` | `integer` | 常规页必填 | `-1` | 当前已选卡牌已改造次数（`produce_cards().selectedCustomizeCount`）。常规页须严格一致；浮层下传 `>= 0` 时校验一致 |
| `targetCardNumber` | `integer` | 否 | `0` | 选卡阶段指定要选中的卡牌 `number`；`0` 表示由桥接按规则自动择优（不在网格视野内会自动滚动并返回 `"customize scrolling..."`） |

- **桥接端校验与返回**：
  - 常规页在 `customizeIndex < 0` 且仍有可负担改造卡（或当前卡尚有可用配方）时会阻止误退出。
  - 选配方阶段采用两步确认：首次命中配方点击配方按钮，再次在已选中相同配方 ID 时点击 `ExecuteButton` / `ExecuteCustomizeButton`。
  - 返回 `{ message: string }`（如 `"customize card selected..."`、`"customize scrolling..."`、`"customize proceed clicked..."`、`"customize option selected..."`、`"customize execute clicked..."`、`"customize go_next clicked..."` 或 `"customize blocked: ..."`）。

### `pilot.act.produce_drink_max_discard(params?)`

- **简介**：处理 P 饮料携带数超限弹窗（`ProduceDrinkMaxSheetPresenter`）。注意游戏弹窗的语义是**勾选要保留（残す）的饮料**；本接口同时支持传入要弃置的下标或直接传入要保留的下标，并会在确认前验证底层原生选中元组列表。若当前已处于跳过确认子弹窗（`ProducePresentSkipConfirmSheet`），会优先确认该子弹窗。
- **安全级别 / 授权**：普通。
- **前置条件**：`pilot.read.produce_drink_max().ready == true`（或存在 `ProducePresentSkipConfirmSheet`）。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `keepIndices` | `integer[]` | 否 | `[]` | 0-based 要**保留**的饮料槽位数组（对应 `produce_drink_max().items[].slot`）。非空时优先使用，且数量在超限时须等于 `drinkLimitCount` |
| `indices` | `integer[]` | 否 | `[]` | 0-based 要**弃置**的饮料槽位数组（当 `keepIndices` 为空时生效，桥接自动取补集作为保留集） |
| `index` | `integer` | 否 | `0` | 0-based 单槽位弃置回退值（仅当 `keepIndices` 与 `indices` 均为空时生效） |

- **桥接端校验与返回**：校验槽位范围与最终保留数等于 `drinkLimitCount`，通过原生委托写入 `SelectedDrinkIndexList` 并以 `VerifySelectedDrinkTuples` 逐元素比对内存元组 `(isGet, drinkIndex)`，全部一致后再点击弹窗 `ExecuteButton`。返回 `{ message: string }`。

---

## 考试出牌、饮料与选卡

### `pilot.act.exam_start()`

- **简介**：在活跃的考试画面（`ExamScreenPresenter`）调用 `OnSkipExamTransition()` 跳过开场过渡动画。
- **安全级别 / 授权**：普通。
- **前置条件**：存在活跃且未强制结束的 `ExamScreenPresenter`。
- **参数**：无参数。
- **返回值**：`{ message: string }`（未在考试返回 `"EXAM_NOT_ACTIVE"`，成功返回 `"exam transition skipped"`）。

### `pilot.act.exam_play(params?)`

- **简介**：在活跃的考试画面打出指定 0-based 下标的手牌（`UseHandCardAsync`）。
- **安全级别 / 授权**：普通。
- **前置条件**：存在活跃考试画面，非强制结束，且 `exam_state().isBusy == false`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `index` | `integer` | 否 | `-1` | 0-based 手牌下标。传 `< 0` 或省略时，桥接会自动遍历可打出手牌并按游戏原生 `GetCardForecast().EvaluateScore` 选最高分打出 |

- **桥接端校验与返回**：检查考试活跃、非忙碌、下标不越界；自动选牌无可用牌时返回 `"NO_PLAYABLE_CARD"`；成功返回 `{ message = "play requested for hand index <index> (hand=<count>)" }`。
- **注意**：偶像之路（爬塔）考试应使用带 `guard` 与 `cardGuid` 绑定的 [`tower_action`](#pilotacttower_actionparams)（`op = "play"`），而不是无状态 `exam_play`。

### `pilot.act.exam_drink(params?)`

- **简介**：在活跃的考试画面使用指定槽位的 P 饮料（`ExamFooterPresenter.UseDrinkAsync`）。
- **安全级别 / 授权**：普通。
- **前置条件**：存在活跃考试画面、`isBusy == false` 且存在 `ExamFooterPresenter`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `index` | `integer` | 否 | `0` | 0-based P 饮料槽位下标（须 `>= 0`） |

- **返回值**：`{ message: string }`（成功返回 `"drink requested for slot <index>"`）。

### `pilot.act.exam_end_turn()`

- **简介**：在活跃的考试画面结束当前回合（`EndTurnRequestAsync`）。
- **安全级别 / 授权**：普通。
- **前置条件**：存在活跃考试画面且 `Model.IsShowTurnEndButton == true`。
- **参数**：无参数。
- **返回值**：`{ message: string }`（不可结束时返回 `"TURN_END_NOT_AVAILABLE: ..."`；成功返回 `"ended turn via EndTurnRequestAsync"`）。如弹出 `ExamTurnEndConfirmSheetPresenter`，需另行确认。

### `pilot.act.exam_select_cards(params?)`

- **简介**：处理卡牌选择浮层（`ProduceCardSelectorOverlayPresenter` 及其强化/换卡子类）。根据是否传入 `selectionGuard`，自动分流为**守卫步进模式**（考试中推荐）与**直接/预览模式**（日程强化、删卡、换卡、商谈服务选卡）。
- **安全级别 / 授权**：普通。
- **前置条件**：顶层存在已展开且 CanvasGroup 就绪的 `ProduceCardSelectorOverlayPresenter`。

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `selectionGuard` | `string` | 守卫模式必填 | — | 来自 `exam_state().selectOverlay.selectionGuard` 的哈希摘要；**存在此键即进入严格守卫步进模式 `ExamSelectionStep`** |
| `expectedLayer` | `string` | 守卫模式必填 | `""` | 守卫模式下必须等于 `"ProduceCardSelectorOverlayPresenter"` |
| `selectorId` | `integer` | 推荐必填 | `0` | 来自 `selectOverlay.selectorId` 的浮层实例 ID；守卫模式与日程换卡模式必填 |
| `indices` | `integer[]` | 条件必填 | `[]` | 0-based 目标选中卡牌索引数组。守卫模式下若 `skipSelection = true` 则**不得传入此键** |
| `index` | `integer` | 守卫模式选卡步必填 | `-1` | 守卫模式 `confirmSelection = false` 时，下一个尚未被选中的 0-based 目标行索引（若该行不在视口内会先滚动并返回 `"card select scrolling: <index>"`） |
| `confirmSelection` | `boolean` | 否 | `false` | 守卫模式下：`false` 逐张点击 `index`，`true` 在全部选中（或跳过）后提交确认；直接模式下：用于日程强化/换卡预览就绪后的第二步确认 |
| `skipSelection` | `boolean` | 否 | `false` | 守卫模式且 `confirmSelection = true` 时设为 `true`（同时不传 `indices`）以跳过 `min == 0` 的可选选卡（必要时点击 `CancelButton`） |

- **两种模式行为说明**：
  1. **守卫步进模式（传入 `selectionGuard`）**：要求前台为 `ExamScreenPresenter`、无加载/无 `ErrorSheet`、`selectorId` 与 `selectionGuard` 均匹配当帧网格（含各卡 `Guid`、`IsSelected`、焦点与限制状态）。每次只处理一张未选中卡或最终提交，避免同一帧聚焦与选中混淆。
  2. **直接/预览模式（未传 `selectionGuard`）**：
     - 对普通选卡（非强化/非日程换卡），一次性选中 `indices` 并点击 `ExecuteButton`。
     - 对日程强化（`ProduceUpgradeCardSelectorOverlayPresenter`）与日程换卡（`ProduceChangeCardSelectorOverlayPresenter`），首步 `confirmSelection = false` 仅勾选并返回 `"card select staged: waiting for preview"`，待读取到 `upgradeReady` / `changeReady == true` 后再以 `confirmSelection = true` 提交。
- **返回值**：`{ message: string }`（如 `"card select scrolling: ..."`、`"card select staged: ..."`、`"card select confirmed..."` 或 `"card select NOT confirmed: ..."`）。
- **示例（考试守卫步进选卡）**：
  ```lua
  local st = pilot.state()
  local grid = pilot.read.exam_state().selectOverlay
  local out = pilot.act.exam_select_cards({
    selectorId = grid.selectorId,
    expectedLayer = st.topLayer,
    selectionGuard = grid.selectionGuard,
    indices = #indices > 0 and indices or nil,
    index = next_index,                   -- 全部选完时为 nil
    confirmSelection = next_index == nil,
    skipSelection = #indices == 0,
  })
  ```
