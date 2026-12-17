import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Braces,
  Code2,
  ExternalLink,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  SlidersHorizontal,
  X,
} from "lucide-react";
import { api, ConfigFieldSchema, ScriptManifest } from "../api";
import { Badge, Card, CardHeader, SwitchRow } from "../components/ui";

interface ScriptConfigViewProps {
  manifests: ScriptManifest[];
  initialScript?: string | null;
  onReloadManifests: () => Promise<void>;
  onOpenLua?: (relPath: string) => void;
  onOpenTask: (id: "daily.shop" | "daily.contest" | "produce.run" | "events.tower") => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

const CATEGORY_LABELS: Record<string, string> = {
  daily: "日常自动化 (daily/)",
  events: "限时活动 (events/)",
  produce: "培育与考试 (produce/)",
};

export function ScriptConfigView({
  manifests,
  initialScript,
  onReloadManifests,
  onOpenLua,
  onOpenTask,
  notify,
}: ScriptConfigViewProps) {
  const configurable = useMemo(
    () => manifests.filter((m) => m.configSchema.length > 0),
    [manifests],
  );

  const [selectedRel, setSelectedRel] = useState<string>("");
  const [values, setValues] = useState<Record<string, unknown>>({});
  const [savedSnapshot, setSavedSnapshot] = useState<string>("{}");
  const [mode, setMode] = useState<"form" | "json">("form");
  const [rawJson, setRawJson] = useState<string>("{}");
  const [jsonError, setJsonError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [draftTag, setDraftTag] = useState<Record<string, string>>({});

  useEffect(() => {
    if (initialScript && configurable.some((m) => m.relPath === initialScript)) {
      setSelectedRel(initialScript);
    }
    // Only react when initialScript itself changes; otherwise clicking another script would snap back.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialScript]);

  useEffect(() => {
    if (configurable.length === 0) return;
    if (!selectedRel || !configurable.some((m) => m.relPath === selectedRel)) {
      const fallback =
        initialScript && configurable.some((m) => m.relPath === initialScript)
          ? initialScript
          : configurable[0].relPath;
      setSelectedRel(fallback);
    }
  }, [configurable, selectedRel, initialScript]);

  const activeManifest = useMemo(
    () => configurable.find((m) => m.relPath === selectedRel) ?? null,
    [configurable, selectedRel],
  );

  const loadConfigFor = useCallback(
    async (manifest: ScriptManifest) => {
      setLoading(true);
      setJsonError(null);
      try {
        const cfg = await api.getScriptConfig(
          manifest.configNamespace,
          manifest.configDefaults,
        );
        const pretty = JSON.stringify(cfg, null, 2);
        setValues(cfg);
        setRawJson(pretty);
        setSavedSnapshot(pretty);
      } catch (e) {
        notify(`加载脚本配置失败: ${e}`, "error");
      } finally {
        setLoading(false);
      }
    },
    [notify],
  );

  const page = activeManifest?.id === "daily.shop" || activeManifest?.id === "daily.contest" || activeManifest?.id === "produce.run" || activeManifest?.id === "events.tower"
    ? activeManifest.id : null;

  useEffect(() => {
    if (activeManifest) loadConfigFor(activeManifest);
    // Re-scanning Lua files must not replace unsaved form or JSON edits.
  }, [activeManifest?.relPath, activeManifest?.configNamespace, loadConfigFor]);

  const currentSerialized = useMemo(() => {
    if (mode === "json") return rawJson;
    return JSON.stringify(values, null, 2);
  }, [mode, rawJson, values]);

  const dirty = currentSerialized !== savedSnapshot;

  const handleSave = useCallback(async () => {
    if (!activeManifest) return;
    let payload: Record<string, unknown> = values;
    if (mode === "json") {
      try {
        const parsed = JSON.parse(rawJson);
        if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
          setJsonError("根节点必须是 JSON 对象 ({ ... })");
          return;
        }
        payload = parsed as Record<string, unknown>;
        setValues(payload);
        setJsonError(null);
      } catch (e) {
        setJsonError(`JSON 语法错误: ${e}`);
        return;
      }
    }

    setSaving(true);
    try {
      await api.saveScriptConfig(activeManifest.configNamespace, payload);
      const pretty = JSON.stringify(payload, null, 2);
      setRawJson(pretty);
      setSavedSnapshot(pretty);
      notify(`已保存至 config/${activeManifest.configNamespace}.json`, "success");
    } catch (e) {
      notify(`保存失败: ${e}`, "error");
    } finally {
      setSaving(false);
    }
  }, [activeManifest, mode, notify, rawJson, values]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        if (dirty) handleSave();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [dirty, handleSave]);

  const handleReset = async () => {
    if (!activeManifest) return;
    setSaving(true);
    try {
      const next = await api.resetScriptConfig(
        activeManifest.configNamespace,
        activeManifest.configDefaults,
      );
      const pretty = JSON.stringify(next, null, 2);
      setValues(next);
      setRawJson(pretty);
      setSavedSnapshot(pretty);
      setJsonError(null);
      notify(`已恢复默认配置: ${activeManifest.name}`, "info");
    } catch (e) {
      notify(`重置失败: ${e}`, "error");
    } finally {
      setSaving(false);
    }
  };

  const updateField = (key: string, nextVal: unknown) => {
    setValues((prev) => {
      const next = { ...prev, [key]: nextVal };
      setRawJson(JSON.stringify(next, null, 2));
      return next;
    });
  };

  const groupedManifests = useMemo(() => {
    const acc: Record<string, ScriptManifest[]> = {};
    for (const m of configurable) {
      (acc[m.category] ||= []).push(m);
    }
    return acc;
  }, [configurable]);

  const sections = useMemo(() => {
    if (!activeManifest) return [];
    const map = new Map<string, ConfigFieldSchema[]>();
    for (const f of activeManifest.configSchema) {
      const sec = f.section || "基本设置";
      const arr = map.get(sec) || [];
      arr.push(f);
      map.set(sec, arr);
    }
    return Array.from(map.entries());
  }, [activeManifest]);

  const renderField = (field: ConfigFieldSchema) => {
    const val = values[field.key] ?? field.default;

    if (field.type === "boolean") {
      return (
        <SwitchRow
          key={field.key}
          label={field.label}
          description={field.description ?? undefined}
          checked={Boolean(val)}
          onChange={(v) => updateField(field.key, v)}
        />
      );
    }

    if (field.type === "select") {
      return (
        <div key={field.key} className="space-y-1.5 py-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-zinc-200">{field.label}</span>
            <span className="font-mono text-[10px] text-zinc-500">{field.key}</span>
          </div>
          {field.description && (
            <p className="text-[11px] text-zinc-400">{field.description}</p>
          )}
          <div className="flex flex-wrap gap-1.5 pt-1">
            {field.options.map((opt) => {
              const selected = String(val ?? "") === opt.value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  onClick={() => updateField(field.key, opt.value)}
                  className={`rounded-lg border px-3 py-1.5 text-xs font-medium transition ${
                    selected
                      ? "border-rose-500/50 bg-rose-500/20 text-rose-100"
                      : "border-white/[0.08] bg-white/[0.03] text-zinc-400 hover:bg-white/[0.07] hover:text-zinc-200"
                  }`}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>
      );
    }

    if (field.type === "multiselect") {
      const arr = Array.isArray(val) ? val.map(String) : [];
      const toggleOpt = (ov: string) => {
        if (arr.includes(ov)) {
          updateField(
            field.key,
            arr.filter((x) => x !== ov),
          );
        } else {
          updateField(field.key, [...arr, ov]);
        }
      };
      return (
        <div key={field.key} className="space-y-1.5 py-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-zinc-200">{field.label}</span>
            <span className="font-mono text-[10px] text-zinc-500">{field.key}</span>
          </div>
          {field.description && (
            <p className="text-[11px] text-zinc-400">{field.description}</p>
          )}
          <div className="flex flex-wrap gap-1.5 pt-1">
            {field.options.map((opt) => {
              const active = arr.includes(opt.value);
              return (
                <button
                  key={opt.value}
                  type="button"
                  onClick={() => toggleOpt(opt.value)}
                  className={`rounded-lg border px-3 py-1.5 text-xs font-medium transition ${
                    active
                      ? "border-emerald-500/45 bg-emerald-500/20 text-emerald-200"
                      : "border-white/[0.08] bg-white/[0.03] text-zinc-400 hover:bg-white/[0.07] hover:text-zinc-200"
                  }`}
                >
                  {active ? "✓ " : "+ "}
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>
      );
    }

    if (field.type === "string_list") {
      const list = Array.isArray(val) ? val.map(String) : [];
      const draft = draftTag[field.key] ?? "";
      const addItem = () => {
        const trimmed = draft.trim();
        if (!trimmed) return;
        if (!list.includes(trimmed)) {
          updateField(field.key, [...list, trimmed]);
        }
        setDraftTag((prev) => ({ ...prev, [field.key]: "" }));
      };
      return (
        <div key={field.key} className="space-y-2 py-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-zinc-200">{field.label}</span>
            <span className="font-mono text-[10px] text-zinc-500">
              {field.key} · {list.length} 项
            </span>
          </div>
          {field.description && (
            <p className="text-[11px] text-zinc-400">{field.description}</p>
          )}
          <div className="flex flex-wrap gap-1.5">
            {list.length === 0 ? (
              <span className="text-[11px] text-zinc-500">暂无条目</span>
            ) : (
              list.map((item) => (
                <span
                  key={item}
                  className="inline-flex items-center gap-1 rounded-lg border border-white/[0.1] bg-white/[0.05] px-2.5 py-1 text-xs text-zinc-200"
                >
                  {item}
                  <button
                    type="button"
                    onClick={() =>
                      updateField(
                        field.key,
                        list.filter((x) => x !== item),
                      )
                    }
                    className="text-zinc-400 hover:text-rose-300"
                    title="移除"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </span>
              ))
            )}
          </div>
          <div className="flex gap-2">
            <input
              value={draft}
              onChange={(e) =>
                setDraftTag((prev) => ({ ...prev, [field.key]: e.target.value }))
              }
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  addItem();
                }
              }}
              placeholder={field.placeholder ?? "输入关键词或完整名称后回车添加…"}
              className="flex-1 rounded-xl border border-white/[0.09] bg-black/35 px-3 py-1.5 text-xs text-zinc-100 outline-none focus:border-rose-500/50"
            />
            <button
              type="button"
              onClick={addItem}
              className="inline-flex items-center gap-1 rounded-xl border border-white/[0.1] bg-white/[0.05] px-3 py-1.5 text-xs font-medium text-zinc-200 hover:bg-white/[0.1]"
            >
              <Plus className="h-3.5 w-3.5" /> 添加
            </button>
          </div>
        </div>
      );
    }

    if (field.type === "integer" || field.type === "number") {
      const numVal = typeof val === "number" ? val : Number(val ?? 0);
      return (
        <div key={field.key} className="space-y-1.5 py-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-zinc-200">{field.label}</span>
            <span className="font-mono text-[10px] text-zinc-500">{field.key}</span>
          </div>
          {field.description && (
            <p className="text-[11px] text-zinc-400">{field.description}</p>
          )}
          <input
            type="number"
            min={field.min ?? undefined}
            max={field.max ?? undefined}
            step={field.step ?? (field.type === "integer" ? 1 : 0.01)}
            value={Number.isFinite(numVal) ? numVal : 0}
            onChange={(e) => {
              const parsed =
                field.type === "integer"
                  ? parseInt(e.target.value, 10)
                  : parseFloat(e.target.value);
              updateField(field.key, Number.isFinite(parsed) ? parsed : 0);
            }}
            className="w-full max-w-xs rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 font-mono text-xs text-zinc-100 outline-none focus:border-rose-500/50"
          />
        </div>
      );
    }

    return (
      <div key={field.key} className="space-y-1.5 py-2.5">
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-medium text-zinc-200">{field.label}</span>
          <span className="font-mono text-[10px] text-zinc-500">{field.key}</span>
        </div>
        {field.description && (
          <p className="text-[11px] text-zinc-400">{field.description}</p>
        )}
        <input
          value={String(val ?? "")}
          placeholder={field.placeholder ?? undefined}
          onChange={(e) => updateField(field.key, e.target.value)}
          className="w-full rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 text-xs text-zinc-100 outline-none focus:border-rose-500/50"
        />
      </div>
    );
  };

  return (
    <div className="grid h-full grid-cols-1 gap-4 lg:grid-cols-12">
      {/* Left Manifest Selector */}
      <Card className="flex flex-col overflow-hidden lg:col-span-3">
        <CardHeader
          title="可配置脚本 (config/)"
          subtitle="由 Lua configSchema 自动生成"
          icon={<SlidersHorizontal className="h-4 w-4 text-rose-400" />}
          action={
            <button
              onClick={onReloadManifests}
              className="rounded-lg border border-white/[0.08] bg-white/[0.03] p-1.5 text-zinc-300 hover:bg-white/[0.08]"
              title="重新扫描脚本 Schema"
            >
              <RefreshCw className="h-3.5 w-3.5" />
            </button>
          }
        />
        <div className="flex-1 space-y-4 overflow-auto p-3">
          {configurable.length === 0 ? (
            <div className="py-8 text-center text-xs text-zinc-500">
              尚未发现声明了 configSchema 的脚本
            </div>
          ) : (
            Object.entries(groupedManifests).map(([cat, list]) => (
              <div key={cat}>
                <div className="mb-1.5 px-2 text-[10px] font-semibold uppercase tracking-wider text-zinc-500">
                  {CATEGORY_LABELS[cat] || cat}
                </div>
                <div className="space-y-1">
                  {list.map((m) => {
                    const active = m.relPath === selectedRel;
                    return (
                      <button
                        key={m.relPath}
                        onClick={() => setSelectedRel(m.relPath)}
                        className={`flex w-full flex-col rounded-xl px-3 py-2 text-left transition ${
                          active
                            ? "bg-rose-500/20 text-rose-100 ring-1 ring-rose-500/35"
                            : "text-zinc-300 hover:bg-white/[0.05]"
                        }`}
                      >
                        <div className="flex items-center justify-between gap-1.5">
                          <span className="truncate text-xs font-semibold">{m.name}</span>
                        </div>
                        <span className="mt-0.5 truncate font-mono text-[10px] text-zinc-500">
                          config/{m.configNamespace}.json
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>
            ))
          )}
        </div>
      </Card>

      {/* Right Auto-Generated Form / Raw JSON */}
      <div className="flex min-h-0 flex-col gap-3 lg:col-span-9">
        {!activeManifest ? (
          <Card className="flex flex-1 items-center justify-center p-10 text-xs text-zinc-500">
            请从左侧选择一个脚本进行配置
          </Card>
        ) : (
          <>
            <Card className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <h2 className="truncate text-sm font-semibold text-white">
                    {activeManifest.name}
                  </h2>
                  <Badge tone="neutral">{activeManifest.configNamespace}</Badge>
                  {dirty && <Badge tone="amber">未保存 · Ctrl+S</Badge>}
                </div>
                {activeManifest.description && (
                  <p className="mt-0.5 truncate text-[11px] text-zinc-400">
                    {activeManifest.description}
                  </p>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-2">
                {page && (
                  <button
                    onClick={() => onOpenTask(page)}
                    className="inline-flex items-center gap-1.5 rounded-lg border border-violet-500/35 bg-violet-500/15 px-2.5 py-1.5 text-xs font-medium text-violet-200 hover:bg-violet-500/25"
                  >
                    <ExternalLink className="h-3.5 w-3.5" /> 打开独立面板
                  </button>
                )}
                {onOpenLua && (
                  <button
                    onClick={() => onOpenLua(activeManifest.relPath)}
                    className="inline-flex items-center gap-1 rounded-lg border border-white/[0.08] bg-white/[0.03] px-2.5 py-1.5 text-xs text-zinc-300 hover:bg-white/[0.08]"
                  >
                    <Code2 className="h-3.5 w-3.5" /> 脚本源码
                  </button>
                )}
                <div className="flex rounded-lg border border-white/[0.08] bg-black/35 p-0.5 text-[11px]">
                  <button
                    onClick={() => setMode("form")}
                    className={`rounded-md px-2.5 py-1 font-medium ${
                      mode === "form"
                        ? "bg-white/[0.12] text-white"
                        : "text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    表单
                  </button>
                  <button
                    onClick={() => {
                      setRawJson(JSON.stringify(values, null, 2));
                      setJsonError(null);
                      setMode("json");
                    }}
                    className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 font-medium ${
                      mode === "json"
                        ? "bg-white/[0.12] text-white"
                        : "text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    <Braces className="h-3 w-3" /> JSON
                  </button>
                </div>
                <button
                  disabled={saving}
                  onClick={handleReset}
                  className="inline-flex items-center gap-1 rounded-lg border border-white/[0.08] bg-white/[0.03] px-2.5 py-1.5 text-xs text-zinc-300 hover:bg-white/[0.08] disabled:opacity-40"
                >
                  <RotateCcw className="h-3.5 w-3.5" /> 重置
                </button>
                <button
                  disabled={saving || !dirty}
                  onClick={handleSave}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-gradient-to-r from-rose-600 to-pink-600 px-3.5 py-1.5 text-xs font-semibold text-white shadow hover:from-rose-500 hover:to-pink-500 disabled:opacity-40"
                >
                  <Save className="h-3.5 w-3.5" /> {saving ? "保存中…" : "保存配置"}
                </button>
              </div>
            </Card>

            <div className="min-h-0 flex-1 space-y-4 overflow-auto pr-1">
              {loading ? (
                <div className="py-12 text-center text-xs text-zinc-500">正在加载配置…</div>
              ) : mode === "json" ? (
                <Card className="p-4">
                  <div className="mb-2 flex items-center justify-between text-[11px] text-zinc-400">
                    <span className="font-mono">
                      config/{activeManifest.configNamespace}.json
                    </span>
                    {jsonError && <span className="text-rose-400">{jsonError}</span>}
                  </div>
                  <textarea
                    value={rawJson}
                    onChange={(e) => {
                      setRawJson(e.target.value);
                      setJsonError(null);
                    }}
                    spellCheck={false}
                    rows={18}
                    className="w-full rounded-xl border border-white/[0.09] bg-black/45 p-3 font-mono text-xs leading-relaxed text-zinc-100 outline-none focus:border-rose-500/50"
                  />
                </Card>
              ) : (
                sections.map(([sectionTitle, fields]) => (
                  <Card key={sectionTitle}>
                    <CardHeader title={sectionTitle} />
                    <div className="divide-y divide-white/[0.06] px-5 py-2">
                      {fields.map((f) => renderField(f))}
                    </div>
                  </Card>
                ))
              )}
            </div>
          </>
        )}
      </div>
    </div>
  );
}
