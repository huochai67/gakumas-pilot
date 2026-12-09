import { useState } from "react";
import {
  Brain,
  Code2,
  Cpu,
  Flame,
  Heart,
  Play,
  RefreshCw,
  Shield,
  Sparkles,
  Zap,
} from "lucide-react";
import { api, ExamSessionSummary, ExamSolveResult, RunStatusDto, ScriptEntry } from "../api";
import { Badge, Card, CardHeader, MetricTile, StatProgressBar } from "../components/ui";

interface ProduceViewProps {
  status: RunStatusDto | null;
  produceState: Record<string, any> | null;
  examState: Record<string, any> | null;
  examSession: ExamSessionSummary | null;
  scripts: ScriptEntry[];
  busy: boolean;
  onRefresh: () => Promise<void>;
  onRunScript: (relPath: string, args?: unknown) => Promise<void>;
  onOpenLua: (relPath: string) => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

const SOLVER_MODES = [
  { id: "open-gnrpa", label: "Open-GNRPA", desc: "全信息内存直连（默认）" },
  { id: "seedlock-fast", label: "Seedlock-Fast", desc: "Zero-NN 盲搜锁种" },
  { id: "ismcts", label: "ISMCTS", desc: "信息集蒙特卡洛" },
] as const;

const SCENARIOS = [
  { id: "", label: "自动识别" },
  { id: "hajime", label: "初 (Hajime)" },
  { id: "nia", label: "N.I.A" },
  { id: "hif", label: "H.I.F" },
] as const;

function attrStyle(attr: string) {
  const t = attr.toLowerCase();
  if (t.includes("vocal") || t === "vo") {
    return {
      short: "Vo",
      pill: "bg-rose-500/20 text-rose-300 border-rose-500/35",
      activeRing: "ring-2 ring-rose-400",
    };
  }
  if (t.includes("dance") || t === "da") {
    return {
      short: "Da",
      pill: "bg-sky-500/20 text-sky-300 border-sky-500/35",
      activeRing: "ring-2 ring-sky-400",
    };
  }
  return {
    short: "Vi",
    pill: "bg-amber-500/20 text-amber-300 border-amber-500/35",
    activeRing: "ring-2 ring-amber-400",
  };
}

function formatActionLabel(action: unknown): string {
  if (!Array.isArray(action) || action.length === 0) return "-";
  const op = String(action[0]);
  if (op === "play") return `打出手牌 #${action[1]}`;
  if (op === "drink") return `使用饮料 #${action[1]}`;
  if (op === "end") return "结束回合";
  if (op === "select") return `选择卡牌 ${JSON.stringify(action[1])}`;
  return JSON.stringify(action);
}

export function ProduceView({
  status,
  produceState,
  examState,
  examSession,
  scripts,
  busy,
  onRefresh,
  onRunScript,
  onOpenLua,
  notify,
}: ProduceViewProps) {
  const [solverMode, setSolverMode] = useState<string>("open-gnrpa");
  const [solverBudgetMs, setSolverBudgetMs] = useState<number>(350);
  const [scenario, setScenario] = useState<string>("");
  const [solvePreview, setSolvePreview] = useState<ExamSolveResult | null>(null);
  const [solving, setSolving] = useState(false);

  const produceScripts = scripts.filter((s) => s.category === "produce");

  const runArgs = {
    solverMode,
    solverBudgetMs,
    ...(scenario ? { scenario } : {}),
  };

  const handleSolvePreview = async () => {
    if (!status?.connected) {
      notify("请先连接游戏桥", "error");
      return;
    }
    setSolving(true);
    try {
      const res = await api.solveLiveExam(solverMode, solverBudgetMs);
      setSolvePreview(res);
      await onRefresh();
      notify(
        `求解建议: ${formatActionLabel(res.action)} · ${res.elapsedMs.toFixed(1)}ms`,
        "success",
      );
    } catch (e) {
      notify(`单步求解失败: ${e}`, "error");
    } finally {
      setSolving(false);
    }
  };

  // Determine recommended card/drink index from preview or latest session action
  const activeRec = solvePreview?.action ?? examSession?.lastAction;
  const recPlayIdx =
    Array.isArray(activeRec) && activeRec[0] === "play" ? Number(activeRec[1]) : -1;
  const recDrinkIdx =
    Array.isArray(activeRec) && activeRec[0] === "drink" ? Number(activeRec[1]) : -1;

  const vo = Number(produceState?.vocal ?? 0);
  const da = Number(produceState?.dance ?? 0);
  const vi = Number(produceState?.visual ?? 0);
  const statCap = Math.max(1000, vo, da, vi);

  const examScore = Number(examState?.score ?? 0);
  const examBorder = Number(examState?.clearBorder ?? examState?.limitBorder ?? 0);

  return (
    <div className="space-y-5">
      {/* Control Deck */}
      <Card>
        <div className="flex flex-wrap items-center justify-between gap-4 p-4">
          <div className="flex flex-wrap items-center gap-3">
            {/* Solver Mode Segmented Control */}
            <div className="flex rounded-xl border border-white/[0.08] bg-black/30 p-1">
              {SOLVER_MODES.map((m) => {
                const active = solverMode === m.id;
                return (
                  <button
                    key={m.id}
                    onClick={() => setSolverMode(m.id)}
                    title={m.desc}
                    className={`rounded-lg px-3 py-1.5 text-xs font-medium transition ${
                      active
                        ? "bg-rose-600 text-white shadow"
                        : "text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    {m.label}
                  </button>
                );
              })}
            </div>

            {/* Scenario Select */}
            <select
              value={scenario}
              onChange={(e) => setScenario(e.target.value)}
              className="rounded-xl border border-white/[0.08] bg-black/35 px-3 py-1.5 text-xs text-zinc-200 outline-none focus:border-rose-500/50"
            >
              {SCENARIOS.map((sc) => (
                <option key={sc.id} value={sc.id} className="bg-[#11151f]">
                  剧本: {sc.label}
                </option>
              ))}
            </select>

            {/* Budget Control */}
            <label className="flex items-center gap-2 rounded-xl border border-white/[0.08] bg-black/35 px-3 py-1.5 text-xs text-zinc-400">
              <span>预算</span>
              <input
                type="range"
                min={50}
                max={1500}
                step={50}
                value={solverBudgetMs}
                onChange={(e) => setSolverBudgetMs(Number(e.target.value))}
                className="w-20 accent-rose-500"
              />
              <span className="w-12 text-right font-mono text-zinc-200 tabular-nums">
                {solverBudgetMs}ms
              </span>
            </label>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              disabled={busy || !status?.connected}
              onClick={() => onRunScript("produce/run_produce.lua", runArgs)}
              className="inline-flex items-center gap-1.5 rounded-xl bg-gradient-to-r from-rose-600 to-pink-600 px-3.5 py-2 text-xs font-semibold text-white shadow-md shadow-rose-950/40 hover:from-rose-500 hover:to-pink-500 disabled:opacity-40"
            >
              <Play className="h-3.5 w-3.5 fill-current" /> 启动培育闭环
            </button>
            <button
              disabled={busy || !status?.connected}
              onClick={() => onRunScript("produce/exam_loop.lua", runArgs)}
              className="inline-flex items-center gap-1.5 rounded-xl border border-emerald-500/30 bg-emerald-500/15 px-3.5 py-2 text-xs font-semibold text-emerald-200 hover:bg-emerald-500/25 disabled:opacity-40"
            >
              <Cpu className="h-3.5 w-3.5" /> 仅打当前考试
            </button>
            <button
              disabled={busy || solving || !status?.connected}
              onClick={handleSolvePreview}
              className="inline-flex items-center gap-1.5 rounded-xl border border-indigo-400/30 bg-indigo-500/15 px-3 py-2 text-xs font-medium text-indigo-200 hover:bg-indigo-500/25 disabled:opacity-40"
            >
              <Brain className="h-3.5 w-3.5" /> {solving ? "求解中…" : "单步预览"}
            </button>
            <button
              onClick={onRefresh}
              className="rounded-xl border border-white/[0.08] bg-white/[0.03] p-2 text-zinc-300 hover:bg-white/[0.08]"
              title="刷新培育与考试快照"
            >
              <RefreshCw className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </Card>

      {/* Main Split Grid */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Left: Produce State */}
        <Card className="xl:col-span-5">
          <CardHeader
            title="培育实况面板"
            subtitle={
              produceState?.idolCardName
                ? `${produceState.characterName || ""} · [${produceState.idolCardName}]`
                : "连接游戏后自动同步培育数据"
            }
            icon={<Sparkles className="h-4 w-4 text-rose-400" />}
            action={
              <Badge tone={produceState?.inProgress ? "emerald" : "neutral"} dot pulse={Boolean(produceState?.inProgress)}>
                {produceState?.inProgress ? "进行中" : produceState?.status || "未在培育"}
              </Badge>
            }
          />

          <div className="space-y-4 p-5">
            {/* Top Pills */}
            <div className="grid grid-cols-3 gap-2.5">
              <MetricTile
                label="剧本 / 进度"
                value={
                  produceState?.inProgress
                    ? `W${produceState.week || 0} D${produceState.day || 0}`
                    : produceState?.produceName || "-"
                }
                sub={`Step ${produceState?.stepNumber ?? 0} · ${produceState?.produceName || "-"}`}
              />
              <MetricTile
                label="P 点数"
                value={produceState?.producePoint ?? "-"}
                sub={produceState?.produceScore ? `评价分 ${produceState.produceScore}` : "商店 / 强化货币"}
                accent="text-amber-300"
              />
              <MetricTile
                label="体力"
                value={
                  produceState?.maxStamina
                    ? `${produceState.stamina ?? 0}/${produceState.maxStamina}`
                    : "-"
                }
                sub={produceState?.stepType || "-"}
                accent="text-emerald-300"
              />
            </div>

            {/* Vo / Da / Vi Signature Bars */}
            <div className="space-y-3 rounded-xl border border-white/[0.06] bg-black/25 p-4">
              <div className="flex items-center justify-between text-[11px] font-medium text-zinc-400">
                <span>三维属性与成长倍率</span>
                <span className="font-mono text-zinc-300">SUM {vo + da + vi}</span>
              </div>
              <StatProgressBar
                label="Vocal"
                value={vo}
                max={statCap}
                colorClass="bg-gradient-to-r from-rose-500 to-pink-400"
                badge={
                  produceState?.vocalGrowthRatePermil
                    ? `+${(produceState.vocalGrowthRatePermil / 10).toFixed(1)}%`
                    : undefined
                }
              />
              <StatProgressBar
                label="Dance"
                value={da}
                max={statCap}
                colorClass="bg-gradient-to-r from-sky-500 to-cyan-400"
                badge={
                  produceState?.danceGrowthRatePermil
                    ? `+${(produceState.danceGrowthRatePermil / 10).toFixed(1)}%`
                    : undefined
                }
              />
              <StatProgressBar
                label="Visual"
                value={vi}
                max={statCap}
                colorClass="bg-gradient-to-r from-amber-500 to-yellow-400"
                badge={
                  produceState?.visualGrowthRatePermil
                    ? `+${(produceState.visualGrowthRatePermil / 10).toFixed(1)}%`
                    : undefined
                }
              />
            </div>

            {/* Selectable Schedule Options */}
            {Array.isArray(produceState?.selectableOptions) &&
              produceState.selectableOptions.length > 0 && (
                <div>
                  <div className="mb-2 text-[11px] font-medium text-zinc-400">今日可选日程</div>
                  <div className="flex flex-wrap gap-1.5">
                    {produceState.selectableOptions.map((opt: string, i: number) => (
                      <span
                        key={i}
                        className="rounded-lg border border-white/[0.08] bg-white/[0.04] px-2.5 py-1 font-mono text-[11px] text-zinc-200"
                      >
                        {opt}
                      </span>
                    ))}
                  </div>
                </div>
              )}

            {/* Hot-reload Lua modules shortcut */}
            {produceScripts.length > 0 && (
              <div className="border-t border-white/[0.06] pt-3.5">
                <div className="mb-2 flex items-center gap-1.5 text-[11px] font-medium text-zinc-400">
                  <Code2 className="h-3.5 w-3.5" /> 培育 Lua 热重载策略模块
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {produceScripts.map((sc) => (
                    <button
                      key={sc.relPath}
                      onClick={() => onOpenLua(sc.relPath)}
                      className="rounded-lg border border-white/[0.07] bg-white/[0.03] px-2.5 py-1 font-mono text-[11px] text-zinc-300 transition hover:border-rose-500/40 hover:bg-rose-500/10 hover:text-rose-200"
                    >
                      {sc.relPath.replace("produce/", "")}
                    </button>
                  ))}
                </div>
              </div>
            )}
          </div>
        </Card>

        {/* Right: Live Exam Tactical Board */}
        <Card className="xl:col-span-7">
          <CardHeader
            title="实时考试战术板 & 求解器遥测"
            subtitle={
              examState?.active
                ? `${examState.stepType || "Exam"} · Seed ${examState.seed ?? "-"}`
                : "进入课程或审查后自动展示手牌、饮料与回合属性"
            }
            icon={<Cpu className="h-4 w-4 text-indigo-400" />}
            action={
              <div className="flex items-center gap-1.5">
                {examSession?.seedLocked && (
                  <Badge tone="indigo">
                    {examSession.lastSource?.startsWith("open-gnrpa:plan-cache")
                      ? "Plan Cache (0ms)"
                      : examSession.lastSource?.startsWith("open-gnrpa")
                        ? "Full-Info Memory"
                        : "Seed Locked"}
                  </Badge>
                )}
                <Badge tone={examState?.active ? "rose" : "neutral"} dot pulse={Boolean(examState?.active)}>
                  {examState?.active
                    ? `Turn ${examState.currentTurn}/${examState.limitTurn}`
                    : "未在考试"}
                </Badge>
              </div>
            }
          />

          <div className="space-y-4 p-5">
            {/* Score & Vitals */}
            <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
              <MetricTile
                label="当前分数"
                value={examState?.active ? examScore.toLocaleString() : "-"}
                sub={examBorder > 0 ? `目标线 ${examBorder.toLocaleString()}` : "无上限目标"}
                accent="text-rose-300"
              />
              <MetricTile
                label="体力 / 元气"
                value={
                  examState?.active
                    ? `${examState.stamina}/${examState.maxStamina}`
                    : "-"
                }
                sub={examState?.active ? `元气 Block ${examState.block ?? 0}` : "-"}
                accent="text-emerald-300"
              />
              <MetricTile
                label="指针 / 全力值"
                value={examState?.active ? examState.stanceType || "None" : "-"}
                sub={examState?.active ? `FPP ${examState.fullPowerPoint ?? 0}` : "-"}
                accent="text-sky-300"
              />
              <MetricTile
                label="预期终分"
                value={
                  examSession?.expectedScore != null
                    ? Math.round(examSession.expectedScore).toLocaleString()
                    : "-"
                }
                sub={
                  examSession?.stepCount
                    ? `${examSession.lastElapsedMs.toFixed(1)}ms · ${examSession.lastRollouts} rollouts`
                    : "等待求解"
                }
                accent="text-indigo-300"
              />
            </div>

            {/* Score progress bar if border exists */}
            {examState?.active && examBorder > 0 && (
              <StatProgressBar
                label="通关进度"
                value={examScore}
                max={examBorder}
                colorClass="bg-gradient-to-r from-rose-500 via-pink-500 to-indigo-500"
                badge={`${Math.min(999, Math.round((examScore / examBorder) * 100))}%`}
              />
            )}

            {/* Turn Targets Ribbon */}
            {Array.isArray(examState?.turnTargets) && examState.turnTargets.length > 0 && (
              <div>
                <div className="mb-2 text-[11px] font-medium text-zinc-400">
                  回合审查流行顺序（当前高亮）
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {examState.turnTargets.map((t: any, i: number) => {
                    const turnNum = t.turn ?? i + 1;
                    const isCur = turnNum === examState.currentTurn;
                    const isPast = turnNum < (examState.currentTurn ?? 1);
                    const st = attrStyle(String(t.type || "vocal"));
                    return (
                      <div
                        key={i}
                        className={`flex items-center gap-1 rounded-lg border px-2 py-1 text-[11px] font-mono ${st.pill} ${
                          isCur ? st.activeRing : ""
                        } ${isPast ? "opacity-35" : ""}`}
                      >
                        <span className="text-[10px] opacity-75">T{turnNum}</span>
                        <span className="font-semibold">{st.short}</span>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}

            {/* Hand Cards Visualizer */}
            <div>
              <div className="mb-2 flex items-center justify-between text-[11px] font-medium text-zinc-400">
                <span>当前手牌（{examState?.hand?.length ?? 0}）</span>
                {examState?.active && (
                  <span className="font-mono text-zinc-500">
                    牌库 {examState.deck?.length ?? 0} · 弃牌 {examState.grave?.length ?? 0} · 除外{" "}
                    {examState.lost?.length ?? 0}
                  </span>
                )}
              </div>
              {Array.isArray(examState?.hand) && examState.hand.length > 0 ? (
                <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
                  {examState.hand.map((c: any, i: number) => {
                    const playable = c.playable !== false;
                    const isRec = i === recPlayIdx;
                    return (
                      <div
                        key={i}
                        className={`relative rounded-xl border p-2.5 transition ${
                          isRec
                            ? "border-indigo-400/70 bg-indigo-500/15 shadow-lg shadow-indigo-950/50"
                            : playable
                              ? "border-emerald-500/30 bg-emerald-500/[0.07]"
                              : "border-white/[0.06] bg-black/30 opacity-55"
                        }`}
                      >
                        <div className="flex items-center justify-between gap-1">
                          <span className="font-mono text-[10px] text-zinc-400">#{i}</span>
                          <div className="flex items-center gap-1">
                            {c.upgradeCount > 0 && (
                              <span className="rounded bg-amber-500/20 px-1 font-mono text-[10px] font-bold text-amber-300">
                                +{c.upgradeCount}
                              </span>
                            )}
                            {isRec && (
                              <span className="rounded bg-indigo-500 px-1.5 py-0.5 text-[9px] font-bold text-white">
                                推荐
                              </span>
                            )}
                          </div>
                        </div>
                        <div
                          className={`mt-1 truncate text-xs font-semibold ${
                            playable ? "text-zinc-100" : "text-zinc-500 line-through"
                          }`}
                        >
                          {c.name || c.id}
                        </div>
                      </div>
                    );
                  })}
                </div>
              ) : (
                <div className="rounded-xl border border-dashed border-white/[0.08] bg-black/20 py-6 text-center text-xs text-zinc-500">
                  {examState?.active ? "手牌为空或正在抽牌动画中…" : "当前未在考试中"}
                </div>
              )}
            </div>

            {/* Drinks */}
            {Array.isArray(examState?.drinks) && examState.drinks.length > 0 && (
              <div>
                <div className="mb-2 text-[11px] font-medium text-zinc-400">P 饮料栏</div>
                <div className="flex flex-wrap gap-2">
                  {examState.drinks.map((d: any, i: number) => {
                    const isRec = i === recDrinkIdx;
                    return (
                      <div
                        key={i}
                        className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs ${
                          isRec
                            ? "border-indigo-400 bg-indigo-500/20 text-indigo-100"
                            : d.canUse === false
                              ? "border-white/[0.06] bg-black/30 text-zinc-500"
                              : "border-sky-500/30 bg-sky-500/10 text-sky-200"
                        }`}
                      >
                        <Zap className="h-3 w-3" />
                        <span className="font-mono text-[10px] opacity-70">[{i}]</span>
                        <span className="font-medium">{d.name || d.id}</span>
                        {isRec && (
                          <span className="ml-1 rounded bg-indigo-500 px-1 text-[9px] font-bold text-white">
                            推荐
                          </span>
                        )}
                      </div>
                    );
                  })}
                </div>
              </div>
            )}

            {/* Solver Decision Telemetry Banner */}
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-white/[0.07] bg-[#0b0e15] px-4 py-3 text-xs">
              <div className="flex items-center gap-2.5">
                <Flame className="h-4 w-4 text-rose-400" />
                <div>
                  <span className="text-zinc-400">最近决策：</span>
                  <span className="font-semibold text-zinc-100">
                    {solvePreview
                      ? formatActionLabel(solvePreview.action)
                      : examSession?.stepCount
                        ? formatActionLabel(examSession.lastAction)
                        : "等待首次求解"}
                  </span>
                </div>
              </div>
              <div className="flex items-center gap-3 font-mono text-[11px] text-zinc-400">
                <span className="inline-flex items-center gap-1">
                  <Shield className="h-3 w-3 text-indigo-400" />
                  {solvePreview?.source || examSession?.lastSource || solverMode}
                </span>
                <span className="inline-flex items-center gap-1">
                  <Heart className="h-3 w-3 text-rose-400" />
                  累计 {(examSession?.totalComputeMs ?? 0).toFixed(0)}ms
                </span>
              </div>
            </div>
          </div>
        </Card>
      </div>
    </div>
  );
}
