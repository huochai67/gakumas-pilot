import { useMemo, useRef, useState } from "react";
import { Loader2, Save, Square, Swords } from "lucide-react";
import { api, type ConfigFieldSchema, type TaskViewProps } from "../api";
import type { ChallengeReport } from "../contest";
import { Card, CardHeader } from "../components/ui";

type Props = Pick<TaskViewProps, "manifest" | "connected" | "busy" | "notify"> & {
  initial: Record<string, unknown>;
  samples?: number;
  remaining?: number;
  challenge?: ChallengeReport | "running";
  onRun: (args: Record<string, unknown>) => Promise<void>;
  onStop: () => Promise<void>;
};

const field = "mt-1.5 block w-full rounded-lg border border-white/10 bg-[#0b0e15] px-3 py-2 text-zinc-100 outline-none focus:border-amber-400/60";
const button = "inline-flex items-center justify-center gap-1.5 rounded-lg border px-3 py-2 font-medium disabled:cursor-not-allowed disabled:opacity-40";
const secondary = `${button} border-white/10 bg-white/[0.04] text-zinc-200 hover:bg-white/[0.08]`;
const action = `${button} border-amber-400/25 bg-amber-500/10 text-amber-200 hover:bg-amber-500/20`;

function inRange(value: unknown, field: ConfigFieldSchema) {
  return typeof value === "number" && Number.isInteger(value) &&
    (field.min == null || value >= field.min) && (field.max == null || value <= field.max);
}

export function ContestChallenge({ manifest, initial, samples, remaining, connected, busy, challenge, notify, onRun, onStop }: Props) {
  const [draft, setDraft] = useState(initial);
  const [saving, setSaving] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const fields = useMemo(() => Object.fromEntries(manifest.configSchema.map((f) => [f.key, f])), [manifest]);
  const { rivalPolicy, maxMatches, onlyForMission, allowExperimentalPredictions, minWinRatePercent, simulationSamples } = fields;
  if (!rivalPolicy || !maxMatches || !onlyForMission || !allowExperimentalPredictions || !minWinRatePercent || !simulationSamples) {
    return <Card className="p-5 text-amber-200">竞技场脚本缺少挑战策略配置，请检查脚本版本。</Card>;
  }

  const selected = rivalPolicy.options.find((option) => option.value === draft.rivalPolicy);
  const threshold = draft.rivalPolicy === "max_reward_above_threshold";
  const prediction = threshold || draft.rivalPolicy === "max_win_rate" || draft.rivalPolicy === "max_expected_points";
  const sampleValid = inRange(samples, simulationSamples);
  const invalid = !selected ? "请选择对手策略。"
    : !inRange(draft.maxMatches, maxMatches) ? `挑战上限须为 ${maxMatches.min} 至 ${maxMatches.max} 的整数。`
    : threshold && !inRange(draft.minWinRatePercent, minWinRatePercent) ? `最低胜率须为 ${minWinRatePercent.min} 至 ${minWinRatePercent.max} 的整数。`
    : prediction && !sampleValid ? `按预测挑战时，每位对手须模拟 ${simulationSamples.min} 至 ${simulationSamples.max} 场。` : "";
  const locked = busy || saving;
  const canStart = connected && !locked && !invalid && remaining !== 0 && (!prediction || draft.allowExperimentalPredictions === true);
  const limit = draft.maxMatches === 0 ? "全部剩余次数" : `最多 ${draft.maxMatches} 场`;

  async function save() {
    setSaving(true);
    try {
      await api.saveScriptConfig(manifest.configNamespace, { ...draft, simulationSamples: samples });
      notify("已保存竞技场日常策略", "success");
    } catch (e) {
      notify(`保存挑战策略失败：${e}`, "error");
    } finally {
      setSaving(false);
    }
  }

  function confirm() {
    dialog.current?.close();
    if (!canStart) return;
    void onRun({ ...draft, ...(prediction && { simulationSamples: samples }) });
  }

  return (
    <Card>
      <CardHeader title="自动挑战" icon={<Swords className="h-4 w-4 text-amber-300" />}
        subtitle="实战会消耗挑战次数。修改仅用于本次，保存后应用于日常。"
        action={challenge === "running" ? (
          <button className={action} onClick={onStop}><Square className="h-3 w-3" />停止挑战</button>
        ) : (
          <>
            <button className={secondary} disabled={locked || !!invalid || !sampleValid} onClick={save}
              title={sampleValid ? "包括上方模拟场次" : `日常策略的模拟场次至少为 ${simulationSamples.min}`}>
              <Save className="h-3.5 w-3.5" />{saving ? "正在保存…" : "保存为日常策略"}
            </button>
            <button className={action} disabled={!canStart} onClick={() => dialog.current?.showModal()}>
              <Swords className="h-3.5 w-3.5" />{remaining === 0 ? "挑战次数已用完" : "开始自动挑战"}
            </button>
          </>
        )} />
      <div className="space-y-3 px-5 py-4">
        <fieldset disabled={locked} className="flex flex-wrap items-end gap-x-5 gap-y-3 text-zinc-400 disabled:opacity-60">
          <label className="min-w-52 flex-1">{rivalPolicy.label}
            <select className={field} value={String(draft.rivalPolicy)} onChange={(e) => setDraft({
              ...draft, rivalPolicy: e.target.value,
              minWinRatePercent: inRange(draft.minWinRatePercent, minWinRatePercent) ? draft.minWinRatePercent : initial.minWinRatePercent,
            })}>
              {!selected && <option value={String(draft.rivalPolicy)} disabled>未知策略</option>}
              {rivalPolicy.options.map((opt) => <option key={opt.value} value={opt.value}>{opt.label}</option>)}
            </select>
          </label>
          <label>挑战上限（0 为全部剩余）
            <input className={field} type="number" min={maxMatches.min ?? undefined} max={maxMatches.max ?? undefined}
              value={String(draft.maxMatches)} onChange={(e) => setDraft({ ...draft, maxMatches: e.target.value === "" ? "" : e.target.valueAsNumber })} />
          </label>
          {threshold && <label className="w-32">{minWinRatePercent.label}
            <input className={field} type="number" min={minWinRatePercent.min ?? undefined} max={minWinRatePercent.max ?? undefined}
              value={String(draft.minWinRatePercent)} onChange={(e) => setDraft({ ...draft, minWinRatePercent: e.target.value === "" ? "" : e.target.valueAsNumber })} />
          </label>}
          <label className="flex items-center gap-2 py-2.5 text-zinc-200">
            <input type="checkbox" className="accent-rose-500" checked={draft.onlyForMission === true}
              onChange={(e) => setDraft({ ...draft, onlyForMission: e.target.checked })} />{onlyForMission.label}
          </label>
          {prediction && <div className="w-full space-y-1.5 border-t border-white/[0.06] pt-3">
            <label className="flex items-center gap-2 text-amber-200">
              <input type="checkbox" className="accent-amber-400" checked={draft.allowExperimentalPredictions === true}
                onChange={(e) => setDraft({ ...draft, allowExperimentalPredictions: e.target.checked })} />{allowExperimentalPredictions.label}
            </label>
            <p>每场按上方模拟场次重新估算，不沿用胜率表。{allowExperimentalPredictions.description}</p>
          </div>}
        </fieldset>
        {invalid && <p role="alert" className="text-amber-200">{invalid}</p>}
        {challenge === "running" ? (
          <p role="status" className="flex items-center gap-2 text-sky-200"><Loader2 className="h-4 w-4 animate-spin" />正在自动挑战并核对结算…</p>
        ) : challenge && (
          <p role={challenge.level === "error" ? "alert" : "status"} className={`break-words ${challenge.level === "error" ? "text-rose-300" : challenge.level === "success" ? "text-emerald-300" : "text-sky-200"}`}>
            上次挑战：{challenge.message}
          </p>
        )}
      </div>
      <dialog ref={dialog} aria-labelledby="confirm-contest" className="m-auto w-[26rem] space-y-4 rounded-2xl border border-white/10 bg-[#141926] p-5 text-xs text-zinc-200 shadow-xl backdrop:bg-black/65">
        <h3 id="confirm-contest" className="text-sm font-semibold">确认开始自动挑战？</h3>
        <div className="space-y-2">
          <p>{selected?.label} · {limit}</p>
          {draft.onlyForMission === true && <p>{onlyForMission.label}</p>}
          {prediction && <p>每位对手重新模拟 {samples} 场{threshold && `，最低胜率 ${draft.minWinRatePercent}%`}</p>}
          <p className="text-amber-200">将进入竞技场，按每场最新阵容选人并消耗游戏内挑战次数。</p>
        </div>
        <div className="flex justify-end gap-2">
          <button className={secondary} onClick={() => dialog.current?.close()}>取消</button>
          <button className={action} disabled={!canStart} onClick={confirm}>确认挑战</button>
        </div>
      </dialog>
    </Card>
  );
}
