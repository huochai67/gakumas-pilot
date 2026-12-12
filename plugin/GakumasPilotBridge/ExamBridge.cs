using System;
using System.Collections.Generic;
using System.Reflection;
using Campus.Common.Proto.Client.Enums;
using Campus.InGame.Card;
using Campus.InGame.Drink;
using Campus.InGame.Exam;
using Il2CppInterop.Runtime.InteropTypes;
using Il2CppInterop.Runtime.InteropTypes.Arrays;
using UnityEngine;

namespace GakumasPilotBridge
{
    internal static class ExamBridge
    {
        private const int MaxHandViews = 32;

        // ---- Exam turn-ready signature for MainThreadPump push events -------

        internal static bool TryReadTurnReadyEvent(out string signature, out object payload)
        {
            signature = "";
            payload = null;
            try
            {
                var presenters = UnityEngine.Object.FindObjectsOfType<ExamScreenPresenter>();
                if (presenters == null || presenters.Length == 0) return false;
                var p = presenters[0];
                var model = p.Model;
                var seq = p.Sequence;
                var store = p.DataStore;
                if (model == null || store == null) return false;

                bool busy = false;
                try { busy = model.IsBusy; } catch { }
                bool cmdPlaying = false;
                try { cmdPlaying = seq != null && seq.IsCommandPlaying; } catch { }
                bool inProgress = true;
                try { inProgress = seq == null || seq.IsInProgress; } catch { }

                var sel = FindActiveCardSelector();
                bool selectActive = sel != null;

                // Only fire turn-ready when exam is waiting for player input (not animating) OR select modal is up.
                if (!selectActive && (busy || cmdPlaying || !inProgress)) return false;

                var param = store.ExamParameter;
                int turn = param != null ? param.CurrentTurn : 0;
                int playCount = param != null ? param.TurnCardPlayCount : 0;
                int examPlayCount = param != null ? param.ExamCardPlayCount : 0;
                int score = param != null ? param.JudgeParameter : 0;
                int handCount = CountList(store.HandList, 20);
                int drinkCount = param?.DrinkList != null ? CountList(param.DrinkList, 10) : 0;
                bool showEnd = false;
                try { showEnd = model.IsShowTurnEndButton; } catch { }

                signature = $"{turn}:{playCount}:{examPlayCount}:{handCount}:{drinkCount}:{(selectActive ? 1 : 0)}:{(showEnd ? 1 : 0)}:{score}";
                payload = new
                {
                    turn,
                    limitTurn = param != null ? param.LimitTurn : 0,
                    playCount,
                    examPlayCount,
                    handCount,
                    drinkCount,
                    score,
                    selectActive,
                    isShowTurnEndButton = showEnd
                };
                return true;
            }
            catch
            {
                return false;
            }
        }

        // ---- Readers --------------------------------------------------------

        internal static object ReadExamState()
        {
            var hand = new List<Dictionary<string, object>>();
            var deck = new List<Dictionary<string, object>>();
            var grave = new List<Dictionary<string, object>>();
            var lost = new List<Dictionary<string, object>>();
            var hold = new List<Dictionary<string, object>>();
            var drinks = new List<object>();
            var items = new List<object>();
            var supportCards = new List<object>();
            string supportCardSource = "none";
            var turnUsedSupportCardIds = new List<string>();
            var statusEffects = new List<object>();
            var turnTargets = new List<object>();
            var gimmicks = new List<object>();
            var triggeredEnchants = new List<string>();
            var statusValues = new Dictionary<string, object>();

            try
            {
                var presenters = UnityEngine.Object.FindObjectsOfType<ExamScreenPresenter>();
                if (presenters == null || presenters.Length == 0)
                    return new { active = false, selectOverlay = ReadCardSelectorOverlay(), error = "no exam screen active" };

                var p = presenters[0];
                var model = p.Model;
                var store = p.DataStore;
                var seq = p.Sequence;

                bool isBusy = false, isInitialized = false, isShowTurnEndButton = false;
                string statusType = "";
                if (model != null)
                {
                    try { isBusy = model.IsBusy; } catch { }
                    try { isInitialized = model.IsInitialized; } catch { }
                    try { isShowTurnEndButton = model.IsShowTurnEndButton; } catch { }
                    try { statusType = model.StatusType.ToString(); } catch { }
                }

                bool isInProgress = false, isCommandPlaying = false;
                if (seq != null)
                {
                    try { isInProgress = seq.IsInProgress; } catch { }
                    try { isCommandPlaying = seq.IsCommandPlaying; } catch { }
                }

                uint seed = 0, randomState = 0;
                string settingId = "", produceId = "", idolCardId = "", planType = "", stepType = "";
                int currentTurn = 0, limitTurn = 0, remainTurn = 0;
                long score = 0, scoreVocal = 0, scoreDance = 0, scoreVisual = 0, clearBorder = 0, limitBorder = 0;
                int stamina = 0, maxStamina = 0, block = 0, turnCardPlayCount = 0, examCardPlayCount = 0;
                bool isTurnCardPlayEnd = false;
                int playableValueAddCount = 0, fullPowerPoint = 0, fullPowerPointSum = 0, totalConsumeStamina = 0;
                int stanceChangeCount = 0, stanceConcentrationCount = 0, stancePreservationCount = 0, stanceFullPowerCount = 0;
                string stanceType = "";
                int stanceStep = 0;
                int voBonus = 0, daBonus = 0, viBonus = 0;
                int voCfg = 0, daCfg = 0, viCfg = 0;

                if (store != null)
                {
                    var param = store.ExamParameter;
                    if (param != null)
                    {
                        try { seed = (uint)param.Seed; } catch { }
                        try { randomState = (uint)param.RandomState; } catch { }
                        try { settingId = param.SettingId ?? ""; } catch { }
                        try { produceId = param.ProduceId ?? ""; } catch { }
                        try { idolCardId = param.IdolCardId ?? ""; } catch { }
                        if (string.IsNullOrEmpty(produceId) || string.IsNullOrEmpty(idolCardId))
                        {
                            try
                            {
                                var upp = Campus.Common.User.UserDataManager.UserProduceProgress;
                                if (upp != null)
                                {
                                    if (string.IsNullOrEmpty(produceId)) produceId = upp.ProduceId ?? "";
                                    if (string.IsNullOrEmpty(idolCardId)) idolCardId = upp.IdolCardId ?? "";
                                }
                            }
                            catch { }
                        }
                        try { fullPowerPointSum = param.FullPowerPointGetSumCount; } catch { }
                        try { totalConsumeStamina = param.TotalConsumeStamina; } catch { }
                        try { stanceChangeCount = param.StanceChangeCount; } catch { }
                        try { stanceConcentrationCount = param.StanceConcentrationChangeCount; } catch { }
                        try { stancePreservationCount = param.StancePreservationChangeCount; } catch { }
                        try { stanceFullPowerCount = param.StanceFullPowerChangeCount; } catch { }
                        try { planType = param.PlanType.ToString(); } catch { }
                        try { stepType = param.StepType.ToString(); } catch { }
                        try { currentTurn = param.CurrentTurn; } catch { }
                        try { limitTurn = param.LimitTurn; } catch { }
                        try { remainTurn = param.RemainTurn; } catch { }
                        try { score = param.JudgeParameter; } catch { }
                        try { scoreVocal = param.JudgeParameterVocal; } catch { }
                        try { scoreDance = param.JudgeParameterDance; } catch { }
                        try { scoreVisual = param.JudgeParameterVisual; } catch { }
                        try { clearBorder = param.ClearBorder; } catch { }
                        try { limitBorder = param.LimitBorder; } catch { }
                        try { stamina = param.Stamina; } catch { }
                        try { maxStamina = param.MaxStamina; } catch { }
                        try { block = param.Block; } catch { }
                        try { turnCardPlayCount = param.TurnCardPlayCount; } catch { }
                        try { examCardPlayCount = param.ExamCardPlayCount; } catch { }
                        try { isTurnCardPlayEnd = param.IsTurnCardPlayEnd; } catch { }
                        try { voBonus = param.VocalBonusPermil; } catch { }
                        try { daBonus = param.DanceBonusPermil; } catch { }
                        try { viBonus = param.VisualBonusPermil; } catch { }
                        try { voCfg = param.VocalConfigParameter; } catch { }
                        try { daCfg = param.DanceConfigParameter; } catch { }
                        try { viCfg = param.VisualConfigParameter; } catch { }

                        ReadTurnTargets(param, voBonus, daBonus, viBonus, turnTargets);
                        ReadItems(param, items);
                        supportCardSource = ReadSupportCards(param, supportCards, produceId, idolCardId, stepType);
                        FillStringList(param.TurnUseSupportCardIdList, turnUsedSupportCardIds, 32);
                        ReadStatusEffects(param, statusEffects, statusValues,
                            ref playableValueAddCount, ref fullPowerPoint, ref stanceType, ref stanceStep);
                        FillStringList(param.TriggeredEnchantLogList, triggeredEnchants, 200);
                    }

                    ReadGimmicks(store.Gimmick, limitTurn, gimmicks);

                    FillCards(store.HandList, hand, 20);
                    FillCards(store.DeckList, deck, 80);
                    FillCards(store.GraveList, grave, 80);
                    FillCards(store.LostList, lost, 80);
                    FillCards(store.HoldList, hold, 20);
                    FillHandPlayability(hand);
                }

                ReadDrinks(p, drinks);
                var selectOverlay = ReadCardSelectorOverlay();

                return new
                {
                    active = true,
                    isInProgress,
                    isCommandPlaying,
                    isBusy,
                    isInitialized,
                    isShowTurnEndButton,
                    isTurnCardPlayEnd,
                    statusType,
                    seed,
                    randomState,
                    settingId,
                    produceId,
                    idolCardId,
                    planType,
                    stepType,
                    currentTurn,
                    limitTurn,
                    remainTurn,
                    score,
                    scoreVocal,
                    scoreDance,
                    scoreVisual,
                    clearBorder,
                    limitBorder,
                    stamina,
                    maxStamina,
                    block,
                    turnCardPlayCount,
                    examCardPlayCount,
                    playableValueAddCount,
                    fullPowerPoint,
                    fullPowerPointSum,
                    totalConsumeStamina,
                    stanceType,
                    stanceStep,
                    stanceChangeCount,
                    stanceConcentrationCount,
                    stancePreservationCount,
                    stanceFullPowerCount,
                    vocalBonusPermil = voBonus,
                    danceBonusPermil = daBonus,
                    visualBonusPermil = viBonus,
                    vocalConfigParameter = voCfg,
                    danceConfigParameter = daCfg,
                    visualConfigParameter = viCfg,
                    turnTargets,
                    gimmicks,
                    hand,
                    deck,
                    grave,
                    lost,
                    hold,
                    drinks,
                    items,
                    supportCards,
                    supportCardSource,
                    turnUsedSupportCardIds,
                    statusEffects,
                    statusValues,
                    triggeredEnchants,
                    selectOverlay,
                    error = ""
                };
            }
            catch (Exception e)
            {
                object overlayFallback = null;
                try { overlayFallback = ReadCardSelectorOverlay(); } catch { }
                return new { active = false, selectOverlay = overlayFallback, error = "exam_state failed: " + e.Message };
            }
        }

        internal static object ReadExamHand()
        {
            var hand = new List<Dictionary<string, object>>();
            var drinks = new List<object>();
            try
            {
                var presenters = UnityEngine.Object.FindObjectsOfType<ExamScreenPresenter>();
                if (presenters == null || presenters.Length == 0)
                    return new { active = false, hand, drinks, error = "no exam screen active" };
                var p = presenters[0];
                var store = p.DataStore;
                if (store != null) FillCards(store.HandList, hand, 20);
                FillHandPlayability(hand);
                ReadDrinks(p, drinks);
                var param = store?.ExamParameter;
                return new
                {
                    active = true,
                    currentTurn = param != null ? param.CurrentTurn : 0,
                    limitTurn = param != null ? param.LimitTurn : 0,
                    stamina = param != null ? param.Stamina : 0,
                    block = param != null ? param.Block : 0,
                    score = param != null ? param.JudgeParameter : 0,
                    isBusy = p.Model != null && p.Model.IsBusy,
                    isShowTurnEndButton = p.Model != null && p.Model.IsShowTurnEndButton,
                    hand,
                    drinks,
                    selectOverlay = ReadCardSelectorOverlay(),
                    error = ""
                };
            }
            catch (Exception e)
            {
                return new { active = false, hand, drinks, error = "exam_hand failed: " + e.Message };
            }
        }

        internal static object ReadExamForecast()
        {
            var cards = new List<object>();
            try
            {
                var presenters = UnityEngine.Object.FindObjectsOfType<ExamScreenPresenter>();
                if (presenters == null || presenters.Length == 0)
                    return new { active = false, recommendIndex = -1, recommendSource = "none", cards, error = "no exam screen active" };

                var p = presenters[0];
                var store = p.DataStore;
                var hand = new List<Dictionary<string, object>>();
                if (store != null) FillCards(store.HandList, hand, 20);
                FillHandPlayability(hand);

                int best = -1, bestScore = int.MinValue, bestParam = int.MinValue;
                for (int i = 0; i < hand.Count; i++)
                {
                    ExamCardData card = null;
                    try { card = store.HandList[i]; } catch { }
                    bool playable = !(hand[i].TryGetValue("playable", out var pv) && pv is bool pb && !pb);
                    object forecast = null;
                    string ferr = "";
                    try
                    {
                        var aff = card != null ? p.GetCardForecast(card, i) : null;
                        if (aff != null)
                        {
                            int evalScore = aff.EvaluateScore;
                            int paramDelta = aff.Parameter;
                            forecast = new
                            {
                                parameter = paramDelta,
                                stamina = aff.Stamina,
                                block = aff.Block,
                                evaluateScore = evalScore,
                                fullPowerPoint = aff.FullPowerPoint,
                                isTurnEnd = aff.IsTurnEnd
                            };
                            if (playable && (evalScore > bestScore || (evalScore == bestScore && paramDelta > bestParam)))
                            {
                                best = i;
                                bestScore = evalScore;
                                bestParam = paramDelta;
                            }
                        }
                    }
                    catch (Exception fe) { ferr = fe.Message; }
                    cards.Add(new { index = i, card = hand[i], playable, forecast, error = ferr });
                }

                return new
                {
                    active = true,
                    handCount = hand.Count,
                    recommendIndex = best,
                    recommendSource = best >= 0 ? "forecast" : "none",
                    cards,
                    error = ""
                };
            }
            catch (Exception e)
            {
                return new { active = false, recommendIndex = -1, recommendSource = "none", cards, error = "exam_forecast failed: " + e.Message };
            }
        }

        internal static object ReadExamResult()
        {
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<AuditionBattleResultScreenPresenter>();
                if (ps == null || ps.Length == 0)
                    return new { active = false, error = "no audition result screen active" };
                var model = ps[0]._model;
                if (model == null)
                    return new { active = false, error = "no audition result model" };
                return new
                {
                    active = true,
                    isComplete = model.IsComplete,
                    isWin = model.IsWin,
                    score = model.Score,
                    scoreVocal = model.ScoreVocal,
                    scoreDance = model.ScoreDance,
                    scoreVisual = model.ScoreVisual,
                    rankingBorder = model.RankingBorder,
                    error = ""
                };
            }
            catch (Exception e)
            {
                return new { active = false, error = "exam_result failed: " + e.Message };
            }
        }

        // ---- Actions --------------------------------------------------------

        internal static string ExamStart()
        {
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<ExamScreenPresenter>();
                if (ps == null || ps.Length == 0) return "EXAM_NOT_ACTIVE";
                ps[0].OnSkipExamTransition();
                return "exam transition skipped";
            }
            catch (Exception e) { return "exam_start failed: " + e.Message; }
        }

        internal static string ExamPlay(int index)
        {
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<ExamScreenPresenter>();
                if (ps == null || ps.Length == 0) return "EXAM_NOT_ACTIVE";
                var p = ps[0];
                if (p.Model != null && p.Model.IsBusy) return "BUSY: exam is resolving an action";

                var store = p.DataStore;
                int handCount = store != null ? CountList(store.HandList, 20) : 0;
                if (index < 0)
                {
                    // Auto-pick best playable card via native forecast.
                    var hand = new List<Dictionary<string, object>>();
                    if (store != null) FillCards(store.HandList, hand, 20);
                    FillHandPlayability(hand);
                    int best = -1, bestScore = int.MinValue;
                    for (int i = 0; i < hand.Count; i++)
                    {
                        if (hand[i].TryGetValue("playable", out var pv) && pv is bool pb && !pb) continue;
                        try
                        {
                            var aff = p.GetCardForecast(store.HandList[i], i);
                            int sc = aff != null ? aff.EvaluateScore : 0;
                            if (best < 0 || sc > bestScore) { best = i; bestScore = sc; }
                        }
                        catch { if (best < 0) best = i; }
                    }
                    if (best < 0) return "NO_PLAYABLE_CARD";
                    index = best;
                }

                if (handCount > 0 && index >= handCount)
                    return $"bad hand index {index} (hand={handCount})";

                p.UseHandCardAsync(index, PresenterUtil.GetCt(p));
                return $"play requested for hand index {index} (hand={handCount})";
            }
            catch (Exception e) { return "exam_play failed: " + e.Message; }
        }

        internal static string ExamDrink(int index)
        {
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<ExamScreenPresenter>();
                if (ps == null || ps.Length == 0) return "EXAM_NOT_ACTIVE";
                var p = ps[0];
                if (p.Model != null && p.Model.IsBusy) return "BUSY: exam is resolving an action";

                var footer = p._examFooter ?? UnityEngine.Object.FindObjectOfType<ExamFooterPresenter>();
                if (footer == null) return "no ExamFooterPresenter found";
                if (index < 0) return "bad drink index " + index;

                footer.UseDrinkAsync(index, PresenterUtil.GetCt(footer));
                return $"drink requested for slot {index}";
            }
            catch (Exception e) { return "exam_drink failed: " + e.Message; }
        }

        internal static string ExamEndTurn()
        {
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<ExamScreenPresenter>();
                if (ps == null || ps.Length == 0) return "TURN_END_NOT_AVAILABLE: no exam screen";
                var p = ps[0];
                var model = p.Model;
                if (model == null || !model.IsShowTurnEndButton)
                    return "TURN_END_NOT_AVAILABLE: IsShowTurnEndButton=false";

                p.EndTurnRequestAsync(PresenterUtil.GetCt(p));
                return "ended turn via EndTurnRequestAsync";
            }
            catch (Exception e) { return "exam_end_turn failed: " + e.Message; }
        }

        internal static string ExamSelectCards(List<int> indices)
        {
            try
            {
                var sel = FindActiveCardSelector();
                if (sel == null) return "NO_CARD_SELECTOR_ACTIVE";

                var cardList = PresenterUtil.Member(sel, "_cardList");
                var itemList = PresenterUtil.Member(cardList, "ItemModels")
                    ?? PresenterUtil.Member(cardList, "_itemModels")
                    ?? PresenterUtil.Member(cardList, "_items")
                    ?? cardList;

                var activeCells = new List<Campus.InGame.Card.ProduceCardGridListCellPresenter>();
                var allCells = sel.GetComponentsInChildren<Campus.InGame.Card.ProduceCardGridListCellPresenter>();
                if (allCells != null)
                {
                    foreach (var c in allCells)
                    {
                        if (c != null && c.gameObject != null && c.gameObject.activeInHierarchy)
                            activeCells.Add(c);
                    }
                }

                var resolvedTargets = new List<(Campus.InGame.Card.ProduceCardGridListCellPresenter cell, Campus.InGame.Card.ProduceCardGridListItemModel model)>();
                var usedCells = new HashSet<IntPtr>();
                var usedModels = new HashSet<IntPtr>();
                if (indices != null)
                {
                    foreach (var idx in indices)
                    {
                        var targetModel = ProduceBridge.ListItem(itemList, idx);
                        if (targetModel == null)
                            return $"card select failed: target card not resolved (index={idx}, missing in itemList)";

                        string targetGuid = "";
                        string targetId = "";
                        var tc = PresenterUtil.Member(targetModel, "Card");
                        if (tc != null)
                        {
                            targetGuid = (PresenterUtil.Member(tc, "Guid") as string) ?? "";
                            targetId = (PresenterUtil.Member(tc, "Id") as string) ?? "";
                        }

                        Campus.InGame.Card.ProduceCardGridListCellPresenter matchedCell = null;

                        // 1. Match active cell by exact ItemModel pointer or Card Guid
                        IntPtr wantPtr = (targetModel is Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase il2) ? il2.Pointer : IntPtr.Zero;
                        if (wantPtr != IntPtr.Zero && usedModels.Contains(wantPtr))
                            return $"card select failed: duplicate target card (index={idx}, id={targetId}, guid={targetGuid})";
                        foreach (var cell in activeCells)
                        {
                            if (usedCells.Contains(cell.Pointer)) continue;
                            var cm = PresenterUtil.ReadModel(cell);
                            if (cm == null) continue;
                            if (wantPtr != IntPtr.Zero && cm is Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase cil2 && cil2.Pointer == wantPtr)
                            {
                                matchedCell = cell;
                                break;
                            }
                            if (!string.IsNullOrEmpty(targetGuid))
                            {
                                var cc = PresenterUtil.Member(cm, "Card");
                                var cg = cc != null ? (PresenterUtil.Member(cc, "Guid") as string) ?? "" : "";
                                if (string.Equals(cg, targetGuid, StringComparison.Ordinal))
                                {
                                    matchedCell = cell;
                                    break;
                                }
                            }
                        }

                        // 2. Match by Card Id ONLY when Guid is absent
                        if (matchedCell == null && string.IsNullOrEmpty(targetGuid) && !string.IsNullOrEmpty(targetId))
                        {
                            foreach (var cell in activeCells)
                            {
                                if (usedCells.Contains(cell.Pointer)) continue;
                                var cm = PresenterUtil.ReadModel(cell);
                                IntPtr cellModelPtr = (cm is Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase cmIl2) ? cmIl2.Pointer : IntPtr.Zero;
                                if (wantPtr != IntPtr.Zero && cellModelPtr != IntPtr.Zero && cellModelPtr != wantPtr)
                                    continue;
                                var cc = cm != null ? PresenterUtil.Member(cm, "Card") : null;
                                var cid = cc != null ? (PresenterUtil.Member(cc, "Id") as string) ?? "" : "";
                                if (string.Equals(cid, targetId, StringComparison.Ordinal))
                                {
                                    matchedCell = cell;
                                    break;
                                }
                            }
                        }

                        if (matchedCell != null)
                        {
                            var cellModelObj = PresenterUtil.ReadModel(matchedCell);
                            if (cellModelObj is Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase cellMObj)
                            {
                                var cellIm = cellMObj.TryCast<Campus.InGame.Card.ProduceCardGridListItemModel>();
                                if (cellIm != null && cellIm.IsRestrict)
                                    return $"card select failed: target card is restricted (index={idx}, id={targetId}, guid={targetGuid})";
                            }
                            usedCells.Add(matchedCell.Pointer);
                            if (wantPtr != IntPtr.Zero) usedModels.Add(wantPtr);
                            resolvedTargets.Add((matchedCell, null));
                        }
                        else if (targetModel is Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase mObj)
                        {
                            var im = mObj.TryCast<Campus.InGame.Card.ProduceCardGridListItemModel>();
                            if (im == null || usedModels.Contains(im.Pointer))
                                return $"card select failed: target card not resolved (index={idx}, id={targetId}, guid={targetGuid})";
                            if (im.IsRestrict)
                                return $"card select failed: target card is restricted (index={idx}, id={targetId}, guid={targetGuid})";
                            usedModels.Add(im.Pointer);
                            if (wantPtr != IntPtr.Zero) usedModels.Add(wantPtr);
                            resolvedTargets.Add((null, im));
                        }
                        else
                        {
                            return $"card select failed: target card not resolved (index={idx}, id={targetId}, guid={targetGuid})";
                        }
                    }
                }

                int selected = 0;
                foreach (var target in resolvedTargets)
                {
                    if (target.cell != null)
                    {
                        bool alreadySelected = false;
                        try
                        {
                            var cellModel = PresenterUtil.ReadModel(target.cell);
                            if (cellModel is Il2CppInterop.Runtime.InteropTypes.Il2CppObjectBase cmObj)
                            {
                                var cellIm = cmObj.TryCast<Campus.InGame.Card.ProduceCardGridListItemModel>();
                                if (cellIm != null && cellIm.IsSelected)
                                    alreadySelected = true;
                            }
                        }
                        catch { }
                        if (alreadySelected)
                        {
                            selected++;
                            continue;
                        }

                        bool clickedCellBtn = false;
                        try
                        {
                            var cellView = target.cell.GetComponent<Campus.InGame.Card.ProduceCardGridListCellView>()
                                ?? target.cell.GetComponentInChildren<Campus.InGame.Card.ProduceCardGridListCellView>();
                            var cb = cellView?.Button;
                            if (cb != null)
                                clickedCellBtn = PresenterUtil.InvokeCampusButton(cb, out _);
                        }
                        catch { }
                        if (!clickedCellBtn)
                            sel.CardSelect(target.cell);
                        selected++;
                    }
                    else if (target.model != null)
                    {
                        if (target.model.IsRestrict)
                            return $"card select failed: target card is restricted (id={target.model.Card?.Id ?? ""})";
                        if (!target.model.IsSelected)
                        {
                            target.model.IsSelected = true;
                            target.model.SelectOrder = selected + 1;
                        }
                        selected++;
                    }
                }

                try { sel.UpdateButtonState(); } catch { }

                // Confirm selection (prefer the real Overlay ExecuteButton so native guards run)
                if (sel.IsValidCount())
                {
                    try
                    {
                        var ovView = PresenterUtil.Member(sel, "_view");
                        var commonView = PresenterUtil.Member(ovView, "CommonView")
                            ?? PresenterUtil.Member(ovView, "_commonView");
                        var execBtn = PresenterUtil.Member(commonView, "ExecuteButton") as Campus.Common.CampusButton
                            ?? PresenterUtil.Member(commonView, "_executeButton") as Campus.Common.CampusButton
                            ?? PresenterUtil.Member(ovView, "ExecuteButton") as Campus.Common.CampusButton
                            ?? PresenterUtil.Member(ovView, "_executeButton") as Campus.Common.CampusButton;
                        if (execBtn != null && PresenterUtil.InvokeCampusButton(execBtn, out var detail))
                            return $"card select confirmed via button (selected={selected}, cells={activeCells.Count}, {detail})";
                    }
                    catch { }
                    sel.OnClickedExecuteButton();
                    return $"card select confirmed (selected={selected}, cells={activeCells.Count})";
                }
                return $"card select NOT confirmed (selected={selected}, cells={activeCells.Count}, validCount=false)";
            }
            catch (Exception e) { return "exam_select_cards failed: " + e.Message; }
        }

        // ---- Internal Helpers -----------------------------------------------

        private static ProduceCardSelectorOverlayPresenter FindActiveCardSelector()
        {
            var overlays = UnityEngine.Object.FindObjectsOfType<ProduceCardSelectorOverlayPresenter>();
            if (overlays == null) return null;
            foreach (var ov in overlays)
            {
                if (ov == null || ov.gameObject == null || !ov.gameObject.activeInHierarchy) continue;
                try { if (ov.IsClosing) continue; } catch { }
                // Wait until OpenTransitionAsync finishes (alpha>=0.99 & interactable) so WaitSelectAsync is subscribed!
                if (!ProduceBridge.IsCanvasChainReady(ov.transform)) continue;
                try
                {
                    var ovView = PresenterUtil.Member(ov, "_view") as UnityEngine.Component;
                    if (ovView != null && !ProduceBridge.IsCanvasChainReady(ovView.transform)) continue;
                }
                catch { }
                return ov;
            }
            return null;
        }

        private static object ReadCardSelectorOverlay()
        {
            var cards = new List<object>();
            var ov = FindActiveCardSelector();
            if (ov == null) return new { active = false, min = 0, max = 0, description = "", cards };

            int min = 0, max = 0;
            string desc = "";
            try { min = ov._selectCountMin; } catch { }
            try { max = ov._selectCountMax; } catch { }
            try { desc = ov._descriptionText ?? ""; } catch { }

            try
            {
                var cl = PresenterUtil.Member(ov, "_cardList");
                var models = PresenterUtil.Member(cl, "ItemModels") ?? PresenterUtil.Member(cl, "_itemModels")
                    ?? PresenterUtil.Member(cl, "_items") ?? cl;
                int n = ProduceBridge.ArrayLength(models);
                for (int i = 0; i < n && i < 40; i++)
                {
                    var m = ProduceBridge.ListItem(models, i);
                    if (m == null) break; // Never shift indices relative to ExamSelectCards.
                    var cardObj = PresenterUtil.Member(m, "Card") ?? PresenterUtil.Member(m, "ExamCardData") ?? m;
                    // Card is exposed as IProduceCardData even for an ExamCardData instance.
                    var ec = cardObj as ExamCardData;
                    if (ec == null && cardObj is Il2CppObjectBase wrapper)
                    {
                        try { ec = wrapper.TryCast<ExamCardData>(); } catch { }
                    }
                    if (ec != null)
                    {
                        cards.Add(MapCard(ec));
                    }
                    else
                    {
                        string id = PresenterUtil.Member(cardObj, "Id") as string ?? "";
                        string name = PresenterUtil.Member(cardObj, "Name") as string ?? "";
                        int up = PresenterUtil.Member(cardObj, "UpgradeCount") is int u ? u : 0;
                        cards.Add(new { id, name, upgradeCount = up });
                    }
                }
            }
            catch { }

            return new { active = true, min, max, description = desc, cards };
        }

        private static Dictionary<string, object> MapCard(ExamCardData c)
        {
            var d = new Dictionary<string, object>
            {
                ["id"] = c.Id ?? "",
                ["guid"] = c.Guid ?? "",
                ["name"] = c.Name ?? "",
                ["rarity"] = c.Rarity.ToString(),
                ["upgradeCount"] = c.UpgradeCount,
                ["baseUpgradeCount"] = c.UpgradeCountRaw,
                ["effectUpgradeLevels"] = SafeTmpUpgradeCount(c),
                ["isMoveEffectUsedInTurn"] = SafeMoveEffectUsed(c),
                ["customizeCount"] = c.CustomizeCount,
                ["evaluation"] = c.Evaluation,
                ["staminaCost"] = c.StaminaCostRaw,
                ["category"] = c.Category.ToString(),
                ["planType"] = c.PlanType.ToString(),
                ["fixedDeckOrder"] = c.FixedDeckOrder,
                ["playable"] = null
            };
            var grows = new List<string>();
            try
            {
                var custList = ReadExamList<IProduceCardGrowEffectData>(c.CustomizeGrowEffectList, 64);
                foreach (var g in custList)
                {
                    if (g == null) continue;
                    string gid = "";
                    try { gid = g.Id ?? ""; } catch { }
                    if (!string.IsNullOrEmpty(gid)) grows.Add(gid);
                }
            }
            catch { }
            d["customizeGrowEffectIds"] = grows;
            var dynGrows = new List<string>();
            var dynGrowObjs = new List<object>();
            int lessonValueAdd = 0;
            int lessonHitAdd = 0;
            int blockValueAdd = 0;
            int costValueAdd = 0;
            int costFullPowerPointAdd = 0;
            try
            {
                object dynSrc = null;
                try { dynSrc = c.GrowEffectExamStartAfterList; } catch { }
                if (dynSrc == null)
                {
                    try { dynSrc = c._growEffectExamStartAfterList; } catch { }
                }
                var dynList = ReadExamList<ProduceCardGrowEffectData>(dynSrc, 64);
                foreach (var g in dynList)
                {
                    if (g == null) continue;
                    string gid = "";
                    ProduceCardGrowEffectType effType = ProduceCardGrowEffectType.Unknown;
                    int val = 0;
                    try { gid = g.Id ?? ""; } catch { }
                    try { effType = g.EffectType; } catch { }
                    try { val = g.Value; } catch { }
                    if (!string.IsNullOrEmpty(gid)) dynGrows.Add(gid);
                    dynGrowObjs.Add(new
                    {
                        id = gid,
                        effectType = effType.ToString(),
                        value = val
                    });
                    switch (effType)
                    {
                        case ProduceCardGrowEffectType.LessonAdd:
                            lessonValueAdd += val;
                            break;
                        case ProduceCardGrowEffectType.LessonReduce:
                            lessonValueAdd -= val;
                            break;
                        case ProduceCardGrowEffectType.LessonCountAdd:
                            lessonHitAdd += val;
                            break;
                        case ProduceCardGrowEffectType.LessonCountReduce:
                            lessonHitAdd -= val;
                            break;
                        case ProduceCardGrowEffectType.BlockAdd:
                            blockValueAdd += val;
                            break;
                        case ProduceCardGrowEffectType.BlockReduce:
                            blockValueAdd -= val;
                            break;
                        case ProduceCardGrowEffectType.CostAdd:
                            costValueAdd += val;
                            break;
                        case ProduceCardGrowEffectType.CostReduce:
                            costValueAdd -= val;
                            break;
                        case ProduceCardGrowEffectType.CostFullPowerPointAdd:
                            costFullPowerPointAdd += val;
                            break;
                        case ProduceCardGrowEffectType.CostFullPowerPointReduce:
                            costFullPowerPointAdd -= val;
                            break;
                    }
                }
            }
            catch { }
            d["dynamicGrowEffectIds"] = dynGrows;
            d["dynamicGrowEffects"] = dynGrowObjs;
            d["lessonValueAdd"] = lessonValueAdd;
            d["lessonHitAdd"] = lessonHitAdd;
            d["blockValueAdd"] = blockValueAdd;
            d["costValueAdd"] = costValueAdd;
            d["costFullPowerPointAdd"] = costFullPowerPointAdd;
            var supUpgrades = new List<string>();
            try
            {
                var sl = c.SupportUpgradeIdList;
                if (sl != null)
                {
                    int n = Math.Min(sl.Count, 32);
                    for (int i = 0; i < n; i++)
                    {
                        var sid = sl[i];
                        if (!string.IsNullOrEmpty(sid)) supUpgrades.Add(sid);
                    }
                }
            }
            catch { }
            d["supportUpgradeIds"] = supUpgrades;
            var progress = ReadGrowthProgress(c);
            if (progress != null) d["growthProgress"] = progress;
            return d;
        }

        private static object ReadGrowthProgress(ExamCardData card)
        {
            // StatusEffectRaw is the master template, not this copy's live counter.
            ProduceCardStatusEffect status;
            string id;
            try
            {
                status = card._statusEffect;
                if (status == null) return null;
                id = status.Id;
                if (string.IsNullOrEmpty(id)) return null;
            }
            catch { return null; }

            int? spendCount = null, phaseCount = null;
            try { spendCount = status.SpendCount; } catch { }
            try
            {
                // The engine subscribes to the trigger's first phase.
                var phases = status.ProduceExamTrigger?.PhaseTypeList;
                if (phases != null) phaseCount = status.GetPhaseCount(phases[0]);
            }
            catch { }
            return new { id, spendCount, phaseCount };
        }

        private static void FillCards(
            Il2CppSystem.Collections.Generic.IReadOnlyList<ExamCardData> src,
            List<Dictionary<string, object>> dst,
            int max)
        {
            if (src == null) return;
            for (int i = 0; i < max; i++)
            {
                ExamCardData c = null;
                try { c = src[i]; } catch { break; }
                if (c == null) break;
                try { dst.Add(MapCard(c)); } catch { }
            }
        }

        private static int CountList<T>(Il2CppSystem.Collections.Generic.IReadOnlyList<T> src, int max) where T : class
        {
            if (src == null) return 0;
            int n = 0;
            for (int i = 0; i < max; i++)
            {
                try { if (src[i] == null) break; n++; } catch { break; }
            }
            return n;
        }

        private static class Il2CppObjectListHelpers<T> where T : class
        {
            internal static readonly Func<Il2CppObjectBase, int, List<T>> TryReadArray = Create(nameof(TryReadIl2CppReferenceArray));
            internal static readonly Func<Il2CppObjectBase, int, List<T>> TryReadNonGenericEnumerable = Create(nameof(TryReadIl2CppNonGenericEnumerable));

            private static Func<Il2CppObjectBase, int, List<T>> Create(string methodName)
            {
                if (!typeof(Il2CppObjectBase).IsAssignableFrom(typeof(T)))
                    return null;
                var m = typeof(ExamBridge).GetMethod(methodName, BindingFlags.NonPublic | BindingFlags.Static);
                if (m == null) return null;
                var gm = m.MakeGenericMethod(typeof(T));
                return (Func<Il2CppObjectBase, int, List<T>>)Delegate.CreateDelegate(
                    typeof(Func<Il2CppObjectBase, int, List<T>>), gm);
            }
        }

        private static List<T> TryReadIl2CppReferenceArray<T>(Il2CppObjectBase il2, int max)
            where T : Il2CppObjectBase
        {
            try
            {
                var arr = il2.TryCast<Il2CppReferenceArray<T>>();
                if (arr != null)
                {
                    int n = Math.Min(arr.Length, max);
                    var dst = new List<T>(n);
                    for (int i = 0; i < n; i++)
                    {
                        var item = arr[i];
                        if (item != null) dst.Add(item);
                    }
                    return dst;
                }
            }
            catch { }

            try
            {
                var sysArr = il2.TryCast<Il2CppSystem.Array>();
                if (sysArr != null)
                {
                    int n = Math.Min(sysArr.Length, max);
                    var dst = new List<T>(n);
                    for (int i = 0; i < n; i++)
                    {
                        var raw = sysArr.GetValue(i);
                        if (raw == null) continue;
                        var item = raw.TryCast<T>();
                        if (item != null) dst.Add(item);
                    }
                    return dst;
                }
            }
            catch { }

            return null;
        }

        private static List<T> TryReadIl2CppNonGenericEnumerable<T>(Il2CppObjectBase il2, int max)
            where T : Il2CppObjectBase
        {
            try
            {
                var enbl = il2.TryCast<Il2CppSystem.Collections.IEnumerable>();
                if (enbl == null) return null;
                var en = enbl.GetEnumerator();
                if (en == null) return null;
                var dst = new List<T>();
                try
                {
                    int guard = 0;
                    while (guard < max && en.MoveNext())
                    {
                        guard++;
                        var raw = en.Current;
                        if (raw == null) continue;
                        var item = raw.TryCast<T>();
                        if (item != null) dst.Add(item);
                    }
                }
                finally
                {
                    try { en.TryCast<Il2CppSystem.IDisposable>()?.Dispose(); } catch { }
                }
                return dst;
            }
            catch
            {
                return null;
            }
        }

        private static List<T> ReadExamList<T>(object src, int max) where T : class
        {
            if (src == null || max <= 0) return new List<T>();

            if (src is Il2CppArrayBase<T> directArr)
            {
                int n = Math.Min(directArr.Length, max);
                var dst = new List<T>(n);
                for (int i = 0; i < n; i++)
                {
                    try
                    {
                        var item = directArr[i];
                        if (item != null) dst.Add(item);
                    }
                    catch { break; }
                }
                return dst;
            }

            if (src is Il2CppObjectBase il2)
            {
                var arrFn = Il2CppObjectListHelpers<T>.TryReadArray;
                if (arrFn != null)
                {
                    var arrRes = arrFn(il2, max);
                    if (arrRes != null) return arrRes;
                }

                try
                {
                    var list = (src as Il2CppSystem.Collections.Generic.List<T>)
                        ?? il2.TryCast<Il2CppSystem.Collections.Generic.List<T>>();
                    if (list != null)
                    {
                        int n = Math.Min(list.Count, max);
                        var dst = new List<T>(n);
                        for (int i = 0; i < n; i++)
                        {
                            try
                            {
                                var item = list[i];
                                if (item != null) dst.Add(item);
                            }
                            catch { break; }
                        }
                        return dst;
                    }
                }
                catch { }

                try
                {
                    var rol = (src as Il2CppSystem.Collections.Generic.IReadOnlyList<T>)
                        ?? il2.TryCast<Il2CppSystem.Collections.Generic.IReadOnlyList<T>>();
                    if (rol != null)
                    {
                        var roc = il2.TryCast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<T>>();
                        if (roc != null)
                        {
                            int count = roc.Count;
                            int n = Math.Min(count, max);
                            var dst = new List<T>(n);
                            bool ok = true;
                            for (int i = 0; i < n; i++)
                            {
                                try
                                {
                                    var item = rol[i];
                                    if (item != null) dst.Add(item);
                                }
                                catch
                                {
                                    ok = false;
                                    break;
                                }
                            }
                            if (ok && (dst.Count > 0 || count == 0)) return dst;
                        }
                    }
                }
                catch { }

                try
                {
                    var enbl = (src as Il2CppSystem.Collections.Generic.IEnumerable<T>)
                        ?? il2.TryCast<Il2CppSystem.Collections.Generic.IEnumerable<T>>();
                    if (enbl != null)
                    {
                        var en = enbl.GetEnumerator();
                        if (en != null)
                        {
                            try
                            {
                                var enBase = en.TryCast<Il2CppSystem.Collections.IEnumerator>();
                                if (enBase != null)
                                {
                                    var dst = new List<T>();
                                    int seen = 0;
                                    while (seen < max && enBase.MoveNext())
                                    {
                                        seen++;
                                        var item = en.Current;
                                        if (item != null) dst.Add(item);
                                    }
                                    if (seen == 0 || dst.Count > 0) return dst;
                                }
                            }
                            finally
                            {
                                try { en.TryCast<Il2CppSystem.IDisposable>()?.Dispose(); } catch { }
                            }
                        }
                    }
                }
                catch { }

                var nonGenFn = Il2CppObjectListHelpers<T>.TryReadNonGenericEnumerable;
                if (nonGenFn != null)
                {
                    var enRes = nonGenFn(il2, max);
                    if (enRes != null) return enRes;
                }
            }

            if (src is IEnumerable<T> managed)
            {
                var dst = new List<T>();
                foreach (var item in managed)
                {
                    if (dst.Count >= max) break;
                    if (item != null) dst.Add(item);
                }
                return dst;
            }

            try
            {
                return ProduceBridge.ReadInteropList<T>(src, max);
            }
            catch
            {
                return new List<T>();
            }
        }

        private static void FillHandPlayability(List<Dictionary<string, object>> hand)
        {
            if (hand == null || hand.Count == 0) return;
            try
            {
                var handViews = UnityEngine.Object.FindObjectsOfType<HandView>();
                if (handViews == null) return;
                foreach (var hv in handViews)
                {
                    if (hv == null || hv.gameObject == null || !hv.gameObject.activeInHierarchy) continue;
                    var src = hv._cardList;
                    if (src == null || src.Count > MaxHandViews || hand.Count > src.Count) continue;

                    bool aligned = true;
                    var views = new List<ExamCardButtonImage>(hand.Count);
                    for (int k = 0; k < src.Count; k++)
                    {
                        var card = src[k];
                        bool bound = card != null && card._hasValidCard && card.gameObject.activeInHierarchy
                            && card.CanvasGroup != null && card.CanvasGroup.alpha >= 0.99f;
                        if (k < hand.Count)
                        {
                            if (!bound) { aligned = false; break; }
                            views.Add(card);
                        }
                        else if (bound) { aligned = false; break; }
                    }
                    if (!aligned) continue;

                    for (int i = 0; i < views.Count; i++)
                    {
                        try
                        {
                            var mask = views[i]?.CardImageButton?.ProduceCardImage?._costDisableMask;
                            if (mask != null && mask.gameObject != null)
                                hand[i]["playable"] = !mask.gameObject.activeSelf;
                        }
                        catch { }
                    }
                    return;
                }
            }
            catch { }
        }

        private static void ReadDrinks(ExamScreenPresenter p, List<object> dst)
        {
            try
            {
                var footer = p._examFooter ?? UnityEngine.Object.FindObjectOfType<ExamFooterPresenter>();
                var list = p.DataStore?.ExamParameter?.DrinkList;
                if (list == null) return;
                for (int i = 0; i < 10; i++)
                {
                    ProduceDrinkData d = null;
                    try { d = list[i]; } catch { break; }
                    if (d == null) break;
                    bool canUse = true;
                    if (footer != null)
                    {
                        try
                        {
                            var idrink = d.TryCast<IProduceDrinkData>();
                            if (idrink != null) canUse = footer.CanUseDrink(idrink);
                        }
                        catch { }
                    }
                    dst.Add(new
                    {
                        index = i,
                        id = d.Id ?? "",
                        name = d.Name ?? "",
                        rarity = d.Rarity.ToString(),
                        canUse
                    });
                }
            }
            catch { }
        }

        private static void ReadTurnTargets(ExamParameterModel param, int vo, int da, int vi, List<object> dst)
        {
            var list = param.TurnTargetStatusParameterTypeList;
            if (list == null) return;
            for (int i = 0; i < 64; i++)
            {
                ProduceParameterType t;
                try { t = list[i]; } catch { break; }
                string name = t == ProduceParameterType.Vocal ? "vocal"
                    : t == ProduceParameterType.Dance ? "dance"
                    : t == ProduceParameterType.Visual ? "visual" : "unknown";
                int permil = name == "vocal" ? vo : name == "dance" ? da : name == "visual" ? vi : 0;
                dst.Add(new { turn = i + 1, type = name, permil });
            }
        }

        private static void ReadGimmicks(ExamGimmickModel gm, int limitTurn, List<object> dst)
        {
            if (gm == null || gm.ScheduleGimmickList == null) return;
            var sched = gm.ScheduleGimmickList;
            int maxTurn = (limitTurn > 0 ? limitTurn : 12) + 8;
            for (int turn = 1; turn <= maxTurn; turn++)
            {
                IProduceExamGimmickEffectGroup grp = null;
                try { if (!sched.TryGetValue(turn, out grp) || grp == null) continue; } catch { continue; }
                dst.Add(new
                {
                    turn,
                    id = grp.Id ?? "",
                    startTurn = grp.StartTurn,
                    remainingTurn = grp.RemainingTurn,
                    isPositive = grp.IsPositive,
                    text = ProduceBridge.DescribeSegments(grp.DescriptionList)
                });
            }
        }

        private static void ReadItems(ExamParameterModel param, List<object> dst)
        {
            object src = null;
            try { src = param.ItemList; } catch { }
            if (src == null)
            {
                try { src = param._ItemList_k__BackingField; } catch { }
            }
            var list = ReadExamList<Campus.InGame.Item.ProduceItemData>(src, 40);
            if (list == null || list.Count == 0) return;
            foreach (var it in list)
            {
                if (it == null) continue;
                var effIds = new List<string>();
                try
                {
                    var el = it.ExamStatusEffectList;
                    for (int k = 0; el != null && k < 20; k++)
                    {
                        try
                        {
                            var se = el[k].Item3;
                            if (se != null && !string.IsNullOrEmpty(se.Id)) effIds.Add(se.Id);
                        }
                        catch { break; }
                    }
                }
                catch { }
                string id = "";
                string name = "";
                int fireCount = 0;
                int fireLimit = 0;
                try { id = it.Id ?? ""; } catch { }
                try { name = it.Name ?? ""; } catch { }
                try { fireCount = it.FireCount; } catch { }
                try { fireLimit = it.FireLimit; } catch { }
                dst.Add(new
                {
                    id,
                    name,
                    fireCount,
                    fireLimit,
                    enchantIds = effIds
                });
            }
        }

        private static int SafeTmpUpgradeCount(ExamCardData c)
        {
            try { return c._tmpUpgradeCount; } catch { return 0; }
        }

        private static bool SafeMoveEffectUsed(ExamCardData c)
        {
            try { return c.IsMoveProduceExamEffectUseInTurn; } catch { return false; }
        }

        private static string ReadSupportCards(ExamParameterModel param, List<object> dst,
            string produceId, string idolCardId, string stepType)
        {
            // Use the declared interface indexer, just like hand and deck. A
            // successful generic collection cast does not guarantee enumeration.
            Il2CppSystem.Collections.Generic.IReadOnlyList<ExamSupportCardData> src = null;
            try { src = param.SupportCardList; } catch { }
            if (src == null)
            {
                try { src = param._SupportCardList_k__BackingField; } catch { }
            }
            if (src != null)
            {
                for (int i = 0; i < 20; i++)
                {
                    ExamSupportCardData sc;
                    try { sc = src[i]; } catch { break; }
                    if (sc == null) break;
                    AppendSupportCard(sc, dst);
                }
                if (dst.Count > 0) return "exam";
                foreach (var sc in ReadExamList<ExamSupportCardData>(src, 20))
                    AppendSupportCard(sc, dst);
                if (dst.Count > 0) return "examList";
            }

            // Only the active produce lineup is relevant. Never use the user's
            // entire support inventory or merge two copies of the same lineup.
            if (string.IsNullOrEmpty(produceId) || string.IsNullOrEmpty(idolCardId)
                || !(stepType.Contains("Lesson") || stepType.Contains("Audition"))) return "none";
            try
            {
                var progress = Campus.Common.User.UserDataManager.UserProduceProgress;
                if (progress == null || progress.ProduceId != produceId || progress.IdolCardId != idolCardId)
                    return "none";
                var all = Campus.Common.User.UserDataManager.UserProduceProgressSupportCardList?.GetAll();
                if (all == null) return "none";
                var slots = new List<Campus.Common.Proto.Client.Transaction.UserProduceProgressSupportCard>();
                foreach (var row in all)
                    if (row != null && !string.IsNullOrEmpty(row.SupportCardId)) slots.Add(row);
                slots.Sort((a, b) => a.Number.CompareTo(b.Number));
                foreach (var row in slots)
                {
                    var master = row.GetSupportCard();
                    dst.Add(new {
                        supportCardId = row.SupportCardId,
                        permil = row.ProduceCardUpgradePermil,
                        cardSearchId = master?.UpgradeProduceCardSearchId,
                        filterParameterType = master?.ProduceCardUpgradeLessonParameterType.ToString()
                    });
                }
                return dst.Count > 0 ? "produceProgress" : "none";
            }
            catch
            {
                dst.Clear();
                return "progressReadFailed";
            }
        }

        private static void AppendSupportCard(ExamSupportCardData sc, List<object> dst)
        {
            if (sc == null) return;
            string id;
            int permil;
            try { id = sc.SupportCardId; } catch { id = null; }
            if (string.IsNullOrEmpty(id))
            {
                try { id = sc._supportCardId; } catch { return; }
                if (string.IsNullOrEmpty(id)) return;
            }
            try { permil = sc.ProduceCardUpgradePermil; }
            catch
            {
                try { permil = sc._produceCardUpgradePermil; } catch { return; }
            }
            string cardSearchId = null, filterParameterType = null;
            try { cardSearchId = sc.CardSearchId; } catch { }
            try { filterParameterType = sc.FilterParameterType.ToString(); } catch { }
            dst.Add(new { supportCardId = id, permil, cardSearchId, filterParameterType });
        }

        private static void ReadStatusEffects(
            ExamParameterModel param,
            List<object> dst,
            Dictionary<string, object> agg,
            ref int playableValueAddCount,
            ref int fullPowerPoint,
            ref string stanceType,
            ref int stanceStep)
        {
            var col = param.StatusEffectCollection;
            if (col == null) return;

            try { agg["lessonBuff"] = col.GetLessonBuff(true); } catch { }
            try { agg["review"] = col.GetReview(true); } catch { }
            try { agg["aggressive"] = col.GetAggressive(true); } catch { }
            try { agg["enthusiastic"] = col.GetEnthusiasticBuff(true); } catch { }
            try { agg["parameterBuffTurn"] = col.GetParameterBuffTurn(true); } catch { }
            try { agg["slumpTurn"] = col.GetSlumpTurn(); } catch { }
            try { agg["uplifting"] = col.GetUplifting(true); } catch { }
            try { agg["antiDebuff"] = col.GetAntiDebuffCount(); } catch { }
            try { agg["staminaConsumptionDownFix"] = col.GetStaminaConsumptionDownFix(true); } catch { }
            try { agg["staminaConsumptionAddTurn"] = col.GetStaminaConsumptionAddTurn(true); } catch { }
            try { agg["blockAddDown"] = col.IsBlockAddDown(true); } catch { }
            try { agg["blockAddDownFix"] = col.GetBlockAddDownFix(true); } catch { }
            try { agg["staminaRecoverAdd"] = col.GetStaminaRecoverAdd(true); } catch { }
            try { agg["lessonParameterMultiple"] = col.GetLessonParameterMultiple(true); } catch { }
            try { agg["lessonBuffMultiple"] = col.GetLessonBuffMultiple(true); } catch { }
            try { playableValueAddCount = col.GetPlayableValueAddCount(); agg["playableValueAddCount"] = playableValueAddCount; } catch { }
            try { fullPowerPoint = col.GetFullPowerPoint(); agg["fullPowerPoint"] = fullPowerPoint; } catch { }
            try
            {
                var st = col.GetIdolStatusType();
                string stStr = st.ToString();
                if (!string.IsNullOrEmpty(stStr) && !string.Equals(stStr, "Unknown", StringComparison.OrdinalIgnoreCase))
                {
                    stanceType = stStr;
                    int step = 1;
                    try { step = Math.Max(1, col.GetIdolStatusStep()); } catch { }
                    stanceStep = step;
                }
            }
            catch { }

            Il2CppSystem.Collections.Generic.List<ExamStatusEffectBase> list = null;
            try { list = col.GetEffectListSafe(); } catch { }
            if (list == null) return;

            for (int i = 0; i < 64; i++)
            {
                ExamStatusEffectBase eff = null;
                try { eff = list[i]; } catch { break; }
                if (eff == null) break;

                string typeName = ""; try { typeName = eff.Type.ToString(); } catch { }
                string name = ""; try { name = eff.Name ?? ""; } catch { }
                int turn = 0; try { turn = eff.Turn; } catch { }
                int iconValue = 0; try { iconValue = eff.IconValue; } catch { }
                bool turnLimited = false; try { turnLimited = eff.IsTurnLimited; } catch { }
                bool isPassingTurnStart = false; try { isPassingTurnStart = eff.IsPassingTurnStart; } catch { }
                string cls = PresenterUtil.GetIl2CppTypeName(eff);

                string originId = "";
                string triggerId = "";
                string statusEnchantId = "";
                bool isCountLimited = false;
                bool isCountInTurnLimited = false;
                int limitCountInTurn = 0;
                int limitCountInTurnRemain = 0;
                bool isEncoreEnchant = false;
                bool fromItem = false;
                int uses = iconValue;
                int value = iconValue;
                string searchId = "";
                int turnCount = 0;
                var effectIds = new List<object>();
                var fromExamEffectIds = new List<string>();
                var initialPhaseCounts = new Dictionary<string, int>();

                try
                {
                    var ipb = eff.TryCast<IntParameterBuffStatusEffect>();
                    if (ipb != null)
                    {
                        try { value = ipb.Value; uses = value; } catch { }
                    }
                }
                catch { }
                try
                {
                    var ad = eff.TryCast<AntiDebuffStatusEffect>();
                    if (ad != null)
                    {
                        try
                        {
                            uses = ad.Count;
                            isCountLimited = ad.IsCountLimited;
                            if (!isCountLimited && uses < 0) uses = 0;
                        }
                        catch { }
                    }
                }
                catch { }
                try
                {
                    var pcb = eff.TryCast<PlayCountBuffStatusEffect>();
                    if (pcb != null)
                    {
                        try
                        {
                            uses = pcb.Count;
                            isCountLimited = pcb.IsCountLimited;
                            if (!isCountLimited && uses < 0) uses = 0;
                        }
                        catch { }
                        try { value = pcb.PlayCount; } catch { }
                        try { searchId = pcb.Search?.Id ?? ""; } catch { }
                    }
                }
                catch { }
                try
                {
                    var scc = eff.TryCast<SearchPlayCardStaminaConsumptionChangeStatusEffect>();
                    if (scc != null)
                    {
                        try
                        {
                            uses = scc.Count;
                            isCountLimited = scc.IsCountLimited;
                            if (!isCountLimited && uses < 0) uses = 0;
                        }
                        catch { }
                        try { searchId = scc.Search?.Id ?? ""; } catch { }
                    }
                }
                catch { }
                try
                {
                    var sbc = eff.TryCast<SearchPlayCardBuffConsumptionChangeStatusEffect>();
                    if (sbc != null)
                    {
                        try
                        {
                            uses = sbc.Count;
                            isCountLimited = sbc.IsCountLimited;
                            if (!isCountLimited && uses < 0) uses = 0;
                        }
                        catch { }
                        try { searchId = sbc.Search?.Id ?? ""; } catch { }
                    }
                }
                catch { }
                try
                {
                    var scl = eff.TryCast<SearchPlayCardLimitStatusEffect>();
                    if (scl != null)
                    {
                        try { searchId = scl.Search?.Id ?? ""; } catch { }
                        if (!isCountLimited && uses < 0) uses = 0;
                    }
                }
                catch { }

                try
                {
                    var te = eff.TryCast<TriggerEffectStatusEffect>();
                    if (te != null)
                    {
                        try { originId = te.StartEnchantOriginId ?? ""; } catch { }
                        try { statusEnchantId = te.StatusEnchantId ?? ""; } catch { }
                        try { triggerId = te.Trigger?.Id ?? ""; } catch { }
                        try { isCountLimited = te.IsCountLimited; } catch { }
                        try { uses = te.Count; } catch { }
                        try { isCountInTurnLimited = te.IsCountInTurnLimited; } catch { }
                        try { limitCountInTurn = te.LimitCountInTurn; } catch { }
                        try { limitCountInTurnRemain = te.LimitCountInTurnRemain; } catch { }
                        try { isEncoreEnchant = te.IsEncoreEnchant; } catch { }
                        try { turnCount = te.TurnCount; } catch { }
                        try { fromItem = te.IsItemDirectEnchant || te.TriggerItem != null; } catch { }
                        try
                        {
                            var pd = te._phaseCountDictionary?.GetDictionary();
                            var ptList = te.Trigger?.PhaseTypeList;
                            if (pd != null && ptList != null)
                            {
                                var ptCol = ptList.Cast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<ProduceExamPhaseType>>();
                                for (int pi = 0; pi < ptCol.Count && pi < 16; pi++)
                                {
                                    var ph = ptList[pi];
                                    if (pd.TryGetValue(ph, out var pcd) && pcd != null)
                                    {
                                        var key = "ProduceExamPhaseType_" + ph.ToString();
                                        initialPhaseCounts[key] = pcd.current;
                                    }
                                }
                            }
                        }
                        catch { }
                        try
                        {
                            var el = te.EffectList;
                            if (el != null)
                            {
                                for (int ei = 0; ei < el.Count && ei < 32; ei++)
                                {
                                    var pe = el[ei];
                                    if (pe != null && !string.IsNullOrEmpty(pe.Id))
                                        effectIds.Add(new { id = pe.Id });
                                }
                            }
                        }
                        catch { }
                        try
                        {
                            var fl = te._fromExamEffectIdList;
                            if (fl != null)
                            {
                                for (int fi = 0; fi < fl.Count && fi < 16; fi++)
                                {
                                    var fid = fl[fi];
                                    if (!string.IsNullOrEmpty(fid)) fromExamEffectIds.Add(fid);
                                }
                            }
                        }
                        catch { }
                    }
                    else
                    {
                        originId = PresenterUtil.Member(eff, "StartEnchantOriginId") as string ?? "";
                    }
                }
                catch { }

                dst.Add(new
                {
                    type = typeName,
                    name,
                    turn,
                    iconValue,
                    value,
                    uses,
                    turnCount,
                    isTurnLimited = turnLimited,
                    isPassingTurnStart,
                    isCountLimited,
                    isCountInTurnLimited,
                    limitCountInTurn,
                    limitCountInTurnRemain,
                    isEncoreEnchant,
                    fromItem,
                    className = cls,
                    originId,
                    triggerId,
                    statusEnchantId,
                    searchId,
                    effects = effectIds,
                    fromExamEffectIds,
                    initialPhaseCounts
                });
            }
        }

        private static void FillStringList(Il2CppSystem.Collections.Generic.IReadOnlyList<string> src, List<string> dst, int max)
        {
            if (src == null) return;
            for (int i = 0; i < max; i++)
            {
                try
                {
                    var s = src[i];
                    if (s == null) break;
                    dst.Add(s);
                }
                catch { break; }
            }
        }
    }
}
