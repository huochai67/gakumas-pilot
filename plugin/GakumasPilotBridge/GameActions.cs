using System;
using System.Collections.Generic;
using System.Reflection;
using System.Text.Json;
using Campus.Common;
using Campus.OutGame;
using static GakumasPilotBridge.ActionResult;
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

        internal static ActionResult ScreenGoto(string raw)
        {
            if (string.IsNullOrWhiteSpace(raw)) return Unavailable("empty screen");
            if (GameReaders.DetectLoading()) return Unavailable("BUSY: loading in progress");
            string name = raw.Trim();
            if (string.Equals(name, "home", StringComparison.OrdinalIgnoreCase) || string.Equals(name, "HomeTop", StringComparison.OrdinalIgnoreCase))
                return OpenHomeTab(Campus.OutGame.HomePageType.Home, "HomeTop");
            if (ScreenAliases.TryGetValue(name, out var mapped)) name = mapped;

            var prop = typeof(Campus.ScreenState).GetProperty(name, BindingFlags.Public | BindingFlags.Static | BindingFlags.IgnoreCase);
            if (prop == null) return Unavailable("unknown screen: " + raw);
            string targetName = prop.Name;
            if (string.Equals(GameReaders.DetectScreenState(), targetName, StringComparison.OrdinalIgnoreCase))
                return Completed("already on " + targetName);

            if (targetName == "ShopJewel") { OutGameTransitionUtility.To(new ShopJewelLinkData(), true); return Requested("opened ShopJewel"); }
            if (targetName == "TowerTop") { OutGameTransitionUtility.To(new TowerLinkData(null), true); return Requested("opened TowerTop"); }
            if (targetName == "ShopList") { OutGameTransitionUtility.To(new ShopListLinkData(), true); return Requested("opened ShopList"); }
            if (targetName == "GuildTop")
            {
                var link = Campus.Common.MenuButtonTypeExtensions.GetLinkData(Campus.Common.MenuButtonType.Guild);
                if (link != null) { OutGameTransitionUtility.To(link, true); return Requested("opened GuildTop"); }
            }
            if (prop.GetValue(null) is Campus.ScreenState state)
            {
                Campus.OutGame.OutGameTransitionUtility.To(state, true, false, null);
                return Requested("opened " + targetName);
            }
            return Unavailable("ScreenState null: " + targetName);
        }

        private static ActionResult OpenHomeTab(Campus.OutGame.HomePageType pageType, string label)
        {
            var pages = GameReaders.TopScreen()?.TryCast<HomeTopScreenPresenter>()?._pageGroup;
            if (pages != null)
            {
                if (pages.CurrentPageType == pageType) return Completed("already on " + label);
                pages.OpenPage(pageType, true);
                return Requested("opened " + label);
            }
            var link = new Campus.OutGame.HomeTopLinkData(pageType, null);
            if (Campus.OutGame.OutGameScenePresenter.HasInstance && Campus.OutGame.OutGameScenePresenter.Instance != null)
                Campus.OutGame.OutGameScenePresenter.Instance.BackToHome(link);
            else
                Campus.OutGame.OutGameTransitionUtility.To(link, true);
            return Requested("opened " + label);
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

        private static bool CommerceSheet(string name) => name is nameof(ShopProductConfirmSheetPresenter)
            or nameof(ExchangeItemSheetPresenter) or nameof(ShopCommonConfirmSheetPresenter)
            or nameof(ShopProductPassConfirmSheetPresenter) or nameof(ExchangeConsumptionChangeSheetPresenter)
            or nameof(ExchangeItemListUpdateSheetPresenter) or nameof(ExchangeDailyDefaultMaxSettingConfirmSheetPresenter)
            or nameof(HomeGashaItemConfirmSheetPresenter) or nameof(ActionPointRecoveryItemConsumeSheetPresenter);

        private static ActionResult InputLayer(string expectedLayer, out ScreenLayerPresenterBase layer)
        {
            var top = ScreenLayerManager.Instance?.GetTopLayer();
            layer = top?.TryCast<ScreenLayerPresenterBase>();
            if (top != null && layer == null) return Blocked("unrecognized foreground layer");
            string actual = layer == null ? "(none)" : PresenterUtil.GetIl2CppTypeName(layer);
            if (CommerceSheet(actual)) return Blocked("use guarded sheet_confirm or sheet_close for " + actual);
            if (!string.IsNullOrEmpty(expectedLayer) && actual != expectedLayer) return Blocked("top layer changed: " + actual);
            if (layer != null && (layer.IsClosing || !layer.gameObject.activeInHierarchy)) return Unavailable("top layer not ready");
            return null;
        }

        private static bool PointerClick(GameObject target, PointerEventData ped = null)
        {
            if (ped == null)
            {
                var es = EventSystem.current;
                if (es == null) return false;
                var pos = new Vector2(Screen.width / 2f, Screen.height / 2f);
                var rt = target.GetComponent<RectTransform>();
                if (rt != null)
                {
                    var canvas = target.GetComponentInParent<Canvas>();
                    Camera cam = (canvas != null && canvas.renderMode != RenderMode.ScreenSpaceOverlay) ? canvas.worldCamera : null;
                    pos = RectTransformUtility.WorldToScreenPoint(cam, rt.position);
                }
                ped = new PointerEventData(es) { position = pos, button = PointerEventData.InputButton.Left, pointerId = -1, clickCount = 1 };
            }
            bool down = ExecuteEvents.ExecuteHierarchy<IPointerDownHandler>(target, ped, ExecuteEvents.pointerDownHandler);
            bool up = ExecuteEvents.ExecuteHierarchy<IPointerUpHandler>(target, ped, ExecuteEvents.pointerUpHandler);
            bool click = ExecuteEvents.ExecuteHierarchy<IPointerClickHandler>(target, ped, ExecuteEvents.pointerClickHandler);
            return down || up || click;
        }

        internal static ActionResult TapByPath(string path, string expectedLayer) =>
            PathInput(path, expectedLayer, tapOnly: true);

        internal static ActionResult ClickByPath(string path, string expectedLayer = "") =>
            PathInput(path, expectedLayer);

        internal static ActionResult InvokeButtonCallback(string path, string expectedLayer = "") =>
            PathInput(path, expectedLayer, callbackOnly: true);

        // The qualification paper has a separate end button. Its parent group
        // can disagree with the button's own input state. Resolve the live view
        // and deliver a pointer only to Unity's first receiver, never a callback.
        private static ActionResult CompleteQualification(GameObject target)
        {
            var page = GameReaders.TopScreen()?.TryCast<Campus.InGame.ProduceResultLastHifQualifyScreenPresenter>();
            var button = page?._view?.EndButton;
            var result = page?._model?.ResultEndData;
            var progress = Campus.Common.User.UserDataManager.UserProduceProgress;
            var memory = progress?.ResultSelectionMemory;
            if (button == null || button.gameObject != target || result == null || memory == null
                || progress.ProduceId != "produce-007" || memory.ProduceId != progress.ProduceId
                || string.IsNullOrEmpty(progress.IdolCardId) || result.IdolCardId != progress.IdolCardId
                || memory.IdolCardId != progress.IdolCardId || !result.IsAuditionWin)
                return Blocked("qualification result changed");
            if (GameReaders.DetectLoading() || ScreenLayerManager.Instance == null
                || ScreenLayerManager.Instance.GetTopLayer() != null)
                return Blocked("qualification result not foreground");
            if (!button.isActiveAndEnabled || !button.IsEnabled || button.IsDisabled)
                return Blocked("blocked: disabled " + target.name);
            if (!PresenterUtil.ResolveQualificationHit(button, out var receiver, out var point, out var blocker))
                return Blocked("blocked: " + blocker);
            var selectable = receiver.GetComponentInParent<Selectable>();
            if (selectable != null && (!selectable.isActiveAndEnabled || !selectable.IsInteractable()))
                return Blocked("blocked: disabled " + selectable.name);
            var pointer = new PointerEventData(EventSystem.current)
            {
                position = point, button = PointerEventData.InputButton.Left, pointerId = -1, clickCount = 1
            };
            return PointerClick(receiver, pointer)
                ? Requested("clicked qualification end button")
                : Unavailable("no pointer handler on qualification end button");
        }

        private static ActionResult PathInput(string path, string expectedLayer, bool tapOnly = false, bool callbackOnly = false)
        {
            var error = InputLayer(expectedLayer, out var layer);
            if (error != null) return error;
            // Common button names also exist on the covered screen. Never
            // search outside a requested overlay or use partial name matches,
            // except for ProduceDialogOverlay / ProduceCardDifferenceView receipts
            // which render on their own root Canvas above an overlay layer.
            bool rootReceiptPath = path.StartsWith("ProduceDialogOverlay/", StringComparison.Ordinal)
                || path.StartsWith("ProduceCardDifferenceView(Clone)/", StringComparison.Ordinal);
            var target = layer != null && !string.IsNullOrEmpty(expectedLayer) && !rootReceiptPath
                ? FindByName(layer.transform, path, true, "", true) : FindTarget(path);
            if (target == null) return Unavailable("not found: " + path);
            if (!target.activeInHierarchy) return Unavailable("inactive: " + path);
            if (!tapOnly && !callbackOnly && expectedLayer == "(none)" &&
                path == "ScreenHeaderFooterCanvas/ContentArea/PaperArea/BottomRoot/Button/ProduceCompleteButton")
                return CompleteQualification(target);
            if (PresenterUtil.IsBlockedByOverlay(target.transform, out var overlay)) return Blocked("blocked: " + overlay);
            string name = target.name;
            var campus = callbackOnly ? target.GetComponentInChildren<CampusButton>() : target.GetComponentInParent<CampusButton>();
            if (campus != null && (!campus.IsEnabled || campus.IsDisabled)) return Blocked("blocked: disabled " + name);
            var button = callbackOnly ? target.GetComponentInChildren<Button>() : target.GetComponentInParent<Button>();
            if (button != null && (!button.isActiveAndEnabled || !button.IsInteractable())) return Blocked("blocked: disabled " + name);
            if (!callbackOnly && PointerClick(target)) return Requested((tapOnly ? "tapped " : "clicked ") + name);

            string missing = (callbackOnly ? "no wired callback on " : "no clickable handler on ") + name;
            if (tapOnly) return Unavailable(missing);
            if (campus != null) return PresenterUtil.Press(campus, callbackOnly ? "invoked " : "clicked via ", missing);
            if (button == null) return Unavailable(missing);
            if (PresenterUtil.IsBlockedByOverlay(button.transform, out var blocker)) return Blocked("blocked: " + blocker);
            button.onClick.Invoke();
            return Requested((callbackOnly ? "invoked uGUI onClick on " : "clicked uGUI ") + name);
        }

        internal static ActionResult TapAt(float x, float y)
        {
            var es = EventSystem.current;
            if (es == null || x < 0 || y < 0) return Unavailable("invalid coordinates or EventSystem null");
            var ped = new PointerEventData(es) { position = new Vector2(x, y), button = PointerEventData.InputButton.Left, pointerId = -1, clickCount = 1 };
            var results = new Il2CppSystem.Collections.Generic.List<RaycastResult>();
            es.RaycastAll(ped, results);
            if (results.Count == 0 || results[0].gameObject == null) return Unavailable("no UI hit");
            var hit = results[0].gameObject;
            var error = InputLayer("", out _);
            if (error != null) return error;
            if (PresenterUtil.IsBlockedByOverlay(hit.transform, out var blocker)) return Blocked("blocked: " + blocker);
            string name = hit.name;
            return PointerClick(hit, ped) ? Requested("tapped " + name) : Unavailable("no clickable handler on " + name);
        }

        internal static ActionResult SheetAction(bool confirm, JsonElement p)
        {
            var sheet = ScreenLayerManager.Instance?.GetTopLayer()?.TryCast<ScreenLayerPresenterBase>();
            if (sheet == null) return Unavailable("NO_ACTIVE_SHEET");
            string actual = PresenterUtil.GetIl2CppTypeName(sheet);
            string expected = BridgeDispatch.Str(p, "expectedLayer");
            if (expected.Length > 0 && actual != expected) return Blocked("top layer changed: " + actual);
            // The request picker is an overlay, not a SheetView. Its Execute
            // opens a nested sheet; bind both inputs to the same live selection.
            if (confirm && (actual == nameof(GuildRequestItemSelectOverlayPresenter)
                || actual == nameof(GuildRequestItemConfirmSheetPresenter)))
            {
                if (expected != actual) return Blocked("club request requires expectedLayer");
                return ConfirmClubRequest(sheet, BridgeDispatch.Int(p, "pickerId"), BridgeDispatch.Str(p, "itemId"));
            }
            if (!actual.EndsWith("SheetPresenter", StringComparison.Ordinal) || !PresenterUtil.IsSheetReady(sheet))
                return Unavailable("NO_ACTIVE_SHEET");
            if (!confirm) return ExecuteSheet(sheet, false);
            if (actual == nameof(ActionPointRecoveryItemConsumeSheetPresenter))
                return Blocked("use ap_recover_item with a fresh item quote");
            if (actual == nameof(SimpleSheetPresenter)
                && GameReaders.TopScreen()?.TryCast<Campus.InGame.Exam.ExamScreenPresenter>()?.ExamType
                    == Campus.InGame.Exam.ExamType.Tower)
                return Blocked("tower exam requires a target-bound confirmation");

            // The caller may have been suspended while a different product,
            // price or quantity became active. Check the actual sheet in this frame.
            if (actual == nameof(HomeGashaItemConfirmSheetPresenter))
            {
                if (expected != actual) return Blocked("coin draw authorization required");
                return ConfirmCapsule(sheet.TryCast<HomeGashaItemConfirmSheetPresenter>(),
                    BridgeDispatch.Str(p, "kind"), BridgeDispatch.Int(p, "drawCount"), BridgeDispatch.Int(p, "drawCost"));
            }
            if (actual == nameof(ExchangeItemSheetPresenter))
            {
                var exchange = sheet.TryCast<ExchangeItemSheetPresenter>();
                if (expected != actual || exchange == null) return Blocked("exchange authorization required");
                return ShopBridge.ExchangeBuy(p, exchange);
            }
            if (actual == nameof(Campus.InGame.ScheduleIntervalRerollConfirmSheetPresenter))
            {
                var rerollSheet = sheet.TryCast<Campus.InGame.ScheduleIntervalRerollConfirmSheetPresenter>();
                var rerollModel = PresenterUtil.ReadModel<Campus.InGame.ScheduleIntervalRerollConfirmSheetModel>(rerollSheet);
                if (expected != actual || rerollModel == null)
                    return Blocked("interval reroll confirmation requires matching expectedLayer and model");
                bool hasExpectedPrice = p.ValueKind == JsonValueKind.Object
                    && p.TryGetProperty("expectedPrice", out var priceEl)
                    && priceEl.ValueKind != JsonValueKind.Null;
                bool hasExpectedPP = p.ValueKind == JsonValueKind.Object
                    && p.TryGetProperty("expectedPP", out var ppEl)
                    && ppEl.ValueKind != JsonValueKind.Null;
                if (hasExpectedPrice)
                {
                    int expPrice = BridgeDispatch.Int(p, "expectedPrice", -1);
                    if (expPrice < 0 || rerollModel.RerollPrice != expPrice)
                        return Blocked($"interval reroll price mismatch: expected={expPrice}, actual={rerollModel.RerollPrice}");
                }
                if (hasExpectedPP)
                {
                    int expPP = BridgeDispatch.Int(p, "expectedPP", -1);
                    if (expPP < 0 || rerollModel.ProducePoint != expPP)
                        return Blocked($"interval reroll PP mismatch: expected={expPP}, actual={rerollModel.ProducePoint}");
                }
                if (rerollModel.ProducePoint < rerollModel.RerollPrice)
                    return Blocked($"interval reroll insufficient PP: price={rerollModel.RerollPrice}, pp={rerollModel.ProducePoint}");
            }
            if (actual == nameof(Campus.InGame.ProduceStaminaRecoverSheetPresenter))
            {
                var staminaSheet = sheet.TryCast<Campus.InGame.ProduceStaminaRecoverSheetPresenter>();
                var staminaModel = staminaSheet?.Model ?? staminaSheet?._model;
                if (expected != actual || staminaSheet == null || staminaModel == null)
                    return Blocked("stamina recover confirmation requires matching expectedLayer and model");
                if (staminaSheet.IsDisableInteraction)
                    return Unavailable("stamina recover sheet interaction disabled");
                int maxCount = staminaModel.GetMaxStaminaRecoverCount();
                if (staminaModel.Stamina >= staminaModel.MaxStamina || maxCount <= 0)
                    return Blocked($"stamina recover unavailable: stamina={staminaModel.Stamina}/{staminaModel.MaxStamina}, maxCount={maxCount}");

                // Never trust the game's preset slider/count or stale quote: require explicit count, expectedPrice (unit), and expectedPP.
                if (p.ValueKind != JsonValueKind.Object
                    || !p.TryGetProperty("count", out var countEl)
                    || countEl.ValueKind != JsonValueKind.Number
                    || !countEl.TryGetInt32(out int wantCount))
                    return Blocked("stamina recover confirmation requires explicit integer count");
                if (wantCount < 1 || wantCount > maxCount)
                    return Blocked($"stamina recover count out of range: requested={wantCount}, max={maxCount}");

                if (!p.TryGetProperty("expectedPrice", out var priceEl)
                    || priceEl.ValueKind != JsonValueKind.Number
                    || !priceEl.TryGetInt32(out int expPrice)
                    || expPrice < 0)
                    return Blocked("stamina recover confirmation requires explicit expectedPrice");
                if (staminaModel.StaminaRecoverPrice != expPrice)
                    return Blocked($"stamina recover price mismatch: expected={expPrice}, actual={staminaModel.StaminaRecoverPrice}");

                if (!p.TryGetProperty("expectedPP", out var ppEl)
                    || ppEl.ValueKind != JsonValueKind.Number
                    || !ppEl.TryGetInt32(out int expPP)
                    || expPP < 0)
                    return Blocked("stamina recover confirmation requires explicit expectedPP");
                if (staminaModel.ProducePoint != expPP)
                    return Blocked($"stamina recover PP mismatch: expected={expPP}, actual={staminaModel.ProducePoint}");

                var staminaView = staminaSheet._view;
                var slider = staminaView?.CountSlider;
                bool sliderActive = slider != null && slider.gameObject.activeInHierarchy;
                int curCount = staminaModel._currentStaminaRecoverCount?.Value ?? staminaModel.CurrentStaminaRecoverCount?.Value ?? 0;
                if (sliderActive)
                {
                    if (slider.Model == null || wantCount < slider.Model.MinCount || wantCount > slider.Model.MaxCount)
                        return Blocked($"stamina recover slider count out of range: requested={wantCount}, min={slider.Model?.MinCount}, max={slider.Model?.MaxCount}");
                    var curSliderProp = slider.Model._count;
                    int curSlider = curSliderProp != null ? curSliderProp.Value : (slider.Model.Count?.Value ?? -1);
                    if (curCount != wantCount || curSlider != wantCount)
                        slider.SetCount(wantCount);
                }
                else if (curCount != wantCount)
                {
                    staminaModel.SetCurrentStaminaRecoverCount(wantCount);
                }

                // Re-verify the sheet remained foreground and both bound model and slider match wantCount.
                if (ScreenLayerManager.Instance?.GetTopLayer()?.TryCast<Campus.InGame.ProduceStaminaRecoverSheetPresenter>()?.Pointer != staminaSheet.Pointer
                    || staminaSheet.IsDisableInteraction)
                    return Blocked("stamina recover sheet changed while setting count");
                int modelCount = staminaModel._currentStaminaRecoverCount?.Value ?? staminaModel.CurrentStaminaRecoverCount?.Value ?? 0;
                if (modelCount != wantCount)
                    return Blocked($"stamina recover count mismatch: expected={wantCount}, model={modelCount}");
                if (sliderActive)
                {
                    var sliderProp = slider.Model?._count;
                    int sliderCount = sliderProp != null ? sliderProp.Value : (slider.Model?.Count?.Value ?? -1);
                    if (sliderCount != wantCount)
                        return Blocked($"stamina recover slider mismatch: expected={wantCount}, slider={sliderCount}");
                }

                int totalCost = staminaModel.GetConsumeProducePoint(modelCount);
                if (totalCost < 0 || staminaModel.ProducePoint < totalCost)
                    return Blocked($"stamina recover insufficient PP: totalCost={totalCost}, pp={staminaModel.ProducePoint}");
                if (p.TryGetProperty("expectedTotalCost", out var totalCostEl) && totalCostEl.ValueKind != JsonValueKind.Null)
                {
                    if (totalCostEl.ValueKind != JsonValueKind.Number || !totalCostEl.TryGetInt32(out int expTotalCost) || expTotalCost != totalCost)
                        return Blocked($"stamina recover total cost mismatch: expected={totalCostEl}, actual={totalCost}");
                }
            }
            if (actual == nameof(ShopProductConfirmSheetPresenter))
            {
                if (expected != actual) return Blocked("free pack authorization required");
                var error = ShopBridge.CheckFreeSheet(sheet.TryCast<ShopProductConfirmSheetPresenter>(), BridgeDispatch.Str(p, "itemId"));
                if (error != null) return error;
            }
            else if (CommerceSheet(actual))
                return Blocked("unsupported purchase confirmation: " + actual);
            return ExecuteSheet(sheet, true);
        }

        internal static ActionResult ExecuteSheet(ScreenLayerPresenterBase sheet, bool confirm)
        {
            var view = PresenterUtil.GetSheetCommonView(sheet);
            // Cancel never falls back to Execute. Single-button result sheets
            // must be explicitly identified by the calling activity.
            return PresenterUtil.Press(confirm ? view?.ExecuteButton : view?.CancelButton,
                confirm ? "sheet_confirmed: " : "sheet_closed: ", "NO_ACTIVE_SHEET");
        }

        internal static ActionResult DailyCollectMoney()
        {
            var home = GameReaders.TopScreen()?.TryCast<HomeTopScreenPresenter>();
            if (home == null) return Unavailable("not found: MoneyButton");
            if (GameReaders.DetectLoading() || ScreenLayerManager.Instance?.HasActive != false)
                return Blocked("blocked: home busy or covered");
            home.ReceiveMoneyAsync(PresenterUtil.GetCt(home));
            return Requested("collected: HomeTopScreenPresenter.ReceiveMoneyAsync");
        }

        internal static ActionResult WorkSelect(string workRaw)
        {
            var top = GameReaders.TopScreen()?.TryCast<WorkTopScreenPresenter>();
            if (top == null) return Unavailable("WORK_SHEET_NOT_OPEN");
            var wt = (!string.IsNullOrEmpty(workRaw) && workRaw.IndexOf("stream", StringComparison.OrdinalIgnoreCase) >= 0)
                ? Campus.Common.Proto.Client.Enums.WorkType.LiveStreaming
                : Campus.Common.Proto.Client.Enums.WorkType.MiniLive;
            top.SelectWork(wt);
            return Requested("work_selected: " + wt);
        }

        internal static ActionResult WorkStart(int durationIndex, string preferredCharacter)
        {
            var screen = GameReaders.TopScreen()?.TryCast<WorkSelectScreenPresenter>();
            var model = screen?._model;
            var characters = screen?._characterList?.ItemModels;
            if (model == null || characters == null) return Unavailable("WORK_SELECTION_NOT_OPEN");
            string pref = (preferredCharacter ?? "").Trim();
            if (string.Equals(pref, "auto", StringComparison.OrdinalIgnoreCase)) pref = "";
            Campus.OutGame.Work.WorkCharacterSelectListItemModel pick = null;
            for (int i = 0, count = characters.Count; i < count; i++)
            {
                var candidate = characters[i];
                var character = candidate?.Character;
                if (character == null || string.IsNullOrEmpty(character.Id) || candidate.IsWorking) continue;
                if (pref.Length > 0 && (character.Id.Contains(pref, StringComparison.OrdinalIgnoreCase)
                    || (character.Name ?? "").Contains(pref, StringComparison.OrdinalIgnoreCase)))
                {
                    pick = candidate;
                    break;
                }
                if (pick == null || candidate.IsFine && !pick.IsFine) pick = candidate;
            }
            if (pick == null) return Unavailable("NO_AVAILABLE_CHARACTER");
            string id = pick.Character.Id;
            model.SetCharacter(id);
            if (durationIndex >= 0)
            {
                if (durationIndex > 2) return Blocked("invalid work duration");
                int minutes = model.WorkTimes?[durationIndex]?.DurationMinutes ?? 0;
                if (minutes <= 0) return Unavailable("work time unavailable");
                model.SetWorkTime(new Il2CppSystem.Nullable<int>(minutes));
                if (model.SelectTime?.DurationMinutes != minutes) return Blocked("work duration changed");
            }
            if (model.CurrentCharacterId?.Value != id) return Blocked("work character changed");
            int duration = model.SelectTime?.DurationMinutes ?? 0;
            if (duration <= 0) return Unavailable("work time unavailable");
            string message = $"work_started char={id}({pick.Character.Name}) fine={pick.IsFine} mins={duration}";
            screen.WorkStartRequestAsync(PresenterUtil.GetCt(screen));
            return Requested(message);
        }

        internal static ActionResult GiftReceive(string giftId)
        {
            var screen = GameReaders.TopScreen()?.TryCast<PresentTopScreenPresenter>();
            if (screen == null) return Unavailable("PRESENT_NOT_OPEN");
            if (string.IsNullOrEmpty(giftId))
            {
                screen.ReceiveAllGiftAsync(PresenterUtil.GetCt(screen));
                return Requested("gift receive all requested");
            }
            var gifts = screen._model?.UserGifts;
            if (gifts != null)
            {
                for (int i = 0; i < screen._model.UserGiftTotalCount; i++)
                {
                    var gift = gifts[i];
                    if (gift?.UserGiftId != giftId) continue;
                    screen.ReceiveSingleGiftAsync(giftId, gift.LimitTime, PresenterUtil.GetCt(screen));
                    return Requested("gift receive single: " + giftId);
                }
            }
            return Unavailable("GIFT_NOT_FOUND");
        }

        internal static ActionResult MissionReceive(string category)
        {
            var screen = GameReaders.TopScreen()?.TryCast<MissionTopScreenPresenter>();
            string active = GameReaders.MissionCategory(screen);
            if (string.IsNullOrEmpty(active)) return Unavailable("MISSION_RECEIVE_NOT_FOUND");
            if (category.Length > 0 && !string.Equals(active, category, StringComparison.OrdinalIgnoreCase))
                return Blocked("mission tab changed: " + active);
            return PresenterUtil.Press(screen._view?.ReceiveAllButton, "mission_receive: ", "MISSION_RECEIVE_NOT_FOUND");
        }

        internal static ActionResult ShopEnter(string target)
        {
            if (string.Equals(target, "jewel", StringComparison.OrdinalIgnoreCase)) return ScreenGoto("jewel");
            if (string.Equals(target, "list", StringComparison.OrdinalIgnoreCase) || string.Equals(target, "pack", StringComparison.OrdinalIgnoreCase)) return ScreenGoto("shop_list");
            return ScreenGoto("shop");
        }

        internal static ActionResult PvpAutoSet()
        {
            if (GameReaders.TopScreen()?.TryCast<PvpRateUnitEditScreenPresenter>() == null)
            {
                Campus.OutGame.OutGameTransitionUtility.To(Campus.ScreenState.PvpRateUnitEdit, true, false, null);
                return Requested("opened PvpRateUnitEdit");
            }
            return InvokeButtonCallback("AutoButton");
        }

        internal static ActionResult PvpChallenge(string rival, string lineupGuard)
        {
            var screen = GameReaders.TopScreen()?.TryCast<PvpRateTopScreenPresenter>();
            var model = screen?._model;
            var rows = model?.Rivals;
            var views = screen?._view?.RivalInfoViews;
            if (rows == null || views == null || GameReaders.DetectLoading() || ScreenLayerManager.Instance?.HasActive != false)
                return Unavailable("PVP_TOP_NOT_READY");

            // The presenter binds each view to an index in the current model, not a fixed hierarchy path.
            int count = PvpBridge.Count(rows);
            if (count != PvpBridge.Count(views)) return Blocked("contest rivals changed");
            int index = -1;
            for (int i = 0; i < count; i++)
            {
                if (rows[i]?.RivalType.ToString().ToLowerInvariant() != rival) continue;
                if (index >= 0) return Blocked("ambiguous contest rival");
                index = i;
            }
            if (index < 0 || !PvpBridge.MatchesLineup(model.CurrentUnit, rows[index], lineupGuard))
                return Blocked("contest lineup changed or unavailable");
            return PresenterUtil.Press(views[index]?.Button, "pvp_challenge: ", "PVP_RIVAL_UNAVAILABLE");
        }

        internal static ActionResult PvpStart(string rival, string lineupGuard)
        {
            var screen = GameReaders.TopScreen()?.TryCast<PvpRateBattleConfirmScreenPresenter>();
            var model = screen?._model;
            if (model == null || GameReaders.DetectLoading() || ScreenLayerManager.Instance?.HasActive != false)
                return Unavailable("PVP_CONFIRM_NOT_READY");
            var opponent = model.RivalUnit;
            if (string.IsNullOrEmpty(lineupGuard) || screen._isBattleStarting || model.IsBlocked || opponent == null
                || model.RivalType != opponent.RivalType || model.RivalType.ToString().ToLowerInvariant() != rival
                || !PvpBridge.MatchesLineup(model.OwnUnit, opponent, lineupGuard))
                return Blocked("contest confirmation changed or unavailable");
            return PresenterUtil.Press(screen._view?.BattleStartButton, "pvp_start: ", "PVP_START_UNAVAILABLE");
        }

        internal static ActionResult ClubReceive()
        {
            var guild = GameReaders.TopScreen()?.TryCast<GuildTopScreenPresenter>();
            if (guild == null) return Unavailable("GUILD_NOT_OPEN");
            guild.ReceiveDonationAndOpenSheetAsync(PresenterUtil.GetCt(guild));
            return Requested("club_receive requested");
        }

        internal static ActionResult ClubRequest()
        {
            var guild = GameReaders.TopScreen()?.TryCast<GuildTopScreenPresenter>();
            if (guild == null || GameReaders.DetectLoading() || ScreenLayerManager.Instance?.HasActive != false)
                return Unavailable("GUILD_NOT_OPEN");
            if (guild._model?.UserDonationRequestState?.Value != GuildTopScreenModel.UserDonationRequestStateType.CanRequest
                || guild._model.ReceivedDonationInfo != null)
                return Blocked("club request no longer available");
            guild.RequestDonationAsync(PresenterUtil.GetCt(guild));
            return Requested("club_request requested");
        }

        internal static bool ClubPickerReady(GuildRequestItemSelectOverlayPresenter picker)
        {
            var list = picker?._list;
            var button = picker?._view?.CommonView?.ExecuteButton;
            return picker != null && !picker.IsClosing && picker.Model?.IsExecuted == false
                && list != null && list.IsInitialized && !list._isDoingSetItemModels && list.ItemModels?.Count > 0
                && button != null && button.IsEnabled && !button.IsDisabled && !GameReaders.DetectLoading()
                && ProduceBridge.IsCanvasChainReady(button.transform)
                && !PresenterUtil.IsBlockedByOverlay(button.transform, out _);
        }

        private static ActionResult ConfirmClubRequest(ScreenLayerPresenterBase layer, int pickerId, string itemId)
        {
            var guild = GameReaders.TopScreen()?.TryCast<GuildTopScreenPresenter>();
            if (pickerId == 0 || string.IsNullOrEmpty(itemId) || GameReaders.DetectLoading()
                || guild?._model?.UserDonationRequestState?.Value != GuildTopScreenModel.UserDonationRequestStateType.CanRequest)
                return Blocked("club request target missing or changed");
            var sheet = layer.TryCast<GuildRequestItemConfirmSheetPresenter>();
            var picker = layer.TryCast<GuildRequestItemSelectOverlayPresenter>();
            if (sheet != null)
            {
                if (!PresenterUtil.IsSheetReady(sheet)) return Unavailable("club confirmation not ready");
                var layers = ScreenLayerManager.Instance._layers;
                for (int i = layers.Count - 1; i >= 0; i--)
                {
                    var candidate = layers[i]?.TryCast<GuildRequestItemSelectOverlayPresenter>();
                    if (candidate != null && candidate.GetInstanceID() == pickerId) { picker = candidate; break; }
                }
            }
            if (picker == null || picker.GetInstanceID() != pickerId || picker.IsClosing
                || !picker.gameObject.activeInHierarchy || picker.Model?.IsExecuted != false)
                return Blocked("club picker changed");
            var (selected, name) = ResolveResourceIdName(picker.Model.SelectedItem?.Value);
            if (selected != itemId) return Blocked("club request item changed");
            if (sheet != null)
            {
                if (string.IsNullOrEmpty(name) || sheet._view?._name?.text != name)
                    return Blocked("club request confirmation item changed");
                return ExecuteSheet(sheet, true);
            }
            if (!ClubPickerReady(picker)) return Unavailable("club picker not ready");
            return PresenterUtil.Press(picker._view.CommonView.ExecuteButton, "club request review: ", "club review unavailable");
        }

        internal static (string id, string name) ResolveResourceIdName(Campus.Common.Data.IResourceData res)
        {
            if (res == null) return ("", "");
            // The picker exposes IResourceData. Its interface wrapper does not
            // have an Id or Name property, even for ordinary item resources.
            var item = Campus.Common.Data.ResourceDataExtensions.Item(res);
            return (item?.Id ?? "", item?.Name ?? "");
        }

        internal static ActionResult ClubSelectItem(string itemId, string name, int index, int pickerId)
        {
            var active = ScreenLayerManager.Instance?.GetTopLayer()?.TryCast<GuildRequestItemSelectOverlayPresenter>();
            if (active == null || active.IsClosing || !active.gameObject.activeInHierarchy)
                return Unavailable("CLUB_PICKER_NOT_OPEN");
            if (pickerId != 0 && (active.GetInstanceID() != pickerId || !ClubPickerReady(active)))
                return Blocked("club picker changed or not ready");
            var itemModels = active._list?.ItemModels;
            if (itemModels == null) return Unavailable("CLUB_PICKER_EMPTY");

            int matched = -1;
            string matchedName = "";
            string matchedId = "";
            string wantId = (itemId ?? "").Trim();
            string wantName = (name ?? "").Trim();

            for (int i = 0, count = itemModels.Count; i < count; i++)
            {
                var entry = itemModels[i];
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

            if (matched < 0) return Unavailable($"CLUB_ITEM_NOT_FOUND(id={wantId},name={wantName},idx={index})");
            active.SelectIndex(matched);
            return Requested($"club_item_selected idx={matched} id={matchedId} name={matchedName}");
        }

        internal static ActionResult ClubDonate()
        {
            var donation = GameReaders.TopScreen()?.TryCast<GuildTopScreenPresenter>()?._donation;
            if (donation?._model?.CurrentDonation?.Value == null) return Unavailable("NO_DONATABLE");
            donation.DonateAsync(PresenterUtil.GetCt(donation));
            return Requested("club_donate requested");
        }

        internal static ActionResult CapsuleDraw(string kind)
        {
            if (string.IsNullOrWhiteSpace(kind)) return Unavailable("invalid kind");
            if (GameReaders.DetectLoading() || ScreenLayerManager.Instance?.HasActive != false)
                return Blocked("CAPSULE_COVERED");
            var screen = GameReaders.TopScreen()?.TryCast<CoinGashaTopScreenPresenter>();
            if (screen == null) return Unavailable("CAPSULE_NOT_OPEN");
            foreach (var machine in GameReaders.CapsuleMachines(screen, kind.Trim()))
            {
                if (machine.item.IsLock) return Blocked("CAPSULE_LOCKED");
                if (machine.coinBalance < machine.drawCost) return Blocked("CAPSULE_INSUFFICIENT_COINS");
                if (machine.maxDrawCount < 1)
                    return Blocked("CAPSULE_NOT_DRAWABLE");
                screen.OnDrawButtonClicked(machine.item);
                return Requested("capsule_draw opened: " + machine.kind);
            }
            return Unavailable("CAPSULE_NOT_FOUND");
        }

        private static ActionResult ConfirmCapsule(HomeGashaItemConfirmSheetPresenter sheet, string kind, int count, int cost)
        {
            // This sheet is also used by non-coin draws. Bind it to a standard
            // machine and its current item price before moving the slider.
            var model = sheet?.Model;
            var info = model?.GashaInfo?.TryCast<Campus.Common.Data.ICoinGashaInfo>();
            if (info == null || string.IsNullOrWhiteSpace(kind) || count < 1 || cost < 1 ||
                model.GashaButtonInfo?.TryCast<Campus.Common.Data.ICoinGashaButtonInfo>() == null ||
                model._quantityPerDraw != cost || model.MaxDrawableCount < count)
                return Blocked("CAPSULE_INVALID_QUOTE");

            var quote = Campus.Common.Data.ICoinGashaInfoExtensions.GetCoinGashaButton(info);
            if (quote?.ResourceType != Campus.Common.Proto.Client.Enums.ResourceType.Item ||
                model.Consumption?.ResourceType != quote.ResourceType ||
                Campus.Common.Data.ResourceDataExtensions.Item(model.Consumption)?.Id != quote.ResourceId)
                return Blocked("CAPSULE_CURRENCY_CHANGED");

            var screen = GameReaders.TopScreen()?.TryCast<CoinGashaTopScreenPresenter>();
            foreach (var machine in GameReaders.CapsuleMachines(screen, kind))
            {
                var button = machine.item.GashaButtonInfo?.TryCast<Campus.Common.Data.IGashaButtonInfo>();
                if (machine.item.IsLock || machine.maxDrawCount < count || button == null ||
                    machine.item.GashaInfo.CoinGashaButtonId != info.CoinGashaButtonId ||
                    model.GashaButtonInfo.Id != button.Id || machine.drawCost != cost ||
                    (long)cost * count > machine.coinBalance)
                    return Blocked("CAPSULE_TARGET_CHANGED");

                if (model.IsMultipleDrawMode)
                {
                    var slider = sheet._countSlider;
                    if (slider?.Model == null || count < slider.Model.MinCount || count > slider.Model.MaxCount)
                        return Blocked("CAPSULE_COUNT_OUT_OF_RANGE");
                    slider.SetCount(count);
                    if (slider.Model.Count?.Value != count) return Blocked("CAPSULE_SLIDER_MISMATCH");
                }
                if (model.CurrentDrawCount != count || model.IsResourceShortage || sheet.IsDisableInteraction)
                    return Blocked("CAPSULE_COUNT_MISMATCH");
                return ExecuteSheet(sheet, true);
            }
            return Unavailable("CAPSULE_NOT_FOUND");
        }

        internal static bool EnhanceReady(CardSupportCardDetailScreenPresenter detail)
        {
            var model = detail?._model;
            if (model == null || !model.IsShowEnhanceModule || model.IsAnimatingOverlay) return false;
            var enhance = detail._enhancePresenter;
            var button = enhance?.View?.ExecuteButton;
            return enhance?._model?.ActionInfo?.HasValue == true && button != null && button.gameObject.activeInHierarchy
                && !PresenterUtil.IsBlockedByOverlay(button.transform, out _);
        }

        internal static ActionResult SupportUpgrade(string cardId, int level, bool execute)
        {
            if (string.IsNullOrEmpty(cardId) || level < 1) return Blocked("cardId and level required");
            var card = Campus.Common.User.UserDataManager.UserSupportCardList?.FindById(cardId);
            if (card == null || card.LevelLimit <= level) return Unavailable("NOTHING_TO_UPGRADE");
            if (card.Level != level) return Blocked("support level changed");
            if (GameReaders.DetectLoading() || ScreenLayerManager.Instance?.HasActive != false)
                return Unavailable("support screen busy or covered");
            var top = GameReaders.TopScreen();
            var list = top?.TryCast<CardSupportCardListScreenPresenter>();
            if (list != null && !execute)
            {
                list.MoveCardDetailScreen(cardId);
                return Requested("opened support detail: " + cardId);
            }
            var detail = top?.TryCast<CardSupportCardDetailScreenPresenter>();
            var model = detail?._model;
            if (model == null) return Unavailable("SUPPORT_LIST_NOT_OPEN");
            var current = model.CurrentUserCard?.TryCast<Campus.Common.Data.IUserCardInfo>();
            if (current?.CardId != cardId || current.Level != level || model.IsPreview || !model.IsUnlockedEnhance)
                return Blocked("support detail changed or locked");
            if (!execute)
            {
                if (model.IsShowEnhanceModule) return Completed("enhancement already open");
                return PresenterUtil.Press(detail._view?.EnhanceButton, "invoked ", "EnhanceButton unavailable");
            }
            if (!EnhanceReady(detail)) return Unavailable("enhancement not ready");
            var enhance = detail._enhancePresenter;
            var action = enhance._model.ActionInfo.Value;
            var target = action?.UserCard?.TryCast<Campus.Common.Data.IUserCardInfo>();
            if (target?.CardId != cardId || target.Level != level || action.BeforeStep != level || action.AfterStep != level + 1
                || enhance._model.IsUseCommonResource || !action.IsExecutable() || !enhance.IsExecutable())
                return Blocked("expected one affordable support level without common resources");
            return PresenterUtil.Press(enhance.View.ExecuteButton, "support_upgrade: ", "enhancement unavailable");
        }
    }
}
