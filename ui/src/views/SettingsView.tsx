import { useEffect, useRef, useState } from "react";
import { Code2, Network, Rocket, Save, ShieldCheck } from "lucide-react";
import { api, PilotConfig } from "../api";
import { Card, CardHeader, SwitchRow } from "../components/ui";

interface SettingsViewProps {
  config: PilotConfig | null;
  onChangeConfig: (cfg: PilotConfig) => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

const input = "min-w-0 w-full rounded-lg border border-white/10 bg-black/25 px-3 py-2 font-mono text-xs text-zinc-100 focus:border-rose-400";
const label = "block min-w-0 space-y-1.5 text-xs text-zinc-300";

export function SettingsView({ config, onChangeConfig, notify }: SettingsViewProps) {
  const [draft, setDraft] = useState<PilotConfig | null>(null);
  const [saving, setSaving] = useState(false);
  const form = useRef<HTMLFormElement>(null);
  const dirty = draft !== null && JSON.stringify(draft) !== JSON.stringify(config);

  useEffect(() => {
    function saveShortcut(e: KeyboardEvent) {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        if (dirty && !saving) form.current?.requestSubmit();
      }
    }
    window.addEventListener("keydown", saveShortcut);
    return () => window.removeEventListener("keydown", saveShortcut);
  }, [dirty, saving]);

  if (!config) {
    return <div className="py-16 text-center text-sm text-zinc-400">正在加载设置…</div>;
  }

  const current = draft ?? config;
  const { safety, schedule } = current;
  const updateSafety = (change: Partial<PilotConfig["safety"]>) =>
    setDraft({ ...current, safety: { ...safety, ...change } });
  const updateSchedule = (change: Partial<PilotConfig["schedule"]>) =>
    setDraft({ ...current, schedule: { ...schedule, ...change } });

  async function save() {
    if (!dirty || saving) return;
    setSaving(true);
    try {
      await api.saveConfig(current);
      onChangeConfig(current);
      setDraft(null);
      notify("设置已保存", "success");
    } catch (e) {
      notify("保存失败，" + e, "error");
    } finally {
      setSaving(false);
    }
  }

  return (
    <form ref={form} data-unsaved={dirty || undefined} className="mx-auto max-w-5xl"
      onSubmit={(e) => { e.preventDefault(); void save(); }}>
      <fieldset disabled={saving} className="grid min-w-0 items-start gap-4 md:grid-cols-2">
        <div className="min-w-0 space-y-4">
          <Card>
            <CardHeader title="操作保护" icon={<ShieldCheck className="size-4 text-emerald-400" />} />
            <div className="divide-y divide-white/[0.06] px-5 py-2">
              <SwitchRow
                label="拦截星石消费"
                description="包括付费和免费星石，零价礼包仍可领取。"
                checked={safety.block_jewel_spend}
                onChange={(v) => updateSafety({ block_jewel_spend: v })}
              />
              <SwitchRow
                label="拦截放弃培育、删除等不可逆操作"
                checked={safety.block_destructive}
                onChange={(v) => updateSafety({ block_destructive: v })}
              />
              <label className="flex items-center justify-between gap-4 py-2.5 text-[13px] text-zinc-200">
                通信出错时最多重试（次）
                <input type="number" required min={0} max={10}
                  value={Number.isFinite(safety.max_error_sheet_retries) ? safety.max_error_sheet_retries : ""}
                  onChange={(e) => updateSafety({ max_error_sheet_retries: e.target.valueAsNumber })}
                  className={input + " max-w-20"} />
              </label>
            </div>
          </Card>

          <Card>
            <CardHeader title="开发工具" icon={<Code2 className="size-4 text-indigo-300" />} />
            <div className="px-5 py-2">
              <SwitchRow
                label="开发者模式"
                description="显示 Lua 编辑器、游戏检查器和源码入口。"
                checked={current.developer_mode}
                onChange={(v) => setDraft({ ...current, developer_mode: v })}
              />
            </div>
          </Card>
        </div>

        <div className="min-w-0 space-y-4">
          <Card>
            <CardHeader title="启动与定时" icon={<Rocket className="size-4 text-rose-400" />} />
            <div className="space-y-4 px-5 py-4">
              <label className={label}>
                <span>游戏启动程序或批处理文件</span>
                <input value={current.launch.executable ?? ""}
                  onChange={(e) => setDraft({ ...current, launch: { ...current.launch, executable: e.target.value } })}
                  placeholder="例如 E:\DMM\gakumas\gakumas.exe" className={input} />
              </label>
              <div className="border-t border-white/[0.06]">
                <SwitchRow label="每日定时运行"
                  description="到点时需已连接游戏，且没有其他任务在运行。"
                  checked={schedule.enabled}
                  onChange={(v) => updateSchedule({ enabled: v })} />
                {schedule.enabled && (
                  <div className="mt-2 grid grid-cols-[auto_1fr] gap-3">
                    <label className={label}>
                      <span>本地时间</span>
                      <input type="time" required value={schedule.daily_time}
                        onChange={(e) => updateSchedule({ daily_time: e.target.value })} className={input} />
                    </label>
                    <label className={label}>
                      <span>脚本路径</span>
                      <input required pattern=".*\S.*" value={schedule.script}
                        onChange={(e) => updateSchedule({ script: e.target.value })} className={input} />
                    </label>
                  </div>
                )}
              </div>
            </div>
          </Card>

          <Card>
            <CardHeader title="连接地址" icon={<Network className="size-4 text-sky-400" />} />
            <div className="grid grid-cols-1 gap-4 px-5 py-4 xl:grid-cols-2">
              <label className={label}>
                <span>游戏桥</span>
                <input required value={current.bridge_addr} className={input}
                  onChange={(e) => setDraft({ ...current, bridge_addr: e.target.value })} />
              </label>
              <label className={label}>
                <span>CLI 控制端口</span>
                <input required value={current.control_addr} className={input}
                  onChange={(e) => setDraft({ ...current, control_addr: e.target.value })} />
              </label>
            </div>
          </Card>
        </div>
      </fieldset>

      <div className="sticky bottom-0 mt-4 flex items-center justify-between gap-3 rounded-xl border border-white/[0.08] bg-[#11151f]/95 px-4 py-3 text-xs backdrop-blur">
        <span className="text-zinc-400">开发者模式保存后立即生效，其他设置需退出并重启 Pilot。</span>
        <div className="flex shrink-0 items-center gap-3">
          {dirty && <button type="button" disabled={saving} onClick={() => setDraft(null)}
            className="rounded-lg px-2 py-2 text-zinc-300 hover:bg-white/[0.06]">撤销更改</button>}
          <button type="submit" disabled={!dirty || saving} title="保存设置 (Ctrl+S)"
            className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-4 py-2 font-semibold text-white hover:bg-rose-500 disabled:opacity-40">
            <Save className="size-3.5" /> {saving ? "保存中…" : "保存设置"}
          </button>
        </div>
      </div>
    </form>
  );
}
