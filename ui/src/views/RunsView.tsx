import { useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronRight,
  Circle,
  Download,
  History,
  RefreshCw,
  Search,
} from "lucide-react";
import { api, RunEntryDto, RunStepEntry, ScriptManifest } from "../api";
import { Card, CardHeader } from "../components/ui";

interface RunsViewProps {
  manifests: ScriptManifest[];
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

function formatBytes(n: number) {
  if (n < 1024) return n + " B";
  if (n < 1024 * 1024) return (n / 1024).toFixed(1) + " KB";
  return (n / (1024 * 1024)).toFixed(2) + " MB";
}

function formatTime(ms: number) {
  if (!ms) return "—";
  return new Date(ms).toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function isError(step: RunStepEntry) {
  return step.ok === false || Boolean(step.errorCode);
}

function Step({ step }: { step: RunStepEntry }) {
  const [expanded, setExpanded] = useState(false);
  const failed = isError(step);
  const { params, summary } = step;
  const hasParams = params != null && (typeof params !== "object" || Object.keys(params).length > 0);
  return (
    <details className={"group rounded-lg border text-xs " +
      (failed ? "border-rose-500/35 bg-rose-950/25" : "border-white/[0.06] bg-black/20")}
      onToggle={(e) => setExpanded(e.currentTarget.open)}>
      <summary className="cursor-pointer list-none rounded-lg px-3 py-2.5 hover:bg-white/[0.04]">
        <div className="flex flex-wrap items-center gap-2">
          <ChevronRight className="size-3.5 text-zinc-400 group-open:rotate-90" />
          {failed ? <AlertTriangle aria-label="异常" className="size-3.5 text-rose-400" />
            : step.ok === true ? <CheckCircle2 aria-label="成功" className="size-3.5 text-emerald-400" />
            : <Circle aria-label="结果未知" className="size-3.5 text-zinc-500" />}
          {step.seq != null && <span className="font-mono text-zinc-400">#{step.seq}</span>}
          <span className="break-all font-mono font-medium text-zinc-100">{step.method || "未命名操作"}</span>
          {step.screen && <span className="break-all text-sky-300">{step.screen}</span>}
          {step.errorCode && <span className="break-all text-rose-300">{step.errorCode}</span>}
          {step.elapsedMs != null && <span className="ml-auto tabular-nums text-zinc-400">{step.elapsedMs} ms</span>}
        </div>
        {summary && summary !== "ok" && (
          <p className={"ml-5 mt-1.5 whitespace-pre-wrap break-all leading-relaxed " +
            (failed ? "text-rose-200" : "line-clamp-1 text-zinc-300 group-open:line-clamp-none")}>{summary}</p>
        )}
      </summary>
      {expanded && (
        <div className="space-y-2 border-t border-white/[0.06] px-3 py-2">
          <div className="flex flex-wrap gap-x-3 gap-y-1 break-all text-zinc-400">
            {step.tsMs && <span>{formatTime(step.tsMs)}</span>}
            {step.source && <span>来源 {step.source}</span>}
            {step.topLayer && step.topLayer !== "(none)" && <span>顶层 {step.topLayer}</span>}
          </div>
          {hasParams ? (
            <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-all rounded-lg bg-black/30 p-3 leading-relaxed text-zinc-300">
              {JSON.stringify(params, null, 2)}
            </pre>
          ) : <p className="text-zinc-400">无参数</p>}
        </div>
      )}
    </details>
  );
}

export function RunsView({ manifests, notify }: RunsViewProps) {
  const [runs, setRuns] = useState<RunEntryDto[]>([]);
  const [selectedId, setSelectedId] = useState("");
  const [steps, setSteps] = useState<RunStepEntry[] | null>(null);
  const [query, setQuery] = useState("");
  const [onlyErrors, setOnlyErrors] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const [loading, setLoading] = useState(true);
  const [listError, setListError] = useState("");
  const [stepsError, setStepsError] = useState("");
  const [exporting, setExporting] = useState(false);
  const [exported, setExported] = useState<{ id: string; path: string }>();
  const selected = runs.find((run) => run.runId === selectedId) ?? runs[0];

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setListError("");
    api.listRuns(40).then((list) => {
      if (!cancelled) setRuns(list);
    }).catch((e) => {
      if (!cancelled) setListError("读取运行记录失败，" + e);
    }).finally(() => {
      if (!cancelled) setLoading(false);
    });
    return () => { cancelled = true; };
  }, [refresh]);

  useEffect(() => {
    if (!selected) return;
    let cancelled = false;
    setSteps(null);
    setStepsError("");
    api.readRunSteps(selected.runId, 200).then((entries) => {
      if (!cancelled) setSteps(entries);
    }).catch((e) => {
      if (!cancelled) setStepsError("读取步骤失败，" + e);
    });
    return () => { cancelled = true; };
  }, [selected]);

  async function exportBundle() {
    if (exporting || !selected) return;
    setExporting(true);
    setExported(undefined);
    try {
      const path = await api.exportBundle(selected.runId);
      setExported({ id: selected.runId, path });
    } catch (e) {
      notify("导出失败，" + e, "error");
    } finally {
      setExporting(false);
    }
  }

  const term = query.trim().toLowerCase();
  const filtered = (steps ?? []).filter((s) => {
    if (onlyErrors && !isError(s)) return false;
    if (!term) return true;
    return [s.method, s.screen, s.summary, s.errorCode, s.topLayer, s.source].some((v) =>
      v?.toLowerCase().includes(term)) || JSON.stringify(s.params ?? {}).toLowerCase().includes(term);
  });

  const refreshButton = (
    <button type="button" disabled={loading} title="刷新运行记录和步骤" aria-label="刷新运行记录和步骤"
      onClick={() => setRefresh((n) => n + 1)}
      className="rounded-lg border border-white/10 bg-white/[0.03] p-2 text-zinc-300 hover:bg-white/[0.08]">
      <RefreshCw className={loading ? "size-3.5 animate-spin" : "size-3.5"} />
    </button>
  );

  if (!selected) {
    return (
      <Card className="flex items-center justify-center gap-3 p-12 text-sm text-zinc-400">
        <History className="size-4" />
        {listError || (loading ? "正在读取记录…" : "暂无运行记录")}
        {refreshButton}
      </Card>
    );
  }

  return (
    <div className="grid h-full grid-cols-[minmax(15rem,30%)_minmax(0,1fr)] gap-4">
      <Card className="flex min-h-0 flex-col overflow-hidden">
        <CardHeader title={"最近 " + runs.length + " 次运行"} action={refreshButton} />
        {listError && <p role="alert" className="break-all p-3 text-xs text-rose-300">{listError}</p>}
        <div className="flex-1 space-y-1.5 overflow-auto p-3">
          {runs.map((run) => {
            const active = run.runId === selected.runId;
            const label = run.runId.match(/^\d{8}_\d{6}_(.+)_[0-9a-f]{6}$/)?.[1];
            // Run IDs may contain a truncated or ambiguous path. Only translate exact, unique matches.
            const matches = manifests.filter(m => m.relPath.replace(/[^a-zA-Z0-9_-]/g, "_") === label);
            const name = matches.length === 1 ? matches[0].name : label;
            return (
              <button key={run.runId} title={run.runId} aria-current={active || undefined}
                onClick={() => setSelectedId(run.runId)}
                className={"block w-full rounded-xl border p-3 text-left text-xs transition " +
                  (active ? "border-rose-500/40 bg-rose-500/15"
                    : "border-transparent text-zinc-300 hover:bg-white/[0.05]")}>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[13px] font-semibold tabular-nums">{formatTime(run.modifiedMs)}</span>
                  {run.stepCount > 0 && <span className="text-zinc-300">{run.stepCount} 步</span>}
                </div>
                <div className="mt-1.5 flex justify-between gap-2 text-zinc-400">
                  <span className="truncate">{name || run.runId}</span>
                  <span className="shrink-0">{formatBytes(run.stepsBytes)}</span>
                </div>
              </button>
            );
          })}
        </div>
      </Card>

      <Card className="flex min-h-0 min-w-0 flex-col overflow-hidden">
        <CardHeader title={steps?.length ? "最近 " + steps.length + " 步" : "执行步骤"} subtitle={selected.runId}
          action={
            <button type="button" disabled={exporting} onClick={exportBundle}
              className="inline-flex items-center gap-1.5 rounded-lg border border-white/10 bg-white/[0.04] px-3 py-2 text-xs text-zinc-200 hover:bg-white/[0.08] disabled:opacity-40">
              <Download className="size-3.5" /> {exporting ? "导出中…" : "导出排障包"}
            </button>
          } />
        {exported?.id === selected.runId && (
          <div role="status" className="space-y-1 border-b border-emerald-500/20 bg-emerald-500/10 px-4 py-2.5 text-xs">
            <p className="text-emerald-200">已导出，分享前请检查账号和游戏数据。</p>
            <p className="select-all break-all font-mono text-zinc-200">{exported.path}</p>
          </div>
        )}
        {steps && steps.length > 0 && (
          <div className="flex items-center gap-2 border-b border-white/[0.06] px-4 py-3">
            <div className="relative min-w-0 flex-1">
              <Search className="pointer-events-none absolute left-2.5 top-2.5 size-3.5 text-zinc-400" />
              <input type="search" aria-label="筛选步骤" value={query} onChange={(e) => setQuery(e.target.value)}
                placeholder="搜索操作、画面、错误或参数"
                className="w-full rounded-lg border border-white/10 bg-black/25 py-2 pl-8 pr-3 text-xs text-zinc-200 focus:border-rose-400" />
            </div>
            {(term || onlyErrors) && <span className="text-xs text-zinc-400">{filtered.length} 步</span>}
            <button type="button" aria-pressed={onlyErrors} onClick={() => setOnlyErrors((v) => !v)}
              className={"rounded-lg border px-3 py-2 text-xs transition " +
                (onlyErrors ? "border-rose-500/40 bg-rose-500/15 text-rose-200"
                  : "border-white/10 bg-white/[0.03] text-zinc-300 hover:bg-white/[0.08]")}>
              仅看异常
            </button>
          </div>
        )}
        <div key={selected.runId} className="flex-1 space-y-2 overflow-auto p-3">
          {stepsError ? <p role="alert" className="break-all p-5 text-xs text-rose-300">{stepsError}</p>
            : filtered.length === 0 ? (
              <p className="py-10 text-center text-sm text-zinc-400">
                {!steps ? "正在读取步骤…" : !steps.length ? "本次运行没有步骤记录" : "没有符合条件的步骤"}
              </p>
            ) : filtered.map((step, idx) =>
              <Step key={String(step.seq ?? idx) + "-" + (step.tsMs ?? idx)} step={step} />)}
        </div>
      </Card>
    </div>
  );
}
