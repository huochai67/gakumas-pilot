export const rivalLabels = { high: "上位", middle: "中位", low: "下位" };
type RivalSlot = keyof typeof rivalLabels;

export interface ContestState {
  revision: string;
  remainingChallenges: number;
  rank: number | null;
  rate: number | null;
  ownPower: number;
  rivals: { slot: RivalSlot; name: string; power: number }[];
  stages: number[];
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
