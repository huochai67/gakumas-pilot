using System;
using System.Collections.Generic;
using System.Reflection;
using System.Text;
using System.Text.Json;
using Campus.ADV;
using Campus.Common.Proto.Client.Enums;
using Campus.InGame;
using Campus.InGame.Produce;
using UnityEngine;
using AuditionDifficulty = Campus.Common.Proto.Client.Master.ProduceStepAuditionDifficulty;
using IdolCard = Campus.Common.Proto.Client.Master.IdolCard;

namespace GakumasPilotBridge
{
    internal static class ProduceBridge
    {
        internal static string StepKind(ProduceStepType t)
        {
            switch (t)
            {
                case ProduceStepType.AuditionMid1:
                case ProduceStepType.AuditionMid2:
                case ProduceStepType.AuditionFinal:
                    return "exam";
                case ProduceStepType.Shop:
                    return "shop";
                case ProduceStepType.Business:
                case ProduceStepType.EventBusiness:
                case ProduceStepType.Present:
                case ProduceStepType.FanPresent:
                case ProduceStepType.EventActivity:
                    return "outing";
                case ProduceStepType.Customize:
                    return "customize";
                case ProduceStepType.Refresh:
                    return "refresh";
                case ProduceStepType.Interval:
                    return "interval";
                default:
                    string name = t.ToString();
                    if (name.IndexOf("Lesson", StringComparison.Ordinal) >= 0) return "lesson";
                    if (name.IndexOf("Event", StringComparison.Ordinal) >= 0) return "event";
                    return t == ProduceStepType.Unknown ? "" : "other";
            }
        }

        // ---- Readers --------------------------------------------------------

        private static void ReadRefreshLimit(
            Campus.Common.Proto.Client.Transaction.UserProduceProgress p,
            out bool hasRefreshLimit,
            out int remainRefresh,
            out bool refreshLimitReached)
        {
            hasRefreshLimit = false;
            remainRefresh = -1;
            refreshLimitReached = false;
            if (p == null) return;
            try { hasRefreshLimit = p.IsLimitRefreshCount(); } catch { }
            if (hasRefreshLimit)
            {
                try
                {
                    remainRefresh = p.GetRemainRefreshCount();
                    refreshLimitReached = remainRefresh <= 0;
                }
                catch { }
            }
        }

        private static List<string> StepOptions(Campus.Common.Proto.Client.Transaction.UserProduceProgressSchedule entry)
        {
            var options = new List<string>();
            if (entry == null) return options;
            try
            {
                var types = entry.StepTypeList;
                for (int i = 0; types != null && i < 16; i++)
                {
                    ProduceStepType st;
                    try { st = types[i]; } catch { break; }
                    options.Add(st + "|" + StepKind(st));
                }
            }
            catch { }
            return options;
        }

        private static object ReadDeckCard(
            Campus.Common.Proto.Client.Transaction.UserProduceProgressProduceCard card, List<string> errors)
        {
            int number = card.Number;
            List<object> customizes = null;
            int? customizeCount = null;
            List<string> customizeGrowEffectIds = null;
            try
            {
                // Branch IDs are customization keys, NOT grow-effect IDs or path indices.
                var rows = card.Customizes;
                var branches = new List<object>(rows.Count);
                for (int i = 0; i < rows.Count; i++)
                {
                    var row = rows[i];
                    if (string.IsNullOrEmpty(row?.Id))
                        throw new InvalidOperationException("missing branch at " + i);
                    branches.Add(new { id = row.Id, customizeCount = row.CustomizeCount });
                }
                customizes = branches;
            }
            catch (Exception e) { errors.Add($"card {number} customizes: {e.Message}"); }

            try
            {
                // Use the game's resolved instance rather than inferring growth from a master path.
                var data = card.GetProduceCardData();
                if (data == null) throw new InvalidOperationException("no resolved card data");
                customizeCount = data.CustomizeCount;
                customizeGrowEffectIds = DeckForecast.GrowIds(data, customizeCount.Value, customizes?.Count == 0);
            }
            catch (Exception e)
            {
                errors.Add($"card {number} customizeGrowEffectIds: {e.Message}");
                if (!customizeCount.HasValue)
                {
                    try { customizeCount = card.GetCurrentCustomizeCount(); }
                    catch (Exception ex) { errors.Add($"card {number} customizeCount: {ex.Message}"); }
                }
            }
            bool? canCustomize = null;
            try
            {
                canCustomize = !card.Deleted && card.CanCustomize() && !card.IsLockedCustomizeIdolSkillCard();
            }
            catch { }
            return new
            {
                number, id = card.ProduceCardId, upgradeCount = card.UpgradeCount,
                originType = card.OriginType.ToString(),
                customizing = card.Customizing, deleted = card.Deleted,
                canCustomize,
                customizeCount, customizeGrowEffectIds, customizes
            };
        }

        // Read only progress rows, not the customization UI or the account's inventory.
        // Snapshot failure must not change the normal produce_state used by the policy.
        private static object ReadDeckContext(
            Campus.Common.Proto.Client.Transaction.UserProduceProgress p,
            SortedDictionary<int, List<string>> remaining, bool includeForecast, bool isFestival)
        {
            var cards = new List<object>();
            var items = new List<object>();
            var supportCards = new List<object>();
            var errors = new List<string>();
            if (remaining == null) errors.Add("schedule unavailable");
            try
            {
                var all = Campus.Common.User.UserDataManager.UserProduceProgressProduceCardList?.GetAll();
                if (all != null)
                {
                    foreach (var card in all)
                    {
                        if (card == null) { errors.Add("null produce card"); continue; }
                        try { cards.Add(ReadDeckCard(card, errors)); }
                        catch (Exception e) { errors.Add("produce card: " + e.Message); }
                    }
                }
                if (cards.Count == 0) errors.Add("no produce cards");
            }
            catch (Exception e) { errors.Add("cards: " + e.Message); }
            try
            {
                var held = p.ProduceItems;
                var ordinaryIds = isFestival ? new HashSet<string>(StringComparer.Ordinal) : null;
                for (int i = 0; i < held.Count; i++)
                {
                    var slot = held[i];
                    var item = slot.GetProduceItem_();
                    if (item == null) { errors.Add("unresolved item at " + i); continue; }
                    string id = item.Id;
                    ordinaryIds?.Add(id);
                    items.Add(new { id, fireCount = slot.FireCount });
                }
                if (isFestival)
                {
                    // HIF keeps its equipped combinations in separate numbered progress
                    // slots. Never add the base recipes or a saved selection loadout.
                    var custom = Campus.Common.User.UserDataManager.UserProduceProgressProduceCustomizeItemList?.GetAll()
                        ?? throw new InvalidOperationException("custom item slots unavailable");
                    foreach (var slot in custom)
                    {
                        string id = slot.ProduceCustomizeItemId;
                        if (string.IsNullOrEmpty(id) || ordinaryIds.Contains(id)) continue;
                        // Let the game translate the custom slot's TriggerCount to FireCount.
                        var item = new Campus.InGame.Item.ProduceItemData(slot);
                        items.Add(new { id, fireCount = item.FireCount });
                    }
                }
            }
            catch (Exception e) { errors.Add("items: " + e.Message); }
            try
            {
                var supports = Campus.Common.User.UserDataManager.UserProduceProgressSupportCardList?.GetAll();
                if (supports == null) errors.Add("support cards unavailable");
                else foreach (var slot in supports)
                {
                    if (slot == null || string.IsNullOrEmpty(slot.SupportCardId)) continue;
                    supportCards.Add(new
                    {
                        number = slot.Number, supportCardId = slot.SupportCardId,
                        permil = slot.ProduceCardUpgradePermil
                    });
                }
            }
            catch (Exception e) { errors.Add("support cards: " + e.Message); }
            object forecast = null;
            if (includeForecast)
            {
                // A failed optional read cannot invalidate the inventory or affect a click.
                try
                {
                    if (!p.IsInProgress) throw new InvalidOperationException("no produce in progress");
                    var idol = p.GetIdolCard() ?? throw new InvalidOperationException("missing produce idol");
                    forecast = DeckForecast.Read(p, idol.PlanType, ReadFinalExam(idol, p.ProduceId));
                }
                catch (Exception e) { forecast = new { error = e.Message }; }
            }
            return new { cards, items, supportCards, remaining, errors, forecast };
        }

        // Match only the current grade icon (not the adjacent before/next ranks).
        private static ResultGrade DisplayedGrade(ProduceEvaluateScreenView view)
        {
            // Octo and quaunity-global are not project references. Read these verified
            // interop members without requiring their UI base classes at compile time.
            var icon = PresenterUtil.Member(view, "_rank");
            string asset = PresenterUtil.Member(icon, "RequestedAssetBundleName") as string;
            string texture = (PresenterUtil.Member(icon, "Asset") as Texture2D)?.name;
            if (string.IsNullOrEmpty(asset) && string.IsNullOrEmpty(texture)) return ResultGrade.Unknown;
            foreach (ResultGrade grade in Enum.GetValues(typeof(ResultGrade)))
            {
                if (grade == ResultGrade.Unknown) continue;
                for (int i = 0; i < 2; i++)
                {
                    string id = ProduceExtensions.GetResourceId(grade, i != 0);
                    if (!string.IsNullOrEmpty(id) && (asset == id || texture == id)) return grade;
                }
            }
            return ResultGrade.Unknown;
        }

        private static object ReadEvaluation()
        {
            int? score = null;
            string rank = null;
            var sources = new List<string>();
            var reasons = new List<string>();
            void Grade(ResultGrade grade, string origin)
            {
                if (rank != null || grade == ResultGrade.Unknown) return;
                rank = grade.ToString();
                sources.Add(origin);
            }

            try
            {
                var views = UnityEngine.Object.FindObjectsOfType<ProduceEvaluateScreenView>();
                if (views != null && views.Length == 1)
                {
                    var view = views[0];
                    string text = CampusTextValue(PresenterUtil.Member(view, "_score")).Trim();
                    if (System.Text.RegularExpressions.Regex.IsMatch(text, @"^(?:[0-9]+|[0-9]{1,3}(?:,[0-9]{3})+)$")
                        && int.TryParse(text.Replace(",", ""), out int value))
                    {
                        score = value;
                        sources.Add("ProduceEvaluateScreenView._score");
                    }
                    else reasons.Add("unreadable ProduceEvaluate score");
                    Grade(DisplayedGrade(view), "ProduceEvaluateScreenView._rank");
                }
            }
            catch (Exception e) { reasons.Add("ProduceEvaluate: " + e.Message); }

            try
            {
                if (rank == null)
                {
                    var progress = Campus.Common.User.UserDataManager.UserProduceProgress;
                    Grade(progress?.ResultMemory?.Grade ?? ResultGrade.Unknown, "UserProduceProgress.ResultMemory.Grade");
                    Grade(progress?.ResultSelectionMemory?.Grade ?? ResultGrade.Unknown, "UserProduceProgress.ResultSelectionMemory.Grade");
                }
            }
            catch (Exception e) { reasons.Add("result memory: " + e.Message); }

            // ResultLast can outlive progress. Only use records keyed by this result's
            // created memory, never the newest memory, high score or cumulative ProduceScore.
            try
            {
                if (score.HasValue && rank != null)
                    return new { score, rank, source = string.Join("; ", sources), missingReason = (string)null };
                var last = UnityEngine.Object.FindObjectOfType<ProduceResultLastScreenPresenter>()?._param
                    ?? UnityEngine.Object.FindObjectOfType<ProduceResultLastNiaScreenPresenter>()?._param
                    ?? UnityEngine.Object.FindObjectOfType<ProduceResultLastHifScreenPresenter>()?._param
                    ?? UnityEngine.Object.FindObjectOfType<ProduceResultLastHifQualifyScreenPresenter>()?._param;
                var param = last?.TryCast<ProduceResultLastScreenTransitionParam>();
                if (param != null) Grade(param.SummaryGrade, "ProduceResultLastScreenTransitionParam.SummaryGrade");
                string id = param?.ResultEndData?.CreateMemoryId
                    ?? UnityEngine.Object.FindObjectOfType<ProduceResultScreenPresenter>()?._model?.CreateMemoryId;
                if (!string.IsNullOrEmpty(id))
                {
                    var history = UnityEngine.Object.FindObjectOfType<Campus.OutGame.ProduceHistoryOverlayPresenter>()?._produceHistory;
                    if (history?.Memory?.UserMemoryId == id)
                    {
                        if (!score.HasValue)
                        {
                            score = history.Score;
                            sources.Add("ProduceHistory.Score");
                        }
                        Grade(history.Grade, "ProduceHistory.Grade");
                    }
                    if (rank == null)
                    {
                        var memory = Campus.Common.User.UserDataManager.UserMemoryList?.FindById(id);
                        if (memory != null) Grade(memory.Grade, "CreateMemoryId.UserMemory.Grade");
                    }
                }
            }
            catch (Exception e) { reasons.Add("produce result: " + e.Message); }

            if (!score.HasValue) reasons.Add("no evaluation score displayed or matching result history");
            if (rank == null) reasons.Add("no observed result grade");
            return new
            {
                score, rank,
                source = sources.Count == 0 ? null : string.Join("; ", sources),
                missingReason = score.HasValue && rank != null ? null : string.Join("; ", reasons)
            };
        }

        internal static object ReadProduceState(bool includeDeckContext, bool includeEvaluation, bool includeDeckForecast)
        {
            var state = ReadProduceProgress(includeDeckContext || includeDeckForecast, includeDeckForecast);
            if (!includeEvaluation) return state;

            // Preserve the existing anonymous payloads (including no-progress and error)
            // and omit the key entirely on the normal automation path.
            var result = new Dictionary<string, object>();
            foreach (var property in state.GetType().GetProperties())
                result[property.Name] = property.GetValue(state);
            result["evaluation"] = ReadEvaluation();
            return result;
        }

        private static object ReadProduceProgress(bool includeDeckContext, bool includeDeckForecast)
        {
            var currentOptions = new List<string>();
            var selectableOptions = new List<string>();
            string error = "";
            try
            {
                var p = Campus.Common.User.UserDataManager.UserProduceProgress;
                if (p == null)
                {
                    return new
                    {
                        inProgress = false,
                        inProgressStep = false,
                        produceId = "",
                        produceName = "",
                        produceType = "",
                        characterId = "",
                        characterName = "",
                        idolCardId = "",
                        idolCardName = "",
                        status = "",
                        stepType = "",
                        stepKind = "",
                        stepId = "",
                        stepNumber = 0,
                        pendingStepNumber = 0,
                        offeredStepNumber = 0,
                        week = 0,
                        day = 0,
                        stamina = 0,
                        maxStamina = 0,
                        producePoint = 0,
                        produceScore = 0,
                        vocal = 0,
                        dance = 0,
                        visual = 0,
                        vocalGrowthRatePermil = 0,
                        danceGrowthRatePermil = 0,
                        visualGrowthRatePermil = 0,
                        voteCount = 0,
                        star = 0,
                        shopProduceCardUpgradePrice = 0,
                        shopProduceCardDeletePrice = 0,
                        shopRemainRerollCount = 0,
                        intervalRerollPrice = 0,
                        userSelectionMemoryId = "",
                        produceCardRemainSelectRerollCount = 0,
                        produceCardRemainExcludeCount = 0,
                        currentOptions,
                        selectableOptions,
                        refreshAvailable = false,
                        staminaRecoverRatePermil = 0,
                        staminaReduceRatePermil = 0,
                        eventSchoolStaminaPermil = 0,
                        staminaRecoverDisableTurn = 0,
                        refreshRecoveryPermil = 500,
                        beforeAuditionRefreshRecoveryPermil = 0,
                        outingRecoveryPermil = (int?)null,
                        outingFreeRecoveryPermil = (int?)null,
                        eventSchoolStaminaCost = (int?)null,
                        vocalLimit = 0,
                        danceLimit = 0,
                        visualLimit = 0,
                        drinkLimit = 3,
                        isDrinkMax = false,
                        drinks = new List<object>(),
                        error = "no produce in progress"
                    };
                }

                bool inProgress = false; try { inProgress = p.IsInProgress; } catch { }
                bool inProgressStep = false; try { inProgressStep = p.InProgressStep; } catch { }
                string produceId = ""; try { produceId = p.ProduceId ?? ""; } catch { }
                string characterId = ""; try { characterId = p.CharacterId ?? ""; } catch { }
                string idolCardId = ""; try { idolCardId = p.IdolCardId ?? ""; } catch { }
                int producePoint = 0; try { producePoint = p.ProducePoint; } catch { }
                int stamina = 0; try { stamina = p.Stamina; } catch { }
                int maxStamina = 0; try { maxStamina = p.MaxStamina; } catch { }
                int produceScore = 0; try { produceScore = p.ProduceScore; } catch { }
                string status = ""; try { status = p.Status.ToString(); } catch { }
                string stepType = "";
                string stepKind = "";
                try { var st = p.StepType; stepType = st.ToString(); stepKind = StepKind(st); } catch { }
                string stepId = ""; try { stepId = p.StepId ?? ""; } catch { }
                int stepNumber = 0; try { stepNumber = p.StepNumber; } catch { }
                int vocal = 0, dance = 0, visual = 0;
                try { vocal = p.Vocal; } catch { }
                try { dance = p.Dance; } catch { }
                try { visual = p.Visual; } catch { }
                int voGrowth = 0, daGrowth = 0, viGrowth = 0;
                try { voGrowth = p.VocalGrowthRatePermil; } catch { }
                try { daGrowth = p.DanceGrowthRatePermil; } catch { }
                try { viGrowth = p.VisualGrowthRatePermil; } catch { }
                int voteCount = 0, star = 0;
                try { voteCount = p.VoteCount; } catch { }
                try { star = p.Star; } catch { }
                int shopUp = 0, shopDel = 0, shopReroll = 0, intervalRerollPrice = 0, cardReroll = 0, cardExclude = 0;
                string userSelectionMemoryId = "";
                try { shopUp = p.ShopProduceCardUpgradePrice; } catch { }
                try { shopDel = p.ShopProduceCardDeletePrice; } catch { }
                try { shopReroll = p.ShopRemainRerollCount; } catch { }
                try { intervalRerollPrice = p.IntervalRerollPrice; } catch { }
                try { userSelectionMemoryId = p.UserSelectionMemoryId ?? ""; } catch { }
                try { cardReroll = p.ProduceCardRemainSelectRerollCount; } catch { }
                try { cardExclude = p.ProduceCardRemainExcludeCount; } catch { }
                int staminaRecoverRatePermil = 0, staminaReduceRatePermil = 0, staminaRecoverDisableTurn = 0;
                try { staminaRecoverRatePermil = p.StaminaRecoverValueRatePermil; } catch { }
                try { staminaReduceRatePermil = p.StaminaReduceValueRatePermil; } catch { }
                int eventSchoolStaminaPermil = 0;
                try { eventSchoolStaminaPermil = p.EventSchoolStaminaPermil; } catch { }
                try { staminaRecoverDisableTurn = p.StaminaRecoverDisableTurn; } catch { }
                int voAddLimit = 0, daAddLimit = 0, viAddLimit = 0;
                try { voAddLimit = p.VocalAdditionalLimit; } catch { }
                try { daAddLimit = p.DanceAdditionalLimit; } catch { }
                try { viAddLimit = p.VisualAdditionalLimit; } catch { }
                int drinkLimit = 3;
                try { int dl = p.ProduceDrinkPossessLimit; if (dl > 0) drinkLimit = dl; } catch { }
                bool isDrinkMax = false;
                try { isDrinkMax = p.IsDrinkMax; } catch { }

                Campus.Common.Proto.Client.Transaction.UserProduceProgressSchedule cur = null;
                Campus.Common.Proto.Client.Transaction.UserProduceProgressSchedule pendingEntry = null;
                int pending = 0;
                SortedDictionary<int, List<string>> remaining = null;
                try
                {
                    cur = p.CurrentSchedule;
                    var all = Campus.Common.User.UserDataManager.UserProduceProgressScheduleList?.GetAll();
                    if (all != null)
                    {
                        if (includeDeckContext) remaining = new SortedDictionary<int, List<string>>();
                        foreach (var s in all)
                        {
                            if (s == null) continue;
                            if (s.SelectedStepType != ProduceStepType.Unknown) continue;
                            if (remaining != null) remaining[s.StepNumber] = StepOptions(s);
                            if (pending == 0 || s.StepNumber < pending)
                            {
                                pending = s.StepNumber;
                                pendingEntry = s;
                            }
                        }
                    }
                }
                catch { remaining = null; }

                var entry = (status == "SelectNextStep" && pendingEntry != null) ? pendingEntry : (cur ?? pendingEntry);
                int offeredStepNumber = entry != null ? entry.StepNumber : 0;
                currentOptions = remaining != null && remaining.TryGetValue(offeredStepNumber, out var options)
                    ? options : StepOptions(entry);

                ReadRefreshLimit(p, out _, out _, out bool refreshLimitReached);
                bool refreshOk = stamina < maxStamina && !refreshLimitReached;
                bool refreshAvailable = false;
                foreach (var o in currentOptions)
                {
                    if (o.StartsWith("Refresh|", StringComparison.Ordinal))
                    {
                        refreshAvailable = refreshOk;
                        if (!refreshOk) continue;
                    }
                    selectableOptions.Add(o);
                }

                int dayNumber = offeredStepNumber > 0 ? offeredStepNumber : stepNumber;
                int week = 0, day = 0;
                try
                {
                    var w = p.GetWeekData();
                    if (w.Item1 > 0 && w.Item1 < 25 && w.Item2 > 0 && w.Item2 < 25 && dayNumber == stepNumber)
                    {
                        week = w.Item1;
                        day = w.Item2;
                    }
                }
                catch { }
                if (week == 0 && dayNumber > 0)
                {
                    week = (dayNumber - 1) / 6 + 1;
                    day = (dayNumber - 1) % 6 + 1;
                }

                string produceName = "", produceType = "", characterName = "", idolCardName = "";
                int refreshRecoveryPermil = 500, beforeAuditionRefreshRecoveryPermil = 0;
                int vocalLimit = 0, danceLimit = 0, visualLimit = 0;
                try
                {
                    var prod = p.GetProduce();
                    if (prod != null)
                    {
                        produceName = prod.Name ?? "";
                        produceType = prod.ProduceType.ToString();
                        try
                        {
                            int growthLimit = prod.IdolCardParameterGrowthLimit;
                            if (growthLimit > 0)
                            {
                                vocalLimit = growthLimit + voAddLimit;
                                danceLimit = growthLimit + daAddLimit;
                                visualLimit = growthLimit + viAddLimit;
                            }
                        }
                        catch { }
                        try
                        {
                            var setting = prod.GetProduceSetting();
                            if (setting != null)
                            {
                                if (setting.RefreshStaminaRecoveryPermil > 0)
                                    refreshRecoveryPermil = setting.RefreshStaminaRecoveryPermil;
                                beforeAuditionRefreshRecoveryPermil = setting.BeforeAuditionRefreshStaminaRecoveryPermil;
                            }
                        }
                        catch { }
                    }
                }
                catch { }
                try
                {
                    var grp = p.GetProduceGroup();
                    if (grp != null && string.IsNullOrEmpty(produceType)) produceType = grp.Type.ToString();
                }
                catch { }
                try { var ch = p.GetCharacter(); if (ch != null) characterName = ch.Name ?? ""; } catch { }
                try { var ic = p.GetIdolCard(); if (ic != null) idolCardName = ic.Name ?? ""; } catch { }
                EventRewards.ReadScenarioEventDefaults(produceId,
                    out int? outingRecoveryPermil, out int? outingFreeRecoveryPermil, out int? eventSchoolStaminaCost);
                var drinks = ReadHeldDrinks(p);

                return new
                {
                    inProgress,
                    inProgressStep,
                    produceId,
                    produceName,
                    produceType,
                    characterId,
                    characterName,
                    idolCardId,
                    idolCardName,
                    status,
                    stepType,
                    stepKind,
                    stepId,
                    stepNumber,
                    pendingStepNumber = pending,
                    offeredStepNumber,
                    week,
                    day,
                    stamina,
                    maxStamina,
                    producePoint,
                    produceScore,
                    vocal,
                    dance,
                    visual,
                    vocalGrowthRatePermil = voGrowth,
                    danceGrowthRatePermil = daGrowth,
                    visualGrowthRatePermil = viGrowth,
                    voteCount,
                    star,
                    shopProduceCardUpgradePrice = shopUp,
                    shopProduceCardDeletePrice = shopDel,
                    shopRemainRerollCount = shopReroll,
                    intervalRerollPrice,
                    userSelectionMemoryId,
                    produceCardRemainSelectRerollCount = cardReroll,
                    produceCardRemainExcludeCount = cardExclude,
                    currentOptions,
                    selectableOptions,
                    refreshAvailable,
                    staminaRecoverRatePermil,
                    staminaReduceRatePermil,
                    eventSchoolStaminaPermil,
                    staminaRecoverDisableTurn,
                    refreshRecoveryPermil,
                    beforeAuditionRefreshRecoveryPermil,
                    outingRecoveryPermil,
                    outingFreeRecoveryPermil,
                    eventSchoolStaminaCost,
                    vocalLimit,
                    danceLimit,
                    visualLimit,
                    drinkLimit,
                    isDrinkMax,
                    drinks,
                    deckContext = includeDeckContext ? ReadDeckContext(p, remaining, includeDeckForecast,
                        produceType == nameof(ProduceType.HatsuboshiIdolFestival)) : null,
                    error
                };
            }
            catch (Exception e)
            {
                return new { inProgress = false, error = "produce_state failed: " + e.Message };
            }
        }

        private static List<object> ReadHeldDrinks(Campus.Common.Proto.Client.Transaction.UserProduceProgress p)
        {
            var list = new List<object>();
            if (p == null) return list;
            try
            {
                var ids = p.ProduceDrinkIds;
                if (ids != null && ids.Count > 0)
                {
                    var drinkMaster = Campus.Common.Master.MasterManager.ProduceDrinkMaster;
                    for (int i = 0; i < ids.Count; i++)
                    {
                        string id = "";
                        try { id = ids[i] ?? ""; } catch { continue; }
                        if (string.IsNullOrEmpty(id)) continue;
                        string name = "", rarity = "Unknown", planType = "", description = "";
                        try
                        {
                            var m = drinkMaster?.FindByKey(id);
                            if (m != null)
                            {
                                name = m.Name ?? "";
                                rarity = m.Rarity.ToString();
                                planType = DrinkPlanLabel(m.PlanType);
                                description = DescribeSegments(m.DescriptionList);
                            }
                        }
                        catch { }
                        list.Add(new
                        {
                            index = list.Count,
                            id,
                            name,
                            rarity,
                            planType,
                            description
                        });
                    }
                    return list;
                }
            }
            catch { }
            try
            {
                var arr = p.CreateProduceDrinkDataList();
                if (arr != null)
                {
                    for (int i = 0; i < arr.Length; i++)
                    {
                        var d = arr[i];
                        if (d == null) continue;
                        string id = ""; try { id = d.Id ?? ""; } catch { }
                        if (string.IsNullOrEmpty(id)) continue;
                        string name = ""; try { name = d.Name ?? ""; } catch { }
                        string rarity = "Unknown"; try { rarity = d.Rarity.ToString(); } catch { }
                        string planType = ""; try { planType = DrinkPlanLabel(d.PlanType); } catch { }
                        string description = ""; try { description = DescribeSegments(d.DescriptionList); } catch { }
                        list.Add(new
                        {
                            index = list.Count,
                            id,
                            name,
                            rarity,
                            planType,
                            description
                        });
                    }
                }
            }
            catch { }
            return list;
        }

        internal static object ReadProduceSchedule()
        {
            var days = new List<object>();
            try
            {
                var p = Campus.Common.User.UserDataManager.UserProduceProgress;
                if (p == null) return new { inProgress = false, days, error = "no produce in progress" };

                int currentStep = p.StepNumber;
                int pendingStep = 0;
                int totalSteps = 0, maxRefresh = 0, remainRefresh = -1;
                int refreshRecoveryPermil = 500, beforeAuditionRefreshRecoveryPermil = 0;
                int examStaminaThreshold = 10;
                bool refreshLimitReached = false;
                string produceId = "", produceName = "", navigation = "";
                try
                {
                    var prod = p.GetProduce();
                    if (prod != null)
                    {
                        produceId = prod.Id ?? "";
                        produceName = prod.Name ?? "";
                        totalSteps = prod.Steps;
                        maxRefresh = prod.MaxRefreshCount;
                        try
                        {
                            var setting = prod.GetProduceSetting();
                            if (setting != null)
                            {
                                if (setting.ExamStartAlertStaminaThreshold > 0)
                                    examStaminaThreshold = setting.ExamStartAlertStaminaThreshold;
                                if (setting.RefreshStaminaRecoveryPermil > 0)
                                    refreshRecoveryPermil = setting.RefreshStaminaRecoveryPermil;
                                beforeAuditionRefreshRecoveryPermil = setting.BeforeAuditionRefreshStaminaRecoveryPermil;
                            }
                        }
                        catch { }
                    }
                }
                catch { }
                ReadRefreshLimit(p, out _, out remainRefresh, out refreshLimitReached);
                try { navigation = p.GetScheduleNavigation() ?? ""; } catch { }

                var all = Campus.Common.User.UserDataManager.UserProduceProgressScheduleList?.GetAll();
                if (all == null) return new { inProgress = p.IsInProgress, days, error = "schedule list unavailable" };

                var rawList = new List<Campus.Common.Proto.Client.Transaction.UserProduceProgressSchedule>();
                foreach (var s in all)
                {
                    if (s == null) continue;
                    rawList.Add(s);
                    try
                    {
                        if (s.SelectedStepType == ProduceStepType.Unknown && (pendingStep == 0 || s.StepNumber < pendingStep))
                            pendingStep = s.StepNumber;
                    }
                    catch { }
                }
                rawList.Sort((a, b) => a.StepNumber.CompareTo(b.StepNumber));

                bool refreshOk = false;
                try { refreshOk = p.Stamina < p.MaxStamina && !refreshLimitReached; } catch { }

                var lessons = new LessonRewards();
                var events = new EventRewards(rawList, lessons);
                foreach (var s in rawList)
                {
                    var stepTypes = new List<string>();
                    var selectableStepTypes = new List<string>();
                    bool hasRefresh = false;
                    try
                    {
                        var types = s.StepTypeList;
                        for (int i = 0; types != null && i < 16; i++)
                        {
                            ProduceStepType t;
                            try { t = types[i]; } catch { break; }
                            string entry = t + "|" + StepKind(t);
                            stepTypes.Add(entry);
                            if (t == ProduceStepType.Refresh)
                            {
                                hasRefresh = true;
                                if (!refreshOk) continue;
                            }
                            selectableStepTypes.Add(entry);
                        }
                    }
                    catch { }

                    var stepData = new List<string>();
                    try
                    {
                        var sd = Campus.InGame.Schedule.ScheduleStepUtility.GetStepDataList(s);
                        if (sd != null)
                        {
                            foreach (var x in sd)
                            {
                                if (x == null) continue;
                                stepData.Add(x.StepType + "|" + x.ParameterType);
                            }
                        }
                    }
                    catch { }

                    days.Add(new
                    {
                        stepNumber = s.StepNumber,
                        addStepLevel = s.AddStepLevel,
                        selectedStepType = s.SelectedStepType.ToString(),
                        examResultType = s.ExamResultType.ToString(),
                        refreshStamina = s.RefreshStamina,
                        auditionRank = s.AuditionRank,
                        isCurrent = s.StepNumber == (pendingStep > 0 ? pendingStep : currentStep),
                        isNext = s.StepNumber == (pendingStep > 0 ? pendingStep + 1 : currentStep + 1),
                        refreshAvailable = hasRefresh && refreshOk,
                        stepTypes,
                        selectableStepTypes,
                        stepData,
                        lessonRewards = s.StepNumber >= pendingStep ? lessons.Read(p, s) : null,
                        eventRewards = s.StepNumber >= pendingStep ? events.Read(p, s) : null
                    });
                }

                int remainingSteps = totalSteps > 0 && pendingStep > 0 ? Math.Max(0, totalSteps - pendingStep + 1) : 0;
                var (nextExamTarget, finalExamTarget, auditionTargets) = ReadExamTargets(p, produceId, pendingStep, rawList);
                EventRewards.ReadScenarioEventDefaults(produceId,
                    out int? outingRecoveryPermil, out int? outingFreeRecoveryPermil, out int? eventSchoolStaminaCost);

                return new
                {
                    inProgress = p.IsInProgress,
                    produceId,
                    produceName,
                    currentStepNumber = currentStep,
                    pendingStepNumber = pendingStep,
                    totalSteps,
                    maxRefreshCount = maxRefresh,
                    remainRefreshCount = remainRefresh,
                    refreshLimitReached,
                    navigation,
                    refreshRecoveryPermil,
                    beforeAuditionRefreshRecoveryPermil,
                    outingRecoveryPermil,
                    outingFreeRecoveryPermil,
                    eventSchoolStaminaCost,
                    remainingSteps,
                    examStaminaThreshold,
                    nextExamTarget,
                    finalExamTarget,
                    auditionTargets,
                    days,
                    error = ""
                };
            }
            catch (Exception e)
            {
                return new { inProgress = false, days, error = "produce_schedule failed: " + e.Message };
            }
        }

        // The idol's difficulty key can be card-specific (HIF finals) or shared.
        // Earlier scenarios can still use the character key for a card-specific idol.
        private static Il2CppSystem.Collections.Generic.List<AuditionDifficulty> AuditionRows(
            IdolCard idol, string produceId, bool finalOnly)
        {
            if (string.IsNullOrEmpty(produceId)) throw new InvalidOperationException("missing produce ID");
            var master = Campus.Common.Master.MasterManager.ProduceStepAuditionDifficultyMaster
                ?? throw new InvalidOperationException("missing audition difficulty master");
            Il2CppSystem.Collections.Generic.List<AuditionDifficulty> Lookup(string key) => finalOnly
                ? master.FindByKey(key, produceId, ProduceStepType.AuditionFinal, null)
                : master.FindByKey(key, produceId, null);

            string key = idol.ProduceStepAuditionDifficultyId;
            if (string.IsNullOrEmpty(key)) throw new InvalidOperationException("missing idol audition key");
            var rows = Lookup(key);
            if (rows != null && rows.Count > 0) return rows;

            string characterId = idol.CharacterId;
            if (string.IsNullOrEmpty(characterId)) return null;
            string sharedKey = "p_step_audition_difficulty-" + characterId;
            return sharedKey == key ? null : Lookup(sharedKey);
        }

        // Same target as the schedule: highest Number, not a later player choice or result.
        private static AuditionDifficulty HigherDifficulty(AuditionDifficulty current, AuditionDifficulty row)
            => current == null || row.Number > current.Number ? row : current;

        private static (int turn, int vocal, int dance, int visual, List<object> scoreCurve) ReadBattleParameters(
            AuditionDifficulty row)
        {
            Campus.Common.Proto.Client.Master.ProduceExamBattleConfig config = null;
            try { config = row.ProduceExamBattleConfig; }
            catch (Il2CppInterop.Runtime.Il2CppException) { }
            if (config == null && !string.IsNullOrEmpty(row.ProduceExamBattleConfigId))
                config = Campus.Common.Master.MasterManager.ProduceExamBattleConfigMaster?.FindByKey(row.ProduceExamBattleConfigId);

            // Older schedules can still expose thresholds without a score projection.
            var scoreCurve = new List<object>();
            if (config == null) return (0, 0, 0, 0, scoreCurve);
            try
            {
                var curve = config.GetProduceExamBattleScoreConfig(null);
                int count = curve?.Count ?? 0;
                scoreCurve.Capacity = count;
                for (int i = 0; i < count; ++i)
                {
                    var point = curve[i];
                    scoreCurve.Add(new {
                        parameter = point.Parameter,
                        vocal = point.VocalPermil,
                        dance = point.DancePermil,
                        visual = point.VisualPermil
                    });
                }
            }
            catch (Il2CppInterop.Runtime.Il2CppException) { scoreCurve.Clear(); }
            return (config.Turn, config.Vocal, config.Dance, config.Visual, scoreCurve);
        }

        internal static object ReadFinalExam(IdolCard idol, string produceId)
        {
            var rows = AuditionRows(idol, produceId, true);
            AuditionDifficulty final = null;
            int count = rows?.Count ?? 0;
            for (int i = 0; i < count; ++i)
                final = HigherDifficulty(final, rows[i]);
            if (final == null) throw new InvalidOperationException($"missing final audition for {idol.Id}/{produceId}");

            // An explicit empty group means no gimmicks; a missing value is not equivalent.
            string gimmickId = final.ProduceExamGimmickEffectGroupId
                ?? throw new InvalidOperationException("missing final audition gimmick ID");
            var (turn, vocal, dance, visual, scoreCurve) = ReadBattleParameters(final);
            if (turn <= 0 || (vocal <= 0 && dance <= 0 && visual <= 0) || scoreCurve.Count < 2)
                throw new InvalidOperationException($"incomplete final audition config {final.ProduceExamBattleConfigId}");
            return new { gimmickId, turn, vocal, dance, visual, scoreCurve };
        }

        private static (object nextExamTarget, object finalExamTarget, Dictionary<string, object> auditionTargets) ReadExamTargets(
            Campus.Common.Proto.Client.Transaction.UserProduceProgress p,
            string produceId,
            int pendingStep,
            List<Campus.Common.Proto.Client.Transaction.UserProduceProgressSchedule> rawList)
        {
            var byStepType = new Dictionary<string, object>();
            object nextTarget = null;
            object finalTarget = null;
            try
            {
                if (p == null || string.IsNullOrEmpty(produceId))
                    return (null, null, byStepType);

                var rows = AuditionRows(p.GetIdolCard(), produceId, false);
                if (rows == null || rows.Count == 0) return (null, null, byStepType);

                var bestRows = new Dictionary<string, AuditionDifficulty>();
                for (int i = 0; i < rows.Count; i++)
                {
                    var r = rows[i];
                    if (r == null) continue;
                    string st = r.StepType.ToString();
                    bestRows.TryGetValue(st, out var cur);
                    bestRows[st] = HigherDifficulty(cur, r);
                }

                foreach (var kv in bestRows)
                {
                    var r = kv.Value;
                    var (turn, vocal, dance, visual, scoreCurve) = ReadBattleParameters(r);
                    var rivals = new List<object>();
                    try
                    {
                        var group = r.GetProduceExamBattleNpcGroup(null);
                        for (int i = 0; group != null && i < group.Count; ++i)
                        {
                            var npc = group[i];
                            if (npc.ScoreMax > 0 && npc.ScoreMin <= npc.ScoreMax)
                                rivals.Add(new { min = npc.ScoreMin, max = npc.ScoreMax });
                        }
                    }
                    catch (Il2CppInterop.Runtime.Il2CppException) { rivals.Clear(); }

                    byStepType[kv.Key] = new
                    {
                        stepType = kv.Key,
                        number = r.Number,
                        auditionType = r.AuditionType.ToString(),
                        parameterBaseLine = r.ParameterBaseLine,
                        baseScore = r.BaseScore,
                        forceEndScore = r.ForceEndScore,
                        voteCountBaseLine = r.VoteCountBaseLine,
                        rankThreshold = r.RankThreshold,
                        scoreCurve,
                        rivals,
                        vocal,
                        dance,
                        visual,
                        turn
                    };
                }

                byStepType.TryGetValue("AuditionFinal", out finalTarget);

                if (rawList != null)
                {
                    foreach (var s in rawList)
                    {
                        if (s == null || s.StepNumber < pendingStep) continue;
                        var stList = s.StepTypes;
                        if (stList == null) continue;
                        for (int k = 0; k < stList.Count; k++)
                        {
                            string stName = stList[k].ToString();
                            if (byStepType.TryGetValue(stName, out var found))
                            {
                                nextTarget = found;
                                break;
                            }
                        }
                        if (nextTarget != null) break;
                    }
                }
                if (nextTarget == null) nextTarget = finalTarget;
            }
            catch { }
            return (nextTarget, finalTarget, byStepType);
        }

        private static Campus.InGame.Schedule.ScheduleScreenView FindReadyScheduleView()
        {
            var views = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleScreenView>();
            if (views == null) return null;
            Campus.InGame.Schedule.ScheduleScreenView ready = null;
            foreach (var v in views)
            {
                if (v == null || !v.gameObject.activeInHierarchy || v._stepDataList == null
                    || v.onStepButtonDecide == null || v._contentCanvasGroup == null
                    || v._contentCanvasGroup.alpha < 0.99f) continue;
                if (ready != null) return null;
                ready = v;
            }
            return ready;
        }

        private static Campus.Common.Proto.Client.Transaction.UserProduceProgressSchedule FindPendingScheduleDay()
        {
            var all = Campus.Common.User.UserDataManager.UserProduceProgressScheduleList?.GetAll();
            if (all == null) return null;
            Campus.Common.Proto.Client.Transaction.UserProduceProgressSchedule day = null;
            foreach (var s in all)
            {
                if (s == null) continue;
                bool decided = false;
                try { decided = s.SelectedStepType != ProduceStepType.Unknown; } catch { }
                if (decided) continue;
                if (day == null || s.StepNumber < day.StepNumber) day = s;
            }
            return day;
        }

        private static List<ProduceStepData> SplitStepCells(
            Il2CppSystem.Collections.Generic.List<ProduceStepData> candidates,
            Campus.InGame.Schedule.ScheduleScreenView view)
        {
            var cells = new List<ProduceStepData>();
            var bound = view?._stepDataList;
            if (bound == null && candidates == null) return cells;
            int count = bound != null
                ? bound.Cast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<ProduceStepData>>().Count
                : candidates.Count;
            for (int i = 0; i < count; i++)
            {
                var c = bound != null ? bound[i] : candidates[i];
                if (c == null) continue;
                if (c.StepType == ProduceStepType.Refresh || c.StepType == ProduceStepType.Interval) continue;
                cells.Add(c);
            }
            return cells;
        }

        internal static object ReadProduceOptions()
        {
            var cellsOut = new List<object>();
            var selectable = new List<string>();
            try
            {
                var view = FindReadyScheduleView();
                var p = Campus.Common.User.UserDataManager.UserProduceProgress;
                if (p == null)
                    return new { scheduleScreenOpen = view != null, pendingStepNumber = 0, currentStepNumber = 0, refreshAvailable = false, selectableStepTypes = selectable, cells = cellsOut, error = "no produce progress" };

                var day = FindPendingScheduleDay();
                if (day == null)
                    return new { scheduleScreenOpen = view != null, pendingStepNumber = 0, currentStepNumber = p.StepNumber, refreshAvailable = false, selectableStepTypes = selectable, cells = cellsOut, error = "no pending schedule day" };

                var candidates = Campus.InGame.Schedule.ScheduleStepUtility.GetStepDataList(day);
                ReadRefreshLimit(p, out _, out _, out bool refreshLimitReached);
                bool refreshOk = false;
                try { refreshOk = p.Stamina < p.MaxStamina && !refreshLimitReached; } catch { }

                if (candidates != null)
                {
                    for (int i = 0; i < candidates.Count; i++)
                    {
                        var c = candidates[i];
                        if (c == null) continue;
                        string tn = c.StepType.ToString();
                        if (tn == "Refresh") { if (refreshOk) selectable.Add(tn); continue; }
                        if (tn == "Interval") { selectable.Add(tn); continue; }
                        selectable.Add(tn);
                    }
                }

                var cells = SplitStepCells(candidates, view);
                for (int i = 0; i < cells.Count; i++)
                {
                    var c = cells[i];
                    string tn = c.StepType.ToString();
                    string param = "";
                    try { param = c.ParameterType.ToString(); } catch { }
                    cellsOut.Add(new
                    {
                        index = i + 1,
                        stepType = tn,
                        kind = StepKind(c.StepType),
                        parameterType = param,
                        selectable = selectable.Contains(tn)
                    });
                }

                return new
                {
                    scheduleScreenOpen = view != null,
                    currentStepNumber = p.StepNumber,
                    pendingStepNumber = day.StepNumber,
                    refreshAvailable = refreshOk,
                    selectableStepTypes = selectable,
                    cells = cellsOut,
                    error = ""
                };
            }
            catch (Exception e)
            {
                return new { scheduleScreenOpen = false, pendingStepNumber = 0, currentStepNumber = 0, refreshAvailable = false, selectableStepTypes = selectable, cells = cellsOut, error = "produce_options failed: " + e.Message };
            }
        }

        internal static bool IsCanvasChainReady(Transform start)
        {
            if (start == null) return false;
            try { if (!start.gameObject.activeInHierarchy) return false; } catch { return false; }
            bool ignoreParent = false;
            for (var node = start; node != null; node = node.parent)
            {
                var cg = node.GetComponent<CanvasGroup>();
                if (cg == null) continue;
                if (cg.alpha < 0.99f || (!ignoreParent && (!cg.interactable || !cg.blocksRaycasts)))
                    return false;
                ignoreParent |= cg.ignoreParentGroups;
            }
            return true;
        }

        internal static object ReadProduceEvent()
        {
            var choices = new List<Dictionary<string, object>>();
            var eventEffects = new List<object>();
            bool active = false;
            string eventId = "", stepId = "", description = "", eventDescription = "", source = "";
            int selectedIndex = 0;
            bool isEventExecuting = false, isEventExecuted = false, isBusy = false, choicesReady = false;
            try
            {
                var p = Campus.Common.User.UserDataManager.UserProduceProgress;
                if (p != null) { try { stepId = p.StepId ?? ""; } catch { } }

                var presenters = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleEventScreenPresenter>();
                if (presenters != null && presenters.Length > 0)
                {
                    isBusy = BoolMember(presenters[0], "_isBusy", false);
                    var model = PresenterUtil.Member(presenters[0], "_model");
                    if (model != null)
                    {
                        active = true;
                        eventId = (PresenterUtil.Member(model, "StepEventDetailId") as string) ?? "";
                        isEventExecuting = BoolMember(model, "IsEventExecuting", false);
                        isEventExecuted = BoolMember(model, "IsEventExecuted", false);
                        var rows = ReadInteropList<Campus.Common.Proto.Client.Master.ProduceStepEventSuggestion>(
                            PresenterUtil.Member(model, "Suggestions"), 8);
                        foreach (var s in rows) choices.Add(MapSuggestion(s));
                        if (choices.Count > 0) source = "model";
                    }
                }

                if (!string.IsNullOrEmpty(eventId))
                {
                    try
                    {
                        var detail = Campus.Common.Master.MasterManager.ProduceStepEventDetailMaster.FindByKey(eventId);
                        if (detail != null)
                        {
                            eventDescription = DescribeSegments(detail.ProduceDescriptions);
                            var fx = detail.ProduceEffects;
                            if (fx != null)
                            {
                                for (int i = 0; i < fx.Count; i++)
                                {
                                    var m = MapEffect(fx[i]);
                                    if (m != null) eventEffects.Add(m);
                                }
                            }
                            if (choices.Count == 0 && detail.ProduceStepEventSuggestions != null)
                            {
                                for (int i = 0; i < detail.ProduceStepEventSuggestions.Count; i++)
                                {
                                    var s = detail.ProduceStepEventSuggestions[i];
                                    if (s != null) choices.Add(MapSuggestion(s));
                                }
                                if (choices.Count > 0) source = "master";
                            }
                        }
                    }
                    catch { }
                }

                var views = UnityEngine.Object.FindObjectsOfType<ProduceChoicesView>();
                if (views != null && views.Length > 0)
                {
                    var view = views[0];
                    active = true;
                    bool viewReady = IsCanvasChainReady(view.transform);
                    bool anyBtnReady = false;
                    selectedIndex = NullableInt1Based(PresenterUtil.Member(view, "_selectedIndex"));
                    description = CampusTextValue(PresenterUtil.Member(view, "_descriptionText"));
                    var buttons = PresenterUtil.Member(view, "_buttons");
                    int count = ArrayLength(buttons);
                    for (int i = 0; i < count; i++)
                    {
                        var btn = ListItem(buttons, i) as ProduceChoicesButton;
                        if (btn == null) continue;
                        var texts = new Dictionary<string, string>();
                        try { CollectTexts(btn.transform, texts, 0); } catch { }

                        Dictionary<string, object> d;
                        if (i < choices.Count) d = choices[i];
                        else { d = EmptyChoice(); choices.Add(d); }

                        d["index"] = i + 1;
                        d["text"] = texts.TryGetValue("ChoiceText", out var ct) ? ct : "";
                        d["cost"] = texts.TryGetValue("NumberText", out var nt) ? nt : "";
                        d["badge"] = texts.TryGetValue("Text", out var bt) ? bt : "";
                        d["selected"] = selectedIndex == i + 1;
                        bool disabled = false, valid = true, btnActive = true;
                        try { disabled = btn.IsDisabled; } catch { }
                        try { valid = btn.IsValid; } catch { }
                        try { btnActive = btn.gameObject.activeInHierarchy; } catch { }
                        bool btnReady = btnActive && valid && !disabled && IsCanvasChainReady(btn.transform);
                        d["disabled"] = disabled;
                        d["valid"] = valid;
                        d["active"] = btnActive;
                        d["ready"] = btnReady;
                        if (btnReady) anyBtnReady = true;
                    }
                    for (int i = count; i < choices.Count; i++)
                    {
                        choices[i]["active"] = false;
                        choices[i]["ready"] = false;
                    }
                    if (string.IsNullOrEmpty(source)) source = "ui";
                    choicesReady = viewReady && anyBtnReady && !isEventExecuting && !isEventExecuted && !isBusy && !GameReaders.DetectLoading();
                }

                if (choicesReady && p != null && choices.Count > 0)
                {
                    var step = p.StepType == ProduceStepType.Event ? p.OriginStepType : p.StepType;
                    if (step is ProduceStepType.EventSchool or ProduceStepType.EventSchoolVocal
                        or ProduceStepType.EventSchoolDance or ProduceStepType.EventSchoolVisual
                        or ProduceStepType.Business or ProduceStepType.EventBusiness or ProduceStepType.EventActivity)
                    {
                        var bonuses = new LessonRewards().EventBonuses(p, step == ProduceStepType.EventActivity);
                        if (bonuses != null)
                            foreach (var choice in choices) choice["bonuses"] = bonuses;
                    }
                }

                return new
                {
                    active,
                    eventId,
                    stepId,
                    description,
                    eventDescription,
                    source,
                    selectedIndex,
                    isEventExecuting,
                    isEventExecuted,
                    isBusy,
                    choicesReady,
                    eventEffects,
                    choices,
                    error = active ? "" : "no produce event screen"
                };
            }
            catch (Exception e)
            {
                return new { active = false, choicesReady = false, choices, error = "produce_event failed: " + e.Message };
            }
        }

        private static ProduceSelectRewardView FindReadyRewardView()
        {
            var views = UnityEngine.Object.FindObjectsOfType<ProduceSelectRewardView>();
            if (views == null) return null;
            foreach (var view in views)
            {
                if (view == null || view._rewardList == null) continue;
                var root = view.RootCanvasGroup;
                if (root == null || !root.gameObject.activeInHierarchy) continue;
                var container = view.transform.parent;
                if (IsActiveObj(container?.Find("RewardGetView(Clone)"))
                    || IsActiveObj(container?.Find("AnimationRoot/RewardGetView(Clone)"))) continue;
                bool ready = true, ignoreParent = false;
                for (var node = root.transform; node != null; node = node.parent)
                {
                    var cg = node.GetComponent<CanvasGroup>();
                    if (cg == null) continue;
                    if (cg.alpha < 0.99f || (!ignoreParent && (!cg.interactable || !cg.blocksRaycasts)))
                    {
                        ready = false;
                        break;
                    }
                    ignoreParent |= cg.ignoreParentGroups;
                }
                if (ready) return view;
            }
            return null;
        }

        internal static object ReadProduceReward()
        {
            var rewards = new List<object>();
            try
            {
                var view = FindReadyRewardView();
                if (view == null)
                    return new { active = false, rewards, error = "no ready produce reward screen" };

                string rewardType = ""; try { rewardType = PresenterUtil.Member(view, "_resourceType")?.ToString() ?? ""; } catch { }
                string selectStatus = ""; try { selectStatus = PresenterUtil.Member(view, "_selectStatus")?.ToString() ?? ""; } catch { }
                int selIdx = -1;
                if (PresenterUtil.Member(view, "SelectRewardIndex") is int pi) selIdx = pi;
                else if (PresenterUtil.Member(view, "_selectRewardIndex") is int fi) selIdx = fi;
                bool hasSel = selectStatus == "Selected" || selectStatus == "Skip";
                int selectedIndex = hasSel && selIdx >= 0 ? selIdx + 1 : 0;

                var receive = PresenterUtil.Member(view, "_receiveButton");
                bool receiveEnabled = IsButtonEligible(receive);
                bool receiveReady = IsButtonReady(receive);
                var reroll = PresenterUtil.Member(view, "_rerollButton");
                bool rerollEnabled = IsButtonReady(reroll);
                var exclude = PresenterUtil.Member(view, "_excludeButton");
                bool excludeEnabled = IsButtonReady(exclude);
                // ProduceSelectRewardView.SetReward activates _skipButton ONLY when
                // UserProduceProgress.IsDrinkMax && _resourceType == ProduceDrink; card offers
                // are mandatory and hide _skipButton. ClearSelect() does not reset _skipCheckBox,
                // so ignore a stale checked flag when _skipButton is hidden and status is not Skip.
                var skipBtn = PresenterUtil.Member(view, "_skipButton");
                bool skipVisible = IsActiveObj(skipBtn);
                bool skipReady = IsButtonReady(skipBtn);
                bool skipChecked = (skipVisible || selectStatus == "Skip")
                    && BoolMember(PresenterUtil.Member(view, "_skipCheckBox"), "IsOn", false);
                bool drinkLimitWarning = IsVisibleCanvasGroup(PresenterUtil.Member(view, "_drinkMaxAleart"));

                var rows = ReadInteropList<ProduceRewardData>(PresenterUtil.Member(view, "_rewardList"), 8);
                var isNewList = PresenterUtil.Member(view, "_isNewList");
                var recommendTags = PresenterUtil.Member(view, "_rewardRecommendTaglist");
                var eventTags = PresenterUtil.Member(view, "_eventLabelTagList");

                for (int i = 0; i < rows.Count; i++)
                {
                    var r = rows[i];
                    string id = "", name = "", resourceType = "", cardId = "", cardRarity = "", cardCategory = "", itemId = "", drinkId = "", drinkRarity = "", drinkPlanType = "";
                    int cardUpgradeCount = 0, addParameter = 0, quantity = 0;
                    bool isEvent = false;
                    try { id = r.Id ?? ""; } catch { }
                    try { name = r.Name ?? ""; } catch { }
                    try { resourceType = r.ResourceType.ToString(); } catch { }
                    try { cardId = r.CardId ?? ""; } catch { }
                    try { cardUpgradeCount = r.CardUpgradeCount; } catch { }
                    try { itemId = r.ItemId ?? ""; } catch { }
                    try { drinkId = r.DrinkId ?? ""; } catch { }
                    try { addParameter = r.AddParameter; } catch { }
                    try { quantity = r.Quantity; } catch { }
                    try { isEvent = r.IsEvent; } catch { }
                    try
                    {
                        var card = r.Card;
                        if (card != null)
                        {
                            if (string.IsNullOrEmpty(name)) name = card.Name ?? "";
                            cardRarity = card.Rarity.ToString();
                            cardCategory = card.Category.ToString();
                        }
                    }
                    catch { }
                    try
                    {
                        var drink = r.Drink;
                        if (drink != null)
                        {
                            if (string.IsNullOrEmpty(name)) name = drink.Name ?? "";
                            if (drink.Rarity != ProduceDrinkRarity.Unknown) drinkRarity = drink.Rarity.ToString();
                            drinkPlanType = DrinkPlanLabel(drink.PlanType);
                        }
                        else if (!string.IsNullOrEmpty(drinkId))
                        {
                            var dm = Campus.Common.Master.MasterManager.ProduceDrinkMaster?.FindByKey(drinkId);
                            if (dm != null)
                            {
                                if (string.IsNullOrEmpty(name)) name = dm.Name ?? "";
                                if (dm.Rarity != ProduceDrinkRarity.Unknown) drinkRarity = dm.Rarity.ToString();
                                drinkPlanType = DrinkPlanLabel(dm.PlanType);
                            }
                        }
                    }
                    catch { }
                    string desc = "";
                    try { desc = DescribeSegments(r.DescriptionList); } catch { }

                    rewards.Add(new
                    {
                        index = i + 1,
                        selected = selectedIndex == i + 1,
                        id,
                        name,
                        resourceType,
                        cardId,
                        cardUpgradeCount,
                        cardRarity,
                        cardCategory,
                        itemId,
                        drinkId,
                        drinkRarity,
                        drinkPlanType,
                        addParameter,
                        quantity,
                        isNew = ListItem(isNewList, i) is bool nb && nb,
                        recommended = IsActiveObj(ListItem(recommendTags, i)),
                        isEvent = isEvent || IsActiveObj(ListItem(eventTags, i)),
                        description = desc
                    });
                }

                return new
                {
                    active = true,
                    rewardType,
                    selectStatus,
                    selectedIndex,
                    receiveEnabled,
                    receiveReady,
                    rerollEnabled,
                    excludeEnabled,
                    skipVisible,
                    skipReady,
                    skipChecked,
                    drinkLimitWarning,
                    receiveText = CampusTextValue(PresenterUtil.Member(view, "_receiveText")),
                    rerollText = CampusTextValue(PresenterUtil.Member(view, "_rerollCountText")),
                    excludeText = CampusTextValue(PresenterUtil.Member(view, "_excludeCountText")),
                    rewards,
                    error = ""
                };
            }
            catch (Exception e)
            {
                return new { active = false, rewards, error = "produce_reward failed: " + e.Message };
            }
        }

        private sealed class IntervalSlotEntry
        {
            internal Campus.InGame.Schedule.ScheduleIntervalProduct Product;
            internal string SlotCategory;
            internal int CategoryIndex;
        }

        private static List<IntervalSlotEntry> CollectIntervalProducts(Campus.InGame.ScheduleIntervalScreenModel model)
        {
            var list = new List<IntervalSlotEntry>();
            if (model == null) return list;

            void AddList(Il2CppSystem.Collections.Generic.IReadOnlyList<Campus.InGame.Schedule.ScheduleIntervalProduct> src, string category)
            {
                if (src == null) return;
                try
                {
                    var col = src.Cast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<Campus.InGame.Schedule.ScheduleIntervalProduct>>();
                    int count = col.Count;
                    for (int i = 0; i < count; i++)
                    {
                        var prod = src[i];
                        if (prod == null) continue;
                        list.Add(new IntervalSlotEntry { Product = prod, SlotCategory = category, CategoryIndex = i });
                    }
                }
                catch { }
            }

            try { AddList(model.BuyCardProductList?.Value, "buy_card"); } catch { }
            try { AddList(model.ChangeCardProductList?.Value, "change_card"); } catch { }
            try { AddList(model.BuyDrinkProductList?.Value, "buy_drink"); } catch { }
            try
            {
                var up = model.CardUpgradeProduct?.Value;
                if (up != null) list.Add(new IntervalSlotEntry { Product = up, SlotCategory = "card_upgrade", CategoryIndex = 0 });
            }
            catch { }
            try
            {
                var cust = model.CardCustomizeProduct?.Value;
                if (cust != null) list.Add(new IntervalSlotEntry { Product = cust, SlotCategory = "card_customize", CategoryIndex = 0 });
            }
            catch { }
            try
            {
                var sta = model.RecoverStaminaProduct?.Value;
                if (sta != null) list.Add(new IntervalSlotEntry { Product = sta, SlotCategory = "recover_stamina", CategoryIndex = 0 });
            }
            catch { }
            return list;
        }

        private static object BuildIntervalShopItem(
            Campus.InGame.Schedule.ScheduleIntervalProduct prod,
            Campus.Common.Proto.Client.Transaction.UserProduceProgressInterval raw,
            int idx,
            string slotCategory)
        {
            var src = raw ?? prod?._product;
            var resourceType = prod != null ? prod.ResourceType : (src?.ResourceType ?? ProduceResourceType.Unknown);
            string resourceId = src?.ResourceId ?? "";
            if (string.IsNullOrEmpty(resourceId) && prod != null)
            {
                try { resourceId = prod.Card?.Id ?? prod.Drink?.Id ?? prod.Item?.Id ?? ""; } catch { }
            }
            int upgradeCount = src != null ? src.UpgradeCount : (prod?.Card?.UpgradeCount ?? 0);
            int position = prod != null ? prod.PositionNumber : (src?.PositionNumber ?? 0);
            int price = prod != null ? prod.Price : (src?.Price ?? 0);
            int nextPrice = src?.NextPrice ?? 0;
            bool purchased = prod != null ? prod.Purchased : (src?.Purchased ?? false);
            bool isExclude = prod != null && prod.IsExclude;
            bool canBuy = prod != null ? prod.CanBuy : !purchased;
            int remainCount = -1;
            int staminaRecoverValue = src?.StaminaRecoverValue ?? 0;
            if (prod != null)
            {
                var edit = prod.TryCast<Campus.InGame.Schedule.ScheduleIntervalCardEditProduct>();
                if (edit != null) remainCount = edit.RemainCount;
                var rec = prod.TryCast<Campus.InGame.Schedule.ScheduleIntervalRecoverStaminaProduct>();
                if (rec != null) staminaRecoverValue = rec.StaminaRecoverValue;
            }

            string name = "";
            try { name = (prod != null ? prod.Name : src?.Name) ?? ""; } catch { }
            string description = "";
            try { description = DescribeSegments(prod != null ? prod.DescriptionList : src?.DescriptionList); } catch { }
            string rarity = LookupShopItemRarity(resourceType, resourceId, upgradeCount);
            if (string.IsNullOrEmpty(rarity) && resourceType == ProduceResourceType.CardChange && !string.IsNullOrEmpty(resourceId))
                rarity = LookupShopItemRarity(ProduceResourceType.ProduceCard, resourceId, upgradeCount);

            string planType = "";
            if (resourceType == ProduceResourceType.ProduceDrink)
            {
                try
                {
                    var drink = prod?.Drink ?? src?.Drink;
                    if (drink != null) planType = DrinkPlanLabel(drink.PlanType);
                }
                catch { }
                if ((string.IsNullOrEmpty(planType) || string.IsNullOrEmpty(description)) && !string.IsNullOrEmpty(resourceId))
                {
                    try
                    {
                        var dm = Campus.Common.Master.MasterManager.ProduceDrinkMaster?.FindByKey(resourceId);
                        if (dm != null)
                        {
                            if (string.IsNullOrEmpty(planType)) planType = DrinkPlanLabel(dm.PlanType);
                            if (string.IsNullOrEmpty(description)) description = DescribeSegments(dm.ProduceDescriptions);
                        }
                    }
                    catch { }
                }
            }

            return new
            {
                index = idx,
                position,
                name,
                resourceId,
                resourceType = resourceType.ToString(),
                rarity,
                planType,
                description,
                price,
                nextPrice,
                purchased,
                locked = false,
                upgradeCount,
                discount = false,
                canBuy,
                isExclude,
                remainCount,
                staminaRecoverValue,
                slotCategory
            };
        }

        private static string SlotCategoryForIntervalResourceType(ProduceResourceType rt)
        {
            return rt switch
            {
                ProduceResourceType.ProduceCard or ProduceResourceType.IdolCardProduceCard or ProduceResourceType.SupportCardProduceCard => "buy_card",
                ProduceResourceType.CardChange => "change_card",
                ProduceResourceType.ProduceDrink => "buy_drink",
                ProduceResourceType.CardUpgrade => "card_upgrade",
                ProduceResourceType.CardCustomize => "card_customize",
                ProduceResourceType.Stamina => "recover_stamina",
                _ => "interval"
            };
        }

        internal static object ReadProduceShop()
        {
            var items = new List<object>();
            try
            {
                var p = Campus.Common.User.UserDataManager.UserProduceProgress;
                bool inProgress = p != null && p.IsInProgress;
                int producePoint = p != null ? p.ProducePoint : 0;
                int upgradePrice = 0, deletePrice = 0, remainReroll = 0, intervalRerollPrice = 0;
                bool hiddenShopReroll = false;
                if (p != null)
                {
                    try { upgradePrice = p.ShopProduceCardUpgradePrice; } catch { }
                    try { deletePrice = p.ShopProduceCardDeletePrice; } catch { }
                    try { remainReroll = p.ShopRemainRerollCount; } catch { }
                    try { intervalRerollPrice = p.IntervalRerollPrice; } catch { }
                    try { hiddenShopReroll = p.HiddenShopReroll; } catch { }
                }

                var topScreen = GameReaders.TopScreen();
                var layers = Campus.Common.ScreenLayerManager.Instance;
                var topLayer = layers?.GetTopLayer();
                bool noOverlay = topLayer == null && (layers == null || !layers.HasActive);
                bool loading = GameReaders.DetectLoading();
                bool errorSheet = GameReaders.GoNamedActive("ErrorSheet(Clone)");

                var topInterval = topScreen?.TryCast<Campus.InGame.Schedule.ScheduleIntervalScreenPresenter>();
                var topShop = topScreen?.TryCast<Campus.InGame.Schedule.ScheduleShopScreenPresenter>();

                Campus.InGame.Schedule.ScheduleIntervalScreenPresenter interval = topInterval;
                if (interval == null && topShop == null)
                {
                    var intervals = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleIntervalScreenPresenter>();
                    if (intervals != null)
                    {
                        foreach (var s in intervals)
                        {
                            if (s != null && s.gameObject != null && s.gameObject.activeInHierarchy) { interval = s; break; }
                        }
                    }
                }

                bool preferInterval = interval != null || (topShop == null && p != null && p.StepType == ProduceStepType.Interval);
                if (preferInterval)
                {
                    Campus.InGame.Schedule.ScheduleIntervalScreenView iview = interval?._view;
                    if (iview == null)
                    {
                        var iviews = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleIntervalScreenView>();
                        if (iviews != null)
                        {
                            foreach (var v in iviews)
                            {
                                if (v != null && v.gameObject != null && v.gameObject.activeInHierarchy) { iview = v; break; }
                            }
                        }
                    }
                    var imodel = interval?._model;
                    var entries = CollectIntervalProducts(imodel);
                    if (entries.Count > 0)
                    {
                        for (int idx = 0; idx < entries.Count; idx++)
                        {
                            var e = entries[idx];
                            if (e.SlotCategory == "card_upgrade" && upgradePrice == 0) upgradePrice = e.Product.Price;
                            items.Add(BuildIntervalShopItem(e.Product, null, idx, e.SlotCategory));
                        }
                    }
                    else
                    {
                        var allInt = Campus.Common.User.UserDataManager.UserProduceProgressIntervalList?.GetAll();
                        if (allInt != null)
                        {
                            var fallback = new List<Campus.Common.Proto.Client.Transaction.UserProduceProgressInterval>();
                            foreach (var s in allInt) if (s != null) fallback.Add(s);
                            fallback.Sort((a, b) => a.PositionNumber.CompareTo(b.PositionNumber));
                            for (int idx = 0; idx < fallback.Count; idx++)
                            {
                                var raw = fallback[idx];
                                items.Add(BuildIntervalShopItem(null, raw, idx, SlotCategoryForIntervalResourceType(raw.ResourceType)));
                            }
                        }
                    }

                    bool viewReady = iview != null
                        && iview._rootCanvasGroup != null
                        && IsCanvasChainReady(iview._rootCanvasGroup.transform)
                        && (iview.CloseButton == null || IsCanvasChainReady(iview.CloseButton.transform))
                        && !loading;
                    bool shopScreenOpen = interval != null && viewReady && entries.Count > 0;

                    int liveRerollPrice = intervalRerollPrice;
                    try
                    {
                        var rp = imodel?.RerollPrice;
                        if (rp != null) liveRerollPrice = rp.Value;
                    }
                    catch { }

                    var rerollBtn = iview?.RerollButton;
                    bool refreshAvailable = liveRerollPrice >= 0 && rerollBtn != null && rerollBtn.gameObject.activeInHierarchy;
                    bool refreshEnabled = refreshAvailable && rerollBtn.IsEnabled && !rerollBtn.IsDisabled && producePoint >= liveRerollPrice;
                    bool refreshReady = refreshEnabled && viewReady && !errorSheet && noOverlay
                        && topInterval != null
                        && IsCanvasChainReady(rerollBtn.transform)
                        && !PresenterUtil.IsBlockedByOverlay(rerollBtn.transform, out _);

                    int selectIndex = -1;
                    try
                    {
                        var selProd = imodel?.SelectedProduct?.Value;
                        if (selProd != null)
                        {
                            for (int idx = 0; idx < entries.Count; idx++)
                            {
                                if (entries[idx].Product.PositionNumber == selProd.PositionNumber) { selectIndex = idx; break; }
                            }
                        }
                    }
                    catch { }
                    string selectedName = "";
                    try { selectedName = CampusTextValue(iview?._selectedProductContents?.productName); } catch { }
                    bool buyDisabled = true;
                    try
                    {
                        var execBtn = iview?.ExecuteButton;
                        var execModel = imodel?.ExecuteButtonModel?.Value;
                        buyDisabled = execBtn == null || execBtn.IsDisabled || !execBtn.IsEnabled
                            || (execModel != null && execModel.IsDisabled);
                    }
                    catch { }
                    int intervalUpgradeRemainCount = -1, intervalCustomizeRemainCount = -1;
                    if (imodel != null)
                    {
                        try { intervalUpgradeRemainCount = imodel.GetRemainCardUpgradeCount(); } catch { }
                        try { intervalCustomizeRemainCount = imodel.GetRemainCardCustomizeCount(); } catch { }
                    }

                    return new
                    {
                        inProgress,
                        shopScreenOpen,
                        shopKind = "interval",
                        producePoint,
                        upgradePrice,
                        deletePrice,
                        remainRerollCount = -1,
                        refreshAvailable,
                        refreshEnabled,
                        refreshReady,
                        refreshPrice = liveRerollPrice,
                        refreshUsesProducePoint = true,
                        refreshRemainCount = -1,
                        intervalUpgradeRemainCount,
                        intervalCustomizeRemainCount,
                        selectIndex,
                        selectedName,
                        buyDisabled,
                        items,
                        error = (items.Count == 0 && !shopScreenOpen) ? "not in produce shop" : ""
                    };
                }

                Campus.InGame.Schedule.ScheduleShopScreenPresenter shop = topShop;
                if (shop == null)
                {
                    var shops = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleShopScreenPresenter>();
                    if (shops != null)
                    {
                        foreach (var s in shops)
                        {
                            if (s != null && s.gameObject != null && s.gameObject.activeInHierarchy) { shop = s; break; }
                        }
                    }
                }
                Campus.InGame.Schedule.ScheduleShopScreenView view = shop?._view;
                if (view == null)
                {
                    var views = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleShopScreenView>();
                    if (views != null)
                    {
                        foreach (var v in views)
                        {
                            if (v != null && v.gameObject != null && v.gameObject.activeInHierarchy) { view = v; break; }
                        }
                    }
                }

                var model = shop?._model;
                var prodArr = model?.ProductList;
                bool shopViewReady = view != null
                    && view._rootCanvasGroup != null
                    && IsCanvasChainReady(view._rootCanvasGroup.transform)
                    && !loading;
                bool regularShopOpen = shop != null && shopViewReady && prodArr != null && prodArr.Length > 0;

                if (prodArr != null && prodArr.Length > 0)
                {
                    for (int idx = 0; idx < prodArr.Length; idx++)
                    {
                        var s = prodArr[idx];
                        if (s == null) continue;
                        items.Add(BuildShopItem(s, idx));
                    }
                }
                else
                {
                    var all = Campus.Common.User.UserDataManager.UserProduceProgressShopList?.GetAll();
                    if (all != null)
                    {
                        var fallback = new List<Campus.Common.Proto.Client.Transaction.UserProduceProgressShop>();
                        foreach (var s in all) if (s != null) fallback.Add(s);
                        fallback.Sort((a, b) => a.PositionNumber.CompareTo(b.PositionNumber));
                        for (int idx = 0; idx < fallback.Count; idx++)
                        {
                            items.Add(BuildShopItem(fallback[idx], idx));
                        }
                    }
                }

                int shopSelectIndex = -1;
                try
                {
                    var sv = ReadReactiveValue(model, "SelectIndex");
                    if (sv is int si) shopSelectIndex = si;
                }
                catch { }
                string shopSelectedName = "";
                try { shopSelectedName = CampusTextValue(view?._selectProductName); } catch { }
                bool shopBuyDisabled = true;
                try { shopBuyDisabled = view?.BuyButton == null || view.BuyButton.IsDisabled; } catch { }

                var shopRerollBtn = view?.RerollButton;
                bool shopRefreshAvailable = !hiddenShopReroll && remainReroll > 0
                    && shopRerollBtn != null && shopRerollBtn.gameObject.activeInHierarchy;
                bool shopRefreshEnabled = shopRefreshAvailable && shopRerollBtn.IsEnabled && !shopRerollBtn.IsDisabled;
                bool shopRefreshReady = shopRefreshEnabled && shopViewReady && !errorSheet && noOverlay
                    && topShop != null && (model == null || !model.InProgress)
                    && IsCanvasChainReady(shopRerollBtn.transform)
                    && !PresenterUtil.IsBlockedByOverlay(shopRerollBtn.transform, out _);

                return new
                {
                    inProgress,
                    shopScreenOpen = regularShopOpen,
                    shopKind = (regularShopOpen || items.Count > 0) ? "shop" : "",
                    producePoint,
                    upgradePrice,
                    deletePrice,
                    remainRerollCount = remainReroll,
                    refreshAvailable = shopRefreshAvailable,
                    refreshEnabled = shopRefreshEnabled,
                    refreshReady = shopRefreshReady,
                    refreshPrice = 0,
                    refreshUsesProducePoint = false,
                    refreshRemainCount = remainReroll,
                    intervalUpgradeRemainCount = -1,
                    intervalCustomizeRemainCount = -1,
                    selectIndex = shopSelectIndex,
                    selectedName = shopSelectedName,
                    buyDisabled = shopBuyDisabled,
                    items,
                    error = (items.Count == 0 && !regularShopOpen) ? "not in produce shop" : ""
                };
            }
            catch (Exception e)
            {
                return new { inProgress = false, shopScreenOpen = false, shopKind = "", items, error = "produce_shop failed: " + e.Message };
            }
        }

        private static object BuildShopItem(Campus.Common.Proto.Client.Transaction.UserProduceProgressShop s, int idx)
        {
            int price = 0;
            bool discount = false;
            try { price = s.GetCurrentPrice(); } catch { try { price = s.Price; } catch { } }
            try { discount = s.IsDiscount(); } catch { }
            string resourceId = s.ResourceId ?? "";
            var resourceType = s.ResourceType;
            string rarity = LookupShopItemRarity(resourceType, resourceId, s.UpgradeCount);
            string description = "";
            try { description = DescribeSegments(s.DescriptionList); } catch { }
            string planType = "";
            if (resourceType == ProduceResourceType.ProduceDrink)
            {
                try
                {
                    var drink = s.Drink;
                    if (drink != null)
                        planType = DrinkPlanLabel(drink.PlanType);
                }
                catch { }
                if ((string.IsNullOrEmpty(planType) || string.IsNullOrEmpty(description)) && !string.IsNullOrEmpty(resourceId))
                {
                    try
                    {
                        var dm = Campus.Common.Master.MasterManager.ProduceDrinkMaster?.FindByKey(resourceId);
                        if (dm != null)
                        {
                            if (string.IsNullOrEmpty(planType))
                                planType = DrinkPlanLabel(dm.PlanType);
                            if (string.IsNullOrEmpty(description))
                                description = DescribeSegments(dm.ProduceDescriptions);
                        }
                    }
                    catch { }
                }
            }
            return new
            {
                index = idx,
                position = s.PositionNumber,
                name = s.Name ?? "",
                resourceId,
                resourceType = resourceType.ToString(),
                rarity,
                planType,
                description,
                price,
                nextPrice = s.NextPrice,
                purchased = s.Purchased,
                locked = s.Lock,
                upgradeCount = s.UpgradeCount,
                discount,
                canBuy = !s.Purchased && !s.Lock,
                isExclude = false,
                remainCount = -1,
                staminaRecoverValue = 0,
                slotCategory = "shop"
            };
        }

        private static string LookupShopItemRarity(ProduceResourceType resourceType, string resourceId, int upgradeCount)
        {
            if (string.IsNullOrEmpty(resourceId)) return "";
            try
            {
                if (resourceType == ProduceResourceType.ProduceDrink)
                {
                    var dm = Campus.Common.Master.MasterManager.ProduceDrinkMaster?.FindByKey(resourceId);
                    if (dm != null && dm.Rarity != ProduceDrinkRarity.Unknown)
                        return dm.Rarity.ToString();
                }
                else if (resourceType == ProduceResourceType.ProduceCard
                    || resourceType == ProduceResourceType.IdolCardProduceCard
                    || resourceType == ProduceResourceType.SupportCardProduceCard)
                {
                    var cm = Campus.Common.Master.MasterManager.ProduceCardMaster?.FindByKey(resourceId, upgradeCount)
                        ?? Campus.Common.Master.MasterManager.ProduceCardMaster?.FindByKey(resourceId, 0);
                    if (cm != null && cm.Rarity != ProduceCardRarity.Unknown)
                        return cm.Rarity.ToString();
                }
            }
            catch { }
            return "";
        }

        internal static object ReadProduceOuting()
        {
            var options = new List<object>();
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<ScheduleBusinessScreenPresenter>();
                bool outingScreenOpen = ps != null && ps.Length > 0;
                var all = Campus.Common.User.UserDataManager.UserProduceProgressBusinessList?.GetAll();
                if (all != null)
                {
                    int idx = 0;
                    foreach (var b in all)
                    {
                        if (b == null) continue;
                        options.Add(new
                        {
                            index = idx + 1,
                            type = b.BusinessType.ToString(),
                            name = b.Name ?? "",
                            stamina = b.Stamina,
                            producePoint = b.ProducePoint,
                            fanVoteValue = b.FanVoteValue,
                            number = b.Number
                        });
                        idx++;
                    }
                }
                return new
                {
                    outingScreenOpen,
                    options,
                    error = (options.Count == 0 && !outingScreenOpen) ? "no outing options" : ""
                };
            }
            catch (Exception e)
            {
                return new { outingScreenOpen = false, options, error = "produce_outing failed: " + e.Message };
            }
        }

        // ScheduleCustomize remains active underneath support/event selectors.
        // Resolve the actual top layer for both the snapshot and the later RPC.
        private static bool CustomizeForeground(out Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayPresenter overlay)
        {
            overlay = null;
            var layers = Campus.Common.ScreenLayerManager.Instance;
            if (layers == null || GameReaders.GoNamedActive("ErrorSheet(Clone)")) return false;
            var top = layers.GetTopLayer();
            if (top == null) return !layers.HasActive;
            var selector = top.TryCast<Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayPresenter>();
            if (selector == null || selector.IsClosing || !IsCanvasChainReady(selector.transform)) return false;
            var view = PresenterUtil.Member(selector, "_view") as Component;
            if (view != null && !IsCanvasChainReady(view.transform)) return false;
            overlay = selector;
            return true;
        }

        // Closing the selector does not settle the effect. Other effects
        // (e.g. a discount) can be queued behind it and must not be mistaken
        // for the one currently awaiting a card.
        private static bool UpgradePending()
        {
            var effects = Campus.Common.User.UserDataManager.UserProduceProgressEffectList?.GetAll();
            if (effects == null) return false;
            foreach (var effect in effects)
                if (effect.IsNext && effect.Type == ProduceEffectType.ProduceCardUpgrade) return true;
            return false;
        }

        internal static object ReadProduceCards()
        {
            var cards = new List<object>();
            try
            {
                ScheduleCustomizeScreenPresenter custPresenter = null;
                ScheduleCustomizeScreenView custView = null;
                try
                {
                    var ps = UnityEngine.Object.FindObjectsOfType<ScheduleCustomizeScreenPresenter>();
                    if (ps != null)
                    {
                        foreach (var p in ps)
                        {
                            if (p != null && p.gameObject != null && p.gameObject.activeInHierarchy) { custPresenter = p; break; }
                        }
                    }
                    var vs = UnityEngine.Object.FindObjectsOfType<ScheduleCustomizeScreenView>();
                    if (vs != null)
                    {
                        foreach (var v in vs)
                        {
                            if (v != null && v.gameObject != null && v.gameObject.activeInHierarchy) { custView = v; break; }
                        }
                    }
                }
                catch { }

                bool foreground = CustomizeForeground(out var activeOverlay) && !GameReaders.DetectLoading();
                bool overlayOpen = foreground && activeOverlay != null;
                bool screenReady = foreground && !overlayOpen && custPresenter != null
                    && custView != null
                    && IsCanvasChainReady(custView._contentRootCanvasGroup != null ? custView._contentRootCanvasGroup.transform : custView.transform);
                bool customizeScreenOpen = screenReady || overlayOpen;

                string customizePhase = "none";
                int remainingCustomizeCount = -1;
                int selectCustomizeIndex = -1;
                int selectedCardNumber = 0;
                int selectedCustomizeCount = 0;
                string selectedCustomizeId = "";
                int affordableCardCount = 0;
                bool customizeListReady = false;
                int selectableOptionCount = 0;
                bool executeReady = false;
                bool overlayDidCustomized = false;
                var eligibleCardNumbers = new List<int>();
                var customizeOptions = new List<object>();
                if (screenReady)
                {
                    var model = custPresenter._model;
                    if (model != null)
                    {
                        remainingCustomizeCount = model.RemainingCustomizeCount;
                        selectCustomizeIndex = model.SelectCustomizeIndex;
                        var selectedCard = model.SelectCard;
                        selectedCardNumber = selectedCard?.Number ?? 0;
                        selectedCustomizeCount = selectedCard?.GetCurrentCustomizeCount() ?? 0;
                        selectedCustomizeId = model.CurrentCustomizeId ?? "";
                    }
                    customizePhase = CustomizePhase(custView);
                    var grid = custPresenter._cardList;
                    customizeListReady = CustomizeGridReady(grid);
                    if (customizeListReady && customizePhase == "select_card")
                        ResolveCustomizeCard(grid, selectedCardNumber, remainingCustomizeCount, 0,
                            out _, out affordableCardCount, out eligibleCardNumbers, out _);
                    if (customizePhase == "select_option")
                    {
                        int? availablePP = null;
                        try
                        {
                            var prog = Campus.Common.User.UserDataManager.UserProduceProgress;
                            if (prog != null) availablePP = prog.ProducePoint;
                        }
                        catch { }
                        FindCustomizeOption(CollectCustomizeOptionViews(custView.CustomizeInfoButtonViews), -1,
                            model?.SelectCard, availablePP, null,
                            out selectableOptionCount, out _, out customizeOptions);
                        executeReady = CustomizeButtonReady(custView.ExecuteButton);
                    }
                }
                else if (overlayOpen)
                {
                    var ovModel = activeOverlay._model;
                    var ovView = PresenterUtil.Member(activeOverlay, "_view") as Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayView;
                    try { overlayDidCustomized = activeOverlay.DidCustomized; } catch { }
                    if (ovModel != null)
                    {
                        try { remainingCustomizeCount = ovModel._remainCustomizeCardCount?.Value ?? ovModel.RemainCustomizeCardCount?.Value ?? -1; } catch { }
                        var selCard = ovModel._selectedCard?.Value ?? ovModel.SelectedCard?.Value;
                        if (selCard != null)
                        {
                            try { selectedCardNumber = selCard.Number; } catch { }
                            try { selectedCustomizeCount = selCard.CurrentCustomizeCount; } catch { }
                        }
                        try { selectedCustomizeId = (ovModel._selectedCustomize?.Value ?? ovModel.SelectedCustomize?.Value)?.Id ?? ""; } catch { }
                    }
                    customizePhase = OverlayCustomizePhase(activeOverlay, ovModel, ovView);
                    var ovGrid = activeOverlay._cardList;
                    customizeListReady = CustomizeGridReady(ovGrid);
                    if (customizeListReady && customizePhase == "select_card")
                        ResolveCustomizeCard(ovGrid, selectedCardNumber, remainingCustomizeCount, 0,
                            out _, out affordableCardCount, out eligibleCardNumbers, out _);
                    if (customizePhase == "select_option" && ovView != null)
                    {
                        var ovOpts = CollectCustomizeOptionViews(ovView._customizeInfoButtons);
                        int? ovAvailablePP = null;
                        try { if (ovModel != null) ovAvailablePP = ovModel.GetUserProducePoint(); } catch { }
                        var ovSelCard = ovModel != null ? (ovModel._selectedCard?.Value ?? ovModel.SelectedCard?.Value) : null;
                        FindCustomizeOption(ovOpts, -1, ovSelCard?.UserCard, ovAvailablePP, ovModel,
                            out selectableOptionCount, out _, out customizeOptions);
                        if (!string.IsNullOrEmpty(selectedCustomizeId))
                        {
                            for (int oi = 0; oi < ovOpts.Count; oi++)
                            {
                                if (string.Equals(ovOpts[oi]?.Customize?.Id, selectedCustomizeId, StringComparison.Ordinal))
                                {
                                    selectCustomizeIndex = oi;
                                    break;
                                }
                            }
                        }
                        executeReady = CustomizeButtonReady(ovView.ExecuteCustomizeButton);
                    }
                }

                var all = Campus.Common.User.UserDataManager.UserProduceProgressProduceCardList?.GetAll();
                if (all != null)
                {
                    foreach (var c in all)
                    {
                        if (c == null) continue;
                        string name = "", rarity = "", category = "";
                        bool canCustomize = false;
                        try { canCustomize = c.CanCustomize(); } catch { }
                        try
                        {
                            var master = c.GetProduceCard();
                            if (master != null)
                            {
                                name = master.Name ?? "";
                                try { rarity = master.Rarity.ToString(); } catch { }
                                try { category = master.Category.ToString(); } catch { }
                            }
                        }
                        catch { }
                        cards.Add(new
                        {
                            number = c.Number,
                            produceCardId = c.ProduceCardId ?? "",
                            name,
                            rarity,
                            category,
                            upgradeCount = c.UpgradeCount,
                            customizing = c.Customizing,
                            deleted = c.Deleted,
                            canCustomize
                        });
                    }
                }
                return new
                {
                    customizeScreenOpen,
                    overlayOpen,
                    upgradePending = screenReady && UpgradePending(),
                    customizePhase,
                    remainingCustomizeCount,
                    selectCustomizeIndex,
                    selectedCardNumber,
                    selectedCustomizeCount,
                    selectedCustomizeId,
                    executeReady,
                    affordableCardCount,
                    customizeListReady,
                    selectableOptionCount,
                    overlayDidCustomized,
                    eligibleCardNumbers,
                    customizeOptions,
                    cards,
                    error = cards.Count == 0 ? "no produce cards" : ""
                };
            }
            catch (Exception e)
            {
                return new { customizeScreenOpen = false, cards, error = "produce_cards failed: " + e.Message };
            }
        }

        private static bool CustomizeButtonReady(Campus.Common.CampusButton button) =>
            button != null && button.IsEnabled && !button.IsDisabled && IsCanvasChainReady(button.transform)
            && !PresenterUtil.IsBlockedByOverlay(button.transform, out _);

        private static string CustomizePhase(ScheduleCustomizeScreenView view)
        {
            // The proceed button need not be enabled before selecting a card.
            // Do not resolve a fading-out control as the next phase.
            switch (view.CustomizeType)
            {
                case ScheduleCustomizeScreenView.CustomizeViewType.SelectCard:
                    if (IsCanvasChainReady(view._cardAreaCanvasGroup?.transform)
                        || IsCanvasChainReady(view._customizeButtonCanvasGroup?.transform)
                        || CustomizeButtonReady(view.GoNextButton))
                        return "select_card";
                    break;
                case ScheduleCustomizeScreenView.CustomizeViewType.CustomizeCard:
                    if (IsCanvasChainReady(view._customizeInfoButtonRootCanvasGroup?.transform)
                        || IsCanvasChainReady(view._executeButtonCanvasGroup?.transform))
                        return "select_option";
                    break;
            }
            return "transition";
        }

        private static string OverlayCustomizePhase(
            Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayPresenter overlay,
            Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayModel model,
            Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayView view)
        {
            if (overlay == null || model == null || view == null) return "transition";
            var state = Campus.InGame.Schedule.CustomizeViewState.None;
            try { state = model._viewState?.Value ?? model.ViewState?.Value ?? Campus.InGame.Schedule.CustomizeViewState.None; } catch { }
            switch (state)
            {
                case Campus.InGame.Schedule.CustomizeViewState.SelectCard:
                    if ((overlay._cardList != null && IsCanvasChainReady(overlay._cardList.transform))
                        || CustomizeButtonReady(view.SelectCardButton)
                        || CustomizeButtonReady(view.CancelButton)
                        || CustomizeButtonReady(view.EndButton))
                        return "select_card";
                    break;
                case Campus.InGame.Schedule.CustomizeViewState.SelectCustomize:
                    if (IsCanvasChainReady(view._customizeInfoButtonCanvasGroup?.transform)
                        || CustomizeButtonReady(view.ExecuteCustomizeButton)
                        || CustomizeButtonReady(view.BackButton))
                        return "select_option";
                    break;
            }
            return "transition";
        }

        private static List<ScheduleCustomizeInfoButtonView> CollectCustomizeOptionViews(
            Il2CppSystem.Collections.Generic.List<ScheduleCustomizeInfoButtonView> list)
        {
            var res = new List<ScheduleCustomizeInfoButtonView>();
            if (list == null) return res;
            for (int i = 0, count = list.Count; i < count; i++) res.Add(list[i]);
            return res;
        }

        private static List<ScheduleCustomizeInfoButtonView> CollectCustomizeOptionViews(
            Il2CppInterop.Runtime.InteropTypes.Arrays.Il2CppReferenceArray<ScheduleCustomizeInfoButtonView> arr)
        {
            var res = new List<ScheduleCustomizeInfoButtonView>();
            if (arr == null) return res;
            for (int i = 0, count = arr.Length; i < count; i++) res.Add(arr[i]);
            return res;
        }

        private static int GetCustomizeOptionCost(
            Campus.InGame.IUserProgressCustomizeProduceCard card,
            Campus.Common.Proto.Client.Master.ProduceCardCustomize customize,
            Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayModel ovModel)
        {
            if (customize == null) return 0;
            if (ovModel != null && card != null)
            {
                try { return ovModel.GetCustomizeCost(card, customize); } catch { }
            }
            if (card != null)
            {
                try
                {
                    var free = card.FreeCustomizes;
                    if (free != null && !string.IsNullOrEmpty(customize.Id))
                    {
                        int freeCount = PvpBridge.Count(free);
                        for (int i = 0; i < freeCount; i++)
                        {
                            if (string.Equals(free[i]?.Id, customize.Id, StringComparison.Ordinal))
                                return 0;
                        }
                    }
                }
                catch { }
            }
            try { return customize.GetAffectedConsumptionPoint(); } catch { }
            try { return customize.ProducePoint; } catch { }
            return 0;
        }

        private static int FindCustomizeOption(List<ScheduleCustomizeInfoButtonView> options, int preferred,
            Campus.InGame.IUserProgressCustomizeProduceCard card, int? availablePP,
            Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayModel ovModel,
            out int available, out bool exhausted, out List<object> optionInfos)
        {
            int selected = -1;
            bool hasRecipe = false, allLocked = true;
            available = 0;
            optionInfos = new List<object>();
            for (int i = 0, count = options?.Count ?? 0; i < count; i++)
            {
                var opt = options[i];
                if (opt == null || opt.Customize == null) continue;
                hasRecipe = true;
                float mask = opt._disbaleMaskCanvasGroup?.alpha ?? 0f;
                int cost = GetCustomizeOptionCost(card, opt.Customize, ovModel);
                bool lackCost = availablePP.HasValue && cost > availablePP.Value;
                bool locked = opt.IsLimitCustomizeCountPerCard || opt.IsLimitCustomizeSlotPerCustomize || mask >= 0.99f || lackCost;
                bool ready = !locked && mask <= 0.2f && CustomizeButtonReady(opt.Button);
                optionInfos.Add(new
                {
                    index = i,
                    customizeId = opt.Customize.Id ?? "",
                    cost,
                    lackCost,
                    available = ready,
                    locked
                });
                if (locked) continue;
                // A fading or obstructed button is not evidence of a price/level limit.
                allLocked = false;
                if (!ready) continue;
                available++;
                if (selected < 0 || i == preferred) selected = i;
            }
            exhausted = hasRecipe && allLocked;
            return selected;
        }

        private static bool CustomizeGridReady(ProduceCardCustomizeGridListPresenter grid) =>
            grid != null && grid.IsInitialized && !grid._isDoingSetItemModels && grid.ItemModels?.Count > 0;

        // Use the same eligibility for the observation and for the live click.
        // RemainCount alone includes unupgraded skills and trouble cards.
        private static bool IsCustomizeItemEligible(ProduceCardCustomizeGridListItemModel item, int remaining)
        {
            if (item == null || item.IsLackCost || item.RemainCount <= 0) return false;
            var card = item.Card;
            // RemainingCustomizeCount counts new target cards, not recipe purchases.
            if (card == null || (remaining == 0 && !card.Customizing)
                || !card.CanCustomize() || card.IsLockedCustomizeIdolSkillCard()) return false;
            return true;
        }

        private static ProduceCardCustomizeGridListItemModel ResolveCustomizeCard(
            ProduceCardCustomizeGridListPresenter grid,
            int selectedNumber,
            int remaining,
            int targetCardNumber,
            out int index,
            out int affordable,
            out List<int> eligibleCardNumbers,
            out string targetError)
        {
            index = -1;
            affordable = 0;
            eligibleCardNumbers = new List<int>();
            targetError = "";
            var items = grid.ItemModels;
            int bestScore = int.MinValue;
            ProduceCardCustomizeGridListItemModel best = null;
            ProduceCardCustomizeGridListItemModel foundTarget = null;
            int foundTargetIndex = -1;
            for (int i = 0, count = items.Count; i < count; i++)
            {
                var item = items[i];
                if (item == null) continue;
                var card = item.Card;
                if (targetCardNumber > 0 && card != null && card.Number == targetCardNumber)
                {
                    foundTarget = item;
                    foundTargetIndex = i;
                }
                if (!IsCustomizeItemEligible(item, remaining)) continue;
                affordable++;
                eligibleCardNumbers.Add(card.Number);
                if (targetCardNumber <= 0)
                {
                    int score = card.Number == selectedNumber ? int.MaxValue : item.RemainCount * 5 + card.UpgradeCount * 20;
                    if (score <= bestScore) continue;
                    bestScore = score;
                    best = item;
                    index = i;
                }
            }
            if (targetCardNumber > 0)
            {
                if (foundTarget == null)
                {
                    targetError = $"customize blocked: target card {targetCardNumber} not found";
                    return null;
                }
                if (!IsCustomizeItemEligible(foundTarget, remaining))
                {
                    targetError = $"customize blocked: target card {targetCardNumber} not eligible (lackCost={foundTarget.IsLackCost}, remain={foundTarget.RemainCount}, remainingSlots={remaining})";
                    return null;
                }
                index = foundTargetIndex;
                return foundTarget;
            }
            return best;
        }

        private static string ScenarioKeyForProduceType(ProduceType pt)
        {
            switch (pt)
            {
                case ProduceType.FirstStar: return "hajime";
                case ProduceType.NextIdolAudition: return "nia";
                case ProduceType.HatsuboshiIdolFestival: return "hif";
                default: return pt.ToString().ToLowerInvariant();
            }
        }

        private static string PlanLabelForType(ProducePlanType plan)
        {
            switch (plan)
            {
                case ProducePlanType.Plan1: return "Sense";
                case ProducePlanType.Plan2: return "Logic";
                case ProducePlanType.Plan3: return "Anomaly";
                case ProducePlanType.Common: return "Common";
                default: return plan.ToString();
            }
        }

        private static string DrinkPlanLabel(ProducePlanType plan)
        {
            return plan == ProducePlanType.Unknown ? "" : PlanLabelForType(plan);
        }

        private static int RarityWeight(IdolCardRarity r)
        {
            switch (r)
            {
                case IdolCardRarity.Ssr: return 3;
                case IdolCardRarity.Sr: return 2;
                case IdolCardRarity.R: return 1;
                default: return 0;
            }
        }

        private static bool AllConditionsValid(
            Il2CppSystem.Collections.Generic.List<Campus.Common.Proto.Client.Master.ConditionSet> list)
        {
            if (list == null || list.Count == 0) return true;
            for (int i = 0; i < list.Count; i++)
            {
                var c = list[i];
                if (c != null && !c.IsValid()) return false;
            }
            return true;
        }

        private static bool IsProduceViewable(Campus.Common.Proto.Client.Master.Produce pr)
        {
            if (pr == null) return false;
            try { return AllConditionsValid(pr.GetViewConditionSet()); }
            catch { return true; }
        }

        private static bool IsProduceUnlocked(Campus.Common.Proto.Client.Master.Produce pr)
        {
            if (pr == null) return false;
            try { return AllConditionsValid(pr.GetUnlockConditionSet()); }
            catch { return true; }
        }

        private static object ReadReactiveValue(object owner, string propName)
        {
            if (owner == null) return null;
            var rp = PresenterUtil.Member(owner, propName);
            if (rp == null) return null;
            return PresenterUtil.Member(rp, "Value") ?? rp;
        }

        private static readonly object CatalogCacheLock = new object();
        private static DateTime _catalogCachedAtUtc = DateTime.MinValue;
        private static int _catalogCachedOwnedCount = -1;
        private static int _catalogCachedUnlockedProduceCount = -1;
        private static List<object> _cachedGroups;
        private static List<object> _cachedChars;
        private static List<object> _cachedCards;

        private static int CountUnlockedProduces()
        {
            int count = 0;
            try
            {
                var allGroups = Campus.Common.Master.MasterManager.ProduceGroupMaster?
                    .GetAllWithSortByKey(Campus.Common.Master.ProduceGroupSortType.Id_Asc);
                if (allGroups == null) return -1;
                for (int i = 0; i < allGroups.Count; i++)
                {
                    var g = allGroups[i];
                    if (g == null) continue;
                    bool viewable = true, unlocked = true;
                    try { viewable = g.IsViewConditionValid(); } catch { }
                    try { unlocked = g.IsUnlockConditionValid(); } catch { }
                    if (!viewable || !unlocked) continue;
                    var ids = g.ProduceIds;
                    if (ids == null) continue;
                    var seen = new HashSet<string>(StringComparer.Ordinal);
                    for (int j = 0; j < ids.Count; j++)
                    {
                        string pid = ids[j];
                        if (string.IsNullOrEmpty(pid) || !seen.Add(pid)) continue;
                        var pr = Campus.Common.Master.MasterManager.ProduceMaster?.FindByKey(pid);
                        if (pr != null && IsProduceViewable(pr) && IsProduceUnlocked(pr))
                            count++;
                    }
                }
            }
            catch { return -1; }
            return count;
        }

        private static string CurrentIdolCardId(Campus.OutGame.ProduceIdolSelectScreenModel model)
        {
            // CurrentCard.Value is exposed as IUserCard, which has no CardId.
            // Read the live instance, not the master cache or the requested ID.
            var card = model.CurrentCard?.Value;
            if (card == null) return "";
            return card.TryCast<Campus.Common.Proto.Client.Transaction.UserIdolCard>()?.IdolCardId
                ?? card.TryCast<Campus.Common.Data.IUserCardInfo>()?.CardId
                ?? "";
        }

        internal static object ReadProducePrepareState(bool includeFormation) => ReadPrepareSnapshot(includeFormation);

        private static object ReadPrepareSnapshot(bool includeFormation = false)
        {
            string screenState = GameReaders.DetectScreenState();
            bool topOpen = false;
            string currentProduceGroupId = "";
            bool idolSelectOpen = false;
            string selectedProduceGroupId = "";
            string selectedScenarioKey = "";
            string selectedProduceId = "";
            string selectedProduceName = "";
            string selectedIdolCardId = "";
            string selectedCharacterId = "";
            string selectedIdolCardName = "";
            bool selectedIdolDisabled = false;
            string selectedIdolDisableReason = "";
            bool isHifFinalRound = false;
            string selectedSelectionMemoryId = "";
            var screen = GameReaders.TopScreen();
            bool supportSelectOpen = screen?.TryCast<Campus.OutGame.ProduceSupportCardSelectScreenPresenter>() != null;
            bool memorySelectOpen = screen?.TryCast<Campus.OutGame.ProduceMemorySelectScreenPresenter>() != null;
            var startPresenter = screen?.TryCast<Campus.OutGame.ProduceStartScreenPresenter>();
            bool startConfirmOpen = startPresenter != null;
            if (startPresenter != null)
            {
                try
                {
                    var startInfo = startPresenter._model?.SelectInfo;
                    isHifFinalRound = startInfo?.Produce?.ProduceSplitType == ProduceSplitType.Final;
                    selectedSelectionMemoryId = startInfo?.SelectionMemory?.Id ?? "";
                }
                catch { }
            }

            try
            {
                var tops = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ProduceTopScreenPresenter>();
                if (tops != null && tops.Length > 0 && tops[0] != null && tops[0].gameObject.activeInHierarchy)
                {
                    topOpen = true;
                    try { currentProduceGroupId = (ReadReactiveValue(tops[0]._model, "SelectedProduceGroupId") as string) ?? ""; } catch { }
                }
            }
            catch { }

            try
            {
                var idols = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ProduceIdolSelectScreenPresenter>();
                if (idols != null && idols.Length > 0 && idols[0] != null && idols[0].gameObject.activeInHierarchy)
                {
                    idolSelectOpen = true;
                    var model = idols[0]._model;
                    if (model != null)
                    {
                        try
                        {
                            isHifFinalRound = model.IsHifFinalRound;
                            selectedSelectionMemoryId = model.CurrentSelectionMemory?.Value?.Id
                                ?? model.SelectInfo?.SelectionMemory?.Id ?? "";
                        }
                        catch { }
                        try
                        {
                            var si = model.SelectInfo;
                            if (si != null)
                            {
                                selectedProduceGroupId = si.ProduceGroup?.Id ?? "";
                                selectedProduceId = si.Produce?.Id ?? "";
                                selectedProduceName = si.Produce?.Name ?? "";
                                if (si.ProduceGroup != null)
                                {
                                    try { selectedScenarioKey = ScenarioKeyForProduceType(si.ProduceGroup.Type); } catch { }
                                }
                            }
                        }
                        catch { }
                        try
                        {
                            selectedIdolCardId = CurrentIdolCardId(model);
                            if (!string.IsNullOrEmpty(selectedIdolCardId))
                            {
                                var ic = Campus.Common.Master.MasterManager.IdolCardMaster?.FindByKey(selectedIdolCardId);
                                if (ic != null)
                                {
                                    selectedCharacterId = ic.CharacterId ?? "";
                                    selectedIdolCardName = ic.Name ?? "";
                                }
                                if (!string.IsNullOrEmpty(selectedCharacterId))
                                {
                                    var dis = model.GetDisableData(selectedCharacterId);
                                    if (dis != null && dis.IsDisable)
                                    {
                                        selectedIdolDisabled = true;
                                        selectedIdolDisableReason = !string.IsNullOrEmpty(dis.DisableProduceCharacterMessage)
                                            ? dis.DisableProduceCharacterMessage
                                            : (dis.DisableChallengeModeMessage ?? "disabled");
                                    }
                                }
                            }
                        }
                        catch { }
                    }
                }
            }
            catch { }

            return new
            {
                screenState,
                topOpen,
                currentProduceGroupId,
                idolSelectOpen,
                selectedProduceGroupId,
                selectedScenarioKey,
                selectedProduceId,
                selectedProduceName,
                selectedIdolCardId,
                selectedCharacterId,
                selectedIdolCardName,
                selectedIdolDisabled,
                selectedIdolDisableReason,
                isHifFinalRound,
                selectedSelectionMemoryId,
                supportSelectOpen,
                memorySelectOpen,
                startConfirmOpen,
                formation = includeFormation && (supportSelectOpen || memorySelectOpen || startConfirmOpen || (idolSelectOpen && isHifFinalRound))
                    ? ProduceFormation.Read() : null
            };
        }

        internal static object ReadProduceCatalog()
        {
            var groupsOut = new List<object>();
            var charsOut = new List<object>();
            var cardsOut = new List<object>();
            string error = "";
            int ownedCardCount = -1;
            try
            {
                var allOwnedCheck = Campus.Common.User.UserDataManager.UserIdolCardList?.GetAll();
                if (allOwnedCheck != null) ownedCardCount = allOwnedCheck.Count;
            }
            catch { }
            int unlockedProduceCount = CountUnlockedProduces();
            List<object> cachedGroups = null;
            List<object> cachedChars = null;
            List<object> cachedCards = null;
            lock (CatalogCacheLock)
            {
                if (_cachedGroups != null && _cachedChars != null && _cachedCards != null
                    && (DateTime.UtcNow - _catalogCachedAtUtc).TotalSeconds < 30.0
                    && ownedCardCount == _catalogCachedOwnedCount
                    && unlockedProduceCount == _catalogCachedUnlockedProduceCount)
                {
                    cachedGroups = _cachedGroups;
                    cachedChars = _cachedChars;
                    cachedCards = _cachedCards;
                }
            }
            if (cachedGroups != null)
            {
                return new
                {
                    groups = cachedGroups,
                    characters = cachedChars,
                    idolCards = cachedCards,
                    prepare = ReadPrepareSnapshot(),
                    error = ""
                };
            }
            try
            {
                // 1. Produce groups & individual scenarios/difficulties
                var rawGroups = new List<Campus.Common.Proto.Client.Master.ProduceGroup>();
                try
                {
                    var allGroups = Campus.Common.Master.MasterManager.ProduceGroupMaster?
                        .GetAllWithSortByKey(Campus.Common.Master.ProduceGroupSortType.Id_Asc);
                    if (allGroups != null)
                    {
                        for (int i = 0; i < allGroups.Count; i++)
                        {
                            var g = allGroups[i];
                            if (g != null) rawGroups.Add(g);
                        }
                    }
                }
                catch { }
                rawGroups.Sort((a, b) => a.Order.CompareTo(b.Order));

                int builtUnlockedProduceCount = 0;
                foreach (var g in rawGroups)
                {
                    bool viewable = true, unlocked = true;
                    string lockDesc = "";
                    try { viewable = g.IsViewConditionValid(); } catch { }
                    try { unlocked = g.IsUnlockConditionValid(); } catch { }
                    try { lockDesc = g.GetLockDescription() ?? ""; } catch { }
                    if (!viewable) continue;

                    var rawProds = new List<Campus.Common.Proto.Client.Master.Produce>();
                    var seenProdIds = new HashSet<string>(StringComparer.Ordinal);
                    try
                    {
                        var ids = g.ProduceIds;
                        if (ids != null)
                        {
                            for (int i = 0; i < ids.Count; i++)
                            {
                                string pid = ids[i];
                                if (string.IsNullOrEmpty(pid) || !seenProdIds.Add(pid)) continue;
                                var pr = Campus.Common.Master.MasterManager.ProduceMaster?.FindByKey(pid);
                                if (pr != null) rawProds.Add(pr);
                            }
                        }
                    }
                    catch { }
                    rawProds.Sort(CompareProduces);

                    var prodsOut = new List<object>();
                    foreach (var pr in rawProds)
                    {
                        if (!IsProduceViewable(pr)) continue;
                        bool prUnlocked = unlocked && IsProduceUnlocked(pr);
                        if (prUnlocked) builtUnlockedProduceCount++;
                        string diffRank = "";
                        try { diffRank = pr.DifficultyRank.ToString(); } catch { }
                        string splitType = "";
                        try { splitType = pr.ProduceSplitType.ToString(); } catch { }
                        prodsOut.Add(new
                        {
                            id = pr.Id ?? "",
                            name = pr.Name ?? "",
                            produceGroupId = g.Id ?? "",
                            produceType = pr.ProduceType.ToString(),
                            scenarioKey = ScenarioKeyForProduceType(pr.ProduceType),
                            difficultyRank = diffRank,
                            splitType,
                            steps = pr.Steps,
                            actionPoint = pr.ActionPointQuantity,
                            unlocked = prUnlocked,
                            order = pr.Order
                        });
                    }

                    groupsOut.Add(new
                    {
                        id = g.Id ?? "",
                        name = g.Name ?? "",
                        produceType = g.Type.ToString(),
                        scenarioKey = ScenarioKeyForProduceType(g.Type),
                        unlocked,
                        lockDescription = lockDesc,
                        order = g.Order,
                        produces = prodsOut
                    });
                }

                // 2. Characters lookup & ordering
                var charOrder = new Dictionary<string, int>(StringComparer.Ordinal);
                var charNames = new Dictionary<string, string>(StringComparer.Ordinal);
                var charList = new List<Campus.Common.Proto.Client.Master.Character>();
                try
                {
                    var allChars = Campus.Common.Master.MasterManager.CharacterMaster?
                        .GetAllWithSortByKey(Campus.Common.Master.CharacterSortType.Id_Asc);
                    if (allChars != null)
                    {
                        for (int i = 0; i < allChars.Count; i++)
                        {
                            var ch = allChars[i];
                            if (ch == null || !ch.IsPlayable) continue;
                            charList.Add(ch);
                        }
                    }
                }
                catch { }
                charList.Sort((a, b) => a.Order.CompareTo(b.Order));
                for (int i = 0; i < charList.Count; i++)
                {
                    string cid = charList[i].Id ?? "";
                    charOrder[cid] = charList[i].Order;
                    charNames[cid] = charList[i].Name ?? cid;
                }

                // 3. Owned P-Idol cards
                var ownedCounts = new Dictionary<string, int>(StringComparer.Ordinal);
                var rawCards = new List<(int chOrd, int rarOrd, int pot, int lim, string id, object dto)>();
                try
                {
                    var allOwned = Campus.Common.User.UserDataManager.UserIdolCardList?.GetAll();
                    if (allOwned != null)
                    {
                        foreach (var uc in allOwned)
                        {
                            if (uc == null) continue;
                            string cardId = uc.IdolCardId ?? "";
                            if (string.IsNullOrEmpty(cardId)) continue;
                            var ic = uc.GetIdolCard() ?? Campus.Common.Master.MasterManager.IdolCardMaster?.FindByKey(cardId);
                            if (ic == null) continue;

                            string cid = ic.CharacterId ?? "";
                            string chName = charNames.TryGetValue(cid, out var cn) ? cn : (ic.CharacterName ?? cid);
                            int cOrd = charOrder.TryGetValue(cid, out var co) ? co : 9999;
                            ownedCounts[cid] = ownedCounts.TryGetValue(cid, out var curCnt) ? curCnt + 1 : 1;

                            int lim = 0, pot = 0, vo = 0, da = 0, vi = 0, sta = 0;
                            try { lim = uc.LevelLimitRankInt; } catch { try { lim = (int)uc.LevelLimitRank; } catch { } }
                            try { pot = uc.PotentialRankInt; } catch { try { pot = (int)uc.PotentialRank; } catch { } }
                            try { vo = uc.ProduceVocalStatusUp; } catch { }
                            try { da = uc.ProduceDanceStatusUp; } catch { }
                            try { vi = uc.ProduceVisualStatusUp; } catch { }
                            try { sta = uc.ProduceStaminaStatusUp; } catch { }

                            string rarity = ic.Rarity.ToString();
                            string planType = ic.PlanType.ToString();
                            string planLabel = PlanLabelForType(ic.PlanType);

                            rawCards.Add((cOrd, RarityWeight(ic.Rarity), pot, lim, cardId, new
                            {
                                idolCardId = cardId,
                                characterId = cid,
                                characterName = chName,
                                name = ic.Name ?? cardId,
                                rarity,
                                planType,
                                planLabel,
                                levelLimitRank = lim,
                                potentialRank = pot,
                                vocal = vo,
                                dance = da,
                                visual = vi,
                                stamina = sta
                            }));
                        }
                    }
                }
                catch (Exception e) { error = "read user idol cards: " + e.Message; }

                rawCards.Sort((a, b) =>
                {
                    int c = a.chOrd.CompareTo(b.chOrd);
                    if (c != 0) return c;
                    c = b.rarOrd.CompareTo(a.rarOrd);
                    if (c != 0) return c;
                    c = b.pot.CompareTo(a.pot);
                    if (c != 0) return c;
                    c = b.lim.CompareTo(a.lim);
                    if (c != 0) return c;
                    return string.CompareOrdinal(a.id, b.id);
                });
                foreach (var rc in rawCards) cardsOut.Add(rc.dto);

                foreach (var ch in charList)
                {
                    string cid = ch.Id ?? "";
                    int cnt = ownedCounts.TryGetValue(cid, out var oc) ? oc : 0;
                    if (cnt == 0) continue;
                    charsOut.Add(new
                    {
                        id = cid,
                        name = ch.Name ?? cid,
                        ownedCardCount = cnt,
                        order = ch.Order
                    });
                }

                if (string.IsNullOrEmpty(error) && groupsOut.Count > 0)
                {
                    lock (CatalogCacheLock)
                    {
                        _cachedGroups = groupsOut;
                        _cachedChars = charsOut;
                        _cachedCards = cardsOut;
                        _catalogCachedAtUtc = DateTime.UtcNow;
                        _catalogCachedOwnedCount = ownedCardCount;
                        _catalogCachedUnlockedProduceCount = unlockedProduceCount >= 0 ? unlockedProduceCount : builtUnlockedProduceCount;
                    }
                }

                return new
                {
                    groups = groupsOut,
                    characters = charsOut,
                    idolCards = cardsOut,
                    prepare = ReadPrepareSnapshot(),
                    error
                };
            }
            catch (Exception e)
            {
                return new
                {
                    groups = groupsOut,
                    characters = charsOut,
                    idolCards = cardsOut,
                    prepare = ReadPrepareSnapshot(),
                    error = "produce_catalog failed: " + e.Message
                };
            }
        }

        // ---- Actions --------------------------------------------------------

        internal static string ProduceEnter()
        {
            try
            {
                Campus.OutGame.OutGameTransitionUtility.To(Campus.ScreenState.ProduceTop, true, false, null);
                return "opened ProduceTop";
            }
            catch (Exception e) { return "produce_enter failed: " + e.Message; }
        }

        internal static string ProduceSelectScenario(string produceId, string produceGroupId, string scenario)
        {
            try
            {
                var tops = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ProduceTopScreenPresenter>();
                if (tops == null || tops.Length == 0 || tops[0] == null || !tops[0].gameObject.activeInHierarchy)
                    return "NOT_ON_PRODUCE_TOP";

                var presenter = tops[0];
                var model = presenter._model;
                if (model == null) return "ProduceTopScreenModel unavailable";

                var items = ReadInteropList<Campus.OutGame.ProduceSelectPageListItemModel>(model.GetItemModels(), 32);
                if (items.Count == 0) return "no produce groups available on ProduceTop";

                string wantProdId = (produceId ?? "").Trim();
                string wantGroupId = (produceGroupId ?? "").Trim();
                string wantScenario = (scenario ?? "").Trim().ToLowerInvariant();
                if (wantScenario == "auto") wantScenario = "";

                Campus.OutGame.ProduceSelectPageListItemModel matchedItem = null;
                Campus.Common.Proto.Client.Master.Produce matchedProduce = null;

                // 1. Exact produceId match ONLY (no silent fallthrough)
                if (!string.IsNullOrEmpty(wantProdId))
                {
                    foreach (var it in items)
                    {
                        var grp = it?.ProduceGroup;
                        if (grp == null) continue;
                        var candidates = CollectItemProduces(it);
                        foreach (var pr in candidates)
                        {
                            if (pr != null && string.Equals(pr.Id, wantProdId, StringComparison.OrdinalIgnoreCase))
                            {
                                matchedItem = it;
                                matchedProduce = pr;
                                break;
                            }
                        }
                        if (matchedProduce != null) break;
                    }
                    if (matchedItem == null || matchedProduce == null)
                        return $"SCENARIO_NOT_FOUND: produce={wantProdId}";
                }
                // 2. Exact produceGroupId match ONLY (no fallback to scenario/focused)
                else if (!string.IsNullOrEmpty(wantGroupId))
                {
                    foreach (var it in items)
                    {
                        var grp = it?.ProduceGroup;
                        if (grp == null) continue;
                        if (string.Equals(grp.Id, wantGroupId, StringComparison.OrdinalIgnoreCase))
                        {
                            matchedItem = it;
                            matchedProduce = PickDefaultUnlockedProduce(it, model);
                            break;
                        }
                    }
                    if (matchedItem == null)
                        return $"SCENARIO_NOT_FOUND: group={wantGroupId}";
                }
                // 3. Scenario key (`hajime`/`nia`/`hif`) match ONLY (no fallback to focused)
                else if (!string.IsNullOrEmpty(wantScenario))
                {
                    foreach (var it in items)
                    {
                        var grp = it?.ProduceGroup;
                        if (grp == null) continue;
                        bool scenHit = string.Equals(ScenarioKeyForProduceType(grp.Type), wantScenario, StringComparison.OrdinalIgnoreCase)
                            || string.Equals(grp.Type.ToString(), wantScenario, StringComparison.OrdinalIgnoreCase);
                        if (!scenHit) continue;
                        matchedItem = it;
                        matchedProduce = PickDefaultUnlockedProduce(it, model);
                        if (matchedProduce != null) break;
                    }
                    if (matchedItem == null)
                        return $"SCENARIO_NOT_FOUND: scenario={wantScenario}";
                }
                // 4. All three empty/auto: fallback to currently focused ProduceTop group
                else
                {
                    int curIdx = model.CurrentIndex;
                    if (curIdx >= 0 && curIdx < items.Count) matchedItem = items[curIdx];
                    else matchedItem = items[0];
                    matchedProduce = PickDefaultUnlockedProduce(matchedItem, model);
                }

                if (matchedItem == null || matchedItem.ProduceGroup == null)
                    return $"SCENARIO_NOT_FOUND: group={wantGroupId} produce={wantProdId} scenario={wantScenario}";
                if (!matchedItem.IsUnlockConditionValid)
                    return $"SCENARIO_LOCKED: {matchedItem.ProduceGroup.Name} ({matchedItem.LockDescription})";
                if (matchedProduce == null)
                    return $"PRODUCE_NOT_FOUND in group {matchedItem.ProduceGroup.Id}";
                if (!IsProduceUnlocked(matchedProduce))
                    return $"PRODUCE_LOCKED: {matchedProduce.Name} ({matchedProduce.Id})";
                if (IsHifFinalBlocked(matchedProduce, matchedItem, model, out var hifLockReason))
                    return $"PRODUCE_LOCKED: {matchedProduce.Name} ({matchedProduce.Id}) ({hifLockReason})";
                // Keep the carousel aligned to the chosen ProduceGroup before transitioning
                try
                {
                    if (presenter._listPresenter != null && matchedItem.Index != model.CurrentIndex)
                    {
                        presenter._listPresenter.SelectIndex(matchedItem.Index, true);
                    }
                }
                catch { }

                presenter.TryMoveToNextScreenAsync(matchedItem.ProduceGroup, matchedProduce, PresenterUtil.GetCt(presenter));
                return $"scenario selected: {matchedItem.ProduceGroup.Name} / {matchedProduce.Name} ({matchedProduce.Id})";
            }
            catch (Exception e) { return "produce_select_scenario failed: " + e.Message; }
        }

        private static List<Campus.Common.Proto.Client.Master.Produce> CollectItemProduces(
            Campus.OutGame.ProduceSelectPageListItemModel item)
        {
            var result = new List<Campus.Common.Proto.Client.Master.Produce>();
            var seen = new HashSet<string>(StringComparer.Ordinal);
            try
            {
                var meet = ReadInteropList<Campus.Common.Proto.Client.Master.Produce>(item.MeetConditionsProduces, 32);
                foreach (var p in meet)
                {
                    if (p != null && seen.Add(p.Id ?? "")) result.Add(p);
                }
            }
            catch { }
            try
            {
                var ids = item.ProduceGroup?.ProduceIds;
                if (ids != null)
                {
                    for (int i = 0; i < ids.Count; i++)
                    {
                        string pid = ids[i];
                        if (string.IsNullOrEmpty(pid) || !seen.Add(pid)) continue;
                        var pr = Campus.Common.Master.MasterManager.ProduceMaster?.FindByKey(pid);
                        if (pr != null && IsProduceViewable(pr)) result.Add(pr);
                    }
                }
            }
            catch { }
            result.Sort(CompareProduces);
            return result;
        }

        private static int CompareProduces(
            Campus.Common.Proto.Client.Master.Produce a,
            Campus.Common.Proto.Client.Master.Produce b)
        {
            if (ReferenceEquals(a, b)) return 0;
            if (a == null) return -1;
            if (b == null) return 1;
            int otA = 0, otB = 0;
            try { otA = (int)a.ProduceSelectScreenOrderType; } catch { }
            try { otB = (int)b.ProduceSelectScreenOrderType; } catch { }
            int c = otA.CompareTo(otB);
            if (c != 0) return c;
            int ordA = 0, ordB = 0;
            try { ordA = a.Order; } catch { }
            try { ordB = b.Order; } catch { }
            c = ordA.CompareTo(ordB);
            if (c != 0) return c;
            return string.CompareOrdinal(a.Id ?? "", b.Id ?? "");
        }

        private static int ProduceDifficultyScore(Campus.Common.Proto.Client.Master.Produce pr)
        {
            if (pr == null) return 0;
            string name = "";
            try { name = pr.Name ?? ""; } catch { }
            if (name.IndexOf("レジェンド", StringComparison.Ordinal) >= 0 || name.IndexOf("legend", StringComparison.OrdinalIgnoreCase) >= 0) return 400;
            if (name.IndexOf("マスター", StringComparison.Ordinal) >= 0 || name.IndexOf("master", StringComparison.OrdinalIgnoreCase) >= 0) return 300;
            if (name.IndexOf("プロ", StringComparison.Ordinal) >= 0 || name.IndexOf("pro", StringComparison.OrdinalIgnoreCase) >= 0) return 200;
            if (name.IndexOf("レギュラー", StringComparison.Ordinal) >= 0 || name.IndexOf("regular", StringComparison.OrdinalIgnoreCase) >= 0) return 100;
            if (name.IndexOf("本戦", StringComparison.Ordinal) >= 0 || name.IndexOf("final", StringComparison.OrdinalIgnoreCase) >= 0) return 200;
            if (name.IndexOf("選抜", StringComparison.Ordinal) >= 0 || name.IndexOf("selection", StringComparison.OrdinalIgnoreCase) >= 0) return 100;
            try
            {
                if (pr.ProduceSplitType == ProduceSplitType.Final) return 200;
                if (pr.ProduceSplitType == ProduceSplitType.Selection) return 100;
            }
            catch { }
            try
            {
                int raw = pr.DifficultyRank;
                if (raw >= 0) return (raw + 1) * 100;
            }
            catch { }
            return 0;
        }

        private static bool IsHifFinalBlocked(
            Campus.Common.Proto.Client.Master.Produce pr,
            Campus.OutGame.ProduceSelectPageListItemModel item,
            Campus.OutGame.ProduceTopScreenModel topModel,
            out string reason)
        {
            reason = "";
            if (pr == null) return false;
            bool isHifFinal = false;
            try { isHifFinal = pr.ProduceSplitType == ProduceSplitType.Final; } catch { }
            if (!isHifFinal) return false;

            bool emptyMem = false;
            bool disabledBtn = false;
            bool lockedBtn = false;
            if (item != null)
            {
                try { disabledBtn = item.IsDisabledHifFinalButton; } catch { }
                try { lockedBtn = item.IsLockedHifFinalButton; } catch { }
            }
            if (topModel != null)
            {
                try { emptyMem = topModel.IsEmptySelectionMemory(); } catch { }
                try { if (!disabledBtn) disabledBtn = topModel.IsDisabledHifFinalButton(); } catch { }
                try { if (!lockedBtn) lockedBtn = topModel.IsLockedHifFinalButton(); } catch { }
            }

            if (emptyMem || disabledBtn)
            {
                reason = "no selection memory";
                return true;
            }
            if (lockedBtn)
            {
                reason = "HIF final locked";
                return true;
            }
            return false;
        }

        private static Campus.Common.Proto.Client.Master.Produce PickDefaultUnlockedProduce(
            Campus.OutGame.ProduceSelectPageListItemModel item,
            Campus.OutGame.ProduceTopScreenModel topModel = null)
        {
            var list = CollectItemProduces(item);
            Campus.Common.Proto.Client.Master.Produce best = null;
            int bestDiff = -1;
            int bestGrowth = -1;
            int bestOrderType = int.MinValue;
            int bestOrder = int.MinValue;
            foreach (var p in list)
            {
                if (p == null || !IsProduceUnlocked(p)) continue;
                if (IsHifFinalBlocked(p, item, topModel, out _)) continue;
                int diff = ProduceDifficultyScore(p);
                int growth = 0;
                try { growth = p.IdolCardParameterGrowthLimit; } catch { }
                int orderType = 0;
                try { orderType = (int)p.ProduceSelectScreenOrderType; } catch { }
                int ord = 0;
                try { ord = p.Order; } catch { }
                if (best == null
                    || diff > bestDiff
                    || (diff == bestDiff && growth > bestGrowth)
                    || (diff == bestDiff && growth == bestGrowth && orderType > bestOrderType)
                    || (diff == bestDiff && growth == bestGrowth && orderType == bestOrderType && ord > bestOrder))
                {
                    best = p;
                    bestDiff = diff;
                    bestGrowth = growth;
                    bestOrderType = orderType;
                    bestOrder = ord;
                }
            }
            return best ?? (list.Count > 0 ? list[0] : null);
        }

        internal static string ProduceSelectIdol(string idolCardId, string characterId, bool confirm,
            bool confirmOnly, out string resolvedCardId)
        {
            resolvedCardId = "";
            try
            {
                var presenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ProduceIdolSelectScreenPresenter>();
                if (presenters == null || presenters.Length == 0 || presenters[0] == null || !presenters[0].gameObject.activeInHierarchy)
                    return "NOT_ON_IDOL_SELECT";

                var presenter = presenters[0];
                var model = presenter._model;
                if (model == null) return "ProduceIdolSelectScreenModel unavailable";

                string wantCardId = (idolCardId ?? "").Trim();
                string wantCharId = (characterId ?? "").Trim();
                if (confirmOnly && (!confirm || wantCardId.Length == 0))
                    return "IDOL_CONFIRM_INVALID: expected an explicit idolCardId";
                Campus.Common.Proto.Client.Transaction.UserIdolCard targetUserCard = null;
                Campus.Common.Proto.Client.Master.IdolCard targetMaster = null;

                bool isHifFinal = false;
                try { isHifFinal = model.IsHifFinalRound; } catch { }
                HashSet<string> hifCardIds = null;
                if (isHifFinal)
                {
                    hifCardIds = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                    try
                    {
                        var sms = model._selectionMemories ?? Campus.Common.User.UserDataManager.ApiResponseCacheData?.SelectionMemories;
                        if (sms != null)
                        {
                            var col = sms.Cast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<Campus.Common.Data.ISelectionMemory>>();
                            for (int i = 0; i < col.Count; i++)
                            {
                                var sm = sms[i];
                                if (sm != null && !string.IsNullOrEmpty(sm.IdolCardId))
                                    hifCardIds.Add(sm.IdolCardId);
                            }
                        }
                    }
                    catch { }
                }

                var allOwned = Campus.Common.User.UserDataManager.UserIdolCardList?.GetAll();
                if (!string.IsNullOrEmpty(wantCardId))
                {
                    if (allOwned != null)
                    {
                        foreach (var uc in allOwned)
                        {
                            if (uc != null && string.Equals(uc.IdolCardId, wantCardId, StringComparison.OrdinalIgnoreCase))
                            {
                                targetUserCard = uc;
                                targetMaster = uc.GetIdolCard() ?? Campus.Common.Master.MasterManager.IdolCardMaster?.FindByKey(uc.IdolCardId);
                                break;
                            }
                        }
                    }
                    if (targetUserCard == null)
                        return $"IDOL_CARD_NOT_OWNED: {wantCardId}";
                    if (isHifFinal && hifCardIds != null && hifCardIds.Count > 0 && !hifCardIds.Contains(targetUserCard.IdolCardId))
                        return $"IDOL_NO_SELECTION_MEMORY: {wantCardId}";
                }
                else if (!string.IsNullOrEmpty(wantCharId))
                {
                    int bestScore = -1;
                    if (allOwned != null)
                    {
                        foreach (var uc in allOwned)
                        {
                            if (uc == null) continue;
                            var ic = uc.GetIdolCard() ?? Campus.Common.Master.MasterManager.IdolCardMaster?.FindByKey(uc.IdolCardId);
                            if (ic == null) continue;
                            if (!string.Equals(ic.CharacterId, wantCharId, StringComparison.OrdinalIgnoreCase)) continue;
                            if (isHifFinal && hifCardIds != null && hifCardIds.Count > 0 && !hifCardIds.Contains(uc.IdolCardId)) continue;
                            int pot = 0, lim = 0;
                            try { pot = uc.PotentialRankInt; } catch { }
                            try { lim = uc.LevelLimitRankInt; } catch { }
                            int sc = RarityWeight(ic.Rarity) * 10000 + pot * 100 + lim;
                            if (sc > bestScore)
                            {
                                bestScore = sc;
                                targetUserCard = uc;
                                targetMaster = ic;
                            }
                        }
                    }
                    if (targetUserCard == null)
                        return isHifFinal
                            ? $"IDOL_NO_SELECTION_MEMORY: character={wantCharId}"
                            : $"CHARACTER_CARD_NOT_OWNED: {wantCharId}";
                }
                else
                {
                    string curId = CurrentIdolCardId(model);
                    if (string.IsNullOrEmpty(curId)) return "NO_CURRENT_IDOL_SELECTED";
                    wantCardId = curId;
                    targetMaster = Campus.Common.Master.MasterManager.IdolCardMaster?.FindByKey(curId);
                }

                resolvedCardId = targetUserCard != null ? targetUserCard.IdolCardId : wantCardId;
                string resolvedCharId = targetMaster?.CharacterId ?? wantCharId;
                string resolvedCardName = targetMaster?.Name ?? resolvedCardId;
                string resolvedCharName = targetMaster?.CharacterName ?? resolvedCharId;

                if (!string.IsNullOrEmpty(resolvedCharId))
                {
                    try
                    {
                        var dis = model.GetDisableData(resolvedCharId);
                        if (dis != null && dis.IsDisable)
                        {
                            string reason = !string.IsNullOrEmpty(dis.DisableProduceCharacterMessage)
                                ? dis.DisableProduceCharacterMessage
                                : (dis.DisableChallengeModeMessage ?? "character disabled for this scenario");
                            return $"IDOL_DISABLED: {resolvedCharName} ({reason})";
                        }
                    }
                    catch { }
                }

                // Confirmation must not restart the selection animation or silently
                // switch back if the player changed cards between readback and click.
                string currentId = CurrentIdolCardId(model);
                if (!confirmOnly && targetUserCard != null &&
                    !string.Equals(currentId, resolvedCardId, StringComparison.OrdinalIgnoreCase))
                {
                    if (model.IsTransitioning || model.IsBlockSetCurrentCard)
                        return "IDOL_SELECT_NOT_READY: card selection is transitioning";
                    try { presenter._cardListPresenter?.SetCurrentCard(resolvedCardId, true); } catch { }
                    presenter.TrySetCurrentCard(true, resolvedCardId);
                    if (!confirm)
                        return $"idol selection requested: {resolvedCharName} [{resolvedCardName}] ({resolvedCardId})";
                    currentId = CurrentIdolCardId(model);
                }

                if (!string.Equals(currentId, resolvedCardId, StringComparison.OrdinalIgnoreCase))
                    return $"IDOL_SELECT_NOT_APPLIED: current card is '{currentId}', expected '{resolvedCardId}'";

                if (confirm)
                {
                    if (model.IsTransitioning)
                        return $"IDOL_CONFIRM_NOT_READY: screen is transitioning for {resolvedCharName} [{resolvedCardName}] ({resolvedCardId})";

                    var views = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ProduceIdolSelectScreenView>();
                    if (views == null || views.Length == 0 || views[0] == null || views[0].gameObject == null || !views[0].gameObject.activeInHierarchy || views[0].EnterButton == null)
                        return $"IDOL_CONFIRM_NOT_READY: EnterButton unavailable for {resolvedCharName} [{resolvedCardName}] ({resolvedCardId})";

                    var btn = views[0].EnterButton;
                    if (!IsCanvasChainReady(btn.transform))
                        return $"IDOL_CONFIRM_NOT_READY: EnterButton canvas not ready for {resolvedCharName} [{resolvedCardName}] ({resolvedCardId})";
                    if (btn.IsDisabled || !btn.IsEnabled)
                        return $"IDOL_ENTER_DISABLED: {resolvedCharName} [{resolvedCardName}] ({resolvedCardId})";
                    if (PresenterUtil.InvokeCampusButton(btn, out var detail))
                        return $"idol selected & confirmed: {resolvedCharName} [{resolvedCardName}] ({resolvedCardId}) ({detail})";
                    // A callback exception may have occurred after dispatch. Never replay it.
                    var code = detail.StartsWith("blocked:", StringComparison.Ordinal)
                        ? "IDOL_CONFIRM_NOT_READY" : "IDOL_CONFIRM_FAILED";
                    return $"{code}: EnterButton not interactable ({detail}) for {resolvedCharName} [{resolvedCardName}] ({resolvedCardId})";
                }

                return $"idol selected: {resolvedCharName} [{resolvedCardName}] ({resolvedCardId})";
            }
            catch (Exception e) { return "produce_select_idol failed: " + e.Message; }
        }

        internal static string ProduceStepChoose(string step, int index1)
        {
            try
            {
                var p = Campus.Common.User.UserDataManager.UserProduceProgress;
                if (p == null || !p.IsInProgress) return "no produce run in progress";
                var day = FindPendingScheduleDay();
                if (day == null) return "no pending schedule day";
                var candidates = Campus.InGame.Schedule.ScheduleStepUtility.GetStepDataList(day);
                if (candidates == null) return "step candidates unavailable";

                var view = FindReadyScheduleView();
                if (view == null)
                {
                    string[] openers = { "ProduceNavi/Button", "DestinationButton", "MenuButtonList/MenuButton" };
                    foreach (var path in openers)
                    {
                        var target = GameActions.FindTarget(path);
                        if (target == null) continue;
                        GameActions.InvokeButtonCallback(path);
                        return "schedule screen not ready; triggered " + path;
                    }
                    return "schedule screen is not ready";
                }

                var cells = SplitStepCells(candidates, view);
                ProduceStepData chosen = null;
                int cellIndex = -1;
                string want = (step ?? "").Trim();
                if (want.Length > 0)
                {
                    string wantType = want.Contains("|") ? want.Split('|')[0] : want;
                    for (int i = 0; i < candidates.Count; i++)
                    {
                        var c = candidates[i];
                        if (c == null) continue;
                        if (string.Equals(c.StepType.ToString(), wantType, StringComparison.OrdinalIgnoreCase))
                        {
                            chosen = c;
                            for (int k = 0; k < cells.Count; k++)
                                if (cells[k].StepType == c.StepType) { cellIndex = k; break; }
                            break;
                        }
                    }
                    if (chosen == null) return $"step \"{step}\" is not offered today";
                }
                else
                {
                    if (index1 < 1 || index1 > cells.Count) return $"index out of range (1..{cells.Count})";
                    chosen = cells[index1 - 1];
                    cellIndex = index1 - 1;
                }

                if (cellIndex >= 0)
                {
                    var sel = view.GetType().GetMethod("ScheduleButtonSelect",
                        BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic,
                        null, new[] { typeof(int) }, null);
                    if (sel != null) sel.Invoke(view, new object[] { cellIndex });
                }

                view.onStepButtonDecide.Invoke(chosen.StepType);
                return $"{chosen.StepType} decision requested";
            }
            catch (Exception e) { return "produce_step_choose failed: " + e.Message; }
        }

        internal static string ProduceEventChoose(int index1)
        {
            try
            {
                if (GameReaders.DetectLoading()) return "EVENT_BUSY_LOADING";
                var presenters = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleEventScreenPresenter>();
                if (presenters != null && presenters.Length > 0 && presenters[0] != null)
                {
                    if (BoolMember(presenters[0], "_isBusy", false))
                        return "EVENT_PRESENTER_BUSY";
                    var model = PresenterUtil.Member(presenters[0], "_model");
                    if (model != null)
                    {
                        if (BoolMember(model, "IsEventExecuting", false))
                            return "EVENT_ALREADY_EXECUTING";
                        if (BoolMember(model, "IsEventExecuted", false))
                            return "EVENT_ALREADY_EXECUTED";
                    }
                }

                var views = UnityEngine.Object.FindObjectsOfType<ProduceChoicesView>();
                if (views == null || views.Length == 0) return "no produce choices view";
                var view = views[0];
                if (!IsCanvasChainReady(view.transform))
                    return "EVENT_VIEW_NOT_READY";
                var buttons = PresenterUtil.Member(view, "_buttons");
                int count = ArrayLength(buttons);
                if (count == 0) return "no choice buttons";
                if (index1 < 1 || index1 > count) return $"index out of range (1..{count})";

                var btn = ListItem(buttons, index1 - 1) as ProduceChoicesButton;
                if (btn == null || !btn.IsValid || btn.IsDisabled || !IsCanvasChainReady(btn.transform))
                    return $"choice {index1} not selectable";

                var t = view.GetType();
                var sel = t.GetMethod("OnIndexSelected", BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic,
                    null, new[] { typeof(int) }, null);
                sel?.Invoke(view, new object[] { index1 - 1 });

                var exec = t.GetMethod("OnExecuteAsync", BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
                if (exec == null) return "OnExecuteAsync not found";
                exec.Invoke(view, new object[] { index1 - 1, PresenterUtil.GetCt(view) });
                return $"event choice {index1} execution requested";
            }
            catch (Exception e) { return "produce_event_choose failed: " + e.Message; }
        }

        internal static string ProduceRewardAction(string action, int index1)
        {
            try
            {
                if (GameReaders.DetectLoading()) return "REWARD_BUSY_LOADING";
                var view = FindReadyRewardView();
                if (view == null) return "no ready produce reward screen";
                var t = view.GetType();
                var rows = ReadInteropList<ProduceRewardData>(PresenterUtil.Member(view, "_rewardList"), 8);
                int count = rows.Count;
                if (count == 0) return "reward list is empty";

                string act = (action ?? "select").Trim().ToLowerInvariant();
                if (act == "") act = "select";

                if (index1 >= 1 && index1 <= count)
                {
                    var sel = t.GetMethod("SelectReward", BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic,
                        null, new[] { typeof(int) }, null);
                    sel?.Invoke(view, new object[] { index1 - 1 });
                }

                if (act == "select") return $"reward slot {index1} selected";
                if (act == "skip")
                {
                    var skipBtn = PresenterUtil.Member(view, "_skipButton");
                    if (!IsButtonReady(skipBtn)) return "skip is not enabled";
                    var skip = t.GetMethod("SelectSkip", BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
                    if (skip == null) return "SelectSkip not found";
                    skip.Invoke(view, null);
                    return "reward skip requested";
                }

                var btn = act == "receive" ? view._receiveButton : act == "reroll" ? view._rerollButton : view._excludeButton;
                if (!IsButtonReady(btn)) return $"{act} is not enabled";

                string method = act == "receive" ? "DecideReceiveAsync" : act == "reroll" ? "ClickRerollAsync" : "ClickExcludeAsync";
                var m = t.GetMethod(method, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
                if (m == null) return $"{method} not found";
                m.Invoke(view, new object[] { PresenterUtil.GetCt(view) });
                return $"reward {act} requested (slot={index1})";
            }
            catch (Exception e) { return "produce_reward_action failed: " + e.Message; }
        }

        private static Campus.InGame.Schedule.ScheduleIntervalProductButton ResolveIntervalProductButton(
            Campus.InGame.Schedule.ScheduleIntervalScreenView view,
            IntervalSlotEntry entry)
        {
            var content = view?._productButtons;
            if (content == null || entry == null) return null;
            switch (entry.SlotCategory)
            {
                case "buy_card":
                    return content.buyCardButtons != null && entry.CategoryIndex < content.buyCardButtons.Length
                        ? content.buyCardButtons[entry.CategoryIndex] : null;
                case "change_card":
                    return content.changeCardButtons != null && entry.CategoryIndex < content.changeCardButtons.Length
                        ? content.changeCardButtons[entry.CategoryIndex] : null;
                case "buy_drink":
                    return content.buyDrinkButtons != null && entry.CategoryIndex < content.buyDrinkButtons.Length
                        ? content.buyDrinkButtons[entry.CategoryIndex] : null;
                case "card_upgrade":
                    return content.upgradeCardButton;
                case "card_customize":
                    return content.customizeCardButton;
                case "recover_stamina":
                    return content.recoverStaminaButton;
                default:
                    try { return content.GetProductButton(entry.Product.ResourceType, entry.CategoryIndex); }
                    catch { return null; }
            }
        }

        private static string ProduceIntervalBuy(Campus.InGame.Schedule.ScheduleIntervalScreenPresenter p, int index0)
        {
            if (p == null || !p.gameObject.activeInHierarchy)
                return "no produce shop screen";
            var view = p._view;
            if (view == null || !view.gameObject.activeInHierarchy || view._rootCanvasGroup == null
                || !IsCanvasChainReady(view._rootCanvasGroup.transform))
                return "SHOP_VIEW_NOT_READY";

            var model = p._model;
            var entries = CollectIntervalProducts(model);
            if (index0 < 0 || index0 >= entries.Count)
                return $"SHOP_INDEX_OUT_OF_RANGE: {index0}";

            var entry = entries[index0];
            var prod = entry.Product;
            if (prod == null) return $"SHOP_SLOT_EMPTY: {index0}";
            string prodName = "";
            try { prodName = prod.Name ?? ""; } catch { }
            if (prod.Purchased) return $"SHOP_ALREADY_PURCHASED: {prodName}";
            if (prod.IsExclude) return $"SHOP_BUY_DISABLED: excluded index={index0} pos={prod.PositionNumber} name={prodName}";

            var edit = prod.TryCast<Campus.InGame.Schedule.ScheduleIntervalCardEditProduct>();
            if (edit != null && edit.RemainCount <= 0)
                return $"SHOP_BUY_DISABLED: no remaining count index={index0} pos={prod.PositionNumber} name={prodName}";
            if (!prod.CanBuy)
                return $"SHOP_BUY_DISABLED: interval product unavailable (canBuy=false) index={index0} pos={prod.PositionNumber} name={prodName}";

            int price = prod.Price;
            var prog = Campus.Common.User.UserDataManager.UserProduceProgress;
            int pp = prog != null ? prog.ProducePoint : 0;
            if (price > pp)
                return $"SHOP_BUY_DISABLED: insufficient PP (price={price}, pp={pp}) index={index0} pos={prod.PositionNumber} name={prodName}";
            if (prod.ResourceType == ProduceResourceType.Stamina && (model.IsStaminaMax() || (prog != null && prog.IsStaminaMax)))
                return $"SHOP_BUY_DISABLED: stamina already max index={index0} pos={prod.PositionNumber} name={prodName}";

            var prodBtn = ResolveIntervalProductButton(view, entry);
            if (prodBtn != null)
            {
                if (prodBtn._isSoldout) return $"SHOP_ALREADY_PURCHASED: {prodName}";
                if (prodBtn._isEmpty) return $"SHOP_SLOT_EMPTY: {index0}";
            }

            // CardUpgrade / CardCustomize / CardDelete / Stamina buttons on ScheduleInterval directly
            // invoke TryBuyProductAsync on click (opening their card selector overlay or
            // ProduceStaminaRecoverSheetPresenter) without updating model.SelectedProduct or using
            // view.ExecuteButton.
            bool isDirectService = prod.ResourceType == ProduceResourceType.CardUpgrade
                || prod.ResourceType == ProduceResourceType.CardCustomize
                || prod.ResourceType == ProduceResourceType.CardDelete
                || prod.ResourceType == ProduceResourceType.Stamina;
            if (isDirectService)
            {
                var svcBtn = prodBtn?.Button;
                if (svcBtn == null || !svcBtn.gameObject.activeInHierarchy || !svcBtn.IsEnabled || svcBtn.IsDisabled
                    || !IsCanvasChainReady(svcBtn.transform))
                    return $"SHOP_BUY_DISABLED: interval service button not ready index={index0} pos={prod.PositionNumber} name={prodName}";
                if (PresenterUtil.InvokeCampusButton(svcBtn, out var svcDetail))
                    return $"produce shop buy clicked (interval, service={prod.ResourceType}, slot={entry.SlotCategory}, index={index0}, pos={prod.PositionNumber}, name={prodName}, via={svcDetail})";
                return $"SHOP_BUY_DISABLED: interval service button blocked ({svcDetail}) index={index0} pos={prod.PositionNumber} name={prodName}";
            }

            bool selected = false;
            string selectDetail = "";
            try
            {
                if (prodBtn?.Button != null)
                    selected = PresenterUtil.InvokeCampusButton(prodBtn.Button, out selectDetail);
            }
            catch { }
            if (!selected)
            {
                if (selectDetail.StartsWith("blocked:", StringComparison.Ordinal))
                    return $"SHOP_BUY_DISABLED: interval product button {selectDetail} index={index0} pos={prod.PositionNumber} name={prodName}";
                p.OnSelectProduct(prod.ResourceType, entry.CategoryIndex);
                selectDetail = $"OnSelectProduct({prod.ResourceType},{entry.CategoryIndex})";
            }

            if (prod.ResourceType == ProduceResourceType.CardChange
                && Campus.Common.ScreenLayerManager.Instance?.HasActive == true)
                return $"produce shop buy clicked (interval, service={prod.ResourceType}, slot={entry.SlotCategory}, index={index0}, pos={prod.PositionNumber}, name={prodName}, via={selectDetail})";

            var selProd = model.SelectedProduct?.Value;
            if (selProd == null || selProd.PositionNumber != prod.PositionNumber)
                return $"SHOP_BUY_DISABLED: interval selection mismatch index={index0} pos={prod.PositionNumber} name={prodName}";

            var execModel = model.ExecuteButtonModel?.Value;
            if (execModel != null && execModel.IsDisabled)
                return $"SHOP_BUY_DISABLED: execute disabled ({execModel.DisabledStatus}) index={index0} pos={prod.PositionNumber} name={prodName}";

            var execBtn = view.ExecuteButton;
            if (execBtn == null || execBtn.IsDisabled || !execBtn.IsEnabled || !IsCanvasChainReady(execBtn.transform))
                return $"SHOP_BUY_DISABLED: execute button not ready index={index0} pos={prod.PositionNumber} name={prodName} via={selectDetail}";

            if (PresenterUtil.InvokeCampusButton(execBtn, out var detail))
                return $"produce shop buy clicked (interval, slot={entry.SlotCategory}, index={index0}, pos={prod.PositionNumber}, name={prodName}, sel={selectDetail}, exec={detail})";

            return $"SHOP_BUY_BUTTON_UNWIRED: index={index0} pos={prod.PositionNumber}";
        }

        internal static string ProduceShopBuy(int index0)
        {
            try
            {
                if (GameReaders.DetectLoading()) return "SHOP_BUSY_LOADING";
                if (GameReaders.GoNamedActive("ErrorSheet(Clone)")) return "SHOP_ERROR_SHEET_ACTIVE";
                var layers = Campus.Common.ScreenLayerManager.Instance;
                var topLayer = layers?.GetTopLayer();
                if (topLayer != null)
                    return $"SHOP_OVERLAY_ACTIVE: {PresenterUtil.GetIl2CppTypeName(topLayer)}";
                if (layers != null && layers.HasActive)
                    return "SHOP_OVERLAY_ACTIVE: unknown";
                var topScreen = GameReaders.TopScreen();
                var interval = topScreen?.TryCast<Campus.InGame.Schedule.ScheduleIntervalScreenPresenter>();
                if (interval != null)
                    return ProduceIntervalBuy(interval, index0);
                var p = topScreen?.TryCast<Campus.InGame.Schedule.ScheduleShopScreenPresenter>();
                if (p == null || !p.gameObject.activeInHierarchy)
                    return "no produce shop screen";
                var view = p._view;
                if (view == null || !view.gameObject.activeInHierarchy || view._rootCanvasGroup == null
                    || !IsCanvasChainReady(view._rootCanvasGroup.transform))
                    return "SHOP_VIEW_NOT_READY";

                var model = p._model;
                var prodArr = model?.ProductList;
                if (prodArr == null || index0 < 0 || index0 >= prodArr.Length)
                    return $"SHOP_INDEX_OUT_OF_RANGE: {index0}";
                var item = prodArr[index0];
                if (item == null) return $"SHOP_SLOT_EMPTY: {index0}";
                if (item.Purchased) return $"SHOP_ALREADY_PURCHASED: {item.Name}";
                if (item.Lock) return $"SHOP_ITEM_LOCKED: {item.Name}";
                if (model.InProgress) return "SHOP_ALREADY_IN_PROGRESS";

                int price = 0;
                try { price = item.GetCurrentPrice(); } catch { try { price = item.Price; } catch { } }
                var prog = Campus.Common.User.UserDataManager.UserProduceProgress;
                int pp = prog != null ? prog.ProducePoint : 0;
                if (price > pp)
                    return $"SHOP_BUY_DISABLED: insufficient PP (price={price}, pp={pp}) index={index0} pos={item.PositionNumber} name={item.Name}";

                var btnList = view.ProductButtonList;
                var prodBtn = (btnList != null && index0 < btnList.Length) ? btnList[index0] : null;
                if (prodBtn != null)
                {
                    if (prodBtn._isSoldout) return $"SHOP_ALREADY_PURCHASED: {item.Name}";
                    if (prodBtn._isLock) return $"SHOP_ITEM_LOCKED: {item.Name}";
                    if (prodBtn._isExclude) return $"SHOP_BUY_DISABLED: excluded index={index0} pos={item.PositionNumber} name={item.Name}";
                }

                // CardUpgrade and CardDelete buttons directly open their card selector overlay
                // on click instead of selecting into view.BuyButton (ExchangeButton).
                bool isDirectService = item.ResourceType == ProduceResourceType.CardUpgrade
                    || item.ResourceType == ProduceResourceType.CardDelete;
                if (isDirectService)
                {
                    var svcBtn = prodBtn?.Button;
                    if (svcBtn == null || !svcBtn.gameObject.activeInHierarchy || !svcBtn.IsEnabled || svcBtn.IsDisabled
                        || !IsCanvasChainReady(svcBtn.transform))
                        return $"SHOP_BUY_DISABLED: service button not ready index={index0} pos={item.PositionNumber} name={item.Name}";
                    if (prodBtn != null && !prodBtn._canBuy)
                        return $"SHOP_BUY_DISABLED: service unavailable (canBuy=false) index={index0} pos={item.PositionNumber} name={item.Name}";
                    if (PresenterUtil.InvokeCampusButton(svcBtn, out var svcDetail))
                        return $"produce shop buy clicked (service={item.ResourceType}, index={index0}, pos={item.PositionNumber}, name={item.Name}, via={svcDetail})";
                    return $"SHOP_BUY_DISABLED: service button blocked ({svcDetail}) index={index0} pos={item.PositionNumber} name={item.Name}";
                }

                // Select via the real UI product button so the presenter's native click handler binds selection & BuyButton
                bool clickedProductBtn = false;
                string selectDetail = "";
                try
                {
                    if (prodBtn?.Button != null)
                    {
                        clickedProductBtn = PresenterUtil.InvokeCampusButton(prodBtn.Button, out selectDetail);
                    }
                }
                catch { }
                if (!clickedProductBtn)
                {
                    if (selectDetail.StartsWith("blocked:", StringComparison.Ordinal))
                        return $"SHOP_BUY_DISABLED: product button {selectDetail} index={index0} pos={item.PositionNumber} name={item.Name}";
                    p.SelectProduct(index0);
                    selectDetail = "SelectProduct(" + index0 + ")";
                }

                var buyBtn = view.BuyButton;
                if (buyBtn == null || buyBtn.IsDisabled || !buyBtn.IsEnabled || !IsCanvasChainReady(buyBtn.transform))
                    return $"SHOP_BUY_DISABLED: index={index0} pos={item.PositionNumber} name={item.Name} via={selectDetail}";

                if (PresenterUtil.InvokeCampusButton(buyBtn, out var detail))
                    return $"produce shop buy clicked (index={index0}, pos={item.PositionNumber}, name={item.Name}, sel={selectDetail}, buy={detail})";

                return $"SHOP_BUY_BUTTON_UNWIRED: index={index0} pos={item.PositionNumber}";
            }
            catch (Exception e) { return "produce_shop_buy failed: " + e.Message; }
        }

        internal static ActionResult ProduceShopRefresh(JsonElement p)
        {
            try
            {
                if (GameReaders.DetectLoading())
                    return ActionResult.Blocked("SHOP_BUSY_LOADING");
                if (GameReaders.GoNamedActive("ErrorSheet(Clone)"))
                    return ActionResult.Blocked("SHOP_ERROR_SHEET_ACTIVE");
                var layers = Campus.Common.ScreenLayerManager.Instance;
                var topLayer = layers?.GetTopLayer();
                if (topLayer != null)
                    return ActionResult.Blocked($"SHOP_OVERLAY_ACTIVE: {PresenterUtil.GetIl2CppTypeName(topLayer)}");
                if (layers != null && layers.HasActive)
                    return ActionResult.Blocked("SHOP_OVERLAY_ACTIVE: unknown");

                JsonElement priceEl = default;
                bool hasExpectedPrice = p.ValueKind == JsonValueKind.Object
                    && p.TryGetProperty("expectedPrice", out priceEl)
                    && priceEl.ValueKind != JsonValueKind.Null;
                int expectedPrice = -1;
                if (hasExpectedPrice)
                {
                    if (priceEl.ValueKind != JsonValueKind.Number || !priceEl.TryGetInt32(out expectedPrice) || expectedPrice < 0)
                        return ActionResult.Blocked("SHOP_REFRESH_INVALID_EXPECTED_PRICE");
                }
                JsonElement ppEl = default;
                bool hasExpectedPP = p.ValueKind == JsonValueKind.Object
                    && p.TryGetProperty("expectedPP", out ppEl)
                    && ppEl.ValueKind != JsonValueKind.Null;
                int expectedPP = -1;
                if (hasExpectedPP)
                {
                    if (ppEl.ValueKind != JsonValueKind.Number || !ppEl.TryGetInt32(out expectedPP) || expectedPP < 0)
                        return ActionResult.Blocked("SHOP_REFRESH_INVALID_EXPECTED_PP");
                }
                string expectedKind = BridgeDispatch.Str(p, "expectedShopKind").Trim();

                var prog = Campus.Common.User.UserDataManager.UserProduceProgress;
                if (prog == null || !prog.IsInProgress)
                    return ActionResult.Unavailable("NO_PRODUCE_IN_PROGRESS");
                int pp = prog.ProducePoint;
                if (hasExpectedPP && pp != expectedPP)
                    return ActionResult.Blocked($"SHOP_PP_MISMATCH: expected={expectedPP}, actual={pp}");

                var topScreen = GameReaders.TopScreen();
                var interval = topScreen?.TryCast<Campus.InGame.Schedule.ScheduleIntervalScreenPresenter>();
                if (interval != null && interval.gameObject.activeInHierarchy)
                {
                    if (!string.IsNullOrEmpty(expectedKind) && !string.Equals(expectedKind, "interval", StringComparison.OrdinalIgnoreCase))
                        return ActionResult.Blocked($"SHOP_KIND_MISMATCH: expected={expectedKind}, actual=interval");
                    var view = interval._view;
                    if (view == null || !view.gameObject.activeInHierarchy || view._rootCanvasGroup == null
                        || !IsCanvasChainReady(view._rootCanvasGroup.transform))
                        return ActionResult.Blocked("SHOP_VIEW_NOT_READY");

                    int price = prog.IntervalRerollPrice;
                    try
                    {
                        var rp = interval._model?.RerollPrice;
                        if (rp != null) price = rp.Value;
                    }
                    catch { }
                    if (price < 0)
                        return ActionResult.Blocked("SHOP_REFRESH_PRICE_UNAVAILABLE");
                    if (hasExpectedPrice && price != expectedPrice)
                        return ActionResult.Blocked($"SHOP_REFRESH_PRICE_MISMATCH: expected={expectedPrice}, actual={price}");
                    if (pp < price)
                        return ActionResult.Blocked($"SHOP_REFRESH_INSUFFICIENT_PP: price={price}, pp={pp}");

                    var btn = view.RerollButton;
                    if (btn == null || !btn.gameObject.activeInHierarchy || !btn.IsEnabled || btn.IsDisabled
                        || !IsCanvasChainReady(btn.transform))
                        return ActionResult.Blocked($"SHOP_REFRESH_DISABLED: interval price={price}, pp={pp}");
                    if (PresenterUtil.IsBlockedByOverlay(btn.transform, out var blocker))
                        return ActionResult.Blocked("SHOP_REFRESH_BLOCKED: " + blocker);

                    return PresenterUtil.Press(btn, $"produce_shop_refresh (interval, price={price}, pp={pp}): ", "SHOP_REFRESH_BUTTON_UNWIRED");
                }

                var shop = topScreen?.TryCast<Campus.InGame.Schedule.ScheduleShopScreenPresenter>();
                if (shop != null && shop.gameObject.activeInHierarchy)
                {
                    if (!string.IsNullOrEmpty(expectedKind) && !string.Equals(expectedKind, "shop", StringComparison.OrdinalIgnoreCase))
                        return ActionResult.Blocked($"SHOP_KIND_MISMATCH: expected={expectedKind}, actual=shop");
                    var view = shop._view;
                    if (view == null || !view.gameObject.activeInHierarchy || view._rootCanvasGroup == null
                        || !IsCanvasChainReady(view._rootCanvasGroup.transform))
                        return ActionResult.Blocked("SHOP_VIEW_NOT_READY");
                    if (shop._model != null && shop._model.InProgress)
                        return ActionResult.Blocked("SHOP_ALREADY_IN_PROGRESS");

                    bool hidden = false;
                    try { hidden = prog.HiddenShopReroll; } catch { }
                    int remain = 0;
                    try { remain = prog.ShopRemainRerollCount; } catch { }
                    if (hidden || remain <= 0)
                        return ActionResult.Blocked($"SHOP_REFRESH_NO_REMAINING_COUNT: remain={remain}");
                    if (hasExpectedPrice && expectedPrice != 0)
                        return ActionResult.Blocked($"SHOP_REFRESH_PRICE_MISMATCH: expected={expectedPrice}, actual=0");

                    var btn = view.RerollButton;
                    if (btn == null || !btn.gameObject.activeInHierarchy || !btn.IsEnabled || btn.IsDisabled
                        || !IsCanvasChainReady(btn.transform))
                        return ActionResult.Blocked($"SHOP_REFRESH_DISABLED: shop remain={remain}, pp={pp}");
                    if (PresenterUtil.IsBlockedByOverlay(btn.transform, out var blocker))
                        return ActionResult.Blocked("SHOP_REFRESH_BLOCKED: " + blocker);

                    return PresenterUtil.Press(btn, $"produce_shop_refresh (shop, remain={remain}, pp={pp}): ", "SHOP_REFRESH_BUTTON_UNWIRED");
                }

                return ActionResult.Unavailable("NO_PRODUCE_SHOP_SCREEN");
            }
            catch (Il2CppInterop.Runtime.Il2CppException e)
            {
                return ActionResult.Failed("produce_shop_refresh failed: " + e.Message);
            }
            catch (Exception e)
            {
                return ActionResult.Failed("produce_shop_refresh failed: " + e.Message);
            }
        }

        internal static string ProduceShopReroll()
        {
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleShopScreenPresenter>();
                if (ps == null || ps.Length == 0) return "no produce shop screen";
                ps[0].RerollShopAsync(PresenterUtil.GetCt(ps[0]));
                return "produce shop reroll requested";
            }
            catch (Exception e) { return "produce_shop_reroll failed: " + e.Message; }
        }

        internal static string ProduceShopExit()
        {
            if (GameReaders.DetectLoading()) return "SHOP_EXIT_BUSY_LOADING";
            if (GameReaders.GoNamedActive("ErrorSheet(Clone)")) return "SHOP_EXIT_ERROR_SHEET_ACTIVE";
            var layers = Campus.Common.ScreenLayerManager.Instance;
            var topLayer = layers?.GetTopLayer();
            if (topLayer != null)
                return $"SHOP_EXIT_OVERLAY_ACTIVE: {PresenterUtil.GetIl2CppTypeName(topLayer)}";
            if (layers != null && layers.HasActive)
                return "SHOP_EXIT_OVERLAY_ACTIVE: unknown";
            var topInterval = GameReaders.TopScreen()?.TryCast<Campus.InGame.Schedule.ScheduleIntervalScreenPresenter>();
            if (topInterval != null && topInterval.gameObject.activeInHierarchy && topInterval._view?.CloseButton != null)
            {
                if (PresenterUtil.InvokeCampusButton(topInterval._view.CloseButton, out var idetail))
                    return "shop exit (interval): " + idetail;
                return "SHOP_EXIT_BLOCKED: interval close button " + idetail;
            }
            var views = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleShopScreenView>();
            if (views != null && views.Length > 0 && views[0] != null && views[0].gameObject.activeInHierarchy)
            {
                if (PresenterUtil.InvokeCampusButton(views[0].CloseButton, out var detail))
                    return "shop exit: " + detail;
            }
            var iviews = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleIntervalScreenView>();
            if (iviews != null && iviews.Length > 0 && iviews[0] != null && iviews[0].gameObject.activeInHierarchy)
            {
                if (PresenterUtil.InvokeCampusButton(iviews[0].CloseButton, out var idetail))
                    return "shop exit (interval): " + idetail;
            }
            var cviews = UnityEngine.Object.FindObjectsOfType<ScheduleCustomizeScreenView>();
            if (cviews != null && cviews.Length > 0 && cviews[0] != null && cviews[0].gameObject.activeInHierarchy)
            {
                if (cviews[0].GoNextButton != null && PresenterUtil.InvokeCampusButton(cviews[0].GoNextButton, out var cdetail))
                    return "customize exit: " + cdetail;
            }
            string[] candidates = { "GoNextButton", "EndButton", "CloseButton", "BackButton", "FinishButton" };
            foreach (var name in candidates)
            {
                var go = GameActions.FindTarget(name);
                if (go != null) return "shop exit: " + GameActions.InvokeButtonCallback(name).message;
            }
            return "no shop exit button found";
        }

        internal static string ProduceOutingChoose(string businessTypeStr, int index1)
        {
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<ScheduleBusinessScreenPresenter>();
                if (ps == null || ps.Length == 0) return "no produce outing screen";
                var p = ps[0];

                ProduceStepBusinessType chosen = ProduceStepBusinessType.Unknown;
                if (!string.IsNullOrWhiteSpace(businessTypeStr)
                    && Enum.TryParse(businessTypeStr, true, out ProduceStepBusinessType parsed))
                {
                    chosen = parsed;
                }
                else
                {
                    var all = Campus.Common.User.UserDataManager.UserProduceProgressBusinessList?.GetAll();
                    if (all != null)
                    {
                        int cur = 0;
                        foreach (var b in all)
                        {
                            if (b == null) continue;
                            cur++;
                            if (cur == Math.Max(1, index1))
                            {
                                chosen = b.BusinessType;
                                break;
                            }
                        }
                    }
                }

                if (chosen == ProduceStepBusinessType.Unknown) return "could not resolve outing businessType";
                p.GoBusinessAsync(chosen, PresenterUtil.GetCt(p));
                return $"outing {chosen} requested";
            }
            catch (Exception e) { return "produce_outing_choose failed: " + e.Message; }
        }

        private static string FinishCustomize(ScheduleCustomizeScreenView view)
        {
            if (CustomizeButtonReady(view.GoNextButton) && PresenterUtil.InvokeCampusButton(view.GoNextButton, out var next))
                return "customize go_next clicked: " + next;
            return "customize blocked: exit button not ready";
        }

        private static string FinishCustomizeOverlay(Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayView view)
        {
            if (CustomizeButtonReady(view.EndButton) && PresenterUtil.InvokeCampusButton(view.EndButton, out var end))
                return "customize go_next clicked (overlay): " + end;
            if (CustomizeButtonReady(view.CancelButton) && PresenterUtil.InvokeCampusButton(view.CancelButton, out var cancel))
                return "customize go_next clicked (overlay): " + cancel;
            return "customize blocked: overlay exit button not ready";
        }

        private static string ProduceCustomizeOverlayChoose(
            Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayPresenter ov,
            int customizeIndex0, string phase, int cardNumber, int remaining, int cardCount, int targetCardNumber)
        {
            var ovModel = ov._model;
            var ovView = PresenterUtil.Member(ov, "_view") as Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayView;
            if (ovModel == null || ovView == null) return "customize blocked: overlay view unavailable";

            string actualPhase = OverlayCustomizePhase(ov, ovModel, ovView);
            if (actualPhase == "transition") return "customize transitioning";

            bool legacyOverlayPhase = string.Equals(phase, "overlay", StringComparison.Ordinal);
            if (!legacyOverlayPhase && phase != actualPhase)
                return "customize blocked: selection changed";

            int actualRemaining = ovModel._remainCustomizeCardCount?.Value ?? ovModel.RemainCustomizeCardCount?.Value ?? -1;
            var selCard = ovModel._selectedCard?.Value ?? ovModel.SelectedCard?.Value;
            int actualCardNumber = selCard?.Number ?? 0;
            int actualCardCount = selCard?.CurrentCustomizeCount ?? 0;
            if (remaining >= 0 && remaining != actualRemaining)
                return "customize blocked: selection changed";
            if ((!legacyOverlayPhase || cardNumber > 0) && cardNumber != actualCardNumber)
                return "customize blocked: selection changed";
            if (cardCount >= 0 && cardCount != actualCardCount)
                return "customize blocked: selection changed";

            if (actualPhase == "select_card")
            {
                var grid = ov._cardList;
                if (!CustomizeGridReady(grid)) return "customize blocked: card list not ready";
                if (customizeIndex0 < 0)
                    return FinishCustomizeOverlay(ovView);
                var choice = ResolveCustomizeCard(grid, actualCardNumber, actualRemaining, targetCardNumber,
                    out var index, out _, out _, out var targetError);
                if (choice == null)
                    return !string.IsNullOrEmpty(targetError) ? targetError : "customize blocked: no eligible card";
                int number = choice.Card.Number;
                if (number == actualCardNumber)
                {
                    if (CustomizeButtonReady(ovView.SelectCardButton)
                        && PresenterUtil.InvokeCampusButton(ovView.SelectCardButton, out var proceed))
                        return $"customize proceed clicked (overlay, card={number}): {proceed}";
                    return "customize blocked: proceed button not ready";
                }
                var cell = PresenterUtil.BoundCell(grid, choice);
                if (cell == null)
                {
                    grid.MoveScrollByHeadIndex(index);
                    return $"customize scrolling (overlay, index={index}, card={number})";
                }
                if (PresenterUtil.InvokeCampusButton(cell.View?.Button, out var detail))
                    return $"customize card selected (overlay, index={index}, card={number}): {detail}";
                return "customize blocked: card button unavailable: " + detail;
            }

            if (actualPhase != "select_option" || selCard == null || selCard.UserCard == null)
                return "customize blocked: recipe not ready";
            var ovOpts = CollectCustomizeOptionViews(ovView._customizeInfoButtons);
            int? ovAvailablePP = null;
            try { ovAvailablePP = ovModel.GetUserProducePoint(); } catch { }
            int selected = FindCustomizeOption(ovOpts, customizeIndex0, selCard.UserCard, ovAvailablePP, ovModel,
                out _, out _, out _);
            if (customizeIndex0 < 0)
            {
                if (CustomizeButtonReady(ovView.BackButton)
                    && PresenterUtil.InvokeCampusButton(ovView.BackButton, out var back))
                    return $"customize back clicked (overlay, card={actualCardNumber}): {back}";
                return "customize blocked: back button not ready";
            }
            if (selected < 0 || !selCard.UserCard.CanCustomize() || (actualRemaining == 0 && !selCard.Customizing))
                return "customize blocked: no selectable recipe";
            var option = ovOpts[selected];
            string curCustomizeId = (ovModel._selectedCustomize?.Value ?? ovModel.SelectedCustomize?.Value)?.Id ?? "";
            if (string.Equals(curCustomizeId, option.Customize.Id, StringComparison.Ordinal))
            {
                if (CustomizeButtonReady(ovView.ExecuteCustomizeButton)
                    && PresenterUtil.InvokeCampusButton(ovView.ExecuteCustomizeButton, out var execute))
                    return $"customize execute clicked (overlay, card={actualCardNumber}, idx={selected}): {execute}";
                return "customize blocked: execute button not ready";
            }
            if (PresenterUtil.InvokeCampusButton(option.Button, out var select))
                return $"customize option selected (overlay, card={actualCardNumber}, idx={selected}): {select}";
            return "customize blocked: recipe button unavailable: " + select;
        }

        internal static string ProduceCustomizeChoose(int customizeIndex0, string phase, int cardNumber, int remaining, int cardCount, int targetCardNumber = 0)
        {
            try
            {
                if (GameReaders.DetectLoading()) return "BUSY_LOADING";

                if (!CustomizeForeground(out var ov)) return "customize blocked: another layer owns input";
                if (ov != null)
                    return ProduceCustomizeOverlayChoose(ov, customizeIndex0, phase, cardNumber, remaining, cardCount, targetCardNumber);
                if (phase == "overlay") return "customize blocked: overlay changed";

                ScheduleCustomizeScreenPresenter p = null;
                var ps = UnityEngine.Object.FindObjectsOfType<ScheduleCustomizeScreenPresenter>();
                if (ps != null)
                {
                    foreach (var cand in ps)
                    {
                        if (cand != null && cand.gameObject != null && cand.gameObject.activeInHierarchy) { p = cand; break; }
                    }
                }
                ScheduleCustomizeScreenView view = null;
                var vs = UnityEngine.Object.FindObjectsOfType<ScheduleCustomizeScreenView>();
                if (vs != null)
                {
                    foreach (var cand in vs)
                    {
                        if (cand != null && cand.gameObject != null && cand.gameObject.activeInHierarchy) { view = cand; break; }
                    }
                }
                if (p == null || view == null) return "no customize screen active";
                if (!IsCanvasChainReady(view._contentRootCanvasGroup != null ? view._contentRootCanvasGroup.transform : view.transform))
                    return "customize transitioning";

                if (UpgradePending()) return "customize blocked: pending card upgrade";
                var model = p._model;
                var card = model?.SelectCard;
                if (model == null || phase != CustomizePhase(view) || remaining < 0 || remaining != model.RemainingCustomizeCount
                    || cardNumber != (card?.Number ?? 0) || cardCount != (card?.GetCurrentCustomizeCount() ?? 0))
                    return "customize blocked: selection changed";

                if (phase == "select_card")
                {
                    var grid = p._cardList;
                    if (!CustomizeGridReady(grid)) return "customize blocked: card list not ready";
                    if (customizeIndex0 < 0)
                    {
                        ResolveCustomizeCard(grid, cardNumber, remaining, 0, out _, out int affordable, out _, out _);
                        return affordable == 0 ? FinishCustomize(view) : "customize blocked: eligible card remains";
                    }
                    var choice = ResolveCustomizeCard(grid, cardNumber, remaining, targetCardNumber,
                        out var index, out _, out _, out var targetError);
                    if (choice == null)
                        return !string.IsNullOrEmpty(targetError) ? targetError : "customize blocked: no eligible card";
                    int number = choice.Card.Number;
                    if (number == cardNumber)
                    {
                        if (CustomizeButtonReady(view.CustomizeButton) && PresenterUtil.InvokeCampusButton(view.CustomizeButton, out var proceed))
                            return $"customize proceed clicked (card={number}): {proceed}";
                        return "customize blocked: proceed button not ready";
                    }
                    var cell = PresenterUtil.BoundCell(grid, choice);
                    if (cell == null)
                    {
                        grid.MoveScrollByHeadIndex(index);
                        return $"customize scrolling (index={index}, card={number})";
                    }
                    // SelectCell only updates the grid highlight. Click the bound
                    // row to run ScheduleCustomizeScreenPresenter's selection.
                    if (PresenterUtil.InvokeCampusButton(cell.View?.Button, out var detail))
                        return $"customize card selected (index={index}, card={number}): {detail}";
                    return "customize blocked: card button unavailable: " + detail;
                }

                if (phase != "select_option" || card == null)
                    return "customize blocked: recipe not ready";
                var opts = CollectCustomizeOptionViews(view.CustomizeInfoButtonViews);
                int? availablePP = null;
                try
                {
                    var prog = Campus.Common.User.UserDataManager.UserProduceProgress;
                    if (prog != null) availablePP = prog.ProducePoint;
                }
                catch { }
                int selected = FindCustomizeOption(opts, customizeIndex0, card, availablePP, null,
                    out _, out bool exhausted, out _);
                if (customizeIndex0 < 0)
                {
                    if (selected >= 0 || (card.CanCustomize() && !exhausted))
                        return "customize blocked: recipes not settled";
                    if (CustomizeButtonReady(view.BackButton))
                    {
                        if (PresenterUtil.InvokeCampusButton(view.BackButton, out var back))
                            return $"customize back clicked (card={cardNumber}): {back}";
                    }
                    else if (remaining == 0) return FinishCustomize(view);
                    return "customize blocked: back button not ready";
                }
                if (selected < 0 || !card.CanCustomize() || (remaining == 0 && !card.Customizing))
                    return "customize blocked: no selectable recipe";
                var option = opts[selected];
                if (model.SelectCustomizeIndex == selected && model.CurrentCustomizeId == option.Customize.Id)
                {
                    if (CustomizeButtonReady(view.ExecuteButton) && PresenterUtil.InvokeCampusButton(view.ExecuteButton, out var execute))
                        return $"customize execute clicked (card={cardNumber}, idx={selected}): {execute}";
                    return "customize blocked: execute button not ready";
                }
                if (PresenterUtil.InvokeCampusButton(option.Button, out var select))
                    return $"customize option selected (card={cardNumber}, idx={selected}): {select}";
                return "customize blocked: recipe button unavailable: " + select;
            }
            catch (Exception e) { return "produce_customize_choose failed: " + e.Message; }
        }

        private static bool TryConfirmPresentSkipSheet(out string detail)
        {
            detail = "";
            try
            {
                var skipSheets = UnityEngine.Object.FindObjectsOfType<ProducePresentSkipConfirmSheetPresenter>();
                if (skipSheets != null)
                {
                    foreach (var s in skipSheets)
                    {
                        if (s == null || s.gameObject == null || !s.gameObject.activeInHierarchy) continue;
                        bool closing = false;
                        try { closing = s.IsClosing; } catch { }
                        if (closing) continue;
                        if (PresenterUtil.ClickSheetExecute(s, out detail))
                            return true;
                    }
                }
            }
            catch { }
            try
            {
                var layers = UnityEngine.Object.FindObjectsOfType<Campus.Common.ScreenLayerPresenterBase>();
                if (layers != null)
                {
                    foreach (var s in layers)
                    {
                        if (s == null || s.gameObject == null || !s.gameObject.activeInHierarchy) continue;
                        bool closing = false;
                        try { closing = s.IsClosing; } catch { }
                        if (closing) continue;
                        string tn = PresenterUtil.GetIl2CppTypeName(s);
                        if (tn.IndexOf("ProducePresentSkipConfirm", StringComparison.OrdinalIgnoreCase) >= 0
                            && PresenterUtil.ClickSheetExecute(s, out detail))
                            return true;
                    }
                }
            }
            catch { }
            return false;
        }

        private static ProduceDrinkMaxSheetModel GetDrinkMaxSheetModel(ProduceDrinkMaxSheetPresenter sheet)
        {
            if (sheet == null) return null;
            ProduceDrinkMaxSheetModel sheetModel = null;
            try { sheetModel = sheet.Model ?? sheet._model; } catch { }
            if (sheetModel == null)
            {
                try { sheetModel = PresenterUtil.ReadModel<ProduceDrinkMaxSheetModel>(sheet); } catch { }
            }
            return sheetModel;
        }

        private static int ResolveDrinkLimitCount(ProduceDrinkMaxSheetModel sheetModel)
        {
            int drinkLimitCount = 0;
            try { if (sheetModel != null && sheetModel.DrinkLimitCount > 0) drinkLimitCount = sheetModel.DrinkLimitCount; } catch { }
            if (drinkLimitCount <= 0)
            {
                try
                {
                    var p = Campus.Common.User.UserDataManager.UserProduceProgress;
                    if (p != null && p.ProduceDrinkPossessLimit > 0) drinkLimitCount = p.ProduceDrinkPossessLimit;
                }
                catch { }
            }
            return drinkLimitCount > 0 ? drinkLimitCount : 3;
        }

        private static ProduceDrinkMaxSheetPresenter FindActiveDrinkMaxSheet()
        {
            try
            {
                var sheets = UnityEngine.Object.FindObjectsOfType<ProduceDrinkMaxSheetPresenter>();
                if (sheets == null) return null;
                foreach (var s in sheets)
                {
                    if (s == null || s.gameObject == null || !s.gameObject.activeInHierarchy) continue;
                    bool closing = false;
                    try { closing = s.IsClosing; } catch { }
                    if (closing) continue;
                    return s;
                }
            }
            catch { }
            return null;
        }

        private static void AddUniqueDrinkMaxModel(
            List<DrinkMaxDrinkMixCellItemModel> dst,
            HashSet<string> seen,
            DrinkMaxDrinkMixCellItemModel dm)
        {
            if (dm == null) return;
            bool isGet = false;
            int idx = -1;
            try { isGet = dm.IsGetDrink; } catch { }
            try { idx = dm.DrinkIndex; } catch { }
            string key = (isGet ? "1:" : "0:") + idx;
            if (seen.Add(key)) dst.Add(dm);
        }

        private static List<DrinkMaxDrinkMixCellItemModel> CollectDrinkMaxModels(ProduceDrinkMaxSheetPresenter sheet)
        {
            var models = new List<DrinkMaxDrinkMixCellItemModel>();
            if (sheet == null) return models;
            var list = sheet._list;
            if (list == null) return models;
            var seen = new HashSet<string>();

            try
            {
                var rawItems = PresenterUtil.Member(list, "ItemModels") ?? PresenterUtil.Member(list, "_itemModels");
                if (rawItems != null)
                {
                    if (rawItems is Il2CppSystem.Collections.Generic.List<Campus.Common.IMixListItemModel> typedList)
                    {
                        int n = typedList.Count;
                        for (int i = 0; i < n && i < 64; i++)
                        {
                            try
                            {
                                var item = typedList[i];
                                if (item == null) continue;
                                var dm = item.TryCast<DrinkMaxDrinkMixCellItemModel>();
                                if (dm != null) AddUniqueDrinkMaxModel(models, seen, dm);
                            }
                            catch { }
                        }
                    }
                    else
                    {
                        var rawList = ReadInteropList<Campus.Common.IMixListItemModel>(rawItems, 64);
                        foreach (var item in rawList)
                        {
                            if (item == null) continue;
                            try
                            {
                                var dm = item.TryCast<DrinkMaxDrinkMixCellItemModel>();
                                if (dm != null) AddUniqueDrinkMaxModel(models, seen, dm);
                            }
                            catch { }
                        }
                    }
                }
            }
            catch { }

            bool fromFallback = false;
            if (models.Count == 0)
            {
                fromFallback = true;
                try
                {
                    var cells = list.GetComponentsInChildren<ProduceDrinkMaxListCellPresenter>();
                    if (cells != null)
                    {
                        foreach (var cell in cells)
                        {
                            if (cell == null) continue;
                            DrinkMaxDrinkMixCellItemModel dm = null;
                            try
                            {
                                var im = cell.GetItemModel();
                                if (im != null) dm = im.TryCast<DrinkMaxDrinkMixCellItemModel>();
                            }
                            catch { }
                            if (dm == null)
                            {
                                try
                                {
                                    var rm = PresenterUtil.ReadModel(cell);
                                    if (rm is Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase il2)
                                        dm = il2.TryCast<DrinkMaxDrinkMixCellItemModel>();
                                    if (dm == null && rm != null)
                                    {
                                        var inner = PresenterUtil.Member(rm, "ItemModel") ?? PresenterUtil.Member(rm, "Model");
                                        if (inner is Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase il2Inner)
                                            dm = il2Inner.TryCast<DrinkMaxDrinkMixCellItemModel>();
                                    }
                                }
                                catch { }
                            }
                            if (dm != null) AddUniqueDrinkMaxModel(models, seen, dm);
                        }
                    }
                }
                catch { }
            }

            if (models.Count == 0)
            {
                fromFallback = true;
                try
                {
                    var viewCells = list.GetComponentsInChildren<DrinkMaxDrinkMixCellView>();
                    if (viewCells != null)
                    {
                        foreach (var vc in viewCells)
                        {
                            if (vc == null) continue;
                            try
                            {
                                var dm = vc.GetItemModel();
                                if (dm != null) AddUniqueDrinkMaxModel(models, seen, dm);
                            }
                            catch { }
                        }
                    }
                }
                catch { }
            }

            if (fromFallback && models.Count > 1)
            {
                models.Sort((a, b) =>
                {
                    bool aGet = false, bGet = false;
                    int aIdx = 0, bIdx = 0;
                    try { aGet = a.IsGetDrink; } catch { }
                    try { bGet = b.IsGetDrink; } catch { }
                    int c = (aGet ? 0 : 1).CompareTo(bGet ? 0 : 1);
                    if (c != 0) return c;
                    try { aIdx = a.DrinkIndex; } catch { }
                    try { bIdx = b.DrinkIndex; } catch { }
                    return aIdx.CompareTo(bIdx);
                });
            }

            return models;
        }

        internal static object ReadProduceDrinkMax()
        {
            var items = new List<object>();
            try
            {
                var sheet = FindActiveDrinkMaxSheet();
                if (sheet == null)
                {
                    return new
                    {
                        active = false,
                        ready = false,
                        drinkLimitCount = 0,
                        hasCount = 0,
                        addCount = 0,
                        discardCount = 0,
                        selectedCount = 0,
                        selectionMode = "keep",
                        items,
                        error = "no drink max sheet active"
                    };
                }

                var models = CollectDrinkMaxModels(sheet);
                var sheetModel = GetDrinkMaxSheetModel(sheet);
                int drinkLimitCount = ResolveDrinkLimitCount(sheetModel);

                int hasCount = 0;
                int addCount = 0;
                if (sheetModel != null)
                {
                    try
                    {
                        var hl = sheetModel.HasDrinkList;
                        if (hl != null)
                            hasCount = ReadInteropList<Campus.InGame.Drink.IProduceDrinkData>(hl, 32).Count;
                    }
                    catch { }
                    try
                    {
                        var al = sheetModel.AddDrinkList;
                        if (al != null)
                            addCount = ReadInteropList<Campus.InGame.Drink.IProduceDrinkData>(al, 32).Count;
                    }
                    catch { }
                }

                int itemHasCount = 0;
                int itemAddCount = 0;
                int selectedCount = 0;
                var drinkMaster = Campus.Common.Master.MasterManager.ProduceDrinkMaster;

                for (int i = 0; i < models.Count; i++)
                {
                    var m = models[i];
                    bool isGetDrink = false; try { isGetDrink = m.IsGetDrink; } catch { }
                    int drinkIndex = 0; try { drinkIndex = m.DrinkIndex; } catch { }
                    bool isSelected = false; try { isSelected = m.IsSelected; } catch { }
                    bool isNew = false; try { isNew = m.IsNew; } catch { }
                    if (isGetDrink) itemAddCount++; else itemHasCount++;
                    if (isSelected) selectedCount++;

                    string id = "", name = "", rarity = "Unknown", planType = "", description = "";
                    try
                    {
                        var d = m.Drink;
                        if (d != null)
                        {
                            try { id = d.Id ?? ""; } catch { }
                            try { name = d.Name ?? ""; } catch { }
                            try { rarity = d.Rarity.ToString(); } catch { }
                            try { planType = DrinkPlanLabel(d.PlanType); } catch { }
                            try { description = DescribeSegments(d.DescriptionList); } catch { }
                        }
                    }
                    catch { }

                    if (!string.IsNullOrEmpty(id)
                        && (string.IsNullOrEmpty(name) || rarity == "Unknown" || string.IsNullOrEmpty(planType) || string.IsNullOrEmpty(description)))
                    {
                        try
                        {
                            var master = drinkMaster?.FindByKey(id);
                            if (master != null)
                            {
                                if (string.IsNullOrEmpty(name)) name = master.Name ?? "";
                                if (rarity == "Unknown") rarity = master.Rarity.ToString();
                                if (string.IsNullOrEmpty(planType)) planType = DrinkPlanLabel(master.PlanType);
                                if (string.IsNullOrEmpty(description)) description = DescribeSegments(master.DescriptionList);
                            }
                        }
                        catch { }
                    }

                    items.Add(new
                    {
                        slot = i,
                        isGetDrink,
                        drinkIndex,
                        isSelected,
                        isNew,
                        id,
                        name,
                        rarity,
                        planType,
                        description
                    });
                }

                if (hasCount == 0 && itemHasCount > 0) hasCount = itemHasCount;
                if (addCount == 0 && itemAddCount > 0) addCount = itemAddCount;
                int discardCount = Math.Max(0, hasCount + addCount - drinkLimitCount);
                bool ready = PresenterUtil.IsSheetReady(sheet) && IsCanvasChainReady(sheet.transform) && !GameReaders.DetectLoading() && items.Count > 0;

                return new
                {
                    active = true,
                    ready,
                    drinkLimitCount,
                    hasCount,
                    addCount,
                    discardCount,
                    selectedCount,
                    selectionMode = "keep",
                    items,
                    error = ""
                };
            }
            catch (Exception e)
            {
                return new
                {
                    active = false,
                    ready = false,
                    drinkLimitCount = 0,
                    hasCount = 0,
                    addCount = 0,
                    discardCount = 0,
                    selectedCount = 0,
                    selectionMode = "keep",
                    items,
                    error = "produce_drink_max failed: " + e.Message
                };
            }
        }

        private static unsafe bool VerifySelectedDrinkTuples(
            Il2CppSystem.Collections.Generic.List<Il2CppSystem.ValueTuple<bool, int>> list,
            List<(bool isGet, int idx)> expected,
            out string mismatch)
        {
            mismatch = "";
            if (list == null) { mismatch = "selectedList is null"; return false; }
            IntPtr listPtr = Il2CppInterop.Runtime.IL2CPP.Il2CppObjectBaseToPtrNotNull(list);
            IntPtr itemsPtr = *(IntPtr*)((byte*)listPtr + 0x10);
            int size = *(int*)((byte*)listPtr + 0x18);
            if (size != expected.Count)
            {
                mismatch = $"count mismatch: got {size}, expected {expected.Count}";
                return false;
            }
            if (size == 0) return true;
            if (itemsPtr == IntPtr.Zero) { mismatch = "_items is null"; return false; }
            int cap = *(int*)((byte*)itemsPtr + 0x18);
            if (cap < size) { mismatch = $"_items capacity {cap} < size {size}"; return false; }
            for (int k = 0; k < size; k++)
            {
                byte* elem = (byte*)itemsPtr + 0x20 + k * 8;
                bool actualGet = elem[0] != 0;
                int actualIdx = *(int*)(elem + 4);
                if (actualGet != expected[k].isGet || actualIdx != expected[k].idx)
                {
                    mismatch = $"elem[{k}] got ({actualGet},{actualIdx}), expected ({expected[k].isGet},{expected[k].idx})";
                    return false;
                }
            }
            return true;
        }

        internal static string ProduceDrinkMaxDiscard(List<int> discardIndices0, int fallbackDiscardIndex0, List<int> keepIndices0 = null)
        {
            try
            {
                if (TryConfirmPresentSkipSheet(out var skipDetail))
                    return "drink max skip confirm -> confirmed: " + skipDetail;

                var sheet = FindActiveDrinkMaxSheet();
                if (sheet == null) return "no drink max sheet active";
                var list = sheet._list;
                if (list == null) return "drink max sheet has no list";

                var models = CollectDrinkMaxModels(sheet);
                if (models.Count == 0) return "drink max sheet has no drink items";

                var sheetModel = GetDrinkMaxSheetModel(sheet);
                if (sheetModel == null) return "drink max sheet has no model";
                int drinkLimitCount = ResolveDrinkLimitCount(sheetModel);

                // Note: ProduceDrinkMaxSheet asks the player to select the drinks to KEEP ("残す"),
                // NOT the drinks to discard! Callers may pass explicit `keepIndices` OR `indices` to discard
                // (which we invert to the complement set of slots to keep).
                var wantKeepSlots = new HashSet<int>();
                if (keepIndices0 != null && keepIndices0.Count > 0)
                {
                    foreach (var s in keepIndices0)
                    {
                        if (s < 0 || s >= models.Count)
                            return $"drink max keep slot {s} out of range (0..{models.Count - 1})";
                        wantKeepSlots.Add(s);
                    }
                }
                else
                {
                    var discardSlots = new HashSet<int>();
                    if (discardIndices0 != null && discardIndices0.Count > 0)
                    {
                        foreach (var s in discardIndices0) discardSlots.Add(s);
                    }
                    else
                    {
                        discardSlots.Add(fallbackDiscardIndex0);
                    }
                    foreach (var s in discardSlots)
                    {
                        if (s < 0 || s >= models.Count)
                            return $"drink max slot {s} out of range (0..{models.Count - 1})";
                    }
                    for (int i = 0; i < models.Count; i++)
                    {
                        if (!discardSlots.Contains(i)) wantKeepSlots.Add(i);
                    }
                }

                if (models.Count > drinkLimitCount && wantKeepSlots.Count != drinkLimitCount)
                    return $"drink max keep count mismatch: want {wantKeepSlots.Count} kept, expected {drinkLimitCount} (total items: {models.Count})";

                // Update models and SelectedDrinkIndexList directly instead of invoking
                // list.onDrinkClickedCallback (which throws NRE when _list.GetCellFromIndex is null for offscreen items).
                var selectedList = sheetModel.SelectedDrinkIndexList;
                if (selectedList == null)
                {
                    selectedList = new Il2CppSystem.Collections.Generic.List<Il2CppSystem.ValueTuple<bool, int>>();
                    sheetModel.SelectedDrinkIndexList = selectedList;
                }
                else
                {
                    selectedList.Clear();
                }

                // First clear all model selections so Unity's own native _SetEvent_b__3_0(m)
                // transitions each wanted item false->true and inserts the exact native unboxed
                // ValueTuple<bool, int>(m.IsGetDrink, m.DrinkIndex) into SelectedDrinkIndexList
                // without Il2CppInterop generic ValueType marshaling bugs.
                for (int i = 0; i < models.Count; i++)
                {
                    models[i].IsSelected = false;
                }

                var keptSummary = new List<string>();
                var discardedSummary = new List<string>();
                var expectedTuples = new List<(bool isGet, int idx)>();
                for (int i = 0; i < models.Count; i++)
                {
                    var m = models[i];
                    bool keep = wantKeepSlots.Contains(i);
                    string nm = "";
                    string rar = "";
                    try { nm = m.Drink?.Name ?? ""; } catch { }
                    try { rar = m.Drink != null ? m.Drink.Rarity.ToString() : ""; } catch { }
                    if (keep)
                    {
                        bool isGet = m.IsGetDrink;
                        int drinkIdx = m.DrinkIndex;
                        // _SetEvent_b__3_0 mutates SelectedDrinkIndexList before refreshing the cell view
                        // (which may throw NRE for offscreen cells; catch only that post-add UI refresh).
                        try { sheet._SetEvent_b__3_0(m); } catch { }
                        m.IsSelected = true;
                        expectedTuples.Add((isGet, drinkIdx));
                        keptSummary.Add($"{i}:{nm}({rar})");
                    }
                    else
                    {
                        discardedSummary.Add($"{i}:{nm}({rar})");
                    }
                }

                if (!VerifySelectedDrinkTuples(selectedList, expectedTuples, out var mismatch))
                    return "drink max native selection verification failed: " + mismatch;

                try { list.UpdateCells(); } catch { }
                try
                {
                    var viewCells = list.GetComponentsInChildren<DrinkMaxDrinkMixCellView>();
                    if (viewCells != null)
                    {
                        foreach (var vc in viewCells)
                        {
                            if (vc == null) continue;
                            try
                            {
                                var dm = vc.GetItemModel();
                                if (dm != null) vc.SetIsSelected(dm.IsSelected);
                            }
                            catch { }
                        }
                    }
                }
                catch { }

                try { sheet.UpdateDecideButton(); } catch { }

                if (PresenterUtil.ClickSheetExecute(sheet, out var detail))
                    return "drink max discarded [" + string.Join(", ", discardedSummary) + "] kept [" + string.Join(", ", keptSummary) + "] -> confirmed: " + detail;
                return "drink max sheet active but execute button not ready (kept [" + string.Join(", ", keptSummary) + "], discarded [" + string.Join(", ", discardedSummary) + "])";
            }
            catch (Exception e) { return "produce_drink_max_discard failed: " + e.Message; }
        }

        internal static string ProduceAdvance()
        {
            try
            {
                if (TryConfirmPresentSkipSheet(out var skipDetail))
                    return "skip confirm sheet: " + skipDetail;

                var sheets = UnityEngine.Object.FindObjectsOfType<Campus.Common.ScreenLayerPresenterBase>();
                if (sheets != null)
                {
                    foreach (var s in sheets)
                    {
                        if (s == null || s.gameObject == null || !s.gameObject.activeInHierarchy || s.IsClosing) continue;
                        string tn = PresenterUtil.GetIl2CppTypeName(s);
                        if (tn.IndexOf("ProduceDrinkMax", StringComparison.OrdinalIgnoreCase) >= 0)
                            return "DRINK_MAX_SHEET_OPEN";
                        if (tn.IndexOf("SimpleSheet", StringComparison.OrdinalIgnoreCase) >= 0)
                            return "SHEET_OPEN: " + tn;
                    }
                }
                if (GameActions.FindTarget("SimpleSheet(Clone)") != null)
                    return "SHEET_OPEN: SimpleSheet";
                if (GameActions.FindTarget("ProduceDrinkMaxSheet(Clone)") != null)
                    return "DRINK_MAX_SHEET_OPEN";
                if (GameActions.FindTarget("RewardGetView(Clone)") != null
                    && GameActions.FindTarget("ProduceDialogOverlay/FullScreen/OverlayButton") != null)
                    return "acquisition: " + GameActions.InvokeButtonCallback("ProduceDialogOverlay/FullScreen/OverlayButton").message;

                if (GameActions.FindTarget("ProducePresentSkipConfirmSheet") != null)
                    return "skip sheet: " + GameActions.InvokeButtonCallback("SheetRoot/Buttons/ExecuteButton").message;

                var panels = UnityEngine.Object.FindObjectsOfType<ProduceRewardPanelPresenter>();
                if (panels != null && panels.Length > 0)
                {
                    bool waitingOpen = BoolMember(panels[0], "_isWaitingOpen", false);
                    string path = !waitingOpen && GameActions.FindTarget("ProduceDialogOverlay/FullScreen/OverlayButton") != null
                        ? "ProduceDialogOverlay/FullScreen/OverlayButton"
                        : "ScreenCanvas/FullScreen/ScreenTouchButton";
                    if (GameActions.FindTarget(path) != null)
                        return "reward panel: " + GameActions.InvokeButtonCallback(path).message;
                }

                if (GameActions.FindTarget("ProduceCardDifferenceView(Clone)/ScreenButton") != null)
                {
                    if (GameActions.FindTarget("ProduceDialogOverlay/FullScreen/OverlayButton") != null)
                    {
                        var overlayRes = GameActions.InvokeButtonCallback("ProduceDialogOverlay/FullScreen/OverlayButton");
                        if (overlayRes.status == "requested")
                            return "card change: " + overlayRes.message;
                    }
                    return "card change: " + GameActions.InvokeButtonCallback("ProduceCardDifferenceView(Clone)/ScreenButton").message;
                }

                // An outing can still be showing its last line after progress
                // has moved to a support or idol card event. Advance only the
                // completed outing's own timeline, never the queued event.
                var eventPage = GameReaders.TopScreen()?.TryCast<Campus.InGame.Schedule.ScheduleEventScreenPresenter>();
                var eventModel = eventPage?._model;
                var story = eventPage?._advPresenter?.Engine;
                var timeline = story?.Timeline;
                var progress = Campus.Common.User.UserDataManager.UserProduceProgress;
                if (eventModel != null && eventModel.IsEventExecuted && timeline != null
                    && !timeline.IsChoiceLoop && !timeline.IsCompleted && story.UI != null
                    && (story.UI.IsWait || timeline.IsWaiting)
                    && progress != null && progress.IsInProgress
                    && (progress.Status == ProduceProgressStatus.SelectNextStep
                        || (progress.StepType == ProduceStepType.EventActivity && !progress.InProgressStep
                            && (progress.Status == ProduceProgressStatus.AfterStepSupportCardEvent
                                || progress.Status == ProduceProgressStatus.AfterStepIdolCardEvent)))
                    && progress.StepId == eventModel.StepEventDetailId && !string.IsNullOrEmpty(progress.StepId)
                    && Campus.Common.ScreenLayerManager.Instance != null
                    && Campus.Common.ScreenLayerManager.Instance.GetTopLayer() == null
                    && !GameReaders.DetectLoading())
                {
                    if (story.UI.IsWait) story.UI.EndMessageWait();
                    else timeline.EndWait(false);
                    return "ADV: advanced completed event dialogue";
                }

                if (GameActions.FindTarget("VerticalAdvMenu/SkipButton") != null)
                    return "story skip: " + GameActions.InvokeButtonCallback("VerticalAdvMenu/SkipButton").message;

                var engines = UnityEngine.Object.FindObjectsOfType<ADVEngine>();
                int waits = 0;
                if (engines != null)
                {
                    foreach (var engine in engines)
                    {
                        var tl = engine?.Timeline;
                        if (tl == null) continue;
                        bool waiting = false;
                        try { waiting = tl.IsWaiting; } catch { }
                        if (!waiting) continue;
                        tl.EndWait(true);
                        waits++;
                    }
                }
                if (waits > 0) return $"ADV: EndWait x{waits}";

                var presenters = UnityEngine.Object.FindObjectsOfType<Campus.Common.AdvPresenterBase>();
                if (presenters != null)
                {
                    foreach (var p in presenters)
                    {
                        if (p == null) continue;
                        bool playing = false;
                        try { playing = p.IsPlaying; } catch { }
                        if (!playing) continue;
                        p.Skip();
                        return $"adv presenter: Skip ({p.GetType().Name})";
                    }
                }

                string[] touches = { "ScreenButton", "ScreenTouchButton", "UI Layer/Touch Screen", "Touch Screen" };
                foreach (var path in touches)
                {
                    var touch = GameActions.FindTarget(path);
                    if (touch == null || !touch.activeInHierarchy) continue;
                    string leaf = path.Substring(path.LastIndexOf('/') + 1);
                    if (!string.Equals(touch.name, leaf, StringComparison.Ordinal)) continue;
                    var callback = GameActions.InvokeButtonCallback(path);
                    if (callback.status == "blocked") return callback.message;
                    if (callback.status == "unavailable")
                        return "screen click: " + GameActions.ClickByPath(path).message;
                    return "screen: " + callback.message;
                }
                return "nothing to advance";
            }
            catch (Exception e) { return "produce_advance failed: " + e.Message; }
        }

        // ---- Interop helpers ------------------------------------------------

        internal static bool BoolMember(object obj, string name, bool fallback)
        {
            var v = PresenterUtil.Member(obj, name);
            return v is bool b ? b : fallback;
        }

        private static int NullableInt1Based(object value)
        {
            if (value == null) return 0;
            if (value is int d) return d + 1;
            try
            {
                if (PresenterUtil.Member(value, "HasValue") is bool has && has
                    && PresenterUtil.Member(value, "Value") is int v) return v + 1;
            }
            catch { }
            return 0;
        }

        internal static int ArrayLength(object arr)
        {
            if (arr == null) return 0;
            try { if (PresenterUtil.Member(arr, "Length") is int l) return l; } catch { }
            try { if (PresenterUtil.Member(arr, "Count") is int c) return c; } catch { }
            return 0;
        }

        internal static object ListItem(object listLike, int i)
        {
            if (listLike == null) return null;
            try
            {
                var p = listLike.GetType().GetProperty("Item", new[] { typeof(int) });
                if (p != null) return p.GetValue(listLike, new object[] { i });
            }
            catch { }
            try
            {
                var m = listLike.GetType().GetMethod("get_Item", new[] { typeof(int) });
                if (m != null) return m.Invoke(listLike, new object[] { i });
            }
            catch { }
            return null;
        }

        internal static List<T> ReadInteropList<T>(object listLike, int max) where T : class
        {
            var result = new List<T>();
            if (listLike == null) return result;
            Il2CppSystem.Collections.Generic.IReadOnlyList<T> typed = null;
            if (listLike is Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase il2)
            {
                try { typed = il2.TryCast<Il2CppSystem.Collections.Generic.IReadOnlyList<T>>(); } catch { }
            }
            for (int i = 0; i < max; i++)
            {
                T item = null;
                if (typed != null)
                {
                    try { item = typed[i]; } catch { break; }
                }
                if (item == null) item = ListItem(listLike, i) as T;
                if (item == null) break;
                result.Add(item);
            }
            return result;
        }

        internal static string DescribeSegments<T>(T segments) where T : class
        {
            if (segments == null) return "";
            try
            {
                var list = new Il2CppSystem.Collections.Generic.List<Campus.Common.Proto.Client.Common.ProduceDescriptionSegment>();
                var items = ReadInteropList<Campus.Common.Proto.Client.Common.ProduceDescriptionSegment>(segments, 48);
                foreach (var seg in items) list.Add(seg);
                if (list.Count == 0) return "";
                var en = list.TryCast<Il2CppSystem.Collections.Generic.IEnumerable<Campus.Common.Proto.Client.Common.ProduceDescriptionSegment>>();
                if (en == null) return "";
                return ExamExtensions.GetDescriptionText(en) ?? "";
            }
            catch { return ""; }
        }

        private static string CampusTextValue(object obj)
        {
            if (obj == null) return "";
            try { if (PresenterUtil.Member(obj, "Text") is string s) return s; } catch { }
            if (obj is TMPro.TMP_Text tmp) return tmp.text ?? "";
            if (obj is Component comp)
            {
                try { var t = comp.GetComponent<TMPro.TMP_Text>(); if (t != null) return t.text ?? ""; } catch { }
            }
            return "";
        }

        private static void CollectTexts(Transform t, Dictionary<string, string> dst, int depth)
        {
            if (t == null || depth > 8) return;
            try { if (!t.gameObject.activeInHierarchy) return; } catch { return; }
            try
            {
                var tmp = t.gameObject.GetComponent<TMPro.TMP_Text>();
                if (tmp != null && !string.IsNullOrEmpty(tmp.text))
                {
                    string key = t.name ?? "?";
                    if (!dst.ContainsKey(key)) dst[key] = tmp.text.Trim();
                }
            }
            catch { }
            int n = 0; try { n = t.childCount; } catch { }
            for (int i = 0; i < n; i++)
            {
                try { CollectTexts(t.GetChild(i), dst, depth + 1); } catch { }
            }
        }

        private static bool IsActiveObj(object obj)
        {
            if (obj == null) return false;
            if (obj is GameObject go) { try { return go.activeInHierarchy; } catch { return false; } }
            if (obj is Component c) { try { return c.gameObject.activeInHierarchy; } catch { return false; } }
            return false;
        }

        private static bool IsButtonEligible(object btnObj)
        {
            if (btnObj == null) return false;
            try
            {
                if (btnObj is Campus.Common.CampusButton cb)
                    return cb.gameObject != null && cb.gameObject.activeInHierarchy
                        && BoolMember(btnObj, "IsValid", true) && !cb.IsDisabled;
                if (btnObj is Component c)
                    return c.gameObject != null && c.gameObject.activeInHierarchy
                        && BoolMember(btnObj, "IsValid", true) && !BoolMember(btnObj, "IsDisabled", false);
            }
            catch { }
            return false;
        }

        private static bool IsButtonReady(object btnObj)
        {
            if (btnObj == null) return false;
            try
            {
                if (btnObj is Campus.Common.CampusButton cb)
                    return cb.gameObject != null && cb.gameObject.activeInHierarchy && !cb.IsDisabled && IsCanvasChainReady(cb.transform);
                if (btnObj is Component c)
                    return c.gameObject != null && c.gameObject.activeInHierarchy && !BoolMember(btnObj, "IsDisabled", false) && IsCanvasChainReady(c.transform);
            }
            catch { }
            return false;
        }

        private static bool IsVisibleCanvasGroup(object obj)
        {
            if (obj is CanvasGroup cg) { try { return cg.alpha > 0.01f && cg.gameObject.activeInHierarchy; } catch { return false; } }
            return IsActiveObj(obj);
        }

        private static Dictionary<string, object> EmptyChoice() => new Dictionary<string, object>
        {
            ["index"] = 0,
            ["id"] = "",
            ["text"] = "",
            ["cost"] = "",
            ["badge"] = "",
            ["stamina"] = 0,
            ["producePoint"] = 0,
            ["staminaCost"] = 0,
            ["producePointCost"] = 0,
            ["staminaRecoverFlat"] = 0,
            ["staminaRecoverPermil"] = 0,
            ["producePointGain"] = 0,
            ["statGain"] = 0,
            ["hasReward"] = false,
            ["produceCardId"] = "",
            ["produceCardUpgradeCount"] = 0,
            ["alwaysSuccessful"] = true,
            ["successProbabilityPermyriad"] = 10000,
            ["description"] = "",
            ["selected"] = false,
            ["disabled"] = false,
            ["valid"] = true,
            ["active"] = true,
            ["ready"] = false
        };

        private static void AccumulateProduceEffects(
            Il2CppSystem.Collections.Generic.List<Campus.Common.Proto.Client.Master.ProduceEffect> fx,
            double weight,
            int currentProducePoint,
            ref int staminaRecoverFlat,
            ref int staminaRecoverPermil,
            ref int producePointCost,
            ref int producePointGain,
            int[] gains,
            ref bool hasReward)
        {
            if (fx == null || weight <= 0.0) return;
            for (int i = 0; i < fx.Count; i++)
            {
                var e = fx[i];
                if (e == null) continue;
                double avg = (e.EffectValueMin + e.EffectValueMax) / 2.0;
                int scaled = (int)Math.Round(avg * weight);
                switch (e.ProduceEffectType)
                {
                    case ProduceEffectType.StaminaRecoverFix:
                    case ProduceEffectType.MaxStaminaAddition:
                        staminaRecoverFlat += scaled;
                        break;
                    case ProduceEffectType.StaminaRecoverMultiple:
                        staminaRecoverPermil += scaled;
                        break;
                    case ProduceEffectType.StaminaReduceFix:
                        staminaRecoverFlat -= scaled;
                        break;
                    case ProduceEffectType.StaminaReduceMultiple:
                        staminaRecoverPermil -= scaled;
                        break;
                    case ProduceEffectType.ProducePointAddition:
                        producePointGain += scaled;
                        break;
                    case ProduceEffectType.ProducePointReduceFix:
                        producePointCost += scaled;
                        break;
                    case ProduceEffectType.ProducePointReduceMultiple:
                        if (currentProducePoint > 0)
                            producePointCost += (int)Math.Round(currentProducePoint * (avg / 1000.0) * weight);
                        break;
                    case ProduceEffectType.VocalAddition: gains[0] += scaled; break;
                    case ProduceEffectType.DanceAddition: gains[1] += scaled; break;
                    case ProduceEffectType.VisualAddition: gains[2] += scaled; break;
                    case ProduceEffectType.VocalDown: gains[0] -= scaled; break;
                    case ProduceEffectType.DanceDown: gains[1] -= scaled; break;
                    case ProduceEffectType.VisualDown: gains[2] -= scaled; break;
                    case ProduceEffectType.VoteCountAddition: gains[3] += scaled; break;
                    case ProduceEffectType.StarAddition: gains[4] += scaled; break;
                    case ProduceEffectType.ProduceReward:
                    case ProduceEffectType.ProduceRewardSet:
                    case ProduceEffectType.ProduceCardUpgrade:
                    case ProduceEffectType.ProduceCardChange:
                    case ProduceEffectType.ProduceCardChangeSelect:
                    case ProduceEffectType.ProduceCardChangeUpgrade:
                    case ProduceEffectType.ProduceCardDelete:
                    case ProduceEffectType.ProduceCardDuplicate:
                    case ProduceEffectType.ProduceCardDuplicateUpgrade:
                    case ProduceEffectType.ProduceCardFreeCustomize:
                        hasReward = true;
                        break;
                }
            }
        }

        private static Dictionary<string, object> MapSuggestion(Campus.Common.Proto.Client.Master.ProduceStepEventSuggestion s)
        {
            var d = EmptyChoice();
            int rawStamina = 0, rawProducePoint = 0;
            int staminaRecoverFlat = 0, staminaRecoverPermil = 0, producePointGain = 0;
            var gains = new int[5];
            bool hasReward = false;
            bool alwaysSuccessful = true;
            int probPermyriad = 10000;
            try { d["id"] = s.Id ?? ""; } catch { }
            try { rawStamina = s.Stamina; } catch { }
            try { rawProducePoint = s.ProducePoint; } catch { }
            try { d["stamina"] = rawStamina; } catch { }
            try { d["producePoint"] = rawProducePoint; } catch { }
            try { d["produceCardId"] = s.ProduceCardId ?? ""; } catch { }
            try { d["produceCardUpgradeCount"] = s.ProduceCardUpgradeCount; } catch { }
            try { alwaysSuccessful = s.AlwaysSuccessful; d["alwaysSuccessful"] = alwaysSuccessful; } catch { }
            try { probPermyriad = s.SuccessProbabilityPermyriad; d["successProbabilityPermyriad"] = probPermyriad; } catch { }
            try { d["description"] = DescribeSegments(s.ProduceDescriptions); } catch { }

            var p = Campus.Common.User.UserDataManager.UserProduceProgress;
            int currentProducePoint = 0;
            ProduceStepType currentStepType = ProduceStepType.Unknown;
            int eventSchoolStaminaPermil = 0;
            int eventActivityProducePointPermil = 0;
            if (p != null)
            {
                try { currentProducePoint = p.ProducePoint; } catch { }
                try { currentStepType = p.StepType; } catch { }
                try { eventSchoolStaminaPermil = p.EventSchoolStaminaPermil; } catch { }
                try { eventActivityProducePointPermil = p.EventActivityProducePointPermil; } catch { }
            }

            int staminaCost = rawStamina;
            int producePointCost = rawProducePoint;
            bool isEventSchool = currentStepType == ProduceStepType.EventSchool
                || currentStepType == ProduceStepType.EventSchoolVocal
                || currentStepType == ProduceStepType.EventSchoolDance
                || currentStepType == ProduceStepType.EventSchoolVisual;
            if (isEventSchool && staminaCost > 0 && eventSchoolStaminaPermil != 0)
                staminaCost = Math.Max(0, (int)Math.Round(staminaCost * (1.0 + eventSchoolStaminaPermil / 1000.0)));
            if (currentStepType == ProduceStepType.EventActivity && producePointCost > 0 && eventActivityProducePointPermil != 0)
                producePointCost = Math.Max(0, (int)Math.Round(producePointCost * (1.0 + eventActivityProducePointPermil / 1000.0)));

            double successWeight = alwaysSuccessful ? 1.0 : Math.Clamp(probPermyriad / 10000.0, 0.0, 1.0);
            double failWeight = alwaysSuccessful ? 0.0 : 1.0 - successWeight;
            try
            {
                AccumulateProduceEffects(s.ProduceEffects, 1.0, currentProducePoint,
                    ref staminaRecoverFlat, ref staminaRecoverPermil, ref producePointCost, ref producePointGain, gains, ref hasReward);
            }
            catch { }
            if (successWeight > 0.0)
            {
                try
                {
                    AccumulateProduceEffects(s.SuccessProduceEffects, successWeight, currentProducePoint,
                        ref staminaRecoverFlat, ref staminaRecoverPermil, ref producePointCost, ref producePointGain, gains, ref hasReward);
                }
                catch { }
            }
            if (failWeight > 0.0)
            {
                try
                {
                    AccumulateProduceEffects(s.FailProduceEffects, failWeight, currentProducePoint,
                        ref staminaRecoverFlat, ref staminaRecoverPermil, ref producePointCost, ref producePointGain, gains, ref hasReward);
                }
                catch { }
            }

            d["staminaCost"] = staminaCost;
            d["staminaRecoverFlat"] = staminaRecoverFlat;
            d["staminaRecoverPermil"] = staminaRecoverPermil;
            d["producePointCost"] = producePointCost;
            d["producePointGain"] = producePointGain;
            d["statGain"] = gains[0] + gains[1] + gains[2];
            d["includesGrowth"] = true;
            d["vocal"] = gains[0];
            d["dance"] = gains[1];
            d["visual"] = gains[2];
            d["voteCountGain"] = gains[3];
            d["starGain"] = gains[4];
            d["hasReward"] = hasReward;
            return d;
        }

        private static object MapEffect(Campus.Common.Proto.Client.Master.ProduceEffect e)
        {
            if (e == null) return null;
            return new
            {
                id = e.Id ?? "",
                type = e.ProduceEffectType.ToString(),
                valueMin = e.EffectValueMin,
                valueMax = e.EffectValueMax,
                resource = e.ProduceResourceType.ToString()
            };
        }
    }
}
