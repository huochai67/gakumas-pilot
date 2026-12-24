import { useEffect, useState } from "react";
import { Code2, ListChecks, Play, RefreshCw, ShoppingBag, SlidersHorizontal, X } from "lucide-react";
import { api, type TaskViewProps } from "../api";
import { Badge, Card, CardHeader, SwitchRow } from "../components/ui";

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
  manifest, connected, busy, runTask, onOpenConfig, onOpenLua, notify,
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
  const modes = manifest.configSchema.find((field) => field.key === "dailyBuyMode")?.options;
  const quantity = manifest.configSchema.find((field) => field.key === "buyUntilLimit");
  if (!modes || !quantity) {
    return <Card className="p-5 text-sm text-amber-200">缺少购买设置，请检查商店脚本版本。</Card>;
  }
  const custom = mode === "custom" || mode === "recommended_plus_custom";
  const modeLabel = modes.find((option) => option.value === mode)?.label;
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
      const out = await runTask(sync ? { syncCatalog: true } : {});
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
      await api.getScriptConfig("daily.shop.catalog").then(setCatalog)
        .catch((e) => notify(`读取商品目录失败：${e}`, "error"));
      setPending(null);
    }
  }

  return (
    <fieldset disabled={locked} className="min-w-0 space-y-4">
      <Card>
        <CardHeader title="每日采购" icon={<ShoppingBag className="size-4 text-rose-300" />}
          subtitle={pending === "save" ? "保存中…" : "修改自动保存，一键日常也会使用"}
          action={<>
            <button className={button} onClick={() => onOpenConfig(manifest.relPath)}>
              <SlidersHorizontal className="size-3.5" /> 黑名单{blacklist.length > 0 && ` (${blacklist.length})`}与更多设置
            </button>
            {onOpenLua && <button className={button} onClick={() => onOpenLua(manifest.relPath)}>
              <Code2 className="size-3.5" /> 编辑脚本
            </button>}
          </>} />
        <div className="divide-y divide-white/[0.06] px-5 py-1.5">
          <label className="flex items-center justify-between gap-4 py-2.5 text-[13px] font-medium text-zinc-200">
            购买范围
            <select className={`${field} bg-[#0b0e15]`} value={mode} onChange={(e) =>
              save({ dailyBuyMode: e.target.value, ...(config.buyAllDaily && { buyAllDaily: false }) })}>
              {!modeLabel && <option disabled value={mode}>请选择购买范围</option>}
              {modes.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
            </select>
          </label>
          <SwitchRow label={quantity.label} description={quantity.description ?? undefined}
            checked={config.buyUntilLimit} onChange={(value) => save({ buyUntilLimit: value })} />
          <SwitchRow label="领取免费日礼包和周礼包"
            checked={config.claimWeeklyFreePack} onChange={(value) => save({ claimWeeklyFreePack: value })} />
        </div>
        <div className="flex items-center justify-between gap-4 border-t border-white/[0.07] px-5 py-3">
          <p className="text-xs text-zinc-400">采购会消耗游戏内货币，黑名单中的商品始终跳过。</p>
          <button className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-4 py-2 text-[13px] font-medium text-white enabled:hover:bg-rose-500 disabled:cursor-not-allowed disabled:opacity-45"
            disabled={!connected || !modeLabel} onClick={() => run("buy")}>
            <Play className="size-3.5" fill="currentColor" /> {pending === "buy" ? "正在采购…" : "开始采购"}
          </button>
        </div>
      </Card>
      <Card>
        <CardHeader title="自选商品" icon={<ListChecks className="size-4 text-emerald-300" />}
          subtitle={custom ? "购买勾选的商品和名称含关键词的商品" : "当前模式不使用自选规则，切换到含自选的模式后生效"}
          action={<>
            {catalog.updatedAt && <span className="text-xs text-zinc-400">{items.length} 件 · {catalog.updatedAt} 同步</span>}
            <button className={button} disabled={!connected} onClick={() => run("sync")}
              title="仅更新目录，不兑换商品或领取礼包">
              <RefreshCw className={`size-3.5 text-sky-300 ${pending === "sync" ? "animate-spin" : ""}`} />
              {pending === "sync" ? "正在同步…" : "同步商品"}
            </button>
          </>} />
        <div className="space-y-3 px-5 py-4">
          <form className="flex gap-2" onSubmit={(e) => {
            e.preventDefault();
            const value = keyword.trim();
            if (!value) return;
            if (keywords.includes(value)) return notify(`关键词已存在：${value}`);
            void save({ keywords: [...keywords, value] });
          }}>
            <input className={`${field} flex-1`} aria-label="商品关键词" placeholder="输入商品名中的关键词，例如 ノート"
              value={keyword} onChange={(e) => setKeyword(e.target.value)} />
            <button className={button} disabled={!keyword.trim()}>添加关键词</button>
          </form>
          {keywords.length > 0 && <div className="flex flex-wrap gap-2 text-xs">
            {keywords.map((word) => <button key={word} className="inline-flex items-center gap-1 rounded-full bg-sky-500/10 px-3 py-1 text-sky-300 hover:bg-sky-500/20"
              aria-label={`移除关键词 ${word}`} onClick={() => save({ keywords: keywords.filter((k) => k !== word) })}>
              {word} <X className="size-3" />
            </button>)}
          </div>}
          {(items.length > 0 || whitelist.length > 0) && <div className="flex items-center gap-4 text-xs text-zinc-300">
            <span className="mr-auto text-zinc-400">白名单 {whitelist.length} 项</span>
            {items.some(item => item.recommended) &&
              <button className="py-1 hover:text-white" onClick={selectRecommended}>勾选全部推荐</button>}
            <button className="py-1 enabled:hover:text-rose-300 disabled:opacity-40"
              disabled={!whitelist.length} onClick={() => save({ whitelist: [] })}>清空白名单</button>
          </div>}
          {!items.length && <p className="text-xs text-zinc-400">同步商品后可在这里勾选。同步不会兑换商品或领取礼包。</p>}
          {items.length > 0 && <div className="divide-y divide-white/[0.06] border-t border-white/[0.06]">
            {items.map((item) => {
              const blocked = matches(item.name, blacklist) || matches(item.id, blacklist);
              return (
                <label key={item.id || item.name} className="flex cursor-pointer flex-wrap items-center gap-2 py-3">
                  <input type="checkbox" className="size-4 accent-rose-500" checked={choices.has(item.id) || choices.has(item.name)}
                    onChange={(e) => save({ whitelist: e.target.checked
                      ? [...whitelist, item.name || item.id]
                      : whitelist.filter((entry) => entry !== item.name && entry !== item.id) })} />
                  <span className="mr-auto text-[13px] text-zinc-200" title={item.id}>{item.name || item.id}</span>
                  {item.recommended && <Badge tone="emerald">推荐</Badge>}
                  {item.soldOut && <Badge>已售罄</Badge>}
                  {blocked ? <Badge tone="rose">黑名单排除</Badge>
                    : matches(item.name, keywords) && <Badge tone="sky">关键词匹配</Badge>}
                </label>
              );
            })}
          </div>}
        </div>
      </Card>
    </fieldset>
  );
}
