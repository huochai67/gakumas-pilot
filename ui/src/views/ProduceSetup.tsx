import type { ConfigFieldSchema } from "../api";
import { Badge, Card, CardHeader, SwitchRow } from "../components/ui";

export interface ProduceSettings {
  produceGroupId?: string;
  produceId?: string;
  targetCharacterId?: string;
  targetIdolCardId?: string;
  autoSelectSupportCards?: boolean;
  autoSelectMemoryCards?: boolean;
  solverBudgetMs?: number;
}

interface Route {
  id: string;
  name: string;
  unlocked: boolean;
  actionPoint: number;
}

interface IdolCard {
  idolCardId: string;
  characterId: string;
  characterName: string;
  name: string;
  rarity: string;
  planType: string;
  planLabel: string;
  levelLimitRank: number;
  potentialRank: number;
  vocal: number;
  dance: number;
  visual: number;
  stamina: number;
}

interface Preparation {
  topOpen: boolean;
  currentProduceGroupId?: string;
  idolSelectOpen: boolean;
  selectedProduceName?: string;
  selectedProduceId?: string;
  selectedIdolCardName?: string;
  selectedIdolCardId?: string;
  selectedIdolDisabled: boolean;
  selectedIdolDisableReason?: string;
  supportSelectOpen: boolean;
  memorySelectOpen: boolean;
  startConfirmOpen: boolean;
}

export interface ProduceCatalog {
  groups: { id: string; name: string; unlocked: boolean; produces: Route[] }[];
  characters: { id: string; name: string; ownedCardCount: number }[];
  idolCards: IdolCard[];
  prepare?: Preparation;
}

function stage(prep?: Preparation) {
  if (!prep) return;
  if (prep.idolSelectOpen) {
    const route = prep.selectedProduceName || prep.selectedProduceId || "-";
    const card = prep.selectedIdolCardName || prep.selectedIdolCardId || "-";
    return `偶像选择画面 · ${route} · 当前选中 [${card}]${prep.selectedIdolDisabled ? `（不可用：${prep.selectedIdolDisableReason || "-"}）` : ""}`;
  }
  if (prep.topOpen) return `培育首页 ProduceTop · 当前聚焦 ${prep.currentProduceGroupId || "-"}`;
  if (prep.supportSelectOpen) return "支援卡编成画面（剧本与角色已确认）";
  if (prep.memorySelectOpen) return "回忆编成画面";
  if (prep.startConfirmOpen) return "最终培育确认画面";
}

const selectClass = "mt-1.5 block w-full rounded-lg border border-white/10 bg-[#0b0e15] px-3 py-2 text-xs text-zinc-100";
const characterClass = "rounded-lg border border-white/10 bg-white/[0.04] px-2.5 py-1 text-zinc-200 hover:border-rose-400/60 aria-pressed:border-rose-400 aria-pressed:bg-rose-500/20 aria-pressed:text-rose-200";
const idolClass = "min-w-0 space-y-1.5 rounded-xl border border-white/[0.08] bg-black/25 p-3 text-left hover:border-indigo-400/60 aria-pressed:border-indigo-400 aria-pressed:bg-indigo-500/15";

export function ProduceSetup({ catalog, config, schema, disabled, save }: {
  catalog?: ProduceCatalog;
  config: ProduceSettings;
  schema: ConfigFieldSchema[];
  disabled: boolean;
  save: (changes: ProduceSettings) => void;
}) {
  const { groups = [], characters = [], idolCards = [] } = catalog ?? {};
  const group = groups.find((g) => g.produces.some((p) => p.id === config.produceId))
    ?? groups.find((g) => g.id === config.produceGroupId);
  const route = group?.produces.find((p) => p.id === config.produceId);
  const idol = idolCards.find((c) => c.idolCardId === config.targetIdolCardId);
  const characterId = config.targetCharacterId || idol?.characterId || "";
  const character = characters.find((c) => c.id === characterId);
  const characterName = character?.name || idol?.characterName || characterId;
  const currentStage = stage(catalog?.prepare);
  const automatic = !config.targetIdolCardId;
  const formation = schema.filter(({ key }) => key === "autoSelectSupportCards" || key === "autoSelectMemoryCards");
  const autoStart = config.autoSelectSupportCards === true && config.autoSelectMemoryCards === true;
  const scenario = group
    ? `${group.name || group.id} · ${route?.name || config.produceId || "最高难度"}`
    : config.produceId || config.produceGroupId;
  const target = automatic ? (characterName && `${characterName} · 自动最强卡`)
    : idol ? `${idol.characterName} · ${idol.name}` : config.targetIdolCardId;

  return (
    <Card>
      <CardHeader title="开局剧本、角色与编成" subtitle="点选即保存，下次开局时生效" />
      <fieldset disabled={disabled} className="min-w-0 space-y-3.5 p-4 text-[11px] text-zinc-400 disabled:opacity-65">
        <div className="flex flex-wrap gap-2">
          <Badge tone={scenario ? "indigo" : "neutral"}>{scenario || "剧本 自动"}</Badge>
          <Badge tone={target ? "rose" : "neutral"}>{target || "角色 游戏默认"}</Badge>
        </div>
        {!groups.length && !characters.length ? (
          <p className="rounded-xl border border-sky-500/25 bg-sky-500/10 p-3 text-xs text-sky-200">
            等待同步游戏剧本与角色目录。连接游戏后将加载培育剧本、难度和已拥有的 P 偶像卡，也可在表单配置中填写 ID。
          </p>
        ) : (
          <>
            <div className="grid gap-3 sm:grid-cols-2">
              <label>1. 培育剧本
                <select className={selectClass} value={group?.id ?? config.produceGroupId ?? ""}
                  onChange={(e) => save({ produceGroupId: e.target.value, produceId: "" })}>
                  <option value="">自动（跟随当前）</option>
                  {!group && config.produceGroupId && <option value={config.produceGroupId}>{config.produceGroupId} [目录中未找到]</option>}
                  {groups.map((g) => <option key={g.id} value={g.id}>{g.name || g.id}{g.unlocked === false && " [未解锁]"}</option>)}
                </select>
              </label>
              {group && group.produces.length > 0 && (
                <label>2. 难度 / 路线
                  <select className={selectClass} value={config.produceId || ""}
                    onChange={(e) => save({ produceGroupId: group.id, produceId: e.target.value })}>
                    <option value="">自动（最高已解锁难度）</option>
                    {!route && config.produceId && <option value={config.produceId}>{config.produceId} [目录中未找到]</option>}
                    {group.produces.map((p) => (
                      <option key={p.id} value={p.id}>{p.name || p.id}{p.actionPoint > 0 && ` (AP ${p.actionPoint})`}{p.unlocked === false && " [未解锁]"}</option>
                    ))}
                  </select>
                </label>
              )}
            </div>
            <div className="space-y-2 border-t border-white/[0.07] pt-3">
              <h4>3. 选择培育角色（已拥有 {characters.length} 名角色 · {idolCards.length} 张 P 偶像卡）</h4>
              <div className="flex flex-wrap gap-1.5">
                <button aria-pressed={!characterId && automatic} className={characterClass}
                  onClick={() => save({ targetCharacterId: "", targetIdolCardId: "" })}>不指定（沿用默认）</button>
                {characters.map((ch) => (
                  <button key={ch.id} className={characterClass} aria-pressed={ch.id === characterId}
                    onClick={() => save({ targetCharacterId: ch.id, targetIdolCardId: ch.id === characterId ? config.targetIdolCardId : "" })}>
                    {ch.name || ch.id} <span className="ml-1 font-mono opacity-60">{ch.ownedCardCount}</span>
                  </button>
                ))}
              </div>
            </div>
            {characterId && <div className="space-y-2">
              <h4>4. 选择 {characterName} 的 P 偶像卡</h4>
              <div className="grid grid-cols-2 gap-2 lg:grid-cols-3">
                <button className={idolClass} aria-pressed={automatic} onClick={() => save({ targetCharacterId: characterId, targetIdolCardId: "" })}>
                  <Badge tone="indigo">AUTO</Badge>
                  <div className="text-xs font-semibold text-zinc-100">自动选择最强卡</div>
                  <div>按稀有度 &gt; 特训 &gt; 才能开花自动选取</div>
                </button>
                {idolCards.filter((card) => card.characterId === characterId).map((card) => {
                  const selected = config.targetIdolCardId === card.idolCardId;
                  const rarity = card.rarity.toUpperCase();
                  const plan = card.planType.toLowerCase();
                  const tone = plan.includes("sense") || plan === "plan1" ? "rose" : plan.includes("logic") || plan === "plan2" ? "sky" : plan.includes("anomaly") || plan === "plan3" ? "indigo" : "neutral";
                  return (
                    <button key={card.idolCardId} className={idolClass} title={card.idolCardId} aria-pressed={selected}
                      onClick={() => save({ targetCharacterId: characterId, targetIdolCardId: card.idolCardId })}>
                      <div className="flex flex-wrap items-center gap-1">
                        <span className="mr-auto font-mono">★{card.levelLimitRank} · 特训{card.potentialRank}</span>
                        <Badge tone={rarity === "SSR" ? "amber" : rarity === "SR" ? "indigo" : "neutral"}>{rarity}</Badge>
                        <Badge tone={tone}>{card.planLabel || card.planType}</Badge>
                        {selected && <Badge tone="emerald">已选</Badge>}
                      </div>
                      <div className="text-xs font-semibold text-zinc-100">{card.name || card.idolCardId}</div>
                      <div className="font-mono">Vo {card.vocal} / Da {card.dance} / Vi {card.visual} · HP {card.stamina}</div>
                    </button>
                  );
                })}
              </div>
            </div>}
          </>
        )}
        {formation.length > 0 && <div className="border-t border-white/[0.07] pt-2">
          <div className="grid gap-x-6 sm:grid-cols-2">
            {formation.map(({ key, label }) => (
              <SwitchRow key={key} label={label} checked={config[key as keyof ProduceSettings] === true}
                onChange={(value) => save({ [key]: value })} />
            ))}
          </div>
          <p>使用游戏推荐编成替换对应卡组，不租借回忆卡。「仅准备阵容」不会开始培育。</p>
          <p className={autoStart ? "mt-1 text-amber-300" : "mt-1"}>
            {autoStart ? "已开启自动开局，启动培育闭环将直接消耗 AP，无需再次确认。" : "两项都开启时，培育闭环会自动消耗 AP 开局。"}
          </p>
        </div>}
        {currentStage && <p className="rounded-xl border border-white/[0.07] bg-black/30 p-3 text-xs">当前游戏准备进度： <strong className="text-zinc-100">{currentStage}</strong></p>}
      </fieldset>
    </Card>
  );
}
