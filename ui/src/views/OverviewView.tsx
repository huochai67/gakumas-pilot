import { useEffect, useRef, useState } from "react";
import {
  AlertTriangle, Briefcase, CalendarDays, Camera, ChevronDown, ChevronRight, ClipboardCheck, Code2, Coins,
  Database, Gift, HeartHandshake, Monitor, Play, RefreshCw, SlidersHorizontal,
  Ticket, TrendingUp, X, type LucideIcon,
} from "lucide-react";
import { api, type RunStatusDto, type ScreenshotDto, type ScriptManifest } from "../api";
import type { TaskResult } from "../taskResult";
import { Card, CardHeader } from "../components/ui";

interface OverviewViewProps {
  status: RunStatusDto | null;
  manifests: ScriptManifest[];
  busy: boolean;
  lastResult?: TaskResult;
  onRefresh: () => Promise<void>;
  onRunScript: (relPath: string) => Promise<void>;
  onOpenLua?: (relPath: string) => void;
  onOpenConfig: (task: ScriptManifest) => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

const icons: Record<string, LucideIcon> = {
  "daily.activity_fee": Coins,
  "daily.work": Briefcase,
  "daily.gifts": Gift,
  "daily.club": HeartHandshake,
  "daily.capsule": Ticket,
  "daily.support": TrendingUp,
  "daily.missions": ClipboardCheck,
};
const button = "inline-flex shrink-0 items-center justify-center gap-1.5 rounded-lg border border-white/10 bg-white/[0.035] px-3 py-2 text-xs font-medium text-zinc-200 enabled:hover:bg-white/[0.08] disabled:opacity-45";
const iconButton = "rounded-lg p-2 text-zinc-400 transition enabled:hover:bg-white/[0.06] enabled:hover:text-white disabled:opacity-45";

export function OverviewView({
  status, manifests, busy, lastResult, onRefresh, onRunScript, onOpenLua, onOpenConfig, notify,
}: OverviewViewProps) {
  const [screenshot, setScreenshot] = useState<ScreenshotDto>();
  const preview = useRef<HTMLDialogElement>(null);
  const [pending, setPending] = useState<"capture" | "sync" | "refresh">();
  const [plan, setPlan] = useState<string[]>();
  const [expanded, setExpanded] = useState(false);
  const routine = manifests.find(m => m.id === "daily.run_all");
  const options = routine?.configSchema.find(field => field.key === "enabledSteps")?.options ?? [];
  const tasks = manifests.filter(m => m !== routine && m.category !== "produce");
  const order = new Map(options.map((step, i) => [step.value, i]));
  const daily = tasks.filter(m => m.category !== "events").sort((a, b) =>
    (order.get(a.id) ?? Infinity) - (order.get(b.id) ?? Infinity));
  const events = tasks.filter(m => m.category === "events");
  const state = status?.connected ? status.state : undefined;
  const blocked = busy || !state || !!pending;

  useEffect(() => {
    setPlan(undefined);
    if (!routine) return;
    let revision = 0;
    // The read-only Lua VM uses the same settings and order as the actual routine.
    async function loadPlan() {
      const request = ++revision;
      try {
        const { result } = await api.evalOffline(`
          local daily = require("daily.run_all")
          if daily.plan then
            return daily.plan(pilot.config.from_schema(daily.id, daily.configSchema))
          end`, {});
        if (request === revision) {
          setPlan(Array.isArray(result) && result.every(id => typeof id === "string") ? result : undefined);
        }
      } catch (e) {
        if (request === revision) {
          setPlan(undefined);
          notify(`无法读取日常步骤，${e}`, "error");
        }
      }
    }
    void loadPlan();
    window.addEventListener("focus", loadPlan);
    return () => { revision++; window.removeEventListener("focus", loadPlan); };
  }, [routine, notify]);

  async function capture() {
    setPending("capture");
    try {
      setScreenshot(await api.captureScreenshot());
      preview.current?.showModal();
    } catch (e) {
      notify(`截图失败，${e}`, "error");
    } finally {
      setPending(undefined);
    }
  }

  async function syncRules() {
    setPending("sync");
    try {
      await api.syncMasterPack(false);
      await onRefresh();
      notify("游戏规则已同步", "success");
    } catch (e) {
      notify(`同步失败，${e}`, "error");
    } finally {
      setPending(undefined);
    }
  }

  function taskList(list: ScriptManifest[], title: string) {
    if (!list.length) return null;
    return (
      <Card>
        <CardHeader title={title} />
        <ul className="divide-y divide-white/[0.065] px-4">
          {list.map(task => {
            const Icon = icons[task.id] ?? CalendarDays;
            return (
              <li key={task.relPath} className="flex items-center gap-3 py-2 xl:py-2.5">
                <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-white/[0.055] text-zinc-300">
                  <Icon size={16} />
                </span>
                <div className="mr-auto min-w-0">
                  <div className="break-words text-sm font-medium text-zinc-100" title={task.description || undefined}>{task.name}</div>
                  {task.category === "events" && task.description &&
                    <div className="mt-0.5 text-xs leading-relaxed text-zinc-400">{task.description}</div>}
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  {onOpenLua && <button onClick={() => onOpenLua(task.relPath)} title={task.relPath}
                    aria-label={`编辑${task.name}源码`} className={iconButton}><Code2 size={16} /></button>}
                  {task.configSchema.length > 0 && <button onClick={() => onOpenConfig(task)}
                    title={`配置${task.name}`} aria-label={`配置${task.name}`} className={iconButton}>
                    <SlidersHorizontal size={15} />
                  </button>}
                  <button onClick={() => onRunScript(task.relPath)} className={`${button} ml-1`}
                    disabled={blocked} aria-label={`运行${task.name}`}>
                    <Play size={12} />运行
                  </button>
                </div>
              </li>
            );
          })}
        </ul>
      </Card>
    );
  }

  return (
    <div className="mx-auto max-w-7xl space-y-3 xl:space-y-4">
      <section className="rounded-2xl border border-rose-300/15 bg-gradient-to-r from-rose-400/10 to-[#131824] p-5">
        <div className="flex flex-wrap items-center gap-4">
          <div className="mr-auto flex items-center gap-3.5">
            <div className="rounded-xl bg-rose-400/10 p-3 text-rose-300"><CalendarDays size={23} /></div>
            <div>
              <div className="flex items-center gap-3">
                <h2 className="font-semibold text-white">日常任务</h2>
                {!!plan?.length && <button className="flex items-center gap-1 text-[13px] text-rose-200 hover:text-white"
                  aria-expanded={expanded} aria-controls="daily-plan" onClick={() => setExpanded(!expanded)}>
                  已选 {plan.length} 项 <ChevronDown className={expanded ? "rotate-180" : ""} size={14} />
                </button>}
              </div>
              <p className="mt-1 text-[13px] text-zinc-300">
                {!routine ? "未找到一键日常，请检查脚本目录。" : plan?.length === 0 ? "请先选择要运行的步骤。" : state
                  ? "按已保存的步骤执行，可能消耗游戏资源和挑战次数。"
                  : "连接游戏后即可运行，离线时可调整任务设置。"}
              </p>
            </div>
          </div>
          {routine && <>
            {routine.configSchema.length > 0 && <button className={button} onClick={() => onOpenConfig(routine)}>
              <SlidersHorizontal size={14} />选择步骤
            </button>}
            <button disabled={blocked || plan?.length === 0} onClick={() => onRunScript(routine.relPath)}
              className="inline-flex items-center gap-2 rounded-lg bg-rose-600 px-5 py-2.5 text-[13px] font-semibold text-white enabled:hover:bg-rose-500 disabled:opacity-45">
              <Play className="size-3.5 fill-current" />一键日常
            </button>
          </>}
        </div>
        {!!plan?.length && <ol id="daily-plan" hidden={!expanded}
          className="mt-4 flex flex-wrap gap-x-3 gap-y-2 border-t border-white/10 pt-4 text-[13px] text-zinc-200">
          {plan.map((id, i) => <li key={id} className="flex items-center gap-3">
            {i > 0 && <ChevronRight size={13} className="text-zinc-500" />}
            {options.find(o => o.value === id)?.label ?? id}
          </li>)}
        </ol>}
      </section>

      {lastResult && <details key={lastResult.message} className="group rounded-xl border border-white/[0.08] bg-[#131822] text-[13px]">
        <summary className="flex list-none items-center gap-2 px-4 py-3 text-zinc-300">
          {lastResult.level === "error" && <AlertTriangle className="size-4 shrink-0 text-amber-300" />}
          <span role="status" className={lastResult.level === "error" ? "text-amber-200" : ""}>{lastResult.message}</span>
          <span className="ml-auto shrink-0 text-xs text-zinc-400">上次结果</span>
          <ChevronDown className="size-4 transition group-open:rotate-180" />
        </summary>
        <pre className="max-h-56 overflow-auto whitespace-pre-wrap break-words border-t border-white/[0.06] bg-black/20 p-4 text-xs leading-relaxed text-zinc-300">
          {lastResult.error || lastResult.output?.logs.join("\n")}
          {lastResult.output && "\n" + JSON.stringify(lastResult.output.result, null, 2)}
        </pre>
      </details>}

      <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(270px,30%)]">
        <div className="min-w-0 space-y-4">
          {taskList(daily, "单项任务")}
          {taskList(events, "限时活动")}
        </div>
        <div className="min-w-0 space-y-4">
          {state && <Card>
            <CardHeader title="游戏状态" icon={<Monitor className="size-4 text-sky-300" />}
              action={<button title="刷新游戏状态" aria-label="刷新游戏状态" className={iconButton} disabled={!!pending}
                onClick={async () => {
                  setPending("refresh");
                  try { await onRefresh(); } finally { setPending(undefined); }
                }}>
                <RefreshCw size={14} className={pending === "refresh" ? "animate-spin" : ""} />
              </button>} />
            <div className="space-y-3 px-5 py-4 text-[13px] text-zinc-400">
              <dl className="space-y-2.5">
                <div className="flex justify-between gap-3">
                  <dt className="shrink-0">玩家</dt>
                  <dd className="truncate text-zinc-100" title={state.userId || undefined}>{state.userName || "未获取"}</dd>
                </div>
                <div className="flex justify-between gap-3">
                  <dt className="shrink-0">当前画面</dt>
                  <dd className="truncate text-zinc-100" title={state.screenState || undefined}>{state.screen || state.screenState || "未获取"}</dd>
                </div>
              </dl>
              {state.errorSheetActive ? <p className="break-words text-amber-200">游戏出现错误提示，请检查游戏画面。</p>
                : state.layersActive ? <p className="break-words text-amber-200">弹窗 · {state.topLayer || "等待处理"}</p>
                : state.loading ? <p>画面加载中…</p> : null}
              <button onClick={capture} disabled={!!pending} className={`${button} w-full`}>
                <Camera size={14} />{pending === "capture" ? "正在截图…" : "查看游戏截图"}
              </button>
            </div>
          </Card>}
          {status && <Card className="px-5 py-4">
            <div className="flex items-center justify-between gap-2">
              <span title={status.masterHash || undefined} className="flex items-center gap-2 text-[13px] text-zinc-200">
                <Database className={`size-4 ${status.masterLoaded ? "text-emerald-300" : "text-amber-300"}`} />
                {status.masterLoaded ? "规则已加载" : "规则未加载"}
              </span>
              {state && <button disabled={blocked} onClick={syncRules} className={button}>
                <RefreshCw size={14} className={pending === "sync" ? "animate-spin" : ""} />
                {pending === "sync" ? "同步中…" : "同步规则"}
              </button>}
            </div>
            {!status.masterLoaded && <p className="mt-3 text-xs leading-relaxed text-zinc-400">
              培育、爬塔和竞技场估算需要先连接游戏并同步规则。
            </p>}
          </Card>}
        </div>
      </div>

      <dialog ref={preview} className="m-auto rounded-xl border border-white/10 bg-[#11151f] p-3 backdrop:bg-black/75"
        aria-label="游戏截图" onClose={() => setScreenshot(undefined)}>
        {screenshot && <>
          <div className="mb-2 flex items-center justify-between gap-4 pl-2 text-xs text-zinc-300">
            游戏截图 · {screenshot.width} × {screenshot.height}
            <button className={iconButton} aria-label="关闭截图" onClick={() => preview.current?.close()}><X size={16} /></button>
          </div>
          <img src={screenshot.dataUrl} alt="游戏画面" className="max-h-[80vh] max-w-[90vw] rounded-lg object-contain" />
        </>}
      </dialog>
    </div>
  );
}
