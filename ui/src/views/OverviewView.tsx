import { useState } from "react";
import {
  Camera,
  CheckCircle2,
  Coins,
  Database,
  Download,
  Gift,
  HeartHandshake,
  Play,
  RefreshCw,
  Shield,
  ShoppingBag,
  SlidersHorizontal,
  Sparkles,
  Swords,
  Terminal,
  Ticket,
  TrendingUp,
  Briefcase,
  X,
} from "lucide-react";
import {
  api,
  LuaRunOutput,
  RunStatusDto,
  ScreenshotDto,
  ScriptEntry,
  ScriptManifest,
} from "../api";
import { Badge, Card, CardHeader, MetricTile } from "../components/ui";

interface OverviewViewProps {
  status: RunStatusDto | null;
  scripts: ScriptEntry[];
  manifests: ScriptManifest[];
  busy: boolean;
  luaOutput: LuaRunOutput | null;
  onRefresh: () => Promise<void>;
  onRunScript: (relPath: string, args?: unknown) => Promise<void>;
  onOpenLua?: (relPath: string) => void;
  onOpenConfig: (relPath: string) => void;
  onOpenExtension: (relPath: string) => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
}

const DAILY_META: Record<
  string,
  { title: string; desc: string; icon: React.ReactNode; accent: string }
> = {
  "daily/run_all.lua": {
    title: "全套日常闭环",
    desc: "按 KAA 顺序一键跑完所有每日必做",
    icon: <Sparkles className="h-4 w-4" />,
    accent: "text-rose-300 bg-rose-500/15 border-rose-500/25",
  },
  "daily/activity_fee.lua": {
    title: "收取活动费",
    desc: "领取主页累积活动费",
    icon: <Coins className="h-4 w-4" />,
    accent: "text-amber-300 bg-amber-500/15 border-amber-500/25",
  },
  "daily/work.lua": {
    title: "お仕事外出",
    desc: "收取并重新派遣每日外出",
    icon: <Briefcase className="h-4 w-4" />,
    accent: "text-sky-300 bg-sky-500/15 border-sky-500/25",
  },
  "daily/gifts.lua": {
    title: "领取礼物箱",
    desc: "一键收取邮件/礼物奖励",
    icon: <Gift className="h-4 w-4" />,
    accent: "text-pink-300 bg-pink-500/15 border-pink-500/25",
  },
  "daily/shop.lua": {
    title: "日常商店采购",
    desc: "金币/AP 兑换笔记与免费周礼包",
    icon: <ShoppingBag className="h-4 w-4" />,
    accent: "text-emerald-300 bg-emerald-500/15 border-emerald-500/25",
  },
  "daily/contest.lua": {
    title: "竞技场 PvP",
    desc: "自动编队挑战对手并跳过战斗",
    icon: <Swords className="h-4 w-4" />,
    accent: "text-violet-300 bg-violet-500/15 border-violet-500/25",
  },
  "daily/club.lua": {
    title: "社团每日",
    desc: "收笔记、发新请求、捐赠成员",
    icon: <HeartHandshake className="h-4 w-4" />,
    accent: "text-teal-300 bg-teal-500/15 border-teal-500/25",
  },
  "daily/capsule.lua": {
    title: "硬币扭蛋",
    desc: "抽取友情 / 感性 / 逻辑 / 异常扭蛋",
    icon: <Ticket className="h-4 w-4" />,
    accent: "text-indigo-300 bg-indigo-500/15 border-indigo-500/25",
  },
  "daily/support.lua": {
    title: "支援卡升级",
    desc: "升级最低等级支援卡完成日常",
    icon: <TrendingUp className="h-4 w-4" />,
    accent: "text-orange-300 bg-orange-500/15 border-orange-500/25",
  },
  "daily/missions.lua": {
    title: "领取每日/周任务",
    desc: "收取已达成的日常与周常奖励",
    icon: <CheckCircle2 className="h-4 w-4" />,
    accent: "text-lime-300 bg-lime-500/15 border-lime-500/25",
  },
};

function resolveDailyMeta(relPath: string) {
  if (DAILY_META[relPath]) return DAILY_META[relPath];
  const lower = relPath.toLowerCase();
  for (const [k, v] of Object.entries(DAILY_META)) {
    const key = k.replace("daily/", "").replace(".lua", "");
    if (lower.includes(key)) return v;
  }
  const base = relPath.split("/").pop()?.replace(".lua", "") || relPath;
  return {
    title: base,
    desc: relPath,
    icon: <Play className="h-4 w-4" />,
    accent: "text-zinc-300 bg-white/[0.06] border-white/10",
  };
}

export function OverviewView({
  status,
  scripts,
  manifests,
  busy,
  luaOutput,
  onRefresh,
  onRunScript,
  onOpenLua,
  onOpenConfig,
  onOpenExtension,
  notify,
}: OverviewViewProps) {
  const [screenshot, setScreenshot] = useState<ScreenshotDto | null>(null);
  const [zoomed, setZoomed] = useState(false);
  const [capturing, setCapturing] = useState(false);
  const [syncing, setSyncing] = useState(false);

  const dailyScripts = scripts
    .filter((s) => s.category === "daily" && !s.relPath.endsWith("run_all.lua"))
    .sort((a, b) => a.relPath.localeCompare(b.relPath));

  const handleCapture = async () => {
    if (!status?.connected) {
      notify("请先连接游戏桥后再截图", "error");
      return;
    }
    setCapturing(true);
    try {
      const shot = await api.captureScreenshot();
      setScreenshot(shot);
      notify(`已捕获游戏画面 (${shot.width}×${shot.height})`, "success");
    } catch (e) {
      notify(`截图失败: ${e}`, "error");
    } finally {
      setCapturing(false);
    }
  };

  const handleSyncMaster = async () => {
    setSyncing(true);
    try {
      await api.syncMasterPack(false);
      await onRefresh();
      notify(".gkmp MasterPack 同步完成", "success");
    } catch (e) {
      notify(`同步失败: ${e}`, "error");
    } finally {
      setSyncing(false);
    }
  };

  const handleExport = async () => {
    try {
      const p = await api.exportBundle();
      notify(`排障包已导出至: ${p}`, "success");
    } catch (e) {
      notify(`导出失败: ${e}`, "error");
    }
  };

  return (
    <div className="space-y-5">
      {/* Hero Control Banner */}
      <div className="relative overflow-hidden rounded-2xl border border-white/[0.08] bg-gradient-to-br from-[#191524] via-[#121622] to-[#0f131d] p-5 shadow-xl">
        <div className="pointer-events-none absolute -right-12 -top-12 h-44 w-44 rounded-full bg-rose-500/15 blur-3xl" />
        <div className="pointer-events-none absolute -bottom-16 left-1/3 h-40 w-40 rounded-full bg-indigo-500/10 blur-3xl" />

        <div className="relative flex flex-wrap items-center justify-between gap-4">
          <div>
            <div className="flex items-center gap-2.5">
              <h2 className="text-lg font-bold tracking-tight text-white">
                0-LLM 自动化控制台
              </h2>
              <Badge tone="rose">Open-GNRPA</Badge>
              <Badge tone="emerald" dot>
                安全护栏已启用
              </Badge>
            </div>
            <p className="mt-1 text-xs text-zinc-400">
              进程内 BepInEx 桥接直读内存状态 · Lua 5.4 策略热重载 · 全信息 Rust 考试求解引擎
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              disabled={busy || !status?.connected}
              onClick={() => onRunScript("daily/run_all.lua")}
              className="inline-flex items-center gap-2 rounded-xl bg-gradient-to-r from-rose-600 to-pink-600 px-4 py-2.5 text-xs font-semibold text-white shadow-lg shadow-rose-950/50 transition hover:from-rose-500 hover:to-pink-500 disabled:opacity-40"
            >
              <Play className="h-3.5 w-3.5 fill-current" />
              一键运行全套日常
            </button>
            <button
              disabled={busy || !status?.connected}
              onClick={() => onRunScript("produce/run_produce.lua")}
              className="inline-flex items-center gap-2 rounded-xl border border-indigo-400/30 bg-indigo-500/15 px-4 py-2.5 text-xs font-semibold text-indigo-200 transition hover:bg-indigo-500/25 disabled:opacity-40"
            >
              <Sparkles className="h-3.5 w-3.5" />
              启动培育闭环
            </button>
          </div>
        </div>

        {/* Live Telemetry Metric Strip */}
        <div className="relative mt-5 grid grid-cols-2 gap-3 sm:grid-cols-4">
          <MetricTile
            label="当前画面"
            value={status?.state.screen || "未连接"}
            sub={status?.state.screenState || "等待桥接快照"}
            accent={status?.connected ? "text-emerald-300" : "text-zinc-400"}
          />
          <MetricTile
            label="当前玩家"
            value={status?.state.userName || "-"}
            sub={status?.state.userId ? `ID ${status.state.userId.slice(0, 8)}…` : "未登录"}
          />
          <MetricTile
            label="顶层弹窗 / 加载"
            value={status?.state.layersActive ? status.state.topLayer || "Modal" : "无遮挡"}
            sub={
              status?.state.errorSheetActive
                ? "⚠ ErrorSheet 激活"
                : status?.state.loading
                  ? "加载动画中…"
                  : `Frame #${status?.state.frameCount ?? 0}`
            }
            accent={
              status?.state.errorSheetActive
                ? "text-rose-400"
                : status?.state.layersActive
                  ? "text-amber-300"
                  : "text-zinc-100"
            }
          />
          <MetricTile
            label="MasterPack (.gkmp)"
            value={status?.masterLoaded ? "已就绪" : "未加载"}
            sub={
              status?.masterHash
                ? `SHA ${status.masterHash.slice(0, 10)}…`
                : "点击下方同步内存数据"
            }
            accent={status?.masterLoaded ? "text-sky-300" : "text-amber-300"}
          />
        </div>
      </div>

      {/* Main 12-col Content */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Daily Modules Grid */}
        <Card className="xl:col-span-8">
          <CardHeader
            title="日常自动化模块"
            subtitle="单步执行任意日常脚本，或在 Lua 策略台实时热修改"
            icon={<Sparkles className="h-4 w-4 text-rose-400" />}
            action={
              <button
                onClick={onRefresh}
                className="inline-flex items-center gap-1 rounded-lg border border-white/[0.08] bg-white/[0.03] px-2.5 py-1 text-[11px] text-zinc-300 hover:bg-white/[0.08]"
              >
                <RefreshCw className="h-3 w-3" /> 刷新
              </button>
            }
          />
          <div className="p-4">
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
              {dailyScripts.map((sc) => {
                const meta = resolveDailyMeta(sc.relPath);
                const mf = manifests.find((m) => m.relPath === sc.relPath);
                const hasPanel = Boolean(mf?.ui);
                const hasConfig = Boolean(mf && mf.configSchema.length > 0);
                return (
                  <div
                    key={sc.relPath}
                    className="group flex flex-col justify-between rounded-xl border border-white/[0.07] bg-white/[0.02] p-3 transition hover:border-rose-500/35 hover:bg-white/[0.045]"
                  >
                    <div className="flex items-start gap-2.5">
                      <div
                        className={`flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border ${meta.accent}`}
                      >
                        {meta.icon}
                      </div>
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-xs font-semibold text-zinc-100">
                          {meta.title}
                        </div>
                        <div className="mt-0.5 line-clamp-1 text-[11px] text-zinc-400">
                          {meta.desc}
                        </div>
                      </div>
                      {(hasPanel || hasConfig) && (
                        <button
                          onClick={() =>
                            hasPanel
                              ? onOpenExtension(sc.relPath)
                              : onOpenConfig(sc.relPath)
                          }
                          title={hasPanel ? "打开脚本独立面板" : "配置脚本策略"}
                          className="rounded-lg border border-white/[0.08] bg-white/[0.03] p-1.5 text-zinc-400 transition hover:border-rose-500/40 hover:bg-rose-500/15 hover:text-rose-200"
                        >
                          <SlidersHorizontal className="h-3 w-3" />
                        </button>
                      )}
                    </div>
                    <div className="mt-3 flex items-center justify-between gap-2 border-t border-white/[0.05] pt-2">
                      {onOpenLua ? (
                        <button
                          onClick={() => onOpenLua(sc.relPath)}
                          className="truncate font-mono text-[10px] text-zinc-500 hover:text-zinc-300"
                        >
                          {sc.relPath}
                        </button>
                      ) : (
                        <span className="truncate font-mono text-[10px] text-zinc-500">
                          {sc.relPath}
                        </span>
                      )}
                      <button
                        disabled={busy || !status?.connected}
                        onClick={() => onRunScript(sc.relPath)}
                        className="inline-flex shrink-0 items-center gap-1 rounded-md bg-white/[0.07] px-2 py-1 text-[11px] font-medium text-zinc-200 transition group-hover:bg-rose-600 group-hover:text-white disabled:opacity-40"
                      >
                        <Play className="h-2.5 w-2.5 fill-current" /> 运行
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        </Card>

        {/* Quick Utilities & Live Preview */}
        <div className="space-y-5 xl:col-span-4">
          <Card>
            <CardHeader
              title="维护与诊断工具"
              subtitle="Master 数据同步、画面捕获与一键排障导出"
              icon={<Shield className="h-4 w-4 text-emerald-400" />}
            />
            <div className="grid grid-cols-1 gap-2 p-4">
              <button
                disabled={syncing || !status?.connected}
                onClick={handleSyncMaster}
                className="flex items-center justify-between rounded-xl border border-white/[0.07] bg-white/[0.025] px-3.5 py-2.5 text-left text-xs transition hover:border-sky-500/35 hover:bg-sky-500/10 disabled:opacity-40"
              >
                <span className="flex items-center gap-2.5 font-medium text-zinc-200">
                  <Database className="h-4 w-4 text-sky-400" />
                  同步 .gkmp 静态数据包
                </span>
                <span className="text-[11px] text-zinc-400">
                  {syncing ? "同步中…" : "增量校验"}
                </span>
              </button>

              <button
                disabled={capturing || !status?.connected}
                onClick={handleCapture}
                className="flex items-center justify-between rounded-xl border border-white/[0.07] bg-white/[0.025] px-3.5 py-2.5 text-left text-xs transition hover:border-rose-500/35 hover:bg-rose-500/10 disabled:opacity-40"
              >
                <span className="flex items-center gap-2.5 font-medium text-zinc-200">
                  <Camera className="h-4 w-4 text-rose-400" />
                  捕获游戏实时画面
                </span>
                <span className="text-[11px] text-zinc-400">
                  {capturing ? "截图中…" : "PNG 预览"}
                </span>
              </button>

              <button
                onClick={handleExport}
                className="flex items-center justify-between rounded-xl border border-white/[0.07] bg-white/[0.025] px-3.5 py-2.5 text-left text-xs transition hover:border-emerald-500/35 hover:bg-emerald-500/10"
              >
                <span className="flex items-center gap-2.5 font-medium text-zinc-200">
                  <Download className="h-4 w-4 text-emerald-400" />
                  导出运行排障包
                </span>
                <span className="text-[11px] text-zinc-400">JSON Bundle</span>
              </button>
            </div>
          </Card>

          {screenshot && (
            <Card>
              <CardHeader
                title={`实时游戏截图 (${screenshot.width}×${screenshot.height})`}
                subtitle={`纯内存直出 · ${(screenshot.bytes / 1024).toFixed(1)} KB PNG（不落盘）`}
                icon={<Camera className="h-4 w-4 text-rose-400" />}
                action={
                  <button
                    onClick={() => setScreenshot(null)}
                    className="rounded p-1 text-zinc-400 hover:bg-white/10 hover:text-zinc-100"
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                }
              />
              <div className="p-3">
                <img
                  src={screenshot.dataUrl}
                  alt="Game preview"
                  onClick={() => setZoomed(true)}
                  title="点击查看大图"
                  className="max-h-64 w-full cursor-zoom-in rounded-lg border border-white/10 bg-black object-contain transition hover:opacity-95"
                />
              </div>
            </Card>
          )}
        </div>
      </div>

      {zoomed && screenshot && (
        <div
          onClick={() => setZoomed(false)}
          className="fixed inset-0 z-50 flex cursor-zoom-out items-center justify-center bg-black/85 p-6 backdrop-blur-sm"
        >
          <img
            src={screenshot.dataUrl}
            alt="Game preview full"
            className="max-h-full max-w-full rounded-xl border border-white/15 shadow-2xl"
          />
        </div>
      )}

      {/* Console Output Card */}
      {luaOutput && (
        <Card>
          <CardHeader
            title={`最近任务输出 · ${luaOutput.script}`}
            subtitle={`共 ${luaOutput.logs.length} 条日志`}
            icon={<Terminal className="h-4 w-4 text-emerald-400" />}
          />
          <div className="p-4">
            <pre className="max-h-56 overflow-auto rounded-xl border border-white/[0.06] bg-[#080a0f] p-3.5 font-mono text-[11.5px] leading-relaxed text-zinc-300">
              {luaOutput.logs.length > 0 ? luaOutput.logs.join("\n") : "(无日志输出)"}
              {"\n\n// Return Value\n"}
              {JSON.stringify(luaOutput.result, null, 2)}
            </pre>
          </div>
        </Card>
      )}
    </div>
  );
}
