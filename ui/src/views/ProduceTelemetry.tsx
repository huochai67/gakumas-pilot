import { Flame } from "lucide-react";
import type { ExamSessionSummary } from "../api";
import { Badge, Card, CardHeader, MetricTile, StatProgressBar } from "../components/ui";
import type { PlannerPreview } from "./ProducePlan";

interface Drink {
  id: string;
  name: string;
  description?: string;
  rarity: string;
  index?: number;
  slot?: number;
  isGetDrink?: boolean;
  canUse?: boolean;
}

export interface DrinkMax {
  active: boolean;
  ready: boolean;
  drinkLimitCount: number;
  discardCount: number;
  items: Drink[];
}

export interface ProduceState {
  inProgress: boolean;
  status: string;
  produceName: string;
  characterName: string;
  idolCardName: string;
  stepType: string;
  stepNumber: number;
  week: number;
  day: number;
  producePoint: number;
  produceScore: number;
  stamina: number;
  maxStamina: number;
  vocal: number;
  dance: number;
  visual: number;
  vocalLimit: number;
  danceLimit: number;
  visualLimit: number;
  vocalGrowthRatePermil: number;
  danceGrowthRatePermil: number;
  visualGrowthRatePermil: number;
  selectableOptions: string[];
  drinks: Drink[];
  drinkLimit: number;
  isDrinkMax: boolean;
}

export interface ExamState {
  active: boolean;
  stepType: string;
  seed: number;
  currentTurn: number;
  limitTurn: number;
  score: number;
  clearBorder: number;
  limitBorder: number;
  stamina: number;
  maxStamina: number;
  block: number;
  stanceType: string;
  fullPowerPoint: number;
  turnTargets: { turn: number; type: string; permil: number }[];
  hand: { id: string; name: string; playable: boolean; upgradeCount: number }[];
  deck: unknown[];
  grave: unknown[];
  lost: unknown[];
  drinks: Drink[];
}

export function examAction(action: unknown) {
  if (!Array.isArray(action) || !action.length) return "等待首次求解";
  switch (action[0]) {
    case "play": return `打出手牌 #${action[1]}`;
    case "drink": return `使用饮料 #${action[1]}`;
    case "end": return "结束回合";
    case "select": return `选择卡牌 ${Array.isArray(action[1]) ? action[1].join("、") : ""}`;
    default: return String(action[0]);
  }
}

function DrinkInventory({ items, scores, discardSlots }: {
  items: Drink[];
  scores?: number[];
  discardSlots?: number[];
}) {

  return (
    <div className={`grid grid-cols-2 gap-2 ${discardSlots ? "lg:grid-cols-4" : "sm:grid-cols-3"}`}>
      {items.map((drink, index) => {
        const slot = drink.slot ?? drink.index ?? index;
        const discard = discardSlots?.includes(slot);
        const rarity = drink.rarity.toUpperCase();
        const score = scores?.[index];
        return (
          <div key={slot} className={`min-w-0 space-y-1 rounded-xl border p-2.5 ${discard ? "border-rose-500/40 bg-rose-500/10 opacity-65" : rarity === "SSR" ? "border-amber-400/45 bg-amber-500/10" : "border-white/10 bg-black/20"}`}>
            <div className="flex flex-wrap items-center gap-1">
              <span className="mr-auto font-mono text-zinc-400">#{slot}{score != null && ` · ${Math.round(score)}分`}</span>
              <Badge tone={rarity === "SSR" ? "amber" : rarity === "SR" ? "indigo" : rarity === "R" ? "sky" : "neutral"}>{rarity || "?"}</Badge>
              {discardSlots && <Badge tone={discard ? "rose" : "emerald"}>{discard ? "将丢弃" : "保留"}</Badge>}
              {drink.isGetDrink && <Badge tone="sky">新获</Badge>}
            </div>
            <p className={`text-xs font-semibold text-zinc-100 ${discard ? "line-through" : ""}`}>{drink.name || drink.id}</p>
            {drink.description && <p className="line-clamp-2 text-zinc-400" title={drink.description}>{drink.description}</p>}
          </div>
        );
      })}
    </div>
  );
}

export function OverflowDrinks({ sheet, overflow, disabled, discard }: {
  sheet: DrinkMax;
  overflow: NonNullable<PlannerPreview["overflow"]>;
  disabled: boolean;
  discard: () => void;
}) {
  return (
    <Card>
      <CardHeader title="饮料超出上限"
        subtitle={`最多持有 ${sheet.drinkLimitCount} 瓶，按稀有度和评分选择要丢弃的饮料。`} />
      <div className="space-y-3 p-4 text-[11px]">
        <DrinkInventory items={sheet.items} scores={overflow.scores} discardSlots={overflow.discardSlots} />
        <button disabled={disabled || !sheet.ready || !overflow.discardSlots.length} onClick={discard}
          className="rounded-lg bg-rose-600 px-4 py-2 text-xs font-medium text-white hover:bg-rose-500 disabled:opacity-40">丢弃 {overflow.discardSlots.length} 瓶</button>
      </div>
    </Card>
  );
}

const growth = (permil?: number) => permil && permil > 0 ? `+${(permil / 10).toFixed(1)}%` : undefined;

export function ProduceStats({ state, scores }: { state: ProduceState; scores?: number[] }) {
  const vo = state.vocal ?? 0, da = state.dance ?? 0, vi = state.visual ?? 0;
  const max = Math.max(1000, vo, da, vi);
  const drinks = state.drinks ?? [];
  return (
    <Card>
      <CardHeader title="培育进度" subtitle={[state.characterName, state.idolCardName, state.produceName].filter(Boolean).join(" · ")}
        action={<Badge tone="emerald">第 {state.stepNumber} 步</Badge>} />
      <div className="space-y-3.5 p-4 text-xs text-zinc-400">
        <div className="grid grid-cols-3 gap-2">
          <MetricTile label="日程" value={`第 ${state.week} 周`} sub={`第 ${state.day} 天`} />
          <MetricTile label="P 点数" value={state.producePoint} sub={`评价分 ${state.produceScore}`} accent="text-amber-300" />
          <MetricTile label="体力" value={`${state.stamina}/${state.maxStamina}`} sub={state.stepType} accent="text-emerald-300" />
        </div>
        <div className="space-y-3 rounded-xl border border-white/[0.06] p-3">
          <div className="flex items-center justify-between"><h4 className="text-xs font-semibold text-zinc-200">属性与成长率</h4><Badge>合计 {vo + da + vi}</Badge></div>
          <StatProgressBar label="Vocal" value={vo} max={state.vocalLimit || max} colorClass="bg-gradient-to-r from-rose-500 to-pink-400" badge={growth(state.vocalGrowthRatePermil)} />
          <StatProgressBar label="Dance" value={da} max={state.danceLimit || max} colorClass="bg-gradient-to-r from-sky-500 to-cyan-400" badge={growth(state.danceGrowthRatePermil)} />
          <StatProgressBar label="Visual" value={vi} max={state.visualLimit || max} colorClass="bg-gradient-to-r from-amber-500 to-yellow-400" badge={growth(state.visualGrowthRatePermil)} />
        </div>
        {!!state.selectableOptions?.length && <div className="space-y-2">
          <h4>今日可选日程</h4>
          <div className="flex flex-wrap gap-1.5">{state.selectableOptions.map((choice, i) => <Badge key={i}>{choice}</Badge>)}</div>
        </div>}
        {drinks.length > 0 && <div className="space-y-2">
          <h4>P 饮料（{drinks.length}/{state.drinkLimit}）{state.isDrinkMax && " · 已满"}</h4>
          <DrinkInventory items={drinks} scores={scores} />
        </div>}
      </div>
    </Card>
  );
}

export function ExamBoard({ exam, session }: { exam: ExamState; session?: ExamSessionSummary }) {
  const border = exam.clearBorder || exam.limitBorder || 0;
  const hand = exam.hand ?? [];
  const action = session?.lastAction;
  const [op, index] = session?.lastTurn === exam.currentTurn && Array.isArray(action) ? action : [];
  return (
    <Card>
      <CardHeader title="考试实况" subtitle={exam.stepType}
        action={<Badge tone="rose">回合 {exam.currentTurn}/{exam.limitTurn}</Badge>} />
      <div className="space-y-3.5 p-4 text-xs text-zinc-400">
        <div className="grid gap-2 [grid-template-columns:repeat(auto-fit,minmax(122px,1fr))]">
          <MetricTile label="当前分数" value={exam.score} sub={border > 0 ? `目标 ${border}` : undefined} accent="text-rose-300" />
          <MetricTile label="体力" value={`${exam.stamina}/${exam.maxStamina}`} sub={`元气 ${exam.block}`} accent="text-emerald-300" />
          <MetricTile label="指针" value={exam.stanceType || "—"} sub={`全力值 ${exam.fullPowerPoint}`} accent="text-sky-300" />
          <MetricTile label="预计终分" value={session?.expectedScore != null ? Math.round(session.expectedScore) : "—"}
            sub={session?.stepCount ? `求解 ${session.lastElapsedMs.toFixed(1)} ms` : "等待求解"} accent="text-indigo-300" />
        </div>
        {border > 0 && <StatProgressBar label="通关进度" value={exam.score} max={border} badge={`${(exam.score * 100 / border).toFixed(1)}%`} colorClass="bg-gradient-to-r from-rose-500 via-pink-500 to-indigo-500" />}
        {!!exam.turnTargets?.length && <div className="space-y-2">
          <h4>审查顺序</h4>
          <div className="flex flex-wrap gap-1.5">
            {exam.turnTargets.map(({ turn, type, permil }) => {
              const vo = /vocal|^vo$/i.test(type), da = /dance|^da$/i.test(type), vi = /visual|^vi$/i.test(type);
              return (
                <span key={turn} title={`${type} · ${permil / 10}%`} className={turn === exam.currentTurn ? "rounded-full ring-2 ring-zinc-200" : turn < exam.currentTurn ? "opacity-35" : ""}>
                  <Badge tone={vo ? "rose" : da ? "sky" : vi ? "amber" : "neutral"}>T{turn} {vo ? "Vo" : da ? "Da" : vi ? "Vi" : "?"}</Badge>
                </span>
              );
            })}
          </div>
        </div>}
        <div className="space-y-2">
          <h4 className="flex flex-wrap justify-between gap-1">当前手牌（{hand.length}）
            <span>牌库 {exam.deck.length} · 弃牌 {exam.grave.length} · 除外 {exam.lost.length}</span>
          </h4>
          {!hand.length ? <p className="rounded-xl border border-dashed border-white/10 py-6 text-center">暂无手牌</p> : (
            <div className="grid grid-cols-3 gap-2">
              {hand.map((card, i) => {
                const recommended = op === "play" && index === i;
                return (
                  <div key={i} className={`space-y-1.5 rounded-xl border p-2.5 ${recommended ? "border-indigo-400 bg-indigo-500/15" : card.playable === false ? "border-white/10 bg-black/25 opacity-60" : "border-emerald-500/30 bg-emerald-500/[0.07]"}`}>
                    <div className="flex flex-wrap items-center gap-1"><span className="mr-auto">#{i}</span>
                      {card.upgradeCount > 0 && <Badge tone="amber">+{card.upgradeCount}</Badge>}
                      {recommended && <Badge tone="indigo">推荐</Badge>}
                    </div>
                    <p className={`text-xs font-semibold text-zinc-100 ${card.playable === false ? "line-through" : ""}`}>{card.name || card.id}</p>
                  </div>
                );
              })}
            </div>
          )}
        </div>
        {!!exam.drinks?.length && <div className="space-y-2">
          <h4>P 饮料</h4>
          <div className="grid grid-cols-3 gap-2">
            {exam.drinks.map((drink, i) => {
              const recommended = op === "drink" && index === i;
              return (
                <div key={i} className={`space-y-1.5 rounded-xl border p-2.5 ${recommended ? "border-indigo-400 bg-indigo-500/15" : drink.canUse === false ? "border-white/10 bg-black/25 opacity-60" : "border-sky-500/30 bg-sky-500/10"}`}>
                  <div className="flex items-center justify-between">[{i}]{recommended && <Badge tone="indigo">推荐</Badge>}</div>
                  <p className="text-xs font-semibold text-zinc-100">{drink.name || drink.id}</p>
                </div>
              );
            })}
          </div>
        </div>}
        <div className="space-y-2 rounded-xl border border-white/[0.07] bg-[#0b0e15] p-3">
          <div className="flex flex-wrap items-center gap-2 text-xs">
            <Flame className="size-4 text-rose-400" />最近决策 <strong className="mr-auto text-zinc-100">{examAction(action)}</strong>
            {session?.seedLocked && <Badge tone="indigo">已锁定种子</Badge>}
          </div>
          <details>
            <summary className="cursor-pointer">求解详情</summary>
            <p className="mt-2 break-all font-mono">种子 {exam.seed} · {session?.lastSource || "—"}</p>
            {!!session?.stepCount && <p>{session.stepCount} 步 · 累计 {Math.round(session.totalComputeMs)} ms · 本步模拟 {session.lastRollouts} 次</p>}
          </details>
        </div>
      </div>
    </Card>
  );
}
