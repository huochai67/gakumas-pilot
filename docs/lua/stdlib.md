[← 返回总览](./README.md)

# Lua 标准库参考（`scripts/lib/*`）与脚本开发实战

`scripts/lib/` 存放所有任务脚本共享的 Lua 5.4 辅助模块，封装重复的界面等待、导航、弹窗与回执核对、兑换所/商店/任务操作、AP 饮料回复与考试求解器思考强度策略。

- 脚本发现器（`discover_manifests`）会自动跳过 `scripts/lib/` 与 `scripts/types/`，其中的文件不会出现在可执行任务列表中，但可在桌面端脚本编辑器直接编辑并在下次运行时热重载生效。
- 涉及底层读取、动作和求解器契约时，请参阅同级文档：[运行时总览](./README.md)、[只读查询 API](./read-api.md)、[操作动作 API](./act-api.md) 与 [原生求解器 API](./solver-api.md)。

---

## 模块速查表

| 模块路径 | 源码文件 | 职责定位 | 离线可用性 | 导出项 |
| --- | --- | --- | --- | --- |
| [`require("lib.common")`](#libcommon) | `scripts/lib/common.lua` | 日常状态读取与按本地时间选择外出工作时长 | 部分可用（`pick_work_duration_index`） | `daily_state`, `pick_work_duration_index` |
| [`require("lib.ui")`](#libui) | `scripts/lib/ui.lua` | 事件+轮询条件等待、投递状态/过渡阻塞判断与受控控件交互 | 部分可用（`requested`, `path_not_ready`） | `wait_until`, `requested`, `path_not_ready`, `click`, `exists`, `wait_for`, `click_text` |
| [`require("lib.nav")`](#libnav) | `scripts/lib/nav.lua` | 启动前就绪检查、未归属竞技场保护与带到达核实的屏幕跳转 | 仅在线 | `prepare_daily`, `ensure_ready`, `leave_support_detail`, `goto_screen` |
| [`require("lib.dialog")`](#libdialog) | `scripts/lib/dialog.lua` | 受层保护的弹窗确认、白名单回执清理与静默期结果核实 | 仅在线 | `confirm`, `wait_result`, `dismiss_rewards` |
| [`require("lib.ap")`](#libap) | `scripts/lib/ap.lua` | 显式授权上限下的 AP 饮料（`APドリンク`）回复规划与执行 | 部分可用（`plan`） | `plan`, `recover` |
| [`require("lib.characters")`](#libcharacters) | `scripts/lib/characters.lua` | 生成供 `configSchema` 复用的标准偶像角色下拉选项工厂 | 完全离线 | 模块本身即函数 `(value, label)` |
| [`require("lib.shop")`](#libshop) | `scripts/lib/shop.lua` | 商品/兑换交易通用回执结算与礼包商店免费礼包领取 | 仅在线 | `settle`, `claim_free_packs` |
| [`require("lib.exchange")`](#libexchange) | `scripts/lib/exchange.lua` | 每日/活动兑换所离线规划、分钱包保留校验与核价购买 | 部分可用（`plan`） | `plan`, `open_daily`, `buy_daily`, `run` |
| [`require("lib.mission")`](#libmission) | `scripts/lib/mission.lua` | 任务可领奖计数、日常任务完成判断与分类校验领奖 | 仅在线 | `count_receivable`, `daily_done`, `receive` |
| [`require("lib.solver_effort")`](#libsolver_effort) | `scripts/lib/solver_effort.lua` | Open-GNRPA 思考强度与时间预算 Schema、参数解析与离线耗时预览 | 完全离线 | `preference`, `budget`, `resolve_phase`, `resolve`, `options`, `preview` |

---

## 逐模块 API 参考

### `lib.common`

- **引入**：`local common = require("lib.common")`（源码：`scripts/lib/common.lua`）
- **职责**：日常脚本最常用的状态读取包装与外出时长自动决策。
- **离线可用性**：`pick_work_duration_index()` 仅依赖 `pilot.time.now_local()`，可在离线环境调用；`daily_state()` 仅在线可用。

#### `common.daily_state()`

读取当前日常汇总状态并在桥接返回业务错误时立即抛出异常。

- **参数**：无
- **返回值**：`table` — `pilot.read.daily_state()` 的原始返回表（详见 [只读查询 API](./read-api.md)）。
- **底层交互与异常**：调用 `pilot.read.daily_state()`；若返回表的 `state.error` 为非空字符串，直接 `error(state.error)` 中断。

#### `common.pick_work_duration_index()`

按本机当前小时数选择外出工作时长索引，使工作尽量在 23:00 前结束或过夜对齐次日早晨。

- **参数**：无
- **返回值**：`integer`（`0` | `1` | `2`），可直接传入 `pilot.act.work_start({ durationIndex = ... })`：
  - `hour >= 19` 或 `hour < 5` → `2`（12 小时，过夜）
  - `15 <= hour < 19` → `1`（8 小时）
  - `5 <= hour < 15` → `0`（4 小时）
- **底层交互**：调用 `pilot.time.now_local()`。

---

### `lib.ui`

- **引入**：`local ui = require("lib.ui")`（源码：`scripts/lib/ui.lua`）
- **职责**：提供统一的超时等待原语、桥接投递状态与过渡阻塞识别、以及受控的节点查询和点击工具。
- **离线可用性**：`requested` 与 `path_not_ready` 为纯函数，可离线调用；`wait_until`、`click`、`exists`、`wait_for`、`click_text` 仅在线可用。

#### `ui.wait_until(predicate, timeout_ms?, description?)`

立即评估谓词，未满足时循环等待游戏状态变化并定期复查，直至返回真值或到达截止时间。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `predicate` | `fun(): T?` | 必填 | 新鲜状态观测函数，返回任意真值即立即结束等待并返回该值 |
| `timeout_ms` | `integer?` | `10000` | 超时毫秒数，基于单调时钟 `pilot.time.monotonic_ms()` 计算 `deadline` |
| `description` | `string?` | `nil` | 超时日志提示；仅当超时且为真值时输出 `pilot.warn("Timed out waiting for " .. description)` |

- **返回值**：`T?` — 首次使 `predicate()` 为真的返回值；超时返回 `nil`。
- **底层交互与安全约束**：
  - **事件唤醒 + 250 ms 兜底轮询**：每轮先调用 `predicate()`，未满足时计算剩余时间 `remaining = deadline - monotonic_ms()`，调用 `pilot.wait.change(math.min(250, remaining))`。因为游戏内部数据模型和 UI 布局变动不一定触发事件，不能仅依赖事件推送。
  - **新鲜观测原则**：事件只负责唤醒循环，**不证明目标已达成**；`predicate` 内必须重新读取最新状态（`pilot.state()` 或 `pilot.read.*`）。
  - **异常与取消传播**：不对 `predicate` 或 `pilot.wait.change` 做 `pcall` 拦截；谓词抛出的错误与任务取消信号（`Cancelled`）均直接向外传播。

#### `ui.requested(result)`

判断一次桥接动作响应是否表示输入已成功受理或执行。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `result` | `ActionResult` | 必填 | `pilot.act.*` 或 `pilot.nav.*` 返回的动作结果表 |

- **返回值**：`boolean` — 当且仅当 `result.status == "requested" or result.status == "completed"` 时为 `true`。
- **安全约束**：投递成功**不等于业务到账或状态变更成功**（`requested` 仅表示输入已送达游戏端），调用方必须继续通过新鲜读接口核实业务结果。

#### `ui.path_not_ready(result)`

判断一次路径操作是否因为过渡动画、遮罩或控件暂未激活而被临时拒绝。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `result` | `ActionResult` | 必填 | 路径点击或回调动作的返回结果 |

- **返回值**：`boolean` — 满足以下任一条件时返回 `true`：
  - `result.status == "blocked"` 且 `result.message` 匹配以下模式之一：
    - `^blocked: CanvasGroup%(`
    - `^blocked: CampusBlocking%(`
    - `^blocked: GraphicRaycaster%(`
    - 精确等于 `"blocked: LoadingManager"`
    - `^blocked: disabled `
  - `result.status == "unavailable"` 且 `result.message` 匹配 `^not found: ` 或 `^inactive: `。
- **安全约束**：**仅适用于非消费类界面过渡重试**（例如等待返回按钮解除遮罩或动画播完），且每次重试前必须重新核对前台界面状态；禁止用于绕过安全拒绝或重复提交消费/抽取请求。

#### `ui.click(path, expected_layer?)`

带可选顶层校验的路径点击包装。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | `string` | 必填 | Unity 节点路径（或桥接支持的简短路径） |
| `expected_layer` | `string?` | `nil` | 期望前景顶层名（如 `"(none)"` 或指定 Presenter 名），透传给 `expectedLayer` |

- **返回值**：`boolean, ActionResult` — 依次返回 `ui.requested(result)` 与原始 `ActionResult`。
- **底层交互**：调用 `pilot.act.click_path({ path = path, expectedLayer = expected_layer })`。

#### `ui.exists(pattern)`

检查当前场景中是否存在匹配给定节点名或路径后缀的激活（`active == true`）节点。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `pattern` | `string` | 必填 | 非空节点名或路径后缀（如 `"StartButton"` 或 `"LeftButtons/MoneyButton"`） |

- **返回值**：`boolean`
- **底层交互与异常**：先提取末段 `name = pattern:match("[^/]+$")`（若无效则 `assert` 报错 `"expected a nonempty node name or path"`），调用 `pilot.read.find({ pattern = name }).matches`；仅匹配 `node.active == true` 且满足 `name == pattern` 或 `("/" .. node.path)` 以 `"/" .. pattern` 结尾的节点。

#### `ui.wait_for(pattern, timeout_ms?)`

等待匹配 `pattern` 的激活节点出现并返回该节点信息。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `pattern` | `string` | 必填 | 同 `ui.exists` 的节点名或路径后缀 |
| `timeout_ms` | `integer?` | `10000` | 超时毫秒数；传 `0` 时仅做一次即时检查且超时不打印警告日志 |

- **返回值**：`LayoutNode?` — 首个匹配的激活节点，超时返回 `nil`。
- **底层交互**：基于 `ui.wait_until` 与 `pilot.read.find`。

#### `ui.click_text(text)`

按精确可见文案解析其最近的唯一可交互按钮并点击。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `text` | `string` | 必填 | 非空精确按钮文本；空串或非字符串会触发 `assert("expected nonempty label")` |

- **返回值**：
  - 未找到匹配按钮、按钮不可交互、存在同名同路径兄弟按钮或存在多个不同按钮共享同一文本时：返回 `false`（绝不替调用方二选一）。
  - 唯一命中且可交互时：调用并返回 `ui.click(target)`（`boolean, ActionResult`）。
- **底层交互**：调用 `pilot.read.layout().nodes` 与 `pilot.act.click_path`。

#### 调用示例（`lib.ui`）

```lua
local pilot = require("pilot")
local ui = require("lib.ui")

local back_button = "Canvas/ContentArea/FooterRoot/FooterTransitionRoot/HorizontalLayout/BackButton"
local next_try = pilot.time.monotonic_ms() + 3000
local sent, blocker

-- 非消费类返回动作：结合 wait_until、前台复核与 path_not_ready 退避重试
local arrived = ui.wait_until(function()
  local st = pilot.state()
  if st.loading or st.layersActive or st.errorSheetActive then return nil end
  if st.screenState == "WorkTop" then return true end
  if st.screenState ~= "WorkSelect" or sent or pilot.time.monotonic_ms() < next_try then return nil end

  local ok, result = ui.click(back_button, "(none)")
  if ok then
    sent, blocker = true, nil
  elseif ui.path_not_ready(result) then
    blocker = result.message
    next_try = pilot.time.monotonic_ms() + 750
  else
    error("返回工作主页失败：" .. tostring(result.message or result.status))
  end
end, 10000, "WorkTop")
assert(arrived, "未返回 WorkTop" .. (blocker and "：" .. blocker or ""))

-- timeout_ms = 0：零等待单次快照探测（无超时告警）
local skip = ui.wait_for("SkipButton", 0)
if skip then
  ui.click(skip.path, "(none)")
end
```

---

### `lib.nav`

- **引入**：`local nav = require("lib.nav")`（源码：`scripts/lib/nav.lua`）
- **职责**：任务入口状态自检（错误窗恢复、加载等待、登录页启动、奖励弹窗清理、未归属竞技场拦截）与带到达确认的屏幕跳转。
- **离线可用性**：全部仅在线可用。

#### `nav.prepare_daily()`

检查并使游戏进入可执行日常/常规任务的就绪态，同时拦截尚未归属的竞技场界面。

- **参数**：无
- **返回值**：`GameSnapshot?, table?`
  - 就绪时返回 `snapshot, nil`。
  - 检测到未归属的竞技场界面（`st.screenState or st.screen` 为 `PvpRateBattleConfirm`、`ContestPreparation`、`ContestMatchResult`、`ContestTotalResult` 之一）时，不关闭也不操作，直接返回 `nil, pending`：
    ```lua
    {
      ok = false,
      status = "unowned_contest",
      requiresHandoff = true,
      challenged = 0,
      reason = "已有竞技场操作（<screen>），缺少本次入场凭证，请手动处理",
    }
    ```
- **执行流程与异常**：
  1. 首次检查 `pilot.state()` 是否存在未归属竞技场。
  2. 若 `st.errorSheetActive` 为真，调用 `pilot.recover()` 并刷新状态。
  3. 若 `st.loading` 为真，用 `ui.wait_until(..., 15000)` 等待加载完成（超时抛 `"Game is still loading"`），之后复查未归属竞技场并断言 `not st.errorSheetActive`。
  4. 若 `not st.screen or st.screen == ""`（标题页/未登录）：若 `ui.exists("StartButton")`，调用 `pilot.act.invoke_callback({ path = "Canvas/FullScreen/BackgroundAsset/StartButton" })` 并等待 `pilot.wait.event("logged_in", { timeout_ms = 30000 })`；随后等待至多 `15000 ms` 直到出现非空 `screen`（超时抛 `"No active screen"`），再查未归属竞技场。
  5. 若 `st.layersActive` 为真，调用 `dialog.dismiss_rewards()` 清理已知奖励回执弹窗；若遇到未知或无法关闭的弹窗，立即 `error(...)` 停机（**绝不自动确认上次操作**）；最后再次复查未归属竞技场并返回最新 `GameSnapshot`。

#### `nav.ensure_ready()`

`nav.prepare_daily()` 的严格版本：遇到未归属竞技场时直接抛出错误，确保返回就绪态快照。

- **参数**：无
- **返回值**：`GameSnapshot`
- **异常**：当 `prepare_daily()` 返回 `pending` 时调用 `error(pending.reason)`；其他异常同 `prepare_daily()`。

#### `nav.leave_support_detail()`

从支援卡详情页（`support_detail`）点击 `BackButton` 返回支援卡列表页（`support`）。

- **参数**：无
- **返回值**：`GameSnapshot`（`screen == "support"` 且 `not loading`）
- **底层交互与异常**：调用 `ui.click("BackButton")`（失败抛 `"Could not leave support detail"`），再用 `ui.wait_until(..., 10000)` 等待到达 `support`（超时抛 `"Support list not reached after BackButton"`）。

#### `nav.goto_screen(target, opts?)`

确保游戏就绪后跳转到目标界面，并核实到达、加载完成且无残留奖励弹窗。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `target` | `string` | 必填 | 非空桥接别名（如 `"home"`, `"work"`, `"present"`, `"shop_list"`, `"mission"`, `"guild"`, `"coin_gasha"`, `"support"`）或原生 `ScreenState`（如 `"PvpRateTop"`, `"TowerTop"`） |
| `opts` | `table?` | `nil` | 可选配置表，支持字段见下 |
| `opts.recoverError` | `boolean?` | `nil`（关闭） | 等待跳屏期间若弹出 `errorSheetActive`，最多自动执行一次 `pilot.recover()` |
| `opts.timeoutMs` | `integer?` | `12000` | 等待到达目标屏的超时毫秒数 |

- **返回值**：`GameSnapshot`（到达目标屏、非加载、已清理奖励弹窗后的最新快照）。
- **底层交互与安全约束**：
  - 先调用 `nav.ensure_ready()`；若已在目标屏直接返回。
  - 若当前在 `support_detail`，先自动调用 `nav.leave_support_detail()`（若目标正是 `"support"` 则直接返回，无需再发跳屏命令）。
  - **`PvpRateTop` 精确匹配**：主页的 PvP 标签页也会把别名 `screen` 报为 `"pvp"`，因此当 `target == "PvpRateTop"` 时**仅**判断 `st.screenState == "PvpRateTop"`；其余目标匹配 `st.screen == target or st.screenState == target`。
  - 调用 `pilot.nav.goto_screen(target)` 并断言 `ui.requested(result)`，随后用 `ui.wait_until` 等到到达且 `not current.loading`（**发请求本身不代表到达**），再清理进场可能触发的奖励弹窗，并最终断言仍停留在目标屏且未重新进入加载。

#### 调用示例（`lib.nav`）

```lua
local nav = require("lib.nav")

-- 一键日常或竞技场：需要把未归属竞技场作为结构化 handoff 返回
local _, pending = nav.prepare_daily()
if pending then
  return pending
end

-- 常规任务跳屏，支持自定义超时与单次通信错误恢复
local st = nav.goto_screen("TowerTop", { recoverError = true, timeoutMs = 30000 })
```

---

### `lib.dialog`

- **引入**：`local dialog = require("lib.dialog")`（源码：`scripts/lib/dialog.lua`）
- **职责**：实现受 `expectedLayer` 保护的确认提交、仅针对已知白名单的回执弹窗清理、以及带 500 ms 静默复核的业务结果等待。
- **离线可用性**：全部仅在线可用。

> **安全边界与内部私有白名单说明**
> `lib.dialog` 内部维护两份**私有（不导出）**白名单，用来严格区分“已知回执弹窗”与“需要人工介入的未知弹窗”：
> - **已知回执弹窗（`reward_sheets`，11 个）**：`HomeMoneyReceivedSheetPresenter`、`HomeFriendCoinReceivedSheetPresenter`、`MissionReceiveResultSheetPresenter`、`MissionReceiveStoryEventResultSheetPresenter`、`MissionSpecialReceiveResultSheetPresenter`、`PresentReceiveResultSheetPresenter`、`WorkResultSheetPresenter`、`GuildDonationReceiveSheetPresenter`、`ContestResultRateRewardSheetPresenter`、`ShopPurchaseResultSheetPresenter`、`ExchangeTicketRewardSheetPresenter`。
>   关闭时优先调用 `pilot.act.sheet_close({ expectedLayer = layer })`；**仅当**返回 `status == "unavailable"`（单按钮回执没有取消按钮且未投递任何输入）时，才对白名单内回执回退调用 `dialog.confirm(layer)`。普通取消逻辑**绝不**会误触非白名单弹窗的确认按钮。
> - **已知奖励覆盖层（`overlay_paths`，2 个）**：
>   - `MissionReceiveRewardOverlayPresenter`：按序尝试 `"Canvas/UIContentArea/CloseButton"`、`"CloseButton"`、`"Canvas/FullScreen/BackgroundRoot/BackgroundTap"`。
>   - `ContestMatchResultAllSkipOverlayPresenter`：仅点击入场动画结束后的 `"Canvas/FullScreen/BackgroundRoot/BackgroundTap"`。
> - **特殊动画过渡层**：`WorkResultOverlayPresenter`（外出工作结算动画）不发送任何点击，仅等待其播放完毕；若此前正在关闭 `WorkResultSheetPresenter`，会复位去重标记以支持连续多个外出结算。

#### `dialog.confirm(expected_layer, guards?)`

等待指定前景弹窗动画结束并可交互后，提交带层守卫和业务校验参数的确认操作。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `expected_layer` | `string` | 必填 | 非空目标 Sheet Presenter 名称；非法时触发 `assert("expected a sheet presenter")` |
| `guards` | `table?` | `nil` | 附加业务守卫字段（如 `itemId`, `price`, `quantity`, `currencyId`, `reserve`, `kind`, `drawCount`, `drawCost`, `pickerId`）；不允许包含 `expectedLayer` 键（否则触发 `assert("layer guard cannot be overridden")`） |

- **返回值**：
  - 等待就绪期间（最长 `2500 ms`）若顶层消失、切换为其他层或超时：返回 `false`（不发送任何点击，第二返回值为 `nil`）。
  - 提交后：返回 `ui.requested(result), result`（`boolean, ActionResult`）。
- **底层交互与安全约束**：先通过 `ui.wait_until(..., 2500, expected_layer)` 等待 `not st.loading and st.sheetReady ~= false`；只要检测到 `not st.layersActive or st.topLayer ~= expected_layer` 即刻中止，**绝不跟随层切换**；随后调用 `pilot.act.sheet_confirm(params)`，由游戏桥在投递前原子复核前景模型。

#### `dialog.wait_result(predicate, timeout_ms?, confirm_layer?, guards?)`

在等待业务状态变化的同时，自动处理最多一次指定确认弹窗与所有连锁白名单回执弹窗。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `predicate` | `fun(state: GameSnapshot): T?` | 必填 | 接收当前 `GameSnapshot` 的业务核实函数，返回真值表示观察到目标业务变更 |
| `timeout_ms` | `integer?` | `10000` | 总超时毫秒数（透传给 `ui.wait_until`） |
| `confirm_layer` | `string?` | `nil` | 允许自动确认的唯一前景 Presenter 名；省略时禁止一切确认操作 |
| `guards` | `table?` | `nil` | 确认 `confirm_layer` 时透传给 `dialog.confirm` 的业务防错字段 |

- **返回值**：`T?, string?`
  - 核实通过：返回 `value, nil`（`predicate` 经过 500 ms 静默期后第二次复核返回的真值）。
  - 被未知弹窗阻断、确认失败或超时：返回 `nil, reason`（中文/桥接错误描述；若纯超时且未遇阻断，则 `reason` 可能为 `nil`）。
- **核心安全不变式**：
  1. **确认最多提交一次**：`confirm_layer` 提交一次后、处理过其他弹窗后、或 `predicate` 已首次返回真值后，内部 `can_confirm` 立即置 `false`；若同一确认窗再次弹出则立即阻断，绝不重复提交。
  2. **拒绝未知模态窗**：任何不在白名单内且不等于 `confirm_layer` 的顶层弹窗（或 `topLayer` 为空），都会打印 `pilot.warn` 并立刻返回 `nil, reason`；覆盖层遇到 `ui.path_not_ready(result)` 时则继续等待动画完成。
  3. **500 ms 静默期双检**：仅在 `not st.loading and not st.layersActive` 时执行 `predicate(st)`；首次为真只记录静默起点，必须连续无加载、无弹窗至少 `500 ms` 后**再次**调用 `predicate(st)` 仍为真才判定 `"verified"`，防止页面过渡空窗暴露空列表造成误判。
  4. **取消与异常传播**：由 `ui.wait_until` 驱动，`predicate` 抛错或任务取消直接向外传播。

#### `dialog.dismiss_rewards()`

排空当前所有已知白名单奖励/回执弹窗并经过 500 ms 静默确认。

- **参数**：无
- **返回值**：`boolean, string?` — 全部清理完毕返回 `true, nil`；遇到未知弹窗或 `12000 ms` 超时返回 `false, reason`。
- **底层交互**：等价于调用 `dialog.wait_result(function() return true end, 12000)`。

#### 调用示例（`lib.dialog`）

```lua
local pilot = require("pilot")
local dialog = require("lib.dialog")
local ui = require("lib.ui")

-- 提交硬币扭蛋请求：允许最多确认一次 HomeGashaItemConfirmSheetPresenter，
-- 并携带 kind/drawCount/drawCost 防错字段，最终核实余额扣减或结果页
local result = pilot.act.capsule_draw({ kind = kind })
assert(ui.requested(result), result.message)

local done, reason = dialog.wait_result(function(st)
  if st.screen == "CoinGashaResult" then return "result" end
  if st.screen == "coin_gasha" and check_balance_debited() then return "debited" end
end, 12000, "HomeGashaItemConfirmSheetPresenter", {
  kind = kind,
  drawCount = quantity,
  drawCost = draw_cost,
})
assert(done, "未核实扭蛋结果，未重试：" .. tostring(reason))
```

---

### `lib.ap`

- **引入**：`local ap = require("lib.ap")`（源码：`scripts/lib/ap.lua`）
- **职责**：在明确授权上限内规划并消耗常规 AP 饮料（`APドリンク`）回复 AP。
- **使用边界**：仅由拥有明确道具预算的任务显式调用；普通培育任务不会隐式调用本模块或消耗恢复道具。
- **离线可用性**：`plan` 完全离线可用；`recover` 仅在线可用。

#### `ap.plan(quote, required, limit)`

纯函数计算达到目标 AP 所需的 AP 饮料瓶数，并校验库存、授权上限与 AP 上限。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `quote` | `table` | 必填 | AP 回复报价表（结构与 `pilot.read.ap_recovery_state()` 一致），必须含非负整数 `ap`, `apMax`, `stock` 与正整数 `recovery`（`> 0`） |
| `required` | `integer` | 必填 | 目标所需 AP（非负有限整数） |
| `limit` | `integer` | 必填 | 本次任务授权最多使用的瓶数（非负有限整数） |

- **返回值**：`integer` — 需要使用的瓶数 `math.ceil(math.max(0, required - quote.ap) / quote.recovery)`（当 `quote.ap >= required` 时为 `0`）。
- **校验异常**：任一约束不满足时均通过 `assert` 抛错：
  - 非法参数或字段缺失：`"AP 目标或道具上限无效"` / `"AP 道具数据不完整"`
  - 超过授权或库存不足（`count > limit` 或 `count > quote.stock`）：`"AP 道具不足或超过授权上限"`
  - 溢出上限（`count > 0 and quote.ap + count * quote.recovery > quote.apMax`）：`"回复后将超过 AP 上限"`

#### `ap.recover(required, limit)`

在主页自动打开 AP 回复弹窗，严格选择唯一的常规 `APドリンク` 并核实库存与 AP 双重变更后关闭弹窗。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `required` | `integer` | 必填 | 目标所需 AP（非负有限整数） |
| `limit` | `integer` | 必填 | 本次授权消耗的 AP 饮料上限（非负有限整数） |

- **返回值**：`integer` — 实际消耗的瓶数（若初始 `account().ap >= required` 或打开弹窗期间自然回复达标，则返回 `0`）。
- **底层交互与安全约束**：
  1. 若初始 `pilot.read.account().ap >= required`，不打开任何弹窗直接返回 `0`。
  2. 强制前置条件：`limit > 0`、`screen == "home"`、无弹窗、无加载、无错误窗、且 `pilot.read.produce_state().inProgress == false`。
  3. 点击顶栏加号打开 `ActionPointRecoveryItemSelectSheetPresenter`（等待上限 `8000 ms`），扫描 `pilot.read.layout().nodes`，**仅接受**唯一的 `ItemName == "APドリンク"`、库存 `> 0` 且唯一可交互的 `ExecuteButtton`（注意游戏节点名原拼写为三个 `t`）；**绝不点击星石（ジュエル）、其他消耗品或重复歧义行**。
  4. 进入 `ActionPointRecoveryItemConsumeSheetPresenter`（等待上限 `8000 ms`）后读取 `pilot.read.ap_recovery_state()`，复核 `selected`、`sheetId`、`name == "APドリンク"`、`stock` 一致及非空 `itemId`，再调用 `ap.plan(q, required, limit)`。
  5. 若 `count > 0`：提交 `pilot.act.ap_recover_item({ expectedLayer, sheetId, itemId, recovery, ap, stock, quantity })`，在 `12000 ms` 内等待 `pilot.read.ap_recovery_state({ itemId = q.itemId })` **同时**确认 `after.stock == q.stock - count` 与 `after.ap == q.ap + count * q.recovery`（任一缺失即抛 `"未确认 AP 与饮料库存同时变化，未重试"`，绝不重放）；若 `count == 0` 则仅调用 `sheet_close` 关闭消费弹窗。
  6. 在 `8000 ms` 内关闭外层选择弹窗（最多一次）并核实已回到干净主页且 `pilot.read.account().ap >= required`。

#### 调用示例（`lib.ap`）

```lua
local ap = require("lib.ap")

-- 离线预演：检查现有报价是否够用且不溢出
local needed = ap.plan({ ap = 5, apMax = 100, stock = 8, recovery = 20 }, 20, 2)
-- needed == 1

-- 在线执行：仅在主页且非培育进行中调用，最多授权消耗 1 瓶
local used = ap.recover(20, 1)
```

---

### `lib.characters`

- **引入**：`local characters = require("lib.characters")`（源码：`scripts/lib/characters.lua`）
- **职责**：为脚本 `configSchema` 的 `select` 字段生成全新的角色下拉选项数组。
- **离线可用性**：完全离线、零依赖（不 `require("pilot")`），可在模块顶层加载期直接调用。

#### `require("lib.characters")(value, label)`

> **注意**：本模块直接返回一个**函数**而非表。每次调用都返回全新的数组，避免不同脚本增删选项时互相污染。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `value` | `string` | 必填 | 列表第 1 项（默认/空选择）的 `value`，如 `""` 或 `"auto"` |
| `label` | `string` | 必填 | 列表第 1 项的中文展示文本，如 `"请选择角色"`、`"不指定（沿用游戏默认）"` |

- **返回值**：`ConfigFieldOption[]` — 长度 15 的数组：第 1 项为 `{ value = value, label = label }`，后接固定顺序的 14 位角色：
  `hski`（花海 咲季）、`ttmr`（月村 手毬）、`fktn`（藤田 ことね）、`amao`（有村 麻央）、`kllj`（葛城 リーリヤ）、`kcna`（倉本 千奈）、`ssmk`（紫雲 清夏）、`shro`（篠澤 広）、`hrnm`（姫崎 莉波）、`hume`（花海 佑芽）、`jsna`（十王 星南）、`hmsz`（秦谷 美鈴）、`atbm`（雨夜 燕）、`hkne`（氷渡 香名江）。

#### 调用示例（`lib.characters`）

```lua
local characters = require("lib.characters")("", "请选择角色")
-- 因为每次调用返回独立新表，可安全插入脚本专属选项（如 tower.lua 的“全角色”）
table.insert(characters, 2, { value = "all", label = "全角色" })
```

---

### `lib.shop`

- **引入**：`local shop = require("lib.shop")`（源码：`scripts/lib/shop.lua`）
- **职责**：封装“请求提交 → 可选二次确认 → 业务到账核实”的通用交易结算器，以及礼包商店免费礼包的安全领取。
- **离线可用性**：全部仅在线可用。

#### `shop.settle(request, layer, guard, read_progress)`

对一笔已提交的商品或兑换请求执行确认与业务回执核对，未核实到账时立即抛错中止。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `request` | `ActionResult` | 必填 | 购买/兑换动作（如 `shop_buy_item`、`exchange_buy`）的返回结果 |
| `layer` | `string` | 必填 | 需要弹窗确认时允许确认的 Presenter 名（如 `"ShopProductConfirmSheetPresenter"`、`"ExchangeItemSheetPresenter"`） |
| `guard` | `table` | 必填 | 必须包含 `itemId`（用于错误消息），并作为守卫表传给 `dialog.wait_result` |
| `read_progress` | `fun(state: GameSnapshot): T?` | 必填 | 业务回执观测函数，重新读取商品/钱包状态并仅在确认到账时返回真值 |

- **返回值**：`T` — `read_progress` 核实通过的返回值。
- **安全约束与异常**：
  - 先断言 `ui.requested(request)`，否则抛出 `"商品 <itemId> 请求未送达：<message|status>"`。
  - 仅当 `request.status == "requested"` 时把 `layer` 传给 `dialog.wait_result` 作为 `confirm_layer`；当 `request.status == "completed"`（直发无需弹窗确认）时传 `nil`，**但无论哪种状态都必须通过 `read_progress` 完成新鲜业务核实**（固定超时 `15000 ms`）。
  - 核实失败时抛出 `"未能核实商品到账，停止采购：<itemId>（<reason>）"`。

#### `shop.claim_free_packs()`

导航至礼包商店（`shop_list`），领取所有经严格校验的免费礼包并逐个核实到账。

- **参数**：无
- **返回值**：`string[]`（经 `pilot.config.array()` 标记的数组）— 本次核实领取成功的礼包名称列表。
- **底层交互与安全约束**：
  - 调用 `nav.goto_screen("shop_list")`，在 `8000 ms` 内等待 `pilot.read.shop_list()` 返回 `source == "ShopList"` 且 `#items > 0`（否则抛 `"无法读取礼包商店"`）。
  - **严格免费判定**（防止 `price == 0` 的星石礼包误购）：必须同时满足 `isFree == true`、`price == 0`、`jewelCost == 0`、`unlocked == true`、`soldOut == false`、`not pending`、且 `id` 非空。
  - 仅以精确 `itemId` 提交 `pilot.act.shop_buy_item({ itemId = item.id, price = 0, freeOnly = true })`，通过 `shop.settle(..., "ShopProductConfirmSheetPresenter", guard, ...)` 核实对应礼包 `not pack.pending` 且（`pack.soldOut == true` 或 `pack.purchasedCount == item.purchasedCount + 1`）。

#### 调用示例（`lib.shop`）

```lua
local shop = require("lib.shop")

-- 领取礼包商店全部免费日/周礼包
local claimed = shop.claim_free_packs()
-- claimed 例如: { "デイリー無料パック" }
```

---

### `lib.exchange`

- **引入**：`local exchange = require("lib.exchange")`（源码：`scripts/lib/exchange.lua`）
- **职责**：负责每日兑换所与活动兑换所的离线购买规划、在线进入、分钱包余额保留以及逐笔报价与双指标回执核对。
- **离线可用性**：`plan` 完全离线可用（仅依赖 `pilot.config.array()`）；`open_daily`、`buy_daily`、`run` 仅在线可用（`run` 在未配置 `exchangeId` 或 `priority` 为空时会提前返回 `disabled`）。

#### `exchange.plan(snapshot, opts)`

根据兑换所商品快照与选项，在内存中按优先级和分货币余额生成确定性购买计划（不访问游戏、不修改输入、不写配置）。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `snapshot` | `ExchangeSnapshot` | 必填 | `pilot.read.exchange_items()` 返回值或离线 JSON 快照 |
| `opts` | `ExchangeOptions` | 必填 | 见下表 |
| `opts.exchangeId` | `string` | 必填 | 目标兑换所 ID，必须非空且与 `snapshot.exchangeId` 完全一致 |
| `opts.priority` | `string[]` | 必填 | 按优先级从高到低排列的商品精确 `id` 或**唯一**完整 `name` |
| `opts.reserve` | `integer?` | `0` | 每种货币至少保留的最低余额（非负整数） |
| `opts.buyUntilLimit` | `boolean?` | `false` | 为 `true` 时尽量按限额与余额买满；否则每项最多规划 1 份 |

- **返回值**：`{ itemId: string, name: string, price: integer, currencyId: string, quantity: integer }[]`（由 `pilot.config.array()` 构造，只包含 `quantity > 0` 的条目）。
- **核心校验与规划规则**：
  - **目录完整性校验**：`snapshot.status` 若存在必须为 `"completed"`；每条商品须有非空且唯一的 `id`、非负整数 `limit`/`exchangedCount`/`balance`、布尔 `soldOut`、非空 `currencyId`；未售罄商品的 `price` 必须为正整数（已售罄行允许无单价）；同一 `currencyId` 在各商品行上的 `balance` 必须一致。
  - **匹配与去重**：每项 `priority` 须非空白；优先匹配 `id`，其次匹配完整 `name`；若商品名不唯一则报错 `"商品名称不唯一，请使用 ID：<key>"`；未找到、已锁定（`unlocked == false`）、已售罄或已规划过的重复商品会被跳过。
  - **分货币独立扣减**：按 `currencyId` 独立维护余额，`available = (balances[currency] - reserve) // item.price`，绝不突破保留线。
  - **无限次商品防掏空**：当 `item.limit == 0` 时，单次规划数量上限固定为 `1`（即使 `buyUntilLimit == true`）。
  - **每日兑换所旧桥保护**：当 `snapshot.type == "daily"`、`buyUntilLimit == true` 且规划 `quantity > 1` 时，要求商品包含非负整数 `item.maxQuantity`（否则报错 `"请更新游戏桥并重启游戏后再按最大数量购买"`），并钳制为 `math.min(quantity, item.maxQuantity)`。

#### `exchange.open_daily()`

导航并进入每日兑换所，等待商品目录就绪且清理遮挡弹窗后返回最新快照。

- **参数**：无
- **返回值**：`ExchangeSnapshot`（`type == "daily"` 且 `#items > 0`）。
- **底层交互**：调用 `nav.ensure_ready()`（若在 `support_detail` 先调用 `nav.leave_support_detail()`）→ 调用 `pilot.act.exchange_enter({ type = "daily" })`（若返回 `status == "pending"` 则等待 `screenState == "ExchangeDailyList"` 后二次调用）→ `10000 ms` 内等待目录完整可读 → `dialog.dismiss_rewards()`。

#### `exchange.buy_daily(snapshot, ids, buy_until_limit)`

按给定商品顺序在每日兑换所执行购买并逐笔核实到账。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `snapshot` | `ExchangeSnapshot` | 必填 | `exchange.open_daily()` 返回的快照 |
| `ids` | `string[]` | 必填 | 按优先级排列的商品 ID 或唯一完整名称列表 |
| `buy_until_limit` | `boolean` | 必填 | 是否按最大数量一次买满；**非布尔值直接 `assert` 报错** `"按最大数量购买必须为布尔值"` |

- **返回值**：`string[]` — 核实到账的商品名称数组（若商品名为空则回退 `itemId`）；按单份展开计数（例如一次买 3 份会追加 3 次名称）。
- **执行与安全核对机制**（与 `exchange.run` 共享底层采购逻辑）：
  - **每日 vs 活动批量策略**：`type == "daily"` 每种商品按规划数量一次提交（受 `maxQuantity` 约束）；`type == "event"` 即使开启 `buyUntilLimit`，也**逐份（`quantity = 1`）**重新核价并结算，避免阶梯单价商品误买。
  - **提交前现价复核**：每次调用 `pilot.act.exchange_buy(guard)` 前重新查表校验 `name`、`currencyId`、`price`、`limit`、`soldOut == false`、`unlocked ~= false`、`exchangedCount` 连续性、`maxQuantity`（批量时）与 `balance - cost >= reserve`，并确认前台 `not loading and not layersActive`。
  - **防错报价与双指标回执**：`guard = { itemId, exchangeId, price, quantity, currencyId, reserve }` 同时传给 `pilot.act.exchange_buy` 与 `shop.settle(..., "ExchangeItemSheetPresenter", guard, ...)`；回执核对要求重新读取到的快照保持相同 `type`、`exchangeId`、商品名称和货币，且**同时满足** `after.exchangedCount == item.exchangedCount + quantity` 与 `after.balance == item.balance - cost`。任一不符立即报错停机且不重试。

#### `exchange.run(opts)`

活动兑换所一站式入口：自动进入指定活动兑换所、规划并逐份核价购买。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `opts` | `ExchangeOptions` | 必填 | 包含 `exchangeId`, `priority`, 可选 `reserve`（默认 `0`）, `buyUntilLimit`（默认 `false`） |

- **返回值**：`{ status: "disabled"|"completed", exchangeId?: string, boughtCount: integer, bought: string[] }`
  - 若 `opts.exchangeId` 为空/纯空白，或 `opts.priority` 不是表或为空表：打印日志并返回 `{ status = "disabled", boughtCount = 0, bought = pilot.config.array() }`，**不执行任何游戏操作**。
  - 否则先进入目标活动兑换所（支持 `pending` 两步进入：先等待 `screenState == "ExchangeItemSelect"` 再选择 `exchangeId`），完成全部采购后返回 `{ status = "completed", exchangeId = opts.exchangeId, boughtCount = #bought, bought = bought }`。

#### 调用示例（`lib.exchange`）

```lua
local exchange = require("lib.exchange")

-- 1. 在线活动兑换（完整配置化模板见下文 Cookbook 模式 A）
local out = exchange.run({
  exchangeId = "event_winter_2026",
  priority = { "ticket_ssr", "ノート", "drink_ap" },
  reserve = 20,
  buyUntilLimit = true,
})

-- 2. 在线每日兑换（如 scripts/daily/shop.lua）
local snapshot = exchange.open_daily()
local bought = exchange.buy_daily(snapshot, { "daily_item_01", "daily_item_02" }, true)
```

---

### `lib.mission`

- **引入**：`local mission = require("lib.mission")`（源码：`scripts/lib/mission.lua`）
- **职责**：统计任务可领奖数量、判定某项日常任务是否已达成，以及切换页签并领取奖励。
- **离线可用性**：全部仅在线可用。

#### `mission.count_receivable(category?)`

统计指定任务分类下当前可领奖（`receivable == true`）的任务条目数。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `category` | `string?` | `nil` | 任务分类，如 `"Daily"`、`"Weekly"`；透传给 `pilot.read.mission_list({ category = category })` |

- **返回值**：`integer`

#### `mission.daily_done(matches)`

检查日常任务列表中是否存在已达成（可领奖或已领奖）且满足自定义匹配条件的条目。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `matches` | `fun(mission: table): boolean` | 必填 | 匹配函数，检查 `mission.id` / `mission.title` 等字段 |

- **返回值**：`boolean` — 存在 `(mission.receivable or mission.received) and matches(mission)` 时返回 `true`，否则返回 `false`。
- **异常**：调用 `pilot.read.mission_list({ category = "Daily" }).items`；若列表为空，触发 `assert(#items > 0, "Cannot verify daily mission status")`，避免数据未就绪时误判未完成。

#### `mission.receive(category, label)`

在任务界面切换到指定分类页签，提交一键领奖，并核实可领奖数量确实下降。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `category` | `"Daily"\|"Weekly"` | 必填 | 目标任务分类 |
| `label` | `string` | 必填 | 游戏内对应页签的可见文案（日常为 `"デイリー"`，周常为 `"ウィークリー"`） |

- **返回值**：`boolean` — 目标分类本就无可领奖条目，或提交后在 `12000 ms` 内成功核实 `count_receivable(category) < before` 时返回 `true`；无法切换页签、提交被拒、超时或遇未知弹窗时返回 `false`（取消信号仍会向上抛出）。
- **底层交互与安全约束**：
  - 领奖按钮由各页签共用：若当前不在 `screen == "mission"` 或 `activeCategory ~= category`，先在 `4000 ms` 内扫描 `layout().nodes` 查找路径包含 `"CampusSimpleTabButtonGroup"` 且 `text == label` 的激活节点并点击切换（`click` 返回 `unavailable` 时回退 `invoke_callback`），再等待至多 `5000 ms` 确认 `activeCategory == category`。
  - 提交 `pilot.act.mission_receive({ category = category })`（桥接端校验当前选中页签与 `category` 一致），再调用 `dialog.wait_result(..., 12000)` 自动清理任务回执弹窗并核实可领数量减少。

#### 调用示例（`lib.mission`）

```lua
local mission = require("lib.mission")
local nav = require("lib.nav")

-- 判断今日支援卡强化日常是否已完成（跳过重复操作）
local done = mission.daily_done(function(m)
  return m.title and m.title:find("サポート", 1, true) and m.title:find("強化", 1, true)
end)

-- 前往任务页领取日常与周常奖励
nav.goto_screen("mission")
if mission.count_receivable("Daily") > 0 then
  mission.receive("Daily", "デイリー")
end
if mission.count_receivable("Weekly") > 0 then
  mission.receive("Weekly", "ウィークリー")
end
```

---

### `lib.solver_effort`

- **引入**：`local effort = require("lib.solver_effort")`（源码：`scripts/lib/solver_effort.lua`）
- **职责**：统一管理 Open-GNRPA 实时考试与离线桌面预览的思考强度（`solverEffort`）和自定义固定预算（`solverBudgetMs`）配置 Schema、参数优先级解析与本机耗时估算。
- **离线可用性**：**全部导出项均可在离线环境调用**（模块顶层无 `require("pilot")`；仅 `preview` 内部调用离线共享的 `pilot.solver.effort_estimate`，只读本地 `open-gnrpa-calibration.json`，不连游戏、不写配置）。

#### 导出常量：`effort.preference` 与 `effort.budget`

两个标准的 `ConfigFieldSchema` 表，可直接放进脚本的 `configSchema` 中自动生成表单项：

- **`effort.preference`**：
  - `key = "solverEffort"`，`label = "思考强度"`，`type = "select"`，`section = "考试求解器"`，`default = "auto"`
  - `options`：`auto`（自动）、`fast`（快速）、`balanced`（均衡）、`deep`（深入）、`max`（极致）
- **`effort.budget`**：
  - `key = "solverBudgetMs"`，`label = "自定义求解时间（毫秒）"`，`type = "integer"`，`section = "考试求解器"`
  - `default = 0`，`min = 0`，`max = 30000`，`step = 1`
  - `description = "0 表示按思考强度调整。设置 50 至 30000 毫秒可固定每次规划的时间预算。"`

#### `effort.resolve_phase(value, phase)`

将偏好档位（含 `"auto"`）解析为指定考试阶段的具体 `SolverEffort`。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `value` | `"auto"\|SolverEffort\|nil` | `"auto"` | 偏好思考强度；非法值抛 `"无效的思考强度：<value>"` |
| `phase` | `"lesson"\|"midterm"\|"final"\|"tower"` | 必填 | 考试阶段；非法值抛 `"未知考试阶段：<phase>"` |

- **返回值**：`SolverEffort`（`"fast"` | `"balanced"` | `"deep"` | `"max"`）
  - 当 `value` 为 `"auto"` 或 `nil` 时按阶段映射：`lesson → "fast"`、`midterm → "balanced"`、`final → "deep"`、`tower → "deep"`。
  - 手动指定四档之一时原样返回。

#### `effort.resolve(cfg, args?)`

合并已加载配置与单次运行参数，校验并返回最终的思考强度与固定时间预算（绝不修改 `cfg` 或 `args`）。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `cfg` | `table` | 必填 | 已合并的配置表（读取 `cfg.solverEffort` 与 `cfg.solverBudgetMs`） |
| `args` | `table?` | `{}` | 单次运行的 `ctx.args` 覆盖表 |

- **返回值**：`("auto"|SolverEffort), integer` — 已校验的思考强度偏好与预算毫秒数（`0` 或 `50..30000` 的整数）。
- **合并优先级与异常**：
  1. 若本次显式传入 `args.solverEffort ~= nil`，会覆盖思考强度并**清空已保存的固定预算**（避免旧配置里的正数 `solverBudgetMs` 压过本次指定的档位）。
  2. 若同次运行还显式传入了 `args.solverBudgetMs ~= nil`，则以 `args.solverBudgetMs` 为准（即同轮同时传 `solverEffort` 与正数 `solverBudgetMs` 时，固定时间优先；传 `0` 则恢复按档位校准）。
  3. 预算缺省为 `0`；若不为 `0` 且不在 `50..30000` 的整数区间，抛 `"自定义求解时间须为 0 或 50 至 30000 的整数"`。

#### `effort.options(cfg, phase, args?)`

生成可直接传给 `pilot.solver.exam_session_step(examState, opts)` 的 `LiveExamOptions` 表。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `cfg` | `table` | 必填 | 配置表 |
| `phase` | `"lesson"\|"midterm"\|"final"\|"tower"` | 必填 | 当前考试阶段 |
| `args` | `table?` | `{}` | 单次运行参数覆盖 |

- **返回值**：`LiveExamOptions`
  - 当 `resolve(cfg, args)` 得到的 `ms > 0`（固定预算模式）：
    `{ mode = "open-gnrpa", budgetMs = ms }`（不设置 `effort` / `effortPhase`）
  - 当 `ms == 0`（思考强度校准模式）：
    `{ mode = "open-gnrpa", effort = effort.resolve_phase(choice, phase), effortPhase = phase, budgetMs = (phase == "tower" and 1500 or 350) }`
    > 此处 `budgetMs` 仅作为盲搜降级（blind fallback）保底预算；主 Open-GNRPA 搜索依据 `effort` 与 `effortPhase` 采用本机校准时间。

#### `effort.preview(snapshot)`

按场景批量查询本机校准后的预计规划耗时，供桌面端与离线 CLI 预览使用。

| 参数 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `snapshot` | `table` | 必填 | 预览输入表 |
| `snapshot.scope` | `"produce"\|"tower"` | 必填 | `"produce"` 展开为 `{"lesson", "midterm", "final"}`；`"tower"` 展开为 `{"tower"}`；其余值抛 `"未知求解场景：<scope>"` |
| `snapshot.solverEffort` | `"auto"\|SolverEffort\|nil` | `"auto"` | 待预览的思考强度 |

- **返回值**：`EffortEstimate[]` — 每项来自 `pilot.solver.effort_estimate({ effort = ..., effortPhase = ... })`，包含 `phase`, `effort`, `threads`, `budgetMs`, `targetSteps`, `samples`（尚无本机校准样本时 `samples == 0`）。

#### 调用示例（`lib.solver_effort`）

```lua
local pilot = require("pilot")
local effort = require("lib.solver_effort")

-- 1. 直接嵌入 configSchema
local M = {
  id = "events.my_exam",
  name = "示例考试任务",
  configSchema = {
    effort.preference,
    effort.budget,
  },
}

-- 2. 在线组装 exam_session_step 选项（同时兼容单次 --args 覆盖）
function M.run(ctx)
  local args = ctx and ctx.args or {}
  local cfg = pilot.config.from_schema(M.id, M.configSchema, args)
  local solve_opts = effort.options(cfg, "tower", args)
  solve_opts.useDrinks = false
  local decision = pilot.solver.exam_session_step(pilot.read.exam_state(), solve_opts)
  return decision
end
```

---

## 脚本开发实战模式（Cookbook）

### 模式 A：新增一个常规活动兑换所脚本

一个仅使用现有游戏能力的活动兑换脚本，只需在 `scripts/events/` 下新增**单个 Lua 模块**，无需改动 Rust、C# 或 React：

- **模块加载期零副作用**：脚本发现阶段会在离线沙箱里加载模块，顶层不得调用 `pilot.read.*`/`pilot.act.*`、不得写配置或执行任务。
- **配置优先级固定**：使用 `pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)` 读取配置，自动遵循「单次 `ctx.args` > 已保存配置 > Schema 默认值」，且单次覆盖绝不会持久化写入磁盘。
- **运行前校验消费边界**：即使桌面表单已通过 `min`/`max` 限制输入，脚本在调用操作前仍须显式校验 `reserve` 等参数，防止 CLI 传入非法值。
- **不写入一键日常**：除非明确要求，不要将限时活动加入 `scripts/daily/run_all.lua`。

```lua
-- scripts/events/winter_exchange.lua
local pilot = require("pilot")
local exchange = require("lib.exchange")

local M = {
  id = "events.winter_exchange",
  name = "冬季活动兑换所",
  description = "按自定义优先级和货币保留量自动兑换活动商店商品。",
  configSchema = {
    {
      key = "exchangeId",
      label = "活动兑换所 ID",
      type = "string",
      section = "活动目标",
      description = "在游戏检查器读取 exchange_items 获取准确的 exchangeId。",
      placeholder = "例如：event_winter_2026",
      default = "",
    },
    {
      key = "priority",
      label = "兑换优先级（精确商品 ID 或唯一全名）",
      type = "string_list",
      section = "购买策略",
      description = "按从上到下的顺序扣除对应货币；重名商品必须使用商品 ID。",
      placeholder = "输入商品 ID 或完整名称后回车…",
      default = {},
    },
    {
      key = "reserve",
      label = "每种货币最低保留数量",
      type = "integer",
      section = "购买策略",
      default = 0,
      min = 0,
      step = 1,
    },
    {
      key = "buyUntilLimit",
      label = "按限额买满（无限次商品仍最多买 1 份）",
      type = "boolean",
      section = "购买策略",
      default = true,
    },
  },
}

--- 计划与执行分离：纯函数，供离线预览与单元测试复用。
---@param snapshot ExchangeSnapshot
---@param cfg table
function M.plan(snapshot, cfg)
  local reserve = type(cfg.reserve) == "number" and math.tointeger(cfg.reserve)
  assert(reserve and reserve >= 0, "保留数量必须为非负整数")
  return exchange.plan(snapshot, {
    exchangeId = cfg.exchangeId,
    priority = cfg.priority,
    reserve = reserve,
    buyUntilLimit = cfg.buyUntilLimit == true,
  })
end

function M.run(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
  local reserve = type(cfg.reserve) == "number" and math.tointeger(cfg.reserve)
  assert(reserve and reserve >= 0, "保留数量必须为非负整数")
  return exchange.run({
    exchangeId = cfg.exchangeId,
    priority = cfg.priority,
    reserve = reserve,
    buyUntilLimit = cfg.buyUntilLimit == true,
  })
end

return M
```

### 模式 B：计划与执行分离 + `gkpilot eval --snapshot` 离线调试验证

把决策逻辑拆成接收 `(snapshot, opts)` 返回数据的纯函数（例如 `lib.exchange.plan`、`daily/run_all.lua` 的 `plan`、`events/tower.lua` 的 `plan`/`predict`、`scripts/produce/preview.lua`），就可以完全不启动游戏、不消耗资源、不改动配置文件地迭代策略。

#### 离线沙箱能力边界

使用 `gkpilot eval '<code>' --snapshot <file.json>` 时，CLI 会直接在本地创建受限的离线 Lua 5.4 VM（不会附着 GUI，也不连接游戏桥，且与 `--confirm-danger` 互斥）：

- **可用**：全局变量 `snapshot`（解析自 JSON 文件）、`require("lib.*")` / 任意 `scripts/` 下模块、`pilot.config` 的只读接口（`load`、`from_schema`、`read`、`exists`、`list`、`array`，其中 `load`/`from_schema` 以只读模式合并、不落盘）、`pilot.log` / `pilot.warn`、`pilot.time.now_local` / `monotonic_ms`，以及 3 个共享离线求解器（`pilot.solver.effort_estimate`、`contest_simulate`、`evaluate_memory_loadouts`）。
- **禁用**：`pilot.state`、`pilot.read`、`pilot.act`、`pilot.wait`、`pilot.nav`、`pilot.call`、`pilot.recover`、`pilot.handoff`、`pilot.sleep`、`pilot.config.save`/`patch`/`delete`，以及 `io`、`os`、`dofile`、`loadfile`。

#### 采集快照与离线调试示例

```powershell
# 1. 在线采集一次活动兑换所商品快照（只读，不消费；也可用桌面端“游戏检查器”保存）
.\target\release\gkpilot.exe call exchange_items | Set-Content -Encoding utf8 exchange_raw.json
# 若使用 `gkpilot call` 输出，需取出其中的 `.data` 对象作为 ExchangeSnapshot；
# 或直接通过 eval 打印纯结果：
.\target\release\gkpilot.exe eval 'return pilot.read.exchange_items()'

# 2. 离线预览活动兑换计划（零游戏连接、零配置写入）
.\target\release\gkpilot.exe eval `
  'return require("lib.exchange").plan(snapshot, {exchangeId="winter", priority={"ticket", "note"}, reserve=20, buyUntilLimit=true})' `
  --snapshot .\exchange.json

# 3. 离线预览 Open-GNRPA 考试思考强度预计耗时
# effort.json 内容示例：{"scope":"produce","solverEffort":"auto"}（爬塔使用 "tower"）
.\target\release\gkpilot.exe eval `
  'return require("lib.solver_effort").preview(snapshot)' `
  --snapshot .\effort.json

# 4. 离线评估已采集的培育日程与饮料评分（复用 scripts/produce/preview.lua）
.\target\release\gkpilot.exe eval `
  'return require("produce.preview")(snapshot)' `
  --snapshot .\produce_capture.json
```

### 模式 C：LuaLS 类型标注与本地确定性测试

#### 1. `scripts/types/pilot.lua` 与编辑器补全

仓库内置的 [scripts/types/pilot.lua](../../scripts/types/pilot.lua) 是标准 EmmyLua / LuaLS `---@meta` 类型声明文件，定义了全局 `pilot`（`PilotApi`）、离线 `snapshot` 以及全部核心 DTO（`GameSnapshot`、`ActionResult`、`LayoutNode`、`ExchangeSnapshot`、`ExchangeOptions`、`ExchangeQuote`、`PvpSnapshot`、`TowerSnapshot`、`EffortEstimate`、`LiveExamOptions`、`ConfigFieldSchema` 等）。

若本地使用 VS Code / Neovim 的 Lua Language Server（`sumneko.lua`），可在编辑器设置中（或未提交的本地 `.luarc.json` 中，注意勿将本地个人编辑器配置提交进仓库）指定 Lua 5.4 运行时与脚本路径：

```json
{
  "$schema": "https://raw.githubusercontent.com/LuaLS/vscode-lua/master/setting/schema.json",
  "runtime.version": "Lua 5.4",
  "runtime.path": [
    "scripts/?.lua",
    "scripts/?/init.lua"
  ],
  "workspace.library": [
    "scripts/types"
  ]
}
```

在自定义脚本中结合 `---@param` / `---@return` / `---@type` 标注即可获得完整的字段补全与静态类型检查：

```lua
local pilot = require("pilot")
local exchange = require("lib.exchange")

---@param snap ExchangeSnapshot
---@param opts ExchangeOptions
---@return { itemId: string, name: string, price: integer, currencyId: string, quantity: integer }[]
local function preview_order(snap, opts)
  return exchange.plan(snap, opts)
end
```

> 修改桥接或运行时契约时，须按 `AGENTS.md` 同步更新 `scripts/types/pilot.lua`，保持类型定义与真实宿主 API 一致。

#### 2. 本地确定性测试命令

`crates/pilot-lua/tests/` 使用嵌入式 Lua 5.4 VM、虚拟单调时钟（替换 `pilot.time.monotonic_ms` 与 `pilot.wait.change`）和确定性状态机来验证真实的 `scripts/` 代码，无需连接游戏即可覆盖限额变化、目标漂移、未知弹窗、延迟回执、禁止重复提交以及取消传播等关键边界条件：

```powershell
# 运行全部 Lua 集成测试
cargo test -p pilot-lua

# 按主题定向运行单个测试套件
cargo test -p pilot-lua --test exchange              # lib.exchange / lib.shop / daily.shop
cargo test -p pilot-lua --test daily                 # lib.nav / lib.dialog / lib.mission / daily.*
cargo test -p pilot-lua --test ap_recovery           # lib.ap 报价、双重回执与取消传播
cargo test -p pilot-lua --test solver_effort         # lib.solver_effort 离线预览与预算覆盖优先级
cargo test -p pilot-lua --test contest               # daily.contest 模拟、校验与未归属保护
cargo test -p pilot-lua --test tower                 # events.tower 计划、预测、弃考与结算恢复
cargo test -p pilot-lua --test produce_formation     # 培育开局编成与回忆卡求解器
cargo test -p pilot-lua --test produce_card_rewards  # 培育选卡奖励与重抽
cargo test -p pilot-lua --test produce_observations  # 培育轨迹与观测记录
cargo test -p pilot-lua --test produce_capture       # 培育快照采集
cargo test -p pilot-lua --test native_deck           # 原生 deck 求解器联动
```

编写新场景测试时，推荐遵循 `crates/pilot-lua/tests/exchange.rs` 与 `daily.rs` 的模式：
1. 在测试内用递增虚拟时钟 `now` 替身 `pilot.time.monotonic_ms` 和 `pilot.wait.change(ms)`，既能在毫秒级跑完 15 秒超时场景，又能用 `assert(now < 60000)` 捕获死循环。
2. 直接 `require("lib.exchange")` 或目标任务模块，而不是复制业务逻辑。
3. 显式覆盖以下故障注入：价格/限额/货币突变、未知前台弹窗、仅单边变更的半成品回执、动作返回 `blocked`/`unavailable`、以及中途抛 `cancelled` 时的取消传播，断言消费动作**不会被重复提交**。
