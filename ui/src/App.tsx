import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  AlertTriangle,
  Clock,
  Code2,
  LayoutDashboard,
  Plug,
  PlugZap,
  Puzzle,
  Rocket,
  Settings,
  ShoppingBag,
  SlidersHorizontal,
  Sparkles,
  Square,
} from "lucide-react";
import {
  api,
  BridgeEvent,
  ExamSessionSummary,
  LuaRunOutput,
  PilotConfig,
  RunStatusDto,
  ScriptEntry,
  ScriptManifest,
} from "./api";
import { Badge, ToastItem, ToastLevel, ToastStack } from "./components/ui";
import { OverviewView } from "./views/OverviewView";
import { ProduceView } from "./views/ProduceView";
import { RunsView } from "./views/RunsView";
import { LuaStudioView } from "./views/LuaStudioView";
import { InspectorView } from "./views/InspectorView";
import { SettingsView } from "./views/SettingsView";
import { ScriptConfigView } from "./views/ScriptConfigView";
import { ScriptUiView } from "./views/ScriptUiView";

type NavKey =
  | "overview"
  | "produce"
  | "configs"
  | "runs"
  | "lua"
  | "inspector"
  | "settings"
  | `ext:${string}`;

const NAV_ITEMS: {
  id: Exclude<NavKey, `ext:${string}`>;
  label: string;
  sub: string;
  icon: React.ComponentType<{ className?: string }>;
}[] = [
  { id: "overview", label: "总览 & 日常", sub: "控制中心与日常闭环", icon: LayoutDashboard },
  { id: "produce", label: "培育 & 考试", sub: "Open-GNRPA 实时求解", icon: Sparkles },
  { id: "configs", label: "脚本配置", sub: "声明式策略与 JSON", icon: SlidersHorizontal },
  { id: "runs", label: "运行记录", sub: "任务轨迹与排障导出", icon: Clock },
  { id: "lua", label: "Lua 策略台", sub: "热重载编辑器与调试", icon: Code2 },
  { id: "inspector", label: "事件 & 原语", sub: "NDJSON 流与直调台", icon: Activity },
  { id: "settings", label: "设置 & 护栏", sub: "SafetyGuard 与定时", icon: Settings },
];

function resolveExtensionIcon(icon?: string | null) {
  switch (icon) {
    case "shopping-bag":
      return ShoppingBag;
    case "sparkles":
      return Sparkles;
    case "sliders":
      return SlidersHorizontal;
    default:
      return Puzzle;
  }
}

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
  const [events, setEvents] = useState<BridgeEvent[]>([]);
  const [config, setConfig] = useState<PilotConfig | null>(null);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const [busy, setBusy] = useState<boolean>(false);

  // Produce & Exam live state
  const [produceState, setProduceState] = useState<Record<string, any> | null>(null);
  const [examState, setExamState] = useState<Record<string, any> | null>(null);
  const [examSession, setExamSession] = useState<ExamSessionSummary | null>(null);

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

  const refreshProduceAndExam = useCallback(async () => {
    try {
      const [sess, ps, ex] = await Promise.all([
        api.getExamSession().catch(() => null),
        status?.connected
          ? api.callBridge("produce_state", {}).catch(() => null)
          : Promise.resolve(null),
        status?.connected
          ? api.callBridge("exam_state", {}).catch(() => null)
          : Promise.resolve(null),
      ]);
      if (sess) setExamSession(sess);
      if (ps && typeof ps === "object") setProduceState(ps as Record<string, any>);
      if (ex && typeof ex === "object") setExamState(ex as Record<string, any>);
    } catch {
      // ignore
    }
  }, [status?.connected]);

  const reloadManifests = useCallback(async () => {
    try {
      const m = await api.listScriptManifests();
      setManifests(m);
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
    const timer = setInterval(() => {
      api.getStatus().then(setStatus).catch(() => {});
    }, 3000);
    return () => {
      clearInterval(timer);
      unlistenEv.then((f) => f());
      unlistenHo.then((f) => f());
    };
  }, [loadAll, notify]);

  useEffect(() => {
    if (nav !== "produce") return;
    refreshProduceAndExam();
    const t = setInterval(refreshProduceAndExam, 2200);
    return () => clearInterval(t);
  }, [nav, refreshProduceAndExam]);

  const handleOpenScript = async (relPath: string, switchTab = false) => {
    setSelectedScript(relPath);
    if (switchTab) setNav("lua");
    try {
      const content = await api.readScript(relPath);
      setEditorCode(content);
      setSavedCode(content);
    } catch (e) {
      notify(`读取脚本失败: ${e}`, "error");
    }
  };

  const handleSaveScript = async () => {
    try {
      await api.saveScript(selectedScript, editorCode);
      setSavedCode(editorCode);
      await reloadManifests();
      notify(`已保存并热重载: ${selectedScript}`, "success");
    } catch (e) {
      notify(`保存失败: ${e}`, "error");
    }
  };

  const handleOpenConfig = (relPath: string) => {
    setConfigInitialScript(relPath);
    setNav("configs");
  };

  const handleOpenExtension = (relPath: string) => {
    setNav(`ext:${relPath}`);
  };

  const handleRunScript = async (relPath: string, args?: unknown) => {
    setBusy(true);
    notify(`开始执行: ${relPath}`, "info");
    try {
      const out = await api.runScript(relPath, args ?? {});
      setLuaOutput(out);
      notify(`执行完成: ${relPath}`, "success");
    } catch (e) {
      notify(`执行失败: ${e}`, "error");
    } finally {
      setBusy(false);
      refreshStatus();
    }
  };

  const handleEvalSnippet = async () => {
    setBusy(true);
    try {
      const out = await api.evalLua(editorCode);
      setLuaOutput(out);
      notify("代码片段执行完成", "success");
    } catch (e) {
      notify(`片段执行失败: ${e}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const extensionManifests = manifests.filter(
    (m) => m.ui && m.ui.placement !== "hidden",
  );
  const activeExtension = nav.startsWith("ext:")
    ? extensionManifests.find((m) => `ext:${m.relPath}` === nav) ?? null
    : null;

  const currentNavMeta = activeExtension
    ? {
        label: activeExtension.ui?.title ?? activeExtension.name,
        sub: activeExtension.ui?.subtitle ?? activeExtension.relPath,
      }
    : NAV_ITEMS.find((n) => n.id === nav) ?? NAV_ITEMS[0];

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
          {NAV_ITEMS.map((item) => {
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

          {extensionManifests.length > 0 && (
            <div className="pt-3">
              <div className="mb-1.5 px-3 text-[10px] font-semibold uppercase tracking-wider text-zinc-500">
                脚本扩展
              </div>
              <div className="space-y-1">
                {extensionManifests.map((m) => {
                  const key: NavKey = `ext:${m.relPath}`;
                  const active = nav === key;
                  const ExtIcon = resolveExtensionIcon(m.ui?.icon);
                  return (
                    <button
                      key={key}
                      onClick={() => setNav(key)}
                      className={`group flex w-full items-center gap-3 rounded-xl px-3 py-2 text-left transition ${
                        active
                          ? "bg-gradient-to-r from-violet-500/20 to-rose-500/12 text-white ring-1 ring-violet-500/35"
                          : "text-zinc-400 hover:bg-white/[0.045] hover:text-zinc-100"
                      }`}
                    >
                      <ExtIcon
                        className={`h-4 w-4 shrink-0 ${
                          active
                            ? "text-violet-300"
                            : "text-zinc-500 group-hover:text-zinc-300"
                        }`}
                      />
                      <div className="min-w-0">
                        <div className="truncate text-xs font-semibold">
                          {m.ui?.title ?? m.name}
                        </div>
                        <div className="truncate text-[10px] text-zinc-500">
                          {m.ui?.subtitle ?? m.id}
                        </div>
                      </div>
                    </button>
                  );
                })}
              </div>
            </div>
          )}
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
            {busy && (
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
              onClick={async () => {
                await api.stopTask();
                notify("已发送紧急停止信号", "info");
              }}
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
              scripts={scripts}
              manifests={manifests}
              busy={busy}
              luaOutput={luaOutput}
              onRefresh={async () => {
                try {
                  await api.refreshState();
                  await refreshStatus();
                } catch (e) {
                  notify(`刷新失败: ${e}`, "error");
                }
              }}
              onRunScript={handleRunScript}
              onOpenLua={(p) => handleOpenScript(p, true)}
              onOpenConfig={handleOpenConfig}
              onOpenExtension={handleOpenExtension}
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
              onOpenLua={(p) => handleOpenScript(p, true)}
              onOpenExtension={handleOpenExtension}
              notify={notify}
            />
          )}

          {activeExtension && (
            <ScriptUiView
              manifest={activeExtension}
              connected={Boolean(status?.connected)}
              busy={busy}
              onRefreshStatus={refreshStatus}
              onOpenConfig={handleOpenConfig}
              onOpenLua={(p) => handleOpenScript(p, true)}
              notify={notify}
            />
          )}

          {nav === "produce" && (
            <ProduceView
              status={status}
              produceState={produceState}
              examState={examState}
              examSession={examSession}
              scripts={scripts}
              busy={busy}
              onRefresh={refreshProduceAndExam}
              onRunScript={handleRunScript}
              onOpenLua={(p) => handleOpenScript(p, true)}
              notify={notify}
            />
          )}

          {nav === "runs" && <RunsView notify={notify} />}

          {nav === "lua" && (
            <LuaStudioView
              scripts={scripts}
              selectedScript={selectedScript}
              editorCode={editorCode}
              dirty={editorCode !== savedCode}
              busy={busy}
              luaOutput={luaOutput}
              onSelectScript={(p) => handleOpenScript(p, false)}
              onChangeCode={setEditorCode}
              onSave={handleSaveScript}
              onRun={() => handleRunScript(selectedScript)}
              onEval={handleEvalSnippet}
              onReloadList={async () => {
                setScripts(await api.listScripts());
                await reloadManifests();
                notify("脚本列表与配置 Schema 已刷新", "info");
              }}
            />
          )}

          {nav === "inspector" && (
            <InspectorView
              events={events}
              connected={Boolean(status?.connected)}
              onClearEvents={() => setEvents([])}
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
