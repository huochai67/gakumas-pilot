import { Flame } from "lucide-react";
import type { ExamSessionSummary, ScriptEntry, TaskViewProps } from "../api";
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
  if (!items.length) return <p className="py-4 text-center text-zinc-500">当前未持有 P 饮料</p>;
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
      <CardHeader title="饮料超限智能丢弃预览（DrinkMax）"
        subtitle={`上限 ${sheet.drinkLimitCount} 瓶 · 需丢弃 ${overflow.discardSlots.length} 瓶 · 按稀有度与效用评分保留最优组合`}
        action={<Badge tone="rose">超限待处理</Badge>} />
      <div className="space-y-3 p-4 text-[11px]">
        <DrinkInventory items={sheet.items} scores={overflow.scores} discardSlots={overflow.discardSlots} />
        <button disabled={disabled || sheet.ready === false} onClick={discard}
          className="rounded-lg bg-rose-600 px-4 py-2 text-xs font-medium text-white hover:bg-rose-500 disabled:opacity-40">按品质执行丢弃</button>
      </div>
    </Card>
  );
}

const growth = (permil?: number) => permil && permil > 0 ? `+${(permil / 10).toFixed(1)}%` : undefined;

export function ProduceStats({ state, scores, scripts, onOpenLua }: {
  state?: ProduceState;
  scores?: number[];
  scripts: ScriptEntry[];
  onOpenLua?: TaskViewProps["onOpenLua"];
}) {
  const vo = state?.vocal ?? 0, da = state?.dance ?? 0, vi = state?.visual ?? 0;
  const max = Math.max(1000, vo, da, vi);
  const drinks = state?.drinks ?? [];
  return (
    <Card className="min-w-0 xl:col-span-5">
      <CardHeader title="培育实况面板"
        subtitle={state?.idolCardName ? `${state.characterName} · [${state.idolCardName}]` : "连接游戏后自动同步培育数据"}
        action={<Badge tone={state?.inProgress ? "emerald" : "neutral"}>{state?.inProgress ? "进行中" : state?.status || "未在培育"}</Badge>} />
      <div className="space-y-3.5 p-4 text-[11px] text-zinc-400">
        <div className="grid grid-cols-3 gap-2">
          <MetricTile label="剧本 / 进度" value={state?.inProgress ? `W${state.week} D${state.day}` : state?.produceName || "-"} sub={`Step ${state?.stepNumber ?? 0} · ${state?.produceName || "-"}`} />
          <MetricTile label="P 点数" value={state?.producePoint ?? "-"} sub={state?.produceScore ? `评价分 ${state.produceScore}` : "商店 / 强化货币"} accent="text-amber-300" />
          <MetricTile label="体力" value={state?.maxStamina ? `${state.stamina}/${state.maxStamina}` : "-"} sub={state?.stepType || "-"} accent="text-emerald-300" />
        </div>
        <div className="space-y-3 rounded-xl border border-white/[0.06] p-3">
          <div className="flex items-center justify-between"><h4 className="text-xs font-semibold text-zinc-200">三维属性与成长倍率</h4><Badge>SUM {vo + da + vi}</Badge></div>
          <StatProgressBar label="Vocal" value={vo} max={state?.vocalLimit || max} colorClass="bg-gradient-to-r from-rose-500 to-pink-400" badge={growth(state?.vocalGrowthRatePermil)} />
          <StatProgressBar label="Dance" value={da} max={state?.danceLimit || max} colorClass="bg-gradient-to-r from-sky-500 to-cyan-400" badge={growth(state?.danceGrowthRatePermil)} />
          <StatProgressBar label="Visual" value={vi} max={state?.visualLimit || max} colorClass="bg-gradient-to-r from-amber-500 to-yellow-400" badge={growth(state?.visualGrowthRatePermil)} />
        </div>
        {!!state?.selectableOptions?.length && <div className="space-y-2">
          <h4>今日可选日程</h4>
          <div className="flex flex-wrap gap-1.5">{state.selectableOptions.map((choice, i) => <Badge key={i}>{choice}</Badge>)}</div>
        </div>}
        {state?.inProgress && <div className="space-y-2">
          <h4 className="flex flex-wrap justify-between gap-1">持有 P 饮料 & 品质评分（{drinks.length}/{state.drinkLimit}）
            <span>{state.isDrinkMax ? "已满 · 超限时丢弃最低分" : "SSR > SR > R > N"}</span>
          </h4>
          <DrinkInventory items={drinks} scores={scores} />
        </div>}
        {scripts.length > 0 && <div className="space-y-2 border-t border-white/[0.07] pt-3">
          <h4>培育 Lua 热重载策略模块{onOpenLua && "（点击跳转源码）"}</h4>
          <div className="flex flex-wrap gap-1.5">
            {scripts.map(({ relPath }) => (
              <button key={relPath} disabled={!onOpenLua} onClick={() => onOpenLua?.(relPath)}
                className="rounded-lg border border-white/10 bg-white/[0.04] px-2 py-1 font-mono text-zinc-200 enabled:hover:border-rose-400/50 enabled:hover:text-rose-200">
                {relPath.replace(/^produce\//, "")}
              </button>
            ))}
          </div>
        </div>}
      </div>
    </Card>
  );
}

export function ExamBoard({ exam, session }: { exam?: ExamState; session?: ExamSessionSummary }) {
  const active = exam?.active;
  const border = exam?.clearBorder || exam?.limitBorder || 0;
  const hand = exam?.hand ?? [];
  const source = session?.lastSource || "Open-GNRPA";
  const memory = source.startsWith("open-gnrpa:plan-cache") ? "Plan Cache (0ms)" : source.startsWith("open-gnrpa") ? "Full-Info Memory" : "Seed Locked";
  const action = session?.lastAction;
  const [op, index] = active && session?.lastTurn === exam.currentTurn && Array.isArray(action) ? action : [];
  return (
    <Card className="min-w-0 xl:col-span-7">
      <CardHeader title="实时考试战术板 & 求解器遥测"
        subtitle={active ? `${exam.stepType} · Seed ${exam.seed}` : "进入课程或审查后自动展示手牌、饮料与回合属性"}
        action={<Badge tone={active ? "rose" : "neutral"}>{active ? `Turn ${exam.currentTurn}/${exam.limitTurn}` : "未在考试"}</Badge>} />
      <div className="space-y-3.5 p-4 text-[11px] text-zinc-400">
        <div className="grid grid-cols-2 gap-2 lg:grid-cols-4">
          <MetricTile label="当前分数" value={active ? exam.score : "-"} sub={border > 0 ? `目标线 ${border}` : "无上限目标"} accent="text-rose-300" />
          <MetricTile label="体力 / 元气" value={active ? `${exam.stamina}/${exam.maxStamina}` : "-"} sub={active ? `元气 Block ${exam.block}` : "-"} accent="text-emerald-300" />
          <MetricTile label="指针 / 全力值" value={active ? exam.stanceType || "None" : "-"} sub={active ? `FPP ${exam.fullPowerPoint}` : "-"} accent="text-sky-300" />
          <MetricTile label="预期终分" value={session?.expectedScore != null ? Math.round(session.expectedScore) : "-"}
            sub={session?.stepCount ? `${session.lastElapsedMs.toFixed(1)}ms · ${session.lastRollouts} rollouts` : "等待求解"} accent="text-indigo-300" />
        </div>
        {active && border > 0 && <StatProgressBar label="通关进度" value={exam.score} max={border} badge={`${(exam.score * 100 / border).toFixed(1)}%`} colorClass="bg-gradient-to-r from-rose-500 via-pink-500 to-indigo-500" />}
        {!!exam?.turnTargets?.length && <div className="space-y-2">
          <h4>回合审查流行顺序（当前高亮）</h4>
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
            {active && <span>牌库 {exam.deck.length} · 弃牌 {exam.grave.length} · 除外 {exam.lost.length}</span>}
          </h4>
          {!hand.length ? <p className="rounded-xl border border-dashed border-white/10 py-6 text-center">{active ? "手牌为空或正在抽牌动画中…" : "当前未在考试中"}</p> : (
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
        {!!exam?.drinks?.length && <div className="space-y-2">
          <h4>P 饮料栏</h4>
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
            <Flame className="size-4 text-rose-400" />最近决策：<strong className="mr-auto text-zinc-100">{examAction(action)}</strong>
            {session?.seedLocked && <Badge tone="indigo">{memory}</Badge>}
          </div>
          <p className="break-all font-mono">{source} · {session?.stepCount ?? 0} 步 · 累计 {Math.round(session?.totalComputeMs ?? 0)}ms</p>
        </div>
      </div>
    </Card>
  );
}
