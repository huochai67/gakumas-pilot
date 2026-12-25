# gakumas-pilot Lua 5.4 脚本与运行时文档

`gakumas-pilot` 内嵌基于 `mlua` 的 **Lua 5.4 异步协程运行时**，架设在 Rust 单核引擎（`pilot-core`）与 BepInEx 6 游戏桥（`GakumasPilotBridge.dll`，协议 v2）之上。脚本负责活动规则、采购策略、日程与流程编排；底层状态归约、安全护栏（`SafetyGuard`）、取消传播、轨迹记录与原生求解器由 Rust 引擎统一提供。

新增常规活动或日常策略只需编写一个 `.lua` 模块，无需修改 Rust、C# 或前端代码。

---

## 文档导航

| 文档 | 内容范围 |
| --- | --- |
| [总览与核心运行时（本页）](./README.md) | 目录布局、热重载与模块规范、`configSchema` 与 `pilot.config.*`、核心运行时 API（`pilot.*` / `pilot.time.*` / `pilot.wait.*` / `pilot.nav.*`）及安全/投递模型概览 |
| [只读桥接接口与快照模型](./read-api.md) | 全部 35 个 `pilot.read.*` 方法签名与返回结构、`GameSnapshot` 字段、状态归约规则与 `BridgeEvent` 推送事件模型 |
| [操作桥接接口与安全护栏](./act-api.md) | 全部 52 个 `pilot.act.*` 方法参数与校验契约、`expectedLayer` / 报价核对、`SafetyGuard` 细则与投递边界处理 |
| [原生求解器接口](./solver-api.md) | 全部 `pilot.solver.*` 接口（考试 Open-GNRPA / Seedlock、牌组决策、回忆卡编成、竞技场模拟与思考强度估算） |
| [内置工具库与开发实战](./stdlib.md) | `scripts/lib/*.lua` 全部 10 个内置工具库 API 参考、活动脚本模板、离线规划测试与 LuaLS 编辑器配置 |

---

## Lua 5.4 运行模式与模块规范

### 1. 脚本目录布局与热重载

工作区默认脚本根目录为 `scripts/`（可在 `pilot.toml` 中通过 `scripts_dir` 配置）：

| 目录 | 定位 | `list_scripts` 可见 | `discover_manifests` 任务发现 |
| --- | --- | :---: | :---: |
| `scripts/daily/` | 日常自动化任务（如 `daily/run_all.lua`、`daily/shop.lua`、`daily/gifts.lua`） | 是 | 是（须导出 `run` 函数） |
| `scripts/events/` | 活动与独立玩法任务（如 `events/tower.lua`；限时活动默认不加入 `daily/run_all.lua`） | 是 | 是（须导出 `run` 函数） |
| `scripts/produce/` | 培育闭环、日程规划、结算与离线预览（如 `produce/run_produce.lua`、`produce/preview.lua`） | 是 | 是（须导出 `run` 函数） |
| `scripts/lib/` | 可复用标准工具库（`nav`、`ui`、`dialog`、`shop`、`exchange` 等），供任务脚本 `require` | 是（可在 Lua 策略台编辑） | 否（自动跳过） |
| `scripts/types/` | EmmyLua / LuaLS 类型定义（`scripts/types/pilot.lua`） | 否（自动跳过） | 否（自动跳过） |

**热重载与模块解析机制**：

- **每次执行重建独立 VM**：`LuaRunner` 在每次 `run_script`、`eval_snippet`、`eval_task` 或 `eval_offline` 时都会新建全新 Lua 5.4 虚拟机。编辑保存任意 `.lua` 文件（包括被 `require` 的 `scripts/lib/` 辅助模块）后，下一次运行立即生效，无需重启游戏或重新编译。
- **文件监听**：桌面端通过 `ScriptWatcher`（`notify::RecommendedWatcher`）递归监听 `scripts/` 下的 `*.lua` 变更（忽略纯读取事件），变更后向前端广播 `pilot://scripts-changed` 自动刷新脚本列表与任务清单（Manifest）。
- **`package.path` 与 `pilot` 加载**：运行时在 Lua 原有 `package.path` 前追加：
  ```text
  <scripts_dir>/?.lua;<scripts_dir>/?/init.lua;
  ```
  因此 `require("lib.nav")` 解析到 `scripts/lib/nav.lua`，`require("produce.planner")` 解析到 `scripts/produce/planner.lua`。内置核心模块 `pilot` 同时注入到 `package.loaded.pilot` 与全局变量 `pilot`，脚本推荐在顶部显式声明 `local pilot = require("pilot")`（便于获得类型补全）。
- **脚本路径解析**：运行脚本时依次尝试：① 已存在的绝对路径；② `<scripts_dir>/<path>`；③ `<scripts_dir>/<path>.lua`（如 `daily/shop` 与 `daily/shop.lua` 等价）。

### 2. 模块导出契约与 `ctx` 上下文

一个可被任务清单发现并由桌面端或 `gkpilot run` 执行的脚本应返回一个 Lua table：

| 导出字段 | 类型 | 是否必填 | 说明 |
| --- | --- | :---: | --- |
| `id` | `string` | 推荐必填 | 稳定的点分任务 ID（如 `"events.winter_shop"`）。缺省或为空串时，回退为去掉 `.lua` 且 `/` 替换为 `.` 的相对路径。 |
| `name` | `string` | 推荐必填 | 面向用户的中文展示名称。缺省时回退为有效 `id`。 |
| `description` | `string?` | 可选 | 任务简介，显示在清单或配置视图中。 |
| `configNamespace` | `string?` | 可选 | 持久化配置命名空间（对应 `config/<namespace>.json`）。缺省等于有效 `id`（例如 `scripts/produce/run_produce.lua` 显式设为 `"produce.run"`）。 |
| `configSchema` | `ConfigFieldSchema[]?` | 可选 | 声明式参数表，用于桌面端自动生成配置表单并提取归一化默认值。 |
| `run` | `fun(ctx): any` | 必填（任务模块） | 任务入口函数。若脚本未返回 table 或缺少 `run` 函数，`discover_manifests()` 会忽略该文件；直接通过 `run_script` 执行无 `run` 函数的脚本时，将直接返回 chunk 自身的求值结果。 |

> [!NOTE]
> 桌面端不再读取脚本导出的 `ui` 字段；商店、竞技场、偶像之路与培育面板均由前端原生视图直接读取同一份 Manifest 与配置。

**`run(ctx)` 参数 `ctx` 的完整字段**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `ctx.args` | `table` | 本次运行传入的 JSON 参数对象（CLI `--args` 默认 `"{}"`，桌面端缺省 `{}`）。作为瞬态覆盖传给 `pilot.config.from_schema` 或按需解析，**绝不持久化**。 |
| `ctx.script` | `string` | 标准化为 `/` 分隔的脚本相对路径（如 `"daily/shop.lua"`；若运行的是 `scripts/` 外的绝对路径则为该路径）。由 `daily/run_all.lua` 组合调用子任务时传入模块名（如 `"daily.shop"`）。 |

**返回值与 CLI 退出码**：每次执行返回 `LuaRunOutput`（`{ script: string, logs: string[], result: any }`）。若任务返回的 `result` 是 table 且包含 `ok = false`，`gkpilot run` 会将其视为未完成并返回非零退出码（`result.requiresHandoff == true` 时错误码为 `HANDOFF_REQUIRED`，否则为 `TASK_FAILED`），同时保留完整 `data` 负载。

最小任务模块示例（参考 `scripts/daily/gifts.lua`）：

```lua
local pilot = require("pilot")
local dialog = require("lib.dialog")
local nav = require("lib.nav")
local ui = require("lib.ui")

return {
  id = "daily.gifts",
  name = "领取礼物箱",
  run = function(_ctx)
    nav.goto_screen("present")
    local items = pilot.read.gift_list().items
    if #items == 0 then return { received = 0 } end
    local res = pilot.act.gift_receive({})
    -- 仅凭 requested 不能认定成功，必须重新核对礼物列表变化
    local received = ui.requested(res) and dialog.wait_result(function(st)
      if st.screen ~= "present" then return nil end
      local now = #pilot.read.gift_list().items
      if now < #items then return #items - now end
    end)
    return { received = received or 0, detail = res }
  end,
}
```

### 3. 离线发现约束

`discover_manifests()`（由 `gkpilot manifests` 与桌面端脚本扫描调用）会在**受限离线沙箱**中**同步**执行每个脚本的顶层代码来读取 `id`、`name`、`configSchema` 等元数据。因此必须遵守：

- **模块加载阶段零副作用**：顶层代码（包括所有被 `require` 的辅助模块）严禁发起游戏读写/操作、严禁写配置、严禁执行任务或调用异步 API。
- **受限标准库**：沙箱仅开放 `table`、`string`、`math`、`utf8`、`coroutine`、`package` 六个标准库（**无 `io`、`os`、`debug`**），且显式将全局 `dofile` 与 `loadfile` 置为 `nil`。
- **受限 `pilot` 模块**：发现阶段仅暴露 `pilot.config`（只读子集，无落盘回填）、`pilot.log`、`pilot.warn`、`pilot.time`，**不提供** `pilot.solver`、`snapshot` 及任何在线桥接接口。若加载失败，该脚本会被记录警告并从任务清单中跳过。

### 4. 在线与离线运行模式对比（`gkpilot run` / `gkpilot eval` / 桌面端）

`gkpilot` CLI 默认自动探测本地桌面端控制口（`127.0.0.1:18771`）并附着复用会话以避免并发抢占；传入 `--direct` 可强制无头直连游戏桥（`127.0.0.1:18770`）。`gkpilot manifests`、`gkpilot config` 与 `gkpilot eval --snapshot` 始终在本地离线执行，不附着 GUI 也不连接游戏桥。

| 维度 | 在线任务运行 (`gkpilot run` / GUI 运行任务) | 在线求值 (`gkpilot eval` / GUI 策略台在线) | 离线求值 (`gkpilot eval --snapshot <file>` / GUI 离线模式) | 静态发现 (`gkpilot manifests` / GUI 扫描) |
| --- | --- | --- | --- | --- |
| 连接游戏桥 | 是 | 是 | **否** | **否** |
| Lua 标准库 | 完整 Lua 5.4 安全标准库 | 完整 Lua 5.4 安全标准库 | 受限（仅 `table`/`string`/`math`/`utf8`/`coroutine`/`package`，无 `dofile`/`loadfile`） | 同离线求值 |
| 自动调用 `M.run(ctx)` | **是**（若返回含 `run` 函数的 table） | **否**（直接返回片段/文件求值结果） | **否** | **否**（仅同步提取元数据） |
| 裸表达式语法支持 | 否（按完整脚本加载） | 是（优先编译 `return (<code>\n)` 保留行号，失败回退语句块，绝不重执行） | 是（`eval_async`） | 否 |
| 全局 `snapshot` | 无 | 无 | **有**（来自 `--snapshot` JSON 文件或策略台快照） | 无 |
| `pilot.config` 可写性 | 可读写 + 自动落盘/回填默认值 | 可读写 + 自动落盘/回填默认值 | **只读**（无 `save`/`patch`/`delete`，不自动写盘） | **只读** |
| `pilot.read`/`act`/`nav`/`wait`/`state` | 可用 | 可用 | 不可用（`nil`） | 不可用（`nil`） |
| `pilot.solver` | 全部 11 个方法 | 全部 11 个方法 | 仅 3 个纯离线方法（`effort_estimate`、`contest_simulate`、`evaluate_memory_loadouts`） | 不可用（`nil`） |
| 危险操作授权 | CLI `--confirm-danger`；GUI 支持整次授权或仅 `tower_retire` 窄授权 | CLI `--confirm-danger`；GUI 支持 `confirmDanger` | 不可用（CLI 中 `--snapshot` 与 `--confirm-danger` 互斥） | 不适用 |
| 轨迹 `runId` | 每次轮转新 `runId`（`begin_task`） | 无头直连不轮转（`begin_local_task`）；附着 GUI / 桌面端独立轮转（`begin_task`） | 不轮转；调用离线异步求解器时绑定本地取消守卫 | 无 |

常用 CLI 命令速查：

```powershell
# 查看已发现的任务清单与 schema
.\target\release\gkpilot.exe manifests

# 运行脚本并传入本次瞬态参数（不改写已保存配置）
.\target\release\gkpilot.exe run events/tower.lua --args '{"characterId":"hski","maxFloors":1,"autoRetire":false}'

# 为整次可信脚本运行授予危险操作确认（例如允许爬塔自动弃考）
.\target\release\gkpilot.exe run events/tower.lua --args '{"characterId":"hski","autoRetire":true}' --confirm-danger

# 在线调试单段表达式（无需连写 return）
.\target\release\gkpilot.exe eval 'pilot.read.daily_state()'

# 离线策略预览（不连游戏、不写配置，snapshot 为解析后的 JSON 表）
.\target\release\gkpilot.exe eval 'return require("lib.exchange").plan(snapshot, {exchangeId="winter", priority={"ticket"}, reserve=20})' --snapshot .\exchange.json
```

> [!TIP]
> 在桌面端 Lua 策略台中，「执行选段」仅运行当前选中的代码；未选中时「执行全文」会求值整个文件，但**不会**自动调用导出的 `run(ctx)`。若要执行完整任务，请点击「运行任务」或使用 `gkpilot run`。

### 5. 计划与执行分离及 LuaLS 类型提示

- **计划与执行分离**：推荐将决策逻辑独立为纯函数（如 `M.plan(snapshot, opts)`，参见 `scripts/lib/exchange.lua`、`scripts/daily/run_all.lua`、`scripts/events/tower.lua`、`scripts/produce/preview.lua`）。规划函数仅读取传入快照与配置并返回纯数据，不调用游戏、不写配置，便于通过 `gkpilot eval --snapshot` 离线验证及在 `cargo test -p pilot-lua` 中编写确定性单元测试。
- **LuaLS 类型提示**：`scripts/types/pilot.lua` 维护了完整的 EmmyLua / LuaLS `---@meta` 标注。在 VS Code 等编辑器中启用 Lua Language Server 并将 `scripts/types` 纳入 `workspace.library`（或打开本仓库根目录），配合 `local pilot = require("pilot")` 即可获得完整的补全与类型检查。详细配置与测试命令见 [`./stdlib.md`](./stdlib.md)。

---

## `configSchema` 规范与配置系统 (`pilot.config.*`)

### 1. 存储位置与命名空间规则

每个命名空间的配置独立保存在 `<config_dir>/<namespace>.json`（默认 `config/<namespace>.json`），与引擎主配置 `pilot.toml` 隔离：

- **命名空间校验（`validate_namespace`）**：
  - 长度必须在 `1..=64` 之间；
  - 仅允许 ASCII 字母、数字及 `.`、`_`、`-`（`[a-zA-Z0-9._-]`）；
  - 禁止以 `.` 开头或结尾，禁止包含连续点号 `..`（防止路径穿越与隐藏文件）。
- **原子写入与大小上限**：单个命名空间美化序列化后的 JSON 体积上限为 **1 MiB**（`1,048,576` 字节）；落盘采用同目录临时文件 + 原子重命名（Windows 下兼容目标已存在替换）。

### 2. `configSchema` 字段定义与支持类型

`configSchema` 是一个顺序数组（Lua sequence table），每项描述一个配置字段。`host.rs` 中的 `parse_schema_table` 负责解析与默认值归一化，桌面端 `ScriptConfigView` 依据同一份 Schema 自动渲染表单。

**字段属性清单**：

| 属性 | 类型 | 必填 | 默认/回退 | 说明 |
| --- | --- | :---: | --- | --- |
| `key` | `string` | 是 | — | JSON 中的配置键名（通常使用 `camelCase`）。 |
| `label` | `string` | 推荐 | 回退为 `key` | 桌面端表单显示的中文标题。 |
| `type` | `string` | 推荐 | `"string"` | 字段类型，见下表 7 种标准类型。 |
| `description` | `string?` | 否 | `nil` | 展示在字段标题下方的辅助说明。 |
| `section` | `string?` | 否 | `"基本设置"` | 桌面端表单的卡片分组标题。 |
| `default` | `any` | 推荐 | 按 `type` 归一化 | 字段默认值（作为 `configDefaults` 导出并在 `from_schema` 中参与合并）。 |
| `min` | `number?` | 否 | `nil` | `integer` / `number` 的下界约束（HTML `<input type="number" min=...>`）。 |
| `max` | `number?` | 否 | `nil` | `integer` / `number` 的上界约束。 |
| `step` | `number?` | 否 | `integer` 为 `1`；`number` 为 `"any"` | 数值输入框步进值。 |
| `placeholder` | `string?` | 否 | `nil` | `string` / `string_list` 输入框占位提示。 |
| `options` | `table[]` / `string[]` | `select`/`multiselect` 必填 | `{}` | 可选项数组。每项可写 `{ value = "v", label = "展示名" }`（`label` 缺省回退为 `value`），也可简写为纯字符串 `"v"`（等价 `{ value = "v", label = "v" }`）。 |

**支持的全部 7 种字段类型与默认值归一化规则**：

| `type` | JSON 类型 | 桌面端控件 | `normalize_field_default` 归一化规则 |
| --- | --- | --- | --- |
| `"boolean"` | `boolean` | 开关（`SwitchRow`） | 非布尔值归一化为 `false`。 |
| `"integer"` | `integer` | 数字输入框（默认 `step=1`） | 整数或浮点截断为 `i64`，缺省/非法归一化为 `0`。 |
| `"number"` | `number` | 数字输入框（默认 `step="any"`） | 浮点数，缺省/非法归一化为 `0.0`。 |
| `"string"` | `string` | 单行文本输入框 | `nil` 归一化为 `""`，非字符串转为字符串。 |
| `"select"` | `string` | 下拉选择框 | 同 `"string"`；选项来自 `options`。 |
| `"multiselect"` | `string[]` | 多选切换按钮组 | 空 Lua `{}` 或 `nil` 自动归一化为 JSON `[]`；非数组单值包装为单元素数组。 |
| `"string_list"` | `string[]` | 标签输入与删除列表 | 同 `"multiselect"`；空 `{}` 或 `nil` 自动归一化为 JSON `[]`。 |

> [!IMPORTANT]
> **切勿仅依赖表单约束**：桌面端表单的 `min` / `max` 仅校验 GUI 输入，用户仍可通过编辑 JSON 或 CLI `--args` 传入任意值。涉及资源预算、购买上限、抽取数量等关键参数时，脚本必须在 `run(ctx)` 中重新校验后再操作。
>
> 另注：对于 `produce.run` 与 `events.tower`，若 Schema 同时包含 `scripts/lib/solver_effort.lua` 导出的 `solverEffort`（`select`）与 `solverBudgetMs`（`integer`），桌面端会将二者聚合为「思考强度」组合控件；底层配置格式仍完全遵循上述规范。

### 3. 配置合并与优先级规则

调用 `pilot.config.from_schema(ns, schema, ctx.args)` 或 `pilot.config.load(ns, defaults, ctx.args)` 时，引擎严格按以下优先级生成生效配置：

```text
ctx.args（本次瞬态覆盖） > config/<namespace>.json（已保存配置） > schema / defaults 默认值
```

- **默认值回填（`fill_missing_defaults`）**：以递归方式把 `defaults` 中**新增但磁盘文件缺失**的对象键补入已保存配置，**绝不覆盖**用户已修改的标量、对象键值或数组。
  - **在线模式**（`writable = true`）：若文件尚不存在（且提供了 `defaults`）或发生了新键回填，会自动将回填后的结果写入磁盘（不包含 `ctx.args`）。
  - **离线 / 发现模式**（`writable = false`）：仅在内存中合并，**绝不创建或修改磁盘文件**。
- **覆盖合并（`deep_overlay`）**：将 `args_override`（或 `pilot.config.patch` 的 `partial`）叠加到当前对象上——嵌套 JSON 对象递归合并，**数组与标量整体替换**（例如传入 `{"whitelist":["A"]}` 会完整替换原有数组，不会追加）。
- **瞬态覆盖不持久化**：`args_override` 仅作用于当前调用返回的内存表，永远不会写入 `config/<namespace>.json`。

### 4. `pilot.config.*` 完整方法参考

| 方法签名 | 离线可用 | 返回值 | 行为说明 |
| --- | :---: | --- | --- |
| `pilot.config.from_schema(namespace, schema_tbl, args_override?)` | 只读 | `table` | 解析 `schema_tbl` 提取归一化默认值，再以 `args_override > 磁盘 > 默认值` 合并返回。在线模式自动落盘/回填缺失键；离线模式仅内存合并。 |
| `pilot.config.load(namespace, defaults?, args_override?)` | 只读 | `table` | 同 `from_schema`，直接接收普通 `defaults` 表（可为 `nil`）。在线模式自动落盘/回填；离线模式仅内存合并。 |
| `pilot.config.read(namespace)` | 是 | `table \| nil` | 读取 `config/<namespace>.json` 原始已保存内容；文件不存在时返回 `nil`。 |
| `pilot.config.exists(namespace)` | 是 | `boolean` | 检查 `config/<namespace>.json` 是否存在。 |
| `pilot.config.list()` | 是 | `string[]` | 列出 `config/` 目录下所有合法命名空间（按字母排序，不含 `.json` 后缀）。 |
| `pilot.config.array(tbl?)` | 是 | `table` | 为 `tbl`（省略时新建空表）挂载 `mlua` 数组元表并返回，确保空表在序列化为 JSON 时输出 `[]` 而非 `{}`。 |
| `pilot.config.save(namespace, data)` | **否（`nil`）** | `true` | 仅在线模式存在。原子覆写 `config/<namespace>.json`（上限 1 MiB）。 |
| `pilot.config.patch(namespace, partial)` | **否（`nil`）** | `table` | 仅在线模式存在。将 `partial` 深度合并入现有配置（文件不存在则基于 `{}`），原子保存并返回合并后的完整表。 |
| `pilot.config.delete(namespace)` | **否（`nil`）** | `boolean` | 仅在线模式存在。删除 `config/<namespace>.json`；实际删除返回 `true`，原本不存在返回 `false`。 |

配套 CLI 配置管理命令（均为本地执行，不连游戏桥）：

```powershell
.\target\release\gkpilot.exe config list
.\target\release\gkpilot.exe config get daily.shop
.\target\release\gkpilot.exe config set daily.shop '{"buyUntilLimit":false}' --patch
.\target\release\gkpilot.exe config reset daily.shop
```

典型 `configSchema` 与 `pilot.config.from_schema` 写法（参考 `scripts/daily/shop.lua`）：

```lua
local pilot = require("pilot")

local M = {
  id = "events.demo_shop",
  name = "演示活动兑换",
  description = "按优先级兑换活动商品并保留保底货币。",
  configSchema = {
    {
      key = "exchangeId",
      label = "兑换所 ID",
      type = "string",
      section = "基本设置",
      default = "winter",
      placeholder = "从游戏检查器 exchange_items 复制",
    },
    {
      key = "priority",
      label = "优先兑换列表",
      type = "string_list",
      section = "兑换策略",
      default = {}, -- parse_schema_table 自动归一化为 JSON []
    },
    {
      key = "reserve",
      label = "保留货币下限",
      type = "integer",
      section = "兑换策略",
      default = 0,
      min = 0,
      step = 10,
    },
    {
      key = "buyUntilLimit",
      label = "按限额买满",
      type = "boolean",
      section = "兑换策略",
      default = true,
    },
  },
}

function M.run(ctx)
  local cfg = pilot.config.from_schema(M.id, M.configSchema, ctx and ctx.args)
  assert(type(cfg.reserve) == "number" and cfg.reserve >= 0, "reserve 必须为非负数")
  return require("lib.exchange").run(cfg)
end

return M
```

---

## 核心运行时 API (`require("pilot")`)

### 1. `pilot` 模块顶层成员总览

下表列出 `crates/pilot-lua/src/host.rs` 中实际注册的全部 22 个顶层成员及其可用模式：

| 成员 | 类别 | 在线模式 | 离线 `eval` | Manifest 发现 | 说明 |
| --- | --- | :---: | :---: | :---: | --- |
| `pilot.config` | 子表 | 读写 | 只读 | 只读 | 命名空间 JSON 配置管理 |
| `pilot.log(...)` | 函数 | 是 | 是 | 是 | 记录信息日志 |
| `pilot.warn(...)` | 函数 | 是 | 是 | 是 | 记录警告日志 |
| `pilot.time` | 子表 | 是 | 是 | 是 | 单调时钟与本地时钟 |
| `pilot.solver` | 子表 | 全部 11 项 | 3 项离线纯求解 | 否 | 原生求解器（详见 [`./solver-api.md`](./solver-api.md)） |
| `pilot.tower_retire_allowed` | `boolean` | 是 | 否 | 否 | 本次运行是否允许执行爬塔弃考操作 |
| `pilot.progress(data)` | 函数 | 是 | 否 | 否 | 上报运行中任务进度（不写配置） |
| `pilot.state()` | 异步函数 | 是 | 否 | 否 | 实时读取并归约 `GameSnapshot` |
| `pilot.sleep(ms)` | 异步函数 | 是 | 否 | 否 | 可取消休眠 |
| `pilot.call(method, params?, opts?)` | 异步函数 | 是 | 否 | 否 | 通用受护栏桥接调用 |
| `pilot.recover()` | 异步函数 | 是 | 否 | 否 | 自动尝试恢复通信 `ErrorSheet` |
| `pilot.handoff(kind, reason)` | 异步函数 | 是 | 否 | 否 | 触发人工接管（CLI 快速失败 / GUI 挂起） |
| `pilot.record_produce_event(obs)` | 函数 | 是 | 否 | 否 | 追加本地培育事件到 `produce.jsonl` 并返回 `runId` |
| `pilot.record_deck_decision(obs)` | 函数 | 是 | 否 | 否 | 记录 `produce_deck_decision` 本地观测到 `steps.jsonl` |
| `pilot.record_deck_change(obs)` | 函数 | 是 | 否 | 否 | 记录 `produce_deck_change` 本地观测到 `steps.jsonl` |
| `pilot.record_exam_start(obs)` | 函数 | 是 | 否 | 否 | 记录 `produce_exam_start` 本地观测到 `steps.jsonl` |
| `pilot.record_exam_result(obs)` | 函数 | 是 | 否 | 否 | 记录 `produce_exam_result` 本地观测到 `steps.jsonl` |
| `pilot.record_produce_evaluation(obs)` | 函数 | 是 | 否 | 否 | 记录 `produce_evaluation` 本地观测到 `steps.jsonl` |
| `pilot.wait` | 子表 | 是 | 否 | 否 | 事件驱动等待原语 |
| `pilot.nav` | 子表 | 是 | 否 | 否 | 底层界面跳转原语 |
| `pilot.read` | 子表 | 是 | 否 | 否 | 35 个只读桥接接口（详见 [`./read-api.md`](./read-api.md)） |
| `pilot.act` | 子表 | 是 | 否 | 否 | 52 个操作桥接接口（详见 [`./act-api.md`](./act-api.md)） |

> [!NOTE]
> **关于取消检测**：运行时**没有**暴露 `pilot.is_cancelled` 函数。引擎会在所有宿主异步调用（`pilot.sleep`、`pilot.wait.*`、`pilot.call`/`read`/`act`、`pilot.progress`、`pilot.handoff`、`pilot.solver.*`）中自动检查取消状态并抛出 `CANCELLED`。如果脚本在循环中使用 `pcall` 捕获了错误，**必须在错误处理分支开头调用 `pilot.wait.change(0)`**，防止吞掉用户的停止指令（见 `scripts/daily/run_all.lua` 与 `scripts/events/tower.lua`）。

### 2. 顶层字段与方法详解

#### 日志输出：`pilot.log(...: any)` / `pilot.warn(...: any)`

- 将任意数量参数按空格拼接（字符串直接输出，其它类型按 JSON 序列化），追加到返回值 `LuaRunOutput.logs`。
- `pilot.warn` 会自动添加 `[WARN] ` 前缀。
- 在线模式下同步通过 Rust `tracing` 输出（`target = "lua"`，`info` / `warn` 级别）；离线/发现模式仅收集到 `logs` 数组，不打入后端日志。

#### 授权状态只读字段：`pilot.tower_retire_allowed: boolean`

- **布尔属性**（非函数），仅在线模式可用。
- 计算公式：`approval.confirm_danger || approval.tower_retire || !safety.block_destructive`。
- 脚本据此判断当前运行是否已获准调用受护栏保护的爬塔弃考操作（`tower_action` 的 `request_retire` 与 `confirm_retire`）。

#### 实时进度上报：`pilot.progress(data: table)`

- 将 `data` 序列化为 JSON 并写入当前运行任务的 `RunStatusDto.taskProgress`（供桌面端实时展示，例如爬塔进度与考试得分），不写任何配置文件。
- 若无活跃任务或任务已被取消，立即抛出 `CANCELLED`。

#### 实时快照读取：`pilot.state() -> GameSnapshot`

- 调用引擎 `refresh_state()`：以 **5,000 ms** 超时向游戏桥发起一次 `"state"` 读取，并将结果通过 `StateStore` 归约后返回完整 `GameSnapshot` 表。
- 字段定义与归约规则详见 [`./read-api.md`](./read-api.md)。

#### 可取消休眠：`pilot.sleep(ms: integer)`

- 按最多 50 ms 一片循环休眠并检查取消状态；若期间收到停止请求，立即抛出 `CANCELLED`。
- **使用原则**：不要用固定 `pilot.sleep` 替代状态确认；等待界面、弹窗或业务回执应使用 `pilot.wait.*` 或 `require("lib.ui").wait_until`。

#### 通用受护栏调用：`pilot.call(method: string, params?: table, opts?: { timeout_ms?: integer, confirm_danger?: boolean }) -> any`

- 通过 `PilotEngine::call` 直接调用任意桥接方法（同样经过 `SafetyGuard` 校验与 `steps.jsonl` 记录）。
- `params` 省略时默认传 `{}`。
- `opts.timeout_ms` 省略时默认为 **`10000`** ms。
- **`opts.confirm_danger` 只能收紧，不能提权**：实际传给护栏的值为 `default_confirm && opts.confirm_danger.unwrap_or(default_confirm)`。当宿主未授权 `--confirm-danger` 时，脚本传入 `confirm_danger = true` 无效；当宿主已授权时，脚本可传 `confirm_danger = false` 为单次调用主动降权。此外 `pilot.call` **不会**继承桌面端的 `tower_retire` 窄授权（该窄授权仅作用于 `pilot.act.tower_action`）。

#### 自动错误恢复：`pilot.recover() -> boolean`

- 刷新实时状态；若 `errorSheetActive ~= true`，直接返回 `false`。
- 若通信错误弹窗激活，最多重试 `safety.max_error_sheet_retries` 次（默认 `3` 次），每次以内部恢复权限（`is_recovery_action = true`，允许绕过 `ErrorSheet` 写拦截）点击 `ErrorSheet` 的 `ExecuteButton`，等待 `1200` ms 后复查。
- 弹窗消失则返回 `true`；若按钮不存在/未激活（如致命错误码 1001）或达到最大重试次数仍未消失，则自动触发 `pilot.handoff("error_sheet", ...)`（CLI 直接抛 `HANDOFF_REQUIRED`，GUI 挂起等待人工处理后返回 `true`）。

#### 人工接管：`pilot.handoff(kind: string, reason: string)`

- 向 `produce.jsonl` 记录一条 `kind = "handoff"` 事件，尝试截取当前画面（超时 `4000` ms，失败忽略），并将近期快照与事件环形缓冲落盘为 `runs/<runId>/incident_<ts>.json`。
- **CLI 模式（`HandoffMode::CliFailFast`）**：立即抛出 `HANDOFF_REQUIRED` 错误，不阻塞终端。
- **桌面端模式（`HandoffMode::GuiSuspend`）**：发出 `pilot://handoff` 事件并置顶主窗口，挂起 Lua 协程直至用户点击「继续」（写入 `resume` 事件并正常返回）或点击「停止」（抛出 `CANCELLED`）。

#### 本地观测记录（6 个辅助函数，仅在线）

这 6 个函数仅写入本地 `runs/<runId>/` 追踪文件，**绝不触发桥接 RPC 或二次求解**：

| 函数 | 写入目标与 `method` | 返回值 | 特殊处理 |
| --- | --- | --- | --- |
| `pilot.record_produce_event(observation: table)` | `produce.jsonl`（附带当前 Master 元数据） | `string`（当前 `runId`） | 用于培育轨迹时间线（日程、奖励、商店、考试与结算）。`observation.kind` 须为字符串（否则报错）；`produce_start` 启用捕获并写入 `manifest.json`（此前其他事件为空操作），`produce_end` 结束捕获并更新 `manifest.json`。 |
| `pilot.record_deck_decision(observation: table)` | `steps.jsonl`（`method = "produce_deck_decision"`） | `nil` | 空 Lua `scores = {}` 自动转为 JSON `[]`；`interrupted = true` 时标记 `ok = false` 与 `errorCode = "DECISION_INTERRUPTED"`。 |
| `pilot.record_deck_change(observation: table)` | `steps.jsonl`（`method = "produce_deck_change"`） | `nil` | 同上。 |
| `pilot.record_exam_start(observation: table)` | `steps.jsonl`（`method = "produce_exam_start"`） | `nil` | 同上。 |
| `pilot.record_exam_result(observation: table)` | `steps.jsonl`（`method = "produce_exam_result"`） | `nil` | 同上。 |
| `pilot.record_produce_evaluation(observation: table)` | `steps.jsonl`（`method = "produce_evaluation"`） | `nil` | 同上。 |

### 3. `pilot.time.*`（在线与离线均可用）

| 方法签名 | 返回值 | 说明 |
| --- | --- | --- |
| `pilot.time.monotonic_ms()` | `integer` | 相对当前 Lua VM 启动时刻的单调递增毫秒数（基于 Rust `Instant::now()`），不受系统校时影响，用于计算等待截止时间与耗时。 |
| `pilot.time.now_local()` | `{ hour: integer, minute: integer, second: integer, timestampMs: integer }` | 本机当前本地时间（`chrono::Local::now()`），`hour` 范围 `0..=23`，`timestampMs` 为 Unix 毫秒时间戳。 |

### 4. `pilot.wait.*`（事件驱动等待，仅在线）

所有 `pilot.wait.*` 方法均基于游戏桥推送事件流唤醒，避免高频轮询，并在等待期间实时传播任务取消信号（`CANCELLED`）与断连错误（`BRIDGE_DISCONNECTED`）。

| 方法签名 | 默认超时 | 返回值 | 超时行为 |
| --- | :---: | --- | --- |
| `pilot.wait.change(timeout_ms: integer)` | 无（必填） | `boolean` | 返回 `false`（不抛错）；取消仍抛 `CANCELLED` |
| `pilot.wait.event(kind: string, opts?: { screen?: string, timeout_ms?: integer })` | `10000` ms | `GameSnapshot` | 抛出超时错误（`execution = not_started`） |
| `pilot.wait.screen(name: string, timeout_ms?: integer)` | `12000` ms | `GameSnapshot` | 同 `wait.event("screen", ...)` |
| `pilot.wait.loading_done(timeout_ms?: integer)` | `15000` ms | `GameSnapshot` | 同 `wait.event("loading_false", ...)` |
| `pilot.wait.exam_turn_ready(timeout_ms?: integer)` | `10000` ms | `GameSnapshot` | 同 `wait.event("exam_turn_ready", ...)` |

**`pilot.wait.change(timeout_ms)` 细节**：

- `timeout_ms == 0` 时不等待，立即检查取消（若已取消抛出 `CANCELLED`，否则返回 `false`）。
- `timeout_ms > 0` 时监听桥接事件流并忽略 `heartbeat`；收到任意有效事件或通道滞后（lagged）时返回 `true`，超时返回 `false`。
- 常见用法：① 配合 `lib.ui.wait_until` 做带上限的事件唤醒循环；② 在 `pcall` 失败分支首行调用 `pilot.wait.change(0)` 立即向上传播取消。

**`pilot.wait.event(kind, opts)` 支持的全部 `kind`**：

| `kind` | 类型 | 满足条件 | 备注 |
| --- | --- | --- | --- |
| `"loading_false"` | 状态条件 | `st.loading == false` | 立即快路径检查当前快照；等待期间每 500 ms 及截止前做实时刷新兜底。 |
| `"loading_true"` | 状态条件 | `st.loading == true` | 同上。 |
| `"screen"` | 状态条件 | `st.screen` 忽略大小写等于 `opts.screen` 且 `st.loading ~= true` | 须提供 `opts.screen`。 |
| `"logged_in"` | 状态条件 | `st.userId` 非空、`st.screen == "home"` 且 `st.loading ~= true` | 用于标题页点击 `StartButton` 后等待登录进主页。 |
| `"layer_changed"` | 推送事件 | 收到 `BridgeEventKind::LayerChanged` | 无缓存快路径，等待下一次对应事件到达后返回当前快照。 |
| `"state_changed"` | 推送事件 | 收到 `BridgeEventKind::StateChanged` | 同上。 |
| `"exam_turn_ready"` | 推送事件 | 收到 `BridgeEventKind::ExamTurnReady` | 同上。 |

> [!TIP]
> **事件唤醒不等于业务成功**：许多游戏模型变化（如商店库存、余额、礼物列表）未必产生 UI 推送事件。编写业务逻辑时，应优先使用 `require("lib.ui").wait_until(predicate, timeout_ms, description)`（内部自动结合 `pilot.time.monotonic_ms()` 与 `pilot.wait.change(...)`），每次唤醒后用新鲜的只读接口核对真实条件。

### 5. `pilot.nav.*` 与 `scripts/lib/nav.lua` 的边界区别

`pilot.nav.*` 是仅封装单个 `screen_goto` 桥接调用的底层原语（默认超时 **`10000`** ms，沿用运行级 `confirm_danger`）：

| 方法签名 | 底层调用 | 返回值 |
| --- | --- | --- |
| `pilot.nav.goto_screen(screen: string)` | `screen_goto({ screen = screen })` | `ActionResult` |
| `pilot.nav.go_home()` | `screen_goto({ screen = "home" })` | `ActionResult` |

**与 `require("lib.nav")` 的分工边界**：

| 能力 | `pilot.nav.*`（Rust 底层原语） | `lib.nav.goto_screen(target, opts)`（Lua 标准库） |
| --- | --- | --- |
| 发出 `screen_goto` 跳转请求 | 是 | 是（内部调用 `pilot.nav.goto_screen`） |
| 检查未归属竞技场现场 / 标题页自动登录 / 恢复 `ErrorSheet` | 否 | 是（`prepare_daily` / `ensure_ready`） |
| 安全退出 `support_detail`（规避直跳 `home` 崩溃护栏） | 否（直接 `go_home()` 会被 `SafetyGuard` 拦截） | 是（自动先点 `BackButton` 返回 `support`） |
| 等待加载完成并核对目标 `screen` / `screenState` 真正到达 | 否（仅返回 `ActionResult`，`requested` 不代表已到达） | 是（返回到达后的 `GameSnapshot`） |
| 清理已知奖励弹窗回执 | 否 | 是（调用 `lib.dialog.dismiss_rewards`） |

**建议**：任务脚本应默认使用 `require("lib.nav").goto_screen(...)`（详见 [`./stdlib.md`](./stdlib.md)），仅在编写底层导航逻辑或调试时直接调用 `pilot.nav.*`。

---

## `pilot.read.*` / `pilot.act.*` 统一约定、安全护栏与状态模型概览

本节概括所有桥接接口共用的调用契约与安全边界；各接口的完整参数与返回字段请查阅 [`./read-api.md`](./read-api.md) 与 [`./act-api.md`](./act-api.md)。

### 1. 统一调用约定与默认超时

- **`pilot.read.<method>(params?)`**：由 `pilot_core::guard::READ_METHODS` 自动绑定全部 **35 个**只读方法；默认超时 **`10000`** ms；`params` 可省略（默认 `{}`）；不受 `SafetyGuard` 写拦截（含 `ErrorSheet` 激活期间）。
- **`pilot.act.<method>(params?)`**：绑定全部 **52 个**操作方法；默认超时 **`12000`** ms；`params` 可省略（默认 `{}`）；全部必须通过 `SafetyGuard` 校验。
- **`pilot.call(method, params?, opts?)`**：通用入口，默认超时 **`10000`** ms，支持通过 `opts.timeout_ms` 自定义超时。
- **协议握手校验**：连接游戏桥时客户端强制要求 `BridgeHello.protocolVersion == 2`（协议 v2）。旧版游戏桥无法在 Unity 主线程校验目标弹窗、货币与数量，连接阶段即被拒绝，绝不静默降级。
- **仅追踪字段剥离**：调用 `produce_step_choose` 与 `produce_event_choose` 时，引擎会将参数中的 `planning` 字段保留在 `steps.jsonl` 中，但在送入 `SafetyGuard` 与游戏桥前将其剥离。

### 2. `SafetyGuard` 与 `RunApproval` 授权概览

所有写操作在发往游戏桥前均须通过 Rust 侧不可绕过的 `SafetyGuard::enforce` 校验（细则见 [`./act-api.md`](./act-api.md)）：

1. **只读直通**：`READ_METHODS` 中的 35 个只读方法始终放行。
2. **错误弹窗锁定**：当归约状态 `errorSheetActive == true` 时，拦截一切非恢复写操作（防止穿透弹窗误点底层控件），仅 `pilot.recover()` 内部恢复调用放行。
3. **星石消费拦截**（`safety.block_jewel_spend`，默认开启）：未授予 `confirm_danger` 时，拦截 `gasha_draw`、`ap_recover_jewel`、未显式声明 `freeOnly = true`（或提供了非 0 `price`）的 `shop_buy_item`，以及非纯导航方法参数中含星石/付费关键词（如 `ジュエル`、`有償`、`課金`、`jewel`、`paid`、`purchase_jewel`、`recover_ap_jewel`）的请求。
4. **破坏性操作拦截**（`safety.block_destructive`，默认开启）：未授权时拦截 `produce_retire`、`produce_discard`、`account_delete`、`tower_action` 的 `request_retire` / `confirm_retire`，以及参数中含破坏性关键词（`リタイア`、`破棄`、`削除`、`retire`、`discard`、`delete_save`、`abandon`）的请求。
5. **深层子页面防崩溃**：当 `state.screen == "support_detail"` 时拦截直接 `screen_goto("home")`，要求先按 `BackButton` 返回。

**`RunApproval` 两级授权**：

- **整次危险授权（`confirm_danger = true`）**：由 CLI `--confirm-danger` 或桌面端危险确认授予，放行本次运行中需确认的护栏检查（`ErrorSheet` 锁定与 `support_detail` 防崩溃护栏依然生效）。
- **爬塔弃考窄授权（`tower_retire = true`）**：桌面端可在不开启全局 `confirm_danger` 的情况下单独授予，**仅**放行 `pilot.act.tower_action` 的 `request_retire` 与 `confirm_retire` 两步操作，其余星石消费与破坏性操作仍全部拦截。
- Lua 脚本**无法**自行开启上述任何授权。

### 3. 传输执行边界 (`ExecutionBoundary`) 与业务回执 (`ActionResult`)

编写可靠脚本的核心是严格区分**传输是否发出**与**游戏业务是否成交**：

**第一层：传输与执行边界（出错时抛出 Lua 异常）**

| `ExecutionBoundary` | 含义 | 典型错误码 | 脚本处理原则 |
| --- | --- | --- | --- |
| `completed` | 游戏桥处理器已执行完毕并返回响应 | —（正常返回或 `BRIDGE_ERROR`） | 按返回数据或业务错误码处理。 |
| `not_started` | 保证 Unity 主线程**从未执行**该操作（如排队超时或 `wait_event` 超时） | `GAME_TIMEOUT` | 未产生副作用；按场景决定中止或重新检查前提。 |
| `dispatched` | 请求已投递到主线程或发出后客户端等待超时（`timeout_ms + 1500ms`），**副作用可能已发生** | `EXECUTION_UNKNOWN` | **必须重读游戏状态核对**；结果不明立即停止，**严禁盲目重放**购买、抽卡或领奖。 |

**第二层：业务层返回表 `ActionResult`（正常返回 Lua table，不抛异常）**

大多数 `pilot.act.*` 方法返回 `{ status: string, message: string }`（部分培育/考试接口返回 `{ message: string }` 或附加字段）：

| `status` | 含义 | `steps.jsonl` 记录 | 脚本处理原则 |
| --- | --- | --- | --- |
| `"requested"` | UI 输入已发出，**不是成交/到账回执** | 正常 | 必须使用 `lib.ui.wait_until` 重新读取业务状态核对结果（如余额扣减且兑换次数增加）。 |
| `"completed"` | 桥端已观测到后置条件满足（如已在目标页面） | 正常 | 可直接视为满足该步条件（重要事务仍建议复查）。 |
| `"pending"` | 操作处于过渡态等待中 | 正常 | 等待状态变化后重新读取。 |
| `"unavailable"` | 前置目标不存在、未激活或不可用 | `ACTION_UNAVAILABLE` | 未触发业务操作；勿误当作成功。 |
| `"blocked"` | 护栏或桥端前检拒绝（如 `expectedLayer` 不匹配、控件禁用、报价或 `lineupGuard` 失效） | `ACTION_BLOCKED` | 保留原始 `message` 拒绝原因；重读状态或停止。 |
| `"failed"` | Unity 回调执行期间抛出托管异常 | `ACTION_FAILED` | **副作用可能已发生**，不可当作安全的 `unavailable` 重试。 |

**错误冒泡与排障轨迹**：

- 触发 `SafetyBlocked`、`HandoffRequired`、`Cancelled`、`Master`、`Solver` 错误并冒泡出 Lua 时，外层保留其精确错误码（`SAFETY_BLOCKED`、`HANDOFF_REQUIRED`、`CANCELLED`、`MASTER_ERROR`、`SOLVER_ERROR`）。
- 桥接调用超时或远端报错时，底层已将精确错误码（`EXECUTION_UNKNOWN`、`GAME_TIMEOUT`、`BRIDGE_ERROR`、`BRIDGE_DISCONNECTED`）与执行边界写入 `steps.jsonl` 并生成 `incident_<ts>.json`；未捕获的 Lua 异常始终记录含脚本文件名与行号的 `lua/script_error` 步骤，且在非 `CANCELLED` 错误时额外落盘 `incident_<ts>.json`。

### 4. 状态归约模型概览 (`StateStore`)

引擎后台事件泵持续接收游戏桥推送事件并通过纯函数 `reduce_snapshot` 更新内存中的 `GameSnapshot`（保留最近 64 条快照与事件环形缓冲供故障现场导出）：

- **缺失观测不是 `false`**：新快照或增量事件中未出现的字段（`None`）会保留先前观测值，绝不覆写为 `false` 或空值。
- **可信度排序**：`memory > screen > inferred`（`ObservationSource`），低可信度来源不会覆盖高可信度字段。
- **弹窗就绪态绑定当前层**：一旦 `topLayer` 切换到新的弹窗层，`sheetReady` 立即重置为新层的观测值（未观测到时为 `nil`），绝不继承旧弹窗的 `sheetReady = true`。

完整的 `GameSnapshot` 字段清单与 7 类 `BridgeEvent` 载荷定义见 [`./read-api.md`](./read-api.md)。
