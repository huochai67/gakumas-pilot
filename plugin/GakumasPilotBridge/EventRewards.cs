using System;
using System.Collections.Generic;
using Campus.Common.Master;
using Campus.Common.Proto.Client.Enums;
using Campus.Common.Proto.Client.Master;
using Campus.Common.Proto.Client.Transaction;
using Campus.InGame.Schedule;
using Stat = Campus.Common.Proto.Client.Enums.ProduceParameterType;
using Step = Campus.Common.Proto.Client.Enums.ProduceStepType;
using Effects = Il2CppSystem.Collections.Generic.List<Campus.Common.Proto.Client.Master.ProduceEffect>;

namespace GakumasPilotBridge
{
    internal sealed class EventRewards
    {
        private readonly LessonRewards inventory;
        private readonly Dictionary<int, Position> positions = new();
        private static readonly Dictionary<(string Version, string ProduceId), (int? Outing, int? OutingFree, int? SchoolCost)> scenarioDefaultsCache = new();

        internal static void ReadScenarioEventDefaults(
            string produceId,
            out int? outingRecoveryPermil,
            out int? outingFreeRecoveryPermil,
            out int? eventSchoolStaminaCost)
        {
            outingRecoveryPermil = null;
            outingFreeRecoveryPermil = null;
            eventSchoolStaminaCost = null;
            string version = "";
            try { version = MasterManager.MasterVersion ?? ""; } catch { }
            string keyId = produceId ?? "";
            if (scenarioDefaultsCache.TryGetValue((version, keyId), out var cached))
            {
                outingRecoveryPermil = cached.Outing;
                outingFreeRecoveryPermil = cached.OutingFree;
                eventSchoolStaminaCost = cached.SchoolCost;
                return;
            }
            try
            {
                var all = MasterManager.ProduceStepEventDetailMaster?
                    .GetAllWithSortByKey((Campus.Common.Master.ProduceStepEventDetailSortType)0);
                if (all == null) return;
                string token = string.IsNullOrEmpty(keyId) ? "" : keyId.Replace('-', '_');
                var outingScoped = new List<int>();
                var outingAny = new List<int>();
                var freeScoped = new List<int>();
                var freeAny = new List<int>();
                var schoolScoped = new List<int>();
                var schoolAny = new List<int>();
                for (int i = 0; i < all.Count; i++)
                {
                    var detail = all[i];
                    if (detail == null) continue;
                    try
                    {
                        string id = detail.Id ?? "";
                        bool matched = token.Length > 0 && id.Contains(token, StringComparison.OrdinalIgnoreCase);
                        var rows = detail.ProduceStepEventSuggestions;
                        if (rows == null || rows.Count == 0) continue;
                        if (detail.EventType == ProduceEventType.Activity)
                        {
                            double bestPaid = 0, bestFree = 0;
                            double baseRec = SumRecoverPermil(detail.ProduceEffects, 1.0);
                            bool baseHasPpCost = HasPointCost(detail.ProduceEffects);
                            for (int j = 0; j < rows.Count; j++)
                            {
                                var row = rows[j];
                                if (row == null || row.StepType != Step.Unknown) continue;
                                double rec = baseRec + SuggestionRecoverPermil(row);
                                if (rec <= 0) continue;
                                if (rec > bestPaid) bestPaid = rec;
                                bool isFree = row.ProducePoint <= 0 && !baseHasPpCost
                                    && !HasPointCost(row.ProduceEffects)
                                    && !HasPointCost(row.SuccessProduceEffects)
                                    && !HasPointCost(row.FailProduceEffects);
                                if (isFree && rec > bestFree) bestFree = rec;
                            }
                            if (bestPaid > 0)
                            {
                                int rounded = Math.Clamp((int)Math.Round(bestPaid), 0, 1000);
                                outingAny.Add(rounded);
                                if (matched) outingScoped.Add(rounded);
                            }
                            if (bestFree > 0)
                            {
                                int rounded = Math.Clamp((int)Math.Round(bestFree), 0, 1000);
                                freeAny.Add(rounded);
                                if (matched) freeScoped.Add(rounded);
                            }
                        }
                        else if (detail.EventType == ProduceEventType.School)
                        {
                            for (int j = 0; j < rows.Count; j++)
                            {
                                var row = rows[j];
                                if (row == null || row.StepType != Step.Unknown) continue;
                                if (row.Stamina > 0)
                                {
                                    schoolAny.Add(row.Stamina);
                                    if (matched) schoolScoped.Add(row.Stamina);
                                }
                            }
                        }
                    }
                    catch (Il2CppInterop.Runtime.Il2CppException) { }
                    catch (Exception) { }
                }
                outingRecoveryPermil = Median(outingScoped.Count > 0 ? outingScoped : outingAny);
                outingFreeRecoveryPermil = Median(freeScoped.Count > 0 ? freeScoped : freeAny);
                if (outingRecoveryPermil.HasValue && outingFreeRecoveryPermil.HasValue
                    && outingRecoveryPermil.Value < outingFreeRecoveryPermil.Value)
                {
                    outingRecoveryPermil = outingFreeRecoveryPermil;
                }
                eventSchoolStaminaCost = Median(schoolScoped.Count > 0 ? schoolScoped : schoolAny);
                scenarioDefaultsCache[(version, keyId)] = (outingRecoveryPermil, outingFreeRecoveryPermil, eventSchoolStaminaCost);
            }
            catch (Il2CppInterop.Runtime.Il2CppException) { }
            catch (Exception) { }
        }

        private static int? Median(List<int> values)
        {
            if (values == null || values.Count == 0) return null;
            values.Sort();
            int mid = values.Count / 2;
            return values.Count % 2 == 1
                ? values[mid]
                : (int)Math.Round((values[mid - 1] + values[mid]) / 2.0);
        }

        private static double SuggestionRecoverPermil(ProduceStepEventSuggestion row)
        {
            double rec = SumRecoverPermil(row.ProduceEffects, 1.0);
            if (row.AlwaysSuccessful && row.SuccessProduceEffectIds.Count == 0) return rec;
            double success = row.AlwaysSuccessful ? 1.0 : Math.Clamp(row.SuccessProbabilityPermyriad / 10000.0, 0, 1);
            if (success > 0) rec += SumRecoverPermil(row.SuccessProduceEffects, success);
            if (success < 1) rec += SumRecoverPermil(row.FailProduceEffects, 1.0 - success);
            return rec;
        }

        private static double SumRecoverPermil(Effects effects, double weight)
        {
            double total = 0;
            if (effects == null) return 0;
            for (int i = 0; i < effects.Count; i++)
            {
                var e = effects[i];
                if (e == null || e.ProduceEffectType != ProduceEffectType.StaminaRecoverMultiple) continue;
                total += ((e.EffectValueMin + e.EffectValueMax) / 2.0) * weight;
            }
            return total;
        }

        private static bool HasPointCost(Effects effects)
        {
            if (effects == null) return false;
            for (int i = 0; i < effects.Count; i++)
            {
                var e = effects[i];
                if (e == null) continue;
                if (e.ProduceEffectType is ProduceEffectType.ProducePointReduceFix or ProduceEffectType.ProducePointReduceMultiple)
                {
                    if (e.EffectValueMax > 0 || e.EffectValueMin > 0) return true;
                }
            }
            return false;
        }

        internal EventRewards(List<UserProduceProgressSchedule> days, LessonRewards inventory)
        {
            this.inventory = inventory;
            // Count offered school weeks, not completed choices. StepNumber alone
            // doesn't identify the event tier. Days are already sorted.
            int school = 0;
            int lastExam = 0;
            for (int i = 0; i < days.Count; i++)
            {
                var types = days[i].StepTypes;
                bool offered = false;
                for (int j = 0; j < types.Count; j++)
                {
                    var step = types[j];
                    if (IsSchool(step)) offered = true;
                    if (step is not (Step.AuditionMid1 or Step.AuditionMid2 or Step.AuditionFinal)) continue;
                    for (int k = lastExam; k < i; k++)
                    {
                        int number = days[k].StepNumber;
                        positions[number] = positions[number] with { NextExam = step };
                    }
                    lastExam = i + 1;
                }
                if (offered) school++;
                positions[days[i].StepNumber] = new Position(school, Step.Unknown);
            }
        }

        internal object Read(UserProduceProgress p, UserProduceProgressSchedule s)
        {
            var result = new Dictionary<string, object>(StringComparer.Ordinal);
            var types = s.StepTypes;
            for (int i = 0; i < types.Count; i++)
            {
                var step = types[i];
                bool business = step is Step.Business or Step.EventBusiness;
                if (!business && !IsSchool(step) && step != Step.EventActivity && step != Step.Event) continue;
                string key = step.ToString();
                if (result.ContainsKey(key)) continue;
                try
                {
                    // StepId belongs to the running step, NOT the next offered week.
                    // A nested event can have StepType Event and retain its OriginStepType.
                    ProduceStepEventDetail live = null;
                    if (s.StepNumber == p.StepNumber && (p.StepType == step ||
                        (p.StepType == Step.Event && p.OriginStepType == step)) && !string.IsNullOrEmpty(p.StepId))
                    {
                        var detail = MasterManager.ProduceStepEventDetailMaster.FindByKey(p.StepId);
                        if (detail != null && (step == Step.Event ||
                            (IsSchool(step) && detail.EventType == ProduceEventType.School) ||
                            (business && detail.EventType == ProduceEventType.Business) ||
                            (step == Step.EventActivity && detail.EventType == ProduceEventType.Activity)))
                            live = detail;
                    }
                    if (step == Step.Event && live == null) continue;
                    bool isSchool = IsSchool(step) || live?.EventType == ProduceEventType.School;
                    bool isActivity = step == Step.EventActivity || live?.EventType == ProduceEventType.Activity;
                    var bonus = isActivity || isSchool || business || live?.EventType == ProduceEventType.Business
                        ? inventory.EventBonuses(p, isActivity) : null;
                    if (live == null && isActivity)
                    {
                        // Activity suggestions have no direct parameter additions. Do not
                        // replace the outing stamina model with a fabricated zero cost.
                        if (bonus != null) result[key] = Row(default, bonus, null, "activity");
                        continue;
                    }

                    var choices = new List<object>(3);
                    int staminaPermil = isSchool ? p.EventSchoolStaminaPermil : 0;
                    if (live != null)
                    {
                        Append(live, choices, bonus, staminaPermil, null);
                    }
                    else
                    {
                        Forecast(p, s, step, positions[s.StepNumber], choices, bonus, staminaPermil);
                    }
                    if (choices.Count != 0)
                        result[key] = choices.Count == 1 ? choices[0] : new { choices };
                }
                catch (Il2CppInterop.Runtime.Il2CppException) { /* No usable native row for this option. */ }
            }
            return result;
        }

        private static bool IsSchool(Step step) => step is Step.EventSchool or Step.EventSchoolVocal
            or Step.EventSchoolDance or Step.EventSchoolVisual;

        private readonly record struct Position(int School, Step NextExam);

        private static Stat Focus(UserProduceProgressSchedule s, Step step)
        {
            if (step == Step.EventSchoolVocal) return Stat.Vocal;
            if (step == Step.EventSchoolDance) return Stat.Dance;
            if (step == Step.EventSchoolVisual) return Stat.Visual;
            // The UI pairs the sub-parameters with the corresponding step. The
            // sub-parameter of a lesson in the same week is NOT a school focus.
            var data = ScheduleStepUtility.GetStepDataList(s);
            if (data == null) return Stat.Unknown;
            foreach (var cell in data)
                if (cell != null && cell.StepType == step) return cell.ParameterType;
            return Stat.Unknown;
        }

        private static void Forecast(UserProduceProgress p, UserProduceProgressSchedule s, Step step,
            Position pos, List<object> choices, List<object> bonus, int staminaPermil)
        {
            string produce = p.ProduceId;
            if (step is Step.Business or Step.EventBusiness)
            {
                if (produce is not ("produce-004" or "produce-005")) return;
                // All destinations, plans and excellent variants have the same
                // Vo/Da/Vi projection; destination costs aren't suggestion costs.
                // NIA Pro: 60/80/100; Master: 80/110/130 before each audition.
                string tier = pos.NextExam switch
                {
                    Step.AuditionMid1 => "before_1st-01",
                    Step.AuditionMid2 => "before_2nd-03",
                    Step.AuditionFinal => "before_3rd-05",
                    _ => null
                };
                if (tier != null)
                    Project($"event-detail-business-{produce.Replace('-', '_')}-plan1-produce_card-{tier}-109",
                        choices, bonus, staminaPermil, "business-tier");
                return;
            }

            if (produce is "produce-007" or "produce-008")
            {
                var focus = Focus(s, step);
                if (focus == Stat.Unknown) return;
                // HIF selection has no before_2nd school master. All three
                // suggestions target the focused stat (120/150; finals: 180).
                string plan = p.GetIdolCard()?.PlanType.ToString().ToLowerInvariant();
                if (string.IsNullOrEmpty(plan)) return;
                string tier = produce == "produce-008" ? $"produce_008-{plan}" : pos.NextExam switch
                {
                    Step.AuditionMid1 => $"produce_007-{plan}-before_1st",
                    Step.AuditionFinal => $"produce_007-{plan}-before_3rd",
                    _ => null
                };
                if (tier == null) return;
                Project($"event-detail-school-{focus.ToString().ToLowerInvariant()}-003-{tier}-01",
                    choices, bonus, staminaPermil, "school-focus");
                return;
            }

            if (pos.School == 0 || step != Step.EventSchool) return;
            if (produce == "produce-006")
            {
                // Legend's opening pair, later pre-midterm school and post-midterm
                // school project to early/middle/final (100/150/200). This is a
                // phase prediction, not a claim to know the server's story roll.
                string phase = pos.NextExam switch
                {
                    Step.AuditionMid1 => pos.School <= 2 ? "early" : "middle",
                    Step.AuditionFinal => "final",
                    _ => null
                };
                if (phase == null) return;
                string plan = p.GetIdolCard()?.PlanType.ToString().ToLowerInvariant();
                if (string.IsNullOrEmpty(plan)) return;
                // Every variant gives one option per stat. Two get a card for
                // 5/6/8 stamina; which one replaces a card for free isn't known.
                Project($"event-detail-school-001-produce_006-{plan}-{phase}-01",
                    choices, bonus, staminaPermil, "school-phase:paid-bound", paidBound: true);
                return;
            }

            // Older Hajime stories permute amounts across parameters. Expose
            // distinct possibilities in the offer pool, not an arbitrary story
            // or all three stats as one reward. No guesses for lesson redirects.
            string prefix;
            int first, last;
            if (produce == "produce-003" && pos.School <= 5)
            {
                prefix = $"event-detail-school-001-produce_003-{p.CharacterId}-{pos.School}-";
                first = 1;
                last = pos.School is 3 or 4 ? 12 : 6;
            }
            else if ((produce is "produce-001" or "produce-002") && pos.School <= 5)
            {
                prefix = $"event-detail-school-001-{p.CharacterId}-0";
                first = (pos.School - 1) * 5 + 1;
                last = pos.School == 5 ? 27 : first + 4;
            }
            else return;

            var pool = new Dictionary<Gain, int>();
            for (int i = first; i <= last; i++)
            {
                var detail = MasterManager.ProduceStepEventDetailMaster.FindByKey(prefix + i.ToString("D2"));
                var rows = detail?.ProduceStepEventSuggestions;
                if (rows == null) continue;
                for (int j = 0; j < rows.Count; j++)
                {
                    var row = rows[j];
                    if (row == null || row.StepType != Step.Unknown) continue;
                    var gain = Suggestion(row);
                    // A free variant can require accepting a penalty card. Don't
                    // promise a free high roll when the variant isn't known.
                    if (!pool.TryGetValue(gain, out int cost) || row.Stamina > cost) pool[gain] = row.Stamina;
                }
            }
            string source = $"school-offer-pool:{produce}:{p.CharacterId}:{pos.School}";
            foreach (var pair in pool)
                choices.Add(Row(pair.Key, bonus, Cost(pair.Value, staminaPermil), source));
        }

        private static void Project(string id, List<object> choices, List<object> bonus, int staminaPermil,
            string projection, bool paidBound = false)
        {
            var detail = MasterManager.ProduceStepEventDetailMaster.FindByKey(id);
            if (detail != null) Append(detail, choices, bonus, staminaPermil, projection, paidBound);
        }

        private static void Append(ProduceStepEventDetail detail, List<object> choices, List<object> bonus,
            int staminaPermil, string projection, bool paidBound = false)
        {
            var common = Sum(detail.ProduceEffects);
            var rows = detail.ProduceStepEventSuggestions;
            string source = (projection ?? "event") + ":" + detail.Id;
            if (rows == null || rows.Count == 0)
            {
                if (common != default || bonus != null) choices.Add(Row(common, bonus, null, source));
                return;
            }
            int bound = 0;
            if (paidBound)
                for (int i = 0; i < rows.Count; i++) bound = Math.Max(bound, rows[i].Stamina);
            for (int i = 0; i < rows.Count; i++)
            {
                var row = rows[i];
                if (row == null || row.StepType != Step.Unknown) continue;
                int? cost = detail.EventType == ProduceEventType.School
                    ? Cost(paidBound ? bound : row.Stamina, staminaPermil) : null;
                choices.Add(Row(common + Suggestion(row), bonus, cost, source));
            }
        }

        private static int Cost(int raw, int permil) =>
            Math.Max(0, (int)Math.Round(raw * (1.0 + permil / 1000.0)));

        private readonly record struct Gain(double Vocal, double Dance, double Visual)
        {
            public static Gain operator +(Gain a, Gain b) =>
                new Gain(a.Vocal + b.Vocal, a.Dance + b.Dance, a.Visual + b.Visual);
        }

        private static Gain Suggestion(ProduceStepEventSuggestion row)
        {
            var gain = Sum(row.ProduceEffects);
            if (row.AlwaysSuccessful && row.SuccessProduceEffectIds.Count == 0) return gain;
            double success = row.AlwaysSuccessful ? 1 : Math.Clamp(row.SuccessProbabilityPermyriad / 10000.0, 0, 1);
            if (success > 0) gain += Sum(row.SuccessProduceEffects, success);
            if (success < 1) gain += Sum(row.FailProduceEffects, 1 - success);
            return gain;
        }

        private static Gain Sum(Effects effects, double weight = 1)
        {
            double vo = 0, da = 0, vi = 0;
            if (effects == null) return default;
            for (int i = 0; i < effects.Count; i++)
            {
                var e = effects[i];
                if (e == null) continue;
                double amount = (e.EffectValueMin + e.EffectValueMax) / 2.0;
                switch (e.ProduceEffectType)
                {
                    case ProduceEffectType.VocalAddition: vo += amount; break;
                    case ProduceEffectType.DanceAddition: da += amount; break;
                    case ProduceEffectType.VisualAddition: vi += amount; break;
                    case ProduceEffectType.VocalDown: vo -= amount; break;
                    case ProduceEffectType.DanceDown: da -= amount; break;
                    case ProduceEffectType.VisualDown: vi -= amount; break;
                }
            }
            return new Gain(vo * weight, da * weight, vi * weight);
        }

        private static object Row(Gain gain, List<object> bonus, int? cost, string source)
        {
            // Direct ProduceEffect additions are flat, not lesson scores. Mark
            // final so the planner doesn't multiply them by lesson growth rates.
            var row = new Dictionary<string, object>
            {
                ["vocal"] = (int)Math.Round(gain.Vocal), ["dance"] = (int)Math.Round(gain.Dance),
                ["visual"] = (int)Math.Round(gain.Visual), ["includesGrowth"] = true, ["source"] = source
            };
            if (cost.HasValue) row["staminaCost"] = cost.Value;
            if (bonus != null) row["bonuses"] = bonus;
            return row;
        }
    }
}
