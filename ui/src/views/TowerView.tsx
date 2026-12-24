import { useEffect, useState } from "react";
import { Check, Crown, Flag, Layers3, Play, RefreshCw, Save, SlidersHorizontal, Star, Users } from "lucide-react";
import { api, type RunStatusDto, type ScriptManifest, type TaskViewProps } from "../api";
import { Badge, Card, CardHeader, SwitchRow } from "../components/ui";
import { effortError, SolverEffort, solverFields } from "../components/SolverEffort";

type Progress = { characterId: string; total?: number; completed?: number; stars?: number };
type Row = Progress & {
  phase: string; reason?: string; floor?: number; turn?: number; turns?: number;
  attempts: number; cleared: number; liveScore?: number; score?: number;
  prediction?: { expectedScore: number; opponentScore: number; targetStars: number };
};
type Batch = { characterId: string; results: Row[]; attempts: number; cleared: number; reason?: string };
export type TowerRun = {
  userId?: string | null; running: boolean; target?: string; result?: unknown; error?: string;
};
type Props = Pick<TaskViewProps, "manifest" | "busy" | "notify"> & {
  status: RunStatusDto | null; run?: TowerRun;
  onRun: (path: string, args: unknown) => Promise<void>;
};

const labels: Record<string, string> = {
  selecting: "选人中", preparing: "自动组卡", starting: "进入考试", exam: "考试中",
  settling: "结算中", retiring: "弃考中", retired: "已弃考", defeat: "未通过",
  already_attempted: "今日已挑战", locked: "楼层未解锁", unavailable: "暂不可选",
  complete: "全层满星", limit: "达到上限", finished: "已完成",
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

export function TowerView({ manifest, status, busy, run, onRun, notify }: Props) {
  const [form, setForm] = useState<Record<string, unknown>>();
  const [saved, setSaved] = useState<Record<string, unknown>>();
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
  const choices = settings.find(f => f.key === "characterId")?.options.filter(c => c.value) ?? [];
  const characters = choices.filter(c => c.value !== "all");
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
    return observed?.total != null && (running || !account || observed.completed! > account.completed!
      || (observed.completed === account.completed && (observed.stars ?? 0) >= (account.stars ?? 0)))
      ? observed : account;
  };
  const known = characters.map(c => progress(c.value)).filter((r): r is Progress => !!r?.total && r.completed != null);
  const aggregate = known.length ? {
    characterId: "all",
    completed: known.reduce((sum, r) => sum + r.completed!, 0),
    total: known.reduce((sum, r) => sum + r.total!, 0),
    stars: known.every(r => r.stars != null) ? known.reduce((sum, r) => sum + r.stars!, 0) : undefined,
  } : undefined;
  const hero = focus && focus !== "all" ? progress(focus) : aggregate;
  const fields = solverFields(settings);
  const numbers = settings.filter(f => f.type === "integer" && f !== fields?.budget);
  const badEffort = form && effortError(fields, form);
  const toggle = settings.find(f => f.key === "autoRetire");
  const invalid = numbers.find(f => {
    const v = form?.[f.key];
    return typeof v !== "number" || !Number.isSafeInteger(v) || v < (f.min ?? -Infinity)
      || v > (f.max ?? Infinity);
  });
  const validTarget = choices.some(c => c.value === selected);
  const changed = settings.some(f => form?.[f.key] !== saved?.[f.key]);
  const locked = !form || busy || saving || running;
  const update = (key: string, value: unknown) => setForm(prev => ({ ...prev, [key]: value }));

  useEffect(() => {
    let closed = false;
    api.getScriptConfig(manifest.configNamespace, manifest.configDefaults).then(value => {
      if (!closed) {
        setForm(value);
        setSaved(value);
      }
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
    if (!form || saving || invalid || badEffort) return;
    setSaving(true);
    try {
      await api.saveScriptConfig(manifest.configNamespace, form);
      setSaved(form);
      notify("已保存偶像之路配置", "success");
    } catch (e) {
      notify(`保存失败：${e}`, "error");
    } finally { setSaving(false); }
  }

  if (!characters.length || !toggle) {
    return <Card className="p-5 text-sm text-amber-200">缺少挑战设置，请检查偶像之路脚本版本。</Card>;
  }

  const detail = outcomes.get(focus) ?? batch?.results.at(-1);
  const hint = !connected ? "连接游戏后可查看通关进度" : !userId ? "登录游戏后可查看通关进度" :
    syncError || (known.length < characters.length ? `已同步 ${known.length} / ${characters.length} 位角色` : undefined);
  return <div className="mx-auto grid max-w-7xl items-start gap-4 min-[960px]:grid-cols-[minmax(0,1fr)_312px] xl:grid-cols-[minmax(0,1fr)_350px]">
    <div className="min-w-0 space-y-4">
      {running && <Card className="p-5">
        <div className="mb-3 flex flex-wrap items-center gap-3 text-xs text-zinc-400" role="status">
          <Layers3 className="size-4 text-rose-300" />
          <h2 className="text-base font-semibold text-white">{focus ? label(focus) : "准备爬塔"}</h2>
          <Badge tone="rose" dot pulse>{labels[current?.phase ?? ""] ?? "准备中"}</Badge>
          {current?.floor && <span>第 {current.floor} 层{current.turn ? ` · 回合 ${current.turn} / ${current.turns}` : ""}</span>}
          {all && batch && <span className="ml-auto">第 {batch.results.length} / {characters.length} 位</span>}
        </div>
        {hero && <Bar row={hero} large />}
        {current?.prediction && <div className="mt-4 grid grid-cols-3 divide-x divide-white/10">
          {[
            ["当前得分", number(current.liveScore ?? current.score)],
            ["开局预估", number(current.prediction.expectedScore)],
            [`${current.prediction.targetStars} 星对手`, number(current.prediction.opponentScore)],
          ].map(([title, value]) => <div key={title} className="pl-4 first:pl-0">
            <div className="text-xs text-zinc-400">{title}</div>
            <div className="mt-1 font-mono text-lg font-semibold">{value}</div>
          </div>)}
        </div>}
        {batch && <p className="mt-3 text-xs text-zinc-300">已挑战 {batch.attempts} 层，通关 {batch.cleared} 层</p>}
      </Card>}
      {local?.error && !running && <div role="alert" className="rounded-xl border border-amber-400/20 bg-amber-400/5 p-3 text-xs break-words text-amber-200">{local.error.split("\n")[0]}</div>}
      <Card>
        <CardHeader title={running ? "角色进度" : "选择挑战角色"} icon={<Users size={16} className="text-rose-300" />} subtitle={hint}
          action={connected && userId && (
            <button className="flex items-center gap-1 text-xs text-zinc-400 hover:text-white"
              onClick={() => setRefresh(v => v + 1)}><RefreshCw size={13} />刷新进度</button>
          )} />
        <div className="grid grid-cols-2 gap-2 p-3">
          {choices.map(c => {
            const isAll = c.value === "all";
            const row = isAll ? aggregate : progress(c.value);
            const outcome = outcomes.get(c.value);
            const selectedRow = c.value === target;
            const done = !!row?.total && row.stars === row.total * 3 && (!isAll || known.length === characters.length);
            const state = outcome?.reason ?? outcome?.phase;
            return <button key={c.value} disabled={locked}
              onClick={() => update("characterId", selectedRow ? "" : c.value)} aria-pressed={selectedRow}
              className={`min-w-0 rounded-xl border px-3 py-2.5 text-left transition enabled:hover:bg-white/[0.06] ${isAll ? "col-span-2" : ""} ${selectedRow
                ? "border-rose-400/50 bg-rose-500/10" : "border-transparent bg-white/[0.03]"}`}>
              <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs tabular-nums">
                <span className={`flex items-center gap-1 text-[13px] font-medium ${selectedRow ? "text-rose-200" : "text-zinc-100"}`}>
                  {selectedRow && <Check size={14} />}{nameOf(c.label)}
                </span>
                {state ? <span className={state === "defeat" || state === "retired" ? "text-amber-300" : "text-rose-200"}>{labels[state] ?? state}</span>
                  : done ? <Crown size={13} className="text-emerald-400" aria-label="全层满星" /> : null}
                {connected && userId && <span className="ml-auto text-zinc-300">
                  {row?.completed != null && row.total != null ? `${row.completed}/${row.total} 层` : "—"}
                </span>}
                {row?.stars != null && <span className="flex items-center gap-0.5 text-amber-200"><Star size={11} fill="currentColor" />{row.stars}</span>}
              </div>
              {row?.completed != null && row.total != null && <div className="mt-2"><Bar row={row} /></div>}
            </button>;
          })}
        </div>
      </Card>
    </div>
    <div className="space-y-4 min-[960px]:sticky min-[960px]:top-0">
      <Card>
        <CardHeader title="挑战设置" icon={<SlidersHorizontal size={16} />} action={
          <button onClick={save} disabled={locked || !!invalid || !!badEffort || !changed}
            className="flex items-center gap-1.5 text-xs text-zinc-300 enabled:hover:text-white disabled:opacity-40">
            <Save size={14} />{saving ? "保存中…" : "保存配置"}
          </button>} />
        <div className="space-y-3 p-4 xl:p-5">
          {configError && <p role="alert" className="text-xs text-amber-300">{configError}</p>}
          <p className="text-xs leading-relaxed text-rose-200">从最低的未满 3 星楼层开始，跳过今天已挑战的楼层。
            {all && "该角色无可挑战楼层、未通过或弃考时，按列表顺序换人。"}</p>
          <fieldset disabled={locked} className="min-w-0 space-y-3">
            {numbers.map(f => <label className="block space-y-1.5 text-xs text-zinc-300" key={f.key}>
              <span className="block">{f.label}</span>
              <input type="number" className={input} min={f.min ?? undefined} max={f.max ?? undefined}
                step={f.step ?? undefined} value={String(form?.[f.key] ?? "")}
                aria-invalid={!!form && invalid === f}
                onChange={e => update(f.key, e.target.value === "" ? "" : e.target.valueAsNumber)} />
              {form && invalid === f && <span role="alert" className="block text-amber-200">
                请输入{f.max == null ? `不小于 ${f.min}` : `${f.min} 至 ${f.max}`} 的整数。
              </span>}
            </label>)}
            {fields && form && <SolverEffort fields={fields} values={form} scope="tower"
              disabled={locked} busy={running} onChange={patch => setForm(prev => ({ ...prev, ...patch }))} />}
            <div className="border-y border-white/[0.07]">
              <SwitchRow label={toggle.label} description={toggle.description ?? undefined}
                checked={form?.autoRetire === true} onChange={v => update(toggle.key, v)} />
            </div>
          </fieldset>
          {!running && <>
            <div className="space-y-1 text-xs leading-relaxed text-zinc-400">
              <p>可从游戏主页、选人页或楼层列表启动。</p>
              {changed && <p>未保存的修改仅本次有效。</p>}
              <p className="text-amber-200">自动组卡会替换当前编队，原编队不会保留。</p>
            </div>
            <button disabled={!connected || locked || !validTarget || !!invalid || !!badEffort}
              onClick={() => onRun(manifest.relPath, form)}
              className="flex w-full items-center justify-center gap-2 rounded-xl bg-rose-600 py-3 text-sm font-semibold text-white transition enabled:hover:bg-rose-500 disabled:cursor-not-allowed disabled:opacity-40">
              <Play size={15} fill="currentColor" />{validTarget ? `开始爬塔 · ${label(selected)}` : "请先选择角色"}
            </button>
          </>}
        </div>
      </Card>
      {!running && batch && <Card className="p-4">
        <div className="flex items-center gap-2 text-xs font-semibold"><Flag size={14} className="text-rose-300" />上次结果</div>
        <p className="mt-2 text-xs leading-relaxed text-zinc-300">{batch.characterId === "all" ? `已处理 ${batch.results.length} / ${characters.length} 位角色` : label(batch.characterId)} · {labels[batch.reason ?? "finished"] ?? batch.reason}</p>
        <p className="mt-1 text-xs text-zinc-400">挑战 {batch.attempts} 层，通关 {batch.cleared} 层</p>
        {detail && (detail.score != null || detail.prediction) && <div className="mt-2 space-y-1 text-xs text-zinc-400">
          {batch.characterId === "all" && <p>{label(detail.characterId)}</p>}
          {detail.score != null && <p>最后得分 {number(detail.score)}</p>}
          {detail.prediction && <p>开局预估 {number(detail.prediction.expectedScore)} · {detail.prediction.targetStars} 星对手 {number(detail.prediction.opponentScore)}</p>}
        </div>}
      </Card>}
    </div>
  </div>;
}
