import type { LuaRunOutput, ScriptManifest } from "./api";
import type { ToastLevel } from "./components/ui";

export interface TaskResult {
  level: ToastLevel;
  message: string;
  output?: LuaRunOutput;
  error?: string;
}

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" ? value as Record<string, unknown> : {};
}

// A step can return normally without verifying its game action.
function needsReview(id: string, value: Record<string, unknown>) {
  return value.ok === false || value.requiresHandoff === true || value.status === "requested"
    || (id === "daily.activity_fee" && value.collected === false)
    || (id === "daily.support" && value.upgraded === false)
    || (id === "daily.gifts" && value.received === 0 && !!value.detail)
    || (id === "daily.missions" && (Number(value.dailyAfter) > 0 || Number(value.weeklyAfter) > 0));
}

export function describeTask(task: ScriptManifest | undefined, output: LuaRunOutput): TaskResult {
  const name = task?.name || output.script;
  const result = record(output.result);
  const report = (level: ToastLevel, message: string): TaskResult => ({ level, message, output });
  if (task?.id === "daily.run_all") {
    const options = task.configSchema.find(field => field.key === "enabledSteps")?.options;
    const problems: string[] = [];
    let ran = 0, skipped = 0;
    for (const [id, value] of Object.entries(result)) {
      const step = record(value);
      const detail = record(step.result);
      if (step.ok === false || needsReview(id, detail)) {
        problems.push(id === "returnHome" ? "返回主页" : options?.find(o => o.value === id)?.label ?? id);
      } else if (step.ok === true) {
        if (detail.skipped === true) skipped++;
        else ran++;
      }
    }
    if (problems.length) return report("error", `请核对${problems.join("、")}的结果`);
    if (ran + skipped && !needsReview(task.id, result)) {
      return report("info", `${name}执行 ${ran} 项${skipped ? `，跳过 ${skipped} 项` : ""}`);
    }
  }
  if (needsReview(task?.id ?? "", result)) return report("error", `${name}未完成，请核对游戏画面`);
  if (result.status === "disabled") return report("info", `请先在脚本配置中启用「${name}」`);
  if (result.status === "retired") return report("info", "已弃考并返回楼层列表，今天不再挑战该层");
  if (result.skipped === true) return report("info", `已跳过「${name}」`);
  return report("info", `${name}运行结束`);
}
