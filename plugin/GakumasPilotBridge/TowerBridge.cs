using System;
using System.Collections.Generic;
using System.Security.Cryptography;
using System.Text.Json;
using Campus.Common;
using Campus.Common.Data;
using Campus.Common.Master;
using Campus.Common.Proto.Client.Transaction;
using Campus.Common.User;
using Campus.InGame;
using Campus.InGame.Card;
using Campus.InGame.Exam;
using Campus.OutGame;
using static GakumasPilotBridge.ActionResult;
using static GakumasPilotBridge.BridgeDispatch;

namespace GakumasPilotBridge
{
    internal static class TowerBridge
    {
        // Resolve again on every request. The callback and its Unity targets
        // never leave this main-thread invocation or enter the wire snapshot.
        private sealed class View
        {
            internal string Day, Character, Tower, Layer = "", Guard = "", Opening = "";
            internal int Floor, RankingId;
            internal int? BattleClearRank;
            internal string Phase = "waiting";
            internal object Data = new { };
            internal Func<JsonElement, ActionResult> Input;

            internal void Button(string op, CampusButton button)
            {
                if (Ready(button))
                    Input = p => Str(p, "op") == op
                        ? PresenterUtil.Press(button, op + ": ", "tower button unavailable")
                        : Blocked("unexpected tower operation: " + op);
            }
        }

        private static bool Ready(CampusButton b) => b != null && b.IsEnabled && !b.IsDisabled
            && ProduceBridge.IsCanvasChainReady(b.transform) && !PresenterUtil.IsBlockedByOverlay(b.transform, out _);

        private static string Digest(object data) =>
            Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(data)));

        // Account summary only. Floor selection still uses the foreground
        // stage model, including its lock and availability checks.
        internal static object ReadProgress()
        {
            var userId = UserDataManager.User?.ServerUserId;
            var towers = UserDataManager.UserTowerList?.GetAll();
            if (string.IsNullOrEmpty(userId) || towers == null)
                throw new InvalidOperationException("tower progress unavailable before login");
            var rows = new List<object>();
            foreach (var tower in towers)
            {
                if (tower == null) continue;
                var characterId = MasterManager.TowerMaster?.FindByKey(tower.TowerId)?.CharacterId;
                if (string.IsNullOrEmpty(characterId) || tower.LayerCount < 1
                    || tower.ClearLayerCount < 0 || tower.ClearLayerCount > tower.LayerCount) continue;
                rows.Add(new { characterId, tower.TowerId, total = tower.LayerCount,
                    completed = tower.ClearLayerCount, stars = tower.TotalClearRank });
            }
            return new { userId, towers = rows };
        }

        internal static object ReadState(string characterId)
        {
            var v = Inspect(characterId, includeExamState: true);
            return new { phase = v.Phase, accountDay = v.Day, characterId = v.Character, towerId = v.Tower,
                floor = v.Floor, layer = v.Layer, guard = v.Guard, opening = v.Opening,
                rankingId = v.RankingId, ready = v.Input != null, data = v.Data };
        }

        internal static ActionResult Act(JsonElement p)
        {
            var v = Inspect(Str(p, "characterId"), includeExamState: false);
            if (v.Input == null || string.IsNullOrEmpty(v.Tower) || v.Tower != Str(p, "towerId")
                || (v.BattleClearRank.HasValue && v.BattleClearRank.Value != Int(p, "expectedClearRank"))
                || (v.Phase == "retire_confirm" && Str(p, "opening") != v.Opening)
                || v.Character != Str(p, "characterId") || v.Day != Str(p, "accountDay")
                || v.Layer != Str(p, "expectedLayer") || v.Phase != Str(p, "phase")
                || v.Guard != Str(p, "guard") || v.Floor != Int(p, "floor", -1))
                return Blocked("tower target, day, layer or selection changed: " + v.Phase);
            return v.Input(p);
        }

        private static View Inspect(string characterId, bool includeExamState)
        {
            var v = new View { Character = characterId };
            var user = UserDataManager.User?.ServerUserId;
            var screen = GameReaders.TopScreen();
            var layers = ScreenLayerManager.Instance;
            if (string.IsNullOrEmpty(user) || screen == null
                || layers == null || GameReaders.DetectLoading()) return v;
            var result = screen.TryCast<TowerResultScreenPresenter>();
            // Only a read may discover the owner of an interrupted settlement.
            // Every subsequent action must supply the explicit character.
            if (string.IsNullOrEmpty(characterId))
            {
                if (!includeExamState || result?._model == null) return v;
                characterId = MasterManager.TowerMaster?.FindByKey(result._model.TowerId)?.CharacterId;
                if (string.IsNullOrEmpty(characterId)) return v;
                v.Character = characterId;
            }
            long reset = TimeUtility.GetNextResetDayTime();
            if (reset <= 0) return v;
            v.Day = Digest(new { user, reset });
            var layer = layers.GetTopLayer()?.TryCast<ScreenLayerPresenterBase>();
            if (layers.HasActive && (layer == null || layer.IsClosing)) return v;
            if (layer != null) v.Layer = PresenterUtil.GetIl2CppTypeName(layer);

            var top = screen.TryCast<TowerTopScreenPresenter>();
            var stage = screen.TryCast<TowerStageScreenPresenter>();
            var battle = screen.TryCast<TowerBattleConfirmScreenPresenter>();
            var exam = screen.TryCast<ExamScreenPresenter>();
            if (top != null && layer == null) ReadTop(v, top);
            else if (stage != null && layer == null) ReadStage(v, stage);
            else if (battle?._model != null) ReadBattle(v, battle, layer);
            else if (exam?.Model != null) ReadExam(v, exam, layer, includeExamState);
            else if (result?._model != null) ReadResult(v, result, layer);
            else if (layer != null) v.Phase = "blocked";
            else if (screen.TryCast<HomeTopScreenPresenter>() != null)
                v.Phase = TowerUtility.IsProgressTower() ? "unfinished" : "home";

            if (!string.IsNullOrEmpty(v.Tower)
                && MasterManager.TowerMaster?.FindByKey(v.Tower)?.CharacterId != characterId)
            {
                v.Input = null;
                v.Phase = "wrong_character";
            }
            return v;
        }

        private static void ReadTop(View v, TowerTopScreenPresenter top)
        {
            if (TowerUtility.IsProgressTower()) { v.Phase = "unfinished"; return; }
            var grid = top._listPresenter;
            if (grid == null || !grid.IsInitialized || grid._isDoingSetItemModels
                || grid.ItemModels == null || grid.ItemModels.Count == 0) return;
            TowerTopStageGridListItemModel row = null;
            var items = grid.ItemModels;
            for (int i = 0; i < items.Count; i++)
            {
                var item = items[i];
                if (item == null || MasterManager.TowerMaster.FindByKey(item.TowerId)?.CharacterId != v.Character) continue;
                if (row != null) { v.Phase = "ambiguous"; return; }
                row = item;
            }
            if (row == null || row.IsLock) { v.Phase = "unavailable"; return; }
            v.Phase = "top";
            v.Tower = row.TowerId;
            v.Input = p =>
            {
                if (Str(p, "op") != "choose") return Blocked("expected choose");
                top.MoveToStage(row);
                return Requested("tower character selected");
            };
        }

        private static void ReadStage(View v, TowerStageScreenPresenter stage)
        {
            var list = stage._stageList;
            var model = stage._model;
            if (model == null || list == null || !list.IsInitialized || list.IsScrolling
                || list.ItemModels == null || list.ItemModels.Count == 0) return;
            v.Tower = model.TowerId;
            var items = list.ItemModels;
            var rows = new List<object>();
            var targets = new Dictionary<int, int>();
            for (int i = 0; i < items.Count; i++)
            {
                var row = items[i];
                var layer = row?.Layer;
                if (layer == null || row.Character?.Id != v.Character
                    || model.GetLayer(layer.Number)?.ClearRank != layer.ClearRank) return;
                bool available = !row.IsLocked && row.CanStart && layer.ClearRank is >= 0 and < 3;
                rows.Add(new { floor = layer.Number, clearRank = layer.ClearRank, available });
                if (available) targets.Add(layer.Number, layer.ClearRank);
            }
            v.Phase = "stage";
            var end = stage._param?.TryCast<TowerStageTransitionParam>()?.TowerEndData;
            v.Data = new { floors = rows, total = model.LayersCount, inProgress = TowerUtility.IsProgressTower(),
                lastFloor = end?.Floor, retired = end?.IsRetire };
            v.Input = p =>
            {
                int number = Int(p, "number");
                if (Str(p, "op") != "open" || !targets.TryGetValue(number, out var rank)
                    || rank != Int(p, "expectedClearRank") || TowerUtility.IsProgressTower())
                    return Blocked("tower floor unavailable or unfinished exam");
                stage.MoveToStageAsync(number, PresenterUtil.GetCt(stage));
                return Requested("tower floor selected");
            };
        }

        // Compare the game's auto-formation receipt with the bound slot after it
        // closes. A previously equipped main memory is not an auto-team receipt.
        private static string DeckGuard(IUserMemory main,
            Il2CppSystem.Collections.Generic.IReadOnlyList<IUserMemory> subs, string characterId, int max)
        {
            if (main == null || main.CharacterId != characterId || max < 0) return "";
            var mainId = main.TryCast<UserMemory>()?.UserMemoryId;
            if (string.IsNullOrEmpty(mainId)) return "";
            var ids = new List<string> { mainId };
            int count = subs == null ? 0 : PvpBridge.Count(subs);
            for (int i = 0; i < count; i++)
            {
                var sub = subs[i];
                if (sub == null) continue;
                var id = sub.TryCast<UserMemory>()?.UserMemoryId;
                if (string.IsNullOrEmpty(id) || ids.Contains(id)) return "";
                ids.Add(id);
            }
            return ids.Count == max + 1 ? Digest(ids) : "";
        }

        private static void ReadBattle(View v, TowerBattleConfirmScreenPresenter battle, ScreenLayerPresenterBase layer)
        {
            var model = battle._model;
            v.Tower = model.TowerId;
            v.Floor = model.LayerNumber;
            if (model.Character?.Id != v.Character || model.Layer?.Number != v.Floor
                || model.Layer.ClearRank is < 0 or >= 3 || v.Floor <= 0) return;
            v.BattleClearRank = model.Layer.ClearRank;
            if (layer != null)
            {
                // The game asks permission to replace the current formation before
                // showing the receipt. SimpleSheet is also used for reset.
                var prompt = layer.TryCast<SimpleSheetPresenter>();
                if (prompt != null)
                {
                    if (!PresenterUtil.IsSheetReady(prompt)) return;
                    var common = PresenterUtil.GetSheetCommonView(prompt);
                    if (common?.Title?.text != "おまかせ編成"
                        || prompt._view?._description?.text != "自動でメモリーを編成します"
                        || !prompt.IsShowExecuteButton || !prompt.IsShowCancelButton)
                    {
                        v.Phase = "blocked";
                        return;
                    }
                    v.Phase = "auto_prompt";
                    v.Guard = Digest(new { id = prompt.GetInstanceID(), alert = prompt._view._alertText?.text });
                    v.Button("confirm_auto", common.ExecuteButton);
                    return;
                }
                var sheet = layer.TryCast<TowerAutoConfirmSheetPresenter>();
                if (sheet == null) { v.Phase = "blocked"; return; }
                if (!PresenterUtil.IsSheetReady(sheet)) return;
                var formation = PresenterUtil.ReadModel<TowerAutoConfirmSheetModel>(sheet);
                if (formation?.Slot == null || formation.MaxSubMemoryCount != model.MaxSubMemoryCount) return;
                v.Phase = "formation";
                v.Guard = DeckGuard(formation.Slot.MainMemory, formation.Slot.SubMemories, v.Character, model.MaxSubMemoryCount);
                if (v.Guard != "") v.Button("close_formation", PresenterUtil.GetSheetCommonView(sheet)?.CancelButton);
                return;
            }
            var slot = model.CurrentSlot?.Value;
            v.Phase = "battle";
            v.Guard = DeckGuard(slot?.MainMemory, slot?.SubMemories, v.Character, model.MaxSubMemoryCount);
            var auto = battle._view?.AutoButton;
            var start = battle._view?.BattleStartButton;
            bool canAuto = Ready(auto);
            bool canStart = v.Guard != "" && Ready(start) && !TowerUtility.IsProgressTower();
            v.Data = new { canAuto, canStart };
            v.Input = p => Str(p, "op") switch
            {
                "auto" when canAuto => PresenterUtil.Press(auto, "auto: ", "auto unavailable"),
                "start" when canStart => PresenterUtil.Press(start, "start: ", "start unavailable"),
                _ => Blocked("tower formation or start unavailable")
            };
        }

        // Resolve the game's own localized prompt. Other SimpleSheets include
        // retry and unrelated confirmations; a presenter name alone is unsafe.
        private static bool MatchesText(CampusText text, string key)
        {
            if (text == null || !text.gameObject.activeInHierarchy) return false;
            var expected = Qua.UI.I18nHelper.Get(key);
            if (string.IsNullOrWhiteSpace(expected) || expected == key) return false;
            static string Plain(string value) => System.Text.RegularExpressions.Regex
                .Replace(value ?? "", "</?color(?:=[^>]+)?>", "").Replace("\r\n", "\n").Trim();
            return Plain(text.text) == Plain(expected);
        }

        internal static bool IsRetirePrompt(SimpleSheetPresenter sheet) =>
            sheet != null && sheet.IsShowExecuteButton && sheet.IsShowCancelButton
            && MatchesText(PresenterUtil.GetSheetCommonView(sheet)?.Title, "tower.exam.sheet.retire_title")
            && MatchesText(sheet._view?._description, "tower.exam.sheet.retire_description");

        private static void ReadExam(View v, ExamScreenPresenter exam, ScreenLayerPresenterBase layer, bool includeExamState)
        {
            var model = exam.Model;
            v.Tower = model.TowerId;
            v.Floor = model.TowerFloor;
            var param = exam.DataStore?.ExamParameter;
            if (string.IsNullOrEmpty(v.Tower) || v.Floor <= 0 || param == null || !model.IsInitialized) return;
            var selector = layer?.TryCast<ProduceCardSelectorOverlayPresenter>();
            var prompt = layer?.TryCast<SimpleSheetPresenter>();
            if (param.ExamType == ExamType.Tower && !param.IsReplay && param.CurrentTurn == 1
                && param.ExamCardPlayCount == 0 && param.TurnCardPlayCount == 0
                && !param.IsExamForceEnd && !param.IsExamEndComplete && selector == null)
            {
                v.Opening = Digest(new { instance = exam.GetInstanceID(), param.Seed, param.RandomState,
                    param.ClearBorder, param.LimitTurn, param.JudgeParameter, param.Stamina,
                    opponents = ExamBridge.ReadOpponents(param, model) });
            }
            if (layer != null && selector == null)
            {
                if (prompt != null && v.Opening != "")
                {
                    if (!PresenterUtil.IsSheetReady(prompt)) return;
                    if (!IsRetirePrompt(prompt)) { v.Phase = "blocked"; return; }
                    v.Phase = "retire_confirm";
                    v.Guard = Digest(new { v.Opening, promptId = prompt.GetInstanceID() });
                    v.Button("confirm_retire", PresenterUtil.GetSheetCommonView(prompt)?.ExecuteButton);
                    return;
                }
                if (layer.TryCast<ExamTurnEndConfirmSheetPresenter>() == null) { v.Phase = "blocked"; return; }
                if (!PresenterUtil.IsSheetReady(layer)) return;
                v.Phase = "turn_confirm";
                v.Guard = param.CurrentTurn.ToString();
                v.Button("confirm_end", PresenterUtil.GetSheetCommonView(layer)?.ExecuteButton);
                return;
            }
            if (param.IsExamForceEnd || param.IsExamEndComplete
                || (selector == null && (model.IsPause || model.IsBusy || exam.Sequence?.IsCommandPlaying != false
                    || exam.Sequence.IsInProgress != true || param.CurrentTurn < 1))) return;

            var hand = exam.DataStore.HandList;
            var cards = new List<string>();
            if (hand != null)
                for (int i = 0, n = PvpBridge.Count(hand); i < n; i++) cards.Add(hand[i].Guid);
            int selectorId = selector?.GetInstanceID() ?? 0;
            var choices = new List<object>();
            if (selector != null)
            {
                var grid = selector._cardList;
                if (grid == null || !grid.IsInitialized || grid._isDoingSetItemModels || grid.ItemModels == null
                    || !ProduceBridge.IsCanvasChainReady(selector.transform)) return;
                var rows = grid.ItemModels;
                if (rows.Count < selector._selectCountMin) return;
                for (int i = 0; i < rows.Count; i++)
                {
                    var row = rows[i];
                    var card = row?.Card;
                    if (card == null) return;
                    // DialogBackBlocking can still cover a fully faded-in grid.
                    // Don't consume the solver's queued choice until input is free.
                    if (!row.IsRestrict && !row.IsSelected)
                    {
                        var cell = PresenterUtil.BoundCell(grid, row);
                        if (cell != null && !Ready(cell.View?.Button)) return;
                    }
                    choices.Add(new { card.Id, card.UpgradeCount, row.IsRestrict, guid = card.TryCast<ExamCardData>()?.Guid });
                }
            }
            v.Phase = "exam";
            v.Guard = Digest(new { param.Seed, param.CurrentTurn, param.ExamCardPlayCount,
                param.TurnCardPlayCount, param.JudgeParameter, param.Stamina, param.Block, cards, selectorId,
                choices, min = selector?._selectCountMin, max = selector?._selectCountMax });
            if (includeExamState) v.Data = ExamBridge.ReadExamState(exam);
            v.Input = p =>
            {
                string op = Str(p, "op");
                if (op == "request_retire")
                {
                    var footer = exam._examFooter;
                    if (v.Opening == "" || v.Opening != Str(p, "opening") || v.Layer != ""
                        || footer == null || footer.ExamScreenPresenter?.Pointer != exam.Pointer
                        || !footer.IsInExam || !Ready(footer.View?.MenuButton))
                        return Blocked("tower opening changed or menu unavailable");
                    footer.RetireTowerAsync(PresenterUtil.GetCt(footer));
                    return Requested("tower retirement prompt requested");
                }
                int index = Int(p, "index", -1);
                if (selector != null)
                {
                    if (selectorId == 0 || Int(p, "selectorId") != selectorId) return Blocked("card selector changed");
                    if (op == "skip_select")
                    {
                        // Some optional menus require Cancel for an empty choice.
                        // Never substitute Execute after a rejected cancellation.
                        if (selector._selectCountMin != 0 || selector.SelectCount != 0
                            || p.TryGetProperty("indices", out _))
                            return Blocked("not an empty optional selection");
                        var common = selector._view?.CommonView;
                        if (!selector.IsValidCount())
                        {
                            if (!selector._isCancelable || !Ready(common?.CancelButton))
                                return Blocked("optional selection cannot be skipped");
                            return PresenterUtil.Press(common.CancelButton, "skip selection: ", "skip unavailable");
                        }
                        if (!Ready(common?.ExecuteButton)) return Blocked("empty selection unavailable");
                        return PresenterUtil.Press(common.ExecuteButton, "empty selection: ", "empty selection unavailable");
                    }
                    if (op != "select") return Blocked("expected card selection");
                    var indices = IntList(p, "indices");
                    if (indices.Count == 0 || indices.Count < selector._selectCountMin || indices.Count > selector._selectCountMax)
                        return Blocked("invalid tower card selection count");
                    var reply = ExamBridge.ExamSelectCards(indices, selectorId, false, strict: true);
                    return reply.StartsWith("card select confirmed") ? Requested(reply) : Failed(reply);
                }
                if (op == "play" && index >= 0 && index < cards.Count && !string.IsNullOrEmpty(cards[index])
                    && cards[index] == Str(p, "cardGuid"))
                {
                    string reply = ExamBridge.ExamPlay(index, exam);
                    return reply.StartsWith("play requested") ? Requested(reply) : Failed(reply);
                }
                if (op == "end") return PresenterUtil.Press(exam._view?.TurnEndButton, "end: ", "turn end unavailable");
                return Blocked("invalid tower exam action");
            };
        }

        internal static object ReadRanks(Il2CppSystem.Collections.Generic.IReadOnlyList<TowerLayerRankData> ranks)
        {
            if (ranks == null) return null;
            var rows = new object[PvpBridge.Count(ranks)];
            for (int i = 0; i < rows.Length; i++)
            {
                var rank = ranks[i];
                var triggers = rank?.TriggerDataList;
                if (triggers == null) return null;
                var conditions = new object[triggers.Count];
                for (int j = 0; j < conditions.Length; j++)
                {
                    var t = triggers[j];
                    conditions[j] = new { t.ExamTriggerId, t.Count };
                }
                rows[i] = new { rank.Rank, rank.ExamBattleRank, conditions };
            }
            return rows;
        }

        private static void ReadResult(View v, TowerResultScreenPresenter result, ScreenLayerPresenterBase layer)
        {
            var model = result._model;
            v.Tower = model.TowerId;
            v.Floor = model.Floor;
            var view = result._view;
            if (view == null || v.Floor <= 0) return;
            v.Guard = Digest(new { instance = result.GetInstanceID(), model.IsWin, model.Score, model.ClearRank });
            v.Data = new { model.IsWin, model.Score, model.ClearRank, model.BattleRank, model.RankingBorder,
                npcs = ExamBridge.ReadNpcScores(model.NpcList) };
            if (layer != null)
            {
                var ranking = layer.TryCast<ProducerRankingProduceUpdatedScoreOverlayPresenter>();
                if (ranking == null) { v.Phase = "blocked"; return; }
                if (ranking.Model?.Character == null) return;
                if (ranking.Model.Character.Id != v.Character || model.ProducerRankingResult == null)
                {
                    v.Phase = "blocked";
                    return;
                }
                v.Phase = "ranking_update";
                v.RankingId = ranking.GetInstanceID();
                var button = ranking._view?.CommonView?.ExecuteButton;
                if (v.RankingId != 0 && Ready(button))
                    v.Input = p => Str(p, "op") == "close_ranking" && Int(p, "rankingId") == v.RankingId
                        ? PresenterUtil.Press(button, "tower ranking update: ", "ranking unavailable")
                        : Blocked("ranking overlay changed");
                return;
            }
            // Give the result animation its own deadline once the exam exits.
            v.Phase = "result";
            // Both results also have a retry control. Only expose confirmation.
            if (Ready(view.ConfirmRankButton))
            {
                v.Phase = "rank";
                v.Button("confirm_rank", view.ConfirmRankButton);
            }
            else if (Ready(view.ConfirmScoreButton))
            {
                v.Phase = "score";
                v.Button("confirm_score", view.ConfirmScoreButton);
            }
        }
    }
}
