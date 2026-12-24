import { useId } from "react";
import { Badge, Card } from "../components/ui";

interface Stats {
  vocal: number;
  dance: number;
  visual: number;
}

interface Step {
  stepType: string;
  kind: string;
  imm: number;
}

interface ScheduledStep extends Step, Partial<Stats> {
  stepNumber: number;
  startStamina: number;
  endStamina: number;
  producePoint?: number;
}

interface Candidate extends Step {
  label: string;
  chosen: boolean;
  q: number;
  pen: number;
  nextStamina: number;
  deltaStamina: number;
  gain?: Stats;
  projected?: Stats;
  ratingDelta?: number;
  secondaryGap?: number;
  choiceIndex?: number;
}

interface Plan {
  currentStamina: number;
  maxStamina: number;
  targetStamina: number;
  dangerStamina: number;
  preExamAutoRecovery: number;
  horizon: number;
  endsWithExam: boolean;
  plannedRefreshes: number;
  remainRefreshCount?: number;
  value: number;
  reason: string;
  plan: ScheduledStep[];
  candidates: Candidate[];
  projectedStats?: Stats;
  statTargets?: { next?: Stats; final?: Stats };
  projectedExam?: { finalScore?: number; midScore?: number; expectedRank?: number; ratingDelta: number };
  primary?: string;
  baseline?: number;
  secondaryGap?: number;
  preExamAutoRecoveryPermil?: number;
  outingRecoveryPermil?: number;
  eventSchoolStaminaCost?: number;
}

export interface PlannerPreview {
  live: boolean;
  dp: Plan;
  drinkScores: number[];
  overflow?: { discardSlots: number[]; scores: number[] };
}

const lesson = "#38bdf8", sp = "#fb7185", rest = "#34d399", outing = "#2dd4bf", shop = "#fbbf24", exam = "#818cf8";

function stepStyle({ kind, stepType }: Step): [string, string] {
  switch (kind) {
    case "lesson": {
      const attr = stepType.includes("Vocal") ? "Vo" : stepType.includes("Dance") ? "Da" : stepType.includes("Visual") ? "Vi" : "";
      if (stepType.includes("Sp")) return [`SP${attr}`, sp];
      if (stepType.includes("Hard")) return [`追${attr}`, lesson];
      if (stepType.includes("SelfLesson")) return [`自${attr}`, lesson];
      return [attr ? `${attr}课` : "课程", lesson];
    }
    case "interval": return ["休整", rest];
    case "refresh": return ["休息", rest];
    case "outing": return ["外出", outing];
    case "present": return ["赠礼", outing];
    case "shop": return ["商店", shop];
    case "customize": return ["强化", shop];
    case "exam": return [stepType.includes("Final") ? "期末考" : "考试", exam];
    case "business": return ["营业", "#a1a1aa"];
    case "event": return ["授课", "#a1a1aa"];
    default: return [stepType.slice(0, 6), "#a1a1aa"];
  }
}

const signed = (n: number) => n > 0 ? `+${n}` : String(n);
const stats = ({ vocal, dance, visual }: Stats) => `${vocal}/${dance}/${visual}`;

function StaminaChart({ dp }: { dp: Plan }) {
  const gradient = useId();
  const steps = dp.plan;
  if (!steps.length || !dp.maxStamina) return null;

  const width = Math.max(620, steps.length * 78);
  const y = (hp: number) => 144 * (1 - Math.min(hp, dp.maxStamina) / dp.maxStamina);
  const points = [steps[0].startStamina, ...steps.map((s) => s.endStamina)].map((hp, i) => ({
    hp, x: width * i / steps.length, y: y(hp),
  }));
  const line = points.map((p) => `${p.x},${p.y}`).join(" ");
  const ticks = new Set([0, 0.25, 0.5, 0.75, 1].map((p) => Math.round(dp.maxStamina * p)));
  return (
    <div className="overflow-x-auto rounded-xl border border-white/[0.07] bg-[#0a0d14] p-2">
      <svg viewBox={`-44 -28 ${width + 140} 226`} style={{ minWidth: width + 140 }} className="w-full select-none text-[10px]" role="img" aria-label="预计体力变化">
        <defs>
          <linearGradient id={gradient} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor={rest} stopOpacity="0.24" />
            <stop offset="100%" stopColor={rest} stopOpacity="0.01" />
          </linearGradient>
        </defs>
        {[...ticks].map((hp) => (
          <g key={hp} transform={`translate(0 ${y(hp)})`}>
            <path d={`M0 0H${width}`} stroke="white" strokeOpacity="0.06" />
            <text x="-9" y="3.5" textAnchor="end" fill="#a1a1aa">{hp}</text>
          </g>
        ))}
        {dp.targetStamina > 0 && <g fill={rest}>
          <rect width={width} height={y(dp.targetStamina)} opacity="0.06" />
          <path d={`M0 ${y(dp.targetStamina)}H${width}`} stroke={rest} strokeDasharray="4 4" />
          <text x={width + 24} y={y(dp.targetStamina) + 4}>{dp.endsWithExam ? "考前" : "目标"} {dp.targetStamina}</text>
        </g>}
        {dp.dangerStamina > 0 && <g fill={sp}>
          <rect y={y(dp.dangerStamina)} width={width} height={144 - y(dp.dangerStamina)} opacity="0.08" />
          <path d={`M0 ${y(dp.dangerStamina)}H${width}`} stroke={sp} strokeDasharray="3 3" />
          <text x={width + 24} y={y(dp.dangerStamina) + 4}>警戒线 {dp.dangerStamina}</text>
        </g>}
        <polygon points={`0,144 ${line} ${width},144`} fill={`url(#${gradient})`} />
        <polyline points={line} fill="none" stroke={rest} strokeWidth="2.2" strokeLinejoin="round" />
        {points.map(({ x, y, hp }, i) => {
          const step = steps[i - 1];
          const [name, color] = step ? stepStyle(step) : ["当前", "#e4e4e7"];
          const delta = step ? hp - step.startStamina : 0;
          return (
            <g key={i} transform={`translate(${x} 0)`} textAnchor="middle">
              {step && <title>{step.stepType} · 即时 {step.imm.toFixed(1)}{step.vocal != null && ` · Vo/Da/Vi ${step.vocal}/${step.dance}/${step.visual}`}{step.producePoint != null && ` · P ${step.producePoint}`}</title>}
              <path d={`M0 ${y}V144`} stroke={color} strokeOpacity="0.2" strokeDasharray="2 3" />
              <circle cy={y} r={i === 1 ? 6 : 4.5} fill="#0a0d14" stroke={color} strokeWidth="2.5" />
              <text y={y - 11} fill={delta > 0 ? "#6ee7b7" : delta < 0 ? "#fda4af" : "#e4e4e7"} className="font-mono font-semibold">{hp}{delta !== 0 && ` (${signed(delta)})`}</text>
              <text y="166" fontSize="11" fill={color} fontWeight={i === 1 ? 700 : 500}>{name}</text>
              <text y="182" fill="#a1a1aa">{step ? `S${step.stepNumber}` : `S${steps[0].stepNumber}前`}</text>
            </g>
          );
        })}
      </svg>
    </div>
  );
}

function Candidates({ choices }: { choices: Candidate[] }) {
  if (!choices.length) return null;
  let min = Infinity, max = -Infinity;
  for (const { q } of choices) {
    min = Math.min(min, q);
    max = Math.max(max, q);
  }
  return (
    <div className="space-y-2">
      <h4 className="text-[11px] text-zinc-400">今日选择 · 评分包含即时和后续收益</h4>
      <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
        {choices.map((c, index) => {
          const percent = max - min <= 1e-6 ? 100 : Math.max(8, 100 * (c.q - min) / (max - min));
          return (
            <div key={index} className={`min-w-0 rounded-xl border px-3 py-2 ${c.chosen ? "border-indigo-400/60 bg-indigo-500/12" : "border-white/[0.06] bg-black/25"}`}>
              <div className="flex items-center gap-2">
                <span title={`${c.stepType} · ${c.label}`} className="flex-1 truncate text-xs font-semibold">{stepStyle(c)[0]}{c.choiceIndex != null && ` #${c.choiceIndex}`}</span>
                {c.chosen && <Badge tone="indigo">推荐</Badge>}
                <span className="font-mono text-indigo-300">{c.q.toFixed(1)}</span>
              </div>
              <div className="my-1.5 h-1.5 overflow-hidden rounded-full bg-white/[0.06]">
                <div className={`h-full rounded-full ${c.chosen ? "bg-gradient-to-r from-indigo-500 to-sky-400" : "bg-zinc-600"}`} style={{ width: `${percent}%` }} />
              </div>
              <div className="flex flex-wrap justify-between gap-x-2 font-mono text-zinc-400">
                <span>即时 {c.imm.toFixed(1)}{c.pen !== 0 && ` · 惩罚 ${c.pen.toFixed(1)}`}</span>
                <span className={c.deltaStamina < 0 ? "text-rose-300" : "text-emerald-300"}>体力 {c.nextStamina} ({signed(c.deltaStamina)})</span>
              </div>
              {c.gain && <p className="text-zinc-400">本周属性变化 {stats(c.gain)}{c.projected && ` · 预计 ${stats(c.projected)}`}</p>}
              {c.ratingDelta != null && <p className="text-zinc-400">评价 {signed(c.ratingDelta)}{c.secondaryGap != null && ` · 缺口 ${c.secondaryGap}`}</p>}
            </div>
          );
        })}
      </div>
    </div>
  );
}

export function ProducePlan({ preview }: { preview: PlannerPreview }) {
  const { live, dp } = preview;
  const forecast = dp.projectedExam;
  if (!dp.plan.length && !dp.candidates.length) return null;
  return (
    <Card>
      <details key={String(live)} open={live}>
        <summary className="cursor-pointer px-5 py-4 text-[13px] font-semibold text-zinc-100">
          {live ? "日程规划" : "日程预演"}
          <span className="ml-3 text-xs font-normal text-zinc-400">
            {live ? `预计 ${dp.horizon} 步 · 考前恢复 ${dp.preExamAutoRecovery} 体力` : "使用示例数据"}
          </span>
        </summary>
        <div className="space-y-3 border-t border-white/[0.06] p-4 text-xs">
          {!live && <p className="text-zinc-400">授课 −{dp.eventSchoolStaminaCost ?? 5} 体力 · 外出恢复 {(dp.outingRecoveryPermil ?? 400) / 10}% · 考前恢复 {(dp.preExamAutoRecoveryPermil ?? 500) / 10}%</p>}
          <div className="flex flex-wrap items-center justify-between gap-2 text-zinc-400">
            <div className="flex flex-wrap gap-3">
              {[[sp, "SP课"], [lesson, "普通课"], [rest, "休息"], [outing, "外出/赠礼"], [shop, "商店/强化"], [exam, "考试"]].map(([color, name]) => (
                <span key={name} className="flex items-center gap-1.5"><span className="size-2 rounded-full" style={{ backgroundColor: color }} />{name}</span>
              ))}
            </div>
            <div className="flex gap-3 font-mono">
              <span className={dp.plannedRefreshes ? "text-amber-300" : "text-emerald-300"}>{dp.plannedRefreshes ? `计划休息 ${dp.plannedRefreshes} 次` : "无需休息"}</span>
              {dp.remainRefreshCount != null && dp.remainRefreshCount >= 0 && <span>剩余休息 {dp.remainRefreshCount} 次</span>}
            </div>
          </div>
          <StaminaChart dp={dp} />
          <div className="flex flex-wrap gap-x-4 gap-y-1 text-zinc-300">
            {dp.projectedStats && <span>预计 Vo/Da/Vi {stats(dp.projectedStats)}</span>}
            {dp.statTargets?.next && <span>下次目标 {stats(dp.statTargets.next)}</span>}
            {dp.statTargets?.final && <span>期末目标 {stats(dp.statTargets.final)}</span>}
            {dp.primary && <span>主属性 {dp.primary}</span>}
            {!!dp.baseline && <span>保底 {dp.baseline} · 当前缺口 {dp.secondaryGap}</span>}
            {forecast && <span className="text-indigo-300">评价 {signed(forecast.ratingDelta)}</span>}
            {forecast?.midScore != null && <span>期中估分 {forecast.midScore}</span>}
            {forecast?.finalScore != null && <span>期末估分 {forecast.finalScore}</span>}
            {forecast?.expectedRank != null && <span>预计第 {forecast.expectedRank.toFixed(1)} 名</span>}
          </div>
          <Candidates choices={dp.candidates} />
          <details className="text-zinc-400">
            <summary className="cursor-pointer">规划依据</summary>
            <p className="mt-2 break-words font-mono">总分 {dp.value.toFixed(1)} · {dp.reason}</p>
          </details>
        </div>
      </details>
    </Card>
  );
}
