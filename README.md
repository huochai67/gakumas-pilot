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

Cargo 从 GitHub 拉取 `gakumas-engine` 的 `main` 分支，具体提交由 `Cargo.lock` 锁定，无需在本项目同级克隆引擎。首次升级后请更新桥接插件并运行 `gkpilot master-sync` 刷新规则包。培育中的纯技能卡奖励由内置 Mean 在点击前比较，结果随 `produce_deck_decision` 写入 `steps.jsonl`，不需要外部选卡程序或排行榜文件。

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

## 每日商店

「商店策略 → 按最大数量购买」默认开启。每种符合筛选规则的限购商品按剩余限额、当前单价和金币余额一次购买，关闭后每种只买 1 份。不限次商品每次运行最多买 1 份。活动兑换所单独配置，免费礼包领取规则不变。首次使用批量购买前请更新游戏桥并重启游戏。

## 硬币扭蛋

在「脚本配置 → 硬币扭蛋机」设置**每台抽取数量**（`drawCount`，正整数，默认 1）。例如选中两台并设为 5，每台最多抽 5 次；余额不足或游戏单次上限更低时按较小值抽取，不会自动分批。需要更新支持数量校验的游戏桥并重启游戏。单独运行和一键日常使用同一份配置。

## 适配活动

**复用兑换所**：打开目标活动兑换所，在「设置 & 护栏」启用开发者选项，从「游戏检查器」读取 `exchange_items`。在「脚本配置 → 活动兑换所」填写 `exchangeId`、按顺序排列的商品 ID 或完整名称、每种货币的保留数量，再从「总览 & 任务」单独运行。未填 ID 或清单时不操作。一键日常不包含活动。不限次商品每次运行最多兑换一件；若无法确认扣款与兑换次数同步变化，任务停止，请先手动核实。

**先试算**：检查器可将读取结果送入 Lua 策略台，或保存为 JSON。离线模式用全局变量 `snapshot` 读取该数据，不调用游戏，也不写入脚本配置。以下命令用已保存的兑换所快照和已保存的活动配置预览购买计划，不实际兑换：

```powershell
.\target\release\gkpilot.exe eval 'return require("lib.exchange").plan(snapshot, pilot.config.read("events.exchange"))' --snapshot exchange.json
```

**新流程**：在 Lua 策略台新建活动，或在 `scripts/events/` 下添加 `.lua` 文件。返回带 `id`、`name`、`run(ctx)` 的表；参数表单 `configSchema` 可选。辅助模块放 `scripts/lib/`。例如，只读取当前活动商品：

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

检查器支持采集控件、复制 Lua 代码和对比两次状态。策略台选中代码后 Eval 只执行选段；未选中时 Eval 执行全文，不自动调用 `run`。在线操作用 `lib.nav.goto_screen`、`lib.ui.wait_until`、`lib.dialog.dismiss_rewards` 等标准库能力。`status = "requested"` 仅表示输入已发出，不代表已到账。失败时在「运行记录」查看 Lua 行号、画面、顶层弹窗和前序操作。
