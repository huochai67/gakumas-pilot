using System;
using System.Collections.Generic;
using System.Text.Json;

namespace GakumasPilotBridge
{
    internal static class BridgeDispatch
    {
        internal static List<int> IntList(JsonElement p, string key)
        {
            var res = new List<int>();
            if (p.ValueKind == JsonValueKind.Object && p.TryGetProperty(key, out var el) && el.ValueKind == JsonValueKind.Array)
            {
                foreach (var item in el.EnumerateArray())
                {
                    if (item.TryGetInt32(out int v)) res.Add(v);
                }
            }
            return res;
        }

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
                case "work_start": return Msg(GameActions.WorkStart(Int(p, "durationIndex", -1), Str(p, "characterId")));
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
                case "club_select_item": return Msg(GameActions.ClubSelectItem(Str(p, "itemId"), Str(p, "name"), Int(p, "index", -1)));
                case "club_donate": return Msg(GameActions.ClubDonate());
                case "capsule_enter": return Msg(GameActions.CapsuleEnter());
                case "capsule_draw": return Msg(GameActions.CapsuleDraw(Str(p, "kind", "friend")));
                case "support_enter": return Msg(GameActions.SupportEnter());
                case "support_upgrade": return Msg(GameActions.SupportUpgrade());

                // Phase 2 (v1.1): Produce & Exam Readers
                case "produce_state": return ProduceBridge.ReadProduceState(Bool(p, "includeDeckContext"), Bool(p, "includeEvaluation"), Bool(p, "includeDeckForecast"));
                case "produce_catalog": return ProduceBridge.ReadProduceCatalog();
                case "produce_prepare_state": return ProduceBridge.ReadProducePrepareState();
                case "produce_schedule": return ProduceBridge.ReadProduceSchedule();
                case "produce_options": return ProduceBridge.ReadProduceOptions();
                case "produce_event": return ProduceBridge.ReadProduceEvent();
                case "produce_reward": return ProduceBridge.ReadProduceReward();
                case "produce_shop": return ProduceBridge.ReadProduceShop();
                case "produce_outing": return ProduceBridge.ReadProduceOuting();
                case "produce_cards": return ProduceBridge.ReadProduceCards();
                case "produce_drink_max": return ProduceBridge.ReadProduceDrinkMax();
                case "exam_state": return ExamBridge.ReadExamState();
                case "exam_hand": return ExamBridge.ReadExamHand();
                case "exam_forecast": return ExamBridge.ReadExamForecast();
                case "exam_result": return ExamBridge.ReadExamResult();

                // Phase 2 (v1.1): Produce & Exam Actions
                case "produce_enter": return Msg(ProduceBridge.ProduceEnter());
                case "produce_select_scenario": return Msg(ProduceBridge.ProduceSelectScenario(Str(p, "produceId"), Str(p, "produceGroupId"), Str(p, "scenario")));
                case "produce_select_idol":
                {
                    var message = ProduceBridge.ProduceSelectIdol(Str(p, "idolCardId"), Str(p, "characterId"),
                        Bool(p, "confirm", true), Bool(p, "confirmOnly", false), out var idolCardId);
                    return new { message, idolCardId };
                }
                case "produce_step_choose": return Msg(ProduceBridge.ProduceStepChoose(Str(p, "step"), Int(p, "index", 0)));
                case "produce_event_choose": return Msg(ProduceBridge.ProduceEventChoose(Int(p, "index", 1)));
                case "produce_reward_action": return Msg(ProduceBridge.ProduceRewardAction(Str(p, "action", "select"), Int(p, "index", 0)));
                case "produce_advance": return Msg(ProduceBridge.ProduceAdvance());
                case "produce_shop_buy": return Msg(ProduceBridge.ProduceShopBuy(Int(p, "index", 0)));
                case "produce_shop_reroll": return Msg(ProduceBridge.ProduceShopReroll());
                case "produce_shop_exit": return Msg(ProduceBridge.ProduceShopExit());
                case "produce_outing_choose": return Msg(ProduceBridge.ProduceOutingChoose(Str(p, "businessType"), Int(p, "index", 1)));
                case "produce_customize_choose": return Msg(ProduceBridge.ProduceCustomizeChoose(
                    Int(p, "customizeIndex"), Str(p, "phase"), Int(p, "cardNumber"), Int(p, "remaining", -1),
                    Int(p, "cardCount", -1)));
                case "produce_drink_max_discard": return Msg(ProduceBridge.ProduceDrinkMaxDiscard(IntList(p, "indices"), Int(p, "index", 0), IntList(p, "keepIndices")));
                case "exam_start": return Msg(ExamBridge.ExamStart());
                case "exam_play": return Msg(ExamBridge.ExamPlay(Int(p, "index", -1)));
                case "exam_drink": return Msg(ExamBridge.ExamDrink(Int(p, "index", 0)));
                case "exam_end_turn": return Msg(ExamBridge.ExamEndTurn());
                case "exam_select_cards": return Msg(ExamBridge.ExamSelectCards(
                    IntList(p, "indices"), Int(p, "selectorId"), Bool(p, "confirmSelection")));

                default:
                    throw new InvalidOperationException("unknown bridge method: " + method);
            }
        }

        private static object Msg(string message) => new { message = message ?? "" };
    }
}
