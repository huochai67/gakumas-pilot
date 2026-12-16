import { useEffect, useState } from "react";
import { Code2, ListChecks, Play, RefreshCw, ShoppingBag, SlidersHorizontal, X } from "lucide-react";
import { api, type TaskViewProps } from "../api";
import { Badge, Card, CardHeader, MetricTile, SwitchRow } from "../components/ui";

type ShopConfig = {
  dailyBuyMode: string;
  buyUntilLimit: boolean;
  buyAllDaily?: boolean;
  whitelist: string[];
  keywords: string[];
  blacklist: string[];
  claimWeeklyFreePack: boolean;
};

type Item = { id: string; name: string; recommended: boolean; soldOut: boolean };
type Catalog = { items?: Item[]; updatedAt?: string };

const button = "inline-flex items-center justify-center gap-1.5 rounded-lg border border-white/10 bg-white/[0.04] px-3 py-2 text-xs text-zinc-200 hover:bg-white/[0.08] disabled:cursor-not-allowed disabled:opacity-45";
const field = "min-w-0 rounded-lg border border-white/10 bg-black/30 px-3 py-2 text-xs text-zinc-100 outline-none focus:border-rose-500/60";

function matches(text: string, words: string[]) {
  const haystack = text.toLowerCase();
  return words.some((word) => word && haystack.includes(word.toLowerCase()));
}

export function ShopView({
  manifest, connected, busy, onRefreshStatus, onOpenConfig, onOpenLua, notify,
}: TaskViewProps) {
  const [config, setConfig] = useState<ShopConfig>();
  const [catalog, setCatalog] = useState<Catalog>({});
  const [pending, setPending] = useState<"save" | "sync" | "buy" | null>(null);
  const [keyword, setKeyword] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      api.getScriptConfig(manifest.configNamespace, manifest.configDefaults),
      api.getScriptConfig("daily.shop.catalog"),
    ]).then(([settings, cache]) => {
      if (cancelled) return;
      setConfig(settings as ShopConfig);
      setCatalog(cache);
    }).catch((e) => {
      if (!cancelled) setError(`读取商店配置失败：${e}`);
    });
    return () => { cancelled = true; };
  }, [manifest]);

  if (!config) {
    return <Card className="p-5 text-xs text-zinc-400">{error || "正在读取商店配置…"}</Card>;
  }

  const items = catalog.items ?? [];
  const { whitelist, keywords, blacklist } = config;
  const choices = new Set(whitelist);
  const mode = config.buyAllDaily ? "all" : config.dailyBuyMode;
  const modes = manifest.configSchema.find((field) => field.key === "dailyBuyMode")!.options;
  const quantity = manifest.configSchema.find((field) => field.key === "buyUntilLimit")!;
  const modeLabel = modes.find((option) => option.value === mode)?.label ?? mode;
  const locked = pending !== null || busy;

  async function save(patch: Partial<ShopConfig>) {
    if (!config || locked) return;
    const next = { ...config, ...patch };
    try {
      setPending("save");
      await api.saveScriptConfig(manifest.configNamespace, next);
      setConfig(next);
      if (patch.keywords && patch.keywords.length > keywords.length) setKeyword("");
    } catch (e) {
      notify(`保存商店策略失败：${e}`, "error");
    } finally {
      setPending(null);
    }
  }

  function selectRecommended() {
    const next = new Set(choices);
    for (const item of items) {
      if (item.recommended && !next.has(item.id) && !next.has(item.name)) next.add(item.name || item.id);
    }
    if (next.size === choices.size) return notify("推荐商品已全部勾选");
    void save({ whitelist: [...next] });
  }

  async function run(action: "sync" | "buy") {
    if (!connected || locked) return;
    setPending(action);
    try {
      const sync = action === "sync";
      const out = await api.runScript(manifest.relPath, sync ? { syncCatalog: true } : {});
      const result = out.result as { count?: number; boughtCount?: number; freePacks?: string[] };
      if (sync && typeof result.count === "number") {
        notify(`已同步 ${result.count} 项每日兑换所商品`, "success");
      } else if (!sync && typeof result.boughtCount === "number") {
        notify(`采购完成：已核实 ${result.boughtCount} 件商品，含 ${result.freePacks?.length ?? 0} 个免费礼包`, "success");
      } else {
        notify("未能核实操作结果，请查看运行记录。", "error");
      }
    } catch (e) {
      notify(`商店操作已停止：${e}`, "error");
    } finally {
      await Promise.all([
        onRefreshStatus(),
        api.getScriptConfig("daily.shop.catalog").then(setCatalog)
          .catch((e) => notify(`读取商品目录失败：${e}`, "error")),
      ]);
      setPending(null);
    }
  }

  return (
    <fieldset disabled={locked} className="min-w-0 space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <ShoppingBag className="h-5 w-5 text-rose-400" />
          <h2 className="text-base font-semibold">商店策略</h2>
          <Badge tone={connected ? "emerald" : "amber"} dot>{connected ? "已连接" : "离线编辑"}</Badge>
        </div>
        <div className="flex gap-2">
          <button className={button} onClick={() => onOpenConfig(manifest.relPath)}>
            <SlidersHorizontal className="h-3.5 w-3.5" /> 完整配置与黑名单
          </button>
          {onOpenLua && <button className={button} onClick={() => onOpenLua(manifest.relPath)}>
            <Code2 className="h-3.5 w-3.5" /> 编辑脚本
          </button>}
        </div>
      </div>
      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <MetricTile label="当前购买模式" value={modeLabel} accent="text-rose-300" />
        <MetricTile label="已同步商品" value={items.length} sub={`最近同步：${catalog.updatedAt ?? "未同步"}`} accent="text-sky-300" />
        <MetricTile label="白名单商品" value={whitelist.length} sub="名称或 ID 精确匹配" accent="text-emerald-300" />
        <MetricTile label="关键词规则" value={keywords.length} sub="商品名称模糊匹配" accent="text-indigo-300" />
      </div>
      <Card>
        <CardHeader title="购买模式与快捷操作" subtitle={`修改立即保存至 config/${manifest.configNamespace}.json`}
          action={pending === "save" && <Badge>保存中…</Badge>} />
        <div className="space-y-2 px-5 py-4">
          <div className="flex flex-wrap items-center gap-2">
            <label className="mr-auto flex items-center gap-3 text-xs text-zinc-300">
              每日兑换购买模式
              <select className={field} value={mode} onChange={(e) =>
                save({ dailyBuyMode: e.target.value, ...(config.buyAllDaily && { buyAllDaily: false }) })}>
                {modes.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
              </select>
            </label>
            <button className={button} disabled={!connected} onClick={() => run("sync")}>
              <RefreshCw className={`h-3.5 w-3.5 text-sky-300 ${pending === "sync" ? "animate-spin" : ""}`} />
              {pending === "sync" ? "正在同步…" : "从游戏同步商品列表"}
            </button>
            <button className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3 py-2 text-xs font-medium text-white hover:bg-rose-500 disabled:cursor-not-allowed disabled:opacity-45"
              disabled={!connected} onClick={() => run("buy")}>
              <Play className="h-3.5 w-3.5" /> {pending === "buy" ? "正在采购…" : "立即执行商店采购"}
            </button>
          </div>
          <SwitchRow label={quantity.label} description={quantity.description ?? undefined}
            checked={config.buyUntilLimit} onChange={(value) => save({ buyUntilLimit: value })} />
          <SwitchRow label="自动领取免费周/日礼包" description="同步目录只读取商品，不兑换、不领取礼包。"
            checked={config.claimWeeklyFreePack} onChange={(value) => save({ claimWeeklyFreePack: value })} />
        </div>
      </Card>
      <Card>
        <CardHeader title="模糊关键词匹配" subtitle="自选模式下，商品名包含任一关键词即命中；点击标签移除。" />
        <div className="space-y-3 px-5 py-4">
          <form className="flex gap-2" onSubmit={(e) => {
            e.preventDefault();
            const value = keyword.trim();
            if (!value) return notify("关键词不能为空", "error");
            if (keywords.includes(value)) return notify(`关键词已存在：${value}`);
            void save({ keywords: [...keywords, value] });
          }}>
            <input className={`${field} flex-1`} aria-label="商品关键词" placeholder="例如：ノート、マニー、ドリンク…"
              value={keyword} onChange={(e) => setKeyword(e.target.value)} />
            <button className={button}>添加关键词</button>
          </form>
          <div className="flex flex-wrap gap-2 text-xs text-zinc-500">
            {!keywords.length && "暂未设置关键词规则。"}
            {keywords.map((word) => <button key={word} className="inline-flex items-center gap-1 rounded-full bg-sky-500/10 px-3 py-1 text-sky-300 hover:bg-sky-500/20"
              aria-label={`移除关键词 ${word}`} onClick={() => save({ keywords: keywords.filter((k) => k !== word) })}>
              {word} <X className="h-3 w-3" />
            </button>)}
          </div>
        </div>
      </Card>
      <Card>
        <CardHeader title="每日兑换所商品清单" icon={<ListChecks className="h-4 w-4 text-emerald-400" />}
          subtitle="勾选加入白名单，在自选模式下生效；黑名单优先于所有规则。" />
        <div className="flex flex-wrap gap-2 px-5 pt-3">
          <button className={button} disabled={!items.length} onClick={selectRecommended}>勾选全部推荐项</button>
          <button className={button} disabled={!whitelist.length} onClick={() => save({ whitelist: [] })}>清空自选白名单</button>
        </div>
        <div className="divide-y divide-white/[0.06] px-5 py-2">
          {!items.length && <p className="py-5 text-xs text-zinc-400">暂无商品目录。请连接游戏后点击「从游戏同步商品列表」，正常执行采购时也会自动刷新目录。</p>}
          {items.map((item) => {
            const blocked = matches(item.name, blacklist) || matches(item.id, blacklist);
            return (
              <label key={item.id || item.name} className="flex cursor-pointer flex-wrap items-center gap-2 py-3">
                <input type="checkbox" className="h-4 w-4 accent-rose-500" checked={choices.has(item.id) || choices.has(item.name)}
                  onChange={(e) => save({ whitelist: e.target.checked
                    ? [...whitelist, item.name || item.id]
                    : whitelist.filter((entry) => entry !== item.name && entry !== item.id) })} />
                <span className="mr-auto text-[13px] text-zinc-200">{item.name || item.id}
                  {item.id && <span className="block font-mono text-[11px] text-zinc-500">ID: {item.id}</span>}
                </span>
                {item.recommended && <Badge tone="emerald">推荐</Badge>}
                {item.soldOut && <Badge>已售罄</Badge>}
                {blocked ? <Badge tone="rose">黑名单排除</Badge>
                  : matches(item.name, keywords) && <Badge tone="sky">关键词命中</Badge>}
              </label>
            );
          })}
        </div>
      </Card>
    </fieldset>
  );
}
