import { CalendarClock, Code2, Network, Rocket, Save, ShieldCheck } from "lucide-react";
import { api, PilotConfig } from "../api";
import { Badge, Card, CardHeader, SwitchRow } from "../components/ui";

interface SettingsViewProps {
  config: PilotConfig | null;
  onChangeConfig: (cfg: PilotConfig) => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

export function SettingsView({ config, onChangeConfig, notify }: SettingsViewProps) {
  if (!config) {
    return (
      <div className="py-16 text-center text-xs text-zinc-500">正在加载 pilot.toml 配置…</div>
    );
  }

  const handleSave = async () => {
    try {
      await api.saveConfig(config);
      notify("配置已保存至 pilot.toml（端口修改需重启生效）", "success");
    } catch (e) {
      notify(`保存失败: ${e}`, "error");
    }
  };

  return (
    <div className="mx-auto max-w-3xl space-y-5">
      {/* Safety Guard Card */}
      <Card>
        <CardHeader
          title="Rust 不可绕过安全护栏 (SafetyGuard)"
          subtitle="所有 Lua 脚本与 CLI 写入请求均强制经过核心层拦截校验"
          icon={<ShieldCheck className="h-4 w-4 text-emerald-400" />}
          action={<Badge tone="emerald">核心硬拦截</Badge>}
        />
        <div className="divide-y divide-white/[0.06] px-5 py-2">
          <SwitchRow
            label="拦截所有钻石消耗"
            description="阻止任何可能消费付费/免费星石的商店或抽卡请求（0 钻石免费礼包自动放行）"
            checked={config.safety.block_jewel_spend}
            onChange={(v) =>
              onChangeConfig({ ...config, safety: { ...config.safety, block_jewel_spend: v } })
            }
          />
          <SwitchRow
            label="拦截破坏性操作（放弃培育 / 破弃）"
            description="硬拦截 retire、abandon、delete 等不可逆状态变更"
            checked={config.safety.block_destructive}
            onChange={(v) =>
              onChangeConfig({ ...config, safety: { ...config.safety, block_destructive: v } })
            }
          />
          <SwitchRow
            label="遇到未读剧情暂停人工接管"
            description="触发 Handoff 时自动唤起主窗口并等待确认后继续"
            checked={config.safety.handoff_on_unread_story}
            onChange={(v) =>
              onChangeConfig({
                ...config,
                safety: { ...config.safety, handoff_on_unread_story: v },
              })
            }
          />
          <SwitchRow
            label="遇到未知阻断弹窗暂停接管"
            description="防止脚本在未知模态框下盲点导致误操作"
            checked={config.safety.handoff_on_unknown_modal}
            onChange={(v) =>
              onChangeConfig({
                ...config,
                safety: { ...config.safety, handoff_on_unknown_modal: v },
              })
            }
          />
        </div>
      </Card>

      {/* Network & Endpoints */}
      <Card>
        <CardHeader
          title="通信端口与数据路径"
          subtitle="本地环回 TCP 桥接与 CLI 自动附着控制口"
          icon={<Network className="h-4 w-4 text-sky-400" />}
        />
        <div className="grid grid-cols-1 gap-4 p-5 sm:grid-cols-2">
          <label className="space-y-1.5 text-xs">
            <span className="font-medium text-zinc-300">游戏桥 TCP 地址</span>
            <input
              value={config.bridge_addr}
              onChange={(e) => onChangeConfig({ ...config, bridge_addr: e.target.value })}
              className="w-full rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 font-mono text-zinc-100 outline-none focus:border-rose-500/50"
            />
          </label>
          <label className="space-y-1.5 text-xs">
            <span className="font-medium text-zinc-300">CLI 本地控制口</span>
            <input
              value={config.control_addr}
              onChange={(e) => onChangeConfig({ ...config, control_addr: e.target.value })}
              className="w-full rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 font-mono text-zinc-100 outline-none focus:border-rose-500/50"
            />
          </label>
          <label className="space-y-1.5 text-xs">
            <span className="font-medium text-zinc-300">ErrorSheet 最大自动重试次数</span>
            <input
              type="number"
              min={0}
              max={10}
              value={config.safety.max_error_sheet_retries}
              onChange={(e) =>
                onChangeConfig({
                  ...config,
                  safety: {
                    ...config.safety,
                    max_error_sheet_retries: Number(e.target.value) || 0,
                  },
                })
              }
              className="w-full rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 font-mono text-zinc-100 outline-none focus:border-rose-500/50"
            />
          </label>
          <label className="space-y-1.5 text-xs">
            <span className="font-medium text-zinc-300">Loading 看门狗超时 (秒)</span>
            <input
              type="number"
              min={10}
              max={180}
              value={config.safety.loading_stall_secs}
              onChange={(e) =>
                onChangeConfig({
                  ...config,
                  safety: {
                    ...config.safety,
                    loading_stall_secs: Number(e.target.value) || 45,
                  },
                })
              }
              className="w-full rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 font-mono text-zinc-100 outline-none focus:border-rose-500/50"
            />
          </label>
        </div>
      </Card>

      {/* Launcher & Daily Schedule */}
      <Card>
        <CardHeader
          title="游戏一键启动与每日定时"
          subtitle="仅保存本地可执行路径，绝不存储任何账号凭证"
          icon={<Rocket className="h-4 w-4 text-rose-400" />}
        />
        <div className="space-y-4 p-5">
          <label className="block space-y-1.5 text-xs">
            <span className="font-medium text-zinc-300">启动程序或批处理路径</span>
            <input
              value={config.launch.executable ?? ""}
              onChange={(e) =>
                onChangeConfig({
                  ...config,
                  launch: { ...config.launch, executable: e.target.value },
                })
              }
              placeholder="例如 E:\DMM\gakumas\gakumas.exe 或自定义启动脚本路径"
              className="w-full rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 font-mono text-zinc-100 outline-none focus:border-rose-500/50"
            />
          </label>

          <div className="border-t border-white/[0.06] pt-3">
            <SwitchRow
              label="启用每日定时自动执行"
              description="最小化到系统托盘后，在每日指定时间自动连接并执行下方脚本"
              checked={config.schedule.enabled}
              onChange={(v) =>
                onChangeConfig({ ...config, schedule: { ...config.schedule, enabled: v } })
              }
            />
            <div className="mt-2 grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className="space-y-1 text-xs">
                <span className="flex items-center gap-1.5 text-zinc-400">
                  <CalendarClock className="h-3.5 w-3.5" /> 触发时间 (HH:MM)
                </span>
                <input
                  value={config.schedule.daily_time}
                  onChange={(e) =>
                    onChangeConfig({
                      ...config,
                      schedule: { ...config.schedule, daily_time: e.target.value },
                    })
                  }
                  className="w-full rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 font-mono text-zinc-100 outline-none focus:border-rose-500/50"
                />
              </label>
              <label className="space-y-1 text-xs">
                <span className="text-zinc-400">定时执行脚本</span>
                <input
                  value={config.schedule.script}
                  onChange={(e) =>
                    onChangeConfig({
                      ...config,
                      schedule: { ...config.schedule, script: e.target.value },
                    })
                  }
                  className="w-full rounded-xl border border-white/[0.09] bg-black/35 px-3 py-2 font-mono text-zinc-100 outline-none focus:border-rose-500/50"
                />
              </label>
            </div>
          </div>
        </div>
      </Card>

      {/* Developer Options */}
      <Card>
        <CardHeader
          title="界面与开发者选项"
          subtitle="控制高级调试视图的显示状态"
          icon={<Code2 className="h-4 w-4 text-indigo-400" />}
        />
        <div className="px-5 py-2">
          <SwitchRow
            label="启用开发者选项"
            description="关闭时隐藏左侧栏「Lua 策略台」与「事件 & 原语」调试面板以及脚本源码跳转入口"
            checked={Boolean(config.developer_mode)}
            onChange={(v) => onChangeConfig({ ...config, developer_mode: v })}
          />
        </div>
      </Card>

      <div className="flex justify-end pb-4">
        <button
          onClick={handleSave}
          className="inline-flex items-center gap-2 rounded-xl bg-gradient-to-r from-rose-600 to-pink-600 px-5 py-2.5 text-xs font-semibold text-white shadow-lg shadow-rose-950/50 hover:from-rose-500 hover:to-pink-500"
        >
          <Save className="h-4 w-4" /> 保存全部配置
        </button>
      </div>
    </div>
  );
}
