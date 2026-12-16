using System;
using System.Collections.Generic;
using System.Security.Cryptography;
using System.Text.Json;
using Campus.Common.Data;
using Campus.Common.Proto.Client.Api;
using Campus.Common.Proto.Client.Master;
using Campus.Common.Proto.Client.Transaction;
using Campus.Common.User;
using Campus.InGame;
using Campus.InGame.Contest;
using Campus.InGame.Exam;
using Campus.OutGame;
using Google.Protobuf.Collections;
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

        internal static object ReadState(bool includeLineups, bool includeResult, bool includeMemories)
        {
            if (includeMemories && !includeLineups)
                throw new ArgumentException("pvp_state: includeMemories requires includeLineups");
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
            {
                if (includeLineups) throw new ArgumentException("pvp_state: select lineups or result, not both");
                if ((screen?.TryCast<ContestHistoryResultScreenPresenter>() == null
                        && screen?.TryCast<ContestTotalResultScreenPresenter>() == null
                        && screen?.TryCast<ContestLogTopScreenPresenter>() == null)
                    || GameReaders.DetectLoading() || Campus.Common.ScreenLayerManager.Instance.HasActive
                    || !ContestManager.ExistInstance)
                    throw new InvalidOperationException("pvp_state: open a completed contest result");
                var data = ContestManager.Instance.ProgressData;
                var battle = ReadResult(data);
                return new
                {
                    remainingChallenges, rank, rate, rivals = Array.Empty<object>(), battle,
                    rules = CurrentRules(data.ExamBattleAutoRequest)
                };
            }

            var rows = model?.Rivals;
            var rivals = new object[rows == null ? 0 : Count(rows)];
            if (!includeLineups)
            {
                for (int i = 0; i < rivals.Length; i++) rivals[i] = ReadRival(rows[i], null, out _);
                return new { remainingChallenges, rank, rate, rivals };
            }

            // Covered presenters survive screen changes. Never combine their cached
            // opponents with another season's rules or a newly edited unit.
            if (rows == null || model.CurrentUnit == null || season == null || GameReaders.DetectLoading()
                || Campus.Common.ScreenLayerManager.Instance.HasActive)
                throw new InvalidOperationException("pvp_state: wait for the unobstructed PvpRateTop screen");

            var preview = ReadLineup(model.CurrentUnit, includeMemories, remainingChallenges);
            for (int i = 0; i < rivals.Length; i++) rivals[i] = ReadRival(rows[i], preview, out _);
            return new { remainingChallenges, rank, rate, preview.Grade, preview.Rules, preview.Own, rivals };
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
            if (config == null || user?.SlotUnlock == null || config.Stages.Count == 0)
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
            var teams = new object[Count(source)];
            for (int i = 0; i < teams.Length; i++)
            {
                var team = source[i];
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
            var teams = unit.Teams;
            if (saved == null || saved.Count != Count(teams)) return false;
            var seen = new bool[saved.Count];
            for (int i = 0; i < seen.Length; i++)
            {
                var stage = saved[i];
                int index = (int)stage.Stage - 1;
                if (index < 0 || index >= seen.Length || seen[index]) return false;
                seen[index] = true;
                var team = teams[index];
                var slots = stage.Slots;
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
            return current != null && current.Equals(selected.Cast<UserMemory>());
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
