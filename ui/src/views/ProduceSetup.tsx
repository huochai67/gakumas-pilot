import type { ConfigFieldSchema } from "../api";
import { Badge, Card, CardHeader, SwitchRow } from "../components/ui";

export interface ProduceSettings {
  produceGroupId?: string;
  produceId?: string;
  targetCharacterId?: string;
  targetIdolCardId?: string;
  autoSelectSupportCards?: boolean;
  autoSelectMemoryCards?: boolean;
  solverEffort?: string;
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
    return `选择偶像 · ${route} · ${card}${prep.selectedIdolDisabled ? `（${prep.selectedIdolDisableReason || "不可用"}）` : ""}`;
  }
  if (prep.topOpen) return "培育首页";
  if (prep.supportSelectOpen) return "支援卡编成";
  if (prep.memorySelectOpen) return "回忆卡编成";
  if (prep.startConfirmOpen) return "确认开局";
}

const selectClass = "mt-1.5 block w-full rounded-lg border border-white/10 bg-[#0b0e15] px-3 py-2 text-xs text-zinc-100";
const characterClass = "rounded-lg border border-white/10 bg-white/[0.04] px-2.5 py-1.5 text-zinc-200 hover:border-rose-400/60 aria-pressed:border-rose-400 aria-pressed:bg-rose-500/20 aria-pressed:text-rose-200";
const idolClass = "min-w-0 space-y-1.5 rounded-xl border border-white/[0.08] bg-black/25 p-3 text-left hover:border-indigo-400/60 aria-pressed:border-indigo-400 aria-pressed:bg-indigo-500/15";

export function ProduceSetup({ catalog, config, schema, disabled, save, saving }: {
  catalog?: ProduceCatalog;
  config: ProduceSettings;
  schema: ConfigFieldSchema[];
  disabled: boolean;
  saving: boolean;
  save: (changes: ProduceSettings) => void;
}) {
  const { groups = [], characters = [], idolCards = [] } = catalog ?? {};
  const group = groups.find((g) => g.produces.some((p) => p.id === config.produceId))
    ?? groups.find((g) => g.id === config.produceGroupId);
  const route = group?.produces.find((p) => p.id === config.produceId);
  const idol = idolCards.find((c) => c.idolCardId === config.targetIdolCardId);
  const characterId = config.targetCharacterId || idol?.characterId || "";
  const character = characters.find((c) => c.id === characterId);
  const characterName = character?.name || idol?.characterName
    || schema.find((f) => f.key === "targetCharacterId")?.options.find((o) => o.value === characterId)?.label || characterId;
  const currentStage = stage(catalog?.prepare);
  const automatic = !config.targetIdolCardId;
  const formation = schema.filter(({ key }) => key === "autoSelectSupportCards" || key === "autoSelectMemoryCards");
  const noCatalog = !groups.length && !characters.length;

  return (
    <Card>
      <CardHeader title="开局设置" action={<span role="status" className="text-xs text-zinc-400">{saving ? "正在保存…" : "修改自动保存"}</span>} />
      <fieldset disabled={disabled} className="min-w-0 space-y-4 p-5 text-xs text-zinc-400 disabled:opacity-65">
        {currentStage && <p className="text-sky-300">游戏进度 · {currentStage}</p>}
        {noCatalog ? (
          <>
            <dl className="grid grid-cols-[auto_1fr] gap-x-5 gap-y-3 break-all">
              <dt>剧本</dt><dd className="text-zinc-100">{config.produceId || config.produceGroupId || "跟随游戏"}</dd>
              <dt>角色</dt><dd className="text-zinc-100">{characterName || "游戏默认"}</dd>
              {config.targetIdolCardId && <><dt>偶像卡</dt><dd className="text-zinc-100">{config.targetIdolCardId}</dd></>}
            </dl>
            <p>连接游戏后可选择剧本、角色和已拥有的偶像卡。</p>
          </>
        ) : (
          <>
            <div className="grid gap-3 sm:grid-cols-2">
              <label>剧本
                <select className={selectClass} value={group?.id ?? config.produceGroupId ?? ""}
                  onChange={(e) => save({ produceGroupId: e.target.value, produceId: "" })}>
                  <option value="">自动（跟随当前）</option>
                  {!group && config.produceGroupId && <option value={config.produceGroupId}>{config.produceGroupId} [目录中未找到]</option>}
                  {groups.map((g) => <option key={g.id} value={g.id}>{g.name || g.id}{g.unlocked === false && " [未解锁]"}</option>)}
                </select>
              </label>
              {group && group.produces.length > 0 && (
                <label>难度 / 路线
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
              <h4>角色</h4>
              <div className="flex flex-wrap gap-1.5">
                <button aria-pressed={!characterId && automatic} className={characterClass}
                  onClick={() => save({ targetCharacterId: "", targetIdolCardId: "" })}>游戏默认</button>
                {characters.map((ch) => (
                  <button key={ch.id} className={characterClass} aria-pressed={ch.id === characterId}
                    onClick={() => save({ targetCharacterId: ch.id, targetIdolCardId: ch.id === characterId ? config.targetIdolCardId : "" })}>
                    {ch.name || ch.id} <span className="ml-1 font-mono text-zinc-400" title="已拥有的偶像卡">{ch.ownedCardCount}</span>
                  </button>
                ))}
              </div>
            </div>
            {characterId && <div className="space-y-2">
              <h4>{characterName} 的 P 偶像卡</h4>
              <div className="grid gap-2 [grid-template-columns:repeat(auto-fit,minmax(min(100%,205px),1fr))]">
                <button className={idolClass} aria-pressed={automatic} onClick={() => save({ targetCharacterId: characterId, targetIdolCardId: "" })}>
                  <div className="font-semibold text-zinc-100">自动选择</div>
                  <div>依次比较稀有度、特训和才能开花</div>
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
          <p className="leading-relaxed">自动编成会替换对应卡组。回忆卡只用自有卡。</p>
        </div>}
      </fieldset>
    </Card>
  );
}
