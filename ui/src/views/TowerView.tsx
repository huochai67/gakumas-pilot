import { useEffect, useState } from "react";
import { Check, ChevronDown, Flag, Layers3, Play, RefreshCw, Save, SlidersHorizontal, Square, Star, Users } from "lucide-react";
import { api, type RunStatusDto, type ScriptManifest, type TaskViewProps } from "../api";
import { Badge, Card, CardHeader, SwitchRow } from "../components/ui";

type Progress = { characterId: string; total?: number; completed?: number; stars?: number };
type Row = Progress & {
  phase: string; reason?: string; floor?: number; turn?: number; turns?: number;
  attempts: number; cleared: number; liveScore?: number; score?: number;
  prediction?: { expectedScore: number; opponentScore: number; predictedWin: boolean };
};
type Batch = { characterId: string; results: Row[]; attempts: number; cleared: number; reason?: string };
export type TowerRun = {
  userId?: string | null; running: boolean; target?: string; result?: unknown; error?: string;
};
type Props = Pick<TaskViewProps, "manifest" | "busy" | "notify"> & {
  status: RunStatusDto | null; run?: TowerRun;
  onRun: (path: string, args: unknown) => Promise<void>; onStop: () => Promise<void>;
};

const labels: Record<string, string> = {
  selecting: "选人中", preparing: "自动组卡", starting: "进入考试", exam: "考试中",
  settling: "结算中", retiring: "弃考中", retired: "已弃考", defeat: "未通过",
  already_attempted: "今日已挑战", locked: "楼层未解锁", unavailable: "暂不可选",
  complete: "已登顶", limit: "达到上限", finished: "已完成",
};
const input = "w-full rounded-lg border border-white/10 bg-black/25 px-3 py-2.5 text-[13px] text-zinc-100 outline-none focus:border-rose-400/60 disabled:opacity-60";
const nameOf = (label: string) => label.replace(/\s*\([a-z]+\)$/, "");
const number = (value?: number) => value == null ? "—" : value.toLocaleString("zh-CN");

function batchOf(value: unknown): Batch | undefined {
  if (!value || typeof value !== "object" || !("characterId" in value)) return;
  if ("results" in value && Array.isArray(value.results)) return value as Batch;
  const row = value as Row;
  return { ...row, results: [row] };
}

function Bar({ row, large = false }: { row?: Progress; large?: boolean }) {
  const known = row?.completed != null && row.total != null && row.total > 0;
  const percent = known ? Math.min(100, Math.max(0, row.completed! / row.total! * 100)) : 0;
  return <div role="progressbar" aria-label="已通关楼层" aria-valuenow={known ? row.completed : undefined}
    aria-valuemax={known ? row.total : undefined}
    className={`overflow-hidden rounded-full bg-white/[0.09] ${large ? "h-2.5" : "h-1.5"}`}>
    <div className={`h-full rounded-full transition-[width] duration-500 ${percent === 100
      ? "bg-emerald-400" : "bg-gradient-to-r from-rose-500 to-pink-300"}`} style={{ width: `${percent}%` }} />
  </div>;
}

export function TowerView({ manifest, status, busy, run, onRun, onStop, notify }: Props) {
  const [form, setForm] = useState<Record<string, unknown>>();
  const [configError, setConfigError] = useState("");
  const [saving, setSaving] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const [syncError, setSyncError] = useState("");
  const [snapshot, setSnapshot] = useState<{ userId: string; towers: Progress[] }>();
  const userId = status?.state.userId;
  const connected = Boolean(status?.connected);
  const local = run?.userId === userId ? run : undefined;
  const active = status?.runningTask === manifest.relPath;
  const running = active || !!local?.running;
  const live = active ? batchOf(status?.taskProgress) : undefined;
  const batch = running ? live : batchOf(local?.result);
  const settings = manifest.configSchema;
  const choices = settings.find(f => f.key === "characterId")!.options;
  const characters = choices.filter(c => c.value && c.value !== "all");
  const selected = String(form?.characterId ?? "");
  const target = running ? batch?.characterId ?? local?.target ?? selected : selected;
  const all = target === "all";
  const current = running ? live?.results.at(-1) : undefined;
  const focus = current?.characterId ?? target;
  const label = (id: string) => nameOf(choices.find(c => c.value === id)?.label ?? id);
  const rows = connected && snapshot?.userId === userId ? snapshot?.towers ?? [] : [];
  const outcomes = new Map(batch?.results.map(r => [r.characterId, r]));
  const progress = (id: string) => {
    const observed = outcomes.get(id);
    const account = rows.find(r => r.characterId === id);
    return observed?.total != null && (running || !account || observed.completed! >= account.completed!)
      ? observed : account;
  };
  const known = characters.map(c => progress(c.value)).filter((r): r is Progress => !!r?.total);
  const aggregate = known.length ? {
    characterId: "all",
    completed: known.reduce((sum, r) => sum + r.completed!, 0),
    total: known.reduce((sum, r) => sum + r.total!, 0),
    stars: known.reduce((sum, r) => sum + (r.stars ?? 0), 0),
  } : undefined;
  const hero = focus && focus !== "all" ? progress(focus) : aggregate;
  const numbers = settings.filter(f => f.type === "integer");
  const toggle = settings.find(f => f.key === "autoRetire")!;
  const invalid = numbers.some(f => {
    const v = form?.[f.key];
    return typeof v !== "number" || !Number.isSafeInteger(v) || v < (f.min ?? -Infinity)
      || v > (f.max ?? Infinity);
  });
  const update = (key: string, value: unknown) => setForm(prev => ({ ...prev, [key]: value }));

  useEffect(() => {
    let closed = false;
    api.getScriptConfig(manifest.configNamespace, manifest.configDefaults).then(value => {
      if (!closed) setForm(value);
    }, e => { if (!closed) setConfigError(String(e)); });
    return () => { closed = true; };
  }, [manifest.configNamespace]);

  useEffect(() => {
    if (!connected || !userId) {
      setSnapshot(undefined);
      setSyncError("");
      return;
    }
    let closed = false;
    async function sync() {
      try {
        const next = await api.readLive("tower_progress") as { userId: string; towers: Progress[] };
        if (closed || next.userId !== userId) return;
        setSnapshot(next);
        setSyncError("");
      } catch (e) {
        if (!closed) {
          setSyncError("未能读取角色进度，请确认游戏桥已更新。");
          setSnapshot(undefined);
        }
      }
    }
    void sync();
    return () => { closed = true; };
  }, [connected, userId, refresh, running, status?.state.screenState]);

  async function save() {
    if (!form || saving || invalid) return;
    setSaving(true);
    try {
      await api.saveScriptConfig(manifest.configNamespace, form);
      notify("已保存偶像之路配置", "success");
    } catch (e) {
      notify(`保存失败：${e}`, "error");
    } finally { setSaving(false); }
  }

  const last = batch?.results.at(-1);
  const detail = current ?? outcomes.get(focus);
  const metrics = detail?.prediction ? [
    ["当前得分", number(detail.liveScore ?? detail.score)],
    ["开局预估", number(detail.prediction.expectedScore)],
    ["一星对手", number(detail.prediction.opponentScore)],
  ] : [
    ["累计星数", hero?.stars == null ? "—" : number(hero.stars)],
    ["本次挑战", number(batch?.attempts)],
    ["本次通关", number(batch?.cleared)],
  ];
  const hint = !connected ? "连接游戏后同步角色进度" : !userId ? "登录游戏后同步角色进度" :
    syncError || (known.length < characters.length ? `已同步 ${known.length} / ${characters.length} 位角色` : "已同步游戏进度");
  return <div className="mx-auto grid max-w-7xl items-start gap-5 min-[960px]:grid-cols-[minmax(0,1fr)_310px] xl:grid-cols-[minmax(0,1fr)_350px]">
    <div className="min-w-0 space-y-4">
      <Card className="relative overflow-hidden">
        <div className="pointer-events-none absolute inset-0 bg-[radial-gradient(ellipse_at_top_right,rgba(244,63,94,.18),transparent_65%)]" />
        <svg aria-hidden="true" viewBox="0 0 200 110" className="pointer-events-none absolute right-0 top-0 w-44 text-rose-300/25">
          <path fill="none" stroke="currentColor" strokeWidth="1.5" d="M2 108H40V91H74V74H108V57H142V40H199" />
          <path fill="currentColor" d="m155 9 3 10 10 3-10 3-3 10-3-10-10-3 10-3Z" />
        </svg>
        <div className="relative p-5">
          <div className="flex items-center gap-2 text-xs text-zinc-400">
            <Layers3 className="h-4 w-4 text-rose-300" />爬塔进度
            {running && <Badge tone="rose" dot pulse>{labels[current?.phase ?? ""] ?? "准备中"}</Badge>}
            {running && all && batch && <span>第 {batch.results.length} / {characters.length} 位</span>}
          </div>
          <div className="mb-3 mt-4 flex flex-wrap items-baseline justify-between gap-2">
            <h2 className="text-xl font-semibold tracking-tight">{focus ? label(focus) : "全角色概览"}</h2>
            <div className="text-xs text-zinc-400"><span className="mr-1 font-mono text-3xl font-semibold text-white">{number(hero?.completed)}</span> / {number(hero?.total)} 层</div>
          </div>
          <Bar row={hero} large />
          <div className="mt-2.5 flex flex-wrap justify-between gap-1 text-[11px] text-zinc-400">
            <span>{current?.floor ? `第 ${current.floor} 层${current.turn ? ` · 回合 ${current.turn} / ${current.turns}` : ""}` : hint}</span>
            {hero?.total && <span>已通关 {Math.round(hero.completed! / hero.total * 100)}%</span>}
          </div>
          <div className="mt-4 grid grid-cols-3 divide-x divide-white/10 border-t border-white/[0.07] pt-4">
            {metrics.map(([title, value]) => <div key={title} className="pl-4 first:pl-0">
              <div className="text-[11px] text-zinc-400">{title}</div>
              <div className="mt-1 font-mono text-lg font-semibold">{value}</div>
            </div>)}
          </div>
        </div>
      </Card>
      {local?.error && !running && <div role="alert" className="rounded-xl border border-amber-400/20 bg-amber-400/5 p-3 text-xs break-words text-amber-200">{local.error.split("\n")[0]}</div>}
      <Card>
        <CardHeader title="角色进度" icon={<Users size={16} />} subtitle={running ? (all ? "按列表顺序依次挑战" : "单人挑战中") : "点击角色可切换挑战目标"}
          action={<div className="flex items-center gap-3">
            <button type="button" aria-pressed={all} disabled={!form || busy || running || saving}
              onClick={() => update("characterId", "all")}
              className={`flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-xs ${all ? "border-rose-400/40 bg-rose-500/15 text-rose-200" : "border-white/10 text-zinc-300 hover:bg-white/5"}`}>
              <Users size={13} />全角色
            </button>
            <button className="flex items-center gap-1 text-xs text-zinc-400 hover:text-white disabled:opacity-40" disabled={!connected || !userId}
              onClick={() => setRefresh(v => v + 1)}><RefreshCw size={13} />刷新</button>
          </div>} />
        <div className="grid gap-1.5 p-3 min-[1210px]:grid-cols-2">
          {characters.map(c => {
            const row = progress(c.value);
            const outcome = outcomes.get(c.value);
            const selectedRow = c.value === focus;
            const done = !!row?.total && row.completed === row.total;
            const state = outcome?.reason ?? outcome?.phase;
            return <button key={c.value} disabled={!form || busy || saving || running}
              onClick={() => update("characterId", c.value)} aria-pressed={selectedRow}
              className={`rounded-xl border px-3 py-2.5 text-left transition enabled:hover:bg-white/5 ${selectedRow
                ? "border-rose-400/35 bg-rose-500/10" : "border-transparent bg-white/[0.025]"}`}>
              <div className="mb-2 flex items-center gap-2 text-xs">
                <span className="truncate font-medium text-zinc-100">{nameOf(c.label)}</span>
                {state ? <span className={`text-[10px] ${state === "defeat" || state === "retired" ? "text-amber-300" : "text-rose-200"}`}>{labels[state] ?? state}</span>
                  : done ? <Check size={13} className="text-emerald-400" /> : null}
                <span className="ml-auto font-mono text-zinc-300">{row ? `${row.completed}/${row.total}` : "—"}</span>
                {row?.stars != null && <span className="flex items-center gap-0.5 font-mono text-[11px] text-amber-200"><Star size={11} fill="currentColor" />{row.stars}</span>}
              </div>
              <Bar row={row} />
            </button>;
          })}
        </div>
      </Card>
    </div>
    <div className="space-y-4 min-[960px]:sticky min-[960px]:top-0">
      <Card>
        <CardHeader title="挑战设置" icon={<SlidersHorizontal size={16} />} action={
          <button onClick={save} disabled={saving || !form || invalid || busy}
            className="flex items-center gap-1.5 text-xs text-zinc-300 hover:text-white disabled:opacity-40">
            <Save size={14} />{saving ? "保存中…" : "保存配置"}
          </button>} />
        <div className="p-5">
          {configError && <p role="alert" className="text-xs text-amber-300">{configError}</p>}
          <fieldset disabled={!form || busy || saving || running} className="min-w-0 space-y-4">
            <div>
              <label className="mb-2 block text-xs text-zinc-300" htmlFor="tower-target">挑战角色</label>
              <div className="relative">
                <select id="tower-target" className={`${input} appearance-none pr-7`} value={target} onChange={e => update("characterId", e.target.value)}>
                  {choices.map(c => <option className="bg-[#11151f]" key={c.value} value={c.value}>{nameOf(c.label)}</option>)}
                </select>
                <ChevronDown className="pointer-events-none absolute right-2.5 top-3 text-zinc-400" size={15} />
              </div>
              {all && <p className="mt-2 text-[11px] leading-relaxed text-rose-200">到顶、未通过、已弃考或今日已尝试时切换角色。层数上限由全队共享。</p>}
            </div>
            {numbers.map(f => <label className="block space-y-1.5 text-xs text-zinc-300" key={f.key}>
              <span className="block">{f.label}</span>
              <input type="number" className={input} min={f.min ?? undefined} max={f.max ?? undefined}
                step={f.step ?? undefined} value={String(form?.[f.key] ?? "")}
                onChange={e => update(f.key, e.target.value === "" ? "" : e.target.valueAsNumber)} />
            </label>)}
            <div className="border-y border-white/[0.07] py-1">
              <SwitchRow label={toggle.label} description={toggle.description ?? undefined}
                checked={form?.autoRetire === true} onChange={v => update(toggle.key, v)} />
            </div>
          </fieldset>
          <p className="my-3 text-[11px] leading-relaxed text-zinc-400">自动组卡会替换当前编队。可从游戏主页、选人页或楼层列表启动。未保存的修改仅用于本次运行。</p>
          {invalid && form && <p className="mb-2 text-xs text-amber-200">请检查层数上限与求解时间。</p>}
          {running ? <button disabled={!active} onClick={onStop} className="flex w-full items-center justify-center gap-2 rounded-xl border border-amber-500/30 bg-amber-500/10 py-3 text-sm font-semibold text-amber-200">
            <Square size={14} fill="currentColor" />停止爬塔
          </button> : <button disabled={!connected || !form || !selected || invalid || busy || saving}
            onClick={() => onRun(manifest.relPath, form)}
            className="flex w-full items-center justify-center gap-2 rounded-xl bg-rose-600 py-3 text-sm font-semibold text-white transition hover:bg-rose-500 disabled:cursor-not-allowed disabled:opacity-40">
            <Play size={15} fill="currentColor" />{all ? "开始全角色爬塔" : "开始爬塔"}
          </button>}
        </div>
      </Card>
      {!running && batch && <Card className="p-4">
        <div className="flex items-center gap-2 text-xs font-semibold"><Flag size={14} className="text-rose-300" />本次结果</div>
        <p className="mt-2 text-xs leading-relaxed text-zinc-300">{batch.characterId === "all" ? `已处理 ${batch.results.length} / ${characters.length} 位角色` : label(batch.characterId)} · {labels[batch.reason ?? "finished"]}</p>
        <p className="mt-1 text-xs text-zinc-400">挑战 {batch.attempts} 层，通关 {batch.cleared} 层</p>
        {last?.score != null && <p className="mt-1 text-xs text-zinc-400">最后得分 {number(last.score)}</p>}
      </Card>}
    </div>
  </div>;
}
