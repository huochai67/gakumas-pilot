using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Text;
using System.Text.Json;
using BepInEx;
using UnityEngine;
using AuditionSort = Campus.Common.Master.ProduceStepAuditionDifficultySortType;
using MasterManager = Campus.Common.Master.MasterManager;

namespace GakumasPilotBridge
{
    internal sealed class StateSnapshotDto
    {
        public string source { get; set; } = "memory";
        public string userId { get; set; }
        public string userName { get; set; }
        public string screen { get; set; }
        public string screenState { get; set; }
        public string topLayer { get; set; }
        public bool layersActive { get; set; }
        public bool loading { get; set; }
        public bool errorSheetActive { get; set; }
        public bool advActive { get; set; }
        public string maintenance { get; set; }
        public string masterHash { get; set; }
        public long frameCount { get; set; }
        public long tsMs { get; set; }
    }

    internal static class GameReaders
    {
        internal static StateSnapshotDto ReadStateSnapshot()
        {
            var dto = new StateSnapshotDto
            {
                topLayer = "(none)",
                screen = "",
                screenState = "",
                maintenance = "",
                masterHash = MainThreadPump.CachedMasterHash ?? "",
                frameCount = MainThreadPump.FrameCounter,
                tsMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds()
            };
            try
            {
                var u = Campus.Common.User.UserDataManager.User;
                if (u != null) dto.userId = u.ServerUserId ?? "";
                var prof = Campus.Common.User.UserDataManager.UserProfile;
                if (prof != null) dto.userName = prof.Name ?? "";

                var slm = Campus.Common.ScreenLayerManager.Instance;
                if (slm != null)
                {
                    dto.layersActive = slm.HasActive;
                    var tl = slm.GetTopLayer();
                    if (tl != null)
                    {
                        var it = tl.TryCast<Il2CppSystem.Object>()?.GetIl2CppType();
                        dto.topLayer = (it != null && !string.IsNullOrEmpty(it.Name)) ? it.Name : tl.GetType().Name;
                    }
                }

                dto.loading = DetectLoading();
                dto.errorSheetActive = GoNamedActive("ErrorSheet(Clone)");
                dto.advActive = DetectAdvActive();

                var mi = Campus.Common.MaintenanceInfoHolder.Instance?.MaintenanceInfo;
                dto.maintenance = mi == null ? "" : mi.ToString();
                dto.screenState = DetectScreenState();
                dto.screen = DetectScreen(dto.screenState);
            }
            catch (Exception e)
            {
                dto.maintenance = "state read failed: " + e.Message;
            }
            return dto;
        }

        internal static bool DetectLoading()
        {
            try { if (Campus.Common.LoadingManager.Instance != null && Campus.Common.LoadingManager.IsActive) return true; } catch { }
            try { var s = Campus.Common.CampusScenePresenterBase.Instance; if (s != null && (s.IsBusy || s.IsBusyTree)) return true; } catch { }
            try
            {
                if (Campus.OutGame.OutGameScenePresenter.HasInstance && Campus.OutGame.OutGameScenePresenter.Instance != null)
                {
                    var og = Campus.OutGame.OutGameScenePresenter.Instance;
                    if (og._isOverrideBusy) return true;
                    var li = og.LoadingIndicator;
                    if (li != null && li.gameObject != null && li.gameObject.activeInHierarchy)
                    {
                        var fade = li._fadeRoot;
                        if (fade == null || (fade.gameObject.activeInHierarchy && fade.alpha > 0.01f)) return true;
                    }
                }
            }
            catch { }
            try { var slm = Campus.Common.ScreenLayerManager.Instance; if (slm != null && slm.HasClosingLayer()) return true; } catch { }
            return false;
        }

        private static bool DetectAdvActive()
        {
            try
            {
                var advs = UnityEngine.Object.FindObjectsOfType<Campus.ADV.ADVEngine>();
                if (advs != null)
                {
                    for (int i = 0; i < advs.Length; i++)
                        if (advs[i] != null && advs[i].gameObject.activeInHierarchy) return true;
                }
            }
            catch { }
            return false;
        }

        internal static bool GoNamedActive(string name)
        {
            try { var go = GameObject.Find(name); return go != null && go.activeInHierarchy; }
            catch { return false; }
        }

        private static string ExtractScreenStateName(Qua.UI.ScreenPresenterBase screen)
        {
            if (screen == null) return "";
            try
            {
                var bs = screen.BaseState;
                if (bs != null)
                {
                    var custom = bs.TryCast<Campus.CustomScreenState>();
                    var ss = custom != null ? custom.BaseState : bs.TryCast<Campus.ScreenState>();
                    if (ss != null && !string.IsNullOrEmpty(ss.Id)) return ss.Id;
                }
            }
            catch { }
            try
            {
                var t = screen.GetIl2CppType();
                if (t != null && !string.IsNullOrEmpty(t.Name))
                {
                    return t.Name.EndsWith("ScreenPresenter", StringComparison.Ordinal)
                        ? t.Name.Substring(0, t.Name.Length - "ScreenPresenter".Length)
                        : t.Name;
                }
            }
            catch { }
            return "";
        }

        internal static string DetectScreenState()
        {
            try
            {
                var scene = Campus.Common.CampusScenePresenterBase.Instance;
                if (scene != null)
                {
                    var children = scene.Children;
                    if (children != null)
                    {
                        for (int i = children.Count - 1; i >= 0; i--)
                        {
                            var win = children[i];
                            if (win == null || !win.gameObject.activeInHierarchy) continue;
                            var ts = win.TopScreen;
                            if (ts != null && ts.gameObject.activeInHierarchy)
                            {
                                var st = ExtractScreenStateName(ts);
                                if (!string.IsNullOrEmpty(st)) return st;
                            }
                        }
                    }
                    if (scene.TopScreen != null && scene.TopScreen.gameObject.activeInHierarchy)
                    {
                        var st = ExtractScreenStateName(scene.TopScreen);
                        if (!string.IsNullOrEmpty(st)) return st;
                    }
                }
            }
            catch { }
            if (GoNamedActive("WorkStateList") || GoNamedActive("WorkTop")) return "WorkTop";
            if (GoNamedActive("HomeFooter")) return "HomeTop";
            return "";
        }

        private static string DetectHomePageAlias()
        {
            try
            {
                var homes = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.HomeTopScreenPresenter>();
                if (homes != null && homes.Length > 0 && homes[0]?._pageGroup != null)
                {
                    return homes[0]._pageGroup.CurrentPageType switch
                    {
                        Campus.OutGame.HomePageType.Gasha => "gasha",
                        Campus.OutGame.HomePageType.Pvp => "pvp",
                        Campus.OutGame.HomePageType.Story => "story",
                        Campus.OutGame.HomePageType.Idol => "card",
                        _ => "home"
                    };
                }
            }
            catch { }
            return "home";
        }

        internal static string DetectScreen(string screenState)
        {
            if (string.IsNullOrEmpty(screenState)) screenState = DetectScreenState();
            if (string.Equals(screenState, "HomeTop", StringComparison.OrdinalIgnoreCase))
                return DetectHomePageAlias();
            if (!string.IsNullOrEmpty(screenState) && GameActions.ScreenStateToAlias.TryGetValue(screenState, out var alias))
                return alias;
            return screenState ?? "";
        }

        internal static object ReadAccount()
        {
            string userId = "", name = "";
            long level = 0, exp = 0, fan = 0, money = 0, jf = 0, jp = 0, jt = 0, ap = 0, apMax = 0;
            try
            {
                var u = Campus.Common.User.UserDataManager.User;
                if (u != null) userId = u.ServerUserId ?? "";
                var p = Campus.Common.User.UserDataManager.UserProfile;
                if (p != null) { name = p.Name ?? ""; exp = p.Exp; fan = p.TotalFanCount; }
                var lv = Campus.Common.User.UserDataManager.UserProducerLevelData;
                if (lv != null) level = lv.Level;
                var b = Campus.Common.User.UserDataManager.UserBalance;
                if (b != null) { jf = b.FreeBalance; jp = b.PaidBalance; jt = b.TotalBalance; }
                var items = Campus.Common.User.UserDataManager.UserItemList;
                if (items != null) money = items.GetMoneyQuantity();
                var act = Campus.Common.User.UserDataManager.UserActionPoint;
                if (act != null)
                {
                    ap = act.CurrentQuantity;
                    apMax = Campus.Common.Master.MasterManager.Setting.ActionPointMaxValue;
                }
            }
            catch { }
            return new
            {
                userId, name, level, exp, fanCount = fan, money,
                jewelFree = jf, jewelPaid = jp, jewelTotal = jt, ap, apMax
            };
        }

        internal static object ReadDailyState()
        {
            var works = new List<object>();
            long moneyUnreceived = 0, moneyElapsed = 0, moneyLast = 0, jf = 0, jp = 0, jt = 0;
            bool moneyReceivable = false;
            string error = "";
            try
            {
                var money = Campus.Common.User.UserDataManager.UserMoney;
                if (money != null)
                {
                    moneyUnreceived = money.UnreceivedTotalQuantity;
                    moneyElapsed = money.UnreceivedTotalElapsedTimeSeconds;
                    moneyLast = money.LastReceivedTime;
                    try { moneyReceivable = money.IsReceivable(); } catch { }
                }
                var bal = Campus.Common.User.UserDataManager.UserBalance;
                if (bal != null) { jf = bal.FreeBalance; jp = bal.PaidBalance; jt = bal.TotalBalance; }

                var wl = Campus.Common.User.UserDataManager.UserWorkList;
                if (wl != null)
                {
                    long nowMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
                    foreach (var wt in new[]
                    {
                        Campus.Common.Proto.Client.Enums.WorkType.MiniLive,
                        Campus.Common.Proto.Client.Enums.WorkType.LiveStreaming
                    })
                    {
                        var uw = wl.FindById(wt);
                        if (uw == null)
                        {
                            works.Add(new { workType = wt.ToString(), name = "", state = "Acceptable", characterId = "", characterName = "", level = 0, durationMinutes = 0, startedTime = 0L, remainingSeconds = 0L, skipCount = 0, totalFinishCount = 0, fixedIsExcellent = false });
                        }
                        else
                        {
                            string st;
                            try { st = uw.GetStateType().ToString(); }
                            catch { st = wl.IsWorking(wt) ? "Working" : "Completed"; }
                            long fin = 0;
                            try { fin = uw.GetFinishTime(); } catch { }
                            if (fin <= 0) fin = uw.StartedTime + uw.DurationMinutes * 60000L;
                            long rem = fin > nowMs ? (fin - nowMs) / 1000L : 0;
                            works.Add(new
                            {
                                workType = wt.ToString(),
                                name = uw.Work?.Name ?? "",
                                state = st,
                                characterId = uw.CharacterId ?? "",
                                characterName = uw.GetCharacter()?.Name ?? "",
                                level = uw.Level,
                                durationMinutes = uw.DurationMinutes,
                                startedTime = uw.StartedTime,
                                remainingSeconds = rem,
                                skipCount = uw.SkipCount,
                                totalFinishCount = uw.TotalFinishCount,
                                fixedIsExcellent = uw.FixedIsExcellent
                            });
                        }
                    }
                }
            }
            catch (Exception e) { error = e.Message; }
            return new { works, moneyUnreceived, moneyUnreceivedElapsedSeconds = moneyElapsed, moneyLastReceivedTime = moneyLast, moneyReceivable, jewelFree = jf, jewelPaid = jp, jewelTotal = jt, error };
        }

        internal static object ReadGiftList()
        {
            var items = new List<object>();
            var presenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.PresentTopScreenPresenter>();
            if (presenters != null && presenters.Length > 0 && presenters[0]._model?.UserGifts != null)
            {
                var gifts = presenters[0]._model.UserGifts;
                for (int i = 0; i < 200; i++)
                {
                    Campus.Common.Proto.Client.Api.GiftListResponse.Types.UserGift g;
                    try { g = gifts[i]; } catch { break; }
                    if (g == null) break;
                    items.Add(new { id = g.UserGiftId ?? "", title = g.Message ?? g.ResourceId ?? "", quantity = g.Quantity, received = false });
                }
            }
            return new { count = items.Count, items };
        }

        internal static object ReadMissionList(string categoryFilter)
        {
            var items = new List<object>();
            try
            {
                var master = Campus.Common.Master.MasterManager.MissionMaster;
                var all = master?.GetAllWithSortByKey(Campus.Common.Master.MissionSortType.Id_Asc);
                if (all != null)
                {
                    for (int i = 0; i < all.Count && items.Count < 400; i++)
                    {
                        var m = all[i];
                        if (m == null) continue;
                        string cat = m.Category.ToString();
                        if (!string.IsNullOrEmpty(categoryFilter) && !string.Equals(cat, categoryFilter, StringComparison.OrdinalIgnoreCase)) continue;
                        bool rec = false, rcvd = false;
                        try { rec = m.IsReceivable(); } catch { }
                        try { rcvd = m.IsAllClearAndReceived(); } catch { }
                        items.Add(new { id = m.Id ?? "", category = cat, title = m.Name ?? "", receivable = rec, received = rcvd });
                    }
                }
            }
            catch { }
            return new { count = items.Count, items };
        }

        internal static object ReadShopList()
        {
            var items = new List<object>();
            string source = "";
            try
            {
                // 1. Prefer active ShopListScreenPresenter (パック購入 / weekly & daily free packs)
                var listPresenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ShopListScreenPresenter>();
                if (listPresenters != null)
                {
                    for (int pi = 0; pi < listPresenters.Length; pi++)
                    {
                        var lp = listPresenters[pi];
                        if (lp == null || !lp.gameObject.activeInHierarchy || lp._premiumProductGridList?.ItemModels == null) continue;
                        source = "ShopList";
                        var models = lp._premiumProductGridList.ItemModels;
                        for (int i = 0; i < 200; i++)
                        {
                            Campus.OutGame.ShopProductMenuListItemModel m;
                            try { m = models[i]; } catch { break; }
                            if (m?.ShopItem == null) break;
                            int effectivePrice = m.ShopItem.IsFree
                                ? 0
                                : Math.Max(
                                    Math.Max(m.ShopItem.Price, m.ShopItem.TotalJewelQuantity),
                                    Math.Max(m.ShopItem.PaidOnlyJewelQuantity, m.ShopItem.ConsumptionResourceQuantity));
                            items.Add(new
                            {
                                id = m.ShopItem.Id ?? "",
                                name = m.ShopItem.Name ?? "",
                                isFree = m.ShopItem.IsFree,
                                price = effectivePrice,
                                jewelCost = m.ShopItem.TotalJewelQuantity + m.ShopItem.PaidOnlyJewelQuantity,
                                soldOut = m.IsSoldOut,
                                unlocked = m.IsUnlocked,
                                recommended = false
                            });
                        }
                        break;
                    }
                }

                // 2. Fallback: active ShopJewelScreenPresenter (ジュエル購入)
                if (items.Count == 0)
                {
                    var jewelPresenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ShopJewelScreenPresenter>();
                    if (jewelPresenters != null)
                    {
                        for (int pi = 0; pi < jewelPresenters.Length; pi++)
                        {
                            var jp = jewelPresenters[pi];
                            if (jp == null || !jp.gameObject.activeInHierarchy || jp._jewelProductGridList?.ItemModels == null) continue;
                            source = "ShopJewel";
                            var models = jp._jewelProductGridList.ItemModels;
                            for (int i = 0; i < 200; i++)
                            {
                                Campus.OutGame.ShopProductMenuListItemModel m;
                                try { m = models[i]; } catch { break; }
                                if (m?.ShopItem == null) break;
                                int effectivePrice = m.ShopItem.IsFree
                                    ? 0
                                    : Math.Max(
                                        Math.Max(m.ShopItem.Price, m.ShopItem.TotalJewelQuantity),
                                        Math.Max(m.ShopItem.PaidOnlyJewelQuantity, m.ShopItem.ConsumptionResourceQuantity));
                                items.Add(new
                                {
                                    id = m.ShopItem.Id ?? "",
                                    name = m.ShopItem.Name ?? "",
                                    isFree = m.ShopItem.IsFree,
                                    price = effectivePrice,
                                    jewelCost = m.ShopItem.TotalJewelQuantity + m.ShopItem.PaidOnlyJewelQuantity,
                                    soldOut = m.IsSoldOut,
                                    unlocked = m.IsUnlocked,
                                    recommended = false
                                });
                            }
                            break;
                        }
                    }
                }
            }
            catch { }
            return new { source, count = items.Count, items };
        }

        internal static object ReadExchangeItems()
        {
            var items = new List<object>();
            try
            {
                var daily = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ExchangeDailyListScreenPresenter>();
                if (daily != null && daily.Length > 0 && daily[0]._model != null)
                {
                    var infos = daily[0]._model.ExchangeInfoList;
                    if (infos != null)
                    {
                        for (int k = 0; k < 20; k++)
                        {
                            Campus.Common.Proto.Client.Api.ExchangeInfo info;
                            try { info = infos[k]; } catch { break; }
                            if (info == null) break;
                            if (info.Id != daily[0]._model.CurrentExchangeId) continue;
                            for (int i = 0; i < 200; i++)
                            {
                                Campus.Common.Proto.Client.Api.ExchangeItem it;
                                try { it = info.Items[i]; } catch { break; }
                                if (it == null) break;
                                bool soldOut = it.ExchangeLimit > 0 && it.ExchangedCount >= it.ExchangeLimit;
                                items.Add(new { id = it.Id ?? "", name = it.Name ?? "", soldOut, recommended = it.IsShowRecommendLabel });
                            }
                        }
                    }
                }
            }
            catch { }
            return new { count = items.Count, items };
        }

        internal static object ReadPvpState()
        {
            int remaining = 0;
            long rank = 0, rate = 0;
            var rivals = new List<object>();
            try
            {
                var season = Campus.Common.User.UserDataManager.PvpRateSeasonTop;
                if (season != null)
                {
                    remaining = season.RemainingDailyPlayCount;
                    rank = season.Rank;
                    rate = season.Rate;
                }
                var presenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.PvpRateTopScreenPresenter>();
                if (presenters != null && presenters.Length > 0)
                {
                    var model = PresenterUtil.ReadModel(presenters[0]);
                    var rList = PresenterUtil.Member(model, "Rivals") ?? PresenterUtil.Member(model, "PvpRateRivals");
                    if (rList != null)
                    {
                        string[] slots = { "high", "middle", "low" };
                        var indexer = rList.GetType().GetProperty("Item");
                        for (int i = 0; i < 3; i++)
                        {
                            try
                            {
                                var rv = indexer?.GetValue(rList, new object[] { i }) as Campus.Common.Proto.Client.Api.PvpRateRival;
                                if (rv == null) break;
                                rivals.Add(new { slot = slots[i], userId = "", name = rv.Profile?.Name ?? "", power = rv.TotalPower });
                            }
                            catch { break; }
                        }
                    }
                }
            }
            catch { }
            return new { remainingChallenges = remaining, rank, rate, rivals };
        }

        internal static object ReadClubState()
        {
            bool inClub = false, reqReceivable = false, reqActive = false;
            int remDonations = 0;
            try
            {
                inClub = Campus.Common.User.UserDataManager.UserGuild != null;
                var presenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.GuildTopScreenPresenter>();
                if (presenters != null && presenters.Length > 0)
                {
                    var model = PresenterUtil.ReadModel<Campus.OutGame.GuildTopScreenModel>(presenters[0]);
                    if (model != null)
                    {
                        inClub = true;
                        var st = PresenterUtil.ReactiveValue(PresenterUtil.Member(model, "UserDonationRequestState"))?.ToString() ?? "";
                        reqReceivable = st == "RequestingAndCanReceive" || model.ReceivedDonationInfo != null;
                        reqActive = st != "CanRequest";
                    }
                }
                var dps = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.GuildTopScreenDonationPresenter>();
                if (dps != null && dps.Length > 0)
                {
                    var dm = PresenterUtil.ReadModel<Campus.OutGame.GuildTopScreenDonationModel>(dps[0]);
                    var cur = PresenterUtil.ReactiveValue(PresenterUtil.Member(dm, "CurrentUserDonation")) as Campus.OutGame.GuildTopScreenDonationModel.UserDonationModel;
                    if (cur != null) remDonations = cur.RemainDonationCount;
                }
            }
            catch { }
            var requestItems = new List<object>();
            try
            {
                var overlays = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.GuildRequestItemSelectOverlayPresenter>();
                if (overlays != null)
                {
                    for (int o = 0; o < overlays.Length; o++)
                    {
                        if (overlays[o] == null || !overlays[o].gameObject.activeInHierarchy) continue;
                        var ilist = overlays[o]._list?.ItemModels;
                        if (ilist != null)
                        {
                            for (int i = 0; i < 64; i++)
                            {
                                Campus.OutGame.GuildRequestItemListItemModel entry;
                                try { entry = ilist[i]; } catch { break; }
                                if (entry == null) break;
                                var (eid, ename) = GameActions.ResolveResourceIdName(entry.Item);
                                requestItems.Add(new
                                {
                                    index = i,
                                    itemId = eid,
                                    name = ename,
                                    selected = entry.IsSelected
                                });
                            }
                        }
                        break;
                    }
                }
                if (requestItems.Count == 0)
                {
                    var allDon = Campus.Common.Master.MasterManager.GuildDonationItemMaster?.GetAllWithSortByKey(Campus.Common.Master.GuildDonationItemSortType.ItemId_Asc);
                    if (allDon != null)
                    {
                        for (int i = 0; i < allDon.Count && i < 64; i++)
                        {
                            var d = allDon[i];
                            if (d == null) continue;
                            var it = d.GetItem();
                            requestItems.Add(new
                            {
                                index = i,
                                itemId = d.ItemId ?? it?.Id ?? "",
                                name = it?.Name ?? d.NameCache ?? d.ItemId ?? "",
                                selected = false
                            });
                        }
                    }
                }
            }
            catch { }
            return new { inClub, requestReceivable = reqReceivable, requestActive = reqActive, remainingDonations = remDonations, requestItems };
        }

        // The mixed list includes event boxes. Only the standard draw button IDs
        // identify the four daily machines, regardless of list order or currency.
        private static string CapsuleKind(string buttonId) => buttonId switch
        {
            "coin_gasha_button-1-001" => "friend",
            "coin_gasha_button-1-002" => "sense",
            "coin_gasha_button-1-003" => "logic",
            "coin_gasha_button-1-004" => "anomaly",
            _ => null
        };

        internal static IEnumerable<(string kind, Campus.OutGame.CoinGashaListItemModelBase item, long coinBalance, int drawCost)>
            CapsuleMachines(Campus.OutGame.CoinGashaTopScreenPresenter screen, string requestedKind = null)
        {
            var list = screen?._coinGashaListPresenter;
            if (list == null || !list.IsInitialized || list._isDoingSetItemModels) yield break;
            var items = list.ItemModels;
            int count = items?.Count ?? 0;
            var inventory = Campus.Common.User.UserDataManager.UserItemList;
            for (int i = 0; i < count; i++)
            {
                var item = items[i]?.TryCast<Campus.OutGame.CoinGashaListItemModelBase>();
                var info = item?.GashaInfo;
                string kind = CapsuleKind(info?.CoinGashaButtonId);
                if (kind == null || (requestedKind != null && !string.Equals(kind, requestedKind, StringComparison.OrdinalIgnoreCase)))
                    continue;

                var button = Campus.Common.Data.ICoinGashaInfoExtensions.GetCoinGashaButton(info);
                if (button?.ResourceType != Campus.Common.Proto.Client.Enums.ResourceType.Item) continue;
                int cost = button.Quantity;
                string currency = button.ResourceId;
                if (cost <= 0 || string.IsNullOrEmpty(currency)) continue;
                yield return (kind, item, inventory?.GetItemQuantity(currency) ?? 0, cost);
            }
        }

        internal static object ReadCapsuleState()
        {
            var machines = new List<object>();
            var screen = UnityEngine.Object.FindObjectOfType<Campus.OutGame.CoinGashaTopScreenPresenter>();
            foreach (var (kind, item, coinBalance, drawCost) in CapsuleMachines(screen))
                machines.Add(new { kind, unlocked = !item.IsLock, coinBalance, drawCost });
            return new { machines };
        }

        internal static object ReadSupportList()
        {
            var cards = new List<object>();
            try
            {
                var all = Campus.Common.User.UserDataManager.UserSupportCardList?.GetAll();
                if (all != null)
                {
                    foreach (var c in all)
                    {
                        if (c == null) continue;
                        var m = c.SupportCardMaster ?? c.GetSupportCard();
                        cards.Add(new { id = c.SupportCardId ?? "", name = m?.Name ?? c.SupportCardId ?? "", level = c.Level, maxLevel = c.LevelLimit });
                    }
                }
            }
            catch { }
            return new { count = cards.Count, cards };
        }

        internal static object FindMatches(string pattern)
        {
            var matches = new List<object>();
            if (!string.IsNullOrEmpty(pattern))
            {
                var canvases = UnityEngine.Object.FindObjectsOfType<Canvas>();
                if (canvases != null)
                {
                    foreach (var c in canvases)
                        if (c != null) CollectMatches(c.transform, pattern, "", 0, matches);
                }
            }
            return new { count = matches.Count, matches };
        }

        private static void CollectMatches(Transform t, string pattern, string parentPath, int depth, List<object> matches)
        {
            if (t == null || matches.Count >= 200 || depth > 24) return;
            string name = t.name ?? "?";
            string path = parentPath.Length == 0 ? name : parentPath + "/" + name;
            if (name.IndexOf(pattern, StringComparison.OrdinalIgnoreCase) >= 0)
            {
                bool active = false;
                try { active = t.gameObject.activeInHierarchy; } catch { }
                string text = "";
                try { var tmp = t.gameObject.GetComponent<TMPro.TMP_Text>(); if (tmp != null) text = tmp.text ?? ""; } catch { }
                matches.Add(new { path, name, active, text });
            }
            for (int i = 0; i < t.childCount; i++)
                CollectMatches(t.GetChild(i), pattern, path, depth + 1, matches);
        }

        internal static object ReadLayout(bool includeInactive)
        {
            var nodes = new List<object>();
            var canvases = UnityEngine.Object.FindObjectsOfType<Canvas>();
            if (canvases != null)
            {
                foreach (var c in canvases)
                {
                    if (c == null) continue;
                    if (!includeInactive && (!c.enabled || !c.gameObject.activeInHierarchy)) continue;
                    WalkLayout(c.transform, "", 0, includeInactive, nodes);
                }
            }
            return new { count = nodes.Count, nodes };
        }

        private static void WalkLayout(Transform t, string parentPath, int depth, bool includeInactive, List<object> nodes)
        {
            if (t == null || nodes.Count >= 1200 || depth > 14) return;
            bool active = false;
            try { active = t.gameObject.activeInHierarchy; } catch { }
            if (!includeInactive && !active) return;
            string name = t.name ?? "?";
            string path = parentPath.Length == 0 ? name : parentPath + "/" + name;
            string text = "";
            try { var tmp = t.gameObject.GetComponent<TMPro.TMP_Text>(); if (tmp != null) text = tmp.text ?? ""; } catch { }
            bool clickable = false;
            try { clickable = t.gameObject.GetComponent<Campus.Common.CampusButton>() != null || t.gameObject.GetComponent<UnityEngine.UI.Button>() != null; } catch { }
            if (clickable || !string.IsNullOrEmpty(text))
                nodes.Add(new { path, name, active, text, clickable });
            for (int i = 0; i < t.childCount; i++)
                WalkLayout(t.GetChild(i), path, depth + 1, includeInactive, nodes);
        }

        internal static object TakeScreenshot()
        {
            try
            {
                var tex = ScreenCapture.CaptureScreenshotAsTexture();
                if (tex != null)
                {
                    int w = tex.width;
                    int h = tex.height;
                    var ic = Type.GetType("UnityEngine.ImageConversion, UnityEngine.ImageConversionModule");
                    var enc = ic?.GetMethod("EncodeToPNG", new[] { typeof(Texture2D) });
                    if (enc?.Invoke(null, new object[] { tex }) is Il2CppInterop.Runtime.InteropTypes.Arrays.Il2CppStructArray<byte> arr && arr.Length > 0)
                    {
                        var bytes = new byte[arr.Length];
                        for (int i = 0; i < arr.Length; i++) bytes[i] = arr[i];
                        UnityEngine.Object.Destroy(tex);
                        return new
                        {
                            width = w > 0 ? w : Screen.width,
                            height = h > 0 ? h : Screen.height,
                            bytes = bytes.Length,
                            pngBase64 = Convert.ToBase64String(bytes)
                        };
                    }
                    UnityEngine.Object.Destroy(tex);
                }
            }
            catch { }
            return new { width = Screen.width, height = Screen.height, bytes = 0, pngBase64 = "", note = "screenshot capture unavailable on this frame" };
        }

        internal static object DumpMasterTables(string tablesRaw, string outDir, int limit)
        {
            string dir = string.IsNullOrWhiteSpace(outDir)
                ? Path.Combine(Paths.BepInExRootPath, "gakumas-master")
                : Path.GetFullPath(outDir);
            Directory.CreateDirectory(dir);
            var names = string.IsNullOrWhiteSpace(tablesRaw)
                ? new[]
                {
                    "ExamSetting", "ProduceCard", "ProduceExamEffect", "ProduceExamTrigger",
                    "ProduceExamStatusEnchant", "ProduceCardStatusEnchant", "ProduceCardGrowEffect",
                    "ProduceCardCustomize", "ProduceCardSearch", "ProduceCardPool",
                    "ProduceItem", "ProduceItemEffect", "ProduceCustomizeItem", "ProduceDrink", "ProduceDrinkEffect",
                    "ProduceExamGimmickEffectGroup", "EffectGroup", "ProduceEffect",
                    "ProduceExamAutoCardSelectEvaluation", "ProduceExamAutoTriggerEvaluation",
                    "ProduceExamAutoPlayProduceCardEvaluation", "Produce", "IdolCard", "SupportCard",
                    "ProduceStepAuditionDifficulty", "ProduceExamBattleConfig", "ProduceGrade", "ProduceSetting"
                }
                : tablesRaw.Split(new[] { ',', ';', ' ' }, StringSplitOptions.RemoveEmptyEntries);
            var utf8 = new UTF8Encoding(false);
            var written = new List<object>();
            foreach (var table in names.Distinct())
            {
                try
                {
                    var list = MasterRows(table) ?? throw new InvalidDataException("missing master rows");
                    var countProp = list.GetType().GetProperty("Count");
                    var itemProp = list.GetType().GetProperty("Item", new[] { typeof(int) });
                    if (countProp == null || itemProp == null) throw new InvalidDataException("invalid master list");
                    int n = Convert.ToInt32(countProp.GetValue(list));
                    if (n == 0) throw new InvalidDataException("empty master table");
                    if (limit > 0) n = Math.Min(n, limit);
                    var rows = new List<object>(n);
                    // Dump the actual protobuf columns, not computed links to entire NPC
                    // groups or derived item effects. Required IDs must never be skipped.
                    PropertyInfo[] columns = table is "ProduceStepAuditionDifficulty" or "ProduceCustomizeItem"
                        ? MasterColumns(table, itemProp.PropertyType) : null;
                    for (int i = 0; i < n; i++)
                    {
                        var r = itemProp.GetValue(list, new object[] { i })
                            ?? throw new InvalidDataException($"missing row {i}");
                        rows.Add(columns == null ? ProjectRow(r, 0) : ProjectMasterColumns(r, columns));
                    }
                    string dst = Path.Combine(dir, table + ".json");
                    File.WriteAllText(dst, JsonSerializer.Serialize(new { table, count = rows.Count, data = rows }, BridgeServer.JsonOpts), utf8);
                    written.Add(new { table, rows = rows.Count, path = dst });
                }
                catch (Exception e)
                {
                    written.Add(new { table, error = e.GetBaseException().Message });
                }
            }
            return new { outDir = dir, masterHash = MainThreadPump.CachedMasterHash ?? "", files = written };
        }

        private static object MasterRows(string table)
        {
            // Sort the full composite key: several difficulty numbers can share
            // an idol, produce and step. The last one must be the highest.
            if (table == "ProduceStepAuditionDifficulty")
                return MasterManager.ProduceStepAuditionDifficultyMaster?.GetAllWithSortByKey(
                    AuditionSort.Id_Asc, AuditionSort.ProduceId_Asc, AuditionSort.StepType_Asc, AuditionSort.Number_Asc);
            if (table == "ProduceCustomizeItem")
                return MasterManager.ProduceCustomizeItemMaster?.GetAllWithSortByKey(
                    Campus.Common.Master.ProduceCustomizeItemSortType.Id_Asc);

            var prop = typeof(MasterManager).GetProperty(table + "Master", BindingFlags.Public | BindingFlags.Static);
            var master = prop?.GetValue(null) ?? throw new InvalidDataException("master unavailable");
            var getAll = master.GetType().GetMethods(BindingFlags.Public | BindingFlags.Instance)
                .FirstOrDefault(m => m.Name == "GetAllWithSortByKey" && m.GetParameters().Length == 1
                    && m.GetParameters()[0].ParameterType.IsEnum)
                ?? throw new InvalidDataException("missing GetAllWithSortByKey");
            var sortType = getAll.GetParameters()[0].ParameterType;
            object sortVal = Enum.TryParse(sortType, "Id_Asc", out var idSort)
                ? idSort : Enum.GetValues(sortType).GetValue(0);
            return getAll.Invoke(master, new[] { sortVal });
        }

        private static PropertyInfo[] MasterColumns(string table, Type type)
        {
            var columns = type.GetProperties(BindingFlags.Public | BindingFlags.Instance)
                .Where(p => type.GetProperty(p.Name + "FieldNumber", BindingFlags.Public | BindingFlags.Static) != null)
                .ToArray();
            string[] required = table == "ProduceCustomizeItem"
                ? new[] { "Id", "ProduceEffectIds" }
                : new[] { "Id", "ProduceId", "StepType", "Number", "ProduceExamBattleConfigId", "ProduceExamGimmickEffectGroupId" };
            foreach (string name in required)
            {
                var field = columns.FirstOrDefault(p => p.Name == name);
                if (field == null) throw new InvalidDataException($"missing {name} column");
                if (name == "ProduceEffectIds" && field.PropertyType != typeof(Google.Protobuf.Collections.RepeatedField<string>))
                    throw new InvalidDataException("invalid ProduceEffectIds column");
            }
            return columns;
        }

        private static Dictionary<string, object> ProjectMasterColumns(object row, PropertyInfo[] columns)
        {
            var d = new Dictionary<string, object>(columns.Length);
            foreach (var column in columns)
            {
                var value = column.GetValue(row) ?? throw new InvalidDataException($"missing {column.Name}");
                if (column.Name == "Id" && string.IsNullOrEmpty(value as string))
                    throw new InvalidDataException("missing row ID");
                if (value is Google.Protobuf.Collections.RepeatedField<string> ids)
                {
                    // HIF recipes use ProduceEffectIds, not the resolved ProduceEffects.
                    // Preserve the complete ordered string list, including an empty list.
                    var links = new string[ids.Count];
                    for (int i = 0; i < links.Length; i++)
                    {
                        string id = ids[i];
                        if (string.IsNullOrEmpty(id)) throw new InvalidDataException($"missing {column.Name}[{i}]");
                        links[i] = id;
                    }
                    d[column.Name] = links;
                }
                else d[column.Name] = ProjectVal(value, 1);
            }
            return d;
        }

        private static Dictionary<string, object> ProjectRow(object obj, int depth)
        {
            var d = new Dictionary<string, object>();
            if (obj == null || depth > 2) return d;
            foreach (var p in obj.GetType().GetProperties(BindingFlags.Public | BindingFlags.Instance))
            {
                if (p.GetIndexParameters().Length > 0) continue;
                string name = p.Name;
                if (name.StartsWith("_") || name.EndsWith("_") || name.StartsWith("prop_")
                    || name.StartsWith("Native") || name.Contains("BackingField")
                    || name == "Parser" || name == "Descriptor" || name == "Pointer"
                    || name == "ObjectClass" || name == "WasCollected" || name == "Class")
                    continue;
                if (name == "ProduceCardRatios")
                {
                    // Each entry is a weighted card form, not a reference to a card.
                    // Preserve every ticket in source order: permutations consume RNG per ticket.
                    d[name] = ProjectCardRatios(p.GetValue(obj));
                    continue;
                }
                object v;
                try { v = p.GetValue(obj); } catch { continue; }
                d[name] = ProjectVal(v, depth + 1);
            }
            return d;
        }

        private static object ProjectCardRatios(object entries)
        {
            var type = entries.GetType();
            var item = type.GetProperty("Item", new[] { typeof(int) });
            var count = type.GetProperty("Count") ?? type.GetProperty("Length");
            int n = Convert.ToInt32(count.GetValue(entries));
            var rows = new List<object>(n);
            for (int i = 0; i < n; i++)
            {
                var entry = item.GetValue(entries, new object[] { i });
                var id = PresenterUtil.Member(entry, "Id") as string;
                var ratio = PresenterUtil.Member(entry, "Ratio");
                var upgrade = PresenterUtil.Member(entry, "UpgradeCount");
                if (string.IsNullOrEmpty(id) || ratio == null || upgrade == null)
                    throw new InvalidDataException($"Incomplete ProduceCardRatios[{i}]");
                rows.Add(new { Id = id, Ratio = Convert.ToInt32(ratio), UpgradeCount = Convert.ToInt32(upgrade) });
            }
            return rows;
        }

        private static object ProjectVal(object v, int depth)
        {
            if (v == null) return null;
            var t = v.GetType();
            if (v is string || v is bool || v is int || v is long || v is float || v is double || v is uint || v is ulong) return v;
            if (t.IsEnum) return v.ToString();
            var itemProp = t.GetProperty("Item", new[] { typeof(int) });
            var countProp = t.GetProperty("Count") ?? t.GetProperty("Length");
            if (itemProp != null && countProp != null)
            {
                int n = Math.Min(Convert.ToInt32(countProp.GetValue(v)), 256);
                var list = new List<object>(n);
                for (int i = 0; i < n; i++)
                {
                    try { list.Add(ProjectVal(itemProp.GetValue(v, new object[] { i }), depth + 1)); } catch { }
                }
                return list;
            }
            var id = PresenterUtil.Member(v, "Id") as string;
            if (!string.IsNullOrEmpty(id)) return new Dictionary<string, object> { ["__ref"] = id };
            return depth <= 2 ? ProjectRow(v, depth) : v.ToString();
        }
    }
}
