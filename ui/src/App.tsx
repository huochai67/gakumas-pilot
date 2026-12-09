import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  AlertTriangle,
  Code2,
  Cpu,
  Database,
  Download,
  Play,
  Plug,
  RefreshCw,
  Rocket,
  Save,
  Settings,
  ShieldCheck,
  Sparkles,
  Square,
  Terminal,
} from "lucide-react";
import {
  api,
  BridgeEvent,
  ExamSessionSummary,
  ExamSolveResult,
  LuaRunOutput,
  PilotConfig,
  RunStatusDto,
  ScriptEntry,
} from "./api";
import { LuaEditor } from "./components/LuaEditor";

type Tab = "dashboard" | "produce" | "lua" | "events" | "settings";

export default function App() {
  const [tab, setTab] = useState<Tab>("dashboard");
  const [status, setStatus] = useState<RunStatusDto | null>(null);
  const [scripts, setScripts] = useState<ScriptEntry[]>([]);
  const [selectedScript, setSelectedScript] = useState<string>("daily/run_all.lua");
  const [editorCode, setEditorCode] = useState<string>("");
  const [luaOutput, setLuaOutput] = useState<LuaRunOutput | null>(null);
  const [events, setEvents] = useState<BridgeEvent[]>([]);
  const [config, setConfig] = useState<PilotConfig | null>(null);
  const [toast, setToast] = useState<string>("");
  const [busy, setBusy] = useState<boolean>(false);

  // Direct bridge tester state
  const [callMethod, setCallMethod] = useState("state");
  const [callParams, setCallParams] = useState("{}");
  const [callResult, setCallResult] = useState<string>("");

  // Produce & Live Exam inspector state
  const [produceState, setProduceState] = useState<Record<string, any> | null>(null);
  const [examState, setExamState] = useState<Record<string, any> | null>(null);
  const [examSession, setExamSession] = useState<ExamSessionSummary | null>(null);
  const [solvePreview, setSolvePreview] = useState<ExamSolveResult | null>(null);
  const [solverBudgetMs, setSolverBudgetMs] = useState<number>(350);

  const refreshProduceAndExam = async () => {
    try {
      const [sess, ps, ex] = await Promise.all([
        api.getExamSession().catch(() => null),
        status?.connected ? api.callBridge("produce_state", {}).catch(() => null) : Promise.resolve(null),
        status?.connected ? api.callBridge("exam_state", {}).catch(() => null) : Promise.resolve(null),
      ]);
      if (sess) setExamSession(sess);
      if (ps && typeof ps === "object") setProduceState(ps as Record<string, any>);
      if (ex && typeof ex === "object") setExamState(ex as Record<string, any>);
    } catch {
      // ignore transient errors
    }
  };

  const notify = (msg: string) => {
    setToast(msg);
    setTimeout(() => setToast((cur) => (cur === msg ? "" : cur)), 4000);
  };

  const loadAll = async () => {
    try {
      const [st, sc, cfg] = await Promise.all([
        api.getStatus(),
        api.listScripts(),
        api.getConfig(),
      ]);
      setStatus(st);
      setScripts(sc);
      setConfig(cfg);
      if (sc.length > 0 && !editorCode) {
        const initial = sc.find((s) => s.relPath === "daily/run_all.lua") ?? sc[0];
        setSelectedScript(initial.relPath);
        const content = await api.readScript(initial.relPath);
        setEditorCode(content);
      }
    } catch (e) {
      notify(`初始化失败: ${e}`);
    }
  };

  useEffect(() => {
    loadAll();
    const unlistenEv = listen<BridgeEvent>("pilot://event", (ev) => {
      setEvents((prev) => [ev.payload, ...prev].slice(0, 200));
      api.getStatus().then(setStatus).catch(() => {});
    });
    const unlistenHo = listen<{ kind: string; reason: string }>("pilot://handoff", (ev) => {
      notify(`需要人工接管 [${ev.payload.kind}]: ${ev.payload.reason}`);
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
  }, []);

  const handleOpenScript = async (relPath: string) => {
    setSelectedScript(relPath);
    try {
      const content = await api.readScript(relPath);
      setEditorCode(content);
    } catch (e) {
      notify(`读取脚本失败: ${e}`);
    }
  };

  const handleSaveScript = async () => {
    try {
      await api.saveScript(selectedScript, editorCode);
      notify(`已保存并热生效: ${selectedScript}`);
    } catch (e) {
      notify(`保存失败: ${e}`);
    }
  };

  const handleRunScript = async (relPath: string) => {
    setBusy(true);
    try {
      const out = await api.runScript(relPath);
      setLuaOutput(out);
      notify(`执行完成: ${relPath}`);
    } catch (e) {
      notify(`执行失败: ${e}`);
    } finally {
      setBusy(false);
      api.getStatus().then(setStatus).catch(() => {});
    }
  };

  const handleEvalSnippet = async () => {
    setBusy(true);
    try {
      const out = await api.evalLua(editorCode);
      setLuaOutput(out);
      notify("代码片段执行完成");
    } catch (e) {
      notify(`片段执行失败: ${e}`);
    } finally {
      setBusy(false);
    }
  };

  const handleDirectCall = async () => {
    try {
      const parsed = JSON.parse(callParams || "{}");
      const res = await api.callBridge(callMethod, parsed);
      setCallResult(JSON.stringify(res, null, 2));
    } catch (e) {
      setCallResult(`ERROR: ${e}`);
    }
  };

  const dailyScripts = scripts.filter((s) => s.category === "daily");
  const produceScripts = scripts.filter((s) => s.category === "produce");

  useEffect(() => {
    if (tab !== "produce") return;
    refreshProduceAndExam();
    const t = setInterval(refreshProduceAndExam, 2500);
    return () => clearInterval(t);
  }, [tab, status?.connected]);

  return (
    <div className="flex h-screen flex-col bg-zinc-950 text-zinc-100">
      {/* Top Bar */}
      <header className="flex items-center justify-between border-b border-zinc-800 px-5 py-3">
        <div className="flex items-center gap-3">
          <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-rose-500/20 text-rose-400">
            <Rocket className="h-4 w-4" />
          </div>
          <div>
            <h1 className="text-sm font-semibold tracking-wide">gakumas-pilot</h1>
            <p className="text-xs text-zinc-400">0-LLM Rust + Lua 5.4 Autopilot</p>
          </div>
          <span
            className={`ml-3 inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-medium ${
              status?.connected
                ? "bg-emerald-500/15 text-emerald-400"
                : "bg-zinc-800 text-zinc-400"
            }`}
          >
            <span
              className={`h-1.5 w-1.5 rounded-full ${
                status?.connected ? "bg-emerald-400" : "bg-zinc-500"
              }`}
            />
            {status?.connected ? `已连接 (${status.bridgeAddr})` : "未连接游戏桥"}
          </span>
        </div>

        <div className="flex items-center gap-2">
          {!status?.connected ? (
            <button
              onClick={async () => {
                try {
                  await api.connectBridge();
                  setStatus(await api.getStatus());
                  notify("已连接到 GakumasPilotBridge");
                } catch (e) {
                  notify(`连接失败: ${e}`);
                }
              }}
              className="inline-flex items-center gap-1.5 rounded-md bg-rose-600 px-3 py-1.5 text-xs font-medium hover:bg-rose-500"
            >
              <Plug className="h-3.5 w-3.5" /> 连接游戏
            </button>
          ) : (
            <button
              onClick={async () => {
                await api.disconnectBridge();
                setStatus(await api.getStatus());
              }}
              className="inline-flex items-center gap-1.5 rounded-md border border-zinc-700 px-3 py-1.5 text-xs hover:bg-zinc-800"
            >
              断开
            </button>
          )}
          <button
            onClick={async () => {
              try {
                const msg = await api.launchGame();
                notify(msg);
              } catch (e) {
                notify(`${e}`);
              }
            }}
            className="inline-flex items-center gap-1.5 rounded-md border border-zinc-700 px-3 py-1.5 text-xs hover:bg-zinc-800"
          >
            <Rocket className="h-3.5 w-3.5" /> 启动游戏
          </button>
          <button
            onClick={async () => {
              await api.stopTask();
              notify("已发送停止信号");
            }}
            className="inline-flex items-center gap-1.5 rounded-md border border-amber-700/60 bg-amber-500/10 px-3 py-1.5 text-xs text-amber-300 hover:bg-amber-500/20"
          >
            <Square className="h-3.5 w-3.5" /> 停止任务
          </button>
        </div>
      </header>

      {/* Human Handoff Banner */}
      {status?.pausedHandoff && (
        <div className="flex items-center justify-between border-b border-amber-500/30 bg-amber-500/10 px-5 py-2.5 text-xs text-amber-200">
          <div className="flex items-center gap-2">
            <AlertTriangle className="h-4 w-4 text-amber-400" />
            <span>已暂停等待人工接管：{status.pausedHandoff}</span>
          </div>
          <button
            onClick={async () => {
              await api.resumeHandoff();
              setStatus(await api.getStatus());
            }}
            className="rounded bg-amber-500 px-3 py-1 font-medium text-zinc-950 hover:bg-amber-400"
          >
            我已处理，继续执行
          </button>
        </div>
      )}

      {/* Navigation Tabs */}
      <nav className="flex gap-1 border-b border-zinc-800 px-5 pt-2">
        {[
          { id: "dashboard", label: "仪表盘 & 日常", icon: ShieldCheck },
          { id: "produce", label: "培育 & 考试 (Open-GNRPA)", icon: Sparkles },
          { id: "lua", label: "Lua 调试台", icon: Code2 },
          { id: "events", label: "实时事件流 & 原语", icon: Activity },
          { id: "settings", label: "设置 & 护栏", icon: Settings },
        ].map((item) => {
          const Icon = item.icon;
          const active = tab === item.id;
          return (
            <button
              key={item.id}
              onClick={() => setTab(item.id as Tab)}
              className={`inline-flex items-center gap-1.5 border-b-2 px-3 py-2 text-xs font-medium transition ${
                active
                  ? "border-rose-500 text-rose-300"
                  : "border-transparent text-zinc-400 hover:text-zinc-200"
              }`}
            >
              <Icon className="h-3.5 w-3.5" />
              {item.label}
            </button>
          );
        })}
      </nav>

      {/* Main Content */}
      <main className="flex-1 overflow-auto p-5">
        {tab === "dashboard" && (
          <div className="grid grid-cols-1 gap-5 lg:grid-cols-3">
            {/* Live Snapshot Card */}
            <section className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4">
              <div className="mb-3 flex items-center justify-between">
                <h2 className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
                  游戏实时快照
                </h2>
                <button
                  onClick={async () => {
                    try {
                      await api.refreshState();
                      setStatus(await api.getStatus());
                    } catch (e) {
                      notify(`刷新失败: ${e}`);
                    }
                  }}
                  className="text-zinc-400 hover:text-zinc-200"
                >
                  <RefreshCw className="h-3.5 w-3.5" />
                </button>
              </div>
              <dl className="space-y-2 text-xs">
                <Row k="画面 (screen)" v={status?.state.screen || "-"} />
                <Row k="原生状态" v={status?.state.screenState || "-"} />
                <Row k="顶层弹窗" v={status?.state.topLayer || "(none)"} />
                <Row k="加载中" v={String(status?.state.loading ?? false)} />
                <Row k="错误弹窗" v={String(status?.state.errorSheetActive ?? false)} />
                <Row k="玩家" v={status?.state.userName || status?.state.userId || "-"} />
                <Row k="MasterPack (.gkmp)" v={status?.masterLoaded ? "已加载" : "未加载"} />
                <Row k="Run ID" v={status?.currentRunId || "-"} />
              </dl>
              <div className="mt-4 flex flex-wrap gap-2">
                <button
                  onClick={async () => {
                    try {
                      await api.syncMasterPack(false);
                      setStatus(await api.getStatus());
                      notify(".gkmp 同步完成");
                    } catch (e) {
                      notify(`同步失败: ${e}`);
                    }
                  }}
                  className="inline-flex items-center gap-1 rounded-md border border-zinc-700 px-2.5 py-1.5 text-xs hover:bg-zinc-800"
                >
                  <Database className="h-3.5 w-3.5" /> 同步 .gkmp
                </button>
                <button
                  onClick={async () => {
                    try {
                      const p = await api.exportBundle();
                      notify(`排障包已导出: ${p}`);
                    } catch (e) {
                      notify(`导出失败: ${e}`);
                    }
                  }}
                  className="inline-flex items-center gap-1 rounded-md border border-zinc-700 px-2.5 py-1.5 text-xs hover:bg-zinc-800"
                >
                  <Download className="h-3.5 w-3.5" /> 导出排障包
                </button>
              </div>
            </section>

            {/* Daily Scripts */}
            <section className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4 lg:col-span-2">
              <div className="mb-3 flex items-center justify-between">
                <h2 className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
                  0-LLM 日常任务脚本（Lua 热重载）
                </h2>
                <button
                  disabled={busy}
                  onClick={() => handleRunScript("daily/run_all.lua")}
                  className="inline-flex items-center gap-1.5 rounded-md bg-emerald-600 px-3 py-1.5 text-xs font-medium hover:bg-emerald-500 disabled:opacity-50"
                >
                  <Play className="h-3.5 w-3.5" /> 一键运行全套日常
                </button>
              </div>

              <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-3">
                {dailyScripts.map((sc) => (
                  <button
                    key={sc.relPath}
                    disabled={busy}
                    onClick={() => handleRunScript(sc.relPath)}
                    className="flex items-center justify-between rounded-lg border border-zinc-800 bg-zinc-950/60 px-3 py-2.5 text-left text-xs hover:border-rose-500/50 hover:bg-zinc-900 disabled:opacity-50"
                  >
                    <span className="truncate font-mono">{sc.relPath}</span>
                    <Play className="h-3 w-3 shrink-0 text-zinc-500" />
                  </button>
                ))}
              </div>

              {luaOutput && (
                <div className="mt-4 rounded-lg border border-zinc-800 bg-zinc-950 p-3">
                  <div className="mb-1 text-xs font-medium text-zinc-400">
                    最近运行输出 ({luaOutput.script})
                  </div>
                  <pre className="max-h-48 overflow-auto font-mono text-xs text-zinc-300">
                    {luaOutput.logs.join("\n")}
                    {luaOutput.logs.length > 0 ? "\n---\n" : ""}
                    {JSON.stringify(luaOutput.result, null, 2)}
                  </pre>
                </div>
              )}
            </section>
          </div>
        )}

        {tab === "produce" && (
          <div className="space-y-5">
            {/* Control Strip */}
            <section className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800 bg-zinc-900/50 p-4">
              <div>
                <h2 className="text-xs font-semibold uppercase tracking-wider text-zinc-300">
                  0-LLM 培育自动化 & Open-GNRPA (全信息内存直连) 考试引擎
                </h2>
                <p className="mt-0.5 text-xs text-zinc-400">
                  日程规划 / 事件 / 奖励 / 商店由 Lua 热重载策略驱动；考试直连 Rust gakumas-engine open-gnrpa
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <label className="flex items-center gap-1.5 text-xs text-zinc-400">
                  求解预算(ms)
                  <input
                    type="number"
                    min={50}
                    max={2000}
                    step={50}
                    value={solverBudgetMs}
                    onChange={(e) => setSolverBudgetMs(Number(e.target.value) || 350)}
                    className="w-20 rounded border border-zinc-700 bg-zinc-950 px-2 py-1 font-mono text-xs text-zinc-200"
                  />
                </label>
                <button
                  disabled={busy}
                  onClick={() => handleRunScript("produce/run_produce.lua")}
                  className="inline-flex items-center gap-1.5 rounded-md bg-rose-600 px-3 py-1.5 text-xs font-medium hover:bg-rose-500 disabled:opacity-50"
                >
                  <Play className="h-3.5 w-3.5" /> 启动培育闭环
                </button>
                <button
                  disabled={busy}
                  onClick={() => handleRunScript("produce/exam_loop.lua")}
                  className="inline-flex items-center gap-1.5 rounded-md bg-emerald-600 px-3 py-1.5 text-xs font-medium hover:bg-emerald-500 disabled:opacity-50"
                >
                  <Cpu className="h-3.5 w-3.5" /> 仅打当前考试
                </button>
                <button
                  disabled={busy || !status?.connected}
                  onClick={async () => {
                    try {
                      const res = await api.solveLiveExam("open-gnrpa", solverBudgetMs);
                      setSolvePreview(res);
                      await refreshProduceAndExam();
                      notify(`求解建议: ${JSON.stringify(res.action)} (${res.elapsedMs.toFixed(1)}ms)`);
                    } catch (e) {
                      notify(`求解失败: ${e}`);
                    }
                  }}
                  className="inline-flex items-center gap-1.5 rounded-md border border-zinc-700 px-3 py-1.5 text-xs hover:bg-zinc-800 disabled:opacity-50"
                >
                  <Sparkles className="h-3.5 w-3.5" /> 单步求解预览
                </button>
                <button
                  onClick={refreshProduceAndExam}
                  className="inline-flex items-center gap-1 rounded-md border border-zinc-700 px-2.5 py-1.5 text-xs hover:bg-zinc-800"
                >
                  <RefreshCw className="h-3.5 w-3.5" /> 刷新
                </button>
              </div>
            </section>

            <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
              {/* Produce Progress Card */}
              <section className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4">
                <div className="mb-3 flex items-center justify-between">
                  <h3 className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
                    培育实况 (produce_state)
                  </h3>
                  <span
                    className={`rounded-full px-2 py-0.5 text-[11px] font-medium ${
                      produceState?.inProgress
                        ? "bg-emerald-500/15 text-emerald-400"
                        : "bg-zinc-800 text-zinc-400"
                    }`}
                  >
                    {produceState?.inProgress ? "进行中" : "未在培育"}
                  </span>
                </div>
                <dl className="space-y-1.5 text-xs">
                  <Row k="剧本" v={produceState?.produceName || produceState?.produceId || "-"} />
                  <Row k="偶像" v={produceState?.idolCardName || produceState?.characterName || "-"} />
                  <Row
                    k="进度"
                    v={
                      produceState?.inProgress
                        ? `W${produceState.week || 0} D${produceState.day || 0} (Step ${produceState.stepNumber || 0})`
                        : "-"
                    }
                  />
                  <Row k="状态 / 步骤" v={`${produceState?.status || "-"} / ${produceState?.stepType || "-"}`} />
                  <Row
                    k="体力 / P点数"
                    v={
                      produceState?.inProgress
                        ? `${produceState.stamina}/${produceState.maxStamina} | ${produceState.producePoint} PP`
                        : "-"
                    }
                  />
                  <Row
                    k="Vo / Da / Vi"
                    v={
                      produceState?.inProgress
                        ? `${produceState.vocal} / ${produceState.dance} / ${produceState.visual}`
                        : "-"
                    }
                  />
                </dl>
                {Array.isArray(produceState?.selectableOptions) && produceState.selectableOptions.length > 0 && (
                  <div className="mt-3">
                    <div className="mb-1 text-[11px] text-zinc-500">今日可选日程：</div>
                    <div className="flex flex-wrap gap-1.5">
                      {produceState.selectableOptions.map((opt: string, i: number) => (
                        <span
                          key={i}
                          className="rounded border border-zinc-700 bg-zinc-950 px-2 py-0.5 font-mono text-[11px] text-zinc-300"
                        >
                          {opt}
                        </span>
                      ))}
                    </div>
                  </div>
                )}
                {produceScripts.length > 0 && (
                  <div className="mt-4 border-t border-zinc-800 pt-3">
                    <div className="mb-2 text-[11px] text-zinc-500">培育 Lua 模块（点击在调试台编辑）：</div>
                    <div className="flex flex-wrap gap-1.5">
                      {produceScripts.map((sc) => (
                        <button
                          key={sc.relPath}
                          onClick={() => {
                            handleOpenScript(sc.relPath);
                            setTab("lua");
                          }}
                          className="rounded border border-zinc-800 bg-zinc-950 px-2 py-1 font-mono text-[11px] text-zinc-300 hover:border-rose-500/50"
                        >
                          {sc.relPath}
                        </button>
                      ))}
                    </div>
                  </div>
                )}
              </section>

              {/* Live Exam & Seedlock Solver Panel */}
              <section className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4">
                <div className="mb-3 flex items-center justify-between">
                  <h3 className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
                    实时考试 & Seedlock 求解器
                  </h3>
                  <div className="flex items-center gap-1.5">
                    {examSession?.seedLocked && (
                      <span className="rounded-full bg-indigo-500/20 px-2 py-0.5 text-[11px] font-medium text-indigo-300">
                        Seed Locked
                      </span>
                    )}
                    <span
                      className={`rounded-full px-2 py-0.5 text-[11px] font-medium ${
                        examState?.active
                          ? "bg-rose-500/15 text-rose-300"
                          : "bg-zinc-800 text-zinc-400"
                      }`}
                    >
                      {examState?.active ? `Turn ${examState.currentTurn}/${examState.limitTurn}` : "未在考试"}
                    </span>
                  </div>
                </div>

                <dl className="space-y-1.5 text-xs">
                  <Row
                    k="当前分数 / 目标"
                    v={
                      examState?.active
                        ? `${examState.score ?? 0} (Border: ${examState.clearBorder ?? 0})`
                        : "-"
                    }
                  />
                  <Row
                    k="体力 / 元气 / 指针"
                    v={
                      examState?.active
                        ? `HP ${examState.stamina}/${examState.maxStamina} | Block ${examState.block} | ${examState.stanceType || "None"}`
                        : "-"
                    }
                  />
                  <Row
                    k="求解引擎 / 来源"
                    v={examSession ? `${examSession.mode} (${examSession.lastSource || "-"})` : "-"}
                  />
                  <Row
                    k="最近决策 / 预期分"
                    v={
                      examSession?.stepCount
                        ? `${JSON.stringify(examSession.lastAction)} | exp=${
                            examSession.expectedScore != null ? Math.round(examSession.expectedScore) : "-"
                          }`
                        : "-"
                    }
                  />
                  <Row
                    k="耗时 / Rollouts"
                    v={
                      examSession?.stepCount
                        ? `${examSession.lastElapsedMs.toFixed(1)} ms (${examSession.lastRollouts} rollouts, 累计 ${examSession.totalComputeMs.toFixed(0)} ms)`
                        : "-"
                    }
                  />
                </dl>

                {Array.isArray(examState?.hand) && examState.hand.length > 0 && (
                  <div className="mt-3">
                    <div className="mb-1 text-[11px] text-zinc-500">当前手牌（绿=可出，灰=不可出）：</div>
                    <div className="flex flex-wrap gap-1.5">
                      {examState.hand.map((c: any, i: number) => (
                        <span
                          key={i}
                          className={`rounded border px-2 py-0.5 text-[11px] ${
                            c.playable === false
                              ? "border-zinc-800 bg-zinc-950 text-zinc-500 line-through"
                              : "border-emerald-500/40 bg-emerald-500/10 text-emerald-200"
                          }`}
                        >
                          [{i}] {c.name || c.id}
                          {c.upgradeCount > 0 ? "+" : ""}
                        </span>
                      ))}
                    </div>
                  </div>
                )}

                {Array.isArray(examState?.drinks) && examState.drinks.length > 0 && (
                  <div className="mt-2.5">
                    <div className="mb-1 text-[11px] text-zinc-500">P 饮料：</div>
                    <div className="flex flex-wrap gap-1.5">
                      {examState.drinks.map((d: any, i: number) => (
                        <span
                          key={i}
                          className="rounded border border-sky-500/30 bg-sky-500/10 px-2 py-0.5 text-[11px] text-sky-200"
                        >
                          [{i}] {d.name || d.id}
                        </span>
                      ))}
                    </div>
                  </div>
                )}

                {solvePreview && (
                  <div className="mt-3 rounded-lg border border-indigo-500/30 bg-zinc-950 p-2.5 text-xs">
                    <div className="font-medium text-indigo-300">
                      单步预览: {JSON.stringify(solvePreview.action)} ({solvePreview.source},{" "}
                      {solvePreview.elapsedMs.toFixed(1)}ms)
                    </div>
                  </div>
                )}
              </section>
            </div>
          </div>
        )}

        {tab === "lua" && (
          <div className="grid h-full grid-cols-12 gap-4">
            <aside className="col-span-3 flex flex-col rounded-xl border border-zinc-800 bg-zinc-900/50 p-3">
              <div className="mb-2 flex items-center justify-between">
                <span className="text-xs font-semibold text-zinc-400">scripts/</span>
                <button
                  onClick={() => api.listScripts().then(setScripts)}
                  className="text-zinc-400 hover:text-zinc-200"
                >
                  <RefreshCw className="h-3.5 w-3.5" />
                </button>
              </div>
              <div className="flex-1 space-y-1 overflow-auto">
                {scripts.map((s) => (
                  <button
                    key={s.relPath}
                    onClick={() => handleOpenScript(s.relPath)}
                    className={`w-full rounded px-2 py-1.5 text-left font-mono text-xs ${
                      selectedScript === s.relPath
                        ? "bg-rose-500/20 text-rose-300"
                        : "text-zinc-400 hover:bg-zinc-800 hover:text-zinc-200"
                    }`}
                  >
                    {s.relPath}
                  </button>
                ))}
              </div>
            </aside>

            <section className="col-span-9 flex flex-col gap-3">
              <div className="flex items-center justify-between">
                <span className="font-mono text-xs text-zinc-300">{selectedScript}</span>
                <div className="flex gap-2">
                  <button
                    onClick={handleSaveScript}
                    className="inline-flex items-center gap-1.5 rounded-md border border-zinc-700 px-3 py-1.5 text-xs hover:bg-zinc-800"
                  >
                    <Save className="h-3.5 w-3.5" /> 保存热重载
                  </button>
                  <button
                    disabled={busy}
                    onClick={() => handleRunScript(selectedScript)}
                    className="inline-flex items-center gap-1.5 rounded-md bg-emerald-600 px-3 py-1.5 text-xs font-medium hover:bg-emerald-500 disabled:opacity-50"
                  >
                    <Play className="h-3.5 w-3.5" /> 运行脚本
                  </button>
                  <button
                    disabled={busy}
                    onClick={handleEvalSnippet}
                    className="inline-flex items-center gap-1.5 rounded-md bg-rose-600 px-3 py-1.5 text-xs font-medium hover:bg-rose-500 disabled:opacity-50"
                  >
                    <Terminal className="h-3.5 w-3.5" /> 直接 Eval
                  </button>
                </div>
              </div>

              <div className="min-h-[320px] flex-1">
                <LuaEditor value={editorCode} onChange={setEditorCode} />
              </div>

              {luaOutput && (
                <pre className="max-h-40 overflow-auto rounded-lg border border-zinc-800 bg-zinc-950 p-3 font-mono text-xs text-zinc-300">
                  {luaOutput.logs.join("\n")}
                  {luaOutput.logs.length > 0 ? "\n---\n" : ""}
                  {JSON.stringify(luaOutput.result, null, 2)}
                </pre>
              )}
            </section>
          </div>
        )}

        {tab === "events" && (
          <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
            <section className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4">
              <h2 className="mb-3 text-xs font-semibold uppercase tracking-wider text-zinc-400">
                实时推送事件流 (NDJSON Push)
              </h2>
              <div className="max-h-[480px] space-y-1.5 overflow-auto font-mono text-xs">
                {events.length === 0 && (
                  <p className="text-zinc-500">暂无事件，连接游戏桥后将自动实时推送。</p>
                )}
                {events.map((ev) => (
                  <div
                    key={`${ev.seq}-${ev.tsMs}`}
                    className="rounded border border-zinc-800/80 bg-zinc-950 p-2"
                  >
                    <span className="text-rose-400">#{ev.seq}</span>{" "}
                    <span className="text-emerald-400">{ev.kind}</span>{" "}
                    <span className="text-zinc-400">{JSON.stringify(ev.payload)}</span>
                  </div>
                ))}
              </div>
            </section>

            <section className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4">
              <h2 className="mb-3 text-xs font-semibold uppercase tracking-wider text-zinc-400">
                受护栏保护的原语直调测试
              </h2>
              <div className="space-y-3">
                <input
                  value={callMethod}
                  onChange={(e) => setCallMethod(e.target.value)}
                  placeholder="method (e.g. state, daily_state, screen_goto)"
                  className="w-full rounded-md border border-zinc-700 bg-zinc-950 px-3 py-1.5 font-mono text-xs"
                />
                <textarea
                  value={callParams}
                  onChange={(e) => setCallParams(e.target.value)}
                  rows={4}
                  className="w-full rounded-md border border-zinc-700 bg-zinc-950 p-2.5 font-mono text-xs"
                />
                <button
                  onClick={handleDirectCall}
                  className="rounded-md bg-rose-600 px-3 py-1.5 text-xs font-medium hover:bg-rose-500"
                >
                  发送指令
                </button>
                <pre className="max-h-72 overflow-auto rounded-md border border-zinc-800 bg-zinc-950 p-3 font-mono text-xs text-zinc-300">
                  {callResult || "// 等待调用结果"}
                </pre>
              </div>
            </section>
          </div>
        )}

        {tab === "settings" && config && (
          <div className="max-w-2xl space-y-5 rounded-xl border border-zinc-800 bg-zinc-900/50 p-5 text-xs">
            <h2 className="text-sm font-semibold">核心与安全护栏配置 (pilot.toml)</h2>
            <div className="grid grid-cols-2 gap-3">
              <label className="space-y-1">
                <span className="text-zinc-400">游戏桥 TCP 地址</span>
                <input
                  value={config.bridge_addr}
                  onChange={(e) => setConfig({ ...config, bridge_addr: e.target.value })}
                  className="w-full rounded border border-zinc-700 bg-zinc-950 px-2.5 py-1.5 font-mono"
                />
              </label>
              <label className="space-y-1">
                <span className="text-zinc-400">CLI 本地控制口</span>
                <input
                  value={config.control_addr}
                  onChange={(e) => setConfig({ ...config, control_addr: e.target.value })}
                  className="w-full rounded border border-zinc-700 bg-zinc-950 px-2.5 py-1.5 font-mono"
                />
              </label>
            </div>

            <div className="space-y-2 border-t border-zinc-800 pt-3">
              <span className="font-semibold text-zinc-300">Rust 不可绕过安全护栏</span>
              <Toggle
                label="拦截所有钻石消耗（免费礼包除外）"
                checked={config.safety.block_jewel_spend}
                onChange={(v) =>
                  setConfig({ ...config, safety: { ...config.safety, block_jewel_spend: v } })
                }
              />
              <Toggle
                label="拦截放弃培育 / 破弃等破坏性操作"
                checked={config.safety.block_destructive}
                onChange={(v) =>
                  setConfig({ ...config, safety: { ...config.safety, block_destructive: v } })
                }
              />
              <Toggle
                label="遇到未读剧情暂停等待人工接管"
                checked={config.safety.handoff_on_unread_story}
                onChange={(v) =>
                  setConfig({
                    ...config,
                    safety: { ...config.safety, handoff_on_unread_story: v },
                  })
                }
              />
            </div>

            <div className="space-y-2 border-t border-zinc-800 pt-3">
              <span className="font-semibold text-zinc-300">一键启动与定时日常（不含凭证）</span>
              <input
                value={config.launch.executable ?? ""}
                onChange={(e) =>
                  setConfig({ ...config, launch: { ...config.launch, executable: e.target.value } })
                }
                placeholder="可选：游戏启动程序路径 (例如 E:\DMM\gakumas\gakumas.exe)"
                className="w-full rounded border border-zinc-700 bg-zinc-950 px-2.5 py-1.5 font-mono"
              />
              <div className="flex items-center gap-4">
                <Toggle
                  label="启用每日定时触发"
                  checked={config.schedule.enabled}
                  onChange={(v) =>
                    setConfig({ ...config, schedule: { ...config.schedule, enabled: v } })
                  }
                />
                <input
                  value={config.schedule.daily_time}
                  onChange={(e) =>
                    setConfig({
                      ...config,
                      schedule: { ...config.schedule, daily_time: e.target.value },
                    })
                  }
                  className="w-24 rounded border border-zinc-700 bg-zinc-950 px-2 py-1 font-mono"
                />
              </div>
            </div>

            <button
              onClick={async () => {
                try {
                  await api.saveConfig(config);
                  notify("配置已保存至 pilot.toml（部分网络端口修改需重启生效）");
                } catch (e) {
                  notify(`保存失败: ${e}`);
                }
              }}
              className="rounded-md bg-rose-600 px-4 py-2 font-medium hover:bg-rose-500"
            >
              保存配置
            </button>
          </div>
        )}
      </main>

      {/* Toast */}
      {toast && (
        <div className="fixed bottom-4 right-4 rounded-lg border border-zinc-700 bg-zinc-900 px-4 py-2.5 text-xs text-zinc-100 shadow-lg">
          {toast}
        </div>
      )}
    </div>
  );
}

function Row({ k, v }: { k: string; v: string }) {
  return (
    <div className="flex items-center justify-between gap-2 border-b border-zinc-800/60 pb-1.5">
      <dt className="text-zinc-400">{k}</dt>
      <dd className="truncate font-mono text-zinc-200">{v}</dd>
    </div>
  );
}

function Toggle({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (v: boolean) => void;
}) {
  return (
    <label className="flex cursor-pointer items-center gap-2">
      <input
        type="checkbox"
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
        className="accent-rose-500"
      />
      <span>{label}</span>
    </label>
  );
}
