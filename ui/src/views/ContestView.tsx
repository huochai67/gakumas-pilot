import { useEffect, useRef, useState } from "react";
import { ChartNoAxesColumn, Loader2, Square } from "lucide-react";
import { api, type GameSnapshot, type ScriptManifest, type TaskViewProps } from "../api";
import type { ChallengeReport, ContestResult, ContestState } from "../contest";
import { ContestChallenge } from "./ContestChallenge";
import { Card, CardHeader } from "../components/ui";
import { ContestResults } from "./ContestResults";

type Props = Pick<TaskViewProps, "busy" | "notify"> & {
  onRefreshStatus: () => Promise<void>;
  active: boolean;
  game?: GameSnapshot;
  manifest?: ScriptManifest;
  challenge?: ChallengeReport | "running";
  onRunScript: (path: string, args: unknown) => Promise<void>;
};
type Pending = "computing" | "stopping";
type Estimate = { revision: string; result: ContestResult };

const field = "w-28 rounded-lg border border-white/10 bg-black/30 px-3 py-2 text-[13px] tabular-nums text-zinc-100 outline-none focus:border-rose-400/60";

function waitingFor(game?: GameSnapshot) {
  if (!game) return "连接游戏并打开竞技场对手列表，即可估算胜率。";
  if (game.screenState !== "PvpRateTop") return "请在游戏中打开竞技场对手列表。";
  if (game.loading !== false) return "正在等待竞技场加载完成。";
  if (game.layersActive !== false || game.errorSheetActive || game.advActive) return "请关闭游戏弹窗，返回对手列表后自动同步。";
  return "";
}

export function ContestView({ active, game, busy, manifest, challenge, onRunScript, onRefreshStatus, notify }: Props) {
  const [visible, setVisible] = useState(!document.hidden);
  const [state, setState] = useState<ContestState>();
  const [syncError, setSyncError] = useState("");
  const [settings, setSettings] = useState<Record<string, unknown>>();
  const [configError, setConfigError] = useState("");
  const [sampleInput, setSampleInput] = useState<string>();
  const [estimate, setEstimate] = useState<Estimate>();
  const [pending, setPending] = useState<Pending>();
  const [error, setError] = useState("");
  const activeRequest = useRef<{ id: string; submitted: boolean } | null>(null);
  const reading = useRef<Promise<void> | null>(null);
  const challenging = challenge === "running";
  const waiting = challenging ? "挑战结束后将重新同步对手。"
    : waitingFor(game) || (busy && !pending ? "其他任务执行中，结束后自动同步。" : "");
  const ready = active && visible && !waiting;
  const running = !!pending;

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
    if (!ready) {
      setState(undefined);
      setSyncError("");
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
  }, [ready, running, game?.userId, game?.masterHash]);

  if (!active) return null;

  const samples = sampleInput ?? String(settings?.simulationSamples ?? manifest?.configDefaults.simulationSamples ?? "");
  const count = Number(samples);
  const invalid = !/^\d+$/.test(samples) || count < 1 || count > 65536;
  const current = ready ? state : undefined;

  async function calculate() {
    if (busy || pending || activeRequest.current || !current || invalid) return;
    const request = { id: crypto.randomUUID(), submitted: false };
    activeRequest.current = request;
    setPending("computing");
    setEstimate(undefined);
    setError("");
    try {
      await reading.current;
      if (activeRequest.current !== request) return;
      request.submitted = true;
      const result = await api.contest(request.id, current.revision, count);
      setEstimate({ revision: current.revision, result });
    } catch (e) {
      setError(`胜率估算未完成：${e}`);
    } finally {
      // Don't present a completed estimate until a fresh read confirms the same matchup.
      setState(undefined);
      activeRequest.current = null;
      setPending(undefined);
      void onRefreshStatus();
    }
  }

  async function stop() {
    const request = activeRequest.current;
    if (pending !== "computing" || !request) return;
    setPending("stopping");
    if (!request.submitted) {
      activeRequest.current = null;
      return;
    }
    try {
      const accepted = await api.cancelContest(request.id);
      if (!accepted && activeRequest.current === request) setPending("computing");
    } catch (e) {
      if (activeRequest.current !== request) return;
      setPending("computing");
      setError(`取消失败：${e}`);
    }
  }

  const result = current && estimate?.revision === current.revision && estimate.result.samples === count
    ? estimate.result : undefined;

  return (
    <div className="space-y-4 text-[13px]">
      <Card>
        <CardHeader title="胜率估算" icon={<ChartNoAxesColumn size={16} className="text-sky-300" />} action={current &&
          <div className="flex items-center gap-5 text-xs tabular-nums text-zinc-300">
            <span>排名 {current.rank ?? "—"}</span>
            <span>积分 {current.rate ?? "—"}</span>
            <span>我方战力 {current.ownPower.toLocaleString("zh-CN")}</span>
            <span className="text-rose-200">剩余挑战 {current.remainingChallenges} 次</span>
          </div>
        } />
        <div className="space-y-3 px-5 py-4">
          {!current && <p role={ready && syncError ? "alert" : "status"} className={ready && syncError ? "whitespace-pre-line break-words text-amber-200" : "text-zinc-300"}>
            {waiting || (syncError ? `同步失败，将自动重试。\n${syncError}` : "正在同步对手…")}
          </p>}
          {current && <ContestResults state={current} result={result} />}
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
            {running ? (
              <div role="status" className="ml-auto flex items-center gap-3 text-sky-200">
                <Loader2 className="h-4 w-4 animate-spin" />{pending === "stopping" ? "正在取消…" : "正在估算…"}
                {pending === "computing" && <button className="inline-flex items-center gap-1.5 rounded-lg border border-white/10 px-3 py-2 hover:bg-white/[0.08]" onClick={stop}><Square className="h-3 w-3" />取消估算</button>}
              </div>
            ) : (
              <button className="ml-auto rounded-lg border border-sky-400/25 bg-sky-500/10 px-4 py-2 font-medium text-sky-200 enabled:hover:bg-sky-500/20 disabled:opacity-45"
                disabled={busy || !current || invalid} onClick={calculate}>{result ? "重新估算" : "估算胜率"}</button>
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
    </div>
  );
}
