using System;
using System.Collections.Generic;
using Campus.Common.Data;
using Campus.Common.Master;
using Campus.Common.Proto.Client.Enums;
using Campus.Common.Proto.Client.Transaction;
using Campus.Common.User;
using Campus.InGame;
using Campus.InGame.Card;

namespace GakumasPilotBridge
{
    // Read only for a decision, on the same main-thread tick as the held cards.
    // The account's saved deck can differ from the one actually in this produce.
    internal static class DeckForecast
    {
        internal static object Read(UserProduceProgress p, ProducePlanType plan, object finalExam)
        {
            int producerLevel = p.ProducerLevel;
            var excluded = p.ExcludeProduceCardIds;
            var excludedCardIds = new List<string>(excluded.Count);
            for (int i = 0; i < excluded.Count; i++) excludedCardIds.Add(excluded[i]);

            // This is the in-progress override, not the set of unlocked pairs.
            var converted = p.ConvertProduceCardIds;
            var enabled = new HashSet<string>(StringComparer.Ordinal);
            for (int i = 0; i < converted.Count; i++) enabled.Add(converted[i]);
            var pairs = MasterManager.ProduceCardConversionMaster
                .GetAllWithSortByKey(ProduceCardConversionSortType.BeforeProduceCardId_Asc);
            var disabledCardIds = new HashSet<string>(StringComparer.Ordinal);
            foreach (var pair in pairs)
            {
                string after = pair.AfterProduceCardId;
                disabledCardIds.Add(enabled.Contains(after) ? pair.BeforeProduceCardId : after);
            }

            var memoryCards = new List<object>();
            var idol = UserDataManager.UserIdolCardList.FindById(p.IdolCardId).Cast<IUserCard>();
            var external = p.ResearchExternalProduceCardIds.Cast<Il2CppSystem.Collections.Generic.IReadOnlyList<string>>();
            Il2CppSystem.Collections.Generic.IReadOnlyList<IProduceCardData> opening = null;
            foreach (var slot in UserDataManager.UserProduceProgressMemoryList.GetAll())
            {
                var memory = slot.Memory ?? throw new InvalidOperationException("missing progress memory");
                var card = memory.ProduceProduceCard;
                if (card == null) continue;
                var phase = memory.ProduceCardPhaseType;
                string id = card.Id;
                bool disabled = disabledCardIds.Contains(id);
                // The slot wrapper retains rentals. Do not substitute the saved
                // deck, the contest loadout or a skill chosen by display name.
                var source = new ProduceMemory(slot, slot.Number).Cast<IProduceMemory>();
                bool valid = phase switch
                {
                    ProduceMemoryProduceCardPhaseType.ProduceStart => ProduceUtility.IsValidProduceStartMemoryProduceCard(
                        source, producerLevel, p.IsInEventMode, plan, idol, p.IsResearch, external, disabled),
                    ProduceMemoryProduceCardPhaseType.EndAuditionMid => ProduceUtility.IsValidAuditionMidMemoryProduceCard(
                        source, producerLevel, p.IsInEventMode, plan, opening ??= OpeningCards(), idol, p.IsResearch, external, disabled),
                    _ => false
                };
                int customizeCount = card.CustomizeCount;
                memoryCards.Add(new
                {
                    slot = slot.Number, phase = phase.ToString(), valid, id,
                    upgradeCount = card.UpgradeCount, customizeCount,
                    customizeGrowEffectIds = GrowIds(card, customizeCount, card.CustomizeCountAll == 0)
                });
            }
            return new { producerLevel, excludedCardIds, disabledCardIds, memoryCards, finalExam };
        }

        private static Il2CppSystem.Collections.Generic.IReadOnlyList<IProduceCardData> OpeningCards()
        {
            var initial = new Il2CppSystem.Collections.Generic.List<IProduceCardData>();
            foreach (var card in UserDataManager.UserProduceProgressProduceCardList.GetAll())
            {
                if (card.Deleted) continue;
                switch (card.OriginType)
                {
                    case ProduceResourceOriginType.Produce:
                    case ProduceResourceOriginType.IdolCard:
                    case ProduceResourceOriginType.MemoryAbility:
                        initial.Add(card.GetProduceCardData().Cast<IProduceCardData>());
                        break;
                }
            }
            return initial.Cast<Il2CppSystem.Collections.Generic.IReadOnlyList<IProduceCardData>>();
        }

        internal static List<string> GrowIds(ProduceCardData data, int customizeCount, bool noBranches)
        {
            var ids = data.CustomizeGrowEffectIdList;
            if (ids == null && customizeCount == 0 && noBranches) return new List<string>();
            int count = ids?.Cast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<string>>().Count
                ?? throw new InvalidOperationException("grow list unavailable");
            if (count == 0 && customizeCount > 0)
                throw new InvalidOperationException("no grows for customized card");
            var grows = new List<string>(count);
            for (int i = 0; i < count; i++)
            {
                string id = ids[i];
                if (string.IsNullOrEmpty(id)) throw new InvalidOperationException("missing grow at " + i);
                grows.Add(id);
            }
            return grows;
        }
    }
}
