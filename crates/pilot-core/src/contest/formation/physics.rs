//! Curve, penalty, card merge, slot assembly, and stage lookup helpers
//! (bit-exact with `engine-contest`).

use engine_contest::model::*;
use engine_core::{b, n, s, Master, R};

use super::POSITIONS;

pub(super) struct Curve<'a> {
    pub(super) stage: &'a PvpStage,
    points: Vec<&'a PvpScorePoint>,
    support: i32,
}

impl<'a> Curve<'a> {
    pub(super) fn new(stage: &'a PvpStage, support: i32) -> R<Self> {
        let mut points: Vec<_> = stage.score_table.iter().collect();
        points.sort_unstable_by_key(|p| p.parameter);
        if points.is_empty()
            || points.windows(2).any(|p| p[0].parameter == p[1].parameter)
            || points.iter().any(|p| {
                p.parameter < 0 || p.vocal_permil < 0 || p.dance_permil < 0 || p.visual_permil < 0
            })
        {
            return Err(format!("invalid score table for stage {}", stage.stage));
        }
        match (stage.penalty_min_permil, stage.penalty_max_permil) {
            (None, None) => {}
            (Some(min), Some(max)) if (0..=1000).contains(&max) && (0..=max).contains(&min) => {}
            _ => return Err(format!("invalid penalty range for stage {}", stage.stage)),
        }
        Ok(Self {
            stage,
            points,
            support,
        })
    }

    pub(super) fn bonus(
        &self,
        stat: i32,
        multiplier: i32,
        axis: fn(&PvpScorePoint) -> i32,
    ) -> R<i32> {
        let index = self.points.partition_point(|p| p.parameter <= stat);
        let (start, value) = if index == 0 {
            (0, 0)
        } else {
            let lo = self.points[index - 1];
            (lo.parameter, axis(lo))
        };
        let mut permil = i64::from(value);
        if let Some(hi) = self.points.get(index) {
            let slope = f64::from(axis(hi) - value) / f64::from(hi.parameter - start);
            permil += (slope * f64::from(stat - start)).ceil() as i64;
        }
        let base = (1000 + permil * i64::from(multiplier) / 1000 + 9) / 10 * 10;
        let preview = base
            .checked_mul(10_000 + i64::from(self.support))
            .ok_or("contest support bonus overflow")?
            / 10_000;
        i32::try_from(preview).map_err(|_| "contest preview bonus overflow".into())
    }
}

pub(super) fn penalty_multiplier(stage: &PvpStage, stats: [i32; 3]) -> Option<i32> {
    let mut result = 1000;
    for (stat, threshold) in stats
        .into_iter()
        .zip([stage.vocal, stage.dance, stage.visual])
    {
        if stat < threshold {
            let min = f64::from(stage.penalty_min_permil?) / 1000.0;
            let max = f64::from(stage.penalty_max_permil?) / 1000.0;
            let slope = (max - min) / f64::from(threshold);
            result -= ((slope * f64::from(threshold - stat) + min) * 1000.0) as i32;
        }
    }
    Some(result)
}

pub(super) fn resolve_cards(
    main: &PvpMemory,
    sub: Option<&PvpMemory>,
    conversions: &[PvpConversion],
    master: &Master,
) -> R<(Vec<PvpMemoryCard>, usize)> {
    let mut cards: Vec<&PvpMemoryCard> =
        Vec::with_capacity(main.cards.len() + sub.map_or(0, |m| m.cards.len()));
    let mut collisions = 0usize;
    for card in main
        .cards
        .iter()
        .chain(sub.into_iter().flat_map(|m| &m.cards))
    {
        let form = &card.form;
        if conversions
            .iter()
            .any(|c| c.before_produce_card_id == form.id)
        {
            continue;
        }
        let row = master.card(&form.id, form.upgrade_count);
        if s(&row["id"]) != form.id || n(&row["upgradeCount"]) != form.upgrade_count {
            return Err(format!(
                "unresolved inventory card {} +{}",
                form.id, form.upgrade_count
            ));
        }
        if b(&row["noDeckDuplication"]) {
            if let Some(old) = cards.iter_mut().find(|old| old.id == form.id) {
                collisions += 1;
                if (form.upgrade_count, form.customize_count)
                    > (old.upgrade_count, old.customize_count)
                {
                    *old = form;
                }
                continue;
            }
        }
        cards.push(form);
    }
    cards.sort_by(|a, b| a.id.cmp(&b.id));
    Ok((cards.into_iter().cloned().collect(), collisions))
}

pub(super) fn assemble_slot(
    master: &Master,
    curve: &Curve,
    conversions: &[PvpConversion],
    main: &PvpMemory,
    sub: Option<&PvpMemory>,
    effect: &str,
    native_power: Option<i32>,
) -> R<Option<PvpSlot>> {
    let stat = |get: fn(&PvpMemory) -> i32| {
        let a = get(main);
        let b = sub.map_or(0, get);
        if a < 0 || b < 0 {
            return Err("negative contest memory stat");
        }
        a.checked_add(b / 5).ok_or("contest memory stat overflow")
    };
    let vocal = stat(|m| m.vocal)?;
    let dance = stat(|m| m.dance)?;
    let visual = stat(|m| m.visual)?;
    let stamina = stat(|m| m.stamina)?;
    let Some(factor) = penalty_multiplier(curve.stage, [vocal, dance, visual]) else {
        return Ok(None);
    };
    let vocal_bonus_permil = curve.bonus(vocal, factor, |p| p.vocal_permil)?;
    let dance_bonus_permil = curve.bonus(dance, factor, |p| p.dance_permil)?;
    let visual_bonus_permil = curve.bonus(visual, factor, |p| p.visual_permil)?;
    if [vocal_bonus_permil, dance_bonus_permil, visual_bonus_permil]
        .iter()
        .any(|&v| !(1..=1_000_000).contains(&v))
    {
        return Ok(None);
    }
    let (memory_cards, _) = resolve_cards(main, sub, conversions, master)?;
    if memory_cards.is_empty() {
        return Ok(None);
    }
    let power = native_power.unwrap_or_else(|| main.power + sub.map_or(0, |s| s.power / 5));
    Ok(Some(PvpSlot {
        main: main.clone(),
        sub: sub.cloned(),
        memory_cards,
        memory_item_ids: main.item_ids.clone(),
        power,
        support_bonus_permyriad: curve.support,
        exam_effect_type: effect.to_owned(),
        vocal,
        dance,
        visual,
        stamina,
        vocal_bonus_permil,
        dance_bonus_permil,
        visual_bonus_permil,
        ..Default::default()
    }))
}

pub(super) fn ordered_stages(rules: &PvpRules) -> R<Vec<&PvpStage>> {
    if !matches!(rules.stages.len(), 1 | 3)
        || !(0..=1000).contains(&rules.exam_battle_first_rank_bonus_permil)
    {
        return Err("invalid contest stage count or first-place bonus".into());
    }
    let mut ordered = vec![None; rules.stages.len()];
    for stage in &rules.stages {
        if stage.stage < 1
            || stage.stage as usize > rules.stages.len()
            || !(1..=POSITIONS as i32).contains(&stage.unlocked_slots)
            || !(1..=64).contains(&stage.turn)
            || [stage.vocal, stage.dance, stage.visual]
                .iter()
                .any(|v| !(0..=1_000_000).contains(v))
        {
            return Err(format!("invalid contest stage {}", stage.stage));
        }
        let idx = (stage.stage - 1) as usize;
        if ordered[idx].is_some() {
            return Err(format!("duplicate contest stage {}", stage.stage));
        }
        ordered[idx] = Some(stage);
    }
    Ok(ordered.into_iter().map(Option::unwrap).collect())
}

pub(super) fn find_team(teams: &[PvpTeam], stage: i32) -> R<&PvpTeam> {
    let mut matching = teams.iter().filter(|t| t.stage == stage);
    let found = matching
        .next()
        .ok_or_else(|| format!("missing stage {stage} lineup"))?;
    if matching.next().is_some() {
        return Err(format!("duplicate stage {stage} lineup"));
    }
    Ok(found)
}
