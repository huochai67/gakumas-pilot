using System;
using System.Collections.Generic;
using System.Security.Cryptography;
using System.Text.Json;
using Campus.Common;
using Campus.Common.Data;
using Campus.Common.DataSelector;
using Campus.Common.Master;
using Campus.Common.Proto.Client.Enums;
using Campus.Common.Proto.Client.Master;
using Campus.Common.Proto.Client.Transaction;
using Campus.Common.User;
using Campus.InGame;
using Campus.InGame.Card;
using Campus.OutGame;
using Cysharp.Threading.Tasks;
using static GakumasPilotBridge.ActionResult;
using static GakumasPilotBridge.BridgeDispatch;

namespace GakumasPilotBridge
{
    internal static class ProduceFormation
    {
        private static string Digest(object data) =>
            Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(data)));

        private static bool Ready(CampusButton button) => button != null && button.IsEnabled && !button.IsDisabled
            && ProduceBridge.IsCanvasChainReady(button.transform) && !PresenterUtil.IsBlockedByOverlay(button.transform, out _);

        // Distinguish a completed recommendation (even an unchanged one) from
        // a previously populated deck while the game fetches its ranking.
        private static Func<bool> pending;
        private static long deadline;
        private static string requestId, resultDeck, failure;

        // Track the exact non-rental memory deck digest verified by select_memories
        // for (produceId, idolCardId) so start_confirm permits starting with a
        // solver-chosen deck without relaxing rental or manual-edit checks.
        private static string solverProduceId, solverIdolId, solverMemoryDeck;

        private static void RecordSolverSelectedMemory(string produceId, string idolId, string memoryDeck)
        {
            solverProduceId = produceId;
            solverIdolId = idolId;
            solverMemoryDeck = memoryDeck;
        }

        private static void ClearSolverSelectedMemory()
        {
            solverProduceId = null;
            solverIdolId = null;
            solverMemoryDeck = null;
        }

        private static bool IsSolverSelectedMemory(View v) =>
            v != null && !string.IsNullOrEmpty(v.Memory)
            && !string.IsNullOrEmpty(solverMemoryDeck)
            && v.Memory == solverMemoryDeck
            && v.ProduceId == solverProduceId
            && v.IdolId == solverIdolId;

        internal static void PollRecommendation()
        {
            if (pending == null) return;
            try
            {
                if (Environment.TickCount64 >= deadline) failure = "recommendation timed out";
                else if (!pending()) return;
            }
            catch (Exception e) { failure = e.Message; }
            pending = null;
        }

        private sealed class View
        {
            internal string Stage, ProduceId, GroupId, IdolId, CharacterId, Guard, Layer = "(none)";
            internal string Support, Memory, Problem, SelectionMemoryId;
            internal int ApCost, Ap, SlotLimitCount;
            internal bool SupportRecommended, MemoryRecommended, IsHifFinalRound;
            internal CampusButton Auto, Next, Continue, Start;
            internal Func<UniTask> Recommend;
            internal Action Refresh;
            internal ProduceMemorySelectScreenPresenter MemoryPresenter;
            internal ProduceMemoryDeckEditInfo MemoryDeckEditInfo;
            internal ProduceMemoryDeckPanelPresenter MemoryDeckPanel;
            internal ProduceIdolSelectScreenPresenter IdolPresenter;
            internal ProduceIdolSelectScreenModel IdolModel;
            internal ProduceSelectInfo SelectInfo;
            internal IUserCardInfo UserCardInfo;
        }

        internal static object Read()
        {
            var v = Inspect();
            if (v == null) return null;
            return new {
                stage = v.Stage, produceId = v.ProduceId, produceGroupId = v.GroupId,
                idolCardId = v.IdolId, characterId = v.CharacterId, guard = v.Guard, layer = v.Layer,
                isHifFinalRound = v.IsHifFinalRound, slotLimitCount = v.SlotLimitCount,
                selectionMemoryId = v.SelectionMemoryId ?? "",
                support = v.Support, memory = v.Memory, ap = v.Ap, apCost = v.ApCost,
                supportRecommended = v.SupportRecommended, memoryRecommended = v.MemoryRecommended,
                memorySelectedBySolver = IsSolverSelectedMemory(v),
                canAuto = pending == null && Ready(v.Auto), canNext = Ready(v.Next),
                canContinue = Ready(v.Continue), canStart = Ready(v.Start), problem = v.Problem,
                requestId, resultDeck, failure
            };
        }

        internal static object ReadMemoryCandidates()
        {
            try
            {
                var v = Inspect();
                if (v == null)
                    return new { active = false, error = "formation screen unavailable, loading, or error sheet active" };
                if (v.Stage == "selection_memory_select" && v.IdolPresenter != null && v.IdolModel != null && v.SelectInfo != null)
                    return ReadSelectionMemoryCandidates(v);
                if (v.Stage != "memory_select" || v.MemoryPresenter == null || v.SelectInfo == null
                    || v.MemoryDeckEditInfo == null || v.MemoryDeckPanel == null || v.UserCardInfo == null)
                    return new { active = false, error = "ProduceMemorySelectScreenPresenter is not the foreground screen" };

                var info = v.SelectInfo;
                var cardInfo = v.UserCardInfo;
                var memories = v.MemoryDeckEditInfo;
                var memDeck = memories.CurrentDeck;
                if (memDeck == null)
                    return new { active = false, error = "current memory deck unavailable" };

                var idolMaster = MasterManager.IdolCardMaster?.FindByKey(v.IdolId);
                if (idolMaster == null)
                    return new { active = false, error = "idol card master not found: " + v.IdolId };

                int slotLimitCount = v.SlotLimitCount > 0 ? v.SlotLimitCount : 4;
                bool zeroBased = IsZeroBasedSlotPosition(memories, slotLimitCount, memDeck);

                var equippedEntries = ReadDeckMemorySlots(memDeck);
                var equippedMemoryIds = new List<string>(equippedEntries.Count);
                var equippedSlotById = new Dictionary<string, int>(StringComparer.Ordinal);
                bool equippedHasRental = false;
                for (int i = 0; i < equippedEntries.Count; i++)
                {
                    var e = equippedEntries[i];
                    equippedMemoryIds.Add(e.memoryId);
                    if (e.isRental) equippedHasRental = true;
                    else
                    {
                        int slot1 = zeroBased ? e.position + 1 : e.position;
                        if (slot1 < 1) slot1 = i + 1;
                        equippedSlotById[e.memoryId] = slot1;
                    }
                }

                List<string> recommendedMemoryIds = null;
                if (v.MemoryRecommended && !equippedHasRental && equippedMemoryIds.Count > 0)
                {
                    recommendedMemoryIds = new List<string>(equippedMemoryIds);
                }
                else
                {
                    try
                    {
                        var autoSorted = memories._autoSetSortedList;
                        if (autoSorted != null && autoSorted.Count > 0)
                        {
                            var rec = new List<string>(slotLimitCount);
                            var seenRec = new HashSet<string>(StringComparer.Ordinal);
                            for (int i = 0; i < autoSorted.Count && rec.Count < slotLimitCount; i++)
                            {
                                var pm = autoSorted[i]?.TryCast<ProduceMemory>();
                                if (pm == null || pm.IsRental || string.IsNullOrEmpty(pm.ResourceId)) continue;
                                if (seenRec.Add(pm.ResourceId)) rec.Add(pm.ResourceId);
                            }
                            if (rec.Count > 0) recommendedMemoryIds = rec;
                        }
                    }
                    catch { }
                }

                var supportCards = ReadSupportCards(info);
                var (baseDeck, baseItems, openingCards) = ReadInitialResources(info);
                var idolStats = ReadIdolStats(v.MemoryPresenter, info);

                int producerLevel = info.ProducerLevel;
                if (producerLevel <= 0)
                {
                    try { producerLevel = UserDataManager.UserProducerLevelData.Level; } catch { }
                }
                var disabledCardSet = ReadDisabledCardIds(info);
                var disabledCardIds = new List<string>(disabledCardSet);
                disabledCardIds.Sort(StringComparer.Ordinal);
                object finalExam = ProduceBridge.ReadFinalExam(idolMaster, v.ProduceId);

                var external = info.ResearchExternalProduceCardIds != null
                    ? info.ResearchExternalProduceCardIds.Cast<Il2CppSystem.Collections.Generic.IReadOnlyList<string>>()
                    : new Il2CppSystem.Collections.Generic.List<string>().Cast<Il2CppSystem.Collections.Generic.IReadOnlyList<string>>();
                var openingReadOnly = openingCards.Cast<Il2CppSystem.Collections.Generic.IReadOnlyList<IProduceCardData>>();

                var memoryRows = new List<object>();
                var allMemories = UserDataManager.UserMemoryList?.GetAll();
                if (allMemories != null)
                {
                    foreach (var m in allMemories)
                    {
                        if (m == null || string.IsNullOrEmpty(m.UserMemoryId) || !m.IsMemory) continue;
                        string memoryId = m.UserMemoryId;
                        bool selectable = IsMemorySelectable(m, info);
                        int? equippedSlot = equippedSlotById.TryGetValue(memoryId, out int slot) ? slot : null;
                        string rarity = "";
                        try { rarity = MasterManager.IdolCardMaster?.FindByKey(m.IdolCardId)?.Rarity.ToString() ?? ""; } catch { }

                        var (statBonus, items, examStatusEnchantIds) = ReadMemoryAbilityEffects(m, info.ProduceGroup);
                        List<object> produceCards;
                        try
                        {
                            produceCards = ReadMemoryProduceCards(
                                m, info, cardInfo.PlanType, producerLevel, openingReadOnly, external, disabledCardSet);
                        }
                        catch
                        {
                            produceCards = new List<object>();
                            selectable = false;
                        }

                        memoryRows.Add(new
                        {
                            memoryId,
                            idolCardId = m.IdolCardId ?? "",
                            characterId = m.CharacterId ?? "",
                            planType = m.PlanType.ToString(),
                            rarity,
                            evaluationValue = m.Power,
                            rank = m.Grade.ToString(),
                            isRental = false,
                            selectable,
                            equippedSlot,
                            conflictKey = (string)null,
                            statBonus,
                            produceCards,
                            items,
                            examStatusEnchantIds
                        });
                    }
                }

                return new
                {
                    active = true,
                    error = (string)null,
                    stage = "memory_select",
                    isSelectionMemory = false,
                    produceId = v.ProduceId,
                    produceGroupId = v.GroupId,
                    produceType = info.Produce.ProduceType.ToString(),
                    idolCardId = v.IdolId,
                    characterId = v.CharacterId ?? "",
                    planType = cardInfo.PlanType.ToString(),
                    guard = v.Guard,
                    layer = v.Layer,
                    slotLimitCount,
                    currentMemoryDeck = v.Memory,
                    equippedMemoryIds,
                    equippedHasRental,
                    recommendedMemoryIds,
                    supportCards,
                    baseDeck,
                    baseItems,
                    idolStats,
                    forecast = new
                    {
                        producerLevel,
                        disabledCardIds,
                        excludedCardIds = Array.Empty<string>(),
                        finalExam,
                        future = (object)null
                    },
                    memories = memoryRows
                };
            }
            catch (Exception e)
            {
                return new { active = false, error = "produce_memory_candidates failed: " + e.Message };
            }
        }

        private static List<ISelectionMemory> GetAvailableSelectionMemories(ProduceIdolSelectScreenModel model)
        {
            var result = new List<ISelectionMemory>();
            var raw = model?._selectionMemories ?? UserDataManager.ApiResponseCacheData?.SelectionMemories;
            if (raw == null) return result;
            try
            {
                var col = raw.Cast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<ISelectionMemory>>();
                int count = col.Count;
                for (int i = 0; i < count; i++)
                {
                    var sm = raw[i];
                    if (sm != null && !string.IsNullOrEmpty(sm.Id)) result.Add(sm);
                }
            }
            catch { }
            return result;
        }

        private static bool IsSelectionMemorySelectable(ISelectionMemory sm, ProduceSelectInfo info)
        {
            if (sm == null || string.IsNullOrEmpty(sm.Id)) return false;
            try { if (SelectionMemoryDataExtensions.IsCloseEvent(sm)) return false; } catch { }
            try
            {
                var memEvent = SelectionMemoryDataExtensions.GetEventModeType(sm);
                var infoEvent = info.EventModeType;
                if (infoEvent == ProduceEventModeType.None)
                    return memEvent == ProduceEventModeType.None && !SelectionMemoryDataExtensions.IsEventMemory(sm);
                return memEvent == ProduceEventModeType.None || memEvent == infoEvent;
            }
            catch { return true; }
        }

        private static object ReadSelectionMemoryBaseStats(ProduceSelectInfo info, ISelectionMemory currentSm)
        {
            int vocal = 0, dance = 0, visual = 0, maxStamina = 0;
            int voGrowth = 0, daGrowth = 0, viGrowth = 0;
            try
            {
                IProduceParameter nonDeck = null;
                try { nonDeck = info.GetNonDeckEditParameter(); } catch { }
                if (nonDeck != null)
                {
                    vocal = Math.Max(0, nonDeck.ProduceVocalStatusUp);
                    dance = Math.Max(0, nonDeck.ProduceDanceStatusUp);
                    visual = Math.Max(0, nonDeck.ProduceVisualStatusUp);
                    maxStamina = Math.Max(0, nonDeck.ProduceStaminaStatusUp);
                    voGrowth = Math.Max(0, nonDeck.ProduceVocalGrowthRatePermil);
                    daGrowth = Math.Max(0, nonDeck.ProduceDanceGrowthRatePermil);
                    viGrowth = Math.Max(0, nonDeck.ProduceVisualGrowthRatePermil);
                }
                else if (currentSm != null)
                {
                    var total = info.GetSelectionMemoryParameterWithNonDeckEditParameter();
                    if (total != null)
                    {
                        vocal = Math.Max(0, total.ProduceVocalStatusUp - currentSm.Vocal);
                        dance = Math.Max(0, total.ProduceDanceStatusUp - currentSm.Dance);
                        visual = Math.Max(0, total.ProduceVisualStatusUp - currentSm.Visual);
                        maxStamina = Math.Max(0, total.ProduceStaminaStatusUp - currentSm.Stamina);
                        voGrowth = Math.Max(0, total.ProduceVocalGrowthRatePermil - currentSm.VocalGrowthRatePermil);
                        daGrowth = Math.Max(0, total.ProduceDanceGrowthRatePermil - currentSm.DanceGrowthRatePermil);
                        viGrowth = Math.Max(0, total.ProduceVisualGrowthRatePermil - currentSm.VisualGrowthRatePermil);
                    }
                }
            }
            catch { }

            int limit = 0;
            try { limit = info.Produce.IdolCardParameterGrowthLimit; } catch { }
            int beforeAuditionRefreshRecoveryPermil = 500;
            try
            {
                var setting = info.Produce.GetProduceSetting();
                if (setting != null && setting.BeforeAuditionRefreshStaminaRecoveryPermil >= 0)
                    beforeAuditionRefreshRecoveryPermil = setting.BeforeAuditionRefreshStaminaRecoveryPermil;
            }
            catch { }
            return new
            {
                vocal,
                dance,
                visual,
                maxStamina,
                vocalGrowthRatePermil = voGrowth,
                danceGrowthRatePermil = daGrowth,
                visualGrowthRatePermil = viGrowth,
                vocalLimit = limit,
                danceLimit = limit,
                visualLimit = limit,
                beforeAuditionRefreshRecoveryPermil
            };
        }

        private static List<object> ReadSelectionMemoryCards(ISelectionMemory sm)
        {
            var list = new List<object>();
            var cards = sm?.ProduceCards;
            if (cards == null) return list;
            for (int i = 0; i < cards.Count; i++)
            {
                var sc = cards[i];
                var proto = sc?.ProduceCard;
                if (proto == null || string.IsNullOrEmpty(proto.Id)) continue;

                ProduceCardData data = null;
                try { data = proto.GetProduceCard(); } catch { }
                int upgradeCount = proto.UpgradeCount;
                int customizeCount = data != null ? data.CustomizeCount : 0;
                bool noBranches = data != null
                    ? data.CustomizeCountAll == 0
                    : (proto.Customizes == null || proto.Customizes.Count == 0);
                List<string> grows;
                if (data != null)
                {
                    grows = DeckForecast.GrowIds(data, customizeCount, noBranches);
                }
                else
                {
                    grows = new List<string>();
                }
                bool noDup = false;
                try
                {
                    noDup = data != null
                        ? data.NoDeckDuplication
                        : (MasterManager.ProduceCardMaster?.FindByKey(proto.Id, upgradeCount)?.NoDeckDuplication ?? false);
                }
                catch { }

                list.Add(new
                {
                    id = proto.Id,
                    upgradeCount,
                    customizeCount,
                    customizeGrowEffectIds = grows,
                    phase = nameof(ProduceMemoryProduceCardPhaseType.ProduceStart),
                    valid = true,
                    noDeckDuplication = noDup,
                    fromMemory = sc.FromMemory
                });
            }
            return list;
        }

        private static List<object> ReadSelectionMemoryItems(ISelectionMemory sm)
        {
            var items = new List<object>();
            var seen = new HashSet<string>(StringComparer.Ordinal);
            var ordinary = sm?.ProduceItems;
            if (ordinary != null)
            {
                for (int i = 0; i < ordinary.Count; i++)
                {
                    var it = ordinary[i];
                    if (it == null || string.IsNullOrEmpty(it.Id)) continue;
                    if (seen.Add(it.Id))
                        items.Add(new { id = it.Id, fireCount = it.TriggerCount });
                }
            }
            var custom = sm?.ProduceCustomizeItems;
            if (custom != null)
            {
                for (int i = 0; i < custom.Count; i++)
                {
                    var ci = custom[i];
                    if (ci == null || string.IsNullOrEmpty(ci.ProduceCustomizeItemId)) continue;
                    if (!seen.Add(ci.ProduceCustomizeItemId)) continue;
                    int fireCount = ci.TriggerCount;
                    try
                    {
                        var data = new Campus.InGame.Item.ProduceItemData(ci);
                        fireCount = data.FireCount;
                    }
                    catch { }
                    items.Add(new { id = ci.ProduceCustomizeItemId, fireCount });
                }
            }
            return items;
        }

        private static object ReadSelectionMemoryCandidates(View v)
        {
            var info = v.SelectInfo;
            var idolMaster = MasterManager.IdolCardMaster?.FindByKey(v.IdolId);
            if (idolMaster == null)
                return new { active = false, error = "idol card master not found: " + v.IdolId };

            int producerLevel = info.ProducerLevel;
            if (producerLevel <= 0)
            {
                try { producerLevel = UserDataManager.UserProducerLevelData.Level; } catch { }
            }
            int initialProducePoint = 0;
            try { initialProducePoint = info.Produce.GetProduceSetting()?.InitialProducePoint ?? 0; } catch { }

            var disabledCardSet = ReadDisabledCardIds(info);
            var disabledCardIds = new List<string>(disabledCardSet);
            disabledCardIds.Sort(StringComparer.Ordinal);
            object finalExam = ProduceBridge.ReadFinalExam(idolMaster, v.ProduceId);

            var currentSm = v.IdolModel.CurrentSelectionMemory?.Value ?? info.SelectionMemory;
            string equippedId = !string.IsNullOrEmpty(v.SelectionMemoryId) ? v.SelectionMemoryId : (currentSm?.Id ?? "");
            var equippedMemoryIds = new List<string>();
            if (!string.IsNullOrEmpty(equippedId)) equippedMemoryIds.Add(equippedId);
            var recommendedMemoryIds = equippedMemoryIds.Count > 0 ? new List<string>(equippedMemoryIds) : null;

            var idolStats = ReadSelectionMemoryBaseStats(info, currentSm);
            var allMemories = GetAvailableSelectionMemories(v.IdolModel);
            var memoryRows = new List<object>();

            string rarity = "";
            try { rarity = idolMaster.Rarity.ToString(); } catch { }

            for (int i = 0; i < allMemories.Count; i++)
            {
                var sm = allMemories[i];
                if (!string.Equals(sm.IdolCardId, v.IdolId, StringComparison.OrdinalIgnoreCase)) continue;
                bool selectable = IsSelectionMemorySelectable(sm, info);
                int? equippedSlot = string.Equals(sm.Id, equippedId, StringComparison.Ordinal) ? 1 : null;

                List<object> produceCards;
                List<object> items;
                try
                {
                    produceCards = ReadSelectionMemoryCards(sm);
                    items = ReadSelectionMemoryItems(sm);
                }
                catch
                {
                    produceCards = new List<object>();
                    items = new List<object>();
                    selectable = false;
                }

                memoryRows.Add(new
                {
                    memoryId = sm.Id,
                    isSelectionMemory = true,
                    sourceProduceId = sm.ProduceId ?? "",
                    idolCardId = sm.IdolCardId ?? "",
                    characterId = sm.CharacterId ?? "",
                    planType = sm.PlanType.ToString(),
                    rarity,
                    evaluationValue = sm.Vocal + sm.Dance + sm.Visual,
                    rank = sm.Grade.ToString(),
                    star = sm.Star,
                    clearedTime = sm.ClearedTime,
                    isProtected = sm.IsProtected,
                    isEasyMode = sm.IsEasyMode,
                    isRental = false,
                    selectable,
                    equippedSlot,
                    conflictKey = (string)null,
                    statBonus = new
                    {
                        vocal = sm.Vocal,
                        dance = sm.Dance,
                        visual = sm.Visual,
                        maxStamina = sm.Stamina,
                        vocalGrowthRatePermil = sm.VocalGrowthRatePermil,
                        danceGrowthRatePermil = sm.DanceGrowthRatePermil,
                        visualGrowthRatePermil = sm.VisualGrowthRatePermil,
                        producePoint = initialProducePoint
                    },
                    produceCards,
                    items,
                    examStatusEnchantIds = Array.Empty<string>()
                });
            }

            return new
            {
                active = true,
                error = (string)null,
                stage = "selection_memory_select",
                isSelectionMemory = true,
                produceId = v.ProduceId,
                produceGroupId = v.GroupId,
                produceType = info.Produce.ProduceType.ToString(),
                idolCardId = v.IdolId,
                characterId = v.CharacterId ?? "",
                planType = (v.UserCardInfo?.PlanType ?? idolMaster.PlanType).ToString(),
                guard = v.Guard,
                layer = v.Layer,
                slotLimitCount = 1,
                currentMemoryDeck = v.Memory,
                equippedMemoryIds,
                equippedHasRental = false,
                recommendedMemoryIds,
                supportCards = Array.Empty<object>(),
                baseDeck = Array.Empty<object>(),
                baseItems = Array.Empty<object>(),
                idolStats,
                forecast = new
                {
                    producerLevel,
                    disabledCardIds,
                    excludedCardIds = Array.Empty<string>(),
                    finalExam,
                    future = (object)null
                },
                memories = memoryRows
            };
        }

        internal static object Act(JsonElement p)
        {
            var v = Inspect();
            if (v == null || pending != null || v.Guard != Str(p, "guard") || v.Layer != Str(p, "expectedLayer")
                || v.Stage != Str(p, "stage") || v.ProduceId != Str(p, "produceId") || v.IdolId != Str(p, "idolCardId"))
                return Blocked("formation target, deck or layer changed");
            string op = Str(p, "op");
            if (op == "select_memories")
                return v.Stage == "selection_memory_select" ? SelectSelectionMemory(v, p) : SelectMemories(v, p);
            if (op == "auto" && Ready(v.Auto))
            {
                if (v.Stage == "memory_select") ClearSolverSelectedMemory();
                var task = v.Recommend().GetAwaiter();
                requestId = Guid.NewGuid().ToString("N");
                deadline = Environment.TickCount64 + 30000;
                resultDeck = failure = null;
                pending = () =>
                {
                    if (!task.IsCompleted) return false;
                    task.GetResult();
                    v.Refresh();
                    var current = Inspect();
                    if (current == null || current.Stage != v.Stage || current.ProduceId != v.ProduceId
                        || current.IdolId != v.IdolId) throw new InvalidOperationException("formation changed");
                    if (v.Stage == "support_select" && current.SupportRecommended) resultDeck = current.Support;
                    if (v.Stage == "memory_select" && current.MemoryRecommended) resultDeck = current.Memory;
                    if (resultDeck == null) failure = "no valid recommended deck";
                    return true;
                };
                return new { status = "requested", message = "auto formation requested", requestId };
            }
            var button = op switch
            {
                "next" => v.Next,
                "continue_without_rental" => v.Continue,
                "start" when (v.IsHifFinalRound
                        ? IsSolverSelectedMemory(v)
                        : (v.SupportRecommended && (v.MemoryRecommended || IsSolverSelectedMemory(v))))
                    && !string.IsNullOrEmpty(v.Memory) && v.ApCost == Int(p, "apCost", -1) => v.Start,
                _ => null
            };
            if (!Ready(button)) return Blocked(v.Problem ?? "formation control unavailable: " + op);
            return PresenterUtil.Press(button, op + ": ", "formation control unavailable");
        }

        private static object SelectSelectionMemory(View v, JsonElement p)
        {
            if (v.Stage != "selection_memory_select" || v.Layer != "(none)"
                || v.IdolPresenter == null || v.IdolModel == null || v.SelectInfo == null)
                return Blocked("select_memories requires foreground selection_memory_select with no active layer");

            if (v.IdolModel.IsTransitioning || v.IdolModel.IsBlockSetCurrentCard)
                return Blocked("selection_memory_select is transitioning");

            if (p.ValueKind != JsonValueKind.Object || !p.TryGetProperty("memoryIds", out var idsEl)
                || idsEl.ValueKind != JsonValueKind.Array)
                return Blocked("select_memories requires memoryIds string array");

            var memoryIds = new List<string>();
            foreach (var item in idsEl.EnumerateArray())
            {
                if (item.ValueKind != JsonValueKind.String)
                    return Blocked("memoryIds must contain only strings");
                string id = item.GetString() ?? "";
                if (string.IsNullOrWhiteSpace(id))
                    return Blocked("memoryIds contains empty ID");
                memoryIds.Add(id);
            }
            if (memoryIds.Count != 1)
                return Blocked($"HIF Main selection_memory_select requires exactly 1 memoryId, got {memoryIds.Count}");

            string targetId = memoryIds[0];
            var all = GetAvailableSelectionMemories(v.IdolModel);
            ISelectionMemory target = null;
            for (int i = 0; i < all.Count; i++)
            {
                if (string.Equals(all[i].Id, targetId, StringComparison.Ordinal))
                {
                    target = all[i];
                    break;
                }
            }
            if (target == null)
                return Blocked("owned selection memory not found: " + targetId);
            if (!string.Equals(target.IdolCardId, v.IdolId, StringComparison.OrdinalIgnoreCase))
                return Blocked($"selection memory idol mismatch: memory={target.IdolCardId}, target={v.IdolId}");
            if (!IsSelectionMemorySelectable(target, v.SelectInfo))
                return Blocked("selection memory is not selectable for this produce: " + targetId);

            // Fast path: requested SelectionMemory is already selected.
            if (!string.IsNullOrEmpty(v.Memory) && string.Equals(v.SelectionMemoryId, targetId, StringComparison.Ordinal))
            {
                RecordSolverSelectedMemory(v.ProduceId, v.IdolId, v.Memory);
                return new
                {
                    status = "completed",
                    message = "selection memory already equipped",
                    selectedDeck = v.Memory,
                    selectionMemoryId = targetId,
                    memoryIds
                };
            }

            var prev = v.IdolModel.CurrentSelectionMemory?.Value ?? v.SelectInfo.SelectionMemory;
            try
            {
                v.IdolModel.SetCurrentSelectionMemory(target);
                if (!string.Equals(v.SelectInfo.SelectionMemory?.Id, targetId, StringComparison.Ordinal))
                    v.SelectInfo.SetSelectionMemory(target);

                var updated = Inspect();
                if (updated == null || updated.Stage != "selection_memory_select"
                    || updated.ProduceId != v.ProduceId || updated.IdolId != v.IdolId
                    || !string.Equals(updated.SelectionMemoryId, targetId, StringComparison.Ordinal)
                    || string.IsNullOrEmpty(updated.Memory))
                    throw new InvalidOperationException("post-apply selection memory state mismatch");

                RecordSolverSelectedMemory(updated.ProduceId, updated.IdolId, updated.Memory);
                return new
                {
                    status = "completed",
                    message = "selected 1 selection memory",
                    selectedDeck = updated.Memory,
                    selectionMemoryId = targetId,
                    memoryIds
                };
            }
            catch (Exception e)
            {
                try
                {
                    if (prev != null)
                    {
                        v.IdolModel.SetCurrentSelectionMemory(prev);
                        if (!string.Equals(v.SelectInfo.SelectionMemory?.Id, prev.Id, StringComparison.Ordinal))
                            v.SelectInfo.SetSelectionMemory(prev);
                    }
                }
                catch { }
                return Failed("select_memories failed: " + e.Message);
            }
        }

        private static object SelectMemories(View v, JsonElement p)
        {
            if (v.Stage != "memory_select" || v.Layer != "(none)" || v.MemoryPresenter == null
                || v.MemoryDeckEditInfo == null || v.MemoryDeckPanel == null || v.SelectInfo == null)
                return Blocked("select_memories requires foreground memory_select with no active layer");

            if (p.ValueKind != JsonValueKind.Object || !p.TryGetProperty("memoryIds", out var idsEl)
                || idsEl.ValueKind != JsonValueKind.Array)
                return Blocked("select_memories requires memoryIds string array");

            int slotLimitCount = v.SlotLimitCount > 0 ? v.SlotLimitCount : 4;
            var memoryIds = new List<string>();
            var seenIds = new HashSet<string>(StringComparer.Ordinal);
            foreach (var item in idsEl.EnumerateArray())
            {
                if (item.ValueKind != JsonValueKind.String)
                    return Blocked("memoryIds must contain only strings");
                string id = item.GetString() ?? "";
                if (string.IsNullOrWhiteSpace(id))
                    return Blocked("memoryIds contains empty ID");
                if (!seenIds.Add(id))
                    return Blocked("duplicate memoryId: " + id);
                memoryIds.Add(id);
            }
            if (memoryIds.Count < 1 || memoryIds.Count > slotLimitCount)
                return Blocked($"memoryIds count must be 1..{slotLimitCount}, got {memoryIds.Count}");

            var inventory = UserDataManager.UserMemoryList;
            if (inventory == null) return Unavailable("user memory inventory unavailable");

            var resolved = new List<UserMemory>(memoryIds.Count);
            foreach (string id in memoryIds)
            {
                var um = inventory.FindById(id);
                if (um == null)
                    return Blocked("owned memory not found: " + id);
                if (!IsMemorySelectable(um, v.SelectInfo))
                    return Blocked("memory is not selectable for this produce: " + id);
                resolved.Add(um);
            }

            var memories = v.MemoryDeckEditInfo;
            var mp = v.MemoryDeckPanel;
            var presenter = v.MemoryPresenter;
            var currentDeck = memories.CurrentDeck;
            if (currentDeck == null) return Unavailable("current memory deck unavailable");

            // Fast path: exact requested owned memories are already equipped in order.
            var existingSlots = ReadDeckMemorySlots(currentDeck);
            if (!string.IsNullOrEmpty(v.Memory) && MatchesRequestedMemoryIds(existingSlots, memoryIds))
            {
                RecordSolverSelectedMemory(v.ProduceId, v.IdolId, v.Memory);
                return new
                {
                    status = "completed",
                    message = $"memories already equipped ({memoryIds.Count})",
                    selectedDeck = v.Memory,
                    memoryIds
                };
            }

            // Snapshot current deck for atomic rollback on any error or verification mismatch.
            var backup = new List<(int pos, IProduceMemory item)>();
            if (currentDeck.Resources != null)
            {
                for (int i = 0; i < currentDeck.Resources.Count; i++)
                {
                    var item = currentDeck.Resources[i];
                    var pm = item?.TryCast<ProduceMemory>();
                    if (pm != null) backup.Add((pm.Position, item));
                }
            }
            var prevRecommendType = currentDeck.RecommendType;
            int prevResourcePos = memories.CurrentResourcePosition;

            try
            {
                ClearCurrentMemoryDeck(memories, currentDeck);
                for (int i = 0; i < resolved.Count; i++)
                {
                    int pos = memories.GetFirstEmptyPosition(slotLimitCount);
                    if (pos < 0)
                        throw new InvalidOperationException("no empty memory slot available at index " + i);
                    memories.SetCurrentResourcePosition(pos);
                    var pm = new ProduceMemory(resolved[i].Cast<IUserMemory>(), pos).Cast<IProduceMemory>();
                    memories.SetResource(pm, DeckRecommendType.Manual);
                }
                memories.UpdateResourceProduceParameter();
                mp.UpdateCurrentDeck();
                try { presenter.UpdateDeckPanelInfo(); } catch { }
                try { presenter.UpdateView(); } catch { }

                var updated = Inspect();
                if (updated == null || updated.Stage != "memory_select" || updated.ProduceId != v.ProduceId
                    || updated.IdolId != v.IdolId || string.IsNullOrEmpty(updated.Memory))
                    throw new InvalidOperationException("post-apply formation state invalid or contains rental");

                var verifiedSlots = ReadDeckMemorySlots(updated.MemoryDeckEditInfo.CurrentDeck);
                if (!MatchesRequestedMemoryIds(verifiedSlots, memoryIds))
                    throw new InvalidOperationException("post-apply equipped memoryIds did not match request");

                RecordSolverSelectedMemory(updated.ProduceId, updated.IdolId, updated.Memory);
                return new
                {
                    status = "completed",
                    message = $"selected {memoryIds.Count} memories",
                    selectedDeck = updated.Memory,
                    memoryIds
                };
            }
            catch (Exception e)
            {
                try
                {
                    ClearCurrentMemoryDeck(memories, currentDeck);
                    for (int i = 0; i < backup.Count; i++)
                    {
                        memories.SetCurrentResourcePosition(backup[i].pos);
                        memories.SetResource(backup[i].item, prevRecommendType);
                    }
                    currentDeck.RecommendType = prevRecommendType;
                    memories.SetCurrentResourcePosition(prevResourcePos);
                    memories.UpdateResourceProduceParameter();
                    mp.UpdateCurrentDeck();
                    try { presenter.UpdateDeckPanelInfo(); } catch { }
                    try { presenter.UpdateView(); } catch { }
                }
                catch { }
                return Failed("select_memories failed: " + e.Message);
            }
        }

        private static void ClearCurrentMemoryDeck(
            ProduceMemoryDeckEditInfo memories,
            ProduceDeck<IProduceMemory> deck)
        {
            memories.ClearResource();
            if (deck.Resources == null || deck.Resources.Count == 0) return;
            var positions = new List<int>(deck.Resources.Count);
            for (int i = 0; i < deck.Resources.Count; i++)
            {
                var pm = deck.Resources[i]?.TryCast<ProduceMemory>();
                if (pm != null) positions.Add(pm.Position);
            }
            for (int i = 0; i < positions.Count; i++)
                deck.RemoveResource(positions[i]);
            if (deck.Resources.Count > 0)
                throw new InvalidOperationException("failed to clear existing memory deck slots");
        }

        private static List<(int position, string memoryId, bool isRental)> ReadDeckMemorySlots(
            ProduceDeck<IProduceMemory> deck)
        {
            var list = new List<(int position, string memoryId, bool isRental)>();
            if (deck?.Resources == null) return list;
            for (int i = 0; i < deck.Resources.Count; i++)
            {
                var pm = deck.Resources[i]?.TryCast<ProduceMemory>();
                if (pm == null || string.IsNullOrEmpty(pm.ResourceId)) continue;
                list.Add((pm.Position, pm.ResourceId, pm.IsRental));
            }
            list.Sort((a, b) => a.position.CompareTo(b.position));
            return list;
        }

        private static bool MatchesRequestedMemoryIds(
            List<(int position, string memoryId, bool isRental)> slots,
            List<string> requested)
        {
            if (slots.Count != requested.Count) return false;
            for (int i = 0; i < requested.Count; i++)
            {
                if (slots[i].isRental || !string.Equals(slots[i].memoryId, requested[i], StringComparison.Ordinal))
                    return false;
            }
            return true;
        }

        private static bool IsZeroBasedSlotPosition(
            ProduceMemoryDeckEditInfo memories,
            int slotLimitCount,
            ProduceDeck<IProduceMemory> deck)
        {
            try
            {
                int rentalPos = memories.RentalResourcePosition;
                if (rentalPos == slotLimitCount - 1) return true;
                if (rentalPos == slotLimitCount) return false;
            }
            catch { }
            if (deck?.Resources != null)
            {
                for (int i = 0; i < deck.Resources.Count; i++)
                {
                    var pm = deck.Resources[i]?.TryCast<ProduceMemory>();
                    if (pm != null && pm.Position == 0) return true;
                }
            }
            return false;
        }

        private static bool IsMemorySelectable(UserMemory memory, ProduceSelectInfo info)
        {
            if (memory == null || string.IsNullOrEmpty(memory.UserMemoryId) || !memory.IsMemory)
                return false;
            var im = memory.Cast<IUserMemory>();
            var memEvent = UserMemoryDataExtensions.GetEventModeType(im);
            var infoEvent = info.EventModeType;
            if (infoEvent == ProduceEventModeType.None)
                return memEvent == ProduceEventModeType.None && !UserMemoryDataExtensions.IsEventMemory(im);
            return memEvent == ProduceEventModeType.None || memEvent == infoEvent;
        }

        private static List<object> ReadSupportCards(ProduceSelectInfo info)
        {
            var list = new List<object>();
            var deck = info.CurrentSupportCardDeck ?? info.SupportCardDeckEditInfo?.CurrentDeck;
            if (deck?.Resources == null) return list;
            var entries = new List<ProduceSupportCard>();
            for (int i = 0; i < deck.Resources.Count; i++)
            {
                var c = deck.Resources[i]?.TryCast<ProduceSupportCard>();
                if (c != null && !string.IsNullOrEmpty(c.ResourceId)) entries.Add(c);
            }
            entries.Sort((a, b) => a.Position.CompareTo(b.Position));
            for (int i = 0; i < entries.Count; i++)
            {
                var c = entries[i];
                int permil = 0;
                try
                {
                    var skills = c.GetPlayingProduceSkillList();
                    if (skills != null)
                    {
                        for (int s = 0; s < skills.Count; s++)
                        {
                            var effects = skills[s]?.GetProduceEffectList();
                            if (effects == null) continue;
                            for (int e = 0; e < effects.Count; e++)
                            {
                                var eff = effects[e];
                                if (eff != null && eff.ProduceEffectType == ProduceEffectType.SupportCardProduceCardUpgradeProbabilityUp)
                                    permil += eff.EffectValueMin;
                            }
                        }
                    }
                }
                catch { }
                list.Add(new
                {
                    number = c.Position,
                    supportCardId = c.ResourceId,
                    permil
                });
            }
            return list;
        }

        private static (List<object> baseDeck, List<object> baseItems, Il2CppSystem.Collections.Generic.List<IProduceCardData> openingCards)
            ReadInitialResources(ProduceSelectInfo info)
        {
            var baseDeck = new List<object>();
            var baseItems = new List<object>();
            var openingCards = new Il2CppSystem.Collections.Generic.List<IProduceCardData>();
            var seenItemIds = new HashSet<string>(StringComparer.Ordinal);
            try
            {
                var resources = info.GetInitialResourceList(true);
                if (resources == null) return (baseDeck, baseItems, openingCards);
                var col = resources.Cast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<ProduceSelectResourceData>>();
                int count = col.Count;
                for (int i = 0; i < count; i++)
                {
                    var res = resources[i];
                    if (res == null) continue;
                    var card = res.ProduceCard;
                    if (card != null && !string.IsNullOrEmpty(card.Id))
                    {
                        openingCards.Add(card);
                        var cardData = card.TryCast<ProduceCardData>();
                        int customizeCount = cardData != null ? cardData.CustomizeCount : card.CustomizeCount;
                        List<string> grows = cardData != null
                            ? DeckForecast.GrowIds(cardData, customizeCount, cardData.CustomizeCountAll == 0)
                            : new List<string>();
                        baseDeck.Add(new
                        {
                            id = card.Id,
                            upgradeCount = card.UpgradeCount,
                            customizeCount,
                            customizeGrowEffectIds = grows
                        });
                    }
                    var item = res.ProduceItem;
                    if (item != null && !string.IsNullOrEmpty(item.Id) && seenItemIds.Add(item.Id))
                    {
                        baseItems.Add(new { id = item.Id, fireCount = 0 });
                    }
                }
            }
            catch { }
            return (baseDeck, baseItems, openingCards);
        }

        private static object ReadIdolStats(ProduceMemorySelectScreenPresenter presenter, ProduceSelectInfo info)
        {
            IProduceParameter param = null;
            try { param = info.GetMemoryBaseParameter(); } catch { }
            if (param == null)
            {
                try { param = presenter._model?.BaseParameter; } catch { }
            }
            int vocal = 0, dance = 0, visual = 0, maxStamina = 0;
            int voGrowth = 0, daGrowth = 0, viGrowth = 0;
            if (param != null)
            {
                vocal = param.ProduceVocalStatusUp;
                dance = param.ProduceDanceStatusUp;
                visual = param.ProduceVisualStatusUp;
                maxStamina = param.ProduceStaminaStatusUp;
                voGrowth = param.ProduceVocalGrowthRatePermil;
                daGrowth = param.ProduceDanceGrowthRatePermil;
                viGrowth = param.ProduceVisualGrowthRatePermil;
            }
            int limit = 0;
            try { limit = info.Produce.IdolCardParameterGrowthLimit; } catch { }
            int beforeAuditionRefreshRecoveryPermil = 500;
            try
            {
                var setting = info.Produce.GetProduceSetting();
                if (setting != null && setting.BeforeAuditionRefreshStaminaRecoveryPermil >= 0)
                    beforeAuditionRefreshRecoveryPermil = setting.BeforeAuditionRefreshStaminaRecoveryPermil;
            }
            catch { }
            return new
            {
                vocal,
                dance,
                visual,
                maxStamina,
                vocalGrowthRatePermil = voGrowth,
                danceGrowthRatePermil = daGrowth,
                visualGrowthRatePermil = viGrowth,
                vocalLimit = limit,
                danceLimit = limit,
                visualLimit = limit,
                beforeAuditionRefreshRecoveryPermil
            };
        }

        private static HashSet<string> ReadDisabledCardIds(ProduceSelectInfo info)
        {
            var enabled = new HashSet<string>(StringComparer.Ordinal);
            if (info.IsOverrideConversions && info.OverrideConvertProduceCardIds != null)
            {
                var col = info.OverrideConvertProduceCardIds.Cast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<string>>();
                for (int i = 0; i < col.Count; i++)
                {
                    string id = info.OverrideConvertProduceCardIds[i];
                    if (!string.IsNullOrEmpty(id)) enabled.Add(id);
                }
            }
            else
            {
                var userConvs = UserDataManager.UserProduceCardConversionList?.GetAll();
                if (userConvs != null)
                {
                    foreach (var row in userConvs)
                    {
                        if (row != null && row.Enable && !string.IsNullOrEmpty(row.AfterProduceCardId))
                            enabled.Add(row.AfterProduceCardId);
                    }
                }
            }
            var disabled = new HashSet<string>(StringComparer.Ordinal);
            var pairs = MasterManager.ProduceCardConversionMaster?
                .GetAllWithSortByKey(ProduceCardConversionSortType.BeforeProduceCardId_Asc);
            if (pairs != null)
            {
                foreach (var pair in pairs)
                {
                    if (pair == null) continue;
                    string after = pair.AfterProduceCardId;
                    string chosen = enabled.Contains(after) ? pair.BeforeProduceCardId : after;
                    if (!string.IsNullOrEmpty(chosen)) disabled.Add(chosen);
                }
            }
            return disabled;
        }

        private static (object statBonus, List<object> items, List<string> examStatusEnchantIds)
            ReadMemoryAbilityEffects(UserMemory memory, ProduceGroup produceGroup)
        {
            int vocal = 0, dance = 0, visual = 0, maxStamina = 0;
            int voGrowth = 0, daGrowth = 0, viGrowth = 0, producePoint = 0;
            var items = new List<object>();
            var seenItems = new HashSet<string>(StringComparer.Ordinal);
            var enchants = new List<string>();
            bool hasDisabledAbility = false;

            var im = memory.Cast<IUserMemory>();
            var abilities = UserMemoryDataExtensions.GetProduceAbilityList(im);
            if (abilities != null)
            {
                var col = abilities.Cast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<MemoryAbility>>();
                int count = col.Count;
                for (int i = 0; i < count; i++)
                {
                    var ability = abilities[i];
                    if (ability == null) continue;
                    if (produceGroup != null && ability.IsDisabledForProduceGroup(produceGroup))
                    {
                        hasDisabledAbility = true;
                        continue;
                    }
                    var skill = ability.ProduceSkill;
                    if (skill == null) continue;
                    AccumulateSkillPair(skill, skill.GetProduceEffect1(), skill.GetProduceTrigger1(),
                        ref vocal, ref dance, ref visual, ref maxStamina,
                        ref voGrowth, ref daGrowth, ref viGrowth, ref producePoint,
                        items, seenItems, enchants);
                    AccumulateSkillPair(skill, skill.GetProduceEffect2(), skill.GetProduceTrigger2(),
                        ref vocal, ref dance, ref visual, ref maxStamina,
                        ref voGrowth, ref daGrowth, ref viGrowth, ref producePoint,
                        items, seenItems, enchants);
                    AccumulateSkillPair(skill, skill.GetProduceEffect3(), skill.GetProduceTrigger3(),
                        ref vocal, ref dance, ref visual, ref maxStamina,
                        ref voGrowth, ref daGrowth, ref viGrowth, ref producePoint,
                        items, seenItems, enchants);
                }
            }

            // When all abilities on this memory apply to the current ProduceGroup,
            // prefer the game's own cached AbilityProduceParameter totals for the
            // 7 core stats/growth rates so nothing is missed.
            if (!hasDisabledAbility)
            {
                vocal = memory.ProduceVocalStatusUp;
                dance = memory.ProduceDanceStatusUp;
                visual = memory.ProduceVisualStatusUp;
                maxStamina = memory.ProduceStaminaStatusUp;
                voGrowth = memory.ProduceVocalGrowthRatePermil;
                daGrowth = memory.ProduceDanceGrowthRatePermil;
                viGrowth = memory.ProduceVisualGrowthRatePermil;
            }

            return (
                new
                {
                    vocal,
                    dance,
                    visual,
                    maxStamina,
                    vocalGrowthRatePermil = voGrowth,
                    danceGrowthRatePermil = daGrowth,
                    visualGrowthRatePermil = viGrowth,
                    producePoint
                },
                items,
                enchants
            );
        }

        private static void AccumulateSkillPair(
            ProduceSkill skill,
            ProduceEffect effect,
            ProduceTrigger trigger,
            ref int vocal, ref int dance, ref int visual, ref int maxStamina,
            ref int voGrowth, ref int daGrowth, ref int viGrowth, ref int producePoint,
            List<object> items, HashSet<string> seenItems, List<string> enchants)
        {
            if (effect == null) return;
            bool initial = false;
            try { initial = skill.CheckInitialAdditionEffect(effect, trigger); } catch { }
            if (!initial)
            {
                initial = trigger == null || trigger.PhaseType == ProducePhaseType.ProduceStart
                    || trigger.PhaseType == ProducePhaseType.Unknown;
            }
            var ty = effect.ProduceEffectType;
            int val = effect.EffectValueMin != 0 ? effect.EffectValueMin : effect.EffectValueMax;
            if (initial)
            {
                switch (ty)
                {
                    case ProduceEffectType.VocalAddition: vocal += val; break;
                    case ProduceEffectType.VocalDown: vocal -= val; break;
                    case ProduceEffectType.DanceAddition: dance += val; break;
                    case ProduceEffectType.DanceDown: dance -= val; break;
                    case ProduceEffectType.VisualAddition: visual += val; break;
                    case ProduceEffectType.VisualDown: visual -= val; break;
                    case ProduceEffectType.MaxStaminaAddition: maxStamina += val; break;
                    case ProduceEffectType.MaxStaminaReduceFix: maxStamina -= val; break;
                    case ProduceEffectType.VocalGrowthRateAddition: voGrowth += val; break;
                    case ProduceEffectType.VocalGrowthRateDown: voGrowth -= val; break;
                    case ProduceEffectType.DanceGrowthRateAddition: daGrowth += val; break;
                    case ProduceEffectType.DanceGrowthRateDown: daGrowth -= val; break;
                    case ProduceEffectType.VisualGrowthRateAddition: viGrowth += val; break;
                    case ProduceEffectType.VisualGrowthRateDown: viGrowth -= val; break;
                    case ProduceEffectType.ProducePointAddition: producePoint += val; break;
                    case ProduceEffectType.ProduceReward:
                    case ProduceEffectType.ProduceRewardSet:
                        var rewards = effect.ProduceRewards;
                        if (rewards != null)
                        {
                            for (int r = 0; r < rewards.Count; r++)
                            {
                                var rw = rewards[r];
                                if (rw == null || string.IsNullOrEmpty(rw.ResourceId)) continue;
                                if (rw.ResourceType is ProduceResourceType.ProduceItem
                                    or ProduceResourceType.IdolCardProduceItem
                                    or ProduceResourceType.SupportCardProduceItem)
                                {
                                    if (seenItems.Add(rw.ResourceId))
                                        items.Add(new { id = rw.ResourceId, fireCount = 0 });
                                }
                            }
                        }
                        break;
                }
            }
            if (ty is ProduceEffectType.ExamStatusEnchant
                or ProduceEffectType.ExamPermanentAuditionStatusEnchant
                or ProduceEffectType.ExamPermanentLessonStatusEnchant)
            {
                string eid = effect.ProduceExamStatusEnchantId;
                if (!string.IsNullOrEmpty(eid)) enchants.Add(eid);
            }
        }

        private static List<object> ReadMemoryProduceCards(
            UserMemory memory,
            ProduceSelectInfo info,
            ProducePlanType planType,
            int producerLevel,
            Il2CppSystem.Collections.Generic.IReadOnlyList<IProduceCardData> openingCards,
            Il2CppSystem.Collections.Generic.IReadOnlyList<string> external,
            HashSet<string> disabledCardSet)
        {
            var list = new List<object>();
            var card = memory.ProduceProduceCard;
            var phase = memory.ProduceCardPhaseType;
            if (card == null || string.IsNullOrEmpty(card.Id)) return list;
            if (phase != ProduceMemoryProduceCardPhaseType.ProduceStart
                && phase != ProduceMemoryProduceCardPhaseType.EndAuditionMid)
                return list;

            bool disabled = disabledCardSet.Contains(card.Id);
            try
            {
                disabled |= ProduceUtility.IsDisabledConversion(
                    card, info.IsOverrideConversions, info.OverrideConvertProduceCardIds);
            }
            catch { }

            var source = new ProduceMemory(memory.Cast<IUserMemory>(), 0).Cast<IProduceMemory>();
            bool valid = phase switch
            {
                ProduceMemoryProduceCardPhaseType.ProduceStart => ProduceUtility.IsValidProduceStartMemoryProduceCard(
                    source, producerLevel, info.IsEventMode, planType, info.UserIdolCard, info.IsResearch, external, disabled),
                ProduceMemoryProduceCardPhaseType.EndAuditionMid => ProduceUtility.IsValidAuditionMidMemoryProduceCard(
                    source, producerLevel, info.IsEventMode, planType, openingCards, info.UserIdolCard, info.IsResearch, external, disabled),
                _ => false
            };
            if (!valid) return list;

            int customizeCount = card.CustomizeCount;
            var grows = DeckForecast.GrowIds(card, customizeCount, card.CustomizeCountAll == 0);
            list.Add(new
            {
                id = card.Id,
                upgradeCount = card.UpgradeCount,
                customizeCount,
                customizeGrowEffectIds = grows,
                phase = phase.ToString(),
                valid = true,
                noDeckDuplication = card.NoDeckDuplication
            });
            return list;
        }

        private static View Inspect()
        {
            var screen = GameReaders.TopScreen();
            var layers = ScreenLayerManager.Instance;
            if (screen == null || layers == null || GameReaders.DetectLoading()
                || GameReaders.GoNamedActive("ErrorSheet(Clone)")
                || UserDataManager.UserProduceProgress?.IsInProgress == true) return null;
            var support = screen.TryCast<ProduceSupportCardSelectScreenPresenter>();
            var memory = screen.TryCast<ProduceMemorySelectScreenPresenter>();
            var start = screen.TryCast<ProduceStartScreenPresenter>();
            var idol = screen.TryCast<ProduceIdolSelectScreenPresenter>();
            if (idol != null && idol._model?.IsHifFinalRound != true) idol = null;
            if (support == null && memory == null && start == null && idol == null) return null;

            var info = support?._model?.SelectInfo ?? memory?._model?.SelectInfo
                ?? start?._model?.SelectInfo ?? idol?._model?.SelectInfo;
            if (string.IsNullOrEmpty(info?.Produce?.Id) || string.IsNullOrEmpty(info.ProduceGroup?.Id)) return null;

            bool isHifFinal = (idol != null && idol._model.IsHifFinalRound)
                || info.Produce.ProduceSplitType == ProduceSplitType.Final;
            var currentSm = isHifFinal
                ? (idol != null ? (idol._model.CurrentSelectionMemory?.Value ?? info.SelectionMemory) : info.SelectionMemory)
                : null;
            var rawCard = idol != null
                ? (idol._model.CurrentCard?.Value ?? info.UserIdolCard)
                : info.UserIdolCard;
            var card = rawCard?.TryCast<IUserCardInfo>();
            string idolId = rawCard?.TryCast<UserIdolCard>()?.IdolCardId
                ?? card?.CardId
                ?? currentSm?.IdolCardId;
            if (string.IsNullOrEmpty(idolId)) return null;

            var v = new View {
                Stage = support != null ? "support_select"
                    : memory != null ? "memory_select"
                    : idol != null ? "selection_memory_select"
                    : "start_confirm",
                ProduceId = info.Produce.Id, GroupId = info.ProduceGroup?.Id, IdolId = idolId,
                CharacterId = MasterManager.IdolCardMaster?.FindByKey(idolId)?.CharacterId,
                IsHifFinalRound = isHifFinal,
                SlotLimitCount = isHifFinal ? 1 : 0,
                SelectionMemoryId = currentSm?.Id ?? "",
                MemoryPresenter = memory,
                IdolPresenter = idol,
                IdolModel = idol?._model,
                SelectInfo = info,
                UserCardInfo = card
            };
            var supports = support != null ? support._model.DeckEditInfo : info.SupportCardDeckEditInfo;
            var memories = memory != null ? memory._model.DeckEditInfo : info.MemoryDeckEditInfo;
            v.MemoryDeckEditInfo = memories;
            var sup = supports?.CurrentDeck;
            var mem = memories?.CurrentDeck;
            var cards = new List<string>();
            var slots = new List<string>();
            bool owned = true;
            if (!isHifFinal)
            {
                if (sup?.Resources != null)
                    foreach (var item in sup.Resources)
                    {
                        if (item == null) continue;
                        var c = item.TryCast<ProduceSupportCard>();
                        if (string.IsNullOrEmpty(c?.ResourceId)) return null;
                        cards.Add($"{c.Position}:{c.ResourceId}:{c.IsRental}:{c.PublicUserId}");
                    }
                if (mem?.Resources != null)
                    foreach (var item in mem.Resources)
                    {
                        if (item == null) continue;
                        var c = item.TryCast<ProduceMemory>();
                        if (string.IsNullOrEmpty(c?.ResourceId)) return null;
                        owned &= !c.IsRental;
                        slots.Add($"{c.Position}:{c.ResourceId}:{c.IsRental}");
                    }
                if (cards.Count > 0 && card != null && supports != null && supports.IsValidDeck(card.PlanType))
                    v.Support = Digest(new { sup.Number, cards });
                if (slots.Count > 0 && owned) v.Memory = Digest(new { mem.Number, slots });
                v.SupportRecommended = sup?.RecommendType == DeckRecommendType.Recommend;
                v.MemoryRecommended = mem?.RecommendType == DeckRecommendType.Recommend;
            }
            else if (currentSm != null && !string.IsNullOrEmpty(currentSm.Id)
                && string.Equals(currentSm.IdolCardId, idolId, StringComparison.OrdinalIgnoreCase))
            {
                v.Memory = Digest(new { selectionMemoryId = currentSm.Id, idolCardId = idolId, produceId = v.ProduceId });
            }

            var layer = layers.GetTopLayer()?.TryCast<ScreenLayerPresenterBase>();
            if (layers.HasActive && layer == null) return null;
            if (layer != null)
            {
                v.Layer = PresenterUtil.GetIl2CppTypeName(layer);
                var prompt = layer.TryCast<ProduceMemorySelectRentalEnableConfirmSheetPresenter>();
                if (memory == null || prompt == null || v.Memory == null)
                    v.Problem = "未处理的编成弹窗 " + v.Layer;
                else if (PresenterUtil.IsSheetReady(prompt)
                    && PresenterUtil.ReadModel<ProduceMemorySelectRentalEnableConfirmSheetModel>(prompt)?.ProduceGroupId == v.GroupId)
                    v.Continue = PresenterUtil.GetSheetCommonView(prompt)?.ExecuteButton;
            }
            else if (start != null)
            {
                if (start._view == null || !Ready(start._view.EnterButton)) return null;
                var boost = v.IsHifFinalRound
                    ? (start._view.HifFinalRoundView?.BoostItemSelector?.Model ?? start._view.BoostItemSelector?.Model)
                    : start._view.BoostItemSelector?.Model;
                bool extraNormalBoost = v.IsHifFinalRound
                    && start._view.BoostItemSelector?.Model?._selectItems?.Count > 0;
                v.ApCost = info.Produce.ActionPointQuantity;
                v.Ap = UserDataManager.UserActionPoint?.CurrentQuantity ?? -1;
                if (start._model.IsFromHifSelectionProduceResult) v.Problem = "选拔结算后的本战需单独确认";
                else if (v.IsHifFinalRound ? v.Memory == null : (v.Support == null || v.Memory == null))
                    v.Problem = v.IsHifFinalRound ? "未选择有效的选拔回忆" : "阵容无效或包含租借回忆卡";
                else if (v.ApCost < 0 || v.Ap < v.ApCost) v.Problem = "AP 不足或消耗未知";
                else if (!int.TryParse(start._view._beforeActionPoint?.text, out int before) || before != v.Ap
                    || !int.TryParse(start._view._afterActionPoint?.text, out int after) || after != before - v.ApCost)
                    v.Problem = "开局画面 AP 变化与剧本消耗不符";
                else if (boost?._selectItems?.Count != 0 || extraNormalBoost) v.Problem = "存在额外道具或无法确认道具选择";
                else if (!start._model.IsStartProduce) v.Start = start._view.EnterButton;
            }
            else if (idol != null)
            {
                if (!string.IsNullOrEmpty(v.CharacterId))
                {
                    try
                    {
                        var dis = idol._model.GetDisableData(v.CharacterId);
                        if (dis != null && dis.IsDisable)
                            v.Problem = !string.IsNullOrEmpty(dis.DisableProduceCharacterMessage)
                                ? dis.DisableProduceCharacterMessage
                                : (dis.DisableChallengeModeMessage ?? "该偶像当前不可参加本战");
                    }
                    catch { }
                }
                if (string.IsNullOrEmpty(v.Problem) && !string.IsNullOrEmpty(v.Memory)
                    && !idol._model.IsTransitioning && !idol._model.IsBlockSetCurrentCard)
                {
                    v.Next = idol._view?.EnterButton;
                }
            }
            else
            {
                var sp = support?._deckPanel;
                var mp = memory?._deckPanel;
                v.MemoryDeckPanel = mp;
                if (mp?.Model != null) v.SlotLimitCount = mp.Model.SlotLimitCount;
                if (support != null && (sp?.Model?.DeckEditInfo?.Pointer != supports?.Pointer || sup == null)
                    || memory != null && (mp?.Model?.DeckEditInfo?.Pointer != memories?.Pointer || mem == null)) return null;
                v.Auto = sp != null ? sp.View?.CommonView?.AutoSetButton : mp.View?.CommonView?.AutoSetButton;
                v.Recommend = () =>
                {
                    var options = new DeckEditInfoAutoSetParam {
                        SlotCount = sp != null ? sp.Model.SlotLimitCount : mp.Model.SlotLimitCount,
                        CardPlanType = card.PlanType, MemoryPlanType = mp != null ? mp.Model.PlanType : card.PlanType,
                        IsRentalEnabled = sp != null && sp.Model.IsRentalEnabled,
                        IsHighScoreRush = info.IsHighScoreRush, IsResearch = info.IsResearch,
                        ProduceGroupId = v.GroupId, AuditionData = info.GetAuditionData()
                    };
                    return sp != null
                        ? supports.AutoSetResourceAsync(options, PresenterUtil.GetCt(sp))
                        : memories.AutoSetResourceAsync(options, PresenterUtil.GetCt(mp));
                };
                int number = sp != null ? sup.Number : mem.Number;
                v.Refresh = () =>
                {
                    if (GameReaders.TopScreen() != screen || (sp != null
                        ? sp.Model.DeckEditInfo.CurrentDeck.Number : mp.Model.DeckEditInfo.CurrentDeck.Number) != number)
                        throw new InvalidOperationException("formation screen or deck changed");
                    if (sp != null) sp.UpdateCurrentDeck();
                    else mp.UpdateCurrentDeck();
                };
                if (support != null && v.Support != null) v.Next = support._view?.EnterButton;
                if (memory != null && v.Memory != null) v.Next = memory._view?.EnterButton;
            }
            v.Guard = Digest(new { screen = screen.GetInstanceID(), layer = layer?.GetInstanceID(),
                v.Stage, v.ProduceId, v.IdolId, s = sup?.Number, m = mem?.Number, cards, slots,
                sel = v.SelectionMemoryId, v.SupportRecommended, v.MemoryRecommended, v.ApCost, v.Ap });
            return v;
        }
    }
}
