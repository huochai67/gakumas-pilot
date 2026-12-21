using System;
using System.Collections.Generic;
using System.Reflection;
using System.Security.Cryptography;
using System.Text.Json;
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

        private static ExamScreenPresenter FindActiveExam(out ExamDataStore store, out ExamParameterModel param,
            ExamScreenPresenter foreground = null)
        {
            var presenter = foreground ?? UnityEngine.Object.FindObjectOfType<ExamScreenPresenter>();
            store = presenter?.DataStore;
            param = store?.ExamParameter;
            // A forced finish can leave the previous hand visible while NPC scores settle.
            return param?.IsExamForceEnd == true ? null : presenter;
        }

        // ---- Exam turn-ready signature for MainThreadPump push events -------

        internal static bool TryReadTurnReadyEvent(out string signature, out object payload)
        {
            signature = "";
            payload = null;
            try
            {
                var p = FindActiveExam(out var store, out var param);
                if (p == null || store == null) return false;
                var model = p.Model;
                if (model == null) return false;
                var seq = p.Sequence;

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

        // Keep the engine's per-turn values separate from the displayed score.
        // A partially readable opponent list cannot establish a ranking cutoff.
        internal static object ReadNpcScores(Il2CppSystem.Collections.Generic.IReadOnlyList<ExamBattleNpcData> list)
        {
            if (list == null) return null;
            try
            {
                var rows = new object[PvpBridge.Count(list)];
                for (int i = 0; i < rows.Length; i++)
                {
                    var npc = list[i];
                    if (npc == null) return null;
                    var scores = npc.ScoreList;
                    int[] values = null;
                    if (scores != null)
                    {
                        values = new int[scores.Count];
                        for (int j = 0; j < values.Length; j++) values[j] = scores[j];
                    }
                    rows[i] = new { npc.Id, npc.Number, npc.ScoreMin, npc.ScoreMax,
                        npc.CurrentScore, scoreList = values };
                }
                return rows;
            }
            catch (Exception) { return null; }
        }

        internal static object ReadOpponents(ExamParameterModel param, ExamScreenModel model)
        {
            if (param == null) return null;
            try
            {
                var list = param.AuditionNpcDataList;
                if (list == null || PvpBridge.Count(list) == 0) return null;
                return new { param.IsStaticNpcScore, param.NpcScoreMultiplePermil,
                    npcs = ReadNpcScores(list), ranks = TowerBridge.ReadRanks(model?.TowerRankList) };
            }
            catch (Exception) { return null; }
        }

        internal static object ReadExamState(ExamScreenPresenter foreground = null)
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
                var p = FindActiveExam(out var store, out var param, foreground);
                if (p == null)
                    return new { active = false, selectOverlay = ReadCardSelectorOverlay(), error = "no exam screen active" };

                var model = p.Model;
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
                    if (param != null)
                    {
                        try { seed = (uint)param.Seed; } catch { }
                        try { randomState = (uint)param.RandomState; } catch { }
                        try { settingId = param.SettingId ?? ""; } catch { }
                        try { produceId = param.ProduceId ?? ""; } catch { }
                        try { idolCardId = param.IdolCardId ?? ""; } catch { }
                        if (!string.IsNullOrEmpty(model?.TowerId))
                        {
                            produceId = "";
                            idolCardId = model.TowerIdolCardId;
                        }
                        else if (string.IsNullOrEmpty(produceId) || string.IsNullOrEmpty(idolCardId))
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
                    opponents = ReadOpponents(param, model),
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
                var p = FindActiveExam(out var store, out var param);
                if (p == null)
                    return new { active = false, hand, drinks, error = "no exam screen active" };
                if (store != null) FillCards(store.HandList, hand, 20);
                FillHandPlayability(hand);
                ReadDrinks(p, drinks);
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
                var p = FindActiveExam(out var store, out _);
                if (p == null)
                    return new { active = false, recommendIndex = -1, recommendSource = "none", cards, error = "no exam screen active" };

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

        private static object ReadLessonResult()
        {
            // Keep active audition-only. The lesson's actual target value is distinct
            // from the model's parameter growth, bonus rewards and clear/limit borders.
            int? lessonScore = null;
            string lessonMissingReason = null;
            try
            {
                var presenter = UnityEngine.Object.FindObjectOfType<ExamResultScreenPresenter>();
                var model = presenter?._model;
                if (model == null || ProduceBridge.StepKind(model.StepType) != "lesson")
                    lessonMissingReason = "no active lesson result model";
                else
                {
                    var end = Campus.Common.User.UserDataManager.UserProduceProgress?.ExamEndResult;
                    if (end == null || end.StepType != model.StepType)
                        lessonMissingReason = "no matching lesson ExamEndResult";
                    else lessonScore = end.ResultTargetValue;
                }
            }
            catch (Exception e) { lessonMissingReason = "lesson result: " + e.Message; }
            return new
            {
                active = false, error = "no audition result screen active",
                lessonScore, lessonMissingReason,
                lessonScoreSource = lessonScore.HasValue ? "UserProduceProgress.ExamEndResult.ResultTargetValue" : null
            };
        }

        internal static object ReadExamResult()
        {
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<AuditionBattleResultScreenPresenter>();
                if (ps == null || ps.Length == 0)
                    return ReadLessonResult();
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
                var p = FindActiveExam(out _, out _);
                if (p == null) return "EXAM_NOT_ACTIVE";
                p.OnSkipExamTransition();
                return "exam transition skipped";
            }
            catch (Exception e) { return "exam_start failed: " + e.Message; }
        }

        internal static string ExamPlay(int index, ExamScreenPresenter foreground = null)
        {
            try
            {
                var p = FindActiveExam(out var store, out _, foreground);
                if (p == null) return "EXAM_NOT_ACTIVE";
                if (p.Model != null && p.Model.IsBusy) return "BUSY: exam is resolving an action";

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
                var p = FindActiveExam(out _, out _);
                if (p == null) return "EXAM_NOT_ACTIVE";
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
                var p = FindActiveExam(out _, out _);
                if (p == null) return "TURN_END_NOT_AVAILABLE: no exam screen";
                var model = p.Model;
                if (model == null || !model.IsShowTurnEndButton)
                    return "TURN_END_NOT_AVAILABLE: IsShowTurnEndButton=false";

                p.EndTurnRequestAsync(PresenterUtil.GetCt(p));
                return "ended turn via EndTurnRequestAsync";
            }
            catch (Exception e) { return "exam_end_turn failed: " + e.Message; }
        }

        private static bool SelectorConfirmReady(ProduceCardSelectorOverlayPresenter selector)
        {
            var button = selector._view?.CommonView?.ExecuteButton;
            return button != null && button.IsEnabled && !button.IsDisabled
                && selector.IsValidCount() && selector.SelectCount > 0
                && ProduceBridge.IsCanvasChainReady(button.transform)
                && !PresenterUtil.IsBlockedByOverlay(button.transform, out _);
        }

        private static bool Focused(ProduceCardSelectorOverlayPresenter sel, ProduceCardGridListItemModel row) =>
            row.IsFocus || sel._currentShowDescriptionCard?.Pointer == row.Card.Pointer;

        // A card can be focused for inspection without being selected. Bind each
        // input to the exact grid and selection observed on the previous read.
        private static string SelectionGuard(ProduceCardSelectorOverlayPresenter sel)
        {
            var grid = sel._cardList;
            if (grid == null || !grid.IsInitialized || grid._isDoingSetItemModels || grid.ItemModels == null)
                return "";
            var items = grid.ItemModels;
            var rows = new List<object>(items.Count);
            for (int i = 0; i < items.Count; i++)
            {
                var row = items[i];
                var card = row?.Card?.TryCast<ExamCardData>();
                if (card == null || string.IsNullOrEmpty(card.Guid)) return "";
                rows.Add(new { card.Guid, card.Id, card.UpgradeCount, row.IsSelected, focused = Focused(sel, row), row.IsRestrict });
            }
            return Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(new {
                id = sel.GetInstanceID(), sel._selectCountMin, sel._selectCountMax, sel._descriptionText,
                sel.SelectCount, rows
            })));
        }

        internal static string ExamSelectionStep(JsonElement request)
        {
            try
            {
                var sel = FindActiveCardSelector();
                var top = Campus.Common.ScreenLayerManager.Instance?.GetTopLayer();
                var guard = BridgeDispatch.Str(request, "selectionGuard");
                if (sel == null || top == null || top.Pointer != sel.Pointer
                    || BridgeDispatch.Str(request, "expectedLayer") != nameof(ProduceCardSelectorOverlayPresenter)
                    || PresenterUtil.GetIl2CppTypeName(sel) != BridgeDispatch.Str(request, "expectedLayer")
                    || sel.GetInstanceID() != BridgeDispatch.Int(request, "selectorId")
                    || GameReaders.TopScreen()?.TryCast<ExamScreenPresenter>() == null
                    || GameReaders.DetectLoading() || GameReaders.GoNamedActive("ErrorSheet(Clone)"))
                    return "NO_CARD_SELECTOR_ACTIVE";
                if (guard.Length == 0 || guard != SelectionGuard(sel))
                    return "card select NOT confirmed: selection changed";

                var grid = sel._cardList;
                var items = grid.ItemModels;
                var indices = BridgeDispatch.IntList(request, "indices");
                bool confirm = BridgeDispatch.Bool(request, "confirmSelection");
                bool skip = BridgeDispatch.Bool(request, "skipSelection");
                if (skip ? request.TryGetProperty("indices", out _) || !confirm :
                    indices.Count == 0 || request.GetProperty("indices").GetArrayLength() != indices.Count)
                    return "card select failed: invalid indices";
                if (indices.Count < sel._selectCountMin || indices.Count > sel._selectCountMax)
                    return "card select failed: invalid count";
                var targets = new HashSet<int>();
                int next = -1;
                foreach (int i in indices)
                {
                    if ((uint)i >= (uint)items.Count || items[i].IsRestrict || !targets.Add(i))
                        return $"card select failed: invalid row {i}";
                    if (next < 0 && !items[i].IsSelected) next = i;
                }
                int selected = 0;
                for (int i = 0; i < items.Count; i++)
                {
                    if (!items[i].IsSelected) continue;
                    if (!targets.Contains(i)) return "card select NOT confirmed: different card selected";
                    selected++;
                }
                if (selected != sel.SelectCount) return "card select NOT confirmed: count changed";
                if (confirm)
                {
                    if (next >= 0 || selected != indices.Count)
                        return $"card select NOT confirmed: selected={selected}, expected={indices.Count}";
                    var common = sel._view?.CommonView;
                    bool cancel = skip && !sel.IsValidCount();
                    if (cancel && !sel._isCancelable) return "card select NOT confirmed: cannot skip";
                    var button = cancel ? common?.CancelButton : common?.ExecuteButton;
                    if ((!cancel && !sel.IsValidCount()) || button == null || !ProduceBridge.IsCanvasChainReady(button.transform))
                        return "card select NOT confirmed: button not ready";
                    if (!PresenterUtil.InvokeCampusButton(button, out var detail))
                        return "card select NOT confirmed: button unavailable: " + detail;
                    return $"card select confirmed via {(cancel ? "cancel" : "execute")} (selected={selected})";
                }

                if (next < 0 || next != BridgeDispatch.Int(request, "index", -1))
                    return "card select NOT confirmed: target changed";
                var row = items[next];
                var cell = PresenterUtil.BoundCell(grid, row);
                if (cell == null)
                {
                    grid.MoveScrollByHeadIndex(next);
                    return $"card select scrolling: {next}";
                }
                if (cell.GetItemModel()?.Pointer != row.Pointer || row.IsSelected)
                    return "card select NOT confirmed: grid binding changed";
                if (!ProduceBridge.IsCanvasChainReady(cell.View?.Button?.transform))
                    return "card select NOT confirmed: card button not ready";
                if (!PresenterUtil.InvokeCampusButton(cell.View?.Button, out var reason))
                    return "card select NOT confirmed: card button unavailable: " + reason;
                return $"card select staged: row={next}, selected={sel.SelectCount}";
            }
            catch (Exception e) { return "exam_select_cards failed: " + e.Message; }
        }

        internal static string ExamSelectCards(List<int> indices, int selectorId, bool confirmSelection, bool strict = false)
        {
            try
            {
                var sel = FindActiveCardSelector();
                if (sel == null) return "NO_CARD_SELECTOR_ACTIVE";
                if (selectorId != 0)
                {
                    var top = Campus.Common.ScreenLayerManager.Instance?.GetTopLayer();
                    if (top == null || top.Pointer != sel.Pointer || sel.GetInstanceID() != selectorId
                        || GameReaders.DetectLoading() || GameReaders.GoNamedActive("ErrorSheet(Clone)"))
                        return "NO_CARD_SELECTOR_ACTIVE";
                }

                var grid = sel._cardList;
                if (grid == null || !grid.IsInitialized || grid._isDoingSetItemModels)
                    return "card select NOT confirmed: grid not ready";
                var items = grid.ItemModels;
                if (items == null) return "card select NOT confirmed: grid unavailable";

                // Schedule upgrades and changes own a manual effect request.
                // Preview and execute must not run in the same Unity update.
                bool upgrade = selectorId != 0 && sel.TryCast<ProduceUpgradeCardSelectorOverlayPresenter>() != null;
                bool change = !strict && sel.TryCast<ProduceChangeCardSelectorOverlayPresenter>() != null
                    && GameReaders.DetectScreenState() is "ScheduleEvent" or "RemainActivateEffect";
                if (change && selectorId == 0) return "card select NOT confirmed: missing change selector ID";
                bool preview = upgrade || change;
                if (confirmSelection && (!preview || !SelectorConfirmReady(sel) || sel.SelectCount != indices.Count))
                    return "card select NOT confirmed: execute button not ready";

                // Resolve the whole request before tapping. Duplicates in the
                // deck are distinct rows even if ID and upgrade count match.
                var targets = new List<(ProduceCardGridListCellPresenter cell, ProduceCardGridListItemModel row)>(indices.Count);
                foreach (int index in indices)
                {
                    if ((uint)index >= (uint)items.Count)
                        return $"card select failed: missing row {index}";
                    var row = items[index];
                    if (row == null || row.IsRestrict)
                        return $"card select failed: restricted or missing row {index}";
                    foreach (var target in targets)
                        if (target.row.Pointer == row.Pointer)
                            return $"card select failed: duplicate row {index}";
                    if (confirmSelection && !row.IsSelected)
                        return "card select NOT confirmed: selection changed";
                    var cell = row.IsSelected ? null : PresenterUtil.BoundCell(grid, row);
                    targets.Add((cell, row));
                }
                if (confirmSelection)
                {
                    if (!PresenterUtil.InvokeCampusButton(sel._view.CommonView.ExecuteButton, out var detail))
                        return "card select NOT confirmed: execute unavailable: " + detail;
                    return "card select confirmed via preview button: " + detail;
                }

                int position = 0;
                foreach (var (cell, row) in targets)
                {
                    int index = indices[position++];
                    if (row.IsSelected) continue;
                    if (cell != null)
                    {
                        if (cell.GetItemModel()?.Pointer != row.Pointer)
                            return "card select NOT confirmed: grid binding changed";
                        if (!PresenterUtil.InvokeCampusButton(cell.View?.Button, out var detail))
                        {
                            if (strict || preview) return "card select NOT confirmed: card button unavailable: " + detail;
                            sel.CardSelect(cell);
                        }
                    }
                    else if (preview || (selectorId != 0 && GameReaders.DetectScreenState() is "ScheduleShop" or "ScheduleInterval"))
                    {
                        grid.MoveScrollByHeadIndex(index);
                        return $"card select NOT confirmed: scrolling to card {index}";
                    }
                    else
                    {
                        row.IsSelected = true;
                        row.SelectOrder = position;
                    }
                }

                if (preview) return "card select staged: waiting for preview";
                try { sel.UpdateButtonState(); } catch { }
                int selected = sel.SelectCount;
                if (selected != indices.Count || targets.Exists(target => !target.row.IsSelected))
                    return $"card select NOT confirmed: selected={selected}, expected={indices.Count}";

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
                            return $"card select confirmed via button (selected={selected}, {detail})";
                    }
                    catch { }
                    if (strict) return "card select NOT confirmed: execute button unavailable";
                    sel.OnClickedExecuteButton();
                    return $"card select confirmed (selected={selected})";
                }
                return $"card select NOT confirmed (selected={selected}, validCount=false)";
            }
            catch (Exception e) { return "exam_select_cards failed: " + e.Message; }
        }

        // ---- Internal Helpers -----------------------------------------------

        private static ProduceCardSelectorOverlayPresenter FindActiveCardSelector()
        {
            var overlays = UnityEngine.Object.FindObjectsOfType<ProduceCardSelectorOverlayPresenter>();
            if (overlays == null || overlays.Length == 0) return null;
            var top = Campus.Common.ScreenLayerManager.Instance?.GetTopLayer()
                ?.TryCast<ProduceCardSelectorOverlayPresenter>();
            foreach (var ov in overlays)
            {
                if (ov == null || (top != null && top.Pointer != ov.Pointer)
                    || ov.gameObject == null || !ov.gameObject.activeInHierarchy) continue;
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
                var models = ov._cardList?.ItemModels;
                int n = models?.Count ?? 0;
                for (int i = 0; i < n; i++)
                {
                    var row = models[i];
                    var card = row?.Card;
                    if (card == null) break; // Never shift indices relative to ExamSelectCards.
                    var ec = card.TryCast<ExamCardData>();
                    if (ec != null)
                    {
                        var mapped = MapCard(ec);
                        mapped["restricted"] = row.IsRestrict;
                        mapped["selected"] = row.IsSelected;
                        mapped["focused"] = Focused(ov, row);
                        var cell = PresenterUtil.BoundCell(ov._cardList, row);
                        var button = cell?.View?.Button;
                        mapped["bound"] = cell != null;
                        mapped["tapReady"] = button != null && button.IsEnabled && !button.IsDisabled
                            && ProduceBridge.IsCanvasChainReady(button.transform)
                            && !PresenterUtil.IsBlockedByOverlay(button.transform, out _);
                        cards.Add(mapped);
                    }
                    else cards.Add(new
                    {
                        id = card.Id, name = card.Name, upgradeCount = card.UpgradeCount,
                        restricted = row.IsRestrict, selected = row.IsSelected
                    });
                }
            }
            catch { }

            bool upgradeReady = ov.TryCast<ProduceUpgradeCardSelectorOverlayPresenter>() != null
                && SelectorConfirmReady(ov);
            bool changeReady = ov.TryCast<ProduceChangeCardSelectorOverlayPresenter>() != null
                && SelectorConfirmReady(ov);
            if (cards.Count == 0 || cards[0] is not Dictionary<string, object>)
                return new { active = true, selectorId = ov.GetInstanceID(), min, max, description = desc, cards, upgradeReady, changeReady };
            string selectionGuard = cards.Count == ov._cardList?.ItemModels?.Count ? SelectionGuard(ov) : "";
            var common = ov._view?.CommonView;
            var submit = ov.IsValidCount() ? common?.ExecuteButton :
                min == 0 && ov.SelectCount == 0 && ov._isCancelable ? common?.CancelButton : null;
            bool submitReady = submit != null && submit.IsEnabled && !submit.IsDisabled
                && ProduceBridge.IsCanvasChainReady(submit.transform)
                && !PresenterUtil.IsBlockedByOverlay(submit.transform, out _);
            return new { active = true, selectorId = ov.GetInstanceID(), min, max, description = desc, cards,
                upgradeReady, changeReady, selectionGuard, selectedCount = ov.SelectCount, submitReady };
        }

        private static Dictionary<string, object> MapCard(ExamCardData c)
        {
            // ExamCardData.UpgradeCountRaw includes in-exam temporary upgrades (_tmpUpgradeCount)
            // while excluding temporary support-card upgrades (SupportUpgradeIdList).
            // Subtract _tmpUpgradeCount so baseUpgradeCount + effectUpgradeLevels == UpgradeCountRaw
            // without double-counting in-exam temporary upgrades (e.g. 初星ブーストエナジー).
            int rawUpgrade = Math.Max(0, c.UpgradeCountRaw);
            int tmpUpgrade = Math.Clamp(SafeTmpUpgradeCount(c), 0, rawUpgrade);
            int baseUpgrade = rawUpgrade - tmpUpgrade;
            var d = new Dictionary<string, object>
            {
                ["id"] = c.Id ?? "",
                ["guid"] = c.Guid ?? "",
                ["name"] = c.Name ?? "",
                ["rarity"] = c.Rarity.ToString(),
                ["upgradeCount"] = c.UpgradeCount,
                ["baseUpgradeCount"] = baseUpgrade,
                ["effectUpgradeLevels"] = tmpUpgrade,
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
                            var effectId = el[k].Item4?.Id;
                            if (!string.IsNullOrEmpty(effectId)) effIds.Add(effectId);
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
