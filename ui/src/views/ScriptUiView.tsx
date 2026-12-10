import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  Code2,
  Info,
  Loader2,
  RefreshCw,
  SlidersHorizontal,
  Terminal,
} from "lucide-react";
import { api, ScriptManifest, SduiNode, UiActionOutput } from "../api";
import { Badge, Card, CardHeader, MetricTile } from "../components/ui";

interface ScriptUiViewProps {
  manifest: ScriptManifest;
  connected: boolean;
  busy: boolean;
  onRefreshStatus: () => Promise<void>;
  onOpenConfig: (relPath: string) => void;
  onOpenLua: (relPath: string) => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

type BadgeTone = "neutral" | "emerald" | "rose" | "amber" | "sky" | "indigo";

function asTone(t?: string): BadgeTone {
  if (t === "violet" || t === "indigo") return "indigo";
  if (t === "emerald" || t === "rose" || t === "amber" || t === "sky") {
    return t;
  }
  return "neutral";
}

function buttonClasses(tone?: string) {
  switch (tone) {
    case "rose":
    case "primary":
      return "bg-gradient-to-r from-rose-600 to-pink-600 text-white shadow hover:from-rose-500 hover:to-pink-500";
    case "emerald":
      return "border border-emerald-500/35 bg-emerald-500/15 text-emerald-200 hover:bg-emerald-500/25";
    case "amber":
      return "border border-amber-500/35 bg-amber-500/15 text-amber-200 hover:bg-amber-500/25";
    case "sky":
      return "border border-sky-500/35 bg-sky-500/15 text-sky-200 hover:bg-sky-500/25";
    case "violet":
      return "border border-violet-500/35 bg-violet-500/15 text-violet-200 hover:bg-violet-500/25";
    default:
      return "border border-white/[0.1] bg-white/[0.045] text-zinc-200 hover:bg-white/[0.09]";
  }
}

export function ScriptUiView({
  manifest,
  connected,
  busy,
  onRefreshStatus,
  onOpenConfig,
  onOpenLua,
  notify,
}: ScriptUiViewProps) {
  const [tree, setTree] = useState<SduiNode | null>(null);
  const [loading, setLoading] = useState(false);
  const [runningAction, setRunningAction] = useState<string | null>(null);
  const [lastOutput, setLastOutput] = useState<UiActionOutput | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [inputDrafts, setInputDrafts] = useState<Record<string, string>>({});

  const loadTree = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const next = await api.renderScriptUi(manifest.relPath);
      setTree(next);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [manifest.relPath]);

  useEffect(() => {
    setLastOutput(null);
    setInputDrafts({});
    loadTree();
  }, [loadTree]);

  const dispatchAction = async (
    action: string,
    payload?: Record<string, unknown>,
    opts?: { exclusive?: boolean; needsGame?: boolean },
  ) => {
    if (opts?.needsGame && !connected) {
      notify("该操作需要连接游戏桥后执行", "error");
      return;
    }
    setRunningAction(action);
    setError(null);
    try {
      const out = await api.invokeScriptUiAction(
        manifest.relPath,
        action,
        payload ?? {},
        Boolean(opts?.exclusive),
      );
      setLastOutput(out);
      if (out.uiTree) {
        setTree(out.uiTree);
      } else {
        await loadTree();
      }
      if (out.message) {
        const lvl =
          out.tone === "error" || out.tone === "rose"
            ? "error"
            : out.tone === "success" || out.tone === "emerald"
              ? "success"
              : "info";
        notify(out.message, lvl);
      }
      if (opts?.exclusive) {
        await onRefreshStatus();
      }
    } catch (e) {
      notify(`执行失败 [${action}]: ${e}`, "error");
    } finally {
      setRunningAction(null);
    }
  };

  const renderNode = (node: SduiNode, idx: number, pathKey: string): React.ReactNode => {
    const key = `${pathKey}-${idx}-${node.type}`;

    switch (node.type) {
      case "column":
      case "stack":
        return (
          <div key={key} className="space-y-4">
            {(node.children || []).map((c, i) => renderNode(c, i, key))}
          </div>
        );

      case "row":
        return (
          <div key={key} className="flex flex-wrap items-center gap-2">
            {(node.children || []).map((c, i) => renderNode(c, i, key))}
          </div>
        );

      case "grid": {
        const cols = node.columns ?? 3;
        const gridCls =
          cols === 4
            ? "grid-cols-2 lg:grid-cols-4"
            : cols === 2
              ? "grid-cols-1 md:grid-cols-2"
              : "grid-cols-1 sm:grid-cols-2 lg:grid-cols-3";
        return (
          <div key={key} className={`grid gap-3 ${gridCls}`}>
            {(node.children || []).map((c, i) => renderNode(c, i, key))}
          </div>
        );
      }

      case "card":
        return (
          <Card key={key}>
            {(node.title || node.subtitle || node.badge) && (
              <CardHeader
                title={node.title ?? ""}
                subtitle={node.subtitle}
                action={
                  node.badge ? (
                    <Badge tone={asTone(node.tone)}>{node.badge}</Badge>
                  ) : undefined
                }
              />
            )}
            <div className="space-y-3 p-4">
              {(node.children || []).map((c, i) => renderNode(c, i, key))}
            </div>
          </Card>
        );

      case "stat": {
        const accentCls =
          node.tone === "emerald"
            ? "text-emerald-300"
            : node.tone === "rose"
              ? "text-rose-300"
              : node.tone === "amber"
                ? "text-amber-300"
                : node.tone === "sky"
                  ? "text-sky-300"
                  : node.tone === "violet"
                    ? "text-violet-300"
                    : "text-white";
        return (
          <MetricTile
            key={key}
            label={node.label ?? ""}
            value={String(node.value ?? "")}
            sub={node.sub}
            accent={accentCls}
          />
        );
      }

      case "text":
        return (
          <p key={key} className="text-xs leading-relaxed text-zinc-300">
            {node.text ?? ""}
          </p>
        );

      case "badge":
        return (
          <Badge key={key} tone={asTone(node.tone)}>
            {node.text ?? node.label ?? ""}
          </Badge>
        );

      case "notice": {
        const isWarn = node.tone === "amber" || node.tone === "rose";
        return (
          <div
            key={key}
            className={`flex items-start gap-2.5 rounded-xl border px-3.5 py-2.5 text-xs ${
              isWarn
                ? "border-amber-500/30 bg-amber-500/10 text-amber-100"
                : "border-sky-500/25 bg-sky-500/10 text-sky-100"
            }`}
          >
            {isWarn ? (
              <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
            ) : (
              <Info className="mt-0.5 h-4 w-4 shrink-0 text-sky-400" />
            )}
            <div className="space-y-0.5">
              {node.title && <div className="font-semibold">{node.title}</div>}
              <div className="opacity-90">{node.text ?? ""}</div>
            </div>
          </div>
        );
      }

      case "divider":
        return <div key={key} className="border-t border-white/[0.06]" />;

      case "button": {
        const isThisRunning = runningAction === node.action;
        const disabled =
          Boolean(node.disabled) ||
          Boolean(runningAction) ||
          (Boolean(node.exclusive) && busy) ||
          (Boolean(node.needsGame) && !connected);
        return (
          <button
            key={key}
            type="button"
            disabled={disabled}
            title={
              node.needsGame && !connected
                ? "需要连接游戏桥后才能执行"
                : undefined
            }
            onClick={() =>
              node.action &&
              dispatchAction(node.action, node.payload, {
                exclusive: node.exclusive,
                needsGame: node.needsGame,
              })
            }
            className={`inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-medium transition disabled:cursor-not-allowed disabled:opacity-40 ${buttonClasses(
              node.tone,
            )}`}
          >
            {isThisRunning && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
            {node.label ?? node.action ?? "执行"}
          </button>
        );
      }

      case "toggle": {
        const checked = Boolean(node.checked);
        const disabled = Boolean(node.disabled) || Boolean(runningAction);
        return (
          <div
            key={key}
            className="flex items-center justify-between gap-4 rounded-xl border border-white/[0.06] bg-white/[0.02] px-3.5 py-2.5"
          >
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="truncate text-xs font-medium text-zinc-100">
                  {node.label ?? ""}
                </span>
                {(node.badges || []).map((b, bi) => (
                  <Badge key={bi} tone={asTone(b.tone)}>
                    {b.text}
                  </Badge>
                ))}
              </div>
              {node.subtitle && (
                <div className="mt-0.5 truncate text-[11px] text-zinc-400">
                  {node.subtitle}
                </div>
              )}
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={checked}
              disabled={disabled}
              onClick={() =>
                node.action &&
                dispatchAction(
                  node.action,
                  { ...(node.payload || {}), checked: !checked },
                  { exclusive: node.exclusive, needsGame: node.needsGame },
                )
              }
              className={`relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition ${
                checked
                  ? "border-rose-400/50 bg-rose-500/80"
                  : "border-white/10 bg-white/[0.08]"
              } disabled:opacity-40`}
            >
              <span
                className={`inline-block h-3.5 w-3.5 rounded-full bg-white shadow transition-transform ${
                  checked ? "translate-x-4" : "translate-x-0.5"
                }`}
              />
            </button>
          </div>
        );
      }

      case "select": {
        const cur = String(node.value ?? "");
        return (
          <div key={key} className="space-y-1.5">
            {node.label && (
              <div className="text-xs font-medium text-zinc-300">{node.label}</div>
            )}
            <div className="flex flex-wrap gap-1.5">
              {(node.options || []).map((opt) => {
                const active = cur === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    disabled={Boolean(runningAction)}
                    onClick={() =>
                      node.action &&
                      dispatchAction(node.action, {
                        ...(node.payload || {}),
                        value: opt.value,
                      })
                    }
                    className={`rounded-lg border px-3 py-1.5 text-xs font-medium transition ${
                      active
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

      case "input": {
        const draftKey = `${key}:${node.action || ""}`;
        const val = inputDrafts[draftKey] ?? String(node.value ?? "");
        const submit = () => {
          if (!node.action) return;
          dispatchAction(node.action, { ...(node.payload || {}), value: val });
          setInputDrafts((prev) => ({ ...prev, [draftKey]: "" }));
        };
        return (
          <div key={key} className="flex gap-2">
            <input
              value={val}
              onChange={(e) =>
                setInputDrafts((prev) => ({ ...prev, [draftKey]: e.target.value }))
              }
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  submit();
                }
              }}
              placeholder={node.placeholder ?? "输入内容…"}
              className="flex-1 rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 text-xs text-zinc-100 outline-none focus:border-rose-500/50"
            />
            <button
              type="button"
              disabled={Boolean(runningAction)}
              onClick={submit}
              className="rounded-xl border border-white/[0.1] bg-white/[0.05] px-3.5 py-2 text-xs font-medium text-zinc-200 hover:bg-white/[0.1] disabled:opacity-40"
            >
              {node.actionLabel ?? node.label ?? "添加"}
            </button>
          </div>
        );
      }

      case "list": {
        const items = node.items || node.children || [];
        if (items.length === 0) {
          return (
            <div
              key={key}
              className="rounded-xl border border-dashed border-white/[0.08] py-6 text-center text-xs text-zinc-500"
            >
              {node.text ?? "暂无数据"}
            </div>
          );
        }
        return (
          <div key={key} className="space-y-1.5">
            {items.map((item, i) => renderNode(item, i, key))}
          </div>
        );
      }

      default:
        return (
          <pre
            key={key}
            className="overflow-auto rounded-lg bg-black/40 p-2 font-mono text-[10px] text-zinc-400"
          >
            {JSON.stringify(node, null, 2)}
          </pre>
        );
    }
  };

  return (
    <div className="mx-auto max-w-5xl space-y-4">
      {/* Extension Header */}
      <Card className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <h2 className="truncate text-sm font-semibold text-white">
              {manifest.ui?.title ?? manifest.name}
            </h2>
            <Badge tone="indigo">Lua SDUI</Badge>
            <Badge tone="neutral">{manifest.relPath}</Badge>
          </div>
          {(manifest.ui?.subtitle || manifest.description) && (
            <p className="mt-0.5 text-[11px] text-zinc-400">
              {manifest.ui?.subtitle || manifest.description}
            </p>
          )}
        </div>

        <div className="flex items-center gap-2">
          {manifest.configSchema.length > 0 && (
            <button
              onClick={() => onOpenConfig(manifest.relPath)}
              className="inline-flex items-center gap-1 rounded-lg border border-white/[0.08] bg-white/[0.03] px-2.5 py-1.5 text-xs text-zinc-300 hover:bg-white/[0.08]"
            >
              <SlidersHorizontal className="h-3.5 w-3.5" /> 表单配置
            </button>
          )}
          <button
            onClick={() => onOpenLua(manifest.relPath)}
            className="inline-flex items-center gap-1 rounded-lg border border-white/[0.08] bg-white/[0.03] px-2.5 py-1.5 text-xs text-zinc-300 hover:bg-white/[0.08]"
          >
            <Code2 className="h-3.5 w-3.5" /> 编辑源码
          </button>
          <button
            disabled={loading}
            onClick={loadTree}
            className="inline-flex items-center gap-1 rounded-lg border border-white/[0.08] bg-white/[0.03] px-2.5 py-1.5 text-xs text-zinc-300 hover:bg-white/[0.08]"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} /> 刷新
          </button>
        </div>
      </Card>

      {error && (
        <div className="rounded-xl border border-rose-500/35 bg-rose-500/12 p-3 text-xs text-rose-200">
          渲染失败：{error}
        </div>
      )}

      {tree && renderNode(tree, 0, "root")}

      {lastOutput && lastOutput.logs.length > 0 && (
        <Card>
          <CardHeader
            title={`最近操作日志 (${lastOutput.action})`}
            icon={<Terminal className="h-4 w-4 text-zinc-400" />}
            action={<Badge tone="neutral">{lastOutput.logs.length} 条</Badge>}
          />
          <div className="max-h-48 overflow-auto p-3 font-mono text-[11px] leading-relaxed text-zinc-300">
            {lastOutput.logs.map((line, i) => (
              <div key={i}>{line}</div>
            ))}
          </div>
        </Card>
      )}
    </div>
  );
}
