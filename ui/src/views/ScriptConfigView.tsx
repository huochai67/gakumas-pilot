import { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  Code2,
  ExternalLink,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  X,
} from "lucide-react";
import { api, ConfigFieldSchema, ScriptManifest } from "../api";
import { Badge, Card, CardHeader, SwitchRow } from "../components/ui";
import { effortError, SolverEffort, solverFields } from "../components/SolverEffort";

interface ScriptConfigViewProps {
  manifests: ScriptManifest[];
  initialScript?: string | null;
  onReloadManifests: () => Promise<void>;
  onOpenLua?: (relPath: string) => void;
  onOpenTask: (id: "daily.shop" | "daily.contest" | "produce.run" | "events.tower") => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

const CATEGORY_LABELS: Record<string, string> = {
  daily: "日常",
  events: "活动",
  produce: "培育",
};

const input = "min-w-0 rounded-lg border border-white/10 bg-black/25 px-3 py-2 text-xs text-zinc-100 focus:border-rose-400";
const button = "inline-flex items-center justify-center gap-1.5 rounded-lg border border-white/10 bg-white/[0.03] px-2.5 py-1.5 text-xs text-zinc-300 hover:bg-white/[0.08] disabled:opacity-40";

type Values = Record<string, unknown>;
const serialize = (value: Values) => JSON.stringify(value, null, 2);

function groupBy<T>(items: T[], key: (item: T) => string) {
  const groups = new Map<string, T[]>();
  for (const item of items) {
    const name = key(item);
    if (!groups.has(name)) groups.set(name, []);
    groups.get(name)!.push(item);
  }
  return [...groups];
}

export function ScriptConfigView({
  manifests,
  initialScript,
  onReloadManifests,
  onOpenLua,
  onOpenTask,
  notify,
}: ScriptConfigViewProps) {
  const configurable = useMemo(
    () => manifests.filter((m) => m.configSchema.length > 0)
      .sort((a, b) => Number(b.id === "daily.run_all") - Number(a.id === "daily.run_all")),
    [manifests],
  );
  const [selectedRel, setSelectedRel] = useState(initialScript);
  const active = configurable.find((m) => m.relPath === selectedRel) ?? configurable[0];
  const page = active?.id === "daily.shop" || active?.id === "daily.contest" ||
    active?.id === "produce.run" || active?.id === "events.tower" ? active.id : null;
  const solver = page === "produce.run" || page === "events.tower" ? solverFields(active.configSchema) : undefined;
  const [values, setValues] = useState<Values>({});
  const [saved, setSaved] = useState<Values | null>(null);
  const [json, setJson] = useState<string | null>(null);
  const [jsonError, setJsonError] = useState("");
  const [loadError, setLoadError] = useState("");
  const [retry, setRetry] = useState(0);
  const [saving, setSaving] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [draftTag, setDraftTag] = useState<Record<string, string>>({});
  const form = useRef<HTMLFormElement>(null);

  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    setSaved(null);
    setLoadError("");
    setJson(null);
    setJsonError("");
    setDraftTag({});
    api.getScriptConfig(active.configNamespace, active.configDefaults).then((next) => {
      if (cancelled) return;
      setValues(next);
      setSaved(next);
    }).catch((e) => {
      if (!cancelled) setLoadError(String(e));
    });
    return () => { cancelled = true; };
    // A rescan replaces the manifest object. Keep the draft if its identity is unchanged.
  }, [active?.relPath, active?.configNamespace, retry]);

  const dirty = useMemo(() => saved !== null && (json ?? serialize(values)) !== serialize(saved), [saved, json, values]);

  useEffect(() => {
    function saveShortcut(e: KeyboardEvent) {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        if (document.querySelector("dialog[open]")) return;
        if (dirty && !saving) form.current?.requestSubmit();
      }
    }
    window.addEventListener("keydown", saveShortcut);
    return () => window.removeEventListener("keydown", saveShortcut);
  }, [dirty, saving]);

  function parseDraft() {
    if (json === null) return values;
    try {
      const parsed = JSON.parse(json);
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        setJsonError("请输入一个 JSON 对象。");
        return null;
      }
      const error = effortError(solver, parsed);
      if (error) {
        setJsonError(error);
        return null;
      }
      return parsed as Values;
    } catch (e) {
      setJsonError("JSON 格式错误，" + e);
      return null;
    }
  }

  function switchMode() {
    if (json === null) {
      if (form.current?.reportValidity()) setJson(serialize(values));
    } else {
      const next = parseDraft();
      if (!next) return;
      setValues(next);
      setJson(null);
    }
    setJsonError("");
  }

  async function save(reset = false) {
    if (!active || saved === null || saving || (!dirty && !reset)) return;
    if (reset && !window.confirm("将立即覆盖「" + active.name + "」的已保存设置和当前修改。确定恢复默认值？")) return;
    const next = reset ? active.configDefaults : parseDraft();
    if (!next) return;
    const error = effortError(solver, next);
    if (error) return notify(error, "error");
    setSaving(true);
    try {
      if (reset) {
        await api.resetScriptConfig(active.configNamespace, next);
        setDraftTag({});
      } else {
        await api.saveScriptConfig(active.configNamespace, next);
      }
      setValues(next);
      setSaved(next);
      if (json !== null) setJson(serialize(next));
      setJsonError("");
      notify(active.name + (reset ? "已恢复默认值" : "已保存"), "success");
    } catch (e) {
      notify((reset ? "恢复默认值失败，" : "保存失败，") + e, "error");
    } finally {
      setSaving(false);
    }
  }

  const renderField = (field: ConfigFieldSchema) => {
    const { key, label, description, type, options } = field;
    if (solver && field === solver.effort) {
      return <div key={key} className="py-3">
        <SolverEffort fields={solver} values={values} scope={page === "events.tower" ? "tower" : "produce"}
          disabled={saving} onChange={patch => setValues(prev => ({ ...prev, ...patch }))} />
      </div>;
    }
    const val = values[key] ?? field.default;
    const update = (next: unknown) => setValues((prev) => ({ ...prev, [key]: next }));
    const heading = (
      <span className="block min-w-0 space-y-1">
        <span className="block text-[13px] font-medium text-zinc-200">{label}</span>
        {description && <span className="block text-xs leading-relaxed text-zinc-400">{description}</span>}
      </span>
    );

    if (type === "boolean") {
      return <SwitchRow key={key} label={label} description={description ?? undefined}
        checked={Boolean(val)} onChange={update} />;
    }

    if (type === "multiselect") {
      const selected = Array.isArray(val) ? val.map(String) : [];
      return (
        <div key={key} className="space-y-3 py-3">
          {heading}
          <div className="flex flex-wrap gap-2" role="group" aria-label={label}>
            {options.map((option) => {
              const checked = selected.includes(option.value);
              return (
                <button key={option.value} type="button" aria-pressed={checked}
                  onClick={() => update(checked ? selected.filter((v) => v !== option.value) : [...selected, option.value])}
                  className={checked
                    ? "inline-flex items-center gap-1.5 rounded-lg border border-rose-400/40 bg-rose-500/15 px-2.5 py-1.5 text-xs text-rose-100"
                    : button}>
                  {checked ? <Check className="size-3.5" /> : <Plus className="size-3.5" />}
                  {option.label}
                </button>
              );
            })}
          </div>
        </div>
      );
    }

    if (type === "string_list") {
      const list = Array.isArray(val) ? val.map(String) : [];
      const draft = draftTag[key] ?? "";
      const setTag = (value: string) => setDraftTag((prev) => ({ ...prev, [key]: value }));
      function addItem() {
        const item = draft.trim();
        if (!item) return;
        if (!list.includes(item)) update([...list, item]);
        setTag("");
      }
      return (
        <div key={key} className="space-y-2.5 py-3">
          {heading}
          {list.length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {list.map((item) => (
                <button type="button" key={item} aria-label={"移除 " + item}
                  className={button + " max-w-full hover:text-rose-300"}
                  onClick={() => update(list.filter((x) => x !== item))}>
                  <span className="break-all">{item}</span><X className="size-3 shrink-0" />
                </button>
              ))}
            </div>
          )}
          <div className="flex gap-2">
            <input value={draft} aria-label={label}
              onChange={(e) => setTag(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  addItem();
                }
              }}
              placeholder={field.placeholder ?? "输入后按回车添加"} className={input + " flex-1"} />
            <button type="button" disabled={!draft.trim()} onClick={addItem} className={button}>
              <Plus className="size-3.5" /> 添加
            </button>
          </div>
        </div>
      );
    }

    const numeric = type === "integer" || type === "number";
    return (
      <label key={key} className="flex flex-wrap items-center justify-between gap-x-5 gap-y-2 py-3">
        <span className="min-w-0 flex-[1_1_16rem]">{heading}</span>
        {type === "select" ? (
          <select value={String(val ?? "")} aria-label={label} onChange={(e) => update(e.target.value)}
            className={input + " max-w-full bg-[#11151f]"}>
            {!options.some((opt) => opt.value === String(val ?? "")) &&
              <option value={String(val ?? "")} disabled>{String(val || "请选择")}</option>}
            {options.map((opt) => <option key={opt.value} value={opt.value}>{opt.label}</option>)}
          </select>
        ) : numeric ? (
          <input type="number" required aria-label={label}
            min={field.min ?? undefined} max={field.max ?? undefined} step={field.step ?? (type === "integer" ? 1 : "any")}
            value={String(val ?? "")}
            onChange={(e) => update(e.target.value === "" ? "" : e.target.valueAsNumber)}
            className={input + " w-28 font-mono"} />
        ) : (
          <input value={String(val ?? "")} aria-label={label} placeholder={field.placeholder ?? undefined}
            onChange={(e) => update(e.target.value)} className={input + " flex-[1_1_14rem]"} />
        )}
      </label>
    );
  };

  const refresh = (
    <button type="button" className={button} disabled={refreshing || saving} title="刷新脚本列表"
      aria-label="刷新脚本列表" onClick={async () => {
        setRefreshing(true);
        try { await onReloadManifests(); } finally { setRefreshing(false); }
      }}>
      <RefreshCw className={refreshing ? "size-3.5 animate-spin" : "size-3.5"} />
    </button>
  );

  if (!active) {
    return <Card className="flex items-center justify-center gap-3 p-12 text-sm text-zinc-400">
      暂无可配置的脚本{refresh}
    </Card>;
  }

  // New configurations use the step picker. Surface the legacy override only if
  // it is active, so users can see and turn off a forced draw in older settings.
  const fields = active.configSchema.filter(field =>
    !(solver?.effort && field === solver.budget) &&
    (active.id !== "daily.run_all" || field.key !== "runCapsule" || values.runCapsule === true ||
    saved?.runCapsule === true));
  const sections = groupBy(fields, (field) => field.section || "基本设置");
  return (
    <div className="grid h-full grid-cols-[minmax(12rem,23%)_minmax(0,1fr)] gap-4">
      <Card className="flex min-h-0 flex-col overflow-hidden">
        <CardHeader title="选择脚本" action={refresh} />
        <div className="flex-1 space-y-5 overflow-auto p-3">
          {groupBy(configurable, (m) => m.category).map(([category, list]) => (
            <div key={category} className="space-y-1">
              <div className="mb-2 px-2 text-xs text-zinc-400">{CATEGORY_LABELS[category] || category}</div>
              {list.map((m) => {
                const selected = m === active;
                return (
                  <button key={m.relPath} aria-current={selected || undefined} disabled={saving}
                    title={m.relPath} onClick={() => {
                      if (selected || (dirty && !window.confirm("切换脚本会丢弃未保存的更改。确定切换？"))) return;
                      setSelectedRel(m.relPath);
                    }}
                    className={"block w-full rounded-lg px-3 py-2.5 text-left text-[13px] transition " +
                      (selected ? "bg-rose-500/15 text-rose-100 ring-1 ring-rose-500/35"
                        : "text-zinc-300 hover:bg-white/[0.05]")}>
                    {m.name}
                  </button>
                );
              })}
            </div>
          ))}
        </div>
      </Card>

      <form ref={form} data-unsaved={dirty || undefined} className="flex min-h-0 flex-col gap-3"
        onSubmit={(e) => { e.preventDefault(); void save(); }}>
        <Card className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div className="flex min-w-0 items-center gap-2">
            <h2 className="text-sm font-semibold text-white">{active.name}</h2>
            {dirty && <Badge tone="amber">未保存</Badge>}
          </div>
          <fieldset disabled={saving || saved === null} className="flex flex-wrap items-center gap-2">
            {page && (
              <button type="button" onClick={() => onOpenTask(page)} className={button}>
                <ExternalLink className="size-3.5" /> 任务页
              </button>
            )}
            {onOpenLua && <button type="button" onClick={() => onOpenLua(active.relPath)} className={button}>
              <Code2 className="size-3.5" /> 源码
            </button>}
            <button type="button" onClick={switchMode} className={button}>
              {json === null ? "编辑 JSON" : "返回表单"}
            </button>
            <button type="button" onClick={() => save(true)} className={button}>
              <RotateCcw className="size-3.5" /> 恢复默认
            </button>
            <button type="submit" disabled={!dirty || saving} title="保存配置 (Ctrl+S)"
              className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3.5 py-1.5 text-xs font-semibold text-white hover:bg-rose-500 disabled:opacity-40">
              <Save className="size-3.5" /> {saving ? "保存中…" : "保存"}
            </button>
          </fieldset>
        </Card>

        {loadError ? (
          <Card className="space-y-3 p-5 text-xs text-rose-200">
            <p role="alert" className="break-all">读取配置失败，{loadError}</p>
            <button type="button" className={button} onClick={() => setRetry((n) => n + 1)}>重试</button>
          </Card>
        ) : saved === null ? (
          <div className="py-12 text-center text-sm text-zinc-400">正在读取配置…</div>
        ) : json !== null ? (
          <Card className="flex min-h-0 flex-1 flex-col gap-3 p-4">
            <p className="font-mono text-xs text-zinc-400">config/{active.configNamespace}.json</p>
            {jsonError && <p role="alert" className="break-all text-xs text-rose-300">{jsonError}</p>}
            <textarea value={json} disabled={saving} aria-label="JSON 配置" spellCheck={false}
              onChange={(e) => { setJson(e.target.value); setJsonError(""); }}
              className={input + " min-h-0 flex-1 resize-none font-mono leading-relaxed"} />
          </Card>
        ) : (
          <fieldset disabled={saving} key={active.relPath} className="min-h-0 min-w-0 flex-1 space-y-3 overflow-auto pr-1">
            {sections.map(([sectionTitle, fields]) => (
              <Card key={sectionTitle}>
                {sections.length > 1 && <CardHeader title={sectionTitle} />}
                <div className="divide-y divide-white/[0.06] px-5 py-1.5">{fields.map(renderField)}</div>
              </Card>
            ))}
          </fieldset>
        )}
      </form>
    </div>
  );
}
