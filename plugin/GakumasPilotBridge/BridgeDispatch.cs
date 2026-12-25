using System;
using System.Collections.Generic;
using System.Text.Json;

namespace GakumasPilotBridge
{
    // A dispatched input is not proof that the game processed it. Only an
    // observed postcondition (e.g. already on the requested screen) is complete.
    internal sealed class ActionResult
    {
        public string status { get; }
        public string message { get; }

        private ActionResult(string status, string message)
        {
            this.status = status;
            this.message = message;
        }

        internal static ActionResult Requested(string message) => new("requested", message);
        internal static ActionResult Completed(string message) => new("completed", message);
        internal static ActionResult Pending(string message) => new("pending", message);
        internal static ActionResult Unavailable(string message) => new("unavailable", message);
        internal static ActionResult Blocked(string message) => new("blocked", message);
        internal static ActionResult Failed(string message) => new("failed", message);
    }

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
            if (p.ValueKind == JsonValueKind.Object && p.TryGetProperty(key, out var el) &&
                el.ValueKind == JsonValueKind.Number && el.TryGetInt32(out int v))
                return v;
            return def;
        }

        internal static float Float(JsonElement p, string key, float def = -1f)
        {
            if (p.ValueKind == JsonValueKind.Object && p.TryGetProperty(key, out var el) &&
                el.ValueKind == JsonValueKind.Number && el.TryGetSingle(out float v))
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
                case "ap_recovery_state": return ApRecovery.Read(Str(p, "itemId"));
                case "daily_state": return GameReaders.ReadDailyState();
                case "gift_list": return GameReaders.ReadGiftList();
                case "mission_list": return GameReaders.ReadMissionList(Str(p, "category"));
                case "achievement_list": return GameReaders.ReadAchievementList(Str(p, "category"), Str(p, "characterId"), Str(p, "id"));
                case "shop_list": return ShopBridge.ReadShopList();
                case "exchange_items": return ShopBridge.ReadExchangeItems();
                case "pvp_state": return PvpBridge.ReadState(Bool(p, "includeLineups"), Bool(p, "includeResult"), Bool(p, "includeMemories"));
                case "pvp_resolve_pairs": return PvpBridge.ResolvePairs(p);
                case "tower_state": return TowerBridge.ReadState(Str(p, "characterId"));
                case "tower_progress": return TowerBridge.ReadProgress();
                case "club_state": return GameReaders.ReadClubState();
                case "capsule_state": return GameReaders.ReadCapsuleState();
                case "support_list": return GameReaders.ReadSupportList();
                case "find": return GameReaders.FindMatches(Str(p, "pattern"));
                case "layout": return GameReaders.ReadLayout(Bool(p, "includeInactive"));
                case "screenshot": return GameReaders.TakeScreenshot();
                case "master_dump": return GameReaders.DumpMasterTables(Str(p, "tables"), Str(p, "outDir"), Int(p, "limit"));

                default:
                    return ExecuteAction(method, p) ?? ExecuteProduce(method, p);
            }
        }

        private static object ExecuteAction(string method, JsonElement p)
        {
            try
            {
                return ExecuteInput(method, p);
            }
            catch (Il2CppInterop.Runtime.Il2CppException e)
            {
                // A failed native callback may already have had an effect.
                // Never report it as an unavailable target (safe to retry).
                return ActionResult.Failed(method + " failed: " + e.Message);
            }
            catch (System.Reflection.TargetInvocationException e)
            {
                return ActionResult.Failed(method + " failed: " + (e.InnerException?.Message ?? e.Message));
            }
        }

        private static object ExecuteInput(string method, JsonElement p)
        {
            if (p.ValueKind == JsonValueKind.Object && p.TryGetProperty("expectedLayer", out var layer)
                && (layer.ValueKind != JsonValueKind.String || string.IsNullOrWhiteSpace(layer.GetString())))
                return ActionResult.Blocked("invalid expectedLayer");
            switch (method)
            {
                // L1 / L3 Atomic Actions
                case "screen_goto": return GameActions.ScreenGoto(Str(p, "screen"));
                case "click_path": return GameActions.ClickByPath(Str(p, "path"), Str(p, "expectedLayer"));
                case "tap_path": return GameActions.TapByPath(Str(p, "path"), Str(p, "expectedLayer"));
                case "invoke_callback": return GameActions.InvokeButtonCallback(Str(p, "path"), Str(p, "expectedLayer"));
                case "tap_at": return GameActions.TapAt(Float(p, "x"), Float(p, "y"));
                case "sheet_confirm": return GameActions.SheetAction(true, p);
                case "sheet_close": return GameActions.SheetAction(false, p);
                case "ap_recover_item": return ApRecovery.Consume(p);
                case "loading_hide": return PresenterUtil.DismissLoading();
                case "daily_collect_money": return GameActions.DailyCollectMoney();
                case "work_select": return GameActions.WorkSelect(Str(p, "work"));
                case "work_start": return GameActions.WorkStart(Int(p, "durationIndex", -1), Str(p, "characterId"));
                case "gift_receive": return GameActions.GiftReceive(Str(p, "giftId"));
                case "mission_receive": return GameActions.MissionReceive(Str(p, "category"));
                case "shop_enter": return GameActions.ShopEnter(Str(p, "target", "top"));
                case "shop_buy_item": return ShopBridge.ShopBuyItem(Str(p, "itemId"), Str(p, "name"), Bool(p, "freeOnly", true));
                case "exchange_enter":
                    if (p.ValueKind == JsonValueKind.Object && p.TryGetProperty("exchangeId", out var id)
                        && (id.ValueKind != JsonValueKind.String || string.IsNullOrWhiteSpace(id.GetString())))
                        return ActionResult.Blocked("invalid exchangeId");
                    return ShopBridge.ExchangeEnter(Str(p, "type"), Str(p, "exchangeId"));
                case "exchange_buy": return ShopBridge.ExchangeBuy(p);
                case "pvp_enter": return GameActions.ScreenGoto("pvp");
                case "pvp_apply_formation": return PvpBridge.ApplyFormation(p);
                case "tower_action": return TowerBridge.Act(p);
                case "pvp_auto_set": return GameActions.PvpAutoSet();
                case "pvp_challenge":
                case "pvp_start":
                {
                    bool start = method == "pvp_start";
                    bool guarded = start || (p.ValueKind == JsonValueKind.Object && p.TryGetProperty("lineupGuard", out _));
                    string guard = guarded ? Str(p, "lineupGuard") : null;
                    if (guarded && guard.Length != 64) return ActionResult.Blocked("invalid lineupGuard");
                    bool hasRival = p.ValueKind == JsonValueKind.Object && p.TryGetProperty("rival", out _);
                    string rival = Str(p, "rival", guarded || hasRival ? "" : "low");
                    if (rival is not ("high" or "middle" or "low")) return ActionResult.Blocked("invalid rival");
                    return start ? GameActions.PvpStart(rival, guard) : GameActions.PvpChallenge(rival, guard);
                }
                case "club_enter": return GameActions.ScreenGoto("guild");
                case "club_receive": return GameActions.ClubReceive();
                case "club_request": return GameActions.ClubRequest();
                case "club_select_item": return GameActions.ClubSelectItem(Str(p, "itemId"), Str(p, "name"), Int(p, "index", -1), Int(p, "pickerId"));
                case "club_donate": return GameActions.ClubDonate();
                case "capsule_enter": return GameActions.ScreenGoto("coin_gasha");
                case "capsule_draw": return GameActions.CapsuleDraw(Str(p, "kind", "friend"));
                case "support_enter": return GameActions.ScreenGoto("support");
                case "support_upgrade": return GameActions.SupportUpgrade(Str(p, "cardId"), Int(p, "level"), Bool(p, "execute"));

                default: return null;
            }
        }

        private static object ExecuteProduce(string method, JsonElement p)
        {
            switch (method)
            {
                // Phase 2 (v1.1): Produce & Exam Readers
                case "produce_state": return ProduceBridge.ReadProduceState(Bool(p, "includeDeckContext"), Bool(p, "includeEvaluation"), Bool(p, "includeDeckForecast"));
                case "produce_catalog": return ProduceBridge.ReadProduceCatalog();
                case "produce_prepare_state": return ProduceBridge.ReadProducePrepareState(Bool(p, "includeFormation"));
                case "produce_memory_candidates": return ProduceFormation.ReadMemoryCandidates();
                case "produce_schedule": return ProduceBridge.ReadProduceSchedule();
                case "produce_options": return ProduceBridge.ReadProduceOptions();
                case "produce_event": return ProduceBridge.ReadProduceEvent();
                case "produce_reward": return ProduceBridge.ReadProduceReward();
                case "produce_shop": return ProduceBridge.ReadProduceShop();
                case "produce_outing": return ProduceBridge.ReadProduceOuting();
                case "produce_cards": return ProduceBridge.ReadProduceCards();
                case "produce_drink_max": return ProduceBridge.ReadProduceDrinkMax();
                case "produce_live_state": return ProduceLiveBridge.Read();
                case "exam_state": return ExamBridge.ReadExamState();
                case "exam_hand": return ExamBridge.ReadExamHand();
                case "exam_forecast": return ExamBridge.ReadExamForecast();
                case "exam_result": return ExamBridge.ReadExamResult();

                // Phase 2 (v1.1): Produce & Exam Actions
                case "produce_enter": return Msg(ProduceBridge.ProduceEnter());
                case "produce_formation": return ProduceFormation.Act(p);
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
                case "produce_live_action": return ProduceLiveBridge.Act(p);
                case "produce_shop_buy": return Msg(ProduceBridge.ProduceShopBuy(Int(p, "index", 0)));
                case "produce_shop_reroll": return Msg(ProduceBridge.ProduceShopReroll());
                case "produce_shop_refresh": return ProduceBridge.ProduceShopRefresh(p);
                case "produce_shop_exit": return Msg(ProduceBridge.ProduceShopExit());
                case "produce_outing_choose": return Msg(ProduceBridge.ProduceOutingChoose(Str(p, "businessType"), Int(p, "index", 1)));
                case "produce_customize_choose": return Msg(ProduceBridge.ProduceCustomizeChoose(
                    Int(p, "customizeIndex"), Str(p, "phase"), Int(p, "cardNumber"), Int(p, "remaining", -1),
                    Int(p, "cardCount", -1), Int(p, "targetCardNumber", 0)));
                case "produce_drink_max_discard": return Msg(ProduceBridge.ProduceDrinkMaxDiscard(IntList(p, "indices"), Int(p, "index", 0), IntList(p, "keepIndices")));
                case "exam_start": return Msg(ExamBridge.ExamStart());
                case "exam_play": return Msg(ExamBridge.ExamPlay(Int(p, "index", -1)));
                case "exam_drink": return Msg(ExamBridge.ExamDrink(Int(p, "index", 0)));
                case "exam_end_turn": return Msg(ExamBridge.ExamEndTurn());
                case "exam_select_cards":
                    if (p.ValueKind == JsonValueKind.Object && p.TryGetProperty("selectionGuard", out _))
                        return Msg(ExamBridge.ExamSelectionStep(p));
                    return Msg(ExamBridge.ExamSelectCards(
                        IntList(p, "indices"), Int(p, "selectorId"), Bool(p, "confirmSelection")));

                default:
                    throw new InvalidOperationException("unknown bridge method: " + method);
            }
        }

        private static object Msg(string message) => new { message = message ?? "" };
    }
}
