import { useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Clock,
  Download,
  FileText,
  RefreshCw,
  Search,
} from "lucide-react";
import { api, RunEntryDto, RunStepEntry } from "../api";
import { Badge, Card, CardHeader } from "../components/ui";

interface RunsViewProps {
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

function formatBytes(n: number) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / (1024 * 1024)).toFixed(2)} MB`;
}

function formatTime(ms: number) {
  if (!ms) return "-";
  const d = new Date(ms);
  return d.toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

export function RunsView({ notify }: RunsViewProps) {
  const [runs, setRuns] = useState<RunEntryDto[]>([]);
  const [selectedRunId, setSelectedRunId] = useState<string>("");
  const [steps, setSteps] = useState<RunStepEntry[]>([]);
  const [query, setQuery] = useState<string>("");
  const [onlyErrors, setOnlyErrors] = useState<boolean>(false);
  const [loading, setLoading] = useState<boolean>(false);

  const loadRuns = async () => {
    try {
      const list = await api.listRuns(40);
      setRuns(list);
      if (list.length > 0 && !selectedRunId) {
        setSelectedRunId(list[0].runId);
      }
    } catch (e) {
      notify(`加载运行记录失败: ${e}`, "error");
    }
  };

  useEffect(() => {
    loadRuns();
  }, []);

  useEffect(() => {
    if (!selectedRunId) return;
    setLoading(true);
    api
      .readRunSteps(selectedRunId, 200)
      .then(setSteps)
      .catch((e) => notify(`读取步骤失败: ${e}`, "error"))
      .finally(() => setLoading(false));
  }, [selectedRunId]);

  const filtered = steps.filter((s) => {
    if (onlyErrors && s.ok !== false && !s.errorCode) return false;
    if (!query.trim()) return true;
    const q = query.toLowerCase();
    return (
      String(s.method || "").toLowerCase().includes(q) ||
      String(s.screen || "").toLowerCase().includes(q) ||
      String(s.summary || "").toLowerCase().includes(q) ||
      JSON.stringify(s.params || {}).toLowerCase().includes(q)
    );
  });

  return (
    <div className="grid h-full grid-cols-1 gap-5 lg:grid-cols-12">
      {/* Run List */}
      <Card className="flex flex-col overflow-hidden lg:col-span-4">
        <CardHeader
          title="历史运行记录 (runs/)"
          subtitle={`最近 ${runs.length} 次任务轨迹`}
          icon={<Clock className="h-4 w-4 text-sky-400" />}
          action={
            <button
              onClick={loadRuns}
              className="rounded-lg border border-white/[0.08] bg-white/[0.03] p-1.5 text-zinc-300 hover:bg-white/[0.08]"
            >
              <RefreshCw className="h-3.5 w-3.5" />
            </button>
          }
        />
        <div className="flex-1 space-y-1.5 overflow-auto p-3">
          {runs.length === 0 && (
            <div className="py-10 text-center text-xs text-zinc-500">暂无运行记录</div>
          )}
          {runs.map((r) => {
            const active = r.runId === selectedRunId;
            return (
              <button
                key={r.runId}
                onClick={() => setSelectedRunId(r.runId)}
                className={`w-full rounded-xl border p-3 text-left transition ${
                  active
                    ? "border-rose-500/45 bg-rose-500/12"
                    : "border-white/[0.06] bg-white/[0.02] hover:bg-white/[0.05]"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate font-mono text-[11px] font-semibold text-zinc-200">
                    {r.runId}
                  </span>
                  {r.hasBundle && <Badge tone="emerald">Bundle</Badge>}
                </div>
                <div className="mt-1.5 flex items-center justify-between text-[11px] text-zinc-400">
                  <span>{formatTime(r.modifiedMs)}</span>
                  <span className="font-mono">
                    {r.stepCount > 0 ? `${r.stepCount} 步 · ` : ""}
                    {formatBytes(r.stepsBytes)}
                  </span>
                </div>
              </button>
            );
          })}
        </div>
      </Card>

      {/* Step Timeline */}
      <Card className="flex flex-col overflow-hidden lg:col-span-8">
        <CardHeader
          title={selectedRunId || "步骤时间轴"}
          subtitle={`显示最新 ${filtered.length} 条记录（倒序）`}
          icon={<FileText className="h-4 w-4 text-rose-400" />}
          action={
            selectedRunId ? (
              <button
                onClick={async () => {
                  try {
                    const out = await api.exportBundle(selectedRunId);
                    notify(`排障包已导出: ${out}`, "success");
                  } catch (e) {
                    notify(`导出失败: ${e}`, "error");
                  }
                }}
                className="inline-flex items-center gap-1.5 rounded-lg border border-white/[0.08] bg-white/[0.04] px-2.5 py-1 text-[11px] text-zinc-200 hover:bg-white/[0.08]"
              >
                <Download className="h-3 w-3" /> 导出排障包
              </button>
            ) : undefined
          }
        />

        {/* Filter Bar */}
        <div className="flex flex-wrap items-center gap-2 border-b border-white/[0.06] px-4 py-2.5">
          <div className="relative flex-1">
            <Search className="pointer-events-none absolute left-2.5 top-2 h-3.5 w-3.5 text-zinc-500" />
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="按 method / screen / 参数筛选 (例如 exam_play, produce_step_choose)…"
              className="w-full rounded-lg border border-white/[0.08] bg-black/35 py-1.5 pl-8 pr-3 text-xs text-zinc-200 outline-none focus:border-rose-500/50"
            />
          </div>
          <button
            onClick={() => setOnlyErrors((v) => !v)}
            className={`rounded-lg border px-2.5 py-1.5 text-xs font-medium transition ${
              onlyErrors
                ? "border-rose-500/40 bg-rose-500/15 text-rose-300"
                : "border-white/[0.08] bg-white/[0.03] text-zinc-400 hover:text-zinc-200"
            }`}
          >
            仅看异常
          </button>
        </div>

        <div className="flex-1 space-y-1.5 overflow-auto p-3 font-mono text-[11.5px]">
          {loading && <div className="py-10 text-center text-zinc-500">正在加载步骤记录…</div>}
          {!loading && filtered.length === 0 && (
            <div className="py-10 text-center text-zinc-500">没有匹配的步骤记录</div>
          )}
          {!loading &&
            filtered.map((s, idx) => {
              const failed = s.ok === false || Boolean(s.errorCode);
              return (
                <div
                  key={`${s.seq ?? idx}-${s.tsMs ?? idx}`}
                  className={`rounded-xl border px-3 py-2 ${
                    failed
                      ? "border-rose-500/35 bg-rose-950/25"
                      : "border-white/[0.05] bg-black/25"
                  }`}
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      {failed ? (
                        <AlertTriangle className="h-3.5 w-3.5 text-rose-400" />
                      ) : (
                        <CheckCircle2 className="h-3.5 w-3.5 text-emerald-400/80" />
                      )}
                      <span className="text-zinc-500">#{s.seq ?? "-"}</span>
                      <span className="font-semibold text-zinc-100">{s.method || "-"}</span>
                      {s.screen && (
                        <span className="rounded bg-white/[0.06] px-1.5 py-0.5 text-[10px] text-sky-300">
                          {s.screen}
                        </span>
                      )}
                      {s.topLayer && s.topLayer !== "(none)" && (
                        <span className="text-indigo-300">{s.topLayer}</span>
                      )}
                      {s.errorCode && <Badge tone="rose">{s.errorCode}</Badge>}
                    </div>
                    <span className="text-[10.5px] text-zinc-500 tabular-nums">
                      {s.elapsedMs != null ? `${s.elapsedMs}ms` : ""}
                    </span>
                  </div>
                  {s.summary && s.summary !== "ok" && (
                    <pre className="mt-1.5 whitespace-pre-wrap break-words text-zinc-300">{s.summary}</pre>
                  )}
                  {typeof s.params === "object" &&
                    s.params !== null &&
                    Object.keys(s.params as Record<string, unknown>).length > 0 && (
                    <div className="mt-1 truncate text-[10.5px] text-zinc-400">
                      params: {JSON.stringify(s.params)}
                    </div>
                  )}
                </div>
              );
            })}
        </div>
      </Card>
    </div>
  );
}
