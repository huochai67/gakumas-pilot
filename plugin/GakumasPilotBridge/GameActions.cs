using System;
using System.Collections.Generic;
using System.Reflection;
using UnityEngine;
using UnityEngine.EventSystems;
using UnityEngine.UI;

namespace GakumasPilotBridge
{
    internal static class GameActions
    {
        internal static readonly Dictionary<string, string> ScreenAliases = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
        {
            { "home", "HomeTop" }, { "shop", "ShopTop" }, { "jewel", "ShopJewel" },
            { "shop_list", "ShopList" }, { "shop_pack", "ShopList" },
            { "exchange", "ExchangeItemSelect" }, { "exchange_daily", "ExchangeDailyList" },
            { "present", "PresentTop" }, { "gift", "PresentTop" }, { "mission", "MissionTop" },
            { "work", "WorkTop" }, { "produce", "ProduceTop" }, { "pvp", "PvpRateTop" },
            { "contest", "PvpRateTop" }, { "gasha", "GashaAnimation" },
            { "coin_gasha", "CoinGashaTop" }, { "capsule", "CoinGashaTop" },
            { "guild", "GuildTop" }, { "club", "GuildTop" },
            { "support", "CardSupportCardList" }, { "support_detail", "CardSupportCardDetail" },
            { "card", "CardIdolCardList" }, { "item", "ItemTop" }, { "story", "StoryMainPart" },
            { "exam", "Exam" }, { "produce_schedule", "Schedule" }
        };

        internal static readonly Dictionary<string, string> ScreenStateToAlias = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
        {
            { "HomeTop", "home" }, { "ShopTop", "shop" }, { "ShopJewel", "jewel" }, { "ShopList", "shop_list" },
            { "ExchangeItemSelect", "exchange" }, { "ExchangeItemList", "exchange" },
            { "ExchangeDailyList", "exchange_daily" }, { "PresentTop", "present" },
            { "MissionTop", "mission" }, { "WorkTop", "work" }, { "WorkSelect", "work" },
            { "ProduceTop", "produce" }, { "PvpRateTop", "pvp" }, { "GashaAnimation", "gasha" },
            { "CoinGashaTop", "coin_gasha" }, { "GuildTop", "guild" },
            { "CardSupportCardList", "support" }, { "CardSupportCardDetail", "support_detail" },
            { "CardIdolCardList", "card" }, { "ItemTop", "item" }, { "StoryMainPart", "story" },
            { "Exam", "exam" }, { "Schedule", "produce_schedule" }
        };

        internal static string ScreenGoto(string raw)
        {
            if (string.IsNullOrWhiteSpace(raw)) return "empty screen";
            if (GameReaders.DetectLoading()) return "BUSY: loading in progress";
            string name = raw.Trim();
            if (string.Equals(name, "home", StringComparison.OrdinalIgnoreCase) || string.Equals(name, "HomeTop", StringComparison.OrdinalIgnoreCase))
                return OpenHomeTab(Campus.OutGame.HomePageType.Home, "HomeTop");
            if (ScreenAliases.TryGetValue(name, out var mapped)) name = mapped;

            var prop = typeof(Campus.ScreenState).GetProperty(name, BindingFlags.Public | BindingFlags.Static | BindingFlags.IgnoreCase);
            if (prop == null) return "unknown screen: " + raw;
            string targetName = prop.Name;
            if (string.Equals(GameReaders.DetectScreenState(), targetName, StringComparison.OrdinalIgnoreCase))
                return "already on " + targetName;

            if (targetName == "ShopJewel") { Campus.OutGame.OutGameTransitionUtility.To(new Campus.OutGame.ShopJewelLinkData(), true); return "opened ShopJewel"; }
            if (targetName == "ShopList") { Campus.OutGame.OutGameTransitionUtility.To(new Campus.OutGame.ShopListLinkData(), true); return "opened ShopList"; }
            if (targetName == "GuildTop")
            {
                var link = Campus.Common.MenuButtonTypeExtensions.GetLinkData(Campus.Common.MenuButtonType.Guild);
                if (link != null) { Campus.OutGame.OutGameTransitionUtility.To(link, true); return "opened GuildTop"; }
            }
            if (prop.GetValue(null) is Campus.ScreenState state)
            {
                Campus.OutGame.OutGameTransitionUtility.To(state, true, false, null);
                return "opened " + targetName;
            }
            return "ScreenState null: " + targetName;
        }

        private static string OpenHomeTab(Campus.OutGame.HomePageType pageType, string label)
        {
            if (string.Equals(GameReaders.DetectScreenState(), "HomeTop", StringComparison.OrdinalIgnoreCase))
            {
                var homes = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.HomeTopScreenPresenter>();
                if (homes != null && homes.Length > 0 && homes[0]?._pageGroup != null)
                {
                    if (homes[0]._pageGroup.CurrentPageType == pageType) return "already on " + label;
                    homes[0]._pageGroup.OpenPage(pageType, true);
                    return "opened " + label;
                }
            }
            var link = new Campus.OutGame.HomeTopLinkData(pageType, null);
            if (Campus.OutGame.OutGameScenePresenter.HasInstance && Campus.OutGame.OutGameScenePresenter.Instance != null)
                Campus.OutGame.OutGameScenePresenter.Instance.BackToHome(link);
            else
                Campus.OutGame.OutGameTransitionUtility.To(link, true);
            return "opened " + label;
        }

        internal static GameObject FindTarget(string path)
        {
            if (string.IsNullOrEmpty(path)) return null;
            var canvases = UnityEngine.Object.FindObjectsOfType<Canvas>();
            if (canvases == null) return null;
            foreach (bool onlyActive in new[] { true, false })
            {
                foreach (var c in canvases)
                {
                    if (c == null) continue;
                    if (onlyActive && (!c.enabled || !c.gameObject.activeInHierarchy)) continue;
                    var hit = FindByName(c.transform, path, true, "", onlyActive)
                              ?? FindByName(c.transform, path, false, "", onlyActive);
                    if (hit != null) return hit;
                }
            }
            return null;
        }

        private static GameObject FindByName(Transform t, string query, bool exact, string parentPath, bool onlyActive)
        {
            if (t == null) return null;
            if (onlyActive && !t.gameObject.activeInHierarchy) return null;
            string name = t.name ?? "?";
            string path = parentPath.Length == 0 ? name : parentPath + "/" + name;
            if (query.IndexOf('/') >= 0)
            {
                if (path == query || path.EndsWith("/" + query, StringComparison.Ordinal)) return t.gameObject;
            }
            else if (name == query || (!exact && name.Contains(query)))
            {
                return t.gameObject;
            }
            for (int i = 0; i < t.childCount; i++)
            {
                var hit = FindByName(t.GetChild(i), query, exact, path, onlyActive);
                if (hit != null) return hit;
            }
            return null;
        }

        private static bool PointerClick(GameObject target)
        {
            var es = EventSystem.current;
            if (es == null || target == null) return false;
            var pos = new Vector2(Screen.width / 2f, Screen.height / 2f);
            var rt = target.GetComponent<RectTransform>();
            if (rt != null)
            {
                var canvas = target.GetComponentInParent<Canvas>();
                Camera cam = (canvas != null && canvas.renderMode != RenderMode.ScreenSpaceOverlay) ? canvas.worldCamera : null;
                pos = RectTransformUtility.WorldToScreenPoint(cam, rt.position);
            }
            var ped = new PointerEventData(es) { position = pos, button = PointerEventData.InputButton.Left, pointerId = -1, clickCount = 1 };
            bool d = ExecuteEvents.ExecuteHierarchy<IPointerDownHandler>(target, ped, ExecuteEvents.pointerDownHandler);
            bool u = ExecuteEvents.ExecuteHierarchy<IPointerUpHandler>(target, ped, ExecuteEvents.pointerUpHandler);
            bool c = ExecuteEvents.ExecuteHierarchy<IPointerClickHandler>(target, ped, ExecuteEvents.pointerClickHandler);
            return d || u || c;
        }

        internal static string TapByPath(string path)
        {
            var t = FindTarget(path);
            if (t == null) return "not found: " + path;
            if (!t.activeInHierarchy) return "inactive: " + path;
            if (PresenterUtil.IsBlockedByOverlay(t.transform, out var blocker)) return "blocked: " + blocker;
            PointerClick(t);
            return "tapped " + t.name;
        }

        internal static string ClickByPath(string path)
        {
            var t = FindTarget(path);
            if (t == null) return "not found: " + path;
            if (!t.activeInHierarchy) return "inactive: " + path;
            if (PresenterUtil.IsBlockedByOverlay(t.transform, out var blocker)) return "blocked: " + blocker;
            if (PointerClick(t)) return "clicked " + t.name;
            var cb = t.GetComponent<Campus.Common.CampusButton>() ?? t.GetComponentInParent<Campus.Common.CampusButton>();
            if (cb != null && PresenterUtil.InvokeCampusButton(cb, out var detail)) return "clicked via " + detail;
            var btn = t.GetComponent<Button>() ?? t.GetComponentInParent<Button>();
            if (btn != null && btn.interactable) { btn.onClick.Invoke(); return "clicked uGUI " + t.name; }
            return "no clickable handler on " + t.name;
        }

        internal static string InvokeButtonCallback(string path)
        {
            var t = FindTarget(path);
            if (t == null) return "not found: " + path;
            if (!t.activeInHierarchy) return "inactive: " + path;
            if (PresenterUtil.IsBlockedByOverlay(t.transform, out var blocker)) return "blocked: " + blocker;
            var cb = t.GetComponent<Campus.Common.CampusButton>() ?? t.GetComponentInChildren<Campus.Common.CampusButton>();
            if (cb != null && PresenterUtil.InvokeCampusButton(cb, out var detail)) return "invoked " + detail;
            var btn = t.GetComponent<Button>() ?? t.GetComponentInChildren<Button>();
            if (btn != null && btn.interactable) { btn.onClick.Invoke(); return "invoked uGUI onClick on " + t.name; }
            return "no wired callback on " + t.name;
        }
        internal static string TapAt(float x, float y)
        {
            var es = EventSystem.current;
            if (es == null || x < 0 || y < 0) return "invalid coordinates or EventSystem null";
            var ped = new PointerEventData(es) { position = new Vector2(x, y), button = PointerEventData.InputButton.Left, pointerId = -1, clickCount = 1 };
            var results = new Il2CppSystem.Collections.Generic.List<RaycastResult>();
            es.RaycastAll(ped, results);
            if (results.Count == 0) return "no UI hit";
            var hit = results[0].gameObject;
            ExecuteEvents.ExecuteHierarchy<IPointerDownHandler>(hit, ped, ExecuteEvents.pointerDownHandler);
            ExecuteEvents.ExecuteHierarchy<IPointerUpHandler>(hit, ped, ExecuteEvents.pointerUpHandler);
            ExecuteEvents.ExecuteHierarchy<IPointerClickHandler>(hit, ped, ExecuteEvents.pointerClickHandler);
            return "tapped " + hit.name;
        }

        internal static string SheetConfirm()
        {
            PresenterUtil.DismissLoading();
            var layers = UnityEngine.Object.FindObjectsOfType<Campus.Common.ScreenLayerPresenterBase>();
            if (layers != null)
            {
                for (int i = 0; i < layers.Length; i++)
                {
                    if (layers[i] == null || !layers[i].gameObject.activeInHierarchy) continue;
                    if (PresenterUtil.GetIl2CppTypeName(layers[i]).IndexOf("SheetPresenter", StringComparison.Ordinal) < 0) continue;
                    if (PresenterUtil.ClickSheetExecute(layers[i], out var detail)) return "sheet_confirmed: " + detail;
                }
            }
            return "NO_ACTIVE_SHEET";
        }

        internal static string SheetClose()
        {
            PresenterUtil.DismissLoading();
            var layers = UnityEngine.Object.FindObjectsOfType<Campus.Common.ScreenLayerPresenterBase>();
            if (layers != null)
            {
                for (int i = 0; i < layers.Length; i++)
                {
                    if (layers[i] == null || !layers[i].gameObject.activeInHierarchy) continue;
                    string tn = PresenterUtil.GetIl2CppTypeName(layers[i]);
                    if (tn.IndexOf("SheetPresenter", StringComparison.Ordinal) < 0) continue;
                    if (PresenterUtil.ClickSheetCancel(layers[i], out var detail)) return "sheet_closed: " + detail;
                    if (PresenterUtil.ClickSheetExecute(layers[i], out var detail2)) return "sheet_closed: " + detail2;
                }
            }
            return "NO_ACTIVE_SHEET";
        }

        internal static string DailyCollectMoney()
        {
            PresenterUtil.DismissLoading();
            var homes = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.HomeTopScreenPresenter>();
            if (homes != null)
            {
                for (int i = 0; i < homes.Length; i++)
                {
                    if (homes[i] != null && homes[i].gameObject.activeInHierarchy &&
                        PresenterUtil.TryInvoke(homes[i], "ReceiveMoneyAsync", out _, PresenterUtil.GetCt(homes[i])))
                        return "collected: HomeTopScreenPresenter.ReceiveMoneyAsync";
                }
            }
            return InvokeButtonCallback("MoneyButton");
        }

        internal static string WorkSelect(string workRaw)
        {
            var wt = (!string.IsNullOrEmpty(workRaw) && workRaw.IndexOf("stream", StringComparison.OrdinalIgnoreCase) >= 0)
                ? Campus.Common.Proto.Client.Enums.WorkType.LiveStreaming
                : Campus.Common.Proto.Client.Enums.WorkType.MiniLive;
            var tops = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.WorkTopScreenPresenter>();
            if (tops != null)
            {
                for (int i = 0; i < tops.Length; i++)
                {
                    if (tops[i] != null && tops[i].gameObject.activeInHierarchy &&
                        PresenterUtil.TryInvoke(tops[i], "SelectWork", out var err, wt))
                        return "work_selected: " + wt;
                }
            }
            return "WORK_SHEET_NOT_OPEN";
        }

        internal static string WorkStart(int durationIndex, string preferredCharacter = "")
        {
            var selects = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.WorkSelectScreenPresenter>();
            if (selects != null)
            {
                for (int i = 0; i < selects.Length; i++)
                {
                    if (selects[i] == null || !selects[i].gameObject.activeInHierarchy) continue;

                    string chosenCharId = "";
                    string chosenCharName = "";
                    bool chosenFine = false;
                    int chosenMinutes = 0;

                    try
                    {
                        var model = selects[i]._model;
                        if (model != null)
                        {
                            // 1. Select character from WorkCharacterSelectListPresenter.ItemModels:
                            //    preferred character if available; otherwise prioritize IsFine (絶好調)
                            var charModels = selects[i]._characterList?.ItemModels;
                            if (charModels != null)
                            {
                                string pref = (preferredCharacter ?? "").Trim();
                                if (string.Equals(pref, "auto", StringComparison.OrdinalIgnoreCase)) pref = "";

                                Campus.OutGame.Work.WorkCharacterSelectListItemModel prefHit = null;
                                Campus.OutGame.Work.WorkCharacterSelectListItemModel fineHit = null;
                                Campus.OutGame.Work.WorkCharacterSelectListItemModel firstAvail = null;

                                for (int c = 0; c < 64; c++)
                                {
                                    Campus.OutGame.Work.WorkCharacterSelectListItemModel cm;
                                    try { cm = charModels[c]; } catch { break; }
                                    if (cm == null) break;
                                    if (cm.IsWorking) continue;

                                    string cid = cm.Character?.Id ?? "";
                                    string cname = cm.Character?.Name ?? "";
                                    if (firstAvail == null) firstAvail = cm;
                                    if (cm.IsFine && fineHit == null) fineHit = cm;

                                    if (!string.IsNullOrEmpty(pref) && prefHit == null)
                                    {
                                        if (string.Equals(cid, pref, StringComparison.OrdinalIgnoreCase)
                                            || string.Equals(cname, pref, StringComparison.OrdinalIgnoreCase)
                                            || (!string.IsNullOrEmpty(cname) && cname.IndexOf(pref, StringComparison.OrdinalIgnoreCase) >= 0)
                                            || (!string.IsNullOrEmpty(cid) && cid.IndexOf(pref, StringComparison.OrdinalIgnoreCase) >= 0))
                                        {
                                            prefHit = cm;
                                        }
                                    }
                                }

                                var pick = prefHit ?? fineHit ?? firstAvail;
                                if (pick?.Character != null && !string.IsNullOrEmpty(pick.Character.Id))
                                {
                                    chosenCharId = pick.Character.Id;
                                    chosenCharName = pick.Character.Name ?? chosenCharId;
                                    chosenFine = pick.IsFine;
                                    model.SetCharacter(chosenCharId);
                                }
                            }

                            // 2. Select work duration if requested (0=4h, 1=8h, 2=12h)
                            if (durationIndex >= 0)
                            {
                                var times = model.WorkTimes;
                                if (times != null)
                                {
                                    try
                                    {
                                        var tm = times[durationIndex];
                                        if (tm != null && tm.DurationMinutes > 0)
                                            chosenMinutes = tm.DurationMinutes;
                                    }
                                    catch { }
                                }
                                if (chosenMinutes <= 0)
                                {
                                    int[] fallbackMins = { 240, 480, 720 };
                                    if (durationIndex < fallbackMins.Length) chosenMinutes = fallbackMins[durationIndex];
                                }
                                if (chosenMinutes > 0)
                                {
                                    model.SetWorkTime(new Il2CppSystem.Nullable<int>(chosenMinutes));
                                }
                            }
                        }
                    }
                    catch { }

                    if (PresenterUtil.TryInvoke(selects[i], "WorkStartRequestAsync", out _, PresenterUtil.GetCt(selects[i])))
                        return $"work_started char={chosenCharId}({chosenCharName}) fine={chosenFine} mins={chosenMinutes}";
                }
            }
            return "WORK_SELECTION_NOT_OPEN";
        }

        internal static string GiftReceive(string giftId)
        {
            var presenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.PresentTopScreenPresenter>();
            if (presenters == null || presenters.Length == 0) return "PRESENT_NOT_OPEN";
            var p = presenters[0];
            if (string.IsNullOrEmpty(giftId))
            {
                p.ReceiveAllGiftAsync(PresenterUtil.GetCt(p));
                return "gift receive all requested";
            }
            var gifts = p._model?.UserGifts;
            if (gifts != null)
            {
                for (int i = 0; i < p._model.UserGiftTotalCount; i++)
                {
                    var g = gifts[i];
                    if (g != null && g.UserGiftId == giftId)
                    {
                        p.ReceiveSingleGiftAsync(giftId, g.LimitTime, PresenterUtil.GetCt(p));
                        return "gift receive single: " + giftId;
                    }
                }
            }
            return "GIFT_NOT_FOUND";
        }

        internal static string MissionReceive()
        {
            var views = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.MissionTopScreenView>();
            if (views != null)
            {
                for (int i = 0; i < views.Length; i++)
                {
                    if (views[i] != null && views[i].gameObject.activeInHierarchy &&
                        PresenterUtil.InvokeCampusButton(views[i].ReceiveAllButton, out var detail))
                        return "mission_receive: " + detail;
                }
            }
            return "MISSION_RECEIVE_NOT_FOUND";
        }

        internal static string ShopEnter(string target)
        {
            if (string.Equals(target, "jewel", StringComparison.OrdinalIgnoreCase)) return ScreenGoto("jewel");
            if (string.Equals(target, "list", StringComparison.OrdinalIgnoreCase) || string.Equals(target, "pack", StringComparison.OrdinalIgnoreCase)) return ScreenGoto("shop_list");
            return ScreenGoto("shop");
        }

        internal static string ShopBuyItem(string itemId, string name, bool freeOnly)
        {
            // 1. Check active ShopListScreenPresenter (パック購入 / weekly & daily free packs)
            var listPresenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ShopListScreenPresenter>();
            if (listPresenters != null)
            {
                for (int pi = 0; pi < listPresenters.Length; pi++)
                {
                    var lp = listPresenters[pi];
                    if (lp == null || !lp.gameObject.activeInHierarchy || lp._premiumProductGridList?.ItemModels == null) continue;
                    var models = lp._premiumProductGridList.ItemModels;
                    for (int i = 0; i < 200; i++)
                    {
                        Campus.OutGame.ShopProductMenuListItemModel m;
                        try { m = models[i]; } catch { break; }
                        if (m?.ShopItem == null) break;
                        if (freeOnly && (!m.ShopItem.IsFree || m.ShopItem.Price > 0 || m.ShopItem.TotalJewelQuantity > 0 || m.ShopItem.PaidOnlyJewelQuantity > 0 || m.ShopItem.ConsumptionResourceQuantity > 0)) continue;
                        if (m.IsSoldOut || !m.IsUnlocked) continue;
                        if ((!string.IsNullOrEmpty(itemId) && m.ShopItem.Id == itemId) ||
                            (!string.IsNullOrEmpty(name) && (m.ShopItem.Name ?? "").Contains(name)))
                        {
                            if (PresenterUtil.TryInvoke(lp, "ShopProductPurchaseAsync", out var err, m.ShopItem, m.IsSoldOut, PresenterUtil.GetCt(lp)))
                                return "purchase_requested: " + m.ShopItem.Name;
                            return "shop_buy_item failed: " + err;
                        }
                    }
                }
            }

            // 2. Fallback: active ShopJewelScreenPresenter (ジュエル購入)
            var jewelPresenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ShopJewelScreenPresenter>();
            if (jewelPresenters != null)
            {
                for (int pi = 0; pi < jewelPresenters.Length; pi++)
                {
                    var jp = jewelPresenters[pi];
                    if (jp == null || !jp.gameObject.activeInHierarchy || jp._jewelProductGridList?.ItemModels == null) continue;
                    var models = jp._jewelProductGridList.ItemModels;
                    for (int i = 0; i < 200; i++)
                    {
                        Campus.OutGame.ShopProductMenuListItemModel m;
                        try { m = models[i]; } catch { break; }
                        if (m?.ShopItem == null) break;
                        if (freeOnly && (!m.ShopItem.IsFree || m.ShopItem.Price > 0 || m.ShopItem.TotalJewelQuantity > 0 || m.ShopItem.PaidOnlyJewelQuantity > 0 || m.ShopItem.ConsumptionResourceQuantity > 0)) continue;
                        if (m.IsSoldOut || !m.IsUnlocked) continue;
                        if ((!string.IsNullOrEmpty(itemId) && m.ShopItem.Id == itemId) ||
                            (!string.IsNullOrEmpty(name) && (m.ShopItem.Name ?? "").Contains(name)))
                        {
                            if (PresenterUtil.TryInvoke(jp, "ShopProductPurchaseAsync", out var err, m.ShopItem, m.IsSoldOut, PresenterUtil.GetCt(jp)))
                                return "purchase_requested: " + m.ShopItem.Name;
                            return "shop_buy_item failed: " + err;
                        }
                    }
                }
            }
            return "SHOP_ITEM_NOT_FOUND";
        }

        internal static string ExchangeEnter(string type, string exchangeId) => ScreenGoto(type == "daily" ? "exchange_daily" : "exchange");

        internal static string ExchangeBuy(string itemId, string name)
        {
            var tabPages = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.ExchangeTabPagePresenter>();
            if (tabPages != null)
            {
                for (int pi = 0; pi < tabPages.Length; pi++)
                {
                    var tp = tabPages[pi];
                    if (tp == null || !tp.gameObject.activeInHierarchy || tp._itemModels == null) continue;
                    for (int mi = 0; mi < 200; mi++)
                    {
                        Campus.OutGame.ExchangeProductMenuListItemModel m;
                        try { m = tp._itemModels[mi]; } catch { break; }
                        if (m?.ExchangeItem == null) break;
                        bool match = (!string.IsNullOrEmpty(itemId) && m.ExchangeItem.Id == itemId)
                            || (!string.IsNullOrEmpty(name) && (m.ExchangeItem.Name ?? "").Contains(name));
                        if (!match) continue;
                        if (m.ExchangeItem.ExchangeLimit > 0 && m.ExchangeItem.ExchangedCount >= m.ExchangeItem.ExchangeLimit)
                            return "LIMIT_REACHED: " + m.ExchangeItem.Name;
                        var cb = tp.onItemClickedCallback;
                        if (cb != null)
                        {
                            cb.Invoke(m);
                            return "exchange_requested: " + m.ExchangeItem.Name;
                        }
                    }
                }
            }
            return "EXCHANGE_BUY_NOT_AVAILABLE";
        }

        internal static string PvpEnter() => ScreenGoto("pvp");

        internal static string PvpAutoSet()
        {
            var edits = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.PvpRateUnitEditScreenPresenter>();
            if (edits == null || edits.Length == 0)
            {
                Campus.OutGame.OutGameTransitionUtility.To(Campus.ScreenState.PvpRateUnitEdit, true, false, null);
                return "opened PvpRateUnitEdit";
            }
            return InvokeButtonCallback("AutoButton");
        }

        internal static string PvpChallenge(string rival)
        {
            string path = rival == "high" ? "Rivals/PvpRateRivalInfo"
                : rival == "middle" ? "Rivals/PvpRateRivalInfo (1)"
                : "Rivals/PvpRateRivalInfo (2)";
            return InvokeButtonCallback(path);
        }

        internal static string ClubEnter() => ScreenGoto("guild");

        internal static string ClubReceive()
        {
            var presenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.GuildTopScreenPresenter>();
            if (presenters != null && presenters.Length > 0)
            {
                presenters[0].ReceiveDonationAndOpenSheetAsync(PresenterUtil.GetCt(presenters[0]));
                return "club_receive requested";
            }
            return "GUILD_NOT_OPEN";
        }

        internal static string ClubRequest()
        {
            var presenters = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.GuildTopScreenPresenter>();
            if (presenters != null && presenters.Length > 0)
            {
                presenters[0].RequestDonationAsync(PresenterUtil.GetCt(presenters[0]));
                return "club_request requested";
            }
            return "GUILD_NOT_OPEN";
        }

        internal static (string id, string name) ResolveResourceIdName(Campus.Common.Data.IResourceData res)
        {
            if (res == null) return ("", "");
            try
            {
                var gdi = res.TryCast<Campus.Common.Proto.Client.Master.GuildDonationItem>();
                if (gdi != null)
                {
                    var it = gdi.GetItem();
                    return (gdi.ItemId ?? it?.Id ?? "", it?.Name ?? gdi.NameCache ?? gdi.ItemId ?? "");
                }
            }
            catch { }
            string rid = PresenterUtil.Member(res, "ResourceId")?.ToString()
                ?? PresenterUtil.Member(res, "ItemId")?.ToString()
                ?? PresenterUtil.Member(res, "Id")?.ToString()
                ?? "";
            string rname = PresenterUtil.Member(res, "Name")?.ToString()
                ?? PresenterUtil.Member(res, "NameCache")?.ToString()
                ?? "";
            if (string.IsNullOrEmpty(rname) && !string.IsNullOrEmpty(rid))
            {
                try
                {
                    var allDon = Campus.Common.Master.MasterManager.GuildDonationItemMaster?.GetAllWithSortByKey(Campus.Common.Master.GuildDonationItemSortType.ItemId_Asc);
                    if (allDon != null)
                    {
                        for (int k = 0; k < allDon.Count && k < 64; k++)
                        {
                            var d = allDon[k];
                            if (d != null && string.Equals(d.ItemId, rid, StringComparison.OrdinalIgnoreCase))
                            {
                                rname = d.GetItem()?.Name ?? d.NameCache ?? rid;
                                break;
                            }
                        }
                    }
                }
                catch { }
            }
            return (rid, string.IsNullOrEmpty(rname) ? rid : rname);
        }

        internal static string ClubSelectItem(string itemId, string name, int index)
        {
            var overlays = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.GuildRequestItemSelectOverlayPresenter>();
            if (overlays == null || overlays.Length == 0) return "CLUB_PICKER_NOT_OPEN";
            Campus.OutGame.GuildRequestItemSelectOverlayPresenter active = null;
            for (int i = 0; i < overlays.Length; i++)
            {
                if (overlays[i] != null && overlays[i].gameObject.activeInHierarchy)
                {
                    active = overlays[i];
                    break;
                }
            }
            if (active == null) return "CLUB_PICKER_NOT_OPEN";

            var itemModels = active._list?.ItemModels;
            if (itemModels == null) return "CLUB_PICKER_EMPTY";

            int matched = -1;
            string matchedName = "";
            string matchedId = "";
            string wantId = (itemId ?? "").Trim();
            string wantName = (name ?? "").Trim();

            for (int i = 0; i < 64; i++)
            {
                Campus.OutGame.GuildRequestItemListItemModel entry;
                try { entry = itemModels[i]; } catch { break; }
                if (entry == null) break;
                var (eid, ename) = ResolveResourceIdName(entry.Item);

                bool hit = false;
                if (index >= 0 && i == index) hit = true;
                else if (!string.IsNullOrEmpty(wantId) && string.Equals(eid, wantId, StringComparison.OrdinalIgnoreCase)) hit = true;
                else if (!string.IsNullOrEmpty(wantName) &&
                    (string.Equals(ename, wantName, StringComparison.OrdinalIgnoreCase)
                     || (!string.IsNullOrEmpty(ename) && ename.IndexOf(wantName, StringComparison.OrdinalIgnoreCase) >= 0)
                     || (!string.IsNullOrEmpty(eid) && eid.IndexOf(wantName, StringComparison.OrdinalIgnoreCase) >= 0))) hit = true;

                if (hit)
                {
                    matched = i;
                    matchedId = eid;
                    matchedName = ename;
                    break;
                }
            }

            if (matched < 0) return $"CLUB_ITEM_NOT_FOUND(id={wantId},name={wantName},idx={index})";
            try
            {
                active.SelectIndex(matched);
                return $"club_item_selected idx={matched} id={matchedId} name={matchedName}";
            }
            catch (Exception e)
            {
                return "CLUB_SELECT_FAILED: " + e.Message;
            }
        }

        internal static string ClubDonate()
        {
            var dps = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.GuildTopScreenDonationPresenter>();
            if (dps != null && dps.Length > 0)
            {
                var dm = PresenterUtil.ReadModel<Campus.OutGame.GuildTopScreenDonationModel>(dps[0]);
                var cur = PresenterUtil.ReactiveValue(PresenterUtil.Member(dm, "CurrentDonation"));
                if (cur != null)
                {
                    dps[0].DonateAsync(PresenterUtil.GetCt(dps[0]));
                    try { dm?.MoveNextRequest(); } catch { }
                    return "club_donate requested";
                }
            }
            return "NO_DONATABLE";
        }

        internal static string CapsuleEnter() => ScreenGoto("coin_gasha");

        internal static string CapsuleDraw(string kind)
        {
            if (string.IsNullOrWhiteSpace(kind)) return "invalid kind";
            var screen = UnityEngine.Object.FindObjectOfType<Campus.OutGame.CoinGashaTopScreenPresenter>();
            if (screen == null) return "CAPSULE_NOT_OPEN";
            foreach (var machine in GameReaders.CapsuleMachines(screen, kind.Trim()))
            {
                if (machine.item.IsLock) return "CAPSULE_LOCKED";
                if (machine.coinBalance < machine.drawCost) return "CAPSULE_INSUFFICIENT_COINS";
                if (machine.item.GashaButtonInfo?.TryCast<Campus.Common.Data.IGashaButtonInfo>()?.IsDrawable != true)
                    return "CAPSULE_NOT_DRAWABLE";
                screen.OnDrawButtonClicked(machine.item);
                return "capsule_draw opened: " + machine.kind;
            }
            return "CAPSULE_NOT_FOUND";
        }

        internal static string SupportEnter() => ScreenGoto("support");

        internal static string SupportUpgrade()
        {
            var details = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.CardSupportCardDetailScreenPresenter>();
            if (details != null && details.Length > 0)
                return InvokeButtonCallback("EnhanceButton");

            var all = Campus.Common.User.UserDataManager.UserSupportCardList?.GetAll();
            Campus.Common.Proto.Client.Transaction.UserSupportCard best = null;
            int bestLv = int.MaxValue;
            if (all != null)
            {
                foreach (var c in all)
                {
                    if (c == null) continue;
                    if (c.LevelLimit > 0 && c.Level >= c.LevelLimit) continue;
                    if (c.Level < bestLv) { bestLv = c.Level; best = c; }
                }
            }
            if (best == null) return "NOTHING_TO_UPGRADE";
            var lists = UnityEngine.Object.FindObjectsOfType<Campus.OutGame.CardSupportCardListScreenPresenter>();
            if (lists == null || lists.Length == 0) return "SUPPORT_LIST_NOT_OPEN";
            lists[0].MoveCardDetailScreen(best.SupportCardId);
            return "opened support detail: " + best.SupportCardId;
        }
    }
}
