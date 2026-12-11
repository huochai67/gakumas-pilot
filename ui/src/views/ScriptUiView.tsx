import { useCallback, useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Code2,
  Flame,
  Info,
  Loader2,
  RefreshCw,
  SlidersHorizontal,
  Terminal,
} from "lucide-react";
import { api, ScriptManifest, SduiNode, UiActionOutput } from "../api";
import { Badge, Card, CardHeader, MetricTile, StatProgressBar } from "../components/ui";

interface ScriptUiViewProps {
  manifest: ScriptManifest;
  connected: boolean;
  busy: boolean;
  onRefreshStatus: () => Promise<void>;
  onOpenConfig: (relPath: string) => void;
  onOpenLua?: (relPath: string) => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

type BadgeTone = "neutral" | "emerald" | "rose" | "amber" | "sky" | "indigo";

function asArray<T>(v: unknown): T[] {
  return Array.isArray(v) ? (v as T[]) : [];
}

function asTone(t?: string): BadgeTone {
  if (t === "violet" || t === "indigo") return "indigo";
  if (t === "emerald" || t === "rose" || t === "amber" || t === "sky") {
    return t;
  }
  return "neutral";
}

function progressColor(tone?: string) {
  switch (tone) {
    case "rose":
      return "bg-gradient-to-r from-rose-500 to-pink-400";
    case "sky":
      return "bg-gradient-to-r from-sky-500 to-cyan-400";
    case "amber":
      return "bg-gradient-to-r from-amber-500 to-yellow-400";
    case "emerald":
      return "bg-gradient-to-r from-emerald-500 to-teal-400";
    default:
      return "bg-gradient-to-r from-rose-500 via-pink-500 to-indigo-500";
  }
}

function pillClasses(tone?: string, highlight?: boolean, muted?: boolean) {
  let base = "border-white/[0.08] bg-white/[0.04] text-zinc-200";
  let ring = "";
  if (tone === "rose") {
    base = "border-rose-500/35 bg-rose-500/20 text-rose-200";
    ring = "ring-2 ring-rose-400";
  } else if (tone === "sky") {
    base = "border-sky-500/35 bg-sky-500/20 text-sky-200";
    ring = "ring-2 ring-sky-400";
  } else if (tone === "amber") {
    base = "border-amber-500/35 bg-amber-500/20 text-amber-200";
    ring = "ring-2 ring-amber-400";
  } else if (tone === "emerald") {
    base = "border-emerald-500/35 bg-emerald-500/20 text-emerald-200";
    ring = "ring-2 ring-emerald-400";
  } else if (tone === "indigo" || tone === "violet") {
    base = "border-indigo-400/35 bg-indigo-500/20 text-indigo-200";
    ring = "ring-2 ring-indigo-400";
  }
  return `${base} ${highlight ? ring : ""} ${muted ? "opacity-35" : ""}`;
}

function tileClasses(tone?: string, highlight?: boolean, muted?: boolean) {
  if (highlight || tone === "indigo" || tone === "violet") {
    return "border-indigo-400/70 bg-indigo-500/15 shadow-lg shadow-indigo-950/50";
  }
  if (tone === "emerald") {
    return "border-emerald-500/30 bg-emerald-500/[0.07]";
  }
  if (tone === "sky") {
    return "border-sky-500/30 bg-sky-500/10";
  }
  if (tone === "rose") {
    return "border-rose-500/35 bg-rose-500/10";
  }
  return `border-white/[0.06] bg-black/30 ${muted ? "opacity-55" : ""}`;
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
    case "indigo":
    case "violet":
      return "border border-indigo-400/35 bg-indigo-500/15 text-indigo-200 hover:bg-indigo-500/25";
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
  const [sliderDrafts, setSliderDrafts] = useState<Record<string, number>>({});
  const activePollGenRef = useRef<number | null>(null);
  const fgCountRef = useRef(0);
  const runningActionRef = useRef<string | null>(null);
  const requestGenRef = useRef(0);

  const loadTree = useCallback(
    async (silent = false, force = false) => {
      const isBackgroundPoll = silent && !force;
      if (isBackgroundPoll && activePollGenRef.current !== null) return;
      const gen = ++requestGenRef.current;
      if (isBackgroundPoll) activePollGenRef.current = gen;
      if (!silent) {
        fgCountRef.current += 1;
        setLoading(true);
        setError(null);
      }
      try {
        const next = await api.renderScriptUi(manifest.relPath);
        if (gen !== requestGenRef.current) return;
        setTree(next);
        setError(null);
      } catch (e) {
        if (gen !== requestGenRef.current) return;
        if (!silent) setError(String(e));
      } finally {
        if (isBackgroundPoll && activePollGenRef.current === gen) {
          activePollGenRef.current = null;
        }
        if (!silent) {
          fgCountRef.current = Math.max(0, fgCountRef.current - 1);
          if (fgCountRef.current === 0) setLoading(false);
        }
      }
    },
    [manifest.relPath],
  );

  useEffect(() => {
    activePollGenRef.current = null;
    setLastOutput(null);
    setInputDrafts({});
    setSliderDrafts({});
    loadTree(false);
  }, [loadTree]);

  // Optional live polling declared by Lua `ui.pollMs` (pauses while an action is executing,
  // and guards against overlapping background polls via `activePollGenRef`).
  useEffect(() => {
    const ms = manifest.ui?.pollMs;
    if (!ms || ms < 500 || !connected) return;
    const t = setInterval(() => {
      if (runningActionRef.current) return;
      loadTree(true);
    }, ms);
    return () => clearInterval(t);
  }, [manifest.ui?.pollMs, connected, loadTree]);

  const dispatchAction = async (
    action: string,
    payload?: Record<string, unknown>,
    opts?: { exclusive?: boolean; needsGame?: boolean },
  ) => {
    if (opts?.needsGame && !connected) {
      notify("该操作需要连接游戏桥后执行", "error");
      return;
    }
    runningActionRef.current = action;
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
      if (out.openLua) {
        if (onOpenLua) {
          onOpenLua(out.openLua);
        } else {
          notify("请先在「设置 & 护栏」启用开发者选项", "info");
        }
        return;
      }
      if (out.uiTree) {
        ++requestGenRef.current;
        setTree(out.uiTree);
      } else {
        await loadTree(true, true);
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
      runningActionRef.current = null;
      setRunningAction(null);
    }
  };

  const renderNode = (node: SduiNode, idx: number, pathKey: string): React.ReactNode => {
    if (!node || typeof node !== "object") return null;
    const key = `${pathKey}-${idx}-${node.type ?? "unknown"}`;

    try {
    switch (node.type) {
      case "column":
      case "stack":
        return (
          <div key={key} className="space-y-4">
            {asArray<SduiNode>(node.children).map((c, i) => renderNode(c, i, key))}
          </div>
        );

      case "row":
        return (
          <div key={key} className="flex flex-wrap items-center gap-2">
            {asArray<SduiNode>(node.children).map((c, i) => renderNode(c, i, key))}
          </div>
        );

      case "split": {
        const leftSpan = node.leftSpan ?? 5;
        const rightSpan = node.rightSpan ?? 7;
        const leftCls =
          leftSpan === 4
            ? "xl:col-span-4"
            : leftSpan === 6
              ? "xl:col-span-6"
              : "xl:col-span-5";
        const rightCls =
          rightSpan === 8
            ? "xl:col-span-8"
            : rightSpan === 6
              ? "xl:col-span-6"
              : "xl:col-span-7";
        return (
          <div key={key} className="grid grid-cols-1 gap-5 xl:grid-cols-12">
            <div className={leftCls}>{node.left ? renderNode(node.left, 0, `${key}-L`) : null}</div>
            <div className={rightCls}>
              {node.right ? renderNode(node.right, 1, `${key}-R`) : null}
            </div>
          </div>
        );
      }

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
            {asArray<SduiNode>(node.children).map((c, i) => renderNode(c, i, key))}
          </div>
        );
      }

      case "card": {
        const cardBadges = asArray<{ text: string; tone?: string }>(node.badges);
        return (
          <Card key={key}>
            {(node.title || node.subtitle || node.badge || cardBadges.length > 0) && (
              <CardHeader
                title={node.title ?? ""}
                subtitle={node.subtitle}
                action={
                  <div className="flex items-center gap-1.5">
                    {cardBadges.map((b, bi) => (
                      <Badge key={bi} tone={asTone(b.tone)}>
                        {b.text}
                      </Badge>
                    ))}
                    {node.badge && <Badge tone={asTone(node.tone)}>{node.badge}</Badge>}
                  </div>
                }
              />
            )}
            <div className="space-y-3.5 p-4">
              {asArray<SduiNode>(node.children).map((c, i) => renderNode(c, i, key))}
            </div>
          </Card>
        );
      }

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
                  : node.tone === "indigo" || node.tone === "violet"
                    ? "text-indigo-300"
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

      case "progress": {
        const val = Number(node.value ?? 0);
        const max = Number(node.max ?? 100);
        return (
          <StatProgressBar
            key={key}
            label={node.label ?? ""}
            value={Number.isFinite(val) ? val : 0}
            max={Number.isFinite(max) && max > 0 ? max : 100}
            colorClass={progressColor(node.tone)}
            badge={node.badge}
          />
        );
      }

      case "slider": {
        const min = node.min ?? 0;
        const max = node.max ?? 100;
        const step = node.step ?? 1;
        const cur = sliderDrafts[key] ?? Number(node.value ?? min);
        return (
          <label
            key={key}
            className="inline-flex items-center gap-2.5 rounded-xl border border-white/[0.08] bg-black/35 px-3 py-1.5 text-xs text-zinc-300"
          >
            {node.label && <span className="text-zinc-400">{node.label}</span>}
            <input
              type="range"
              min={min}
              max={max}
              step={step}
              value={cur}
              onChange={(e) => {
                const v = Number(e.target.value);
                setSliderDrafts((prev) => ({ ...prev, [key]: v }));
              }}
              onMouseUp={(e) => {
                const v = Number((e.target as HTMLInputElement).value);
                if (node.action) {
                  dispatchAction(node.action, { ...(node.payload || {}), value: v });
                }
              }}
              onTouchEnd={(e) => {
                const v = Number((e.target as HTMLInputElement).value);
                if (node.action) {
                  dispatchAction(node.action, { ...(node.payload || {}), value: v });
                }
              }}
              className="w-24 accent-rose-500"
            />
            <span className="min-w-[3.5rem] text-right font-mono text-zinc-100 tabular-nums">
              {cur}
              {node.unit ?? ""}
            </span>
          </label>
        );
      }

      case "pills": {
        const pills = asArray<{
          text: string;
          sub?: string;
          tone?: string;
          highlight?: boolean;
          muted?: boolean;
          action?: string;
          payload?: Record<string, unknown>;
          openLua?: string;
        }>(node.pills);
        return (
          <div key={key} className="space-y-1.5">
            {node.label && (
              <div className="flex items-center justify-between text-[11px] font-medium text-zinc-400">
                <span>{node.label}</span>
                {node.rightText && (
                  <span className="font-mono text-zinc-500">{node.rightText}</span>
                )}
              </div>
            )}
            <div className="flex flex-wrap gap-1.5">
              {pills.length === 0 ? (
                <span className="text-[11px] text-zinc-500">{node.emptyText ?? "暂无条目"}</span>
              ) : (
                pills.map((p, pi) => {
                  const cls = `inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 font-mono text-[11px] transition ${pillClasses(
                    p.tone,
                    p.highlight,
                    p.muted,
                  )}`;
                  if (p.openLua) {
                    if (!onOpenLua) {
                      return (
                        <span key={pi} className={cls}>
                          {p.sub && <span className="text-[10px] opacity-75">{p.sub}</span>}
                          <span className="font-semibold">{p.text}</span>
                        </span>
                      );
                    }
                    return (
                      <button
                        key={pi}
                        type="button"
                        onClick={() => onOpenLua(p.openLua!)}
                        className={`${cls} hover:border-rose-500/45 hover:bg-rose-500/15 hover:text-rose-200`}
                      >
                        {p.sub && <span className="text-[10px] opacity-75">{p.sub}</span>}
                        <span className="font-semibold">{p.text}</span>
                      </button>
                    );
                  }
                  if (p.action) {
                    return (
                      <button
                        key={pi}
                        type="button"
                        disabled={Boolean(runningAction)}
                        onClick={() => dispatchAction(p.action!, p.payload)}
                        className={`${cls} hover:brightness-110 disabled:opacity-40`}
                      >
                        {p.sub && <span className="text-[10px] opacity-75">{p.sub}</span>}
                        <span className="font-semibold">{p.text}</span>
                      </button>
                    );
                  }
                  return (
                    <span key={pi} className={cls}>
                      {p.sub && <span className="text-[10px] opacity-75">{p.sub}</span>}
                      <span className="font-semibold">{p.text}</span>
                    </span>
                  );
                })
              )}
            </div>
          </div>
        );
      }

      case "tile_grid": {
        const tiles = asArray<{
          title: string;
          subtitle?: string;
          tag?: string;
          tone?: string;
          badges?: { text: string; tone?: string }[];
          muted?: boolean;
          strikethrough?: boolean;
          highlight?: boolean;
          action?: string;
          payload?: Record<string, unknown>;
        }>(node.tiles);
        const cols = node.columns ?? 3;
        const gridCls =
          cols === 2
            ? "grid-cols-1 sm:grid-cols-2"
            : cols === 4
              ? "grid-cols-2 sm:grid-cols-4"
              : "grid-cols-2 sm:grid-cols-3";
        return (
          <div key={key} className="space-y-2">
            {(node.label || node.rightText) && (
              <div className="flex items-center justify-between text-[11px] font-medium text-zinc-400">
                <span>{node.label ?? ""}</span>
                {node.rightText && (
                  <span className="font-mono text-zinc-500">{node.rightText}</span>
                )}
              </div>
            )}
            {tiles.length === 0 ? (
              <div className="rounded-xl border border-dashed border-white/[0.08] bg-black/20 py-6 text-center text-xs text-zinc-500">
                {node.emptyText ?? "暂无数据"}
              </div>
            ) : (
              <div className={`grid gap-2 ${gridCls}`}>
                {tiles.map((t, ti) => {
                  const content = (
                    <>
                      <div className="flex items-center justify-between gap-1">
                        <span className="font-mono text-[10px] text-zinc-400">
                          {t.tag ?? ""}
                        </span>
                        <div className="flex items-center gap-1">
                          {asArray<{ text: string; tone?: string }>(t.badges).map((b, bi) => (
                            <Badge key={bi} tone={asTone(b.tone)}>
                              {b.text}
                            </Badge>
                          ))}
                        </div>
                      </div>
                      <div
                        className={`mt-1 truncate text-xs font-semibold ${
                          t.strikethrough ? "text-zinc-500 line-through" : "text-zinc-100"
                        }`}
                      >
                        {t.title}
                      </div>
                      {t.subtitle && (
                        <div className="mt-0.5 truncate text-[10.5px] text-zinc-400">
                          {t.subtitle}
                        </div>
                      )}
                    </>
                  );
                  if (t.action) {
                    return (
                      <button
                        key={ti}
                        type="button"
                        disabled={Boolean(runningAction)}
                        onClick={() => dispatchAction(t.action!, t.payload)}
                        className={`rounded-xl border p-2.5 text-left transition hover:brightness-110 disabled:opacity-50 ${tileClasses(
                          t.tone,
                          t.highlight,
                          t.muted,
                        )}`}
                      >
                        {content}
                      </button>
                    );
                  }
                  return (
                    <div
                      key={ti}
                      className={`rounded-xl border p-2.5 transition ${tileClasses(
                        t.tone,
                        t.highlight,
                        t.muted,
                      )}`}
                    >
                      {content}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        );
      }

      case "banner":
        return (
          <div
            key={key}
            className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-white/[0.07] bg-[#0b0e15] px-4 py-3 text-xs"
          >
            <div className="flex items-center gap-2.5">
              <Flame className="h-4 w-4 shrink-0 text-rose-400" />
              <div>
                {node.label && <span className="text-zinc-400">{node.label}</span>}
                <span className="font-semibold text-zinc-100">{node.text ?? ""}</span>
              </div>
            </div>
            {node.rightText && (
              <div className="font-mono text-[11px] text-zinc-400">{node.rightText}</div>
            )}
          </div>
        );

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
            onClick={() => {
              if (node.openLua) {
                if (onOpenLua) {
                  onOpenLua(node.openLua);
                } else {
                  notify("请先在「设置 & 护栏」启用开发者选项", "info");
                }
                return;
              }
              if (node.action) {
                dispatchAction(node.action, node.payload, {
                  exclusive: node.exclusive,
                  needsGame: node.needsGame,
                });
              }
            }}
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
                {asArray<{ text: string; tone?: string }>(node.badges).map((b, bi) => (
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
              {asArray<{ value: string; label: string }>(node.options).map((opt) => {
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
        const items = Array.isArray(node.items)
          ? node.items
          : Array.isArray(node.children)
            ? node.children
            : [];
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
    } catch (err) {
      return (
        <div
          key={key}
          className="rounded-xl border border-rose-500/35 bg-rose-500/12 p-3 text-xs text-rose-200"
        >
          组件渲染异常 ({node.type}): {String(err)}
        </div>
      );
    }
  };

  return (
    <div className="space-y-4">
      {/* Extension Header */}
      <Card className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <h2 className="truncate text-sm font-semibold text-white">
              {manifest.ui?.title ?? manifest.name}
            </h2>
            <Badge tone="indigo">Lua SDUI</Badge>
            <Badge tone="neutral">{manifest.relPath}</Badge>
            {manifest.ui?.pollMs && connected && (
              <Badge tone="emerald" dot pulse>
                实时轮询
              </Badge>
            )}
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
          {onOpenLua && (
            <button
              onClick={() => onOpenLua(manifest.relPath)}
              className="inline-flex items-center gap-1 rounded-lg border border-white/[0.08] bg-white/[0.03] px-2.5 py-1.5 text-xs text-zinc-300 hover:bg-white/[0.08]"
            >
              <Code2 className="h-3.5 w-3.5" /> 编辑源码
            </button>
          )}
          <button
            disabled={loading}
            onClick={() => loadTree(false)}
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
