export const rivalLabels = { high: "上位", middle: "中位", low: "下位" };
export type RivalSlot = keyof typeof rivalLabels;

export const planLabels: Record<string, string> = {
  Common: "自由",
  Plan1: "感性",
  Plan2: "理性",
  Plan3: "非凡",
};

export const effectLabels: Record<string, string> = {
  ExamLessonBuff: "集中",
  ExamParameterBuff: "好调",
  ExamReview: "好印象",
  ExamCardPlayAggressive: "干劲",
  ExamFullPower: "全力",
  ExamConcentration: "强气",
  ExamPreservation: "温存",
};

export interface ContestStageDetail {
  stage: number;
  unlockedSlots: number;
  planType: string;
  turn: number;
  vocal: number;
  dance: number;
  visual: number;
}

export interface ContestState {
  revision: string;
  screenState: string;
  remainingChallenges: number;
  rank: number | null;
  rate: number | null;
  ownPower: number;
  allowSameCharacter: boolean;
  rivals: { slot: RivalSlot; name: string; power: number }[];
  stages: number[];
  stageDetails: ContestStageDetail[];
}

export type ChallengeReport = { level: "info" | "success" | "error"; message: string };

export function describeChallenge(value: unknown): ChallengeReport {
  const result = value as {
    ok?: boolean; requiresHandoff?: boolean; reason?: string; skipped?: boolean;
    challenged?: number; wins?: number; remaining?: number;
  } | null;
  const count = result?.challenged;
  const verified = typeof count === "number" && count > 0
    ? `已核实 ${count} 场${typeof result?.wins === "number" ? `（${result.wins} 胜 ${count - result.wins} 负）` : ""}。`
    : "";
  if (result?.ok !== true || result.requiresHandoff) {
    const action = result?.requiresHandoff ? "请手动核对游戏现场" : "请检查运行记录";
    return { level: "error", message: `${verified}自动挑战已停止，${action}：${result?.reason || "无法核实挑战结果"}` };
  }
  if (result.reason === "daily_mission_done") return { level: "info", message: "日常任务已达成，未发起挑战。" };
  if (result.reason === "predictions_disabled") return { level: "info", message: "未允许实验性预测，已跳过挑战。" };
  if (result.reason === "below_min_win_rate") return { level: "info", message: `${verified}没有对手达到最低胜率，已停止挑战。` };
  if (result.skipped || count === 0) {
    return { level: "info", message: result.remaining === 0 ? "今日挑战次数已用完。" : "本次未发起挑战。" };
  }
  if (!verified || typeof result.remaining !== "number") {
    return { level: "error", message: "未取得完整挑战结果，请核对游戏现场。" };
  }
  return { level: "success", message: `${verified}剩余挑战 ${result.remaining} 次。` };
}

export interface ContestResult {
  samples: number;
  rivals: {
    slot: RivalSlot;
    wins: number;
    winRate: number;
    stages: { stage: number; winRate: number }[];
  }[];
}

export interface ContestScoreDistribution {
  mean: number;
  p10: number;
  p50: number;
  p90: number;
}

export interface ContestCardDisplay {
  id: string;
  name: string;
  rarity: string;
  upgradeCount: number;
  customizeCount: number;
}

export interface ContestItemDisplay {
  id: string;
  name: string;
}

export interface ContestFormationMemory {
  memoryId: string;
  characterId: string;
  characterName: string;
  idolCardId: string;
  idolCardName: string;
  rarity: string;
  planType: string;
  examEffectType: string;
  power: number;
  vocal: number;
  dance: number;
  visual: number;
  stamina: number;
  cards: ContestCardDisplay[];
  items: ContestItemDisplay[];
}

export interface ContestFormationSlot {
  position: number;
  status: "baseline" | "unchanged" | "reordered" | "changed";
  changed: boolean;
  main: ContestFormationMemory;
  sub?: ContestFormationMemory;
  power: number;
  examEffectType: string;
  vocal: number;
  dance: number;
  visual: number;
  stamina: number;
  vocalBonusPermil: number;
  danceBonusPermil: number;
  visualBonusPermil: number;
  score: ContestScoreDistribution;
  mean: number;
  baselineMean?: number;
  meanDelta?: number;
}

export interface ContestFormationStage {
  stage: number;
  unlockedSlots: number;
  planType: string;
  turn: number;
  vocal: number;
  dance: number;
  visual: number;
  rawScore: ContestScoreDistribution;
  withBonusScore: ContestScoreDistribution;
  mean: number;
  withBonusMean: number;
  slots: (ContestFormationSlot | null)[];
}

export interface ContestFormation {
  totalMean: number;
  totalWithBonusMean: number;
  power: number;
  changedSlots: number;
  targetWins?: number;
  targetWinRate?: number;
  stages: ContestFormationStage[];
}

export interface ContestRivalComparison {
  slot: RivalSlot;
  name: string;
  power: number;
  earnedRate?: number | null;
  baselineWins: number;
  baselineWinRate: number;
  recommendedWins: number;
  recommendedWinRate: number;
  winRateDelta: number;
  stages: {
    stage: number;
    baselineWinRate: number;
    recommendedWinRate: number;
  }[];
}

export interface ContestOptimizeOptions {
  objective: "season_score" | "rival_win_rate";
  rival?: RivalSlot;
  samples: number;
  pairLimit: number;
  allowInferredStrategy?: boolean;
}

export interface ContestOptimizeProgress {
  phase?: string;
  label?: string;
  done?: number;
  total?: number;
}

export interface ContestOptimizeResult {
  mode: "optimize_formation";
  objective: "season_score" | "rival_win_rate";
  targetRival?: RivalSlot | null;
  masterHash?: string;
  configId?: string;
  improved: boolean;
  seed: number;
  samples: number;
  searchSamples: number;
  refineSamples: number;
  elapsedMs: number;
  inventoryCount: number;
  allowSameCharacter: boolean;
  totalLegalPairs: number;
  screenedPairs: number;
  refinedPairs: number;
  reevaluatedFormations: number;
  strategySource: "native" | "mixed" | "inferred";
  unknownStrategyPairs: number;
  inferredStrategyPairs: number;
  excludedPairs: number;
  baseline: ContestFormation;
  recommended: ContestFormation;
  scoreDelta: number;
  scoreWithBonusDelta: number;
  powerDelta: number;
  changedSlots: number;
  baselineWins?: number;
  baselineWinRate?: number;
  wins?: number;
  winRate?: number;
  rivals: ContestRivalComparison[];
  alternatives: ContestFormation[];
}

export interface ContestApplySlot {
  mainMemoryId: string;
  subMemoryId?: string | null;
}

export interface ContestApplyFormationRequest {
  stages: {
    stage: number;
    slots: (ContestApplySlot | null)[];
  }[];
  expectedConfigId?: string;
  expectedMasterHash?: string;
}

export interface ContestApplyFormationResult {
  ok: boolean;
  applied: boolean;
  alreadyMatched: boolean;
  verified: boolean;
  revision: string;
  screenState: string;
  previousPower: number;
  ownPower: number;
}

export function buildApplyFormationRequest(
  result: ContestOptimizeResult,
  formation: ContestFormation,
): ContestApplyFormationRequest {
  return {
    stages: formation.stages.map((st) => ({
      stage: st.stage,
      slots: st.slots.map((slot) =>
        slot
          ? {
              mainMemoryId: slot.main.memoryId,
              subMemoryId: slot.sub?.memoryId ?? null,
            }
          : null,
      ),
    })),
    expectedConfigId: result.configId || undefined,
    expectedMasterHash: result.masterHash || undefined,
  };
}

export function formatCardLabel(card: ContestCardDisplay): string {
  const plus = card.upgradeCount > 0 ? "+".repeat(card.upgradeCount) : "";
  const custom = card.customizeCount > 0 ? ` 改${card.customizeCount}` : "";
  return `${card.name}${plus}${custom}`;
}

export function formatFormationSummary(result: ContestOptimizeResult): string {
  const lines: string[] = [];
  const objText = result.objective === "rival_win_rate" && result.targetRival
    ? `针对${rivalLabels[result.targetRival]}对手最高胜率`
    : "赛季总分最优";
  lines.push(`【竞技场最优编成】目标：${objText}（独立复评 ${result.samples} 场，种子 ${result.seed}）`);
  lines.push(
    `预计含加成总分：${Math.round(result.baseline.totalWithBonusMean).toLocaleString("zh-CN")} → ${Math.round(result.recommended.totalWithBonusMean).toLocaleString("zh-CN")}（${result.scoreWithBonusDelta >= 0 ? "+" : ""}${Math.round(result.scoreWithBonusDelta).toLocaleString("zh-CN")}）`
  );
  if (
    result.objective === "rival_win_rate" &&
    result.winRate != null &&
    result.baselineWinRate != null
  ) {
    const pct = new Intl.NumberFormat("zh-CN", { style: "percent", maximumFractionDigits: 1 });
    const delta = result.winRate - result.baselineWinRate;
    lines.push(
      `目标胜率：${pct.format(result.baselineWinRate)} → ${pct.format(result.winRate)}（${delta >= 0 ? "+" : ""}${pct.format(delta)}）`
    );
  }
  result.recommended.stages.forEach((stage) => {
    const plan = planLabels[stage.planType] ?? stage.planType;
    const baseStage = result.baseline.stages.find((b) => b.stage === stage.stage);
    lines.push("");
    lines.push(`舞台 ${stage.stage}（${plan} · ${stage.turn}回合 · 预计 ${Math.round(stage.withBonusMean).toLocaleString("zh-CN")}）`);
    stage.slots.forEach((slot, pos) => {
      const baseSlot = baseStage?.slots[pos];
      if (!slot) {
        if (baseSlot) {
          lines.push(`  位置${pos + 1} [清空] 原：[${baseSlot.main.idolCardName}] ${baseSlot.main.characterName}`);
        }
        return;
      }
      const tag = slot.changed ? "[替换]" : slot.status === "reordered" ? "[换位]" : "[保留]";
      const m = slot.main;
      const mainStr = `[${m.idolCardName}] ${m.characterName}（战力 ${m.power} · Vo${m.vocal}/Da${m.dance}/Vi${m.visual}）`;
      const subStr = slot.sub
        ? ` + 副：[${slot.sub.idolCardName}] ${slot.sub.characterName}（战力 ${slot.sub.power} · Vo${slot.sub.vocal}/Da${slot.sub.dance}/Vi${slot.sub.visual}）`
        : " + 无副记忆";
      lines.push(`  位置${slot.position} ${tag} 主：${mainStr}${subStr} | 预计 ${Math.round(slot.mean).toLocaleString("zh-CN")}`);
    });
  });
  return lines.join("\n");
}
