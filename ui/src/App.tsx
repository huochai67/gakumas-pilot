import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  AlertTriangle,
  Clock,
  Code2,
  LayoutDashboard,
  Layers3,
  Plug,
  Loader2,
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
import { ToastItem, ToastLevel, ToastStack } from "./components/ui";
import { OverviewView } from "./views/OverviewView";
import { RunsView } from "./views/RunsView";
import { InspectorView } from "./views/InspectorView";
import { SettingsView } from "./views/SettingsView";
import { ScriptConfigView } from "./views/ScriptConfigView";
import { ProduceView } from "./views/ProduceView";
import { ShopView } from "./views/ShopView";
import { ContestView } from "./views/ContestView";
import { TowerView, type TowerRun } from "./views/TowerView";
import { describeChallenge, type ChallengeReport } from "./contest";
import { describeTask, type TaskResult } from "./taskResult";

const LuaStudioView = lazy(() => import("./views/LuaStudioView").then(m => ({ default: m.LuaStudioView })));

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
  group: string;
  icon: React.ComponentType<{ className?: string }>;
}[] = [
  { id: "overview", label: "任务", group: "游戏", icon: LayoutDashboard },
  { id: "produce.run", label: "培育", group: "游戏", icon: Sparkles },
  { id: "daily.contest", label: "竞技场", group: "游戏", icon: Trophy },
  { id: "events.tower", label: "偶像之路", group: "游戏", icon: Layers3 },
  { id: "daily.shop", label: "商店", group: "游戏", icon: ShoppingBag },
  { id: "configs", label: "脚本配置", group: "管理", icon: SlidersHorizontal },
  { id: "runs", label: "运行记录", group: "管理", icon: Clock },
  { id: "settings", label: "设置", group: "管理", icon: Settings },
  { id: "lua", label: "Lua 编辑器", group: "开发", icon: Code2 },
  { id: "inspector", label: "游戏检查器", group: "开发", icon: Activity },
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
  const [launchPath, setLaunchPath] = useState<string>();
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const [lastResult, setLastResult] = useState<TaskResult>();
  const [checkingTower, setCheckingTower] = useState(false);
  const [connecting, setConnecting] = useState(false);
  const [launching, setLaunching] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [resuming, setResuming] = useState(false);
  const [runningName, setRunningName] = useState("");
  const [contestTab, setContestTab] = useState<"match" | "formation">("match");
  const main = useRef<HTMLElement>(null);
  const [challenge, setChallenge] = useState<ChallengeReport | "running">();
  const contest = manifests.find((m) => m.id === "daily.contest");
  const tower = manifests.find((m) => m.id === "events.tower");
  const [towerRun, setTowerRun] = useState<TowerRun>();

  const toastSeq = useRef(1);

  const notify = useCallback((message: string, level: ToastLevel = "info") => {
    const id = toastSeq.current++;
    setToasts((prev) => [...prev.filter(t => t.message !== message).slice(-1), { id, level, message }]);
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
      notify(`读取脚本列表失败，${e}`, "error");
    }
  }, [notify]);

  const loadAll = useCallback(async () => {
    try {
      const [st, sc, mf, cfg] = await Promise.all([
        api.getStatus(),
        api.listScripts(),
        api.listScriptManifests().catch((e) => {
          notify(`读取任务列表失败，${e}`, "error");
          return [];
        }),
        api.getConfig(),
      ]);
      setStatus(st);
      setScripts(sc);
      setManifests(mf);
      setConfig(cfg);
      // The engine reads its launch command once at startup. A saved change needs a restart.
      setLaunchPath(cfg.launch.executable?.trim());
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
    const unlistenHo = listen("pilot://handoff", refreshStatus);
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
  }, [loadAll, refreshStatus, reloadManifests]);

  const devMode = Boolean(config?.developer_mode);

  function canLeave() {
    return !main.current?.querySelector("[data-unsaved]") || window.confirm("离开本页将丢弃未保存的更改。确定离开？");
  }

  function navigate(next: NavKey) {
    if (next === nav || !canLeave()) return;
    if (next === "configs") setConfigInitialScript(null);
    setNav(next);
  }

  const currentView = useRef(nav);
  useEffect(() => {
    currentView.current = nav;
    main.current?.scrollTo(0, 0);
  }, [nav]);

  useEffect(() => {
    if (!devMode && (nav === "lua" || nav === "inspector")) {
      setNav("overview");
    }
  }, [devMode, nav]);

  const handleOpenScript = async (relPath: string, switchTab = false) => {
    if (switchTab && !devMode) {
      notify("请先在设置中开启开发者选项", "info");
      return;
    }
    if (switchTab && !canLeave()) return;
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

  const taskBusy = checkingTower || !!runningName || !!status?.runningTask || !!status?.pausedHandoff;

  // Track submissions immediately, even while switching pages before the next status update.
  async function runTask(name: string, submit: () => Promise<LuaRunOutput>) {
    if (taskBusy) throw new Error("已有任务在运行");
    setRunningName(name);
    try {
      return await submit();
    } finally {
      setRunningName("");
      void refreshStatus();
    }
  }

  const handleRunScript = async (relPath: string, args?: unknown) => {
    if (taskBusy) return;
    const isChallenge = relPath === contest?.relPath;
    const isTower = relPath === tower?.relPath;
    const manifest = manifests.find((m) => m.relPath === relPath);
    const name = manifest?.name || relPath;
    if (isChallenge) setChallenge("running");
    const fromEditor = nav === "lua";
    if (fromEditor) setLuaError(null);
    try {
      let confirmTowerRetire = false;
      if (manifest?.id === "events.tower") {
        setCheckingTower(true);
        const saved = await api.getScriptConfig(manifest.configNamespace, manifest.configDefaults);
        const effective = { ...saved, ...(typeof args === "object" ? args : {}) };
        const all = effective.characterId === "all";
        if (effective.autoRetire === true) {
          const next = all ? "随后切换下一位角色。" : "随后停止任务。";
          if (!window.confirm(`本次${all ? "全角色" : ""}爬塔允许自动弃考吗？首回合预计无法增加星数时将清除本场进度，今天不再挑战该层。${next}预测可能有误。`)) return;
          confirmTowerRetire = true;
        }
        args = effective;
        setTowerRun({ userId: status?.state.userId, running: true, target: String(effective.characterId) });
      }
      const out = await runTask(name, () => api.runScript(relPath, args ?? {}, false, confirmTowerRetire));
      if (fromEditor) setLuaOutput(out);
      if (isTower) setTowerRun({ userId: status?.state.userId, running: false, result: out.result });
      if (isChallenge) {
        const report = describeChallenge(out.result);
        setChallenge(report);
        notify(report.message, report.level);
        return;
      }
      if (manifest?.id === "daily.run_all" && contest) {
        const step = (out.result as Record<string, { result?: unknown }> | null)?.[contest.id];
        if (step) setChallenge(describeChallenge(step.result));
      }
      const report = describeTask(manifest, out);
      if (nav === "overview") setLastResult(report);
      if (nav !== "overview" || currentView.current !== "overview" || main.current?.scrollTop) {
        notify(report.message, report.level);
      }
    } catch (e) {
      if (fromEditor) {
        setLuaOutput(null);
        setLuaError(String(e));
      }
      const message = isChallenge ? `自动挑战已停止，请核对游戏现场：${e}` : `${name}未完成，${e}`;
      if (nav === "overview") setLastResult({ level: "error", message: `${name}未完成`, error: String(e) });
      if (isTower) setTowerRun({ userId: status?.state.userId, running: false, error: String(e) });
      if (isChallenge) setChallenge({ level: "error", message });
      notify(message, "error");
    } finally {
      if (isTower) setCheckingTower(false);
    }
  };

  const handleStop = async () => {
    setStopping(true);
    try {
      await api.stopTask();
    } catch (e) {
      notify(`停止失败：${e}`, "error");
    } finally {
      await refreshStatus();
      setStopping(false);
    }
  };

  const handleEvalSnippet = async (code: string) => {
    setLuaError(null);
    try {
      const out = await runTask(snapshot === null ? "执行 Lua" : "离线调试", () =>
        snapshot === null ? api.evalLua(code) : api.evalOffline(code, JSON.parse(snapshot)));
      setLuaOutput(out);
      notify("代码片段执行完成", "success");
    } catch (e) {
      setLuaOutput(null);
      setLuaError(String(e));
      notify(`片段执行失败: ${e}`, "error");
    }
  };

  const currentNavMeta = NAV_ITEMS.find((n) => n.id === nav) ?? NAV_ITEMS[0];
  const TaskView = nav === "produce.run" ? ProduceView : nav === "daily.shop" ? ShopView : null;
  const task = TaskView && manifests.find((m) => m.id === nav);
  const running = manifests.find((entry) => entry.relPath === status?.runningTask || entry.id === status?.runningTask);
  const estimating = status?.runningTask === "contest";
  const optimizingContest = status?.runningTask === "contest_optimize";
  const applyingContest = status?.runningTask === "contest_apply";
  const contestInlineActive =
    nav === "daily.contest" &&
    !status?.pausedHandoff &&
    ((estimating && contestTab === "match") ||
      ((optimizingContest || applyingContest) && contestTab === "formation"));
  const activeName =
    runningName ||
    running?.name ||
    (estimating
      ? "胜率估算"
      : optimizingContest
      ? "最优编成计算"
      : applyingContest
      ? "应用竞技场编成"
      : status?.runningTask);
  const connected = !!status?.connected;
  const button = "inline-flex shrink-0 items-center justify-center gap-2 rounded-lg border border-white/10 bg-white/[0.035] px-3 py-2 text-xs font-medium text-zinc-200 enabled:hover:bg-white/[0.08] disabled:opacity-45";

  async function toggleConnection() {
    setConnecting(true);
    try {
      if (connected) await api.disconnectBridge();
      else await api.connectBridge();
    } catch (e) {
      notify(`${connected ? "断开" : "连接"}失败，${e}`, "error");
    } finally {
      await refreshStatus();
      setConnecting(false);
    }
  }

  async function launch() {
    setLaunching(true);
    try {
      await api.launchGame();
      notify("已启动游戏程序", "success");
    } catch (e) {
      notify(`启动失败，${e}`, "error");
    } finally {
      setLaunching(false);
    }
  }

  async function resume() {
    setResuming(true);
    try {
      await api.resumeHandoff();
      await refreshStatus();
    } catch (e) {
      notify(`恢复失败，${e}`, "error");
    } finally {
      setResuming(false);
    }
  }

  return (
    <div className="app-bg flex h-screen w-screen overflow-hidden text-zinc-100">
      <aside className="flex w-[188px] shrink-0 flex-col border-r border-white/[0.07] bg-[#0e1119] xl:w-[204px]">
        <div className="flex h-16 shrink-0 items-center gap-2.5 px-5 text-[15px] font-semibold tracking-tight">
          <span className="flex size-8 items-center justify-center rounded-xl bg-rose-500 text-white">
            <Rocket className="size-[17px]" />
          </span>
          Gakumas Pilot
        </div>
        <nav aria-label="主导航" className="flex-1 space-y-5 overflow-y-auto px-3 py-3">
          {(devMode ? ["游戏", "管理", "开发"] : ["游戏", "管理"]).map(group => (
            <div className="space-y-1" key={group}>
              <div className="mb-2 px-3 text-xs font-medium text-zinc-400">{group}</div>
              {NAV_ITEMS.filter(item => item.group === group).map(({ id, icon: Icon, label }) => (
                <button key={id} aria-current={nav === id ? "page" : undefined} onClick={() => navigate(id)}
                  className={`flex w-full items-center gap-3 rounded-lg px-3 py-2.5 text-left text-sm transition ${nav === id
                    ? "bg-rose-500/15 font-semibold text-rose-200" : "text-zinc-300 hover:bg-white/5 hover:text-white"}`}>
                  <Icon className={`size-4 ${nav === id ? "text-rose-300" : "text-zinc-400"}`} />
                  {label}
                  {id === "lua" && editorCode !== savedCode && <span aria-label="未保存" className="ml-auto size-2 rounded-full bg-amber-300" />}
                </button>
              ))}
            </div>
          ))}
        </nav>
      </aside>

      <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
        <header className="flex h-16 shrink-0 items-center gap-4 border-b border-white/[0.07] px-5 xl:px-6">
          <h1 className="mr-auto shrink-0 text-lg font-semibold">{currentNavMeta.label}</h1>
          {(activeName || status?.pausedHandoff) && !contestInlineActive && <div className="flex min-w-0 items-center gap-2">
            <div role="status" className="flex min-w-0 items-center gap-2 text-[13px] text-rose-200">
              {!status?.pausedHandoff && <Loader2 className="size-4 shrink-0 animate-spin" />}
              <span className="truncate">{activeName || "执行中"}</span>
            </div>
            {!applyingContest && <button disabled={stopping || resuming} onClick={handleStop}
              className="flex shrink-0 items-center gap-2 rounded-lg border border-amber-400/30 bg-amber-400/10 px-3 py-2 text-xs font-semibold text-amber-200 enabled:hover:bg-amber-400/20">
              <Square className="size-3 fill-current" />{stopping ? "正在停止…" : "停止任务"}
            </button>}
          </div>}
          {connected ? (
            <div className="flex shrink-0 items-center gap-3">
              <span title={status?.bridgeAddr} className="flex items-center gap-2 text-xs text-emerald-300">
                <span className="size-2 rounded-full bg-emerald-400" />已连接
              </span>
              <button className={button} disabled={connecting || taskBusy} onClick={toggleConnection}>
                {connecting ? "正在断开…" : "断开连接"}
              </button>
            </div>
          ) : (
            <div className="flex shrink-0 items-center gap-2">
              {launchPath && launchPath === config?.launch.executable?.trim() && <button disabled={launching} className={button} onClick={launch}>
                <Rocket className="size-3.5" />{launching ? "正在启动…" : "启动游戏"}
              </button>}
              <button onClick={toggleConnection} disabled={connecting} title={status?.bridgeAddr}
                className="flex items-center gap-2 rounded-lg bg-rose-600 px-3.5 py-2 text-xs font-semibold text-white enabled:hover:bg-rose-500 disabled:opacity-50">
                <Plug className="size-3.5" />{connecting ? "正在连接…" : "连接游戏"}
              </button>
            </div>
          )}
        </header>

        {status?.pausedHandoff && (
          <div role="alert" className="flex shrink-0 items-center justify-between gap-3 border-b border-amber-500/30 bg-amber-500/10 px-5 py-3 text-[13px] text-amber-100">
            <div className="flex min-w-0 items-center gap-2">
              <AlertTriangle className="size-4 shrink-0 text-amber-400" />
              <span className="max-h-28 overflow-auto break-words">任务已暂停，请在游戏中处理。{status.pausedHandoff}</span>
            </div>
            <button onClick={resume} disabled={resuming || stopping}
              className="shrink-0 rounded-lg bg-amber-400 px-3 py-2 text-xs font-semibold text-zinc-950 hover:bg-amber-300 disabled:opacity-50">
              {resuming ? "正在恢复…" : "已处理，继续执行"}
            </button>
          </div>
        )}

        <main ref={main} className="min-h-0 flex-1 overflow-auto p-5 xl:p-6">
          {nav === "overview" && (
            <OverviewView
              status={status}
              manifests={manifests.filter(m => !NAV_ITEMS.some(item => item.id === m.id))}
              busy={taskBusy}
              lastResult={lastResult}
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
              onOpenConfig={(m) => handleOpenConfig(m.relPath)}
              notify={notify}
            />
          )}

          {nav === "configs" && (
            <ScriptConfigView
              manifests={manifests}
              initialScript={configInitialScript}
              onReloadManifests={reloadManifests}
              onOpenLua={devMode ? (p) => handleOpenScript(p, true) : undefined}
              onOpenTask={navigate}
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
              runTask={(args) => runTask(task.name, () => api.runScript(task.relPath, args))}
              onOpenConfig={handleOpenConfig}
              onOpenLua={devMode ? (p) => handleOpenScript(p, true) : undefined}
              notify={notify}
            />
          )}

          {nav === "events.tower" && (tower ? (
            <TowerView manifest={tower} status={status} busy={taskBusy} run={towerRun}
              onRun={handleRunScript} notify={notify} />
          ) : <div className="text-sm text-zinc-400">未找到偶像之路脚本，请检查 scripts/events/tower.lua。</div>)}

          <ContestView
            active={nav === "daily.contest"}
            tab={contestTab}
            onTabChange={setContestTab}
            game={status?.connected ? status.state : undefined}
            manifest={contest}
            challenge={challenge}
            runningTask={status?.runningTask}
            taskProgress={status?.taskProgress}
            stoppingTask={stopping}
            busy={taskBusy}
            onRunScript={handleRunScript}
            onStopTask={handleStop}
            onRefreshStatus={refreshStatus}
            notify={notify}
          />

          {nav === "runs" && <RunsView manifests={manifests} notify={notify} />}

          {devMode && nav === "lua" && (
            <Suspense fallback={<p className="text-sm text-zinc-400">正在加载编辑器…</p>}>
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
            </Suspense>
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
