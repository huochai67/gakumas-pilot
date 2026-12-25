import { useEffect, useRef, useState } from "react";
import {
  ArrowRight,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Copy,
  Loader2,
  Sparkles,
  Square,
  Upload,
  Users,
  X,
} from "lucide-react";
import {
  effectLabels,
  formatCardLabel,
  formatFormationSummary,
  planLabels,
  rivalLabels,
  type ContestFormation,
  type ContestFormationMemory,
  type ContestFormationSlot,
  type ContestOptimizeOptions,
  type ContestOptimizeProgress,
  type ContestOptimizeResult,
  type ContestState,
  type RivalSlot,
} from "../contest";
import { Badge, Card, CardHeader, MetricTile } from "../components/ui";

type Props = {
  state?: ContestState;
  waiting: string;
  syncError: string;
  busy: boolean;
  running: boolean;
  applying: boolean;
  stopping: boolean;
  progress?: ContestOptimizeProgress;
  result?: ContestOptimizeResult;
  resultStale?: boolean;
  appliedKey?: string;
  error: string;
  applyError: string;
  onCalculate: (options: ContestOptimizeOptions) => void;
  onApply: (formation: ContestFormation, key: string, label: string) => void;
  onStop: () => void;
  onClearResult?: () => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
};

const PHASE_RANGE: Record<string, [number, number]> = {
  reading: [2, 8],
  resolving_pairs: [8, 18],
  prescreening: [18, 22],
  screening: [22, 58],
  refining: [58, 78],
  assigning: [78, 84],
  reevaluating: [84, 99],
};

function overallProgressPct(progress?: ContestOptimizeProgress): number {
  if (!progress?.phase) return 8;
  const [lo, hi] = PHASE_RANGE[progress.phase] ?? [10, 90];
  if (progress.total && progress.total > 0 && progress.done != null) {
    const ratio = Math.min(1, Math.max(0, progress.done / progress.total));
    return lo + (hi - lo) * ratio;
  }
  return lo;
}

type PresetKey = "fast" | "balanced" | "deep";
type TargetKey = "season_score" | "rival:high" | "rival:middle" | "rival:low";

const PRESETS: Record<PresetKey, { label: string; samples: number; pairLimit: number; hint: string }> = {
  fast: { label: "快速", samples: 32, pairLimit: 128, hint: "每舞台 128 组候选 · 复评 32 场" },
  balanced: { label: "标准", samples: 64, pairLimit: 256, hint: "每舞台 256 组候选 · 复评 64 场" },
  deep: { label: "深入", samples: 128, pairLimit: 512, hint: "每舞台 512 组候选 · 复评 128 场" },
};

const pct = new Intl.NumberFormat("zh-CN", { style: "percent", maximumFractionDigits: 1 });
const intFmt = (v: number) => Math.round(v).toLocaleString("zh-CN");
const signedInt = (v: number) => `${v >= 0 ? "+" : ""}${Math.round(v).toLocaleString("zh-CN")}`;
const permilPct = (v: number) => `${(v / 10).toFixed(0)}%`;

const field =
  "rounded-lg border border-white/10 bg-[#0b0e15] px-3 py-2 text-[13px] text-zinc-100 outline-none focus:border-rose-400/60 disabled:opacity-50";

function planTone(plan: string): "rose" | "sky" | "indigo" | "neutral" {
  if (plan === "Plan1") return "rose";
  if (plan === "Plan2") return "sky";
  if (plan === "Plan3") return "indigo";
  return "neutral";
}

function MemoryChip({
  role,
  memory,
  expanded,
  bonus,
}: {
  role: "主" | "副";
  memory: ContestFormationMemory;
  expanded: boolean;
  bonus?: { vo: number; da: number; vi: number };
}) {
  const effect = effectLabels[memory.examEffectType] ?? memory.examEffectType;
  return (
    <div className="rounded-xl border border-white/[0.06] bg-black/25 px-3 py-2.5">
      <div className="flex flex-wrap items-center gap-2">
        <span
          className={`inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-md text-[11px] font-semibold ${
            role === "主"
              ? "bg-rose-500/20 text-rose-200 border border-rose-400/30"
              : "bg-sky-500/15 text-sky-200 border border-sky-400/25"
          }`}
        >
          {role}
        </span>
        <span className="truncate font-medium text-zinc-100" title={`[${memory.idolCardName}] ${memory.characterName}`}>
          [{memory.idolCardName}] {memory.characterName}
        </span>
        {effect && <Badge tone="neutral">{effect}</Badge>}
        <span className="ml-auto font-mono text-xs tabular-nums text-zinc-300">
          战力 {memory.power.toLocaleString("zh-CN")}
        </span>
      </div>
      <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-[11px] tabular-nums text-zinc-400">
        <span className="text-rose-300/90">Vo {memory.vocal}</span>
        <span className="text-sky-300/90">Da {memory.dance}</span>
        <span className="text-amber-300/90">Vi {memory.visual}</span>
        <span>体 {memory.stamina}</span>
        {bonus && (
          <span className="text-zinc-500">
            · 倍率 {permilPct(bonus.vo)} / {permilPct(bonus.da)} / {permilPct(bonus.vi)}
          </span>
        )}
      </div>
      {expanded && (memory.cards.length > 0 || memory.items.length > 0) && (
        <div className="mt-2 space-y-1.5 border-t border-white/[0.06] pt-2">
          {memory.cards.length > 0 && (
            <div className="flex flex-wrap gap-1">
              {memory.cards.map((card, i) => (
                <span
                  key={`${card.id}-${i}`}
                  className="rounded-md border border-white/[0.07] bg-white/[0.04] px-1.5 py-0.5 text-[11px] text-zinc-300"
                >
                  {formatCardLabel(card)}
                </span>
              ))}
            </div>
          )}
          {memory.items.length > 0 && (
            <div className="flex flex-wrap gap-1">
              {memory.items.map((item, i) => (
                <span
                  key={`${item.id}-${i}`}
                  className="rounded-md border border-amber-400/20 bg-amber-500/10 px-1.5 py-0.5 text-[11px] text-amber-200/90"
                >
                  道具：{item.name}
                </span>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function SlotCard({
  slot,
  baselineSlot,
  expanded,
}: {
  slot: ContestFormationSlot;
  baselineSlot?: ContestFormationSlot | null;
  expanded: boolean;
}) {
  const statusBadge =
    slot.status === "changed" ? (
      <Badge tone="emerald">建议替换</Badge>
    ) : slot.status === "reordered" ? (
      <Badge tone="sky">位置调整</Badge>
    ) : (
      <Badge tone="neutral">保持不变</Badge>
    );
  const delta = slot.meanDelta;
  const strategy = effectLabels[slot.examEffectType] ?? slot.examEffectType;

  return (
    <div
      className={`rounded-xl border p-3 space-y-2.5 ${
        slot.changed
          ? "border-emerald-400/25 bg-emerald-500/[0.04]"
          : "border-white/[0.07] bg-white/[0.02]"
      }`}
    >
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-xs font-semibold text-zinc-200">位置 {slot.position}</span>
        {statusBadge}
        {strategy && <Badge tone="neutral">策略：{strategy}</Badge>}
        <span className="text-xs tabular-nums text-zinc-400">
          合算战力 {slot.power.toLocaleString("zh-CN")}
        </span>
        <div className="ml-auto flex items-baseline gap-2 font-mono tabular-nums">
          <span className="text-sm font-semibold text-zinc-100">{intFmt(slot.mean)}</span>
          {delta != null && Math.abs(delta) >= 1 && (
            <span className={`text-xs font-medium ${delta > 0 ? "text-emerald-300" : "text-amber-300"}`}>
              ({signedInt(delta)})
            </span>
          )}
          <span className="text-[11px] text-zinc-500">
            P10–P90: {intFmt(slot.score.p10)}–{intFmt(slot.score.p90)}
          </span>
        </div>
      </div>

      <div className="grid gap-2 md:grid-cols-2">
        <MemoryChip
          role="主"
          memory={slot.main}
          expanded={expanded}
          bonus={{
            vo: slot.vocalBonusPermil,
            da: slot.danceBonusPermil,
            vi: slot.visualBonusPermil,
          }}
        />
        {slot.sub ? (
          <MemoryChip role="副" memory={slot.sub} expanded={expanded} />
        ) : (
          <div className="flex items-center justify-center rounded-xl border border-dashed border-white/[0.08] bg-black/15 px-3 py-2.5 text-xs text-zinc-500">
            无副记忆
          </div>
        )}
      </div>

      {slot.changed && baselineSlot && (
        <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-zinc-400">
          <span className="text-zinc-500">当前位置原编成：</span>
          <span>
            主 [{baselineSlot.main.idolCardName}] {baselineSlot.main.characterName} ({baselineSlot.main.power})
          </span>
          {baselineSlot.sub && (
            <span>
              + 副 [{baselineSlot.sub.idolCardName}] {baselineSlot.sub.characterName} ({baselineSlot.sub.power})
            </span>
          )}
          <span className="ml-auto font-mono tabular-nums text-zinc-500">
            原预计 {intFmt(baselineSlot.mean)}
          </span>
        </div>
      )}
    </div>
  );
}

function AlternativeRow({
  idx,
  alt,
  baseline,
  applied,
  canApply,
  onRequestApply,
}: {
  idx: number;
  alt: ContestFormation;
  baseline: ContestFormation;
  applied: boolean;
  canApply: boolean;
  onRequestApply: () => void;
}) {
  const delta = alt.totalWithBonusMean - baseline.totalWithBonusMean;
  return (
    <div className="rounded-xl border border-white/[0.06] bg-black/20 px-3.5 py-2.5 text-xs">
      <div className="flex flex-wrap items-center gap-3">
        <span className="font-semibold text-zinc-200">备选方案 #{idx + 1}</span>
        {applied && <Badge tone="emerald">已应用</Badge>}
        <span className="font-mono tabular-nums text-zinc-200">
          含加成总分 {intFmt(alt.totalWithBonusMean)} ({signedInt(delta)})
        </span>
        {alt.targetWinRate != null && (
          <span className="font-mono tabular-nums text-emerald-300">
            目标胜率 {pct.format(alt.targetWinRate)}
          </span>
        )}
        <span className="text-zinc-400">调整 {alt.changedSlots} 个位置</span>
        <span className="ml-auto font-mono tabular-nums text-zinc-400">
          战力 {alt.power.toLocaleString("zh-CN")}
        </span>
        <button
          type="button"
          disabled={!canApply}
          onClick={onRequestApply}
          className="inline-flex items-center gap-1 rounded-lg border border-emerald-400/30 bg-emerald-500/12 px-2.5 py-1 text-[11px] font-medium text-emerald-200 enabled:hover:bg-emerald-500/22 disabled:cursor-not-allowed disabled:opacity-45"
        >
          <Upload className="h-3 w-3" />
          应用此方案
        </button>
      </div>
      <div className="mt-2 grid gap-1.5 text-[11px] text-zinc-400 md:grid-cols-3">
        {alt.stages.map((st) => (
          <div key={st.stage} className="rounded-lg bg-white/[0.03] px-2.5 py-1.5">
            <div className="font-medium text-zinc-300">
              舞台 {st.stage} · {intFmt(st.withBonusMean)}
            </div>
            {st.slots.map((s) =>
              s ? (
                <div key={s.position} className="truncate">
                  {s.position}. [{s.main.idolCardName}] {s.main.characterName}
                  {s.sub ? ` / ${s.sub.idolCardName}` : ""}
                </div>
              ) : null
            )}
          </div>
        ))}
      </div>
    </div>
  );
}

export function ContestFormation({
  state,
  waiting,
  syncError,
  busy,
  running,
  applying,
  stopping,
  progress,
  result,
  resultStale,
  appliedKey,
  error,
  applyError,
  onCalculate,
  onApply,
  onStop,
  onClearResult,
  notify,
}: Props) {
  const [target, setTarget] = useState<TargetKey>("season_score");
  const [preset, setPreset] = useState<PresetKey>("balanced");
  const [samplesInput, setSamplesInput] = useState(String(PRESETS.balanced.samples));
  const [onlyChanged, setOnlyChanged] = useState(false);
  const [showCards, setShowCards] = useState(false);
  const [showAlternatives, setShowAlternatives] = useState(false);
  const [copied, setCopied] = useState(false);
  const [pendingApply, setPendingApply] = useState<{
    key: string;
    label: string;
    formation: ContestFormation;
  } | null>(null);
  const applyDialog = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    setPendingApply(null);
  }, [result]);

  useEffect(() => {
    const dialog = applyDialog.current;
    if (!dialog) return;
    if (pendingApply && !applying) {
      if (!dialog.open) dialog.showModal();
    } else if (dialog.open) {
      dialog.close();
    }
  }, [pendingApply, applying]);

  const hasRivals = (state?.rivals.length ?? 0) > 0;
  const effectiveTarget: TargetKey = !hasRivals && target.startsWith("rival:") ? "season_score" : target;
  const sampleCount = Number(samplesInput);
  const sampleInvalid = !/^\d+$/.test(samplesInput) || sampleCount < 8 || sampleCount > 4096;
  const controlsLocked = busy || running || applying;
  const canApply = !!state && !controlsLocked;
  const alreadyRecommended = !!result && !result.improved && !resultStale && !appliedKey;

  function applyPreset(key: PresetKey) {
    setPreset(key);
    setSamplesInput(String(PRESETS[key].samples));
  }

  function submit() {
    if (!state || controlsLocked || sampleInvalid) return;
    const isRival = effectiveTarget.startsWith("rival:");
    const rivalSlot = isRival ? (effectiveTarget.slice(6) as RivalSlot) : undefined;
    onCalculate({
      objective: isRival ? "rival_win_rate" : "season_score",
      rival: rivalSlot,
      samples: sampleCount,
      pairLimit: PRESETS[preset].pairLimit,
    });
  }

  async function copySummary() {
    if (!result) return;
    try {
      await navigator.clipboard.writeText(formatFormationSummary(result));
      setCopied(true);
      notify("已复制最优编成清单到剪贴板", "success");
      window.setTimeout(() => setCopied(false), 2000);
    } catch (e) {
      notify(`复制失败：${e}`, "error");
    }
  }

  const progressPct = overallProgressPct(progress);

  const totalUnlocked = result?.recommended.stages.reduce((acc, s) => acc + s.unlockedSlots, 0) ?? 0;

  return (
    <div className="space-y-4 text-[13px]">
      <Card>
        <CardHeader
          title="最优编成计算"
          subtitle="遍历记忆库主副组合，使用原生竞技场自动出牌引擎多阶段筛选、全局无冲突求解并独立复评；计算本身不改动编队，确认后可一键应用并核验。"
          icon={<Sparkles size={16} className="text-rose-300" />}
          action={
            state && (
              <div className="flex flex-wrap items-center gap-2 text-xs text-zinc-300">
                <Badge tone={state.allowSameCharacter ? "emerald" : "neutral"}>
                  <Users className="h-3 w-3" />
                  {state.allowSameCharacter ? "允许同角色跨舞台" : "禁止同角色跨舞台"}
                </Badge>
                <span className="tabular-nums text-zinc-400">
                  当前战力 {state.ownPower.toLocaleString("zh-CN")}
                </span>
              </div>
            )
          }
        />

        <div className="space-y-3.5 px-5 py-4">
          {!state && (
            <p
              role={syncError ? "alert" : "status"}
              className={syncError ? "whitespace-pre-line break-words text-amber-200" : "text-zinc-300"}
            >
              {waiting || (syncError ? `同步失败，将自动重试。\n${syncError}` : "正在同步竞技场规则与阵容…")}
            </p>
          )}

          {state && state.stageDetails.length > 0 && (
            <div className="grid gap-2.5 sm:grid-cols-3">
              {state.stageDetails.map((st) => {
                const totalW = st.vocal + st.dance + st.visual || 1;
                return (
                  <div
                    key={st.stage}
                    className="rounded-xl border border-white/[0.06] bg-black/25 px-3.5 py-2.5"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-medium text-zinc-200">舞台 {st.stage}</span>
                      <div className="flex items-center gap-1.5">
                        <Badge tone={planTone(st.planType)}>{planLabels[st.planType] ?? st.planType}</Badge>
                        <span className="text-xs tabular-nums text-zinc-400">
                          {st.turn}T · {st.unlockedSlots}席
                        </span>
                      </div>
                    </div>
                    <div className="mt-1.5 flex flex-wrap items-center gap-x-2.5 gap-y-0.5 font-mono text-[11px] tabular-nums text-zinc-400">
                      <span className="text-rose-300/90">
                        Vo {st.vocal} ({Math.round((st.vocal / totalW) * 100)}%)
                      </span>
                      <span className="text-sky-300/90">
                        Da {st.dance} ({Math.round((st.dance / totalW) * 100)}%)
                      </span>
                      <span className="text-amber-300/90">
                        Vi {st.visual} ({Math.round((st.visual / totalW) * 100)}%)
                      </span>
                    </div>
                  </div>
                );
              })}
            </div>
          )}

          <div className="flex flex-wrap items-end gap-3 border-t border-white/[0.06] pt-3">
            <label className="flex flex-col gap-1 text-xs text-zinc-400">
              优化目标
              <select
                className={`${field} min-w-52`}
                value={effectiveTarget}
                disabled={controlsLocked}
                onChange={(e) => setTarget(e.target.value as TargetKey)}
              >
                <option value="season_score">赛季总分最优（通用编成）</option>
                <option value="rival:high" disabled={!hasRivals}>
                  针对上位对手（最高胜率）{!hasRivals ? " · 需在对手列表" : ""}
                </option>
                <option value="rival:middle" disabled={!hasRivals}>
                  针对中位对手（最高胜率）{!hasRivals ? " · 需在对手列表" : ""}
                </option>
                <option value="rival:low" disabled={!hasRivals}>
                  针对下位对手（最高胜率）{!hasRivals ? " · 需在对手列表" : ""}
                </option>
              </select>
            </label>

            <div className="flex flex-col gap-1 text-xs text-zinc-400">
              <span>搜索深度</span>
              <div className="inline-flex rounded-lg border border-white/10 bg-[#0b0e15] p-0.5">
                {(Object.keys(PRESETS) as PresetKey[]).map((key) => (
                  <button
                    key={key}
                    type="button"
                    disabled={controlsLocked}
                    onClick={() => applyPreset(key)}
                    title={PRESETS[key].hint}
                    className={`rounded-md px-3 py-1.5 text-xs font-medium transition disabled:opacity-50 ${
                      preset === key
                        ? "bg-rose-500/20 text-rose-200"
                        : "text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    {PRESETS[key].label}
                  </button>
                ))}
              </div>
            </div>

            <label className="flex flex-col gap-1 text-xs text-zinc-400">
              复评场次
              <input
                type="number"
                className={`${field} w-24 tabular-nums`}
                min={8}
                max={4096}
                value={samplesInput}
                disabled={controlsLocked}
                onChange={(e) => setSamplesInput(e.target.value)}
              />
            </label>

            <div className="ml-auto flex items-center gap-2">
              {running ? (
                <div role="status" className="flex items-center gap-3 text-rose-200">
                  <Loader2 className="h-4 w-4 animate-spin" />
                  <span>{stopping ? "正在取消…" : progress?.label || "正在计算最优编成…"}</span>
                  {!stopping && (
                    <button
                      type="button"
                      onClick={onStop}
                      className="inline-flex items-center gap-1.5 rounded-lg border border-white/10 px-3 py-2 text-xs text-zinc-200 hover:bg-white/[0.08]"
                    >
                      <Square className="h-3 w-3" />
                      取消计算
                    </button>
                  )}
                </div>
              ) : applying ? (
                <div role="status" className="inline-flex items-center gap-2 rounded-lg border border-emerald-400/25 bg-emerald-500/10 px-3 py-2 text-xs font-medium text-emerald-200">
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  正在写入并核验编成…
                </div>
              ) : (
                <button
                  type="button"
                  disabled={!state || controlsLocked || sampleInvalid}
                  onClick={submit}
                  className="inline-flex items-center gap-2 rounded-lg bg-rose-600 px-4 py-2 font-medium text-white enabled:hover:bg-rose-500 disabled:cursor-not-allowed disabled:opacity-45"
                >
                  <Sparkles className="h-4 w-4" />
                  {result ? "重新计算最优编成" : "计算最优编成"}
                </button>
              )}
            </div>
          </div>

          {running && (
            <div className="space-y-1.5">
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-white/[0.08]">
                <div
                  className="h-full rounded-full bg-gradient-to-r from-rose-500 to-sky-400 transition-[width] duration-300"
                  style={{ width: `${progressPct ?? 15}%` }}
                />
              </div>
              <p className="text-xs text-zinc-400">
                {PRESETS[preset].hint} · 实际耗时取决于记忆库规模与电脑线程数，可随时取消。
              </p>
            </div>
          )}

          {sampleInvalid && <p className="text-amber-200">复评场次须为 8 至 4,096 的整数。</p>}
          {error && (
            <p role="alert" className="whitespace-pre-line break-words text-rose-300">
              {error}
            </p>
          )}
        </div>
      </Card>

      {result && (
        <>
          <Card className="px-5 py-4 space-y-4">
            {resultStale && (
              <div
                role="status"
                className="flex flex-wrap items-center gap-2 rounded-xl border border-amber-400/25 bg-amber-500/10 px-3.5 py-2 text-xs text-amber-200"
              >
                <span>
                  游戏内页面或编成已变化，以下推荐方案继续保留供手动对照；完成调整后可重新计算。
                </span>
                {onClearResult && (
                  <button
                    type="button"
                    onClick={onClearResult}
                    className="ml-auto inline-flex items-center gap-1 rounded-md border border-amber-300/25 px-2 py-0.5 text-[11px] text-amber-100 hover:bg-amber-400/15"
                  >
                    <X className="h-3 w-3" />
                    清除结果
                  </button>
                )}
              </div>
            )}
            <div className="flex flex-wrap items-center gap-3">
              {result.improved ? (
                <Badge tone="emerald" dot>
                  发现更优编成
                </Badge>
              ) : (
                <Badge tone="sky" dot>
                  当前编成已是最优
                </Badge>
              )}
              <span className="text-xs text-zinc-300">
                {result.objective === "rival_win_rate" && result.targetRival
                  ? `目标：针对${rivalLabels[result.targetRival]}对手最高胜率`
                  : "目标：赛季总分最优（含各舞台首名加成）"}
              </span>
              {result.strategySource !== "native" && (
                <Badge tone="amber">
                  含推测策略 {result.inferredStrategyPairs} 对
                </Badge>
              )}
              {appliedKey === "recommended" && !resultStale && (
                <Badge tone="emerald">
                  <CheckCircle2 className="h-3 w-3" />
                  已应用并核验
                </Badge>
              )}
              <div className="ml-auto flex flex-wrap items-center gap-2">
                {applying ? (
                  <div role="status" className="inline-flex items-center gap-2 rounded-lg border border-emerald-400/25 bg-emerald-500/10 px-3 py-1.5 text-xs font-medium text-emerald-200">
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    正在写入并核验编成…
                  </div>
                ) : (
                  <button
                    type="button"
                    disabled={!canApply || alreadyRecommended}
                    onClick={() =>
                      setPendingApply({
                        key: "recommended",
                        label: "推荐编成",
                        formation: result.recommended,
                      })
                    }
                    title={
                      !state
                        ? "请返回竞技场首页或编成页面并关闭弹窗后再应用"
                        : alreadyRecommended
                        ? "当前游戏内编成已与推荐编成一致"
                        : "将推荐编成直接写入并保存到游戏内竞技场编队"
                    }
                    className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-3 py-1.5 text-xs font-medium text-white enabled:hover:bg-emerald-500 disabled:cursor-not-allowed disabled:opacity-45"
                  >
                    <Upload className="h-3.5 w-3.5" />
                    {appliedKey === "recommended" && !resultStale ? "重新核验应用" : "应用推荐编成"}
                  </button>
                )}
                <button
                  type="button"
                  onClick={copySummary}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-white/10 bg-white/[0.04] px-3 py-1.5 text-xs font-medium text-zinc-200 hover:bg-white/[0.08]"
                >
                  {copied ? <Check className="h-3.5 w-3.5 text-emerald-300" /> : <Copy className="h-3.5 w-3.5" />}
                  {copied ? "已复制" : "复制编成清单"}
                </button>
              </div>
            </div>

            {applyError && (
              <p role="alert" className="whitespace-pre-line break-words text-xs text-rose-300">
                {applyError}
              </p>
            )}

            <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
              <MetricTile
                label="预计总分（含首名加成）"
                value={intFmt(result.recommended.totalWithBonusMean)}
                sub={`当前 ${intFmt(result.baseline.totalWithBonusMean)} (${signedInt(result.scoreWithBonusDelta)})`}
                accent={result.scoreWithBonusDelta > 0 ? "text-emerald-300" : "text-zinc-100"}
              />
              <MetricTile
                label="预计基础总分"
                value={intFmt(result.recommended.totalMean)}
                sub={`当前 ${intFmt(result.baseline.totalMean)} (${signedInt(result.scoreDelta)})`}
                accent={result.scoreDelta > 0 ? "text-sky-300" : "text-zinc-100"}
              />
              <MetricTile
                label="合算综合战力"
                value={result.recommended.power.toLocaleString("zh-CN")}
                sub={`当前 ${result.baseline.power.toLocaleString("zh-CN")} (${signedInt(result.powerDelta)})`}
              />
              {result.objective === "rival_win_rate" &&
              result.winRate != null &&
              result.baselineWinRate != null ? (
                <MetricTile
                  label={`目标胜率（${result.targetRival ? rivalLabels[result.targetRival] : ""}）`}
                  value={pct.format(result.winRate)}
                  sub={`当前 ${pct.format(result.baselineWinRate)} (${result.wins}/${result.samples})`}
                  accent={result.winRate > result.baselineWinRate ? "text-emerald-300" : "text-zinc-100"}
                />
              ) : (
                <MetricTile
                  label="编成调整位置"
                  value={`${result.changedSlots} / ${totalUnlocked}`}
                  sub={`记忆库 ${result.inventoryCount} 张 · 复评 ${result.samples} 场`}
                  accent={result.changedSlots > 0 ? "text-rose-200" : "text-zinc-200"}
                />
              )}
            </div>

            {result.rivals.length > 0 && (
              <div className="overflow-x-auto border-t border-white/[0.06] pt-3">
                <table
                  aria-label="编成前后对手胜率对比"
                  className="w-full whitespace-nowrap text-right tabular-nums [&_th]:pb-2 [&_th]:font-medium [&_th]:text-zinc-400 [&_td]:py-2 [&_tr>*+*]:pl-3"
                >
                  <thead>
                    <tr>
                      <th className="text-left">当前对手胜率对比</th>
                      <th>战力</th>
                      {result.recommended.stages.map((st) => (
                        <th key={st.stage}>舞台 {st.stage}</th>
                      ))}
                      <th>当前胜率</th>
                      <th>推荐胜率</th>
                      <th>变化</th>
                    </tr>
                  </thead>
                  <tbody>
                    {result.rivals.map((r) => (
                      <tr key={r.slot} className="border-t border-white/[0.06]">
                        <td className="max-w-44 truncate text-left font-medium" title={r.name}>
                          {rivalLabels[r.slot]} · {r.name || "未署名"}
                        </td>
                        <td className="text-zinc-400">{r.power.toLocaleString("zh-CN")}</td>
                        {result.recommended.stages.map((st) => {
                          const rs = r.stages.find((x) => x.stage === st.stage);
                          return (
                            <td key={st.stage} className="text-xs text-zinc-300">
                              {rs
                                ? `${pct.format(rs.baselineWinRate)} → ${pct.format(rs.recommendedWinRate)}`
                                : "—"}
                            </td>
                          );
                        })}
                        <td className="text-zinc-300">{pct.format(r.baselineWinRate)}</td>
                        <td className="font-semibold text-emerald-300">
                          {pct.format(r.recommendedWinRate)}
                        </td>
                        <td
                          className={`font-medium ${
                            r.winRateDelta > 0.001
                              ? "text-emerald-300"
                              : r.winRateDelta < -0.001
                              ? "text-amber-300"
                              : "text-zinc-400"
                          }`}
                        >
                          {r.winRateDelta >= 0 ? "+" : ""}
                          {pct.format(r.winRateDelta)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </Card>

          <Card>
            <CardHeader
              title="推荐三舞台编成详情"
              subtitle="未变更的位置保留原有栏位，便于在游戏中最小改动手动调整。"
              action={
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={() => setOnlyChanged((v) => !v)}
                    className={`rounded-lg border px-2.5 py-1.5 text-xs font-medium transition ${
                      onlyChanged
                        ? "border-emerald-400/30 bg-emerald-500/15 text-emerald-200"
                        : "border-white/10 bg-white/[0.04] text-zinc-300 hover:bg-white/[0.08]"
                    }`}
                  >
                    {onlyChanged ? "仅看变动位置" : "显示全部位置"}
                  </button>
                  <button
                    type="button"
                    onClick={() => setShowCards((v) => !v)}
                    className="rounded-lg border border-white/10 bg-white/[0.04] px-2.5 py-1.5 text-xs font-medium text-zinc-300 hover:bg-white/[0.08]"
                  >
                    {showCards ? "收起技能卡" : "展开技能卡"}
                  </button>
                </div>
              }
            />
            <div className="space-y-4 px-5 py-4">
              {result.recommended.stages.map((stage) => {
                const baseStage = result.baseline.stages.find((b) => b.stage === stage.stage);
                const stageDelta = baseStage ? stage.withBonusMean - baseStage.withBonusMean : 0;
                const visibleEntries = stage.slots
                  .map((slot, idx) => ({
                    position: idx + 1,
                    slot,
                    baseSlot: baseStage?.slots[idx] ?? null,
                  }))
                  .filter(({ slot, baseSlot }) => {
                    if (slot !== null) {
                      return !onlyChanged || slot.changed || slot.status === "reordered";
                    }
                    return baseSlot !== null;
                  });
                return (
                  <div
                    key={stage.stage}
                    className="space-y-2.5 rounded-2xl border border-white/[0.07] bg-black/20 p-4"
                  >
                    <div className="flex flex-wrap items-center gap-2.5">
                      <h4 className="text-sm font-semibold text-white">舞台 {stage.stage}</h4>
                      <Badge tone={planTone(stage.planType)}>
                        {planLabels[stage.planType] ?? stage.planType}
                      </Badge>
                      <span className="text-xs text-zinc-400">{stage.turn} 回合</span>
                      <div className="ml-auto flex flex-wrap items-center gap-2 font-mono text-xs tabular-nums">
                        {baseStage && (
                          <>
                            <span className="text-zinc-400">{intFmt(baseStage.withBonusMean)}</span>
                            <ArrowRight className="h-3 w-3 text-zinc-500" />
                          </>
                        )}
                        <span className="text-sm font-semibold text-zinc-100">
                          {intFmt(stage.withBonusMean)}
                        </span>
                        {Math.abs(stageDelta) >= 1 && (
                          <span className={stageDelta > 0 ? "text-emerald-300" : "text-amber-300"}>
                            ({signedInt(stageDelta)})
                          </span>
                        )}
                      </div>
                    </div>

                    {visibleEntries.length === 0 ? (
                      <p className="py-2 text-xs text-zinc-500">本舞台全部位置保持不变。</p>
                    ) : (
                      <div className="space-y-2.5">
                        {visibleEntries.map(({ position, slot, baseSlot }) =>
                          slot ? (
                            <SlotCard
                              key={position}
                              slot={slot}
                              baselineSlot={baseSlot}
                              expanded={showCards}
                            />
                          ) : (
                            <div
                              key={position}
                              className="flex flex-wrap items-center gap-2 rounded-xl border border-amber-400/25 bg-amber-500/[0.06] px-3 py-2.5 text-xs text-amber-200"
                            >
                              <span className="font-semibold">位置 {position}</span>
                              <Badge tone="amber">建议清空</Badge>
                              {baseSlot && (
                                <span className="text-zinc-300">
                                  原编成：主 [{baseSlot.main.idolCardName}] {baseSlot.main.characterName}
                                  {baseSlot.sub ? ` + 副 [${baseSlot.sub.idolCardName}]` : ""}
                                </span>
                              )}
                            </div>
                          )
                        )}
                      </div>
                    )}
                  </div>
                );
              })}

              {result.alternatives.length > 0 && (
                <div className="border-t border-white/[0.06] pt-3">
                  <button
                    type="button"
                    onClick={() => setShowAlternatives((v) => !v)}
                    className="inline-flex items-center gap-1.5 text-xs font-medium text-zinc-300 hover:text-white"
                  >
                    {showAlternatives ? <ChevronUp className="h-3.5 w-3.5" /> : <ChevronDown className="h-3.5 w-3.5" />}
                    查看其他高分备选方案 ({result.alternatives.length})
                  </button>
                  {showAlternatives && (
                    <div className="mt-2.5 space-y-2">
                      {result.alternatives.map((alt, i) => (
                        <AlternativeRow
                          key={i}
                          idx={i}
                          alt={alt}
                          baseline={result.baseline}
                          applied={appliedKey === `alt-${i}` && !resultStale}
                          canApply={canApply}
                          onRequestApply={() =>
                            setPendingApply({
                              key: `alt-${i}`,
                              label: `备选方案 #${i + 1}`,
                              formation: alt,
                            })
                          }
                        />
                      ))}
                    </div>
                  )}
                </div>
              )}

              <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-white/[0.06] pt-3 text-[11px] text-zinc-500">
                <span>记忆库 {result.inventoryCount} 张</span>
                <span>合法配对空间 {result.totalLegalPairs.toLocaleString("zh-CN")}</span>
                <span>初筛 {result.screenedPairs} 组 / 精筛 {result.refinedPairs} 组</span>
                <span>独立复评 {result.reevaluatedFormations} 套 × {result.samples} 场</span>
                <span>种子 {result.seed}</span>
                <span>耗时 {(result.elapsedMs / 1000).toFixed(2)}s</span>
                <span>
                  策略来源：{result.strategySource === "native" ? "原生游戏解析" : result.strategySource}
                </span>
              </div>
            </div>
          </Card>
        </>
      )}

      <dialog
        ref={applyDialog}
        aria-labelledby="confirm-apply-formation"
        onClose={() => setPendingApply(null)}
        className="m-auto w-[28rem] max-w-[calc(100vw-2rem)] space-y-4 rounded-2xl border border-white/10 bg-[#141926] p-5 text-xs text-zinc-200 shadow-xl backdrop:bg-black/65"
      >
        {pendingApply && (
          <>
            <h3 id="confirm-apply-formation" className="text-sm font-semibold text-white">
              确认应用「{pendingApply.label}」？
            </h3>
            <div className="space-y-2 leading-relaxed">
              <p>
                将把「{pendingApply.label}」写入并保存到游戏内竞技场 {pendingApply.formation.stages.length} 舞台编成（合算战力{" "}
                <span className="font-mono tabular-nums text-zinc-100">
                  {pendingApply.formation.power.toLocaleString("zh-CN")}
                </span>
                ）。
              </p>
              <p className="text-zinc-400">
                将覆盖当前编队并同步保存至服务器，不消耗挑战次数；写入后会自动重读核验全部槽位。
              </p>
              {resultStale && (
                <p className="text-amber-200">
                  当前画面或编成较计算时已有变化，桥接层会在写入前重新核验记忆与赛季规则。
                </p>
              )}
              {!canApply && (
                <p className="text-amber-200">
                  当前不可写入，请返回竞技场首页或编成页面并关闭游戏弹窗。
                </p>
              )}
            </div>
            <div className="flex justify-end gap-2">
              <button
                type="button"
                onClick={() => applyDialog.current?.close()}
                className="rounded-lg border border-white/15 bg-white/[0.04] px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/[0.08]"
              >
                取消
              </button>
              <button
                type="button"
                disabled={!canApply}
                onClick={() => {
                  const targetApply = pendingApply;
                  applyDialog.current?.close();
                  setPendingApply(null);
                  onApply(targetApply.formation, targetApply.key, targetApply.label);
                }}
                className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-3.5 py-1.5 text-xs font-medium text-white enabled:hover:bg-emerald-500 disabled:cursor-not-allowed disabled:opacity-45"
              >
                <Check className="h-3.5 w-3.5" />
                确认应用
              </button>
            </div>
          </>
        )}
      </dialog>
    </div>
  );
}
