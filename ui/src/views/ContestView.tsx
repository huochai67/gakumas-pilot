import { useEffect, useRef, useState } from "react";
import { ChartNoAxesColumn, Loader2, Sparkles, Square } from "lucide-react";
import { api, type GameSnapshot, type ScriptManifest, type TaskViewProps } from "../api";
import {
  buildApplyFormationRequest,
  rivalLabels,
  type ChallengeReport,
  type ContestFormation as ContestFormationData,
  type ContestOptimizeOptions,
  type ContestOptimizeProgress,
  type ContestOptimizeResult,
  type ContestResult,
  type ContestState,
} from "../contest";
import { ContestChallenge } from "./ContestChallenge";
import { ContestFormation } from "./ContestFormation";
import { Card, CardHeader } from "../components/ui";
import { ContestResults } from "./ContestResults";

type Props = Pick<TaskViewProps, "busy" | "notify"> & {
  onRefreshStatus: () => Promise<void>;
  active: boolean;
  tab: TabKey;
  onTabChange: (tab: TabKey) => void;
  game?: GameSnapshot;
  manifest?: ScriptManifest;
  challenge?: ChallengeReport | "running";
  runningTask?: string | null;
  taskProgress?: unknown;
  stoppingTask: boolean;
  onRunScript: (path: string, args: unknown) => Promise<void>;
  onStopTask: () => Promise<void>;
};
type LocalOpKind = "computing" | "optimizing" | "applying";
type LocalOperation = {
  id: string;
  kind: LocalOpKind;
  submitted: boolean;
  stopping: boolean;
};
type TabKey = "match" | "formation";
type Estimate = { revision: string; result: ContestResult };
type Optimization = {
  revision: string;
  screenState?: string;
  userId?: string;
  masterHash?: string;
  appliedKey?: string;
  result: ContestOptimizeResult;
};

const field = "w-28 rounded-lg border border-white/10 bg-black/30 px-3 py-2 text-[13px] tabular-nums text-zinc-100 outline-none focus:border-rose-400/60";

function waitingForSync(game?: GameSnapshot) {
  if (!game) return "连接游戏并打开竞技场首页或编成页面，即可估算胜率或计算最优编成。";
  if (game.screenState !== "PvpRateTop" && game.screenState !== "PvpRateUnitEdit") {
    return "请在游戏中打开竞技场对手列表或编成页面。";
  }
  if (game.loading !== false) return "正在等待竞技场加载完成。";
  if (game.layersActive !== false || game.errorSheetActive || game.advActive) {
    return "请关闭游戏弹窗，返回竞技场页面后自动同步。";
  }
  return "";
}

function asOptimizeProgress(value: unknown): ContestOptimizeProgress | undefined {
  if (!value || typeof value !== "object") return undefined;
  const v = value as Record<string, unknown>;
  if (typeof v.phase !== "string" && typeof v.label !== "string") return undefined;
  return {
    phase: typeof v.phase === "string" ? v.phase : undefined,
    label: typeof v.label === "string" ? v.label : undefined,
    done: typeof v.done === "number" ? v.done : undefined,
    total: typeof v.total === "number" ? v.total : undefined,
  };
}

export function ContestView({
  active,
  tab,
  onTabChange,
  game,
  busy,
  manifest,
  challenge,
  runningTask,
  taskProgress,
  stoppingTask,
  onRunScript,
  onStopTask,
  onRefreshStatus,
  notify,
}: Props) {
  const [visible, setVisible] = useState(!document.hidden);
  const [state, setState] = useState<ContestState>();
  const [syncError, setSyncError] = useState("");
  const [settings, setSettings] = useState<Record<string, unknown>>();
  const [configError, setConfigError] = useState("");
  const [sampleInput, setSampleInput] = useState<string>();
  const [estimate, setEstimate] = useState<Estimate>();
  const [optimization, setOptimization] = useState<Optimization>();
  const [operation, setOperationState] = useState<LocalOperation | null>(null);
  const [error, setError] = useState("");
  const [optError, setOptError] = useState("");
  const [applyError, setApplyError] = useState("");
  const [liveProgress, setLiveProgress] = useState<ContestOptimizeProgress>();
  const operationRef = useRef<LocalOperation | null>(null);
  const reading = useRef<Promise<void> | null>(null);

  function currentOperation(): LocalOperation | null {
    return operationRef.current;
  }

  function setOperation(next: LocalOperation | null) {
    operationRef.current = next;
    setOperationState(next);
  }

  const externalEstimating = !operation && runningTask === "contest";
  const externalOptimizing = !operation && runningTask === "contest_optimize";
  const externalApplying = !operation && runningTask === "contest_apply";
  const externalContestTask = externalEstimating || externalOptimizing || externalApplying;
  const running = !!operation || externalContestTask;
  const estimating = operation?.kind === "computing" || externalEstimating;
  const optimizing = operation?.kind === "optimizing" || externalOptimizing;
  const applying = operation?.kind === "applying" || externalApplying;
  const stopping = operation?.stopping === true || (running && stoppingTask);
  const challenging = challenge === "running";
  const otherTaskBusy = busy && !running && !challenging;
  const waiting = challenging
    ? "挑战结束后将重新同步竞技场状态。"
    : waitingForSync(game) || (otherTaskBusy ? "其他任务执行中，结束后自动同步。" : "");
  const ready = active && visible && !waiting;

  useEffect(() => {
    setSettings(undefined);
    setConfigError("");
    setSampleInput(undefined);
    if (!active || !manifest) return;
    let closed = false;
    api.getScriptConfig(manifest.configNamespace, manifest.configDefaults).then((config) => {
      if (!closed) setSettings(config);
    }, (e) => {
      if (!closed) setConfigError(`读取挑战策略失败：${e}`);
    });
    return () => { closed = true; };
  }, [active, manifest]);

  useEffect(() => {
    const changed = () => setVisible(!document.hidden);
    document.addEventListener("visibilitychange", changed);
    return () => document.removeEventListener("visibilitychange", changed);
  }, []);

  useEffect(() => {
    if (!optimizing || !active || !visible) {
      if (!optimizing) setLiveProgress(undefined);
      return;
    }
    let closed = false;
    let timer: number | undefined;
    const poll = async () => {
      try {
        const st = await api.getStatus();
        if (!closed) {
          const progress = asOptimizeProgress(st.taskProgress);
          if (progress) setLiveProgress(progress);
          if (externalOptimizing && st.runningTask !== "contest_optimize") {
            void onRefreshStatus();
          }
        }
      } catch {
        // ignore transient polling error
      } finally {
        if (!closed) timer = window.setTimeout(poll, 450);
      }
    };
    void poll();
    return () => {
      closed = true;
      window.clearTimeout(timer);
    };
  }, [optimizing, externalOptimizing, active, visible, onRefreshStatus]);

  useEffect(() => {
    setOptimization((last) => {
      if (!last) return undefined;
      if (game?.userId && last.userId && game.userId !== last.userId) return undefined;
      if (game?.masterHash && last.masterHash && game.masterHash !== last.masterHash) return undefined;
      return last;
    });
  }, [game?.userId, game?.masterHash]);

  useEffect(() => {
    if (!ready) {
      setState(undefined);
      setSyncError("");
      return;
    }
    if (applying) {
      // Pause periodic pvp_state polling while applying a formation to avoid Unity main-thread contention.
      return;
    }
    // The bridge pushes screen and layer transitions, but not in-place team edits.
    let closed = false;
    let timer: number | undefined;
    let retry = 2000;
    async function sync() {
      if (closed) return;
      try {
        const next = await api.contestState();
        if (closed) return;
        setState(next);
        setEstimate((last) => last?.revision === next.revision ? last : undefined);
        setSyncError("");
        retry = 2000;
        timer = window.setTimeout(schedule, 5000);
      } catch (e) {
        if (closed) return;
        setState(undefined);
        setSyncError(String(e));
        timer = window.setTimeout(schedule, retry);
        retry = Math.min(retry * 2, 30000);
      }
    }
    function schedule() {
      // A quick leave/re-entry must wait for the old read, not reuse its result.
      reading.current = (reading.current ?? Promise.resolve()).then(sync);
    }
    // Starting a run already reads both teams. Recheck long runs and refresh on completion.
    if (running) {
      timer = window.setTimeout(schedule, 5000);
    } else {
      setState(undefined);
      schedule();
    }
    return () => { closed = true; window.clearTimeout(timer); };
  }, [ready, running, applying, game?.userId, game?.masterHash, game?.screenState]);

  if (!active) return null;

  const samples = sampleInput ?? String(settings?.simulationSamples ?? manifest?.configDefaults.simulationSamples ?? "");
  const count = Number(samples);
  const invalid = !/^\d+$/.test(samples) || count < 1 || count > 65536;
  const current = ready ? state : undefined;
  const onTopScreen = current?.screenState === "PvpRateTop";
  const topNoRivals = onTopScreen && current.rivals.length === 0;
  const currentForTop = onTopScreen && current.rivals.length > 0 ? current : undefined;

  async function calculate() {
    if (busy || running || currentOperation() || !currentForTop || invalid) return;
    const op: LocalOperation = { id: crypto.randomUUID(), kind: "computing", submitted: false, stopping: false };
    setOperation(op);
    setEstimate(undefined);
    setError("");
    try {
      await reading.current;
      const activeOp = currentOperation();
      if (activeOp?.id !== op.id || activeOp.stopping) return;
      operationRef.current = { ...activeOp, submitted: true };
      const result = await api.contest(op.id, currentForTop.revision, count);
      setEstimate({ revision: currentForTop.revision, result });
    } catch (e) {
      setError(`胜率估算未完成：${e}`);
    } finally {
      // Refresh App status before clearing local operation state so busy && !running never flashes stale.
      await onRefreshStatus();
      if (currentOperation()?.id === op.id) {
        // Don't present a completed estimate until a fresh read confirms the same matchup.
        setState(undefined);
        setOperation(null);
      }
    }
  }

  async function optimize(options: ContestOptimizeOptions) {
    if (busy || running || currentOperation() || !current) return;
    const op: LocalOperation = { id: crypto.randomUUID(), kind: "optimizing", submitted: false, stopping: false };
    setOperation(op);
    setOptError("");
    setApplyError("");
    setLiveProgress({ phase: "reading", label: "正在读取竞技场规则与记忆库", done: 0, total: 1 });
    try {
      await reading.current;
      const activeOp = currentOperation();
      if (activeOp?.id !== op.id || activeOp.stopping) return;
      operationRef.current = { ...activeOp, submitted: true };
      const result = await api.contestOptimize(op.id, current.revision, options);
      setOptimization({
        revision: current.revision,
        screenState: current.screenState,
        userId: game?.userId ?? undefined,
        masterHash: game?.masterHash ?? undefined,
        result,
      });
      let message = "计算完成，当前编成在独立复评中已是最优";
      if (result.improved) {
        if (
          result.objective === "rival_win_rate" &&
          result.winRate != null &&
          result.baselineWinRate != null
        ) {
          const pct = new Intl.NumberFormat("zh-CN", {
            style: "percent",
            maximumFractionDigits: 1,
          });
          const rivalLabel = result.targetRival
            ? `${rivalLabels[result.targetRival]}对手`
            : "目标对手";
          const delta = result.winRate - result.baselineWinRate;
          const deltaText =
            Math.abs(delta) >= 0.0005
              ? `，${delta >= 0 ? "+" : ""}${pct.format(delta)}`
              : "";
          message = `已找到更优编成（${rivalLabel}胜率 ${pct.format(result.baselineWinRate)} → ${pct.format(result.winRate)}${deltaText}）`;
        } else {
          message = `已找到更优编成（含加成总分 ${result.scoreWithBonusDelta >= 0 ? "+" : ""}${Math.round(result.scoreWithBonusDelta).toLocaleString("zh-CN")}）`;
        }
      }
      notify(message, "success");
    } catch (e) {
      setOptError(`最优编成计算未完成：${e}`);
    } finally {
      setLiveProgress(undefined);
      await onRefreshStatus();
      if (currentOperation()?.id === op.id) {
        setState(undefined);
        setOperation(null);
      }
    }
  }

  async function applyFormation(formation: ContestFormationData, key: string, label: string) {
    if (busy || running || currentOperation() || !current || !optimization) return;
    const op: LocalOperation = { id: crypto.randomUUID(), kind: "applying", submitted: false, stopping: false };
    setOperation(op);
    setApplyError("");
    try {
      await reading.current;
      const activeOp = currentOperation();
      if (activeOp?.id !== op.id) return;
      operationRef.current = { ...activeOp, submitted: true };
      const payload = buildApplyFormationRequest(optimization.result, formation);
      const applied = await api.contestApplyFormation(payload);
      setEstimate(undefined);
      setOptimization((last) =>
        last
          ? {
              ...last,
              revision: applied.revision,
              screenState: applied.screenState || last.screenState,
              appliedKey: key,
            }
          : undefined,
      );
      if (applied.alreadyMatched) {
        notify(`${label}已与当前游戏编成一致，无需更改`, "info");
      } else {
        notify(
          `已应用并核验${label}（综合战力 ${applied.previousPower.toLocaleString("zh-CN")} → ${applied.ownPower.toLocaleString("zh-CN")}）`,
          "success",
        );
      }
    } catch (e) {
      const msg = `应用编成未完成：${e}`;
      setApplyError(msg);
      notify(msg, "error");
    } finally {
      await onRefreshStatus();
      if (currentOperation()?.id === op.id) {
        setState(undefined);
        setOperation(null);
      }
    }
  }

  async function stop() {
    const op = currentOperation();
    if (op) {
      if (op.kind === "applying" || op.stopping) return;
      setOperation({ ...op, stopping: true });
      if (!op.submitted) return;
      try {
        const accepted = await api.cancelContest(op.id);
        const cur = currentOperation();
        if (!accepted && cur?.id === op.id) {
          setOperation({ ...cur, stopping: false });
        }
      } catch (e) {
        const cur = currentOperation();
        if (cur?.id !== op.id) return;
        setOperation({ ...cur, stopping: false });
        const msg = `取消失败：${e}`;
        if (op.kind === "optimizing") setOptError(msg);
        else setError(msg);
      }
      return;
    }
    if ((externalOptimizing || externalEstimating) && !stoppingTask) {
      void onStopTask();
    }
  }

  const result = currentForTop && estimate?.revision === currentForTop.revision && estimate.result.samples === count
    ? estimate.result : undefined;
  // Keep optimization blueprint visible while user opens PvpRateUnitEdit / memory picker
  // dialogs or applies slot changes one-by-one; flag it as stale instead of wiping it.
  // Don't flash stale during the transient re-sync right after optimize() clears `state`.
  const optResult = optimization?.result;
  const optStale =
    !!optimization &&
    (!ready ||
      !!syncError ||
      (!!optimization.screenState &&
        !!game?.screenState &&
        optimization.screenState !== game.screenState) ||
      (!!current && optimization.revision !== current.revision));
  const activeProgress = liveProgress ?? asOptimizeProgress(taskProgress);

  return (
    <div className="space-y-4 text-[13px]">
      <div className="flex flex-wrap items-center gap-2">
        <div role="tablist" aria-label="竞技场功能" className="inline-flex rounded-xl border border-white/[0.08] bg-[#131822] p-1">
          <button
            role="tab"
            type="button"
            aria-selected={tab === "match"}
            onClick={() => onTabChange("match")}
            className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-xs font-medium transition ${
              tab === "match"
                ? "bg-rose-500/18 text-rose-200"
                : "text-zinc-400 hover:text-zinc-200"
            }`}
          >
            <ChartNoAxesColumn className="h-3.5 w-3.5" />
            胜率估算与挑战
          </button>
          <button
            role="tab"
            type="button"
            aria-selected={tab === "formation"}
            onClick={() => onTabChange("formation")}
            className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-xs font-medium transition ${
              tab === "formation"
                ? "bg-rose-500/18 text-rose-200"
                : "text-zinc-400 hover:text-zinc-200"
            }`}
          >
            <Sparkles className="h-3.5 w-3.5" />
            最优编成计算
          </button>
        </div>

        {current && (
          <div className="ml-auto flex flex-wrap items-center gap-4 text-xs tabular-nums text-zinc-400">
            <span>排名 {current.rank ?? "—"}</span>
            <span>积分 {current.rate ?? "—"}</span>
            <span>我方战力 {current.ownPower.toLocaleString("zh-CN")}</span>
            <span className="text-rose-200">剩余挑战 {current.remainingChallenges} 次</span>
          </div>
        )}
      </div>

      {tab === "formation" ? (
        <ContestFormation
          state={current}
          waiting={waiting}
          syncError={syncError}
          busy={otherTaskBusy || estimating || challenging}
          running={optimizing}
          applying={applying}
          stopping={stopping}
          progress={activeProgress}
          result={optResult}
          resultStale={optStale}
          appliedKey={optimization?.appliedKey}
          error={optError}
          applyError={applyError}
          onCalculate={optimize}
          onApply={applyFormation}
          onStop={stop}
          onClearResult={() => {
            setOptimization(undefined);
            setApplyError("");
          }}
          notify={notify}
        />
      ) : (
        <>
          <Card>
            <CardHeader
              title="胜率估算"
              icon={<ChartNoAxesColumn size={16} className="text-sky-300" />}
            />
            <div className="space-y-3 px-5 py-4">
              {!currentForTop && (
                <div className="flex flex-wrap items-center gap-3">
                  <p
                    role={ready && syncError ? "alert" : "status"}
                    className={ready && syncError ? "whitespace-pre-line break-words text-amber-200" : "text-zinc-300"}
                  >
                    {current?.screenState === "PvpRateUnitEdit"
                      ? "当前位于编成页面，可直接切换至「最优编成计算」；返回对手列表即可估算胜率。"
                      : topNoRivals
                      ? "今日挑战次数已用完，当前无待挑战对手；可直接切换至「最优编成计算」优化编队。"
                      : waiting || (syncError ? `同步失败，将自动重试。\n${syncError}` : "正在同步对手…")}
                  </p>
                  {(current?.screenState === "PvpRateUnitEdit" || topNoRivals) && (
                    <button
                      type="button"
                      onClick={() => onTabChange("formation")}
                      className="inline-flex items-center gap-1.5 rounded-lg border border-rose-400/30 bg-rose-500/15 px-3 py-1.5 text-xs font-medium text-rose-200 hover:bg-rose-500/25"
                    >
                      <Sparkles className="h-3.5 w-3.5" />
                      前往最优编成
                    </button>
                  )}
                </div>
              )}
              {currentForTop && <ContestResults state={currentForTop} result={result} />}
              <div className="flex flex-wrap items-center gap-3">
                <label className="flex items-center gap-2 text-zinc-300">每位对手模拟场次
                  <input type="number" className={field} min={1} max={65536} value={samples} disabled={running || challenging}
                    onChange={(e) => {
                      setSampleInput(e.target.value);
                      setEstimate(undefined);
                      setError("");
                    }} />
                </label>
                <span className="text-xs text-zinc-400">随机模拟，结果可能波动，不消耗挑战次数。</span>
                {estimating ? (
                  <div role="status" className="ml-auto flex items-center gap-3 text-sky-200">
                    <Loader2 className="h-4 w-4 animate-spin" />{stopping ? "正在取消…" : "正在估算…"}
                    {!stopping && <button type="button" className="inline-flex items-center gap-1.5 rounded-lg border border-white/10 px-3 py-2 hover:bg-white/[0.08]" onClick={stop}><Square className="h-3 w-3" />取消估算</button>}
                  </div>
                ) : (
                  <button type="button" className="ml-auto rounded-lg border border-sky-400/25 bg-sky-500/10 px-4 py-2 font-medium text-sky-200 enabled:hover:bg-sky-500/20 disabled:opacity-45"
                    disabled={busy || running || challenging || !currentForTop || invalid} onClick={calculate}>{result ? "重新估算" : "估算胜率"}</button>
                )}
              </div>
              {invalid && <p className="text-amber-200">模拟场次须为 1 至 65,536 的整数。</p>}
              {error && <p role="alert" className="break-all text-rose-300">{error}</p>}
            </div>
          </Card>
          {manifest && settings ? (
            <ContestChallenge
              manifest={manifest} initial={settings} samples={invalid ? undefined : count}
              remaining={current?.remainingChallenges} connected={!!game} busy={busy || running}
              challenge={challenge} notify={notify}
              onRun={(args) => {
                setEstimate(undefined);
                setError("");
                return onRunScript(manifest.relPath, { ...args, returnHomeAfter: false });
              }}
            />
          ) : (
            <Card className="p-5 text-zinc-400">
              {!manifest ? "未找到竞技场脚本，自动挑战不可用。" : configError || "正在读取挑战策略…"}
            </Card>
          )}
        </>
      )}
    </div>
  );
}
