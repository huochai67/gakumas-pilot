# gakumas-pilot

面向《学园偶像大师》（Gakumas）的 **0-LLM 高速自动化自动驾驶仪**：
- **Rust 单核引擎（`pilot-core`）**：统一 `State/Action` 抽象契约、不可绕过 `SafetyGuard` 安全护栏、轻量 `steps.jsonl` + 异常环形快照、直链 [`gakumas-engine`](../gakumas-engine)（Zero-NN `seedlock` 求解器与 `.gkmp` MasterPack 增量自编）。
- **Tauri 2 桌面 GUI + 同源 CLI（`gkpilot`）**：单核直嵌；GUI 运行时开放本地控制口（支持最小化到托盘），`gkpilot` CLI 自动附着复用会话避免并发抢占，未开 GUI 时独立无头直连游戏桥，适合外部 AI Agent 直接调用。
- **内嵌 Lua 5.4 热重载引擎（`pilot-lua`）**：基于 `mlua` 异步协程，修改 `scripts/` 下的日常与策略脚本免编译即生效，附带 EmmyLua 类型定义（`scripts/types/pilot.lua`）与 Tauri CodeMirror 6 调试控制台。
- **极薄 BepInEx 6 桥接插件（`GakumasPilotBridge.dll`）**：零第三方 NuGet 依赖，通过本机 TCP 长连接 + NDJSON 双向流实时推送游戏状态变更，彻底消灭轮询。

---

## 快速构建

### 1. 编译薄桥插件（`GakumasPilotBridge.dll`）

游戏更新后，先启动一次新版游戏，让 BepInEx 生成该版本的 `interop`。用同一游戏目录编译和部署插件，再重启游戏。不要沿用旧版的 `interop` 或桥接 DLL。

```powershell
Copy-Item Directory.Build.props.example Directory.Build.props
# 编辑 Directory.Build.props 指向你的 DMM 游戏根目录（含 BepInEx/core 与 BepInEx/interop）
dotnet build plugin/GakumasPilotBridge/GakumasPilotBridge.csproj -c Release
Copy-Item plugin/bin/Release/net6.0/GakumasPilotBridge.dll "<GakumasRoot>\BepInEx\plugins\"
```

### 2. 构建前端与 Rust 工作区

将 `gakumas-engine` 的 `main` 工作树放在本项目同级（`../gakumas-engine`），需包含 `engine-deck`。首次升级后请更新桥接插件并运行 `gkpilot master-sync` 刷新规则包。培育中的纯技能卡奖励由内置 Mean 在点击前比较，结果随 `produce_deck_decision` 写入 `steps.jsonl`，不需要外部选卡程序或排行榜文件。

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
