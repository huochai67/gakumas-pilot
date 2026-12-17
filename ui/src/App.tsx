import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  AlertTriangle,
  Clock,
  Code2,
  LayoutDashboard,
  Layers3,
  Plug,
  PlugZap,
  Rocket,
  Settings,
  ShoppingBag,
  SlidersHorizontal,
  Sparkles,
  Square,
  Trophy,
} from "lucide-react";
import {
  api,
  BridgeEvent,
  LuaRunOutput,
  PilotConfig,
  RunStatusDto,
  ScriptEntry,
  ScriptManifest,
} from "./api";
import { Badge, ToastItem, ToastLevel, ToastStack } from "./components/ui";
import { OverviewView } from "./views/OverviewView";
import { RunsView } from "./views/RunsView";
import { LuaStudioView } from "./views/LuaStudioView";
import { InspectorView } from "./views/InspectorView";
import { SettingsView } from "./views/SettingsView";
import { ScriptConfigView } from "./views/ScriptConfigView";
import { ProduceView } from "./views/ProduceView";
import { ShopView } from "./views/ShopView";
import { ContestView } from "./views/ContestView";
import { TowerView, type TowerRun } from "./views/TowerView";
import { describeChallenge, type ChallengeReport } from "./contest";

type NavKey =
  | "overview"
  | "configs"
  | "runs"
  | "lua"
  | "inspector"
  | "settings"
  | "produce.run"
  | "daily.contest"
  | "events.tower"
  | "daily.shop";

const NAV_ITEMS: {
  id: NavKey;
  label: string;
  sub: string;
  icon: React.ComponentType<{ className?: string }>;
}[] = [
  { id: "overview", label: "总览 & 任务", sub: "日常与限时活动", icon: LayoutDashboard },
  { id: "produce.run", label: "培育 & 考试", sub: "开局设置、规划与实况", icon: Sparkles },
  { id: "daily.contest", label: "竞技场", sub: "胜率估算与自动挑战", icon: Trophy },
  { id: "events.tower", label: "偶像之路", sub: "自动爬塔与角色进度", icon: Layers3 },
  { id: "daily.shop", label: "商店策略", sub: "每日兑换与免费礼包", icon: ShoppingBag },
  { id: "configs", label: "脚本配置", sub: "声明式策略与 JSON", icon: SlidersHorizontal },
  { id: "runs", label: "运行记录", sub: "任务轨迹与排障导出", icon: Clock },
  { id: "lua", label: "Lua 策略台", sub: "热重载编辑器与调试", icon: Code2 },
  { id: "inspector", label: "游戏检查器", sub: "控件、状态对比与事件", icon: Activity },
  { id: "settings", label: "设置 & 护栏", sub: "SafetyGuard 与定时", icon: Settings },
];

export default function App() {
  const [nav, setNav] = useState<NavKey>("overview");
  const [status, setStatus] = useState<RunStatusDto | null>(null);
  const [scripts, setScripts] = useState<ScriptEntry[]>([]);
  const [manifests, setManifests] = useState<ScriptManifest[]>([]);
  const [configInitialScript, setConfigInitialScript] = useState<string | null>(null);
  const [selectedScript, setSelectedScript] = useState<string>("produce/config.lua");
  const [editorCode, setEditorCode] = useState<string>("");
  const [savedCode, setSavedCode] = useState<string>("");
  const [luaOutput, setLuaOutput] = useState<LuaRunOutput | null>(null);
  const [luaError, setLuaError] = useState<string | null>(null);
  const [snapshot, setSnapshot] = useState<string | null>(null);
  const [events, setEvents] = useState<BridgeEvent[]>([]);
  const [config, setConfig] = useState<PilotConfig | null>(null);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const [busy, setBusy] = useState<boolean>(false);
  const [challenge, setChallenge] = useState<ChallengeReport | "running">();
  const contest = manifests.find((m) => m.id === "daily.contest");
  const tower = manifests.find((m) => m.id === "events.tower");
  const [towerRun, setTowerRun] = useState<TowerRun>();

  const toastSeq = useRef(1);

  const notify = useCallback((message: string, level: ToastLevel = "info") => {
    const id = toastSeq.current++;
    setToasts((prev) => [...prev.slice(-3), { id, level, message }]);
    setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 4200);
  }, []);

  const refreshStatus = useCallback(async () => {
    try {
      const st = await api.getStatus();
      setStatus(st);
    } catch {
      // ignore transient errors
    }
  }, []);

  const reloadManifests = useCallback(async () => {
    try {
      const [files, tasks] = await Promise.all([api.listScripts(), api.listScriptManifests()]);
      setScripts(files);
      setManifests(tasks);
    } catch (e) {
      notify(`扫描脚本 Schema 失败: ${e}`, "error");
    }
  }, [notify]);

  const loadAll = useCallback(async () => {
    try {
      const [st, sc, mf, cfg] = await Promise.all([
        api.getStatus(),
        api.listScripts(),
        api.listScriptManifests().catch(() => [] as ScriptManifest[]),
        api.getConfig(),
      ]);
      setStatus(st);
      setScripts(sc);
      setManifests(mf);
      setConfig(cfg);
      if (sc.length > 0) {
        const initial =
          sc.find((s) => s.relPath === "produce/config.lua") ??
          sc.find((s) => s.relPath === "daily/run_all.lua") ??
          sc[0];
        setSelectedScript(initial.relPath);
        const content = await api.readScript(initial.relPath);
        setEditorCode(content);
        setSavedCode(content);
      }
    } catch (e) {
      notify(`初始化失败: ${e}`, "error");
    }
  }, [notify]);

  useEffect(() => {
    loadAll();
    const unlistenEv = listen<BridgeEvent>("pilot://event", (ev) => {
      setEvents((prev) => [ev.payload, ...prev].slice(0, 250));
      api.getStatus().then(setStatus).catch(() => {});
    });
    const unlistenHo = listen<{ kind: string; reason: string }>("pilot://handoff", (ev) => {
      notify(`需要人工接管 [${ev.payload.kind}]: ${ev.payload.reason}`, "error");
      api.getStatus().then(setStatus).catch(() => {});
    });
    let rescan: number | undefined;
    const unlistenScripts = listen("pilot://scripts-changed", () => {
      clearTimeout(rescan);
      rescan = window.setTimeout(reloadManifests, 250);
    });
    const timer = setInterval(() => {
      api.getStatus().then(setStatus).catch(() => {});
    }, 3000);
    return () => {
      clearInterval(timer);
      clearTimeout(rescan);
      unlistenScripts.then((f) => f());
      unlistenEv.then((f) => f());
      unlistenHo.then((f) => f());
    };
  }, [loadAll, notify, reloadManifests]);

  const devMode = Boolean(config?.developer_mode);

  useEffect(() => {
    if (!devMode && (nav === "lua" || nav === "inspector")) {
      setNav("overview");
    }
  }, [devMode, nav]);

  const handleOpenScript = async (relPath: string, switchTab = false) => {
    if (switchTab && !devMode) {
      notify("请先在「设置 & 护栏」启用开发者选项以打开 Lua 策略台", "info");
      return;
    }
    if (editorCode !== savedCode && !window.confirm("切换脚本会放弃未保存的编辑，确定继续？")) return;
    try {
      const content = relPath ? await api.readScript(relPath) : "";
      setSelectedScript(relPath);
      if (switchTab) setNav("lua");
      setEditorCode(content);
      setSavedCode(content);
    } catch (e) {
      notify(`读取脚本失败: ${e}`, "error");
    }
  };

  const handleSaveScript = async (draftName: string) => {
    if (!selectedScript && !/^[a-zA-Z0-9_-]{1,57}$/.test(draftName)) {
      notify("请填写活动文件名（1–57 位英文、数字、下划线或短横线）", "error");
      return;
    }
    const path = selectedScript || `events/${draftName}.lua`;
    try {
      await api.saveScript(path, editorCode, !selectedScript);
      setSelectedScript(path);
      setSavedCode(editorCode);
      await reloadManifests();
      notify(`已保存并热重载: ${path}`, "success");
    } catch (e) {
      notify(`保存失败: ${e}`, "error");
    }
  };

  const handleOpenConfig = useCallback((relPath: string) => {
    setConfigInitialScript(relPath);
    setNav("configs");
  }, []);

  const handleRunScript = async (relPath: string, args?: unknown) => {
    const isChallenge = relPath === contest?.relPath;
    const isTower = relPath === tower?.relPath;
    if (isChallenge) setChallenge("running");
    setBusy(true);
    setLuaError(null);
    try {
      const manifest = manifests.find((m) => m.relPath === relPath);
      let confirmTowerRetire = false;
      if (manifest?.id === "events.tower") {
        const saved = await api.getScriptConfig(manifest.configNamespace, manifest.configDefaults);
        const effective = { ...saved, ...(typeof args === "object" ? args : {}) };
        const all = effective.characterId === "all";
        if (effective.autoRetire === true) {
          const next = all ? "随后切换下一位角色。" : "随后停止任务。";
          if (!window.confirm(`本次${all ? "全角色" : ""}爬塔允许自动弃考吗？预测可能有误。首回合预计无法通关时将清除本场进度，今天不再挑战该层。${next}`)) return;
          confirmTowerRetire = true;
        }
        args = effective;
        setTowerRun({ userId: status?.state.userId, running: true, target: String(effective.characterId) });
      }
      notify(`开始执行 ${relPath}`, "info");
      const out = await api.runScript(relPath, args ?? {}, false, confirmTowerRetire);
      setLuaOutput(out);
      const result = out.result as { status?: string; ok?: boolean } | null;
      if (isTower) setTowerRun({ userId: status?.state.userId, running: false, result: out.result });
      if (isChallenge) {
        const report = describeChallenge(out.result);
        setChallenge(report);
        notify(report.message, report.level);
        return;
      }
      if (relPath === "daily/run_all.lua" && contest) {
        const step = (out.result as Record<string, { result?: unknown }> | null)?.[contest.id];
        if (step) setChallenge(describeChallenge(step.result));
      }
      if (manifest?.id === "events.tower" && result?.status === "retired") {
        notify("预计无法通关，已弃考并返回楼层列表。今天不再挑战该层。", "info");
      } else if (result?.status === "disabled") {
        notify("任务未启用，请先填写活动配置。", "info");
      } else if (result?.ok === false || (relPath === "daily/run_all.lua" &&
        Object.values((out.result ?? {}) as Record<string, { ok: boolean }>).some((step) => step.ok === false))) {
        notify(`任务存在未完成的步骤，请查看输出：${relPath}`, "error");
      } else {
        notify(`执行完成: ${relPath}`, "success");
      }
    } catch (e) {
      setLuaOutput(null);
      setLuaError(String(e));
      const message = isChallenge ? `自动挑战已停止，请核对游戏现场：${e}` : `执行失败: ${e}`;
      if (isTower) setTowerRun({ userId: status?.state.userId, running: false, error: String(e) });
      if (isChallenge) setChallenge({ level: "error", message });
      notify(message, "error");
    } finally {
      setBusy(false);
      refreshStatus();
    }
  };

  const handleStop = async () => {
    try {
      await api.stopTask();
      notify("已发送停止信号", "info");
    } catch (e) {
      notify(`停止失败：${e}`, "error");
    }
  };

  const handleEvalSnippet = async (code: string) => {
    setBusy(true);
    setLuaError(null);
    try {
      const out = snapshot === null
        ? await api.evalLua(code)
        : await api.evalOffline(code, JSON.parse(snapshot));
      setLuaOutput(out);
      notify("代码片段执行完成", "success");
    } catch (e) {
      setLuaOutput(null);
      setLuaError(String(e));
      notify(`片段执行失败: ${e}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const visibleNavItems = NAV_ITEMS.filter(
    (item) => devMode || (item.id !== "lua" && item.id !== "inspector"),
  );

  const currentNavMeta = NAV_ITEMS.find((n) => n.id === nav) ?? NAV_ITEMS[0];
  const TaskView = nav === "produce.run" ? ProduceView : nav === "daily.shop" ? ShopView : null;
  const task = TaskView && manifests.find((m) => m.id === nav);
  const taskBusy = busy || Boolean(status?.runningTask);

  return (
    <div className="app-bg flex h-screen w-screen overflow-hidden text-zinc-100">
      {/* Persistent Left Sidebar */}
      <aside className="flex w-[228px] shrink-0 flex-col border-r border-white/[0.07] bg-[#0b0e15]/90 backdrop-blur-xl">
        {/* Brand */}
        <div className="flex items-center gap-3 border-b border-white/[0.06] px-4 py-4">
          <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-gradient-to-br from-rose-500 via-pink-500 to-indigo-600 text-white shadow-lg shadow-rose-950/50">
            <Rocket className="h-4 w-4" />
          </div>
          <div className="min-w-0">
            <div className="truncate text-sm font-bold tracking-tight text-white">
              Gakumas Pilot
            </div>
            <div className="text-[10.5px] font-medium text-zinc-400">
              0-LLM · Open-GNRPA
            </div>
          </div>
        </div>

        {/* Navigation Links */}
        <nav className="flex-1 space-y-1 overflow-auto p-2.5">
          {visibleNavItems.map((item) => {
            const Icon = item.icon;
            const active = nav === item.id;
            return (
              <button
                key={item.id}
                onClick={() => setNav(item.id)}
                className={`group flex w-full items-center gap-3 rounded-xl px-3 py-2.5 text-left transition ${
                  active
                    ? "bg-gradient-to-r from-rose-500/18 to-pink-500/10 text-white ring-1 ring-rose-500/30"
                    : "text-zinc-400 hover:bg-white/[0.045] hover:text-zinc-100"
                }`}
              >
                <Icon
                  className={`h-4 w-4 shrink-0 ${
                    active ? "text-rose-400" : "text-zinc-500 group-hover:text-zinc-300"
                  }`}
                />
                <div className="min-w-0">
                  <div className="truncate text-xs font-semibold">{item.label}</div>
                  <div className="truncate text-[10px] text-zinc-500">{item.sub}</div>
                </div>
              </button>
            );
          })}

        </nav>

        {/* Sidebar Connection Card */}
        <div className="border-t border-white/[0.06] p-3">
          <div className="rounded-xl border border-white/[0.07] bg-black/30 p-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[11px] font-medium text-zinc-400">游戏桥状态</span>
              <Badge
                tone={status?.connected ? "emerald" : "neutral"}
                dot
                pulse={Boolean(status?.connected)}
              >
                {status?.connected ? "已连接" : "离线"}
              </Badge>
            </div>
            <div className="mt-1.5 truncate font-mono text-[10.5px] text-zinc-500">
              {status?.bridgeAddr || "127.0.0.1:18770"}
            </div>
            {status?.runningTask && (
              <div className="mt-2 truncate rounded-lg bg-rose-500/15 px-2 py-1 text-[10.5px] text-rose-300">
                运行中: {status.runningTask}
              </div>
            )}
          </div>
        </div>
      </aside>

      {/* Main Column */}
      <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
        {/* Compact Top Action Bar */}
        <header className="flex h-14 shrink-0 items-center justify-between gap-4 border-b border-white/[0.07] bg-[#0b0e15]/60 px-6 backdrop-blur-md">
          <div className="flex items-center gap-3 min-w-0">
            <h1 className="truncate text-sm font-semibold text-white">
              {currentNavMeta.label}
            </h1>
            <span className="hidden text-xs text-zinc-500 sm:inline">
              {currentNavMeta.sub}
            </span>
            {taskBusy && (
              <Badge tone="rose" dot pulse>
                任务执行中
              </Badge>
            )}
          </div>

          <div className="flex items-center gap-2 shrink-0">
            {!status?.connected ? (
              <button
                onClick={async () => {
                  try {
                    await api.connectBridge();
                    await refreshStatus();
                    notify("已连接到 GakumasPilotBridge", "success");
                  } catch (e) {
                    notify(`连接失败: ${e}`, "error");
                  }
                }}
                className="inline-flex items-center gap-1.5 rounded-xl bg-rose-600 px-3 py-1.5 text-xs font-semibold text-white shadow hover:bg-rose-500"
              >
                <Plug className="h-3.5 w-3.5" /> 连接游戏
              </button>
            ) : (
              <button
                onClick={async () => {
                  await api.disconnectBridge();
                  await refreshStatus();
                  notify("已断开游戏桥", "info");
                }}
                className="inline-flex items-center gap-1.5 rounded-xl border border-white/[0.1] bg-white/[0.04] px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/[0.08]"
              >
                <PlugZap className="h-3.5 w-3.5 text-emerald-400" /> 断开
              </button>
            )}

            <button
              onClick={async () => {
                try {
                  const msg = await api.launchGame();
                  notify(msg, "success");
                } catch (e) {
                  notify(`${e}`, "error");
                }
              }}
              className="inline-flex items-center gap-1.5 rounded-xl border border-white/[0.1] bg-white/[0.04] px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/[0.08]"
            >
              <Rocket className="h-3.5 w-3.5 text-rose-400" /> 启动游戏
            </button>

            <button
              onClick={handleStop}
              className="inline-flex items-center gap-1.5 rounded-xl border border-amber-500/35 bg-amber-500/12 px-3 py-1.5 text-xs font-medium text-amber-200 hover:bg-amber-500/20"
            >
              <Square className="h-3 w-3 fill-current" /> 停止
            </button>
          </div>
        </header>

        {/* Human Handoff Banner */}
        {status?.pausedHandoff && (
          <div className="flex shrink-0 items-center justify-between gap-3 border-b border-amber-500/30 bg-amber-500/12 px-6 py-2.5 text-xs text-amber-100">
            <div className="flex items-center gap-2">
              <AlertTriangle className="h-4 w-4 shrink-0 text-amber-400" />
              <span>已暂停等待人工接管：{status.pausedHandoff}</span>
            </div>
            <button
              onClick={async () => {
                await api.resumeHandoff();
                await refreshStatus();
                notify("已恢复自动执行", "success");
              }}
              className="shrink-0 rounded-lg bg-amber-400 px-3 py-1 font-semibold text-zinc-950 hover:bg-amber-300"
            >
              我已处理，继续执行
            </button>
          </div>
        )}

        {/* Active View Content */}
        <main className="min-h-0 flex-1 overflow-auto p-6">
          {nav === "overview" && (
            <OverviewView
              status={status}
              manifests={manifests}
              busy={taskBusy}
              luaOutput={luaOutput}
              luaError={luaError}
              onRefresh={async () => {
                try {
                  await api.refreshState();
                  await refreshStatus();
                } catch (e) {
                  notify(`刷新失败: ${e}`, "error");
                }
              }}
              onRunScript={handleRunScript}
              onOpenLua={devMode ? (p) => handleOpenScript(p, true) : undefined}
              onOpenConfig={(m) => m.id === "daily.shop" || m.id === "daily.contest" || m.id === "events.tower" ? setNav(m.id) : handleOpenConfig(m.relPath)}
              notify={notify}
            />
          )}

          {nav === "configs" && (
            <ScriptConfigView
              manifests={manifests}
              initialScript={configInitialScript}
              onReloadManifests={async () => {
                await reloadManifests();
                notify("脚本配置 Schema 已刷新", "info");
              }}
              onOpenLua={devMode ? (p) => handleOpenScript(p, true) : undefined}
              onOpenTask={setNav}
              notify={notify}
            />
          )}

          {TaskView && !task && (
            <div className="text-sm text-zinc-400">找不到任务 {nav}。请检查脚本目录与 Lua 语法。</div>
          )}
          {TaskView && task && (
            <TaskView
              manifest={task}
              connected={Boolean(status?.connected)}
              busy={taskBusy}
              onRefreshStatus={refreshStatus}
              onOpenConfig={handleOpenConfig}
              onOpenLua={devMode ? (p) => handleOpenScript(p, true) : undefined}
              notify={notify}
            />
          )}

          {nav === "events.tower" && (tower ? (
            <TowerView manifest={tower} status={status} busy={taskBusy} run={towerRun}
              onRun={handleRunScript} onStop={handleStop} notify={notify} />
          ) : <div className="text-sm text-zinc-400">未找到偶像之路脚本，请检查 scripts/events/tower.lua。</div>)}

          <ContestView
            active={nav === "daily.contest"}
            game={status?.connected ? status.state : undefined}
            manifest={contest}
            challenge={challenge}
            busy={taskBusy}
            onRunScript={handleRunScript}
            onStop={handleStop}
            onRefreshStatus={refreshStatus}
            notify={notify}
          />

          {nav === "runs" && <RunsView notify={notify} />}

          {devMode && nav === "lua" && (
            <LuaStudioView
              scripts={scripts}
              selectedScript={selectedScript}
              editorCode={editorCode}
              dirty={editorCode !== savedCode}
              busy={taskBusy}
              luaOutput={luaOutput}
              luaError={luaError}
              snapshot={snapshot}
              onSnapshot={setSnapshot}
              onSelectScript={(p) => handleOpenScript(p, false)}
              onChangeCode={setEditorCode}
              onSave={handleSaveScript}
              onRun={() => handleRunScript(selectedScript)}
              onEval={handleEvalSnippet}
              onReloadList={reloadManifests}
            />
          )}

          {devMode && nav === "inspector" && (
            <InspectorView
              events={events}
              connected={Boolean(status?.connected)}
              onClearEvents={() => setEvents([])}
              onUseSnapshot={(json) => {
                setSnapshot(json);
                if (editorCode === savedCode) {
                  setSelectedScript("");
                  setEditorCode("return snapshot");
                  setSavedCode("");
                }
                setNav("lua");
              }}
              notify={notify}
            />
          )}

          {nav === "settings" && (
            <SettingsView
              config={config}
              onChangeConfig={setConfig}
              notify={notify}
            />
          )}
        </main>
      </div>

      <ToastStack
        toasts={toasts}
        onDismiss={(id) => setToasts((prev) => prev.filter((t) => t.id !== id))}
      />
    </div>
  );
}
