using System;
using System.Text.Json;
using Campus.Common;
using Campus.Common.Master;
using Campus.Common.Proto.Client.Enums;
using Campus.Common.User;
using Campus.OutGame;
using static GakumasPilotBridge.ActionResult;
using static GakumasPilotBridge.BridgeDispatch;

namespace GakumasPilotBridge
{
    internal static class ApRecovery
    {
        private const string Layer = nameof(ActionPointRecoveryItemConsumeSheetPresenter);

        private static ActionPointRecoveryItemConsumeSheetPresenter Foreground() =>
            ScreenLayerManager.Instance?.GetTopLayer()?.TryCast<ActionPointRecoveryItemConsumeSheetPresenter>();

        // With an explicit item ID the same read also verifies the inventory
        // after the sheet closes. No defaults for unknown or missing balances.
        internal static object Read(string itemId)
        {
            var sheet = Foreground();
            var item = sheet?.Model?.Item;
            if (string.IsNullOrEmpty(itemId)) itemId = item?.ItemId;
            var ap = UserDataManager.UserActionPoint;
            var inventory = UserDataManager.UserItemList;
            var master = string.IsNullOrEmpty(itemId) ? null : MasterManager.ItemMaster?.FindByKey(itemId);
            if (ap == null || inventory == null || master == null || master.Id != itemId
                || master.Type != ItemType.ActionPointRecovery || master.EffectValue <= 0)
                throw new InvalidOperationException("AP recovery item unavailable");
            return new {
                itemId, master.Name, recovery = master.EffectValue, stock = inventory.GetItemQuantity(itemId),
                ap = ap.CurrentQuantity, apMax = MasterManager.Setting.ActionPointMaxValue,
                selected = item?.ItemId == itemId, sheetId = sheet?.GetInstanceID(),
                quantity = sheet?.Model?.UseCount, sliderCount = sheet?._view?.CountSlider?.Model?.Count?.Value
            };
        }

        internal static ActionResult Consume(JsonElement p)
        {
            var sheet = Foreground();
            if (Str(p, "expectedLayer") != Layer || sheet == null || sheet.GetInstanceID() != Int(p, "sheetId")
                || !PresenterUtil.IsSheetReady(sheet) || sheet.IsDisableInteraction || GameReaders.DetectLoading()
                || GameReaders.TopScreen()?.TryCast<HomeTopScreenPresenter>() == null
                || UserDataManager.UserProduceProgress?.IsInProgress == true)
                return Blocked("AP recovery sheet or screen changed");

            var item = sheet.Model?.Item;
            var id = Str(p, "itemId");
            var master = item?.Item;
            var inventory = UserDataManager.UserItemList;
            var ap = UserDataManager.UserActionPoint;
            int stock = Int(p, "stock", -1), recovery = Int(p, "recovery", -1);
            int before = Int(p, "ap", -1), count = Int(p, "quantity", -1);
            if (string.IsNullOrEmpty(id) || item == null || item.ItemId != id || !item.IsValid()
                || master == null || master.Id != id || master.Type != ItemType.ActionPointRecovery
                || recovery <= 0 || master.EffectValue != recovery || inventory?.GetItemQuantity(id) != stock
                || count < 1 || stock < count || item.Quantity < count || before < 0 || ap?.CurrentQuantity != before
                || before + (long)count * recovery > MasterManager.Setting.ActionPointMaxValue)
                return Blocked("AP item, inventory or AP changed");

            var slider = sheet._view?.CountSlider;
            if (slider?.Model == null || count < slider.Model.MinCount || count > slider.Model.MaxCount)
                return Blocked("AP recovery quantity out of range");
            if (slider.Model.Count?.Value != count) slider.SetCount(count);
            if (slider.Model.Count?.Value != count || sheet.Model.UseCount != count
                || sheet.Model.Item?.ItemId != id || sheet.Model.Item.ExpiryTime != item.ExpiryTime
                || Foreground()?.GetInstanceID() != sheet.GetInstanceID() || !PresenterUtil.IsSheetReady(sheet)
                || sheet.IsDisableInteraction || UserDataManager.UserActionPoint?.CurrentQuantity != before
                || UserDataManager.UserItemList?.GetItemQuantity(id) != stock)
                return Blocked("AP recovery order changed");
            return GameActions.ExecuteSheet(sheet, true);
        }
    }
}
