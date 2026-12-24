import React from "react";
import { AlertCircle, CheckCircle2, Info, X } from "lucide-react";

export type ToastLevel = "info" | "success" | "error";

export interface ToastItem {
  id: number;
  level: ToastLevel;
  message: string;
}

export function Card({
  children,
  className = "",
}: {
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <section
      className={`min-w-0 rounded-2xl border border-white/[0.08] bg-[#131822] ${className}`}
    >
      {children}
    </section>
  );
}

export function CardHeader({
  title,
  subtitle,
  icon,
  action,
}: {
  title: string;
  subtitle?: string;
  icon?: React.ReactNode;
  action?: React.ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-3 border-b border-white/[0.06] px-5 py-3.5">
      <div className="flex items-center gap-2.5 min-w-0">
        {icon && <span className="text-zinc-400 shrink-0">{icon}</span>}
        <div className="min-w-0">
          <h3 className="break-words text-sm font-semibold text-zinc-100">
            {title}
          </h3>
          {subtitle && (
            <p className="mt-1 break-words text-xs leading-relaxed text-zinc-400">{subtitle}</p>
          )}
        </div>
      </div>
      {action && <div className="flex items-center gap-2 shrink-0">{action}</div>}
    </div>
  );
}

export function Badge({
  children,
  tone = "neutral",
  dot = false,
  pulse = false,
}: {
  children: React.ReactNode;
  tone?: "neutral" | "emerald" | "rose" | "amber" | "sky" | "indigo";
  dot?: boolean;
  pulse?: boolean;
}) {
  const styles: Record<string, string> = {
    neutral: "bg-white/[0.06] text-zinc-300 border-white/[0.08]",
    emerald: "bg-emerald-500/12 text-emerald-300 border-emerald-500/25",
    rose: "bg-rose-500/12 text-rose-300 border-rose-500/25",
    amber: "bg-amber-500/12 text-amber-300 border-amber-500/25",
    sky: "bg-sky-500/12 text-sky-300 border-sky-500/25",
    indigo: "bg-indigo-500/15 text-indigo-300 border-indigo-500/25",
  };
  const dotColors: Record<string, string> = {
    neutral: "bg-zinc-400",
    emerald: "bg-emerald-400",
    rose: "bg-rose-400",
    amber: "bg-amber-400",
    sky: "bg-sky-400",
    indigo: "bg-indigo-400",
  };
  return (
    <span
      className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium ${styles[tone]}`}
    >
      {dot && (
        <span className="relative flex h-1.5 w-1.5">
          {pulse && (
            <span
              className={`absolute inline-flex h-full w-full animate-ping rounded-full opacity-75 ${dotColors[tone]}`}
            />
          )}
          <span className={`relative inline-flex h-1.5 w-1.5 rounded-full ${dotColors[tone]}`} />
        </span>
      )}
      {children}
    </span>
  );
}

export function MetricTile({
  label,
  value,
  sub,
  accent = "text-zinc-100",
}: {
  label: string;
  value: string | number;
  sub?: string;
  accent?: string;
}) {
  return (
    <div className="rounded-xl border border-white/[0.06] bg-black/25 px-3.5 py-2.5">
      <div className="text-[11px] font-medium text-zinc-400">{label}</div>
      <div className={`mt-0.5 truncate font-mono text-base font-semibold tabular-nums ${accent}`}>
        {value}
      </div>
      {sub && <div className="mt-0.5 truncate text-[11px] text-zinc-500">{sub}</div>}
    </div>
  );
}

export function StatProgressBar({
  label,
  value,
  max,
  colorClass,
  badge,
}: {
  label: string;
  value: number;
  max: number;
  colorClass: string;
  badge?: string;
}) {
  const pct = Math.max(0, Math.min(100, max > 0 ? (value / max) * 100 : 0));
  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between text-xs">
        <div className="flex items-center gap-2">
          <span className="font-semibold text-zinc-200">{label}</span>
          {badge && (
            <span className="rounded bg-white/[0.06] px-1.5 py-0.5 font-mono text-[10px] text-zinc-400">
              {badge}
            </span>
          )}
        </div>
        <span className="font-mono text-xs font-semibold tabular-nums text-zinc-100">
          {value}
          <span className="text-zinc-500"> / {max}</span>
        </span>
      </div>
      <div className="h-2 w-full overflow-hidden rounded-full bg-white/[0.06]">
        <div
          className={`h-full rounded-full transition-all duration-500 ${colorClass}`}
          style={{ width: `${pct}%` }}
        />
      </div>
    </div>
  );
}

export function SwitchRow({
  label,
  description,
  checked,
  onChange,
}: {
  label: string;
  description?: string;
  checked: boolean;
  onChange: (next: boolean) => void;
}) {
  const id = React.useId();
  return (
    <div className="flex items-center justify-between gap-4 py-2.5">
      <div className="min-w-0">
        <label htmlFor={id} className="block cursor-pointer text-[13px] font-medium text-zinc-200">{label}</label>
        {description && <div id={id + "-hint"} className="mt-1 text-xs leading-relaxed text-zinc-400">{description}</div>}
      </div>
      <button
        id={id}
        type="button"
        role="switch"
        aria-describedby={description ? id + "-hint" : undefined}
        aria-checked={checked}
        onClick={() => onChange(!checked)}
        className={`relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border transition-colors ${
          checked
            ? "border-rose-400/50 bg-rose-500"
            : "border-white/10 bg-zinc-800"
        }`}
      >
        <span
          className={`inline-block h-4 w-4 transform rounded-full bg-white shadow transition-transform ${
            checked ? "translate-x-6" : "translate-x-1"
          }`}
        />
      </button>
    </div>
  );
}

export function ToastStack({
  toasts,
  onDismiss,
}: {
  toasts: ToastItem[];
  onDismiss: (id: number) => void;
}) {
  if (toasts.length === 0) return null;
  return (
    <div className="pointer-events-none fixed bottom-4 left-1/2 z-50 flex max-w-[42vw] -translate-x-1/2 flex-col items-center gap-2">
      {toasts.map((t) => (
        <div
          key={t.id}
          role={t.level === "error" ? "alert" : "status"}
          className={`pointer-events-auto flex items-start gap-2.5 rounded-xl border px-3.5 py-2.5 text-xs shadow-2xl backdrop-blur-xl ${
            t.level === "error"
              ? "border-rose-500/35 bg-rose-950/90 text-rose-100"
              : t.level === "success"
                ? "border-emerald-500/35 bg-emerald-950/90 text-emerald-100"
                : "border-white/12 bg-[#141926]/95 text-zinc-100"
          }`}
        >
          {t.level === "error" ? (
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
          ) : t.level === "success" ? (
            <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-400" />
          ) : (
            <Info className="mt-0.5 h-4 w-4 shrink-0 text-sky-400" />
          )}
          <span className="max-h-40 min-w-0 flex-1 overflow-auto leading-relaxed break-words">{t.message}</span>
          <button
            aria-label="关闭通知"
            onClick={() => onDismiss(t.id)}
            className="text-zinc-400 hover:text-zinc-100"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
