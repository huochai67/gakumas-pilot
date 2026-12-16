import { useEffect, useRef, useState } from "react";
import { Loader2, Square } from "lucide-react";
import { api, type GameSnapshot, type ScriptManifest, type TaskViewProps } from "../api";
import type { ChallengeReport, ContestResult, ContestState } from "../contest";
import { ContestChallenge } from "./ContestChallenge";
import { Badge, Card, CardHeader } from "../components/ui";
import { ContestResults } from "./ContestResults";

type Props = Pick<TaskViewProps, "busy" | "onRefreshStatus" | "notify"> & {
  active: boolean;
  game?: GameSnapshot;
  manifest?: ScriptManifest;
  challenge?: ChallengeReport | "running";
  onRunScript: (path: string, args: unknown) => Promise<void>;
  onStop: () => Promise<void>;
};
type Pending = "computing" | "stopping";
type Estimate = { revision: string; result: ContestResult };

const field = "mt-1.5 block w-36 rounded-lg border border-white/10 bg-black/30 px-3 py-2 text-sm tabular-nums text-zinc-100 outline-none focus:border-rose-400/60";

function waitingFor(game?: GameSnapshot) {
  if (!game) return "连接游戏后将自动同步赛前阵容。";
  if (game.screenState !== "PvpRateTop") return "请在游戏中打开竞技场对手列表。";
  if (game.loading !== false) return "正在等待竞技场加载完成。";
  if (game.layersActive !== false || game.errorSheetActive || game.advActive) return "请关闭游戏弹窗，返回对手列表后自动同步。";
  return "";
}

export function ContestView({ active, game, busy, manifest, challenge, onRunScript, onStop, onRefreshStatus, notify }: Props) {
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
  const waiting = challenging ? "正在自动挑战，结束后将重新同步对手。"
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

  const subtitle = current
    ? `排名 ${current.rank ?? "—"}  ·  积分 ${current.rate ?? "—"}  ·  剩余挑战 ${current.remainingChallenges} 次`
    : waiting || (syncError ? "同步失败，将自动重试。" : "正在同步双方阵容和舞台规则…");

  return (
    <div className="space-y-4 text-xs">
      <Card>
        <CardHeader title="赛前阵容" subtitle={subtitle} action={
          <Badge dot tone={current ? "emerald" : syncError ? "amber" : "neutral"}>
            {current ? "已同步" : waiting ? "等待同步" : syncError ? "等待重试" : "同步中"}
          </Badge>
        } />
        <div className="space-y-4 p-5">
          <div className="flex flex-wrap items-end gap-4">
            <label className="text-zinc-400">每位对手模拟场次
              <input type="number" className={field} min={1} max={65536} value={samples} disabled={running || challenging}
                onChange={(e) => {
                  setSampleInput(e.target.value);
                  setEstimate(undefined);
                  setError("");
                }} />
            </label>
            {running ? (
              <div role="status" className="ml-auto flex items-center gap-3 text-sky-200">
                <Loader2 className="h-4 w-4 animate-spin" />{pending === "stopping" ? "正在取消…" : "正在估算…"}
                {pending === "computing" && <button className="inline-flex items-center gap-1.5 rounded-lg border border-white/10 px-3 py-2 hover:bg-white/[0.08]" onClick={stop}><Square className="h-3 w-3" />取消估算</button>}
              </div>
            ) : (
              <button className="ml-auto rounded-lg bg-rose-600 px-5 py-2.5 font-medium text-white hover:bg-rose-500 disabled:opacity-45"
                disabled={busy || !current || invalid} onClick={calculate}>估算胜率</button>
            )}
          </div>
          <p className="text-zinc-400">每次估算都会重新随机抽样，结果可能略有波动。仅在本机模拟，不消耗挑战次数。</p>
          {invalid && <p className="text-amber-200">模拟场次须为 1 至 65536 的整数。</p>}
          {ready && syncError && <p role="alert" className="break-all text-amber-200">{syncError}</p>}
          {error && <p role="alert" className="break-all text-rose-300">{error}</p>}
        </div>
      </Card>
      {current && <ContestResults state={current}
        result={estimate?.revision === current.revision && estimate.result.samples === count ? estimate.result : undefined} />}
      {manifest && settings ? (
        <ContestChallenge
          manifest={manifest} initial={settings} samples={invalid ? undefined : count}
          remaining={current?.remainingChallenges} connected={!!game} busy={busy || running}
          challenge={challenge} notify={notify} onStop={onStop}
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
