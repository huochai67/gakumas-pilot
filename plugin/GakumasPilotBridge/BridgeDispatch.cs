using System;
using System.Text.Json;

namespace GakumasPilotBridge
{
    internal static class BridgeDispatch
    {
        internal static string Str(JsonElement p, string key, string def = "")
        {
            if (p.ValueKind == JsonValueKind.Object && p.TryGetProperty(key, out var el) && el.ValueKind == JsonValueKind.String)
                return el.GetString() ?? def;
            return def;
        }

        internal static bool Bool(JsonElement p, string key, bool def = false)
        {
            if (p.ValueKind == JsonValueKind.Object && p.TryGetProperty(key, out var el))
            {
                if (el.ValueKind == JsonValueKind.True) return true;
                if (el.ValueKind == JsonValueKind.False) return false;
            }
            return def;
        }

        internal static int Int(JsonElement p, string key, int def = 0)
        {
            if (p.ValueKind == JsonValueKind.Object && p.TryGetProperty(key, out var el) && el.TryGetInt32(out int v))
                return v;
            return def;
        }

        internal static float Float(JsonElement p, string key, float def = -1f)
        {
            if (p.ValueKind == JsonValueKind.Object && p.TryGetProperty(key, out var el) && el.TryGetSingle(out float v))
                return v;
            return def;
        }

        internal static object Execute(string method, JsonElement p)
        {
            switch (method)
            {
                // L0 / L2 Read
                case "state": return GameReaders.ReadStateSnapshot();
                case "account": return GameReaders.ReadAccount();
                case "daily_state": return GameReaders.ReadDailyState();
                case "gift_list": return GameReaders.ReadGiftList();
                case "mission_list": return GameReaders.ReadMissionList(Str(p, "category"));
                case "shop_list": return GameReaders.ReadShopList();
                case "exchange_items": return GameReaders.ReadExchangeItems();
                case "pvp_state": return GameReaders.ReadPvpState();
                case "club_state": return GameReaders.ReadClubState();
                case "capsule_state": return GameReaders.ReadCapsuleState();
                case "support_list": return GameReaders.ReadSupportList();
                case "find": return GameReaders.FindMatches(Str(p, "pattern"));
                case "layout": return GameReaders.ReadLayout(Bool(p, "includeInactive"));
                case "screenshot": return GameReaders.TakeScreenshot();
                case "master_dump": return GameReaders.DumpMasterTables(Str(p, "tables"), Str(p, "outDir"), Int(p, "limit"));

                // L1 / L3 Atomic Actions
                case "screen_goto": return Msg(GameActions.ScreenGoto(Str(p, "screen")));
                case "click_path": return Msg(GameActions.ClickByPath(Str(p, "path")));
                case "tap_path": return Msg(GameActions.TapByPath(Str(p, "path")));
                case "invoke_callback": return Msg(GameActions.InvokeButtonCallback(Str(p, "path")));
                case "tap_at": return Msg(GameActions.TapAt(Float(p, "x"), Float(p, "y")));
                case "sheet_confirm": return Msg(GameActions.SheetConfirm());
                case "sheet_close": return Msg(GameActions.SheetClose());
                case "loading_hide": return Msg(PresenterUtil.DismissLoading());
                case "daily_collect_money": return Msg(GameActions.DailyCollectMoney());
                case "work_select": return Msg(GameActions.WorkSelect(Str(p, "work")));
                case "work_start": return Msg(GameActions.WorkStart(Int(p, "durationIndex")));
                case "gift_receive": return Msg(GameActions.GiftReceive(Str(p, "giftId")));
                case "mission_receive": return Msg(GameActions.MissionReceive());
                case "shop_enter": return Msg(GameActions.ShopEnter(Str(p, "target", "top")));
                case "shop_buy_item": return Msg(GameActions.ShopBuyItem(Str(p, "itemId"), Str(p, "name"), Bool(p, "freeOnly", true)));
                case "exchange_enter": return Msg(GameActions.ExchangeEnter(Str(p, "type", "daily"), Str(p, "exchangeId")));
                case "exchange_buy": return Msg(GameActions.ExchangeBuy(Str(p, "itemId"), Str(p, "name")));
                case "pvp_enter": return Msg(GameActions.PvpEnter());
                case "pvp_auto_set": return Msg(GameActions.PvpAutoSet());
                case "pvp_challenge": return Msg(GameActions.PvpChallenge(Str(p, "rival", "low")));
                case "club_enter": return Msg(GameActions.ClubEnter());
                case "club_receive": return Msg(GameActions.ClubReceive());
                case "club_request": return Msg(GameActions.ClubRequest());
                case "club_donate": return Msg(GameActions.ClubDonate());
                case "capsule_enter": return Msg(GameActions.CapsuleEnter());
                case "capsule_draw": return Msg(GameActions.CapsuleDraw(Str(p, "kind", "friend")));
                case "support_enter": return Msg(GameActions.SupportEnter());
                case "support_upgrade": return Msg(GameActions.SupportUpgrade());

                default:
                    throw new InvalidOperationException("unknown bridge method: " + method);
            }
        }

        private static object Msg(string message) => new { message = message ?? "" };
    }
}
