import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Timer } from "lucide-react";
import { api, type ConfigFieldSchema, type ConfigFieldOption } from "../api";

type Scope = "produce" | "tower";
type Values = Record<string, unknown>;
type Patch = { solverBudgetMs: number; solverEffort?: string };
type Fields = { budget: ConfigFieldSchema; effort?: ConfigFieldSchema };
const phaseNames = { lesson: "课程", midterm: "期中", final: "期末", tower: "爬塔" };
const effortColors: Record<string, string> = {
  auto: "#a99aff",
  fast: "#55c9ff",
  balanced: "#50dfb2",
  deep: "#ffbd61",
  max: "#ff668a",
};
type Estimate = { phase: keyof typeof phaseNames; effort: string; budgetMs: number; samples: number };

export function solverFields(schema: ConfigFieldSchema[]): Fields | undefined {
  const budget = schema.find(f => f.key === "solverBudgetMs" && f.type === "integer");
  const effort = schema.find(f => f.key === "solverEffort" && f.type === "select" && f.options.length > 1);
  return budget && { budget, effort };
}

// Zero is reserved for automatic timing. Positive values from older files stay fixed.
const minimum = (budget: ConfigFieldSchema) => Math.max(50, budget.min ?? 0);
const maximum = (budget: ConfigFieldSchema) => budget.max ?? 30000;

export function effortError(fields: Fields | undefined, values: Values) {
  if (!fields) return;
  const { effort, budget } = fields;
  const { solverEffort: choice = effort?.default, solverBudgetMs: ms = budget.default } = values;
  if (effort && !effort.options.some(o => o.value === choice)) return "请选择有效的思考强度。";
  if (effort && ms === 0) return;
  if (typeof ms !== "number" || !Number.isSafeInteger(ms) || ms < minimum(budget) || ms > maximum(budget)) {
    return `每次规划时间须为 ${minimum(budget)} 至 ${maximum(budget)} 毫秒的整数。`;
  }
}

function duration(ms: number) {
  return ms < 1000 ? `${ms} 毫秒` : `${Number((ms / 1000).toFixed(2))} 秒`;
}

function EstimatePreview({ scope, choice, options, busy }: {
  scope: Scope; choice: string; options: ConfigFieldOption[]; busy?: boolean;
}) {
  const [rows, setRows] = useState<Estimate[] | null>();
  useEffect(() => {
    let closed = false;
    // A completed run can change the local estimate. Never poll the solver while dragging.
    if (busy) return;
    api.evalOffline('return require("lib.solver_effort").preview(snapshot)', { scope, solverEffort: choice })
      .then(({ result }) => {
        if (closed) return;
        const valid = Array.isArray(result) && result.length && result.every(row =>
          row && Object.hasOwn(phaseNames, row.phase) && Number.isFinite(row.budgetMs) && row.budgetMs > 0 &&
          Number.isFinite(row.samples) && options.some(o => o.value === row.effort));
        setRows(valid ? result : null);
      }).catch(() => { if (!closed) setRows(null); });
    return () => { closed = true; };
  }, [scope, choice, options, busy]);
  if (!rows) return <p className="text-xs text-zinc-400">
    {rows === null ? "暂时无法预估规划时间" : busy ? "运行结束后更新预估" : "正在预估规划时间…"}
  </p>;
  const automatic = choice === "auto";
  const effortName = (row: Estimate) => options.find(o => o.value === row.effort)?.label;
  if (scope === "tower") {
    const row = rows[0];
    return <p className="text-xs text-zinc-400">
      {automatic && <span className="text-zinc-200">自动选用{effortName(row)} · </span>}
      {row.samples ? "每次规划约 " : "初始规划约 "}{duration(row.budgetMs)}
    </p>;
  }
  return (
    <div className="space-y-2 text-xs text-zinc-400">
      <div className="flex items-center justify-between gap-2">
        <span>每次规划预计用时</span>
        <span>{rows.every(r => r.samples > 0) ? "已按本机校准" :
          rows.some(r => r.samples > 0) ? "部分为初始值" : "运行后自动校准"}</span>
      </div>
      <dl className="grid grid-cols-3 divide-x divide-white/10 rounded-lg bg-black/20 py-2 text-center">
        {rows.map(row => (
          <div key={row.phase} title={row.samples ? `已采样 ${row.samples} 次` : "暂无本机样本，使用初始值"}>
            <dt>{phaseNames[row.phase]}{automatic && ` · ${effortName(row)}`}</dt>
            <dd className="mt-1 font-medium tabular-nums text-zinc-100">{duration(row.budgetMs)}</dd>
          </div>
        ))}
      </dl>
    </div>
  );
}

function FixedTimeDialog({ field, initial, disabled, onApply, onClose }: {
  field: ConfigFieldSchema; initial: string; disabled: boolean; onApply: (ms: number) => void; onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [draft, setDraft] = useState(initial);
  const ms = Number(draft);
  const min = minimum(field), max = maximum(field);
  const valid = Number.isSafeInteger(ms) && ms >= min && ms <= max;
  useEffect(() => { dialog.current?.showModal(); }, []);
  // The script editor is already a form. Keep this edit local until explicitly applied.
  return createPortal(
    <dialog ref={dialog} onClose={onClose} aria-label="自定义求解时间"
      className="m-auto w-80 rounded-2xl border border-white/10 bg-[#151b26] p-5 text-sm text-zinc-100 shadow-xl backdrop:bg-black/65">
      <form className="space-y-4" onSubmit={e => {
        e.preventDefault();
        e.stopPropagation();
        if (!valid || disabled) return;
        onApply(ms);
        dialog.current?.close();
      }}>
        <label className="block">
          每次规划时间（毫秒）
          <input autoFocus required type="number" min={min} max={max} step={1} value={draft}
            onChange={e => setDraft(e.target.value)} onFocus={e => e.target.select()}
            className="mt-3 w-full rounded-lg border border-white/10 bg-black/25 px-3 py-2 tabular-nums" />
        </label>
        <p className={draft && !valid ? "text-xs text-amber-200" : "text-xs text-zinc-400"}>
          请输入 {min} 至 {max} 的整数。固定时间后不再随设备性能调整。
        </p>
        <div className="flex justify-end gap-2 text-xs">
          <button type="button" className="rounded-lg px-3 py-2 hover:bg-white/10" onClick={() => dialog.current?.close()}>取消</button>
          <button type="submit" disabled={disabled || !valid} className="rounded-lg bg-rose-600 px-4 py-2 font-semibold enabled:hover:bg-rose-500 disabled:opacity-40">应用</button>
        </div>
      </form>
    </dialog>, document.body,
  );
}

export function SolverEffort({ fields, values, scope, disabled, busy, onChange }: {
  fields: Fields; values: Values; scope: Scope; disabled: boolean; busy?: boolean;
  onChange: (patch: Patch) => void | Promise<void>;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState<number>();
  const { effort, budget } = fields;
  const { solverEffort: choice = effort?.default, solverBudgetMs: ms = budget.default } = values;
  const options = effort?.options ?? [];
  const colors = options.map(o => effortColors[o.value] ?? "#a1a1aa");
  const current = options.findIndex(o => o.value === choice);
  const custom = ms !== 0;
  const index = draft ?? (custom ? -1 : current);
  const thumb = draft ?? Math.max(0, current);
  const error = effortError(fields, values);
  const inset = 50 / Math.max(1, options.length);
  function select(i: number) {
    setDraft(undefined);
    if (disabled || !options[i] || (!custom && i === current)) return;
    const focused = document.activeElement;
    const pending = onChange({ solverEffort: options[i].value, solverBudgetMs: 0 });
    // Autosaving temporarily disables the input. Keep arrow keys working after a slow write.
    if (pending && focused instanceof HTMLInputElement && focused.type === "range") {
      pending.then(() => requestAnimationFrame(() => {
        if (document.activeElement === document.body) focused.focus({ preventScroll: true });
      }));
    }
  }
  return (
    <div className="max-w-lg space-y-2">
      <div className="flex items-center justify-between gap-3">
        <span className="text-[13px] font-medium text-zinc-200">{effort?.label ?? "规划时间"}</span>
        <button type="button" disabled={disabled} aria-label="自定义求解时间" aria-haspopup="dialog"
          onClick={() => setEditing(true)}
          className={`inline-flex items-center gap-1.5 rounded-md px-2 py-1.5 text-xs enabled:hover:bg-white/10 disabled:opacity-60 ${custom ? "bg-rose-500/10 text-rose-200" : "text-zinc-400"}`}>
          <Timer size={14} />自定义{custom && typeof ms === "number" && ` · ${ms} ms`}
        </button>
      </div>
      {editing && <FixedTimeDialog field={budget} initial={custom ? String(ms) : ""} disabled={disabled}
        onClose={() => setEditing(false)}
        onApply={value => onChange({ solverBudgetMs: value, ...(effort && current < 0 && { solverEffort: String(effort.default) }) })} />}
      {effort && (
        <div className={disabled ? "opacity-60" : ""}>
          <div className="relative flex h-6 items-center">
            <input type="range" min={0} max={options.length - 1} step={1}
              value={thumb} disabled={disabled} aria-label={effort.label}
              aria-valuetext={options[index]?.label ?? "自定义"}
              className="effort-range absolute z-10 h-6 cursor-pointer opacity-0 disabled:cursor-not-allowed"
              style={{ left: `calc(${inset}% - 8px)`, width: `calc(${100 - inset * 2}% + 16px)` }}
              onChange={e => setDraft(e.target.valueAsNumber)}
              onPointerUp={e => { if (e.button === 0) select(e.currentTarget.valueAsNumber); }}
              onPointerCancel={() => setDraft(undefined)}
              onKeyUp={e => {
                // Home/End may leave the native range value unchanged when exiting fixed time.
                if (draft != null || e.key === "Home" || e.key === "End") select(e.currentTarget.valueAsNumber);
              }}
              onBlur={() => { if (draft != null) select(draft); }} />
            <div aria-hidden="true" className="effort-track" style={{ marginInline: `${inset}%` }}>
              <div className="absolute inset-y-0 -inset-x-1.5 overflow-hidden rounded-full bg-zinc-700">
                {index > 0 && <div className="h-full" style={{
                  backgroundImage: `linear-gradient(to right, ${colors.join(", ")})`,
                  clipPath: `inset(0 ${100 - 100 * index / (options.length - 1)}% 0 0)`,
                }} />}
              </div>
              {options.map((o, i) => <span key={o.value}
                style={{ left: `${100 * i / (options.length - 1)}%`, color: colors[i] }}
                data-muted={i > index || undefined}
                data-thumb={thumb === i || undefined} data-selected={index === i || undefined} />)}
            </div>
          </div>
          <div className="flex">
            {options.map(({ value, label }, i) => (
              <button key={value} type="button" aria-pressed={i === index} disabled={disabled} onClick={() => select(i)}
                style={i === index ? { color: colors[i] } : undefined}
                className="flex-1 rounded-md py-1.5 text-xs text-zinc-400 enabled:hover:bg-white/5 enabled:hover:text-white aria-pressed:font-semibold">
                {label}
              </button>
            ))}
          </div>
        </div>
      )}
      {error ? <p role="alert" className="text-xs text-amber-200">{error}</p>
        : custom ? effort && <p className="text-xs text-zinc-400">已固定规划时间，选择档位可恢复自动校准。</p>
        : effort && <EstimatePreview key={options[current].value} scope={scope} choice={options[current].value} options={options} busy={busy} />}
    </div>
  );
}
