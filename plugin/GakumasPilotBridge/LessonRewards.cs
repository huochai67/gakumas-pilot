using System;
using System.Collections.Generic;
using Campus.Common.Master;
using Campus.Common.Proto.Client.Enums;
using Campus.Common.Proto.Client.Master;
using Campus.Common.Proto.Client.Transaction;
using Campus.Common.User;
using Stat = Campus.Common.Proto.Client.Enums.ProduceParameterType;
using Step = Campus.Common.Proto.Client.Enums.ProduceStepType;

namespace GakumasPilotBridge
{
    internal sealed class LessonRewards
    {
        // The current lesson and self-lesson masters only have progressLevel 1.
        // AddStepLevel is not a progressLevel or a reward multiplier.
        private const int ProgressLevel = 1;

        private List<Bonus> bonuses;
        private bool? hasTwentyCards;

        // Share one inventory snapshot and activation-key namespace with events.
        internal List<object> EventBonuses(UserProduceProgress p, bool activity)
        {
            bonuses ??= ReadBonuses(p);
            string scope = activity ? "activity" : "school";
            List<object> rows = null;
            foreach (var bonus in bonuses)
            {
                if (bonus.Scope != scope) continue;
                rows ??= new List<object>();
                rows.Add(new { key = bonus.Key, remaining = bonus.Remaining, condition = bonus.Condition,
                    stat = bonus.Stat.ToString(), amount = bonus.Amount });
            }
            return rows;
        }

        internal object Read(UserProduceProgress p, UserProduceProgressSchedule s)
        {
            var result = new Dictionary<string, object>(StringComparer.Ordinal);
            var types = s.StepTypes;
            for (int i = 0; i < types.Count; i++)
            {
                var step = types[i];
                try
                {
                    var name = step.ToString();
                    if (!name.Contains("Lesson", StringComparison.Ordinal) || result.ContainsKey(name)) continue;
                    var main = name.Contains("Vocal", StringComparison.Ordinal) ? Stat.Vocal
                        : name.Contains("Dance", StringComparison.Ordinal) ? Stat.Dance
                        : name.Contains("Visual", StringComparison.Ordinal) ? Stat.Visual : Stat.Unknown;
                    if (main == Stat.Unknown || !TryBase(p, s, step, main, out var reward)) continue;

                    // Apply the live rates once, to lesson parameters only. Direct
                    // stat additions from completed-lesson triggers are flat.
                    reward.Vocal = Grow(reward.Vocal, p.VocalGrowthRatePermil);
                    reward.Dance = Grow(reward.Dance, p.DanceGrowthRatePermil);
                    reward.Visual = Grow(reward.Visual, p.VisualGrowthRatePermil);
                    List<object> conditional = null;
                    bonuses ??= ReadBonuses(p);
                    if (bonuses.Count != 0)
                    {
                        var kind = name.Contains("Sp", StringComparison.Ordinal) ? "sp"
                            : name.EndsWith("Hard", StringComparison.Ordinal) ? "hard" : "normal";
                        string stat = "lesson_" + main.ToString().ToLowerInvariant();
                        string specific = stat + "_" + kind, any = "lesson_" + kind;
                        foreach (var bonus in bonuses)
                        {
                            if (bonus.Scope != "lesson" && bonus.Scope != stat &&
                                bonus.Scope != specific && bonus.Scope != any) continue;
                            var condition = bonus.Condition;
                            if (condition == "produce_card_count-0020_0000")
                            {
                                if ((hasTwentyCards ??= HasTwentyCards()) != true) continue;
                                condition = "";
                            }
                            if (condition.Length == 0 && bonus.Remaining == 0)
                                reward.Add(bonus.Stat, bonus.Amount);
                            else
                            {
                                conditional ??= new List<object>();
                                conditional.Add(new {
                                    key = bonus.Key, remaining = bonus.Remaining,
                                    condition, stat = bonus.Stat.ToString(), amount = bonus.Amount
                                });
                            }
                        }
                    }
                    var row = new Dictionary<string, object>
                    {
                        ["vocal"] = reward.Vocal, ["dance"] = reward.Dance, ["visual"] = reward.Visual,
                        ["includesGrowth"] = true, ["source"] = reward.Source
                    };
                    if (reward.Stamina.HasValue) row["staminaCost"] = reward.Stamina.Value;
                    if (reward.Star > 0) row["starGain"] = reward.Star;
                    if (conditional != null) row["bonuses"] = conditional;
                    result.Add(name, row);
                }
                catch (Il2CppInterop.Runtime.Il2CppException) { /* Unresolved native master row. */ }
            }
            return result;
        }

        private static int Grow(int value, int rate) => (int)((long)value * (1000 + rate) / 1000);

        private struct Reward
        {
            internal int Vocal, Dance, Visual, Star;
            internal int? Stamina;
            internal string Source;

            internal void Add(Stat stat, int value)
            {
                switch (stat)
                {
                    case Stat.Vocal: Vocal += value; break;
                    case Stat.Dance: Dance += value; break;
                    case Stat.Visual: Visual += value; break;
                }
            }
        }

        private static bool TryBase(UserProduceProgress p, UserProduceProgressSchedule s, Step step,
            Stat main, out Reward reward)
        {
            reward = default;
            string id = step switch
            {
                Step.SelfLessonVocalNormal => s.VocalProduceStepSelfLessonId,
                Step.SelfLessonVocalSp => s.VocalSpProduceStepSelfLessonId,
                Step.SelfLessonDanceNormal => s.DanceProduceStepSelfLessonId,
                Step.SelfLessonDanceSp => s.DanceSpProduceStepSelfLessonId,
                Step.SelfLessonVisualNormal => s.VisualProduceStepSelfLessonId,
                Step.SelfLessonVisualSp => s.VisualSpProduceStepSelfLessonId,
                _ => null
            };
            if (!string.IsNullOrEmpty(id))
            {
                var self = MasterManager.ProduceStepSelfLessonMaster.FindByKey(id, ProgressLevel);
                if (self == null || self.Parameter <= 0) return false;
                reward.Add(main, self.Parameter);
                reward.Stamina = self.GetAffectedConsumptionStamina(step);
                reward.Source = "self:" + id;
                return true;
            }

            id = step switch
            {
                Step.OpenLessonVocalNormal => s.VocalProduceStepOpenLessonId,
                Step.OpenLessonVocalSp => s.VocalSpProduceStepOpenLessonId,
                Step.OpenLessonVocalNormalStar => s.VocalStarProduceStepOpenLessonId,
                Step.OpenLessonVocalSpStar => s.VocalSpStarProduceStepOpenLessonId,
                Step.OpenLessonDanceNormal => s.DanceProduceStepOpenLessonId,
                Step.OpenLessonDanceSp => s.DanceSpProduceStepOpenLessonId,
                Step.OpenLessonDanceNormalStar => s.DanceStarProduceStepOpenLessonId,
                Step.OpenLessonDanceSpStar => s.DanceSpStarProduceStepOpenLessonId,
                Step.OpenLessonVisualNormal => s.VisualProduceStepOpenLessonId,
                Step.OpenLessonVisualSp => s.VisualSpProduceStepOpenLessonId,
                Step.OpenLessonVisualNormalStar => s.VisualStarProduceStepOpenLessonId,
                Step.OpenLessonVisualSpStar => s.VisualSpStarProduceStepOpenLessonId,
                _ => null
            };
            if (!string.IsNullOrEmpty(id))
            {
                var open = MasterManager.ProduceStepOpenLessonMaster.FindByKey(id);
                if (open == null || open.MainParameter <= 0 ||
                    (open.SubParameter != 0 && open.SubParameterType == Stat.Unknown)) return false;
                reward.Add(main, open.MainParameter);
                reward.Add(open.SubParameterType, open.SubParameter);
                reward.Stamina = open.Stamina;
                reward.Star = open.Star;
                reward.Source = "open:" + id;
                return true;
            }

            // Ordinary lessons have no per-option IDs on the schedule. Only
            // use the active step ID for its own week and selected option.
            id = step switch
            {
                Step.LegendLessonVocalNormal => s.LegendVocalProduceStepLessonId,
                Step.LegendLessonVocalSp => s.LegendVocalSpProduceStepLessonId,
                Step.LegendLessonDanceNormal => s.LegendDanceProduceStepLessonId,
                Step.LegendLessonDanceSp => s.LegendDanceSpProduceStepLessonId,
                Step.LegendLessonVisualNormal => s.LegendVisualProduceStepLessonId,
                Step.LegendLessonVisualSp => s.LegendVisualSpProduceStepLessonId,
                Step.LessonVocalNormal or Step.LessonVocalSp or Step.LessonVocalHard or
                Step.LessonDanceNormal or Step.LessonDanceSp or Step.LessonDanceHard or
                Step.LessonVisualNormal or Step.LessonVisualSp or Step.LessonVisualHard
                    when p.StepNumber == s.StepNumber && p.StepType == step => p.StepId,
                _ => null
            };
            if (string.IsNullOrEmpty(id)) return false;
            var lesson = MasterManager.ProduceStepLessonMaster.FindByKey(id);
            var level = lesson?.GetProduceStepLessonLevel(ProgressLevel);
            if (level == null || level.ResultTargetValueLimit <= 0) return false;
            // Perfect completion, not an estimate of the player's score.
            reward.Add(main, level.ResultTargetValueLimit + p.LessonLimitUpScore);
            reward.Source = "perfect:" + id;
            return true;
        }

        private readonly record struct Bonus(string Scope, string Condition, Stat Stat, int Amount,
            int Key, int Remaining);

        private static bool HasTwentyCards()
        {
            var cards = UserDataManager.UserProduceProgressProduceCardList?.GetAll();
            if (cards == null) return false;
            int count = 0;
            foreach (var card in cards)
                if (!card.Deleted && ++count >= 20) return true;
            return false;
        }

        // Only visit the current deck and inventory, once per schedule read.
        private static List<Bonus> ReadBonuses(UserProduceProgress p)
        {
            var result = new List<Bonus>();
            try
            {
                var cards = UserDataManager.UserProduceProgressSupportCardList?.GetAll();
                if (cards != null)
                foreach (var card in cards)
                {
                    var skills = card.ProduceSkills;
                    for (int i = 0; i < skills.Count; i++)
                    {
                        var held = skills[i];
                        AddSkill(result, held.GetProduceSkill(), held.TriggerCount);
                    }
                    // Older transactions expose parallel fields instead.
                    if (skills.Count != 0) continue;
                    var ids = card.ProduceSkillIds;
                    var levels = card.ProduceSkillLevels;
                    var counts = card.ProduceSkillTriggerCounts;
                    for (int i = 0; i < ids.Count && i < levels.Count; i++)
                        AddSkill(result, MasterManager.ProduceSkillMaster.FindByKey(ids[i], checked((int)levels[i])),
                            i < counts.Count ? checked((int)counts[i]) : 0);
                }
            }
            catch (Il2CppInterop.Runtime.Il2CppException) { /* Keep resolved rewards. */ }

            var items = p.ProduceItems;
            for (int i = 0; i < items.Count; i++)
            {
                try
                {
                    var held = items[i];
                    var item = held.GetProduceItem_();
                    if (item == null || item.IsExamEffect || item.FireInterval != 0 ||
                        (item.FireLimit > 0 && held.FireCount >= item.FireLimit)) continue;
                    if (EventScope(item.ProduceTriggerId) != null)
                    {
                        var effects = item.ProduceItemEffects;
                        int activationKey = result.Count + 1;
                        for (int j = 0; j < effects.Count; j++)
                        {
                            var e = effects[j];
                            if (e != null && e.EffectType == ProduceItemEffectType.ProduceEffect)
                                AddEffect(result, item.ProduceTriggerId, e.GetProduceEffect(), activationKey,
                                    Math.Max(0, item.FireLimit - held.FireCount));
                        }
                        continue;
                    }
                    var skills = item.Skills;
                    int key = result.Count + 1;
                    for (int j = 0; j < skills.Count; j++)
                    {
                        var skill = skills[j];
                        string trigger = string.IsNullOrEmpty(skill.ProduceTriggerId)
                            ? item.ProduceTriggerId : skill.ProduceTriggerId;
                        if (!IsLessonTrigger(trigger)) continue;
                        var effect = skill.GetProduceItemEffect();
                        if (effect != null && effect.EffectType == ProduceItemEffectType.ProduceEffect)
                            AddEffect(result, trigger, effect.GetProduceEffect(), key, Math.Max(0, item.FireLimit - held.FireCount));
                    }
                }
                catch (Il2CppInterop.Runtime.Il2CppException) { /* Ignore an unavailable item. */ }
            }
            return result;
        }

        private static void AddSkill(List<Bonus> result, ProduceSkill skill, int used)
        {
            if (skill == null || (skill.ActivationCount > 0 && used >= skill.ActivationCount)) return;
            int key = result.Count + 1, remaining = Math.Max(0, skill.ActivationCount - used);
            // Zero is the unset rate on unconditional support effects.
            if ((IsLessonTrigger(skill.ProduceTriggerId1) || EventScope(skill.ProduceTriggerId1) != null)
                && skill.ActivationRatePermil1 is 0 or 1000)
                AddEffect(result, skill.ProduceTriggerId1, skill.GetProduceEffect1(), key, remaining);
            if (IsLessonTrigger(skill.ProduceTriggerId2) && skill.ActivationRatePermil2 is 0 or 1000)
                AddEffect(result, skill.ProduceTriggerId2, skill.GetProduceEffect2(), key, remaining);
            if (IsLessonTrigger(skill.ProduceTriggerId3) && skill.ActivationRatePermil3 is 0 or 1000)
                AddEffect(result, skill.ProduceTriggerId3, skill.GetProduceEffect3(), key, remaining);
        }

        private static string EventScope(string id)
        {
            if (id == null) return null;
            if (id == "p_trigger-end_step_event_school" || id.StartsWith("p_trigger-end_step_event_school-", StringComparison.Ordinal))
                return "school";
            if (id == "p_trigger-end_step_event_activity" || id.StartsWith("p_trigger-end_step_event_activity-", StringComparison.Ordinal))
                return "activity";
            return null;
        }

        private static bool IsLessonTrigger(string id) => !string.IsNullOrEmpty(id) &&
            (id.StartsWith("p_trigger-end_lesson-", StringComparison.Ordinal) ||
             id.StartsWith("p_trigger-end_lesson_before_present-", StringComparison.Ordinal) ||
             id.StartsWith("p_trigger-start_lesson-", StringComparison.Ordinal));

        private static void AddEffect(List<Bonus> result, string trigger, ProduceEffect effect, int key, int remaining)
        {
            if (effect == null || effect.EffectValueMin != effect.EffectValueMax) return;
            var stat = effect.ProduceEffectType switch
            {
                ProduceEffectType.VocalAddition => Stat.Vocal,
                ProduceEffectType.DanceAddition => Stat.Dance,
                ProduceEffectType.VisualAddition => Stat.Visual,
                _ => Stat.Unknown
            };
            if (stat == Stat.Unknown) return;
            // The trigger master exposes phase but encodes scope/condition in the ID.
            string scope = EventScope(trigger);
            int end = trigger.IndexOf('-', trigger.IndexOf('-') + 1);
            if (scope == null)
            {
                int start = end + 1;
                end = trigger.IndexOf('-', start);
                scope = end < 0 ? trigger.Substring(start) : trigger.Substring(start, end - start);
                if (end >= 0 && trigger.StartsWith("p_trigger-start_", StringComparison.Ordinal)) return;
            }
            string condition = end < 0 ? "" : trigger.Substring(end + 1);
            result.Add(new Bonus(scope, condition, stat, effect.EffectValueMin, key, remaining));
        }
    }
}
