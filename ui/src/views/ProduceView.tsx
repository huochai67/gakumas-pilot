import { useEffect, useRef, useState } from "react";
import { Code2, Loader2, Play, RefreshCw, SlidersHorizontal, Terminal } from "lucide-react";
import { api, type ExamSessionSummary, type LuaRunOutput, type ScriptEntry, type TaskViewProps } from "../api";
import { Card, CardHeader } from "../components/ui";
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
      const plan = result.result as PlannerPreview | null;
      if (plan && (!Array.isArray(plan.dp?.plan) || !Array.isArray(plan.dp?.candidates))) {
        errors.push("日程预览不完整，请检查培育脚本版本。");
      } else {
        preview = plan ?? undefined;
      }
    } catch (e) {
      errors.push(`规划预览失败：${e}`);
    }
  }
  return { config: config || undefined, session: session || undefined, state, exam, catalog, sheet, preview, errors };
}

const actions = {
  produce: "开始培育",
  prepare: "仅准备阵容",
  exam: "只打本场考试",
  solve: "预览下一步",
  reset_session: "重置求解器",
  discard_drinks: "丢弃饮料",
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
      notify(`建议${examAction(result.action)}`, "success");
      break;
    case "reset_session":
      notify("已重置考试求解器", "info");
      break;
    case "exam":
      notify(`本场执行了 ${result.actionsTaken} 个动作`, "info");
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

const control = "inline-flex items-center justify-center gap-1.5 rounded-lg border border-white/10 bg-white/[0.04] px-3 py-2 text-xs text-zinc-200 hover:bg-white/[0.09] disabled:opacity-40";
const primary = "inline-flex items-center justify-center gap-2 rounded-lg bg-rose-600 px-3.5 py-2.5 text-[13px] font-semibold text-white hover:bg-rose-500 disabled:opacity-45";

export function ProduceView({ manifest, connected, busy, runTask, onOpenConfig, onOpenLua, notify }: TaskViewProps) {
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

  const showScripts = Boolean(onOpenLua);
  useEffect(() => {
    if (!showScripts) return;
    let cancelled = false;
    api.listScripts().then((entries) => {
      if (cancelled) return;
      setScripts(entries.filter((s) => s.category === "produce"));
      setScriptError("");
    }, (e) => {
      if (!cancelled) setScriptError(`读取培育脚本列表失败：${e}`);
    });
    return () => { cancelled = true; };
  }, [showScripts, revision]);

  useEffect(() => {
    let cancelled = false;
    let timer: number | undefined;
    setRefreshing(true);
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
  const disabled = locked || !connected || !config;
  const inProgress = connected && state?.inProgress;
  const inExam = connected && exam?.active;
  const setup = !inProgress && !inExam;
  const budgetField = manifest.configSchema.find((field) => field.key === "solverBudgetMs");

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
    if (locked || (mode !== "reset_session" && disabled)) return;
    setPending(mode);
    try {
      const output = await runTask({ mode });
      setLast({ mode, logs: output.logs });
      report(mode, output, notify);
    } catch (e) {
      notify(`${actions[mode]}失败：${e}`, "error");
    } finally {
      setPending(undefined);
      setRevision((n) => n + 1);
    }
  }

  const preferences = <ProduceSetup catalog={catalog} config={settings} schema={manifest.configSchema}
    disabled={locked || !config} saving={pending === "save"} save={save} />;

  return (
    <div className="space-y-4">
      {(scriptError || errors.length > 0) && <div role="alert" className="space-y-1 break-words rounded-xl border border-rose-500/35 bg-rose-500/10 p-3 text-xs text-rose-200">
        {scriptError && <p>{scriptError}</p>}
        {errors.map((error, i) => <p key={i}>{error}</p>)}
      </div>}
      {connected && preview?.overflow && sheet?.active && <OverflowDrinks sheet={sheet} overflow={preview.overflow} disabled={disabled} discard={() => run("discard_drinks")} />}
      <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(300px,32%)]">
        <div className="min-w-0 space-y-4">
          {setup && preferences}
          {inExam && <ExamBoard exam={exam} session={session} />}
          {inProgress && <ProduceStats state={state} scores={preview?.drinkScores} />}
        </div>
        <div className="min-w-0 space-y-4">
          <Card>
            <CardHeader title={inExam ? "考试操作" : "自动培育"} action={
              <button className="rounded-lg p-1.5 text-zinc-400 hover:bg-white/10 hover:text-white" disabled={refreshing}
                onClick={() => setRevision((n) => n + 1)} title="刷新培育数据" aria-label="刷新培育数据">
                <RefreshCw className={`size-4 ${refreshing ? "animate-spin" : ""}`} />
              </button>
            } />
            <div className="space-y-3 p-4 text-xs leading-relaxed text-zinc-400">
              {inExam && <div className="grid grid-cols-2 gap-2">
                <button disabled={disabled} className={control} onClick={() => run("solve")}>{actions.solve}</button>
                <button disabled={disabled} className={inProgress ? control : primary} onClick={() => run("exam")}>{actions.exam}</button>
              </div>}
              {(setup || inProgress) && <>
                <div className="space-y-1.5">
                  {setup && config && (settings.autoSelectMemoryCards ? (
                    <p className="text-amber-300">{settings.autoSelectSupportCards
                      ? "阵容核对后会直接消耗 AP 开局。"
                      : "H.I.F 本战会直接消耗 AP 开局，其他剧本需手动确认。"}</p>
                  ) : <p>请在游戏中确认阵容并完成开局。</p>)}
                  <p>自动结算会保存选中的照片，<span className="text-amber-200">其余未保存的照片将被删除。</span></p>
                </div>
                <div className={setup ? "grid grid-cols-2 gap-2" : "grid"}>
                  {setup && <button disabled={disabled || !state} className={control} onClick={() => run("prepare")}>{actions.prepare}</button>}
                  <button disabled={disabled || !state} className={primary} onClick={() => run("produce")}>
                    {pending === "produce" ? <Loader2 className="size-3.5 animate-spin" /> : <Play className="size-3.5 fill-current" />}
                    {inProgress ? "继续培育" : actions.produce}
                  </button>
                </div>
              </>}
            </div>
          </Card>
          <Card>
            <CardHeader title="考试策略" action={
              <button className="inline-flex items-center gap-1.5 text-xs text-zinc-300 hover:text-white disabled:opacity-40"
                disabled={pending === "save"} onClick={() => onOpenConfig(relPath)}>
                <SlidersHorizontal className="size-3.5" />更多设置
              </button>
            } />
            <div className="space-y-3 p-4 text-xs text-zinc-400">
              {budgetField && Number.isFinite(budget) && <label className="block">
                <span className="flex items-center justify-between">
                  每步求解时间
                  <span className="font-mono tabular-nums text-zinc-100">{draft ?? budget} ms</span>
                </span>
                <input type="range" className="mt-3 w-full accent-rose-500"
                  min={budgetField.min ?? undefined} max={budgetField.max ?? undefined} step={budgetField.step ?? undefined}
                  disabled={locked || !config} value={draft ?? budget} onChange={(e) => setDraft(e.target.valueAsNumber)}
                  onPointerUp={commitBudget} onKeyUp={commitBudget} onBlur={commitBudget} onPointerCancel={() => setDraft(undefined)} />
              </label>}
              {(inExam || session?.active || !!session?.stepCount) &&
                <button disabled={locked} className={control} onClick={() => run("reset_session")}>{actions.reset_session}</button>}
            </div>
          </Card>
        </div>
      </div>
      {preview && <ProducePlan preview={preview} />}
      {!setup && <details className="space-y-3">
        <summary className="cursor-pointer text-[13px] text-zinc-300">下局设置</summary>
        {preferences}
      </details>}
      {!!last?.logs.length && <details className="rounded-xl border border-white/10">
        <summary className="cursor-pointer px-4 py-3 text-xs text-zinc-300">
          <Terminal className="mx-2 inline size-4" />上次操作日志 · {actions[last.mode]}（{last.logs.length} 条）
        </summary>
        <div className="max-h-48 overflow-auto break-words border-t border-white/10 p-3 font-mono text-[11px] leading-relaxed text-zinc-300">
          {last.logs.map((line, i) => <div key={i}>{line}</div>)}
        </div>
      </details>}
      {onOpenLua && scripts.length > 0 && <details className="text-xs text-zinc-400">
        <summary className="cursor-pointer"><Code2 className="mx-2 inline size-4" />编辑培育脚本</summary>
        <div className="mt-3 flex flex-wrap gap-2">
          {scripts.map(({ relPath }) => (
            <button key={relPath} onClick={() => onOpenLua(relPath)} className={control}>
              {relPath.replace(/^produce\//, "")}
            </button>
          ))}
        </div>
      </details>}
    </div>
  );
}
