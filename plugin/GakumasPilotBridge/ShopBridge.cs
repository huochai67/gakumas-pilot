using System;
using System.Collections.Generic;
using System.Text.Json;
using Campus.Common;
using Campus.Common.Data;
using Campus.Common.Master;
using Campus.Common.Proto.Client.Enums;
using Campus.Common.User;
using Campus.OutGame;
using ExchangeInfo = Campus.Common.Proto.Client.Api.ExchangeInfo;
using ExchangeItem = Campus.Common.Proto.Client.Api.ExchangeItem;
using ShopItem = Campus.Common.Proto.Client.Master.ShopItem;
using ShopRows = Il2CppSystem.Collections.Generic.List<Campus.OutGame.ShopProductMenuListItemModel>;
using static GakumasPilotBridge.ActionResult;
using static GakumasPilotBridge.BridgeDispatch;

namespace GakumasPilotBridge
{
    // All three stages (quote, request, confirmation) resolve the foreground
    // model again. No Unity object, price or authorization survives an RPC.
    internal static class ShopBridge
    {
        private static bool CanOpen() => !GameReaders.DetectLoading() &&
            ScreenLayerManager.Instance?.HasActive == false && !GameReaders.GoNamedActive("ErrorSheet(Clone)");

        private static ShopRows ShopProducts(Qua.UI.ScreenPresenterBase screen, out string source)
        {
            var list = screen?.TryCast<ShopListScreenPresenter>()?._premiumProductGridList;
            if (list != null)
            {
                source = "ShopList";
                return list.IsInitialized && !list._isDoingSetItemModels ? list.ItemModels : null;
            }
            var jewels = screen?.TryCast<ShopJewelScreenPresenter>()?._jewelProductGridList;
            source = jewels == null ? "" : "ShopJewel";
            return jewels != null && jewels.IsInitialized && !jewels._isDoingSetItemModels ? jewels.ItemModels : null;
        }

        private static bool IsFree(ShopItem item) => item != null && item.IsFree && item.Price == 0
            && item.TotalJewelQuantity == 0 && item.PaidOnlyJewelQuantity == 0 && item.ConsumptionResourceQuantity == 0;

        internal static object ReadShopList()
        {
            var models = ShopProducts(GameReaders.TopScreen(), out string source);
            int count = models?.Count ?? 0;
            var items = new List<object>(count);
            for (int i = 0; i < count; i++)
            {
                var row = models[i];
                var item = row?.ShopItem;
                if (item == null) continue;
                items.Add(new
                {
                    id = item.Id ?? "", name = item.Name ?? "", isFree = IsFree(item),
                    price = Math.Max(Math.Max(item.Price, item.TotalJewelQuantity),
                        Math.Max(item.PaidOnlyJewelQuantity, item.ConsumptionResourceQuantity)),
                    jewelCost = item.TotalJewelQuantity + item.PaidOnlyJewelQuantity,
                    soldOut = row.IsSoldOut, unlocked = row.IsUnlocked, pending = row.IsPending,
                    purchasedCount = row.PurchasedCount, recommended = false
                });
            }
            return new { source, count = items.Count, items };
        }

        private static ActionResult ResolveFreeProduct(Qua.UI.ScreenPresenterBase screen, string itemId, string name, out ShopItem product)
        {
            product = null;
            var rows = ShopProducts(screen, out _);
            int count = rows?.Count ?? 0;
            for (int i = 0; i < count; i++)
            {
                var row = rows[i];
                var item = row?.ShopItem;
                if (item == null || string.IsNullOrEmpty(item.Id)) continue;
                if (!string.IsNullOrEmpty(itemId) ? item.Id != itemId :
                    string.IsNullOrEmpty(name) || !(item.Name ?? "").Contains(name)) continue;
                if (product != null) return Blocked("ambiguous shop item");
                if (!IsFree(item)) return Blocked("shop item is not free: " + item.Id);
                if (!row.IsUnlocked || row.IsSoldOut || row.IsPending) return Unavailable("SHOP_ITEM_NOT_FOUND");
                product = item;
            }
            return product == null ? Unavailable("SHOP_ITEM_NOT_FOUND") : null;
        }

        internal static ActionResult ShopBuyItem(string itemId, string name, bool freeOnly)
        {
            if (!freeOnly) return Blocked("only free shop packs are supported");
            if (!CanOpen()) return Blocked("shop is busy or covered");
            var screen = GameReaders.TopScreen();
            var error = ResolveFreeProduct(screen, itemId, name, out var product);
            if (error != null) return error;
            var list = screen.TryCast<ShopListScreenPresenter>();
            if (list != null) list.ShopProductPurchaseAsync(product, false, PresenterUtil.GetCt(list));
            else
            {
                var jewels = screen.TryCast<ShopJewelScreenPresenter>();
                jewels.ShopProductPurchaseAsync(product, false, PresenterUtil.GetCt(jewels));
            }
            return Requested("purchase_requested: " + product.Name);
        }

        internal static ActionResult CheckFreeSheet(ShopProductConfirmSheetPresenter sheet, string itemId)
        {
            if (sheet == null || !sheet.IsShowExecuteButton || sheet.IsDisableInteraction)
                return Unavailable("free pack confirmation not ready");
            var model = sheet.Model;
            if (string.IsNullOrEmpty(itemId) || model?.ShopItem?.Id != itemId || !IsFree(model.ShopItem)
                || model.IsShortage || model.IsSoldOut?.HasValue == true && model.IsSoldOut.Value)
                return Blocked("free pack confirmation changed");
            var error = ResolveFreeProduct(GameReaders.TopScreen(), itemId, "", out var product);
            if (error != null) return error;
            return product.ShopId == model.ShopItem.ShopId && product.Name == model.ShopItem.Name
                ? null : Blocked("free pack target changed");
        }

        internal static ActionResult ExchangeEnter(string type, string exchangeId)
        {
            if (type != "daily" && type != "event") return Blocked("unknown exchange type: " + type);
            bool daily = type == "daily";
            if (!daily && string.IsNullOrWhiteSpace(exchangeId)) return Blocked("event exchangeId required");
            if (!CanOpen()) return Unavailable("exchange is busy or covered");
            var screen = GameReaders.TopScreen();
            var dailyList = daily ? screen?.TryCast<ExchangeDailyListScreenPresenter>() : null;
            var eventList = daily ? null : screen?.TryCast<ExchangeItemListScreenPresenter>();
            if (dailyList != null || eventList != null)
            {
                var tab = dailyList != null ? dailyList._tab : eventList._tab;
                var pages = dailyList != null ? dailyList._exchangeIdPageMap : eventList._exchangeIdPageMap;
                string current = dailyList != null ? dailyList._model?.CurrentExchangeId : eventList._model?.CurrentExchangeId;
                if (tab == null || pages == null || string.IsNullOrEmpty(current)) return Unavailable("exchange tabs not ready");
                if (string.IsNullOrEmpty(exchangeId)) exchangeId = current;
                if (pages.ContainsKey(exchangeId))
                {
                    var entry = pages[exchangeId];
                    var param = entry.Item2?.TabParam;
                    var info = param?.ExchangeInfo;
                    if (info == null || info.Id != exchangeId) return Unavailable("exchange tab not ready");
                    if (info.ExchangeType != (daily ? ExchangeType.Daily : ExchangeType.Event) || param.IsLocked || param.IsMaintenance)
                        return Blocked("exchange type mismatch, locked or in maintenance: " + exchangeId);
                    if (current == exchangeId && tab.CurrentIndex == entry.Item1)
                        return Completed("already on exchange: " + exchangeId);
                    tab.OpenByIndexAsync(entry.Item1, PresenterUtil.GetCt(tab));
                    return Requested("exchange selected: " + exchangeId);
                }
                if (daily) return Unavailable("daily exchange not found: " + exchangeId);
            }

            var select = daily ? null : screen?.TryCast<ExchangeItemSelectScreenPresenter>();
            if (select != null)
            {
                var list = select._list;
                if (list == null || !list.IsInitialized || list._isDoingSetItemModels || list.onCellClickedCallback == null)
                    return Unavailable("exchange selection not ready");
                var models = list.ItemModels;
                int count = models?.Count ?? 0;
                for (int i = 0; i < count; i++)
                {
                    var row = models[i]?.TryCast<ExchangeSelectListExchangeItemModel>();
                    if (row == null || row.ExchangeType != ExchangeType.Event || row.ExchangeId != exchangeId) continue;
                    if (row.IsLocked || row.IsMaintenance) return Blocked("event exchange locked: " + exchangeId);
                    list.onCellClickedCallback.Invoke(row);
                    return Requested("exchange selected: " + exchangeId);
                }
                return Unavailable("event exchange not found: " + exchangeId);
            }
            var navigation = GameActions.ScreenGoto(daily ? "exchange_daily" : "exchange");
            return navigation.status switch
            {
                "requested" => Pending(navigation.message),
                "completed" => Unavailable("exchange presenter not ready"),
                _ => navigation
            };
        }

        private readonly record struct ActiveExchange(ExchangeInfo Info, ExchangeTabPagePresenter Page, string CurrencyId, long Balance);

        private static string ResolveExchange(out ActiveExchange active)
        {
            active = default;
            var screen = GameReaders.TopScreen();
            var daily = screen?.TryCast<ExchangeDailyListScreenPresenter>();
            var events = screen?.TryCast<ExchangeItemListScreenPresenter>();
            if (daily == null && events == null) return "no active exchange list";
            var tab = daily != null ? daily._tab : events._tab;
            var info = daily != null ? daily._model?.CurrentExchangeInfo : events._model?.CurrentExchangeInfo;
            string id = daily != null ? daily._model?.CurrentExchangeId : events._model?.CurrentExchangeId;
            if (string.IsNullOrEmpty(id) || info == null || info.Id != id || tab == null || tab.CurrentIndex < 0)
                return "exchange model not ready";
            var page = tab.GetCurrentPage()?.TryCast<ExchangeTabPagePresenter>();
            var param = page?.TabParam;
            if (page == null || !page.IsInitialized || !page.gameObject.activeInHierarchy || page._itemModels == null
                || param?.ExchangeInfo?.Id != id || param.IsLocked || param.IsMaintenance || !info.Unlocked)
                return "exchange page not ready or locked";

            // A resource ID alone does not distinguish free inventory from
            // paid jewels. Resolve the game's currency type and item master.
            string currencyId = info.ConsumptionResourceId;
            if (info.ConsumptionResourceType != ResourceType.Item || string.IsNullOrEmpty(currencyId))
                return "not an inventory currency";
            var currency = MasterManager.ItemMaster?.FindByKey(currencyId);
            var inventory = UserDataManager.UserItemList;
            if (currency == null || currency.Id != currencyId || inventory == null) return "unknown exchange currency";
            if (daily != null)
            {
                if (info.ExchangeType != ExchangeType.Daily || currency.Type != ItemType.Money)
                    return "daily exchange requires money";
            }
            else if (info.ExchangeType != ExchangeType.Event || !(currency.Type == ItemType.ExchangeMaterial ||
                (currency.Type is ItemType.Coin or ItemType.Medal && currency.ExchangeType == ExchangeType.Event && currency.ExchangeId == id)))
                return "not an event exchange currency";
            long balance = inventory.GetItemQuantity(currencyId);
            var resource = info.ConsumptionResource;
            if (balance < 0 || resource == null || resource.ResourceType != ResourceType.Item
                || resource.ResourceId != currencyId || resource.Quantity != balance)
                return "exchange balance unavailable";
            active = new ActiveExchange(info, page, currencyId, balance);
            return null;
        }

        private static bool SameCurrency(IResourceData resource, string currencyId) =>
            resource?.ResourceType == ResourceType.Item && ResourceDataExtensions.Item(resource)?.Id == currencyId;

        private readonly record struct Quote(string id, string name, bool soldOut, bool unlocked, bool recommended,
            int price, string currencyId, long balance, int limit, int exchangedCount, int maxQuantity);

        private static bool TryQuote(ActiveExchange active, ExchangeProductMenuListItemModel row, out Quote quote)
        {
            quote = default;
            var item = row?.ExchangeItem;
            if (item == null || string.IsNullOrEmpty(item.Id) || !SameCurrency(row.Consumption, active.CurrencyId)
                || row.ConsumptionUserQuantity != active.Balance) return false;
            int limit = item.ExchangeLimit, exchanged = item.ExchangedCount;
            if (limit < 0 || exchanged < 0 || (limit > 0) != row.HasExchangeLimit
                || item.HasExchangeLimit != row.HasExchangeLimit) return false;
            bool soldOut = row.SoldOut || limit > 0 && (exchanged >= limit || row.RemainExchangeCount <= 0);
            int price = row.ConsumptionUnitQuantity;
            // Some offers have tiers. Never reuse the first or previous tier.
            if (price < 0 || !soldOut && (price == 0 || item.GetCurrentConsumptionResourceQuantity() != price)) return false;
            // Batch only finite daily offers. Event and unlimited offers have
            // no authority to spend more than one unit per confirmation.
            int maxQuantity = 0;
            if (!soldOut && item.Unlocked)
            {
                int remaining = 1;
                if (active.Info.ExchangeType == ExchangeType.Daily && limit > 0)
                {
                    remaining = Math.Min(limit - exchanged, row.RemainExchangeCount);
                    if (remaining > 1 && item.ConsumptionResources.Count > 1)
                        remaining = Math.Min(remaining, Math.Max(1, item.GetExchangeLimitWithUnchangedConsumption() - exchanged));
                }
                maxQuantity = (int)Math.Min(remaining, active.Balance / price);
            }
            quote = new Quote(item.Id, item.Name ?? "", soldOut, item.Unlocked, item.IsShowRecommendLabel,
                price, active.CurrencyId, active.Balance, limit, exchanged, maxQuantity);
            return true;
        }

        internal static object ReadExchangeItems()
        {
            try
            {
                string error = ResolveExchange(out var active);
                if (error != null) return NoInventory(error);
                var rows = active.Page._itemModels;
                int count = rows.Count;
                var items = new Quote[count];
                for (int i = 0; i < count; i++)
                    if (!TryQuote(active, rows[i], out items[i])) return NoInventory("exchange row unavailable");
                return new { status = "completed", exchangeId = active.Info.Id,
                    type = active.Info.ExchangeType == ExchangeType.Daily ? "daily" : "event", count, items };
            }
            catch (Il2CppInterop.Runtime.Il2CppException e) { return NoInventory(e.Message); }
        }

        private static object NoInventory(string message) =>
            new { status = "unavailable", message, exchangeId = "", count = 0, items = Array.Empty<Quote>() };

        internal static ActionResult ExchangeBuy(JsonElement p, ExchangeItemSheetPresenter sheet = null)
        {
            string exchangeId = Str(p, "exchangeId"), itemId = Str(p, "itemId"), currencyId = Str(p, "currencyId");
            int price = Int(p, "price"), quantity = Int(p, "quantity");
            if (string.IsNullOrEmpty(exchangeId) || string.IsNullOrEmpty(itemId) || string.IsNullOrEmpty(currencyId)
                || price <= 0 || quantity <= 0
                || !p.TryGetProperty("reserve", out var value) || value.ValueKind != JsonValueKind.Number
                || !value.TryGetInt64(out long reserve) || reserve < 0) return Blocked("invalid exchange authorization");
            if (sheet == null && !CanOpen()) return Blocked("exchange is busy or covered");
            string error = ResolveExchange(out var active);
            if (error != null) return Unavailable(error);
            if (active.Info.Id != exchangeId || active.CurrencyId != currencyId) return Blocked("exchange target changed");
            var rows = active.Page._itemModels;
            ExchangeProductMenuListItemModel row = null;
            for (int i = 0, count = rows.Count; i < count; i++)
            {
                var candidate = rows[i];
                if (candidate?.ExchangeItem?.Id != itemId) continue;
                if (row != null) return Blocked("ambiguous exchange item");
                row = candidate;
            }
            if (!TryQuote(active, row, out var quote)) return Unavailable("EXCHANGE_BUY_NOT_AVAILABLE");
            if (quote.soldOut) return Blocked("LIMIT_REACHED: " + quote.name);
            if (!quote.unlocked || quote.price != price || !row.IsUserItemEnough || quote.balance - (long)price * quantity < reserve)
                return Blocked("exchange locked, price changed or insufficient balance");
            if (quantity > quote.maxQuantity)
                return Blocked($"exchange quantity {quantity} exceeds current maximum {quote.maxQuantity}");
            // A refresh can replace the exchange model before the page is
            // rebound. Reconcile the row with the current server-supplied offer.
            var offers = active.Info.Items;
            bool found = false;
            for (int i = 0, count = offers?.Count ?? 0; i < count; i++)
            {
                var offer = offers[i];
                if (offer?.Id != itemId) continue;
                if (found || !offer.Unlocked || offer.ExchangeLimit != quote.limit || offer.ExchangedCount != quote.exchangedCount
                    || offer.GetCurrentConsumptionResourceQuantity() != price || offer.Name != quote.name
                    || offer.ResourceType != row.ExchangeItem.ResourceType || offer.ResourceId != row.ExchangeItem.ResourceId
                    || offer.Quantity != row.ExchangeItem.Quantity)
                    return Blocked("exchange offer changed");
                found = true;
            }
            if (!found) return Unavailable("exchange offer missing");
            if (sheet == null)
            {
                var callback = active.Page.onItemClickedCallback;
                if (callback == null) return Unavailable("EXCHANGE_BUY_NOT_AVAILABLE");
                callback.Invoke(row);
                return Requested("exchange_requested: " + quote.name);
            }

            return ConfirmExchange(sheet, row.ExchangeItem, active.Info.ExchangeType == ExchangeType.Daily, quote, quantity);
        }

        private static ActionResult ConfirmExchange(ExchangeItemSheetPresenter sheet, ExchangeItem item, bool daily, Quote quote, int quantity)
        {
            ActionResult CheckSelection(out int count)
            {
                count = 0;
                if (!sheet.IsShowExecuteButton || sheet.IsDisableInteraction)
                    return Unavailable("exchange confirmation not ready");
                var model = sheet.Model;
                if (model?.Item?.Pointer != item.Pointer || model.IsDailyExchange != daily
                    || !SameCurrency(model.Consumption, quote.currencyId) || model.ConsumptionQuantityPerExchange != quote.price
                    || model.ConsumptionUserQuantity != quote.balance)
                    return Blocked("exchange confirmation target or cost changed");

                var range = sheet._counter?.Model;
                if (range == null || quantity > model.MaxExchangeCount || quantity < range.MinCount || quantity > range.MaxCount)
                    return Blocked($"exchange quantity {quantity} outside current sheet limits");
                var selected = range.Count;
                count = model.CurrentExchangeCount;
                if (count < 1 || count > model.MaxExchangeCount || selected == null || !selected.HasValue || selected.Value != count)
                    return Blocked("exchange counter and order quantity unavailable or inconsistent");
                return null;
            }

            var rejection = CheckSelection(out int count);
            if (rejection != null) return rejection;
            if (count != quantity)
            {
                // The player's manual preset is independent of this order.
                sheet._counter.SetCount(quantity);

                // SetCount notifies the sheet synchronously. Re-read both the
                // visible choice and the bound order before dispatching anything.
                if (ScreenLayerManager.Instance?.GetTopLayer()?.TryCast<ExchangeItemSheetPresenter>()?.Pointer != sheet.Pointer)
                    return Blocked("exchange sheet changed while setting quantity");
                rejection = CheckSelection(out count);
                if (rejection != null) return rejection;
                if (count != quantity) return Blocked($"exchange quantity is {count}, expected {quantity}");
            }
            return GameActions.ExecuteSheet(sheet, true);
        }
    }
}
