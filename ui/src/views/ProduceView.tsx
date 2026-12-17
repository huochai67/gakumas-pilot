import { useEffect, useRef, useState } from "react";
import { Code2, Loader2, RefreshCw, SlidersHorizontal, Terminal } from "lucide-react";
import { api, type ExamSessionSummary, type LuaRunOutput, type ScriptEntry, type TaskViewProps } from "../api";
import { Badge, Card, CardHeader } from "../components/ui";
import { ProducePlan, type PlannerPreview } from "./ProducePlan";
import { ProduceSetup, type ProduceCatalog, type ProduceSettings } from "./ProduceSetup";
import { ExamBoard, OverflowDrinks, ProduceStats, examAction, type DrinkMax, type ExamState, type ProduceState } from "./ProduceTelemetry";

interface ProduceData {
  config?: ProduceSettings;
  catalog?: ProduceCatalog;
  state?: ProduceState;
  exam?: ExamState;
  sheet?: DrinkMax;
  session?: ExamSessionSummary;
  preview?: PlannerPreview;
  errors: string[];
}

async function readSnapshot(connected: boolean, namespace: string): Promise<ProduceData> {
  const errors: string[] = [];
  async function read<T>(method: string) {
    if (!connected) return;
    try {
      const value = await api.readLive(method) as T & { error?: string };
      if (value.error && !value.error.startsWith("no ")) errors.push(`${method}: ${value.error}`);
      return value;
    } catch (e) {
      errors.push(`${method}: ${e}`);
    }
  }
  // Keep exam/catalog failures independent of the schedule. Only these captured
  // planner inputs cross into the offline Lua VM, never solver or action calls.
  const [config, session, state, exam, catalog, schedule, options, sheet] = await Promise.all([
    api.getScriptConfig(namespace).catch((e) => { errors.push(`读取配置失败：${e}`); }),
    api.getExamSession().catch((e) => { errors.push(`读取求解会话失败：${e}`); }),
    read<ProduceState>("produce_state"),
    read<ExamState>("exam_state"),
    read<ProduceCatalog>("produce_catalog"),
    read("produce_schedule"),
    read("produce_options"),
    read<DrinkMax>("produce_drink_max"),
  ]);
  let preview: PlannerPreview | undefined;
  if (config && (!connected || state)) {
    try {
      const result = await api.evalOffline('return require("produce.preview")(snapshot)', {
        config,
        produce_state: state,
        produce_schedule: schedule,
        produce_options: options,
        produce_drink_max: sheet,
      });
      preview = result.result as PlannerPreview;
    } catch (e) {
      errors.push(`规划预览失败：${e}`);
    }
  }
  return { config: config || undefined, session: session || undefined, state, exam, catalog, sheet, preview, errors };
}

const actions = {
  produce: "启动培育闭环",
  prepare: "仅准备阵容",
  exam: "仅打当前考试",
  solve: "单步预览",
  reset_session: "重置求解会话",
  discard_drinks: "按品质执行丢弃",
};
type Mode = keyof typeof actions;

function report(mode: Mode, output: LuaRunOutput, notify: TaskViewProps["notify"]) {
  const result = output.result as {
    ok?: boolean; message?: string; error?: string; completed?: boolean; note?: string;
    action?: unknown; elapsedMs?: number; actionsTaken?: number;
  };
  if (result.ok === false) {
    notify(result.message || result.error || `${actions[mode]}失败`, "error");
    return;
  }
  switch (mode) {
    case "solve":
      notify(`求解建议：${examAction(result.action)} · ${result.elapsedMs?.toFixed(1)}ms`, "success");
      break;
    case "reset_session":
      notify("已重置考试求解会话缓存", "info");
      break;
    case "exam":
      notify(`当前考试流程已结束 · 执行 ${result.actionsTaken} 个动作`, "info");
      break;
    case "produce":
      if (result.completed) notify("本局培育已完成！", "success");
      else notify(result.note || "培育流程已结束", "info");
      break;
    case "prepare":
      notify(result.message || "已完成剧本与角色选择", "success");
      break;
    case "discard_drinks":
      notify(result.message || "饮料超限处理已结束", "info");
      break;
  }
}

const control = "inline-flex items-center gap-1.5 rounded-lg border border-white/10 bg-white/[0.04] px-3 py-2 text-xs text-zinc-200 hover:bg-white/[0.09] disabled:opacity-40";
const action = "inline-flex items-center gap-1.5 rounded-lg px-3.5 py-2 text-xs font-medium transition hover:brightness-125 disabled:opacity-40";

export function ProduceView({ manifest, connected, busy, onRefreshStatus, onOpenConfig, onOpenLua, notify }: TaskViewProps) {
  const { configNamespace, relPath } = manifest;
  const [data, setData] = useState<ProduceData>({ errors: [] });
  const [scripts, setScripts] = useState<ScriptEntry[]>([]);
  const [scriptError, setScriptError] = useState("");
  const [revision, setRevision] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const [pending, setPending] = useState<Mode | "save">();
  const [last, setLast] = useState<{ mode: Mode; logs: string[] }>();
  const [draft, setDraft] = useState<number>();
  const saving = useRef(false);

  useEffect(() => {
    let cancelled = false;
    let timer: number | undefined;
    setRefreshing(true);
    api.listScripts().then((entries) => {
      if (cancelled) return;
      setScripts(entries.filter((s) => s.category === "produce"));
      setScriptError("");
    }, (e) => {
      if (!cancelled) setScriptError(`读取培育脚本列表失败：${e}`);
    });
    async function poll() {
      const next = await readSnapshot(connected, configNamespace);
      if (cancelled) return;
      setData(next);
      setRefreshing(false);
      // Never overlap successive reads. Keep observing even while the loop runs.
      if (connected) timer = window.setTimeout(poll, 2200);
    }
    void poll();
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [connected, configNamespace, revision]);

  const { config, catalog, state, exam, sheet, preview, session, errors } = data;
  const settings = { ...manifest.configDefaults, ...config };
  const budget = Number(settings.solverBudgetMs);
  const locked = busy || !!pending;
  const disabled = locked || !connected;

  async function save(changes: ProduceSettings) {
    if (saving.current || locked || !config) return;
    saving.current = true;
    setPending("save");
    try {
      // Patch only explicit preferences, not schema defaults: the planner uses
      // scenario-dependent values for settings not yet overridden by the user.
      const current = await api.getScriptConfig(configNamespace);
      const updated = { ...current, ...changes };
      await api.saveScriptConfig(configNamespace, updated);
      setData((prev) => ({ ...prev, config: updated }));
      setRevision((n) => n + 1);
      notify(changes.solverBudgetMs ? `求解预算已更新为 ${changes.solverBudgetMs}ms` : "开局配置已保存", "success");
    } catch (e) {
      notify(`保存培育配置失败：${e}`, "error");
    } finally {
      saving.current = false;
      setDraft(undefined);
      setPending(undefined);
    }
  }

  function commitBudget() {
    if (draft !== undefined && draft !== budget) void save({ solverBudgetMs: draft });
    else setDraft(undefined);
  }

  async function run(mode: Mode) {
    if (locked || (mode !== "reset_session" && !connected)) return;
    setPending(mode);
    try {
      const output = await api.runScript(relPath, { mode });
      setLast({ mode, logs: output.logs });
      report(mode, output, notify);
    } catch (e) {
      notify(`${actions[mode]}失败：${e}`, "error");
    } finally {
      setPending(undefined);
      setRevision((n) => n + 1);
      await onRefreshStatus();
    }
  }

  return (
    <div className="space-y-4">
      <Card className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="text-sm font-semibold text-white">培育 & 考试</h2>
          <Badge>{relPath}</Badge>
          {connected && <Badge tone="emerald" dot pulse>实时轮询</Badge>}
          {pending && <Badge tone="indigo"><Loader2 className="size-3 animate-spin" />{pending === "save" ? "正在保存" : actions[pending]}</Badge>}
        </div>
        <div className="flex flex-wrap gap-2">
          <button className={control} disabled={pending === "save"} onClick={() => onOpenConfig(relPath)}><SlidersHorizontal className="size-3.5" />表单配置</button>
          {onOpenLua && <button className={control} onClick={() => onOpenLua(relPath)}><Code2 className="size-3.5" />编辑源码</button>}
          <button className={control} disabled={refreshing} onClick={() => setRevision((n) => n + 1)}><RefreshCw className={`size-3.5 ${refreshing ? "animate-spin" : ""}`} />刷新</button>
        </div>
      </Card>
      {(scriptError || errors.length > 0) && <div role="alert" className="space-y-1 break-words rounded-xl border border-rose-500/35 bg-rose-500/10 p-3 text-xs text-rose-200">
        {scriptError && <p>{scriptError}</p>}
        {errors.map((error, i) => <p key={i}>{error}</p>)}
      </div>}
      <Card>
        <CardHeader title="求解器控制台" subtitle={`Open-GNRPA · 时间预算自动保存至 config/${configNamespace}.json`} />
        <div className="space-y-3 p-4">
          <label className="flex items-center gap-3 text-xs text-zinc-400">
            求解预算
            <input type="range" className="min-w-0 flex-1 accent-rose-500" min={50} max={30000} step={50}
              disabled={locked || !config} value={draft ?? budget} onChange={(e) => setDraft(e.target.valueAsNumber)}
              onPointerUp={commitBudget} onKeyUp={commitBudget} onBlur={commitBudget} onPointerCancel={() => setDraft(undefined)} />
            <span className="w-16 text-right font-mono tabular-nums text-zinc-100">{draft ?? budget}ms</span>
          </label>
          <div className="flex flex-wrap gap-2 border-t border-white/[0.06] pt-3">
            <button disabled={disabled} className={`${action} bg-gradient-to-r from-rose-600 to-pink-600 text-white`} onClick={() => run("produce")}>{actions.produce}</button>
            <button disabled={disabled} className={`${action} border border-sky-500/35 bg-sky-500/15 text-sky-200`} onClick={() => run("prepare")}>{actions.prepare}</button>
            <button disabled={disabled} className={`${action} border border-emerald-500/35 bg-emerald-500/15 text-emerald-200`} onClick={() => run("exam")}>{actions.exam}</button>
            <button disabled={disabled} className={`${action} border border-indigo-400/35 bg-indigo-500/15 text-indigo-200`} onClick={() => run("solve")}>{actions.solve}</button>
            <button disabled={locked} className={control} onClick={() => run("reset_session")}>{actions.reset_session}</button>
          </div>
        </div>
      </Card>
      <ProduceSetup catalog={catalog} config={settings} schema={manifest.configSchema} disabled={locked || !config} save={save} />
      <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
        <ProduceStats state={state} scores={preview?.drinkScores} scripts={scripts} onOpenLua={onOpenLua} />
        <ExamBoard exam={exam} session={session} />
      </div>
      {preview?.overflow && sheet?.active && <OverflowDrinks sheet={sheet} overflow={preview.overflow} disabled={disabled} discard={() => run("discard_drinks")} />}
      {preview && <ProducePlan preview={preview} settings={settings} />}
      {!!last?.logs.length && <Card>
        <CardHeader title={`最近操作日志（${actions[last.mode]}）`} icon={<Terminal className="size-4" />} action={<Badge>{last.logs.length} 条</Badge>} />
        <div className="max-h-48 overflow-auto break-words p-3 font-mono text-[11px] leading-relaxed text-zinc-300">
          {last.logs.map((line, i) => <div key={i}>{line}</div>)}
        </div>
      </Card>}
    </div>
  );
}
