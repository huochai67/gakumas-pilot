using System;
using System.Collections.Generic;
using System.Security.Cryptography;
using System.Text.Json;
using Campus.Common.Data;
using Campus.Common.Proto.Client.Api;
using Campus.Common.Proto.Client.Enums;
using Campus.Common.Proto.Client.Master;
using Campus.Common.Proto.Client.Transaction;
using Campus.Common.User;
using Campus.InGame;
using Campus.InGame.Contest;
using Campus.InGame.Exam;
using Campus.OutGame;
using Cysharp.Threading.Tasks;
using Google.Protobuf.Collections;
using Il2CppInterop.Runtime.InteropTypes.Arrays;
using BattleRequest = Campus.Common.Proto.Client.Common.ExamBattleAutoRequest;
using MasterManager = Campus.Common.Master.MasterManager;
using Phase = Campus.Common.Proto.Client.Enums.PvpRatePhaseType;
using SeasonStatus = Campus.Common.Proto.Client.Enums.PvpRateSeasonStatusType;
using Card = Campus.Common.Proto.Client.Common.ProduceCard;
using Customize = Campus.Common.Proto.Client.Common.ProduceCardCustomize;
using RivalMemory = Campus.Common.Proto.Client.Common.Memory;
using RivalSlot = Campus.Common.Proto.Client.Api.PvpRateUnitStageFormation.Types.Slot;

namespace GakumasPilotBridge
{
    internal static class PvpBridge
    {
        internal static int Count<T>(Il2CppSystem.Collections.Generic.IReadOnlyList<T> list) =>
            list.Cast<Il2CppSystem.Collections.Generic.IReadOnlyCollection<T>>().Count;

        private const long ApplyTimeoutMs = 20_000;
        private const long PostApplySettleMs = 2_000;
        private const int MaxResolvePairsBatch = 2048;

        private sealed class PendingApply
        {
            internal readonly string RequestId;
            internal readonly long DeadlineTicks;
            internal readonly bool IsEditScreen;
            internal readonly PvpRateTopScreenPresenter TopScreen;
            internal readonly PvpRateUnitEditScreenPresenter EditScreen;
            internal readonly (string mainId, string subId)[][] TargetIds;
            internal UniTask.Awaiter Awaiter;
            internal bool AwaiterSettled;
            internal bool TimedOut;
            internal long SettleDeadlineTicks;
            internal string LastRefreshError;
            private Il2CppSystem.Threading.CancellationTokenSource _cancelCts;
            private Il2CppSystem.Threading.CancellationTokenSource _linkedCts;

            internal PendingApply(
                string requestId,
                long deadlineTicks,
                bool isEditScreen,
                PvpRateTopScreenPresenter topScreen,
                PvpRateUnitEditScreenPresenter editScreen,
                (string mainId, string subId)[][] targetIds,
                UniTask.Awaiter awaiter,
                Il2CppSystem.Threading.CancellationTokenSource cancelCts,
                Il2CppSystem.Threading.CancellationTokenSource linkedCts)
            {
                RequestId = requestId;
                DeadlineTicks = deadlineTicks;
                IsEditScreen = isEditScreen;
                TopScreen = topScreen;
                EditScreen = editScreen;
                TargetIds = targetIds;
                Awaiter = awaiter;
                _cancelCts = cancelCts;
                _linkedCts = linkedCts;
            }

            internal void TryCancel()
            {
                try { _cancelCts?.Cancel(); } catch { }
            }

            internal void DisposeCancellation()
            {
                try { _linkedCts?.Dispose(); } catch { }
                try { _cancelCts?.Dispose(); } catch { }
                _linkedCts = null;
                _cancelCts = null;
            }
        }

        private readonly struct ContestScreenContext
        {
            internal readonly bool IsEditScreen;
            internal readonly PvpRateTopScreenPresenter TopScreen;
            internal readonly PvpRateTopScreenModel TopModel;
            internal readonly PvpRateUnitEditScreenPresenter EditScreen;
            internal readonly PvpRateUnitEditScreenModel EditModel;
            internal readonly ReadOnlyPvpRateUnit CurrentUnit;

            internal ContestScreenContext(
                PvpRateTopScreenPresenter topScreen,
                PvpRateTopScreenModel topModel,
                ReadOnlyPvpRateUnit currentUnit)
            {
                IsEditScreen = false;
                TopScreen = topScreen;
                TopModel = topModel;
                EditScreen = null;
                EditModel = null;
                CurrentUnit = currentUnit;
            }

            internal ContestScreenContext(
                PvpRateUnitEditScreenPresenter editScreen,
                PvpRateUnitEditScreenModel editModel,
                ReadOnlyPvpRateUnit currentUnit)
            {
                IsEditScreen = true;
                TopScreen = null;
                TopModel = null;
                EditScreen = editScreen;
                EditModel = editModel;
                CurrentUnit = currentUnit;
            }
        }

        private enum PairErrorKind
        {
            None,
            InvalidInput,
            StateError
        }

        private readonly struct ResolvedMemoryPair
        {
            internal readonly string MainId;
            internal readonly string SubId;
            internal readonly IUserMemory Main;
            internal readonly IUserMemory Sub;

            internal ResolvedMemoryPair(string mainId, string subId, IUserMemory main, IUserMemory sub)
            {
                MainId = mainId;
                SubId = subId;
                Main = main;
                Sub = sub;
            }
        }

        private static PendingApply pendingApply;

        private static bool IsScreenObstructed() =>
            GameReaders.DetectLoading() || Campus.Common.ScreenLayerManager.Instance?.HasActive != false;

        private static void FinishApply(string requestId, bool ok, string error)
        {
            try
            {
                BridgePlugin.Server?.BroadcastEvent("pvp_formation_applied", new
                {
                    requestId = requestId ?? "",
                    ok,
                    error = ok ? (string)null : (error ?? "pvp formation update failed")
                });
            }
            catch (Exception e)
            {
                BridgePlugin.SharedLog?.LogWarning(
                    $"pvp_apply_formation ({requestId}): failed to broadcast completion event: {e.InnerException?.Message ?? e.Message}");
            }
        }

        private static string TryRefreshTopScreenUi(PendingApply pending)
        {
            if (pending.IsEditScreen) return null;
            var screen = pending.TopScreen;
            if (screen == null || screen.gameObject == null || !screen.gameObject.activeInHierarchy || screen._model == null)
                return null;
            try
            {
                screen._model.UpdateCurrentUserUnit();
                var view = screen._view;
                if (view != null)
                    view.UpdateUnit(screen._model);
                return null;
            }
            catch (Exception e)
            {
                string msg = e.InnerException?.Message ?? e.Message;
                BridgePlugin.SharedLog?.LogWarning(
                    $"pvp_apply_formation ({pending.RequestId}): post-apply UI refresh failed: {msg}");
                return "post-apply UI refresh failed: " + msg;
            }
        }

        private static bool TryGetLiveAppliedUnit(PendingApply pending, out ReadOnlyPvpRateUnit unit)
        {
            unit = null;
            if (pending.IsEditScreen)
            {
                var edit = pending.EditScreen;
                if (edit == null || edit.gameObject == null || !edit.gameObject.activeInHierarchy)
                    return false;
                var raw = edit._model?.CurrentUnit?.Value;
                if (raw == null) return false;
                unit = new ReadOnlyPvpRateUnit(raw);
                return true;
            }

            var top = pending.TopScreen;
            if (top == null || top.gameObject == null || !top.gameObject.activeInHierarchy)
                return false;
            unit = top._model?.CurrentUnit;
            return unit != null;
        }

        private static bool TryVerifyPostApply(PendingApply pending, out bool retryable, out string error)
        {
            retryable = false;
            error = null;

            if (GameReaders.GoNamedActive("ErrorSheet(Clone)"))
            {
                error = "error sheet active after pvp formation update";
                return false;
            }

            if (GameReaders.DetectLoading())
            {
                retryable = true;
                error = "loading overlay still active after pvp formation update";
                return false;
            }

            if (!string.IsNullOrEmpty(pending.LastRefreshError))
            {
                error = pending.LastRefreshError;
                return false;
            }

            if (!TryGetLiveAppliedUnit(pending, out var liveUnit))
            {
                error = "contest screen unavailable for post-apply verification";
                return false;
            }

            if (!MatchesTargetIds(liveUnit, pending.TargetIds) || !IsCurrentUnit(liveUnit))
            {
                if (!pending.IsEditScreen)
                {
                    string retryRefreshErr = TryRefreshTopScreenUi(pending);
                    if (retryRefreshErr != null)
                    {
                        pending.LastRefreshError = retryRefreshErr;
                        error = retryRefreshErr;
                        return false;
                    }
                    if (TryGetLiveAppliedUnit(pending, out liveUnit)
                        && MatchesTargetIds(liveUnit, pending.TargetIds)
                        && IsCurrentUnit(liveUnit))
                    {
                        return true;
                    }
                }

                retryable = true;
                error = "pvp formation post-apply verification failed: live unit does not match requested formation";
                return false;
            }

            return true;
        }

        internal static void PollApply()
        {
            var pending = pendingApply;
            if (pending == null) return;

            try
            {
                if (!pending.AwaiterSettled)
                {
                    // Always check completion BEFORE timeout expiry so a task finishing
                    // on the deadline frame is never falsely reported as timed out.
                    if (!pending.Awaiter.IsCompleted)
                    {
                        if (!pending.TimedOut && Environment.TickCount64 >= pending.DeadlineTicks)
                        {
                            pending.TimedOut = true;
                            pending.TryCancel();
                            // Keep pendingApply set while draining so GetResult() is always
                            // observed and no concurrent formation update can race this RPC.
                            FinishApply(pending.RequestId, false, "pvp formation update timed out");
                        }
                        return;
                    }

                    pending.AwaiterSettled = true;
                    try
                    {
                        pending.Awaiter.GetResult();
                    }
                    catch (Exception e)
                    {
                        pendingApply = null;
                        pending.DisposeCancellation();
                        string err = e.InnerException?.Message ?? e.Message;
                        if (pending.TimedOut)
                        {
                            BridgePlugin.SharedLog?.LogWarning(
                                $"pvp_apply_formation ({pending.RequestId}) settled with error after timeout: {err}");
                        }
                        else
                        {
                            FinishApply(pending.RequestId, false, err);
                        }
                        return;
                    }
                    finally
                    {
                        pending.DisposeCancellation();
                    }

                    pending.LastRefreshError = TryRefreshTopScreenUi(pending);
                    if (pending.TimedOut)
                    {
                        pendingApply = null;
                        BridgePlugin.SharedLog?.LogWarning(
                            $"pvp_apply_formation ({pending.RequestId}) completed after timeout"
                            + (pending.LastRefreshError != null ? $" ({pending.LastRefreshError})" : ""));
                        return;
                    }

                    long settleCap = Environment.TickCount64 + PostApplySettleMs;
                    pending.SettleDeadlineTicks = settleCap < pending.DeadlineTicks ? settleCap : pending.DeadlineTicks;
                }

                if (TryVerifyPostApply(pending, out bool retryable, out string verifyError))
                {
                    pendingApply = null;
                    FinishApply(pending.RequestId, true, null);
                    return;
                }

                if (retryable && Environment.TickCount64 < pending.SettleDeadlineTicks)
                    return;

                pendingApply = null;
                FinishApply(pending.RequestId, false, verifyError);
            }
            catch (Exception e)
            {
                pendingApply = null;
                pending.DisposeCancellation();
                string err = e.InnerException?.Message ?? e.Message;
                if (pending.TimedOut)
                {
                    BridgePlugin.SharedLog?.LogWarning(
                        $"pvp_apply_formation ({pending.RequestId}) poll failed after timeout: {err}");
                }
                else
                {
                    FinishApply(pending.RequestId, false, err);
                }
            }
        }

        private static bool TryResolveContestScreen(
            string caller,
            Qua.UI.ScreenPresenterBase screen,
            bool requireRivals,
            out ContestScreenContext ctx,
            out bool unavailable,
            out string error)
        {
            ctx = default;
            unavailable = false;
            error = null;

            if (IsScreenObstructed())
            {
                error = $"{caller}: wait for an unobstructed contest screen";
                return false;
            }

            var topScreen = screen?.TryCast<PvpRateTopScreenPresenter>();
            var topModel = topScreen?._model;
            if (topModel != null)
            {
                if (topModel.IsTutorial || topModel.CurrentUnit == null
                    || UserDataManager.PvpRateSeasonTop == null
                    || (requireRivals && topModel.Rivals == null))
                {
                    error = $"{caller}: PvpRateTop screen not ready";
                    return false;
                }
                ctx = new ContestScreenContext(topScreen, topModel, topModel.CurrentUnit);
                return true;
            }

            var editScreen = screen?.TryCast<PvpRateUnitEditScreenPresenter>();
            var editModel = editScreen?._model;
            if (editModel != null)
            {
                var rawEditUnit = editModel.CurrentUnit?.Value;
                if (editModel.IsTutorial || rawEditUnit == null)
                {
                    error = $"{caller}: PvpRateUnitEdit screen not ready";
                    return false;
                }
                // Off-season preparation edits target the next season (PvpRateUnitEditScreenView.ToggleNextSeason),
                // whose rules cannot be proven identical to UserDataManager.PvpRateConfig from interop metadata.
                if (editModel.IsPrepare)
                {
                    error = $"{caller}: off-season preparation unit edit is not supported";
                    return false;
                }
                ctx = new ContestScreenContext(editScreen, editModel, new ReadOnlyPvpRateUnit(rawEditUnit));
                return true;
            }

            unavailable = true;
            error = $"{caller}: open PvpRateTop or PvpRateUnitEdit screen";
            return false;
        }

        internal static object ReadState(bool includeLineups, bool includeResult, bool includeMemories)
        {
            if (includeMemories && !includeLineups)
                throw new ArgumentException("pvp_state: includeMemories requires includeLineups");
            if (includeResult && includeLineups)
                throw new ArgumentException("pvp_state: select lineups or result, not both");

            var screen = GameReaders.TopScreen();
            var model = screen?.TryCast<PvpRateTopScreenPresenter>()?._model;
            var season = UserDataManager.PvpRateSeasonTop;
            // SeasonTop is the login snapshot. A match refreshes the header and
            // opponent-list model without updating that snapshot.
            var points = UserDataManager.ChallengePoint;
            if (model != null && points == null)
                throw new InvalidOperationException("pvp_state: challenge count unavailable");
            int remainingChallenges = points?.Value ?? season?.RemainingDailyPlayCount ?? 0;
            int rank = model?.Rank ?? season?.Rank ?? 0, rate = model?.Rate ?? season?.Rate ?? 0;

            if (includeResult)
                return ReadResultState(screen, remainingChallenges, rank, rate);

            if (!includeLineups)
                return ReadSummaryState(model, remainingChallenges, rank, rate);

            // Covered presenters survive screen changes. Never combine their cached
            // opponents with another season's rules or a newly edited unit.
            if (!TryResolveContestScreen("pvp_state", screen, requireRivals: true, out var ctx, out _, out string error))
                throw new InvalidOperationException(error);

            var preview = ReadLineup(ctx.CurrentUnit, includeMemories, remainingChallenges);
            if (!ctx.IsEditScreen)
            {
                var rows = ctx.TopModel.Rivals;
                var rivals = new object[Count(rows)];
                for (int i = 0; i < rivals.Length; i++) rivals[i] = ReadRival(rows[i], preview, out _);
                return new { remainingChallenges, rank, rate, preview.Grade, preview.Rules, preview.Own, rivals };
            }

            return new
            {
                remainingChallenges, rank, rate, preview.Grade, preview.Rules, preview.Own,
                rivals = Array.Empty<object>()
            };
        }

        private static object ReadResultState(Qua.UI.ScreenPresenterBase screen, int remainingChallenges, int rank, int rate)
        {
            if ((screen?.TryCast<ContestHistoryResultScreenPresenter>() == null
                    && screen?.TryCast<ContestTotalResultScreenPresenter>() == null
                    && screen?.TryCast<ContestLogTopScreenPresenter>() == null)
                || IsScreenObstructed() || !ContestManager.ExistInstance)
                throw new InvalidOperationException("pvp_state: open a completed contest result");
            var data = ContestManager.Instance.ProgressData;
            var battle = ReadResult(data);
            return new
            {
                remainingChallenges, rank, rate, rivals = Array.Empty<object>(), battle,
                rules = CurrentRules(data.ExamBattleAutoRequest)
            };
        }

        private static object ReadSummaryState(PvpRateTopScreenModel model, int remainingChallenges, int rank, int rate)
        {
            var rows = model?.Rivals;
            var rivals = new object[rows == null ? 0 : Count(rows)];
            for (int i = 0; i < rivals.Length; i++) rivals[i] = ReadRival(rows[i], null, out _);
            return new { remainingChallenges, rank, rate, rivals };
        }

        private static bool TryParsePairIds(
            JsonElement item,
            string prefix,
            out string mainId,
            out string subId,
            out string error)
        {
            mainId = BridgeDispatch.Str(item, "mainMemoryId");
            subId = "";
            error = null;

            if (string.IsNullOrEmpty(mainId))
            {
                error = $"{prefix}missing mainMemoryId";
                return false;
            }

            if (item.TryGetProperty("subMemoryId", out var subEl) && subEl.ValueKind != JsonValueKind.Null)
            {
                if (subEl.ValueKind != JsonValueKind.String)
                {
                    error = $"{prefix}subMemoryId must be a string or null";
                    return false;
                }
                subId = subEl.GetString() ?? "";
            }

            return true;
        }

        private static bool TryResolveMemoryPair(
            JsonElement item,
            UserMemoryCollection inventory,
            string caller,
            string locationPrefix,
            out ResolvedMemoryPair pair,
            out PairErrorKind errorKind,
            out string error)
        {
            pair = default;
            errorKind = PairErrorKind.None;
            error = null;

            if (!TryParsePairIds(item, $"{caller}: {locationPrefix}", out string mainId, out string subId, out error))
            {
                errorKind = PairErrorKind.InvalidInput;
                return false;
            }

            var mainUser = inventory.FindById(mainId);
            if (mainUser == null)
            {
                errorKind = PairErrorKind.StateError;
                error = $"{caller}: main memory not found: {mainId}";
                return false;
            }
            var main = mainUser.Cast<IUserMemory>();
            if (!UserMemoryDataExtensions.HasContestInfo(main))
            {
                errorKind = PairErrorKind.StateError;
                error = $"{caller}: main memory lacks contest info: {mainId}";
                return false;
            }

            IUserMemory sub = null;
            if (!string.IsNullOrEmpty(subId))
            {
                if (subId == mainId)
                {
                    errorKind = PairErrorKind.InvalidInput;
                    error = $"{caller}: duplicate memory in pair: {mainId}";
                    return false;
                }
                var subUser = inventory.FindById(subId);
                if (subUser == null)
                {
                    errorKind = PairErrorKind.StateError;
                    error = $"{caller}: sub memory not found: {subId}";
                    return false;
                }
                sub = subUser.Cast<IUserMemory>();
                if (!UserMemoryDataExtensions.HasContestInfo(sub))
                {
                    errorKind = PairErrorKind.StateError;
                    error = $"{caller}: sub memory lacks contest info: {subId}";
                    return false;
                }
                if (sub.CharacterId != main.CharacterId || sub.PlanType != main.PlanType)
                {
                    errorKind = PairErrorKind.InvalidInput;
                    error = $"{caller}: incompatible pair {mainId} + {subId}";
                    return false;
                }
            }

            pair = new ResolvedMemoryPair(mainId, sub != null ? subId : "", main, sub);
            return true;
        }

        // Resolve native merged-slot exam strategy and power for candidate (main, sub) pairs
        // without mutating any game state or scanning the entire quadratic inventory product.
        internal static object ResolvePairs(JsonElement p)
        {
            if (p.ValueKind != JsonValueKind.Object || !p.TryGetProperty("pairs", out var pairsEl)
                || pairsEl.ValueKind != JsonValueKind.Array)
                throw new ArgumentException("pvp_resolve_pairs: pairs array required");

            int count = pairsEl.GetArrayLength();
            if (count == 0 || count > MaxResolvePairsBatch)
                throw new ArgumentException($"pvp_resolve_pairs: pairs length must be 1..{MaxResolvePairsBatch}");

            var inventory = UserDataManager.UserMemoryList
                ?? throw new InvalidOperationException("pvp_resolve_pairs: memory inventory unavailable");

            var results = new List<object>(count);
            foreach (var item in pairsEl.EnumerateArray())
            {
                if (item.ValueKind != JsonValueKind.Object)
                    throw new ArgumentException("pvp_resolve_pairs: each pair must be an object");

                if (!TryResolveMemoryPair(item, inventory, "pvp_resolve_pairs", "", out var pair, out var errKind, out string err))
                {
                    if (errKind == PairErrorKind.InvalidInput)
                        throw new ArgumentException(err);
                    throw new InvalidOperationException(err);
                }

                var slot = new ReadOnlyPvpRateSlot(pair.Main, pair.Sub);
                string examEffectType = SlotExtension.GetExamEffectTypeForExam(slot.Cast<ISlot>()).ToString();
                int power = PvpRateSlotExtension.CalcTotalPower(slot.Cast<IPvpRateSlot>());
                results.Add(new
                {
                    mainMemoryId = pair.MainId,
                    subMemoryId = pair.Sub != null ? pair.SubId : null,
                    examEffectType,
                    power
                });
            }
            return new { pairs = results };
        }

        private static bool TryReadOptionalGuardString(JsonElement p, string key, out string value, out string error)
        {
            value = null;
            error = null;
            if (!p.TryGetProperty(key, out var el))
                return true;
            if (el.ValueKind != JsonValueKind.String || string.IsNullOrWhiteSpace(el.GetString()))
            {
                error = $"pvp_apply_formation: {key} must be a non-empty string";
                return false;
            }
            value = el.GetString();
            return true;
        }

        private static bool TryBuildStagePlans(PvpRateConfig config, out ProducePlanType[] stagePlans, out string error)
        {
            int stageCount = config.Stages.Count;
            stagePlans = new ProducePlanType[stageCount];
            var hasStagePlan = new bool[stageCount];
            for (int i = 0; i < stageCount; i++)
            {
                var row = config.Stages[i];
                int idx = (int)row.StageType - 1;
                if (idx < 0 || idx >= stageCount || hasStagePlan[idx])
                {
                    error = "pvp_apply_formation: invalid stage rules";
                    return false;
                }
                stagePlans[idx] = row.PlanType;
                hasStagePlan[idx] = true;
            }
            error = null;
            return true;
        }

        private static ActionResult TryBuildStageTeam(
            JsonElement stageItem,
            int stageNum,
            ProducePlanType stagePlan,
            int unlockedCount,
            Il2CppSystem.Collections.Generic.IReadOnlyList<ReadOnlyPvpRateSlot> currentStageTeam,
            UserMemoryCollection inventory,
            HashSet<string> usedMemories,
            HashSet<string> usedMainIdols,
            HashSet<string> usedCharsGlobal,
            out Il2CppReferenceArray<ReadOnlyPvpRateSlot> teamSlots,
            out (string mainId, string subId)[] idsRow)
        {
            teamSlots = null;
            idsRow = null;

            if (!stageItem.TryGetProperty("slots", out var slotsEl) || slotsEl.ValueKind != JsonValueKind.Array)
                return ActionResult.Blocked($"pvp_apply_formation: stage {stageNum} slots array required");

            if (currentStageTeam == null)
                return ActionResult.Unavailable($"pvp_apply_formation: stage {stageNum} current unit unavailable");

            int rowLen = Count(currentStageTeam);
            if (unlockedCount < 1 || rowLen < unlockedCount)
                return ActionResult.Unavailable($"pvp_apply_formation: stage {stageNum} unlocked slot count mismatch");

            int inputSlotCount = slotsEl.GetArrayLength();
            if (inputSlotCount > unlockedCount)
                return ActionResult.Blocked($"pvp_apply_formation: stage {stageNum} exceeds unlocked slots ({unlockedCount})");

            var usedCharsStage = new HashSet<string>(StringComparer.Ordinal);
            teamSlots = new Il2CppReferenceArray<ReadOnlyPvpRateSlot>(rowLen);
            idsRow = new (string mainId, string subId)[rowLen];
            int populated = 0;

            int pos = 0;
            foreach (var slotEl in slotsEl.EnumerateArray())
            {
                if (slotEl.ValueKind == JsonValueKind.Null)
                {
                    teamSlots[pos] = ReadOnlyPvpRateSlot.Empty();
                    idsRow[pos] = ("", "");
                    pos++;
                    continue;
                }
                if (slotEl.ValueKind != JsonValueKind.Object)
                    return ActionResult.Blocked($"pvp_apply_formation: stage {stageNum} slot {pos + 1} must be an object or null");

                if (!TryResolveMemoryPair(
                    slotEl, inventory, "pvp_apply_formation", $"stage {stageNum} slot {pos + 1} ",
                    out var pair, out _, out string pairErr))
                    return ActionResult.Blocked(pairErr);

                if (stagePlan != ProducePlanType.Common && pair.Main.PlanType != stagePlan)
                    return ActionResult.Blocked($"pvp_apply_formation: stage {stageNum} plan mismatch for {pair.MainId}");
                if (!usedMemories.Add(pair.MainId))
                    return ActionResult.Blocked($"pvp_apply_formation: duplicate memory {pair.MainId}");
                if (!usedMainIdols.Add(pair.Main.IdolCardId))
                    return ActionResult.Blocked($"pvp_apply_formation: duplicate main idol card {pair.Main.IdolCardId}");
                if (!usedCharsStage.Add(pair.Main.CharacterId))
                    return ActionResult.Blocked($"pvp_apply_formation: duplicate character {pair.Main.CharacterId} on stage {stageNum}");
                if (usedCharsGlobal != null && !usedCharsGlobal.Add(pair.Main.CharacterId))
                    return ActionResult.Blocked($"pvp_apply_formation: cross-stage duplicate character {pair.Main.CharacterId}");
                if (pair.Sub != null && !usedMemories.Add(pair.SubId))
                    return ActionResult.Blocked($"pvp_apply_formation: duplicate memory {pair.SubId}");

                teamSlots[pos] = new ReadOnlyPvpRateSlot(pair.Main, pair.Sub);
                idsRow[pos] = (pair.MainId, pair.SubId);
                populated++;
                pos++;
            }

            while (pos < rowLen)
            {
                teamSlots[pos] = ReadOnlyPvpRateSlot.Empty();
                idsRow[pos] = ("", "");
                pos++;
            }

            if (populated == 0)
                return ActionResult.Blocked($"pvp_apply_formation: stage {stageNum} cannot be empty");

            return null;
        }

        private static ActionResult TryBuildFormationTeams(
            JsonElement stagesEl,
            ProducePlanType[] stagePlans,
            Il2CppSystem.Collections.Generic.IReadOnlyList<Il2CppSystem.Collections.Generic.IReadOnlyList<ReadOnlyPvpRateSlot>> currentTeams,
            RepeatedField<int> unlocked,
            UserMemoryCollection inventory,
            bool allowSameCharacter,
            out Il2CppReferenceArray<Il2CppReferenceArray<ReadOnlyPvpRateSlot>> builtTeams,
            out (string mainId, string subId)[][] targetIds)
        {
            int stageCount = stagePlans.Length;
            var usedMemories = new HashSet<string>(StringComparer.Ordinal);
            var usedMainIdols = new HashSet<string>(StringComparer.Ordinal);
            var usedCharsGlobal = allowSameCharacter ? null : new HashSet<string>(StringComparer.Ordinal);
            var seenStages = new bool[stageCount];

            builtTeams = new Il2CppReferenceArray<Il2CppReferenceArray<ReadOnlyPvpRateSlot>>(stageCount);
            targetIds = new (string mainId, string subId)[stageCount][];

            foreach (var stageItem in stagesEl.EnumerateArray())
            {
                if (stageItem.ValueKind != JsonValueKind.Object)
                    return ActionResult.Blocked("pvp_apply_formation: each stage must be an object");

                int stageNum = BridgeDispatch.Int(stageItem, "stage", -1);
                int idx = stageNum - 1;
                if (idx < 0 || idx >= stageCount || seenStages[idx])
                    return ActionResult.Blocked($"pvp_apply_formation: invalid or duplicate stage {stageNum}");
                seenStages[idx] = true;

                var err = TryBuildStageTeam(
                    stageItem, stageNum, stagePlans[idx], unlocked[idx], currentTeams[idx], inventory,
                    usedMemories, usedMainIdols, usedCharsGlobal,
                    out var teamSlots, out var idsRow);
                if (err != null) return err;

                builtTeams[idx] = teamSlots;
                targetIds[idx] = idsRow;
            }

            return null;
        }

        private static Il2CppSystem.Threading.CancellationToken CreateLinkedApplyCancellation(
            UnityEngine.Component presenter,
            out Il2CppSystem.Threading.CancellationTokenSource cancelCts,
            out Il2CppSystem.Threading.CancellationTokenSource linkedCts)
        {
            var screenCt = PresenterUtil.GetCt(presenter);
            cancelCts = null;
            linkedCts = null;
            try
            {
                cancelCts = new Il2CppSystem.Threading.CancellationTokenSource();
                linkedCts = Il2CppSystem.Threading.CancellationTokenSource.CreateLinkedTokenSource(screenCt, cancelCts.Token);
                return linkedCts.Token;
            }
            catch (Exception e)
            {
                BridgePlugin.SharedLog?.LogWarning(
                    "pvp_apply_formation: linked CancellationTokenSource unavailable, falling back to presenter token: "
                    + (e.InnerException?.Message ?? e.Message));
                try { linkedCts?.Dispose(); } catch { }
                try { cancelCts?.Dispose(); } catch { }
                linkedCts = null;
                cancelCts = null;
                return screenCt;
            }
        }

        private static object StartFormationApply(
            ContestScreenContext ctx,
            int stageCount,
            Il2CppReferenceArray<Il2CppReferenceArray<ReadOnlyPvpRateSlot>> builtTeams,
            (string mainId, string subId)[][] targetIds)
        {
            Il2CppSystem.Threading.CancellationTokenSource cancelCts = null;
            Il2CppSystem.Threading.CancellationTokenSource linkedCts = null;
            try
            {
                string reqId = Guid.NewGuid().ToString("N");
                UnityEngine.Component presenter = ctx.IsEditScreen ? (UnityEngine.Component)ctx.EditScreen : ctx.TopScreen;
                var ct = CreateLinkedApplyCancellation(presenter, out cancelCts, out linkedCts);

                UniTask.Awaiter awaiter;
                if (ctx.IsEditScreen)
                {
                    awaiter = ctx.EditModel.SetAutoUnitAsync(builtTeams, ct).GetAwaiter();
                }
                else
                {
                    var editable = EditablePvpRateUnit.Empty();
                    var list = new Il2CppSystem.Collections.Generic.List<Il2CppReferenceArray<ReadOnlyPvpRateSlot>>(stageCount);
                    for (int i = 0; i < stageCount; i++) list.Add(builtTeams[i]);
                    editable.SetTeams(list.Cast<Il2CppSystem.Collections.Generic.IReadOnlyList<Il2CppReferenceArray<ReadOnlyPvpRateSlot>>>());
                    awaiter = PvpRateUtility.SendUpdateUserPvpRateUnitAsync(
                        editable.Cast<IPvpRateUnit>(), DeckRecommendType.Manual, ct).GetAwaiter();
                }

                pendingApply = new PendingApply(
                    reqId,
                    Environment.TickCount64 + ApplyTimeoutMs,
                    ctx.IsEditScreen,
                    ctx.TopScreen,
                    ctx.EditScreen,
                    targetIds,
                    awaiter,
                    cancelCts,
                    linkedCts);
                return new
                {
                    status = "requested",
                    message = "pvp formation update requested",
                    requestId = reqId
                };
            }
            catch (Exception e)
            {
                pendingApply = null;
                try { linkedCts?.Dispose(); } catch { }
                try { cancelCts?.Dispose(); } catch { }
                return ActionResult.Failed("pvp_apply_formation failed: " + (e.InnerException?.Message ?? e.Message));
            }
        }

        // Guarded write: validate every hard contest rule against live game state on the main thread,
        // then submit the complete multi-stage formation via the game's native update flow.
        internal static object ApplyFormation(JsonElement p)
        {
            if (pendingApply != null)
                return ActionResult.Blocked(pendingApply.TimedOut
                    ? "previous pvp formation update timed out and is still settling"
                    : "pvp formation update already in progress");

            if (p.ValueKind != JsonValueKind.Object)
                return ActionResult.Blocked("pvp_apply_formation: object payload required");

            if (!p.TryGetProperty("expectedLayer", out var layerEl)
                || layerEl.ValueKind != JsonValueKind.String
                || layerEl.GetString() != "(none)")
                return ActionResult.Blocked("pvp_apply_formation: expectedLayer must be \"(none)\"");

            if (!TryResolveContestScreen("pvp_apply_formation", GameReaders.TopScreen(), requireRivals: false,
                out var ctx, out bool screenUnavailable, out string screenError))
                return screenUnavailable ? ActionResult.Unavailable(screenError) : ActionResult.Blocked(screenError);

            var config = UserDataManager.PvpRateConfig;
            var user = UserDataManager.UserPvpRate;
            var inventory = UserDataManager.UserMemoryList;
            if (config == null || config.Stages == null || config.Stages.Count == 0
                || user?.SlotUnlock?.SlotCountPerStage == null || inventory == null)
                return ActionResult.Unavailable("pvp_apply_formation: contest rules or memory inventory unavailable");

            int stageCount = config.Stages.Count;
            var unlocked = user.SlotUnlock.SlotCountPerStage;
            if (unlocked.Count < stageCount)
                return ActionResult.Unavailable("pvp_apply_formation: unlocked slot rules unavailable");

            if (!TryReadOptionalGuardString(p, "expectedMasterHash", out string expectedMasterHash, out string guardErr))
                return ActionResult.Blocked(guardErr);
            if (expectedMasterHash != null && expectedMasterHash != MasterManager.MasterVersion)
                return ActionResult.Blocked("pvp_apply_formation: master version changed");

            if (!TryReadOptionalGuardString(p, "expectedConfigId", out string expectedConfigId, out guardErr))
                return ActionResult.Blocked(guardErr);
            if (expectedConfigId != null && expectedConfigId != config.Id)
                return ActionResult.Blocked("pvp_apply_formation: contest season config changed");

            if (!p.TryGetProperty("stages", out var stagesEl) || stagesEl.ValueKind != JsonValueKind.Array)
                return ActionResult.Blocked("pvp_apply_formation: stages array required");
            if (stagesEl.GetArrayLength() != stageCount)
                return ActionResult.Blocked($"pvp_apply_formation: expected {stageCount} stages");

            var currentTeams = ctx.CurrentUnit.Teams;
            if (currentTeams == null || Count(currentTeams) != stageCount)
                return ActionResult.Unavailable("pvp_apply_formation: current unit stages do not match rules");

            if (!TryBuildStagePlans(config, out var stagePlans, out string planError))
                return ActionResult.Unavailable(planError);

            bool allowSameCharacter = PvpRateUtility.IsValidPvpRateSameCharacterDeckConditionSet();
            var buildErr = TryBuildFormationTeams(
                stagesEl, stagePlans, currentTeams, unlocked, inventory, allowSameCharacter,
                out var builtTeams, out var targetIds);
            if (buildErr != null) return buildErr;

            if (MatchesTargetIds(ctx.CurrentUnit, targetIds) && IsCurrentUnit(ctx.CurrentUnit))
            {
                return new
                {
                    status = "completed",
                    message = "pvp formation already matches",
                    alreadyMatched = true
                };
            }

            return StartFormationApply(ctx, stageCount, builtTeams, targetIds);
        }

        private static bool TryReadMemoryId(IUserMemory memory, out string memoryId)
        {
            if (memory == null)
            {
                memoryId = "";
                return true;
            }
            var userMemory = memory.TryCast<UserMemory>();
            if (userMemory == null || string.IsNullOrEmpty(userMemory.UserMemoryId))
            {
                memoryId = null;
                return false;
            }
            memoryId = userMemory.UserMemoryId;
            return true;
        }

        private static bool MatchesTargetIds(ReadOnlyPvpRateUnit unit, (string mainId, string subId)[][] targetIds)
        {
            var teams = unit?.Teams;
            if (teams == null || Count(teams) != targetIds.Length) return false;
            for (int i = 0; i < targetIds.Length; i++)
            {
                var team = teams[i];
                if (team == null || Count(team) != targetIds[i].Length) return false;
                for (int j = 0; j < targetIds[i].Length; j++)
                {
                    var slot = team[j];
                    if (!TryReadMemoryId(slot?.MainMemory, out string curMain)
                        || !TryReadMemoryId(slot?.SubMemory, out string curSub))
                        return false;
                    if (curMain != targetIds[i][j].mainId || curSub != targetIds[i][j].subId)
                        return false;
                }
            }
            return true;
        }

        // A historical request does not carry the current season's AI settings.
        // Never attach today's decks to an unrelated battle or require a live season for replay.
        private static object CurrentRules(BattleRequest request)
        {
            var config = UserDataManager.PvpRateConfig;
            var user = UserDataManager.UserPvpRate;
            if (config == null || user?.SlotUnlock == null || config.ExamSettingId != request.ExamSettingId
                || string.IsNullOrEmpty(request.MasterHash) || request.MasterHash != MasterManager.MasterVersion
                || request.AppVersion != MainThreadPump.CachedAppVersion || config.Stages.Count != request.Stages.Count)
                return null;
            return ReadRules(config, user, new ExamParameterBonusCalculator[config.Stages.Count], request);
        }

        private static object ReadRules(PvpRateConfig config, UserPvpRate user, ExamParameterBonusCalculator[] calculators,
            BattleRequest request = null)
        {
            var unlocked = user.SlotUnlock.SlotCountPerStage;
            var stages = new object[calculators.Length];
            for (int i = 0; i < stages.Length; i++)
            {
                var row = config.Stages[i];
                int stage = (int)row.StageType;
                var effective = new PvpRateStageConfig(config, i);
                if (request != null)
                {
                    var battle = request.Stages[stage - 1];
                    if (row.Turn != battle.LimitTurn || row.ProduceExamGimmickEffectGroupId != battle.ProduceExamGimmickEffectGroupId
                        || effective.Vocal != battle.Vocal || effective.Dance != battle.Dance || effective.Visual != battle.Visual)
                        return null;
                }
                var calculator = new ExamParameterBonusCalculator(effective.Cast<IExamBattleConfig>());
                calculators[stage - 1] = calculator;
                string scoreConfigId = effective.ProduceExamBattleScoreConfigId;
                var curve = calculator.ProduceExamBattleScoreConfigs;
                var scoreTable = new object[Count(curve)];
                for (int j = 0; j < scoreTable.Length; j++)
                {
                    var point = curve[j];
                    scoreTable[j] = new { point.Parameter, point.VocalPermil, point.DancePermil, point.VisualPermil };
                }
                var items = row.ProduceItems;
                var itemIds = new string[items.Count];
                for (int j = 0; j < itemIds.Length; j++) itemIds[j] = items[j].Id;
                stages[i] = new
                {
                    stage, unlockedSlots = unlocked[stage - 1], planType = row.PlanType.ToString(), row.Turn,
                    effective.Vocal, effective.Dance, effective.Visual, scoreConfigId, scoreTable, itemIds,
                    penaltyMinPermil = MasterManager.Setting.ProduceExamBattleScorePenaltyMinPermil,
                    penaltyMaxPermil = MasterManager.Setting.ProduceExamBattleScorePenaltyMaxPermil,
                    gimmickId = row.ProduceExamGimmickEffectGroupId
                };
            }

            var setting = config.GetExamSetting()?.Cast<IExamSetting>();
            if (setting == null)
            {
                if (request != null) return null;
                throw new InvalidOperationException("pvp_state: current exam setting unavailable");
            }
            var decks = config.GetPvpRateCommonProduceCard(null);
            var commonDecks = new object[decks.Count];
            for (int i = 0; i < commonDecks.Length; i++)
            {
                var deck = decks[i];
                var plan = deck.PlanType;
                commonDecks[i] = new
                {
                    planType = plan.ToString(), cards = ReadCards(deck.ProduceCards),
                    searchTurns = ExamDepthFirstSearchSimulator.GetCalculateTurn(setting, plan),
                    searchCommands = ExamDepthFirstSearchSimulator.GetCalculateCommand(setting, plan)
                };
            }
            return new
            {
                appVersion = MainThreadPump.CachedAppVersion, masterHash = MasterManager.MasterVersion,
                configId = config.Id, config.ExamSettingId, config.ExamBattleFirstRankBonusPermil,
                searchVersion = ExamDepthFirstSearchSimulator.GetExamDepthFirstSearchVersionType(setting).ToString(),
                commonDecks, stages
            };
        }

        private sealed class Preview
        {
            internal readonly int Grade;
            internal readonly object Rules, Own;
            internal readonly ExamParameterBonusCalculator[] Calculators;
            internal readonly string Guard;

            internal Preview(int grade, object rules, object own, ExamParameterBonusCalculator[] calculators, string guard)
            {
                Grade = grade;
                Rules = rules;
                Own = own;
                Calculators = calculators;
                Guard = guard;
            }
        }

        private static string Digest(object data) =>
            Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(data, BridgeServer.JsonOpts)));

        private static Preview ReadLineup(ReadOnlyPvpRateUnit unit, bool includeMemories, int remainingChallenges)
        {
            var config = UserDataManager.PvpRateConfig;
            var user = UserDataManager.UserPvpRate;
            if (config == null || config.Stages == null || config.Stages.Count == 0
                || user?.SlotUnlock?.SlotCountPerStage == null
                || user.SlotUnlock.SlotCountPerStage.Count < config.Stages.Count)
                throw new InvalidOperationException("pvp_state: current contest rules unavailable");
            var calculators = new ExamParameterBonusCalculator[config.Stages.Count];
            var rules = ReadRules(config, user, calculators);
            var active = includeMemories ? new Dictionary<string, object>() : null;
            var conversions = new List<object>();
            foreach (var pair in UserDataManager.UserProduceCardConversionList.GetAll())
                if (pair.Enable) conversions.Add(new { pair.BeforeProduceCardId, pair.AfterProduceCardId });
            int supportBonusPermyriad = UserDataManager.UserSupportCardList.GetSupportBonusPermyriad();
            bool allowSameCharacter = PvpRateUtility.IsValidPvpRateSameCharacterDeckConditionSet();
            var source = unit.Teams;
            if (source == null || Count(source) != calculators.Length)
                throw new InvalidOperationException("pvp_state: contest unit stages do not match current rules");
            var teams = new object[Count(source)];
            for (int i = 0; i < teams.Length; i++)
            {
                var team = source[i] ?? throw new InvalidOperationException($"pvp_state: stage {i + 1} lineup unavailable");
                var slots = new object[Count(team)];
                for (int j = 0; j < slots.Length; j++)
                    slots[j] = ReadSlot(team[j]?.Cast<IPvpRateSlot>(), calculators[i], supportBonusPermyriad, null, active);
                teams[i] = new { stage = i + 1, slots };
            }
            int power = unit.TotalPower;
            object own = new { power, conversions, teams, supportBonusPermyriad, allowSameCharacter };
            var season = UserDataManager.PvpRateSeasonTop;
            var owner = UserDataManager.User?.ServerUserId;
            // Bind the actual matched batch and both teams, not the opponent's displayed
            // name or power. Neither account identifier is returned to the client.
            string guard = null;
            if (season != null && !string.IsNullOrEmpty(owner) && !string.IsNullOrEmpty(MasterManager.MasterVersion)
                && !string.IsNullOrEmpty(config.Id) && user.RivalMatchTime > 0 && teams.Length == calculators.Length
                && IsCurrentUnit(unit))
                guard = Digest(new
                {
                    owner, user.RivalMatchTime, user.Grade, season.CurrentSeasonStartTime,
                    remainingChallenges, rules, own
                });

            // Bench changes cannot invalidate the active lineup. Don't iterate the
            // inventory on ordinary reads or while rechecking a challenge.
            if (includeMemories)
            {
                var inventory = UserDataManager.UserMemoryList;
                var memories = new List<object>(inventory.Count);
                foreach (var entry in inventory.GetAll())
                {
                    var memory = entry.Cast<IUserMemory>();
                    if (!UserMemoryDataExtensions.HasContestInfo(memory)) continue;
                    if (!active.TryGetValue(entry.UserMemoryId, out var row))
                        row = ReadMemory(memory, true);
                    memories.Add(row);
                }
                own = new { power, conversions, teams, supportBonusPermyriad, allowSameCharacter, memories };
            }
            return new Preview((int)user.Grade, rules, own, calculators, guard);
        }

        // A presenter can retain the old unit after an edit. Check its selected
        // memories against the transaction, including empty and locked slots.
        private static bool IsCurrentUnit(ReadOnlyPvpRateUnit unit)
        {
            var saved = UserDataManager.UserPvpRateUnit?.StageFormations;
            var teams = unit?.Teams;
            if (saved == null || teams == null || saved.Count != Count(teams)) return false;
            var seen = new bool[saved.Count];
            for (int i = 0; i < seen.Length; i++)
            {
                var stage = saved[i];
                int index = (int)stage.Stage - 1;
                if (index < 0 || index >= seen.Length || seen[index]) return false;
                seen[index] = true;
                var team = teams[index];
                var slots = stage.Slots;
                if (team == null || slots == null) return false;
                int count = Count(team), savedCount = slots.Count;
                bool populated = false;
                for (int j = 0; j < Math.Max(count, savedCount); j++)
                {
                    var slot = j < count ? team[j] : null;
                    var ids = j < savedCount ? slots[j] : null;
                    var main = slot?.MainMemory;
                    var sub = slot?.SubMemory;
                    if ((main == null && sub != null) || !MatchesMemory(main, ids?.MainUserMemoryId)
                        || !MatchesMemory(sub, ids?.SubUserMemoryId)) return false;
                    populated |= main != null;
                }
                if (!populated) return false;
            }
            return true;
        }

        private static bool MatchesMemory(IUserMemory selected, string id)
        {
            if (selected == null) return string.IsNullOrEmpty(id);
            if (string.IsNullOrEmpty(id)) return false;
            var current = UserDataManager.UserMemoryList?.FindById(id);
            var selectedUser = selected.TryCast<UserMemory>();
            return current != null && selectedUser != null && current.Equals(selectedUser);
        }

        internal static bool MatchesLineup(ReadOnlyPvpRateUnit unit, PvpRateRival rival, string expected)
        {
            var season = UserDataManager.PvpRateSeasonTop;
            var user = UserDataManager.UserPvpRate;
            int remainingChallenges = UserDataManager.ChallengePoint?.Value ?? 0;
            if (unit == null || rival == null || season?.StatusType != SeasonStatus.InTerm
                || remainingChallenges <= 0 || user?.PhaseType != Phase.MatchedRivals
                || !user.IsInitializedCurrentSeason || UserDataManager.PvpRateConfig == null || user.SlotUnlock == null)
                return false;
            var preview = ReadLineup(unit, false, remainingChallenges);
            if (preview.Guard == null) return false;
            ReadRival(rival, preview, out string current);
            return current != null && (expected == null || current == expected);
        }

        private static object ReadRival(PvpRateRival rival, Preview preview, out string lineupGuard)
        {
            string slot = rival.RivalType.ToString().ToLowerInvariant();
            string name = rival.Profile?.Name ?? "";
            int power = rival.TotalPower;
            lineupGuard = null;
            if (preview == null) return new { slot, userId = "", name, power };

            var calculators = preview.Calculators;

            var formations = rival.Formations;
            var teams = new object[formations.Count];
            bool complete = teams.Length == calculators.Length;
            var seen = new bool[calculators.Length];
            for (int i = 0; i < teams.Length; i++)
            {
                var formation = formations[i];
                int stage = (int)formation.Stage;
                if (stage <= 0 || stage > seen.Length || seen[stage - 1])
                    throw new InvalidOperationException("pvp_state: invalid rival stage");
                seen[stage - 1] = true;
                var members = formation.Slots;
                var slots = new object[members.Count];
                bool populated = false;
                for (int j = 0; j < slots.Length; j++)
                {
                    var member = members[j];
                    slots[j] = ReadSlot(member.Cast<IPvpRateSlot>(), calculators[stage - 1], member.SupportBonusPermyriad, member);
                    populated |= slots[j] != null;
                }
                complete &= populated;
                teams[i] = new { stage, slots };
            }
            string identity = rival.Profile?.PublicUserId;
            if (complete && preview.Guard != null && !string.IsNullOrEmpty(identity))
                lineupGuard = Digest(new { preview.Guard, identity, slot, name, power, rival.EarnedRate, rival.IsNpc, teams });
            return new { slot, userId = "", name, power, rival.EarnedRate, rival.IsNpc, teams, lineupGuard };
        }

        private static object ReadSlot(IPvpRateSlot member, ExamParameterBonusCalculator calculator, int supportBonusPermyriad,
            RivalSlot rival, Dictionary<string, object> active = null)
        {
            var slot = member?.Cast<ISlot>();
            var main = slot?.MainMemory;
            if (main == null) return null; // Preserve the index of an unoccupied slot.
            // Let the native slot resolver settle restricted duplicates. Two
            // identically named copies may have completely different growths.
            var stats = PvpRateUnitUtility.CalcExamParameter(main, slot.SubMemories);
            int vocal = stats.Vocal, dance = stats.Dance, visual = stats.Visual;
            var cards = stats.ProduceCards;
            var memoryCards = new object[Count(cards)];
            for (int i = 0; i < memoryCards.Length; i++)
            {
                var card = cards[i];
                int customizeCount = card.CustomizeCount;
                var effects = card.CustomizeGrowEffectList;
                var grows = effects == null ? Array.Empty<string>() : new string[Count(effects)];
                for (int j = 0; j < grows.Length; j++) grows[j] = effects[j].Id;
                if (customizeCount > 0 && grows.Length == 0)
                    throw new InvalidOperationException($"unresolved merged card {card.Id}");
                memoryCards[i] = new { card.Id, card.UpgradeCount, customizeCount, customizeGrowEffectIds = grows };
            }
            var items = stats.ProduceItems;
            var memoryItemIds = new string[Count(items)];
            for (int i = 0; i < memoryItemIds.Length; i++) memoryItemIds[i] = items[i].Id;
            // Snapshot the native preview, not the rounded in-battle bonus. The
            // generic IL2CPP tuple getters do not reliably preserve distinct axes.
            var bonus = calculator.Calculate(vocal, dance, visual, supportBonusPermyriad);
            // Opponents have per-slot overrides. Never use this account's conversion list for them.
            object[] conversions = null;
            if (rival != null)
            {
                var pairs = rival.ProduceCardConversions;
                conversions = new object[pairs.Count];
                for (int i = 0; i < conversions.Length; i++)
                {
                    var pair = pairs[i];
                    conversions[i] = new { pair.BeforeProduceCardId, pair.AfterProduceCardId };
                }
            }
            return new
            {
                main = ReadMemory(main, rival == null, active), sub = ReadMemory(member.SubMemory, rival == null, active),
                isDefault = rival?.IsDefault, conversions,
                power = PvpRateSlotExtension.CalcTotalPower(member), supportBonusPermyriad,
                examEffectType = SlotExtension.GetExamEffectTypeForExam(slot).ToString(),
                vocal, dance, visual, stats.Stamina, memoryCards, memoryItemIds,
                vocalBonusPermil = bonus.VocalPermil, danceBonusPermil = bonus.DancePermil, visualBonusPermil = bonus.VisualPermil
            };
        }

        // Read the displayed result only. No history fetch, replay or battle start.
        // A completed battle's seeds and selections are never part of a preview.
        private static object ReadResult(ContestProgressData data)
        {
            var request = data?.ExamBattleAutoRequest;
            var results = data?.MatchData;
            if (request == null || results == null || results.Count == 0 || results.Count != request.Stages.Count)
                throw new InvalidOperationException("pvp_state: incomplete contest result");

            var stages = new object[results.Count];
            for (int i = 0; i < stages.Length; i++)
            {
                var row = request.Stages[i];
                var match = results[i];
                stages[i] = new
                {
                    stage = i + 1, row.LimitTurn, row.Vocal, row.Dance, row.Visual,
                    gimmickId = row.ProduceExamGimmickEffectGroupId,
                    own = ReadPlayers(match.UserCharacters), rival = ReadPlayers(match.RivalCharacters),
                    match.UserBattleScore, match.RivalBattleScore, match.UserWinBonus, match.RivalWinBonus,
                    match.UserTotalScore, match.RivalTotalScore, match.IsWin
                };
            }
            return new
            {
                request.AppVersion, request.MasterVersion, request.MasterHash, request.ExamSettingId,
                request.Vocal, request.Dance, request.Visual, data.IsValidVersion,
                data.IsHistory, data.IsRehearsal, data.IsWin, stages
            };
        }

        private static object[] ReadPlayers(Il2CppSystem.Collections.Generic.List<ContestMatchCharacterData> members)
        {
            var players = new object[members.Count];
            for (int i = 0; i < players.Length; i++)
            {
                var player = members[i];
                if (player.IsEmptyData()) continue;
                var actor = player.CharacterData;
                var selected = player.SelectedIndexList;
                int[] selections = selected == null ? null : new int[selected.Length];
                if (selected != null)
                    for (int j = 0; j < selections.Length; j++) selections[j] = selected[j];
                players[i] = new
                {
                    actor.CharacterId, actor.IdolCardId, planType = actor.PlanType.ToString(),
                    examEffectType = actor.ExamEffectType.ToString(), actor.Power, actor.Seed,
                    actor.Vocal, actor.Dance, actor.Visual, actor.MaxStamina,
                    actor.VocalBonusPermil, actor.DanceBonusPermil, actor.VisualBonusPermil,
                    cards = ReadCards(actor.ProduceCards), itemIds = CopyIds(actor.ProduceItemIds),
                    customizeItemIds = CopyIds(actor.ProduceCustomizeItemIds), selections,
                    player.Rank, player.Score, vocalScore = player.Vocal, danceScore = player.Dance, visualScore = player.Visual
                };
            }
            return players;
        }

        private static string[] CopyIds(RepeatedField<string> ids)
        {
            var result = new string[ids.Count];
            for (int i = 0; i < result.Length; i++) result[i] = ids[i];
            return result;
        }

        private static object ReadMemory(IUserMemory memory, bool own, Dictionary<string, object> active = null)
        {
            if (memory == null) return null;
            var user = own ? memory.Cast<UserMemory>() : null;
            var rival = own ? null : memory.Cast<RivalMemory>();
            string memoryId = user?.UserMemoryId ?? "";
            if (own && memoryId.Length == 0)
                throw new InvalidOperationException("pvp_state: own memory ID missing");
            // Use the same resolver as the live stage; an idol's plan alone is
            // insufficient to distinguish native exam strategies.
            var single = new ReadOnlyPvpRateSlot(memory, null);
            string examEffectType = SlotExtension.GetExamEffectTypeForExam(single.Cast<ISlot>()).ToString();
            var cards = user != null ? user.ExamBattleProduceCards : rival.ExamBattleProduceCards;
            var items = user != null ? user.ExamBattleProduceItemIds : rival.ExamBattleProduceItemIds;
            var itemIds = CopyIds(items);
            var result = new
            {
                memoryId, examEffectType, memory.CharacterId, memory.IdolCardId, planType = memory.PlanType.ToString(), memory.Power,
                idolCardLevelLimitRank = (int)memory.IdolCardLevelLimitRank,
                idolCardPotentialRank = (int)memory.IdolCardPotentialRank, memory.IsPrimaStella,
                memory.Vocal, memory.Dance, memory.Visual, memory.Stamina, cards = ReadCards(cards), itemIds
            };
            if (active != null) active[memoryId] = result;
            return result;
        }

        private static object[] ReadCards(RepeatedField<Card> cards)
        {
            var result = new object[cards.Count];
            for (int i = 0; i < result.Length; i++)
            {
                var card = cards[i];
                var customizes = ReadBranches(card.Customizes);
                var freeCustomizes = ReadBranches(card.FreeCustomizes);
                // Preserve both the purchased path and the game's resolved effects. Neither
                // the number of upgrades nor a customization ID is a grow-effect ID.
                int customizeCount = 0;
                IReadOnlyList<string> customizeGrowEffectIds = Array.Empty<string>();
                if (customizes.Length != 0 || freeCustomizes.Length != 0)
                {
                    var data = card.GetProduceCard() ?? throw new InvalidOperationException($"unresolved card {card.Id}");
                    customizeCount = data.CustomizeCount;
                    customizeGrowEffectIds = DeckForecast.GrowIds(data, customizeCount, false);
                }
                result[i] = new { card.Id, card.UpgradeCount, customizes, freeCustomizes, customizeCount, customizeGrowEffectIds };
            }
            return result;
        }

        private static object[] ReadBranches(RepeatedField<Customize> rows)
        {
            if (rows.Count == 0) return Array.Empty<object>();
            var branches = new object[rows.Count];
            for (int i = 0; i < branches.Length; i++)
            {
                var row = rows[i];
                branches[i] = new { row.Id, row.CustomizeCount };
            }
            return branches;
        }
    }
}
