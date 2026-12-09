using System;
using System.Collections.Generic;
using System.Reflection;
using System.Text;
using Campus.ADV;
using Campus.Common.Proto.Client.Enums;
using Campus.InGame;
using Campus.InGame.Produce;
using UnityEngine;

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

        internal static object ReadProduceState()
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
                        produceCardRemainSelectRerollCount = 0,
                        produceCardRemainExcludeCount = 0,
                        currentOptions,
                        selectableOptions,
                        refreshAvailable = false,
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
                int shopUp = 0, shopDel = 0, shopReroll = 0, cardReroll = 0, cardExclude = 0;
                try { shopUp = p.ShopProduceCardUpgradePrice; } catch { }
                try { shopDel = p.ShopProduceCardDeletePrice; } catch { }
                try { shopReroll = p.ShopRemainRerollCount; } catch { }
                try { cardReroll = p.ProduceCardRemainSelectRerollCount; } catch { }
                try { cardExclude = p.ProduceCardRemainExcludeCount; } catch { }

                Campus.Common.Proto.Client.Transaction.UserProduceProgressSchedule cur = null;
                Campus.Common.Proto.Client.Transaction.UserProduceProgressSchedule pendingEntry = null;
                int pending = 0;
                try
                {
                    cur = p.CurrentSchedule;
                    var all = Campus.Common.User.UserDataManager.UserProduceProgressScheduleList?.GetAll();
                    if (all != null)
                    {
                        foreach (var s in all)
                        {
                            if (s == null) continue;
                            if (s.SelectedStepType != ProduceStepType.Unknown) continue;
                            if (pending == 0 || s.StepNumber < pending)
                            {
                                pending = s.StepNumber;
                                pendingEntry = s;
                            }
                        }
                    }
                }
                catch { }

                var entry = (status == "SelectNextStep" && pendingEntry != null) ? pendingEntry : (cur ?? pendingEntry);
                int offeredStepNumber = entry != null ? entry.StepNumber : 0;
                if (entry != null)
                {
                    try
                    {
                        var types = entry.StepTypeList;
                        if (types != null)
                        {
                            for (int i = 0; i < 16; i++)
                            {
                                ProduceStepType st;
                                try { st = types[i]; } catch { break; }
                                currentOptions.Add(st + "|" + StepKind(st));
                            }
                        }
                    }
                    catch { }
                }

                bool refreshOk = stamina < maxStamina;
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
                try
                {
                    var prod = p.GetProduce();
                    if (prod != null) { produceName = prod.Name ?? ""; produceType = prod.ProduceType.ToString(); }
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
                    produceCardRemainSelectRerollCount = cardReroll,
                    produceCardRemainExcludeCount = cardExclude,
                    currentOptions,
                    selectableOptions,
                    refreshAvailable,
                    error
                };
            }
            catch (Exception e)
            {
                return new { inProgress = false, error = "produce_state failed: " + e.Message };
            }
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
                    }
                }
                catch { }
                try { remainRefresh = p.GetRemainRefreshCount(); } catch { }
                try { refreshLimitReached = p.IsLimitRefreshCount(); } catch { }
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
                try { refreshOk = p.Stamina < p.MaxStamina; } catch { }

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
                        stepData
                    });
                }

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
                    days,
                    error = ""
                };
            }
            catch (Exception e)
            {
                return new { inProgress = false, days, error = "produce_schedule failed: " + e.Message };
            }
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
                bool refreshOk = false;
                try { refreshOk = p.Stamina < p.MaxStamina; } catch { }

                if (candidates != null)
                {
                    for (int i = 0; i < candidates.Count; i++)
                    {
                        var c = candidates[i];
                        if (c == null) continue;
                        string tn = c.StepType.ToString();
                        if (tn == "Refresh" || tn == "Interval") { if (refreshOk) selectable.Add(tn); continue; }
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

        internal static object ReadProduceEvent()
        {
            var choices = new List<Dictionary<string, object>>();
            var eventEffects = new List<object>();
            bool active = false;
            string eventId = "", stepId = "", description = "", eventDescription = "", source = "";
            int selectedIndex = 0;
            bool isEventExecuting = false, isEventExecuted = false;
            try
            {
                var p = Campus.Common.User.UserDataManager.UserProduceProgress;
                if (p != null) { try { stepId = p.StepId ?? ""; } catch { } }

                var presenters = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleEventScreenPresenter>();
                if (presenters != null && presenters.Length > 0)
                {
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
                        try { d["disabled"] = btn.IsDisabled; } catch { d["disabled"] = false; }
                        try { d["valid"] = btn.IsValid; } catch { d["valid"] = true; }
                        bool btnActive = true;
                        try { btnActive = btn.gameObject.activeInHierarchy; } catch { }
                        d["active"] = btnActive;
                    }
                    for (int i = count; i < choices.Count; i++) choices[i]["active"] = false;
                    if (string.IsNullOrEmpty(source)) source = "ui";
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
                    eventEffects,
                    choices,
                    error = active ? "" : "no produce event screen"
                };
            }
            catch (Exception e)
            {
                return new { active = false, choices, error = "produce_event failed: " + e.Message };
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
                bool receiveEnabled = !BoolMember(receive, "IsDisabled", false);
                var reroll = PresenterUtil.Member(view, "_rerollButton");
                bool rerollEnabled = !BoolMember(reroll, "IsDisabled", false);
                var exclude = PresenterUtil.Member(view, "_excludeButton");
                bool excludeEnabled = !BoolMember(exclude, "IsDisabled", false);
                bool skipVisible = IsActiveObj(PresenterUtil.Member(view, "_skipButton"));
                bool skipChecked = BoolMember(PresenterUtil.Member(view, "_skipCheckBox"), "IsOn", false);
                bool drinkLimitWarning = IsVisibleCanvasGroup(PresenterUtil.Member(view, "_drinkMaxAleart"));

                var rows = ReadInteropList<ProduceRewardData>(PresenterUtil.Member(view, "_rewardList"), 8);
                var isNewList = PresenterUtil.Member(view, "_isNewList");
                var recommendTags = PresenterUtil.Member(view, "_rewardRecommendTaglist");
                var eventTags = PresenterUtil.Member(view, "_eventLabelTagList");

                for (int i = 0; i < rows.Count; i++)
                {
                    var r = rows[i];
                    string id = "", name = "", resourceType = "", cardId = "", cardRarity = "", cardCategory = "", itemId = "", drinkId = "";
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
                    rerollEnabled,
                    excludeEnabled,
                    skipVisible,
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

        internal static object ReadProduceShop()
        {
            var items = new List<object>();
            try
            {
                var shops = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleShopScreenPresenter>();
                bool shopScreenOpen = shops != null && shops.Length > 0;
                var p = Campus.Common.User.UserDataManager.UserProduceProgress;
                bool inProgress = p != null && p.IsInProgress;
                int producePoint = p != null ? p.ProducePoint : 0;
                int upgradePrice = 0, deletePrice = 0, remainReroll = 0;
                if (p != null)
                {
                    try { upgradePrice = p.ShopProduceCardUpgradePrice; } catch { }
                    try { deletePrice = p.ShopProduceCardDeletePrice; } catch { }
                    try { remainReroll = p.ShopRemainRerollCount; } catch { }
                }

                var list = new List<Campus.Common.Proto.Client.Transaction.UserProduceProgressShop>();
                if (shopScreenOpen)
                {
                    var model = PresenterUtil.ReadModel(shops[0]);
                    var prodList = PresenterUtil.Member(model, "ProductList");
                    if (prodList != null)
                    {
                        var modelRows = ReadInteropList<Campus.Common.Proto.Client.Transaction.UserProduceProgressShop>(prodList, 20);
                        list.AddRange(modelRows);
                    }
                }
                if (list.Count == 0)
                {
                    var all = Campus.Common.User.UserDataManager.UserProduceProgressShopList?.GetAll();
                    if (all != null)
                    {
                        foreach (var s in all) if (s != null) list.Add(s);
                        list.Sort((a, b) => a.PositionNumber.CompareTo(b.PositionNumber));
                    }
                }

                for (int idx = 0; idx < list.Count; idx++)
                {
                    var s = list[idx];
                    if (s == null) continue;
                    int price = 0;
                    bool discount = false;
                    try { price = s.GetCurrentPrice(); } catch { try { price = s.Price; } catch { } }
                    try { discount = s.IsDiscount(); } catch { }
                    items.Add(new
                    {
                        index = idx,
                        position = s.PositionNumber,
                        name = s.Name ?? "",
                        resourceId = s.ResourceId ?? "",
                        resourceType = s.ResourceType.ToString(),
                        price,
                        nextPrice = s.NextPrice,
                        purchased = s.Purchased,
                        locked = s.Lock,
                        upgradeCount = s.UpgradeCount,
                        discount
                    });
                }

                return new
                {
                    inProgress,
                    shopScreenOpen,
                    producePoint,
                    upgradePrice,
                    deletePrice,
                    remainRerollCount = remainReroll,
                    items,
                    error = (items.Count == 0 && !shopScreenOpen) ? "not in produce shop" : ""
                };
            }
            catch (Exception e)
            {
                return new { inProgress = false, shopScreenOpen = false, items, error = "produce_shop failed: " + e.Message };
            }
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

        internal static object ReadProduceCards()
        {
            var cards = new List<object>();
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<ScheduleCustomizeScreenPresenter>();
                bool customizeScreenOpen = ps != null && ps.Length > 0;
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
                    cards,
                    error = cards.Count == 0 ? "no produce cards" : ""
                };
            }
            catch (Exception e)
            {
                return new { customizeScreenOpen = false, cards, error = "produce_cards failed: " + e.Message };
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
                var views = UnityEngine.Object.FindObjectsOfType<ProduceChoicesView>();
                if (views == null || views.Length == 0) return "no produce choices view";
                var view = views[0];
                var buttons = PresenterUtil.Member(view, "_buttons");
                int count = ArrayLength(buttons);
                if (count == 0) return "no choice buttons";
                if (index1 < 1 || index1 > count) return $"index out of range (1..{count})";

                var btn = ListItem(buttons, index1 - 1) as ProduceChoicesButton;
                if (btn == null || !btn.IsValid || btn.IsDisabled || !btn.gameObject.activeInHierarchy)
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
                    var skip = t.GetMethod("SelectSkip", BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
                    if (skip == null) return "SelectSkip not found";
                    skip.Invoke(view, null);
                    return "reward skip requested";
                }

                var btn = act == "receive" ? view._receiveButton : act == "reroll" ? view._rerollButton : view._excludeButton;
                if (btn == null || btn.IsDisabled) return $"{act} is not enabled";

                string method = act == "receive" ? "DecideReceiveAsync" : act == "reroll" ? "ClickRerollAsync" : "ClickExcludeAsync";
                var m = t.GetMethod(method, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
                if (m == null) return $"{method} not found";
                m.Invoke(view, new object[] { PresenterUtil.GetCt(view) });
                return $"reward {act} requested (slot={index1})";
            }
            catch (Exception e) { return "produce_reward_action failed: " + e.Message; }
        }

        internal static string ProduceShopBuy(int index0)
        {
            try
            {
                var ps = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleShopScreenPresenter>();
                if (ps == null || ps.Length == 0) return "no produce shop screen";
                var p = ps[0];
                p.SelectProduct(index0);
                var views = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleShopScreenView>();
                if (views != null && views.Length > 0 && views[0] != null)
                {
                    var buyBtn = views[0].BuyButton;
                    if (buyBtn == null || buyBtn.IsDisabled)
                        return $"shop buy disabled for index {index0}";
                    if (PresenterUtil.InvokeCampusButton(buyBtn, out var detail))
                        return $"produce shop buy clicked (index={index0}, {detail})";
                }
                p.BuyProductRequestAsync(PresenterUtil.GetCt(p));
                return $"produce shop buy requested (index={index0})";
            }
            catch (Exception e) { return "produce_shop_buy failed: " + e.Message; }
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
            var views = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ScheduleShopScreenView>();
            if (views != null && views.Length > 0 && views[0] != null)
            {
                if (PresenterUtil.InvokeCampusButton(views[0].CloseButton, out var detail))
                    return "shop exit: " + detail;
            }
            string[] candidates = { "EndButton", "CloseButton", "BackButton", "FinishButton" };
            foreach (var name in candidates)
            {
                var go = GameActions.FindTarget(name);
                if (go != null) return "shop exit: " + GameActions.InvokeButtonCallback(name);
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

        internal static string ProduceCustomizeChoose(int customizeIndex0)
        {
            try
            {
                var overlays = UnityEngine.Object.FindObjectsOfType<Campus.InGame.Schedule.ProduceCustomizeCardSelectorOverlayPresenter>();
                if (overlays != null && overlays.Length > 0)
                {
                    var ov = overlays[0];
                    if (customizeIndex0 >= 0) ov.OnCustomizeInfoButtonClicked(customizeIndex0);
                    ov.TryExecuteCustomizeAsync(PresenterUtil.GetCt(ov));
                    return $"customize execute requested (idx={customizeIndex0})";
                }
                var ps = UnityEngine.Object.FindObjectsOfType<ScheduleCustomizeScreenPresenter>();
                if (ps != null && ps.Length > 0)
                {
                    ps[0].OnCustomizeAsync(PresenterUtil.GetCt(ps[0]));
                    return "customize OnCustomizeAsync requested";
                }
                return "no customize screen active";
            }
            catch (Exception e) { return "produce_customize_choose failed: " + e.Message; }
        }

        internal static string ProduceDrinkMaxDiscard(int slotIndex0)
        {
            try
            {
                var sheets = UnityEngine.Object.FindObjectsOfType<ProduceDrinkMaxSheetPresenter>();
                if (sheets == null || sheets.Length == 0) return "no drink max sheet active";
                var sheet = sheets[0];
                var list = sheet._list;
                if (list != null)
                {
                    var cells = list.GetComponentsInChildren<ProduceDrinkMaxListCellPresenter>();
                    if (cells != null && slotIndex0 >= 0 && slotIndex0 < cells.Length)
                    {
                        var cb = list.onDrinkClickedCallback;
                        if (cb != null)
                        {
                            var model = PresenterUtil.ReadModel(cells[slotIndex0]);
                            if (model != null && PresenterUtil.TryInvoke(cb, "Invoke", out _, model))
                            {
                                // fall through to execute button
                            }
                        }
                    }
                }
                if (PresenterUtil.ClickSheetExecute(sheet, out var detail))
                    return "drink max sheet confirmed: " + detail;
                return "drink max sheet active but execute button not ready";
            }
            catch (Exception e) { return "produce_drink_max_discard failed: " + e.Message; }
        }

        internal static string ProduceAdvance()
        {
            try
            {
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
                    return "acquisition: " + GameActions.InvokeButtonCallback("ProduceDialogOverlay/FullScreen/OverlayButton");

                if (GameActions.FindTarget("ProducePresentSkipConfirmSheet") != null)
                    return "skip sheet: " + GameActions.InvokeButtonCallback("SheetRoot/Buttons/ExecuteButton");

                var panels = UnityEngine.Object.FindObjectsOfType<ProduceRewardPanelPresenter>();
                if (panels != null && panels.Length > 0)
                {
                    bool waitingOpen = BoolMember(panels[0], "_isWaitingOpen", false);
                    string path = !waitingOpen && GameActions.FindTarget("ProduceDialogOverlay/FullScreen/OverlayButton") != null
                        ? "ProduceDialogOverlay/FullScreen/OverlayButton"
                        : "ScreenCanvas/FullScreen/ScreenTouchButton";
                    if (GameActions.FindTarget(path) != null)
                        return "reward panel: " + GameActions.InvokeButtonCallback(path);
                }

                if (GameActions.FindTarget("ProduceCardDifferenceView(Clone)/ScreenButton") != null)
                    return "card change: " + GameActions.InvokeButtonCallback("ProduceCardDifferenceView(Clone)/ScreenButton");

                if (GameActions.FindTarget("VerticalAdvMenu/SkipButton") != null)
                    return "story skip: " + GameActions.InvokeButtonCallback("VerticalAdvMenu/SkipButton");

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
                    if (touch == null) continue;
                    string leaf = path.Substring(path.LastIndexOf('/') + 1);
                    if (!string.Equals(touch.name, leaf, StringComparison.Ordinal)) continue;
                    string cbMsg = GameActions.InvokeButtonCallback(path);
                    if (cbMsg != null && cbMsg.StartsWith("no wired callback", StringComparison.OrdinalIgnoreCase))
                    {
                        string clickMsg = GameActions.ClickByPath(path);
                        return "screen click: " + clickMsg;
                    }
                    return "screen: " + cbMsg;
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
            ["produceCardId"] = "",
            ["produceCardUpgradeCount"] = 0,
            ["alwaysSuccessful"] = true,
            ["successProbabilityPermyriad"] = 10000,
            ["description"] = "",
            ["selected"] = false,
            ["disabled"] = false,
            ["valid"] = true,
            ["active"] = true
        };

        private static Dictionary<string, object> MapSuggestion(Campus.Common.Proto.Client.Master.ProduceStepEventSuggestion s)
        {
            var d = EmptyChoice();
            try { d["id"] = s.Id ?? ""; } catch { }
            try { d["stamina"] = s.Stamina; } catch { }
            try { d["producePoint"] = s.ProducePoint; } catch { }
            try { d["produceCardId"] = s.ProduceCardId ?? ""; } catch { }
            try { d["produceCardUpgradeCount"] = s.ProduceCardUpgradeCount; } catch { }
            try { d["alwaysSuccessful"] = s.AlwaysSuccessful; } catch { }
            try { d["successProbabilityPermyriad"] = s.SuccessProbabilityPermyriad; } catch { }
            try { d["description"] = DescribeSegments(s.ProduceDescriptions); } catch { }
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
