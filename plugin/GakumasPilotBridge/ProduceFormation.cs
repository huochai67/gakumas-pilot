using System;
using System.Collections.Generic;
using System.Security.Cryptography;
using System.Text.Json;
using Campus.Common;
using Campus.Common.Data;
using Campus.Common.Proto.Client.Enums;
using Campus.Common.User;
using Campus.OutGame;
using Cysharp.Threading.Tasks;
using static GakumasPilotBridge.ActionResult;
using static GakumasPilotBridge.BridgeDispatch;

namespace GakumasPilotBridge
{
    internal static class ProduceFormation
    {
        private static string Digest(object data) =>
            Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(data)));

        private static bool Ready(CampusButton button) => button != null && button.IsEnabled && !button.IsDisabled
            && ProduceBridge.IsCanvasChainReady(button.transform) && !PresenterUtil.IsBlockedByOverlay(button.transform, out _);

        // Distinguish a completed recommendation (even an unchanged one) from
        // a previously populated deck while the game fetches its ranking.
        private static Func<bool> pending;
        private static long deadline;
        private static string requestId, resultDeck, failure;

        internal static void PollRecommendation()
        {
            if (pending == null) return;
            try
            {
                if (Environment.TickCount64 >= deadline) failure = "recommendation timed out";
                else if (!pending()) return;
            }
            catch (Exception e) { failure = e.Message; }
            pending = null;
        }

        private sealed class View
        {
            internal string Stage, ProduceId, GroupId, IdolId, CharacterId, Guard, Layer = "(none)";
            internal string Support, Memory, Problem;
            internal int ApCost, Ap;
            internal bool SupportRecommended, MemoryRecommended;
            internal CampusButton Auto, Next, Continue, Start;
            internal Func<UniTask> Recommend;
            internal Action Refresh;
        }

        internal static object Read()
        {
            var v = Inspect();
            if (v == null) return null;
            return new {
                stage = v.Stage, produceId = v.ProduceId, produceGroupId = v.GroupId,
                idolCardId = v.IdolId, characterId = v.CharacterId, guard = v.Guard, layer = v.Layer,
                support = v.Support, memory = v.Memory, ap = v.Ap, apCost = v.ApCost,
                supportRecommended = v.SupportRecommended, memoryRecommended = v.MemoryRecommended,
                canAuto = pending == null && Ready(v.Auto), canNext = Ready(v.Next),
                canContinue = Ready(v.Continue), canStart = Ready(v.Start), problem = v.Problem,
                requestId, resultDeck, failure
            };
        }

        internal static object Act(JsonElement p)
        {
            var v = Inspect();
            if (v == null || pending != null || v.Guard != Str(p, "guard") || v.Layer != Str(p, "expectedLayer")
                || v.Stage != Str(p, "stage") || v.ProduceId != Str(p, "produceId") || v.IdolId != Str(p, "idolCardId"))
                return Blocked("formation target, deck or layer changed");
            string op = Str(p, "op");
            if (op == "auto" && Ready(v.Auto))
            {
                var task = v.Recommend().GetAwaiter();
                requestId = Guid.NewGuid().ToString("N");
                deadline = Environment.TickCount64 + 30000;
                resultDeck = failure = null;
                pending = () =>
                {
                    if (!task.IsCompleted) return false;
                    task.GetResult();
                    v.Refresh();
                    var current = Inspect();
                    if (current == null || current.Stage != v.Stage || current.ProduceId != v.ProduceId
                        || current.IdolId != v.IdolId) throw new InvalidOperationException("formation changed");
                    if (v.Stage == "support_select" && current.SupportRecommended) resultDeck = current.Support;
                    if (v.Stage == "memory_select" && current.MemoryRecommended) resultDeck = current.Memory;
                    if (resultDeck == null) failure = "no valid recommended deck";
                    return true;
                };
                return new { status = "requested", message = "auto formation requested", requestId };
            }
            var button = op switch
            {
                "next" => v.Next,
                "continue_without_rental" => v.Continue,
                "start" when v.SupportRecommended && v.MemoryRecommended && v.ApCost == Int(p, "apCost", -1) => v.Start,
                _ => null
            };
            if (!Ready(button)) return Blocked(v.Problem ?? "formation control unavailable: " + op);
            return PresenterUtil.Press(button, op + ": ", "formation control unavailable");
        }

        private static View Inspect()
        {
            var screen = GameReaders.TopScreen();
            var layers = ScreenLayerManager.Instance;
            if (screen == null || layers == null || GameReaders.DetectLoading()
                || UserDataManager.UserProduceProgress?.IsInProgress == true) return null;
            var support = screen.TryCast<ProduceSupportCardSelectScreenPresenter>();
            var memory = screen.TryCast<ProduceMemorySelectScreenPresenter>();
            var start = screen.TryCast<ProduceStartScreenPresenter>();
            var info = support?._model?.SelectInfo ?? memory?._model?.SelectInfo ?? start?._model?.SelectInfo;
            var card = info?.UserIdolCard?.TryCast<IUserCardInfo>();
            if (string.IsNullOrEmpty(info?.Produce?.Id) || string.IsNullOrEmpty(info.ProduceGroup?.Id)
                || string.IsNullOrEmpty(card?.CardId)) return null;
            var v = new View {
                Stage = support != null ? "support_select" : memory != null ? "memory_select" : "start_confirm",
                ProduceId = info.Produce.Id, GroupId = info.ProduceGroup?.Id, IdolId = card.CardId,
                CharacterId = Campus.Common.Master.MasterManager.IdolCardMaster?.FindByKey(card.CardId)?.CharacterId
            };
            var supports = support != null ? support._model.DeckEditInfo : info.SupportCardDeckEditInfo;
            var memories = memory != null ? memory._model.DeckEditInfo : info.MemoryDeckEditInfo;
            var sup = supports?.CurrentDeck;
            var mem = memories?.CurrentDeck;
            var cards = new List<string>();
            var slots = new List<string>();
            bool owned = true;
            if (sup?.Resources != null)
                foreach (var item in sup.Resources)
                {
                    if (item == null) continue;
                    var c = item.TryCast<ProduceSupportCard>();
                    if (string.IsNullOrEmpty(c?.ResourceId)) return null;
                    cards.Add($"{c.Position}:{c.ResourceId}:{c.IsRental}:{c.PublicUserId}");
                }
            if (mem?.Resources != null)
                foreach (var item in mem.Resources)
                {
                    if (item == null) continue;
                    var c = item.TryCast<ProduceMemory>();
                    if (string.IsNullOrEmpty(c?.ResourceId)) return null;
                    owned &= !c.IsRental;
                    slots.Add($"{c.Position}:{c.ResourceId}:{c.IsRental}");
                }
            if (cards.Count > 0 && supports.IsValidDeck(card.PlanType))
                v.Support = Digest(new { sup.Number, cards });
            if (slots.Count > 0 && owned) v.Memory = Digest(new { mem.Number, slots });
            v.SupportRecommended = sup?.RecommendType == DeckRecommendType.Recommend;
            v.MemoryRecommended = mem?.RecommendType == DeckRecommendType.Recommend;

            var layer = layers.GetTopLayer()?.TryCast<ScreenLayerPresenterBase>();
            if (layers.HasActive && layer == null) return null;
            if (layer != null)
            {
                v.Layer = PresenterUtil.GetIl2CppTypeName(layer);
                var prompt = layer.TryCast<ProduceMemorySelectRentalEnableConfirmSheetPresenter>();
                if (memory == null || prompt == null || v.Memory == null)
                    v.Problem = "未处理的编成弹窗 " + v.Layer;
                else if (PresenterUtil.IsSheetReady(prompt)
                    && PresenterUtil.ReadModel<ProduceMemorySelectRentalEnableConfirmSheetModel>(prompt)?.ProduceGroupId == v.GroupId)
                    v.Continue = PresenterUtil.GetSheetCommonView(prompt)?.ExecuteButton;
            }
            else if (start != null)
            {
                if (start._view == null || !Ready(start._view.EnterButton)) return null;
                var boost = start._view.BoostItemSelector?.Model;
                v.ApCost = info.Produce.ActionPointQuantity;
                v.Ap = UserDataManager.UserActionPoint?.CurrentQuantity ?? -1;
                if (start._model.IsFromHifSelectionProduceResult) v.Problem = "选拔结算后的本战需单独确认";
                else if (v.Support == null || v.Memory == null) v.Problem = "阵容无效或包含租借回忆卡";
                else if (v.ApCost < 0 || v.Ap < v.ApCost) v.Problem = "AP 不足或消耗未知";
                else if (!int.TryParse(start._view._beforeActionPoint?.text, out int before) || before != v.Ap
                    || !int.TryParse(start._view._afterActionPoint?.text, out int after) || after != before - v.ApCost)
                    v.Problem = "开局画面 AP 变化与剧本消耗不符";
                else if (boost?._selectItems?.Count != 0) v.Problem = "存在额外道具或无法确认道具选择";
                else if (!start._model.IsStartProduce) v.Start = start._view.EnterButton;
            }
            else
            {
                var sp = support?._deckPanel;
                var mp = memory?._deckPanel;
                if (support != null && (sp?.Model?.DeckEditInfo?.Pointer != supports?.Pointer || sup == null)
                    || memory != null && (mp?.Model?.DeckEditInfo?.Pointer != memories?.Pointer || mem == null)) return null;
                v.Auto = sp != null ? sp.View?.CommonView?.AutoSetButton : mp.View?.CommonView?.AutoSetButton;
                v.Recommend = () =>
                {
                    var options = new DeckEditInfoAutoSetParam {
                        SlotCount = sp != null ? sp.Model.SlotLimitCount : mp.Model.SlotLimitCount,
                        CardPlanType = card.PlanType, MemoryPlanType = mp != null ? mp.Model.PlanType : card.PlanType,
                        IsRentalEnabled = sp != null && sp.Model.IsRentalEnabled,
                        IsHighScoreRush = info.IsHighScoreRush, IsResearch = info.IsResearch,
                        ProduceGroupId = v.GroupId, AuditionData = info.GetAuditionData()
                    };
                    return sp != null
                        ? supports.AutoSetResourceAsync(options, PresenterUtil.GetCt(sp))
                        : memories.AutoSetResourceAsync(options, PresenterUtil.GetCt(mp));
                };
                int number = sp != null ? sup.Number : mem.Number;
                v.Refresh = () =>
                {
                    if (GameReaders.TopScreen() != screen || (sp != null
                        ? sp.Model.DeckEditInfo.CurrentDeck.Number : mp.Model.DeckEditInfo.CurrentDeck.Number) != number)
                        throw new InvalidOperationException("formation screen or deck changed");
                    if (sp != null) sp.UpdateCurrentDeck();
                    else mp.UpdateCurrentDeck();
                };
                if (support != null && v.Support != null) v.Next = support._view?.EnterButton;
                if (memory != null && v.Memory != null) v.Next = memory._view?.EnterButton;
            }
            v.Guard = Digest(new { screen = screen.GetInstanceID(), layer = layer?.GetInstanceID(),
                v.Stage, v.ProduceId, v.IdolId, s = sup?.Number, m = mem?.Number, cards, slots,
                v.SupportRecommended, v.MemoryRecommended, v.ApCost, v.Ap });
            return v;
        }
    }
}
