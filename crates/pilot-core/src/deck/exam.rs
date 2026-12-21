use super::{State, SEED};
use engine_core::{
    audit_setup::audit_prepare, data, n, refs, s, tail, Cell, Master, OpenBoardSnapshot, OpenItem,
    R,
};
use engine_deck::{Day, Objective, RatingBand, ScheduleWeights};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Target {
    pub(super) gimmick_id: String,
    pub(super) turn: usize,
    pub(super) vocal: u32,
    pub(super) dance: u32,
    pub(super) visual: u32,
    pub(super) score_curve: Vec<Point>,
}

#[derive(Clone, Deserialize)]
pub(super) struct Point {
    pub(super) parameter: i32,
    pub(super) vocal: i32,
    pub(super) dance: i32,
    pub(super) visual: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ProjectedStats {
    pub(super) vocal: i32,
    pub(super) dance: i32,
    pub(super) visual: i32,
    pub(super) max_stamina: i32,
    pub(super) stamina: i32,
}

impl Target {
    pub(super) fn multiplier(&self, stat: i32, field: fn(&Point) -> i32) -> i32 {
        let rows = &self.score_curve;
        let i = rows.partition_point(|p| p.parameter < stat);
        if i == 0 {
            return field(&rows[0]);
        }
        if i == rows.len() {
            return field(&rows[i - 1]);
        }
        let (a, b) = (&rows[i - 1], &rows[i]);
        let delta = i64::from(field(b) - field(a)) * i64::from(stat - a.parameter);
        field(a) + (delta / i64::from(b.parameter - a.parameter)) as i32
    }

    pub(super) fn weights(&self) -> ScheduleWeights {
        ScheduleWeights {
            vocal: self.vocal,
            dance: self.dance,
            visual: self.visual,
        }
    }

    pub(super) fn max_curve_parameter(&self) -> i32 {
        self.score_curve
            .last()
            .map(|p| p.parameter)
            .unwrap_or(0)
    }

    // Fallback schedule used to construct the base AuditionTemplate; live v2
    // solves pass `schedule_weights` so `engine-deck` samples `turnTargets` per
    // world via CRN rather than freezing a single schedule.
    fn schedule(&self) -> R<Vec<String>> {
        if !(1..=128).contains(&self.turn)
            || self.score_curve.is_empty()
            || self
                .score_curve
                .windows(2)
                .any(|w| w[0].parameter >= w[1].parameter)
        {
            return Err("invalid final exam length or score curve".into());
        }
        let schedule = audit_prepare(&data!({"limitTurn":self.turn,"seed":SEED,
            "randomState":1,"deckOrder":[],"weights":{"vocal":self.vocal,"dance":self.dance,"visual":self.visual}}))?;
        Ok(engine_core::arr(&schedule["turnTargets"])
            .iter()
            .map(|v| s(v).to_owned())
            .collect())
    }
}

/// Exact scenario rating-curve breakpoints mirrored from `scripts/produce/evaluation.lua`.
pub(super) fn default_objective(produce_id: &str) -> Objective {
    let band = |upper_bound: Option<i64>, slope_permil: f64, intercept: f64| RatingBand {
        upper_bound,
        slope_permil,
        intercept,
    };
    match produce_id {
        "produce-001" | "produce-002" | "produce-003" => Objective::RatingCurve {
            bands: vec![
                band(Some(5_000), 300.0, 0.0),
                band(Some(10_000), 150.0, 750.0),
                band(Some(20_000), 80.0, 1_450.0),
                band(Some(30_000), 40.0, 2_250.0),
                band(Some(40_000), 20.0, 2_850.0),
                band(Some(200_000), 10.0, 3_250.0),
                band(None, 0.0, 5_250.0),
            ],
        },
        "produce-006" => Objective::RatingCurve {
            bands: vec![
                band(Some(300_000), 15.0, 0.0),
                band(Some(500_000), 10.0, 1_500.0),
                band(Some(600_000), 8.0, 2_500.0),
                band(Some(2_000_000), 1.0, 6_700.0),
                band(None, 0.0, 8_700.0),
            ],
        },
        // H.I.F Main's official rating curve is flat (-2000) below 600k combined
        // Round 1 + Round 2 score, but single-exam Balanced rollouts score below
        // 600k. Extend the 600k..900k slope (4.0 permil) continuously below 600k
        // (4.0 * 600 - 4400 = -2000) so deck/shop/interval decisions preserve a
        // real gradient instead of collapsing every arm to -2000.
        "produce-008" => Objective::RatingCurve {
            bands: vec![
                band(Some(600_000), 4.0, -4_400.0),
                band(Some(900_000), 4.0, -4_400.0),
                band(Some(1_500_000), 8.0, -8_000.0),
                band(Some(2_000_000), 2.0, 1_000.0),
                band(Some(2_400_000), 1.0, 3_000.0),
                band(None, 0.0, 5_400.0),
            ],
        },
        _ => Objective::TrimmedMean {
            trim_fraction: 0.10,
        },
    }
}

/// Stat-to-rating multiplier from `scripts/produce/evaluation.lua`.
pub(super) fn rating_coefficient(produce_id: &str) -> f64 {
    match produce_id {
        "produce-007" | "produce-008" => 2.0,
        "produce-006" => 2.1,
        _ => 2.3,
    }
}

fn clamp_stat(current: i32, projected: i32, explicit_limit: i32, curve_max: i32) -> i32 {
    let cap = if explicit_limit > 0 {
        explicit_limit
    } else if curve_max > 0 {
        curve_max
    } else {
        i32::MAX
    };
    projected.max(current).min(cap.max(current))
}

/// Project final-exam Vocal/Dance/Visual stats and stamina from current stats,
/// growth rates, parameter limits, and remaining schedule days before the final.
/// When `future` is empty (imminent final), returns exact current stats and
/// exact pre-audition refreshed stamina.
pub(super) fn project_final_stats(
    produce_id: &str,
    current: [i32; 3],
    growth_permil: [i32; 3],
    limits: [i32; 3],
    stamina: i32,
    max_stamina: i32,
    before_audition_recovery_permil: i32,
    target: &Target,
    future: &[Day],
) -> ProjectedStats {
    let base_recovery =
        i64::from(max_stamina) * i64::from(before_audition_recovery_permil) / 1000;
    if future.is_empty() {
        let ready_stamina = (i64::from(stamina) + base_recovery)
            .clamp(0, i64::from(max_stamina.max(1))) as i32;
        return ProjectedStats {
            vocal: current[0],
            dance: current[1],
            visual: current[2],
            max_stamina,
            stamina: ready_stamina,
        };
    }

    // Calibrated scenario-aware expected per-day gains (including SP/Star/support
    // and midterm placement bonuses). H.I.F Main (`produce-008`) carries over stats
    // from Qualifier and still has Week-1 Open Lessons / SP Lessons and School Events
    // before Round 1 (~+989 real Week-1 gains in live runs).
    let (sp_base, lesson_base, event_base, midterm_base, shop_base) = match produce_id {
        "produce-006" => (270.0, 165.0, 90.0, 210.0, 30.0),
        "produce-007" => (255.0, 155.0, 85.0, 190.0, 30.0),
        "produce-003" => (215.0, 130.0, 75.0, 150.0, 25.0),
        "produce-004" | "produce-005" => (210.0, 130.0, 75.0, 160.0, 25.0),
        "produce-008" => (220.0, 150.0, 150.0, 60.0, 10.0),
        _ => (150.0, 95.0, 50.0, 90.0, 15.0),
    };
    let mut total_base_gain = 0.0;
    for day in future {
        total_base_gain += match day {
            Day::SpLesson => sp_base,
            Day::Lesson => lesson_base,
            Day::Event => event_base,
            Day::Midterm => midterm_base,
            Day::Shop => shop_base,
        };
    }

    // Water-fill projected gains across Vo/Da/Vi favoring the specialist exam axis
    // and stronger growth rates. When an axis hits its stat cap, redirect remaining
    // training budget to uncapped axes (matching real schedule pivots and ensuring
    // higher growth rate never reduces projected total stats).
    let target_w = [
        f64::from(target.vocal.max(1)),
        f64::from(target.dance.max(1)),
        f64::from(target.visual.max(1)),
    ];
    let growth_mult = [
        1.0 + f64::from(growth_permil[0].max(0)) / 1000.0,
        1.0 + f64::from(growth_permil[1].max(0)) / 1000.0,
        1.0 + f64::from(growth_permil[2].max(0)) / 1000.0,
    ];
    let raw_shares = [
        (target_w[0] * growth_mult[0]).powf(1.35),
        (target_w[1] * growth_mult[1]).powf(1.35),
        (target_w[2] * growth_mult[2]).powf(1.35),
    ];
    let curve_max = target.max_curve_parameter();
    let caps = [
        clamp_stat(current[0], i32::MAX, limits[0], curve_max),
        clamp_stat(current[1], i32::MAX, limits[1], curve_max),
        clamp_stat(current[2], i32::MAX, limits[2], curve_max),
    ];

    let mut projected = current;
    let mut capped = [
        projected[0] >= caps[0],
        projected[1] >= caps[1],
        projected[2] >= caps[2],
    ];
    let mut remaining_base = total_base_gain;
    for _ in 0..3 {
        if remaining_base <= 1e-6 {
            break;
        }
        let share_sum: f64 = (0..3)
            .filter(|&i| !capped[i])
            .map(|i| raw_shares[i])
            .sum();
        if share_sum <= 1e-9 {
            break;
        }
        let mut any_newly_capped = false;
        let mut spent_on_capped = 0.0;
        for i in 0..3 {
            if capped[i] {
                continue;
            }
            let alloc_base = remaining_base * (raw_shares[i] / share_sum);
            let headroom = f64::from(caps[i].saturating_sub(projected[i]));
            let base_to_cap = headroom / growth_mult[i];
            if alloc_base >= base_to_cap {
                projected[i] = caps[i];
                capped[i] = true;
                spent_on_capped += base_to_cap;
                any_newly_capped = true;
            }
        }
        if any_newly_capped {
            remaining_base = (remaining_base - spent_on_capped).max(0.0);
        } else {
            for i in 0..3 {
                if capped[i] {
                    continue;
                }
                let alloc_base = remaining_base * (raw_shares[i] / share_sum);
                let gain = (alloc_base * growth_mult[i]).round() as i32;
                projected[i] = clamp_stat(
                    current[i],
                    projected[i].saturating_add(gain),
                    limits[i],
                    curve_max,
                );
            }
            break;
        }
    }

    // Account for modest max-stamina growth from remaining training weeks/events
    // and avoid distorting early-week card decisions by momentary low current HP.
    // H.I.F Main (`produce-008`) has no training/outing weeks: do not inflate
    // maxStamina or assume an automatic 85% heal before Round 2.
    let (proj_max_stamina, proj_stamina) = if produce_id == "produce-008" {
        let p_max = max_stamina.max(1);
        let current_post_recovery = (i64::from(stamina) + base_recovery) as i32;
        let has_round1 = future.iter().any(|d| matches!(d, Day::Midterm));
        let expected_r2_hp = if has_round1 {
            current_post_recovery.saturating_sub(10)
        } else {
            current_post_recovery
        };
        (p_max, expected_r2_hp.clamp(1, p_max))
    } else {
        let stamina_growth = (future.len() as i32 / 3).min(8);
        let p_max = max_stamina.saturating_add(stamina_growth).max(1);
        let current_post_recovery = (i64::from(stamina) + base_recovery) as i32;
        let healthy_entry = ((i64::from(p_max) * 85) / 100) as i32;
        let p_stam = current_post_recovery
            .max(healthy_entry)
            .clamp(1, p_max);
        (p_max, p_stam)
    };

    ProjectedStats {
        vocal: projected[0],
        dance: projected[1],
        visual: projected[2],
        max_stamina: proj_max_stamina,
        stamina: proj_stamina,
    }
}

/// Target-weighted mean score-curve multiplier (in permil) at projected stats.
/// Used to scale `TrimmedMean` shop PP opportunity cost to realistic exam scores.
pub(super) fn projected_mean_multiplier(target: &Target, projected: ProjectedStats) -> f64 {
    if target.score_curve.is_empty() {
        return 0.0;
    }
    let w_vo = f64::from(target.vocal.max(1));
    let w_da = f64::from(target.dance.max(1));
    let w_vi = f64::from(target.visual.max(1));
    let m_vo = f64::from(target.multiplier(projected.vocal, |p| p.vocal));
    let m_da = f64::from(target.multiplier(projected.dance, |p| p.dance));
    let m_vi = f64::from(target.multiplier(projected.visual, |p| p.visual));
    (w_vo * m_vo + w_da * m_da + w_vi * m_vi) / (w_vo + w_da + w_vi)
}

// OpenBoardSnapshot resolves ordinary passives and their remaining uses.
// Already-fired permanent grants survive an exhausted source. HIF custom
// items resolve by their exact recipe, never by splitting the display ID.
pub(super) fn subscriptions(master: &Master, items: &mut [OpenItem]) -> R<Vec<Value>> {
    let mut extra = Vec::new();
    for item in items {
        let id = &item.id;
        let ordinary = master.row("ProduceItem", id);
        let mut grant = |key: &str, count: i32, recipe: bool| -> R<()> {
            let effect = master.row("ProduceEffect", key);
            if effect.is_null() {
                return Err(format!("unknown item effect {key}"));
            }
            let ty = tail(s(&effect["produceEffectType"]));
            if ty == "ExamPermanentAuditionStatusEnchant" || (recipe && ty == "ExamStatusEnchant") {
                let eid = s(&effect["produceExamStatusEnchantId"]);
                if master.enchant(eid).is_null() {
                    return Err(format!("unknown item enchant {eid}"));
                }
                for _ in 0..count {
                    extra.push(json!({"id":id,"effects":[{"id":eid}]}));
                }
            }
            Ok(())
        };
        if ordinary.is_null() {
            let custom = master.row("ProduceCustomizeItem", id);
            if custom.is_null() {
                return Err(format!(
                    "unknown item {id}; update bridge and run master-sync"
                ));
            }
            for key in refs(&custom["produceEffectIds"], "id") {
                grant(key, 1, true)?;
            }
        } else {
            item.fire_limit = n(&ordinary["fireLimit"]);
            if item.fire_count < 0 || (item.fire_limit > 0 && item.fire_count > item.fire_limit) {
                return Err(format!("invalid use count for {id}"));
            }
            if item.fire_count > 0 {
                for trigger in master.item_effects(id) {
                    let key = s(&trigger["produceEffectId"]);
                    if !key.is_empty() {
                        grant(key, item.fire_count, false)?;
                    }
                }
            }
        }
    }
    Ok(extra)
}

pub(super) fn build_exam_cell(
    master: &Master,
    produce_id: &str,
    idol_card_id: &str,
    target: &Target,
    projected: ProjectedStats,
    drinks: Vec<engine_core::OpenDrink>,
    mut items: Vec<OpenItem>,
    support_cards: Vec<engine_core::OpenSupportCard>,
) -> R<(Cell, ScheduleWeights)> {
    let plan = tail(s(&master.row("IdolCard", idol_card_id)["planType"]));
    let setting = s(&master.row("Produce", produce_id)["examSettingId"]);
    if !matches!(plan, "Plan1" | "Plan2" | "Plan3") || master.row("ExamSetting", setting).is_null()
    {
        return Err("unknown idol plan or exam setting; run master-sync".into());
    }
    if support_cards
        .iter()
        .any(|c| master.row("SupportCard", &c.support_card_id).is_null())
    {
        return Err("missing support card metadata".into());
    }
    let turn_targets = target.schedule()?;
    let extra = subscriptions(master, &mut items)?;
    let snap = OpenBoardSnapshot {
        setting_id: setting.into(),
        produce_id: produce_id.into(),
        idol_card_id: idol_card_id.into(),
        plan_type: plan.into(),
        step_type: "AuditionFinal".into(),
        limit_turn: target.turn as i32,
        current_turn: 1,
        max_stamina: projected.max_stamina,
        stamina: projected.stamina,
        vocal_config_parameter: target.vocal as i32,
        dance_config_parameter: target.dance as i32,
        visual_config_parameter: target.visual as i32,
        vocal_bonus_permil: target.multiplier(projected.vocal, |p| p.vocal),
        dance_bonus_permil: target.multiplier(projected.dance, |p| p.dance),
        visual_bonus_permil: target.multiplier(projected.visual, |p| p.visual),
        turn_targets,
        gimmick_ids: vec![target.gimmick_id.clone()],
        drinks,
        items,
        support_cards,
        ..Default::default()
    };
    let (mut board, _) = snap.to_board_json(master);
    if target.gimmick_id.is_empty() {
        // An explicit no-mechanics row supersedes generic master lookup.
        board["turnGimmicks"] = json!([]);
    } else if board["turnGimmicks"]
        .as_array()
        .is_none_or(|v| v.is_empty())
    {
        return Err(format!("missing final gimmicks {}", target.gimmick_id));
    }
    board["items"]
        .as_array_mut()
        .ok_or("missing exam subscriptions")?
        .extend(extra);
    // Fresh options only. No capture, skipInitialTurnStart, observed effects,
    // seed, score, or in-exam pool can be smuggled into a hypothetical deal.
    let mut exam = data!({});
    for key in [
        "planType",
        "rules",
        "limitTurn",
        "drawPerTurn",
        "playPerTurn",
        "turnEndStaminaRecovery",
        "stamina",
        "maxStamina",
        "parameter",
        "drinks",
        "items",
        "supportCards",
        "turnTargets",
        "extendLastTurnTarget",
        "turnPermils",
        "turnGimmicks",
        "attributePermils",
    ] {
        exam[key] = serde_json::from_value(board[key].take()).map_err(|e| e.to_string())?;
    }
    Ok((exam, target.weights()))
}

pub(super) fn project(
    master: &Master,
    state: &mut State,
    future: &[Day],
) -> R<(Cell, ScheduleWeights, ProjectedStats)> {
    let target = state.deck_context.forecast.final_exam.clone();
    let projected = project_final_stats(
        &state.produce_id,
        [state.vocal, state.dance, state.visual],
        [
            state.vocal_growth_rate_permil,
            state.dance_growth_rate_permil,
            state.visual_growth_rate_permil,
        ],
        [state.vocal_limit, state.dance_limit, state.visual_limit],
        state.stamina,
        state.max_stamina,
        state.before_audition_refresh_recovery_permil,
        &target,
        future,
    );
    let drinks = std::mem::take(&mut state.drinks);
    let items = std::mem::take(&mut state.deck_context.items);
    let support_cards = std::mem::take(&mut state.deck_context.support_cards);
    let (exam, weights) = build_exam_cell(
        master,
        &state.produce_id,
        &state.idol_card_id,
        &target,
        projected,
        drinks,
        items,
        support_cards,
    )?;
    Ok((exam, weights, projected))
}

/// Build an `exam_override` Cell for a candidate memory loadout by projecting
/// final stats/stamina with the loadout's flat stat bonuses, growth-rate bonuses,
/// max-stamina bonus, and optional extra P-items / exam status enchants.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_loadout_exam_override(
    master: &Master,
    produce_id: &str,
    idol_card_id: &str,
    target: &Target,
    base_current: [i32; 3],
    base_growth_permil: [i32; 3],
    limits: [i32; 3],
    base_stamina: i32,
    base_max_stamina: i32,
    before_audition_recovery_permil: i32,
    future: &[Day],
    stat_delta: [i32; 3],
    growth_delta_permil: [i32; 3],
    max_stamina_delta: i32,
    base_drinks: &[engine_core::OpenDrink],
    base_items: &[OpenItem],
    extra_items: &[OpenItem],
    extra_enchant_ids: &[String],
    base_supports: &[engine_core::OpenSupportCard],
) -> R<(Cell, ProjectedStats)> {
    let curve_max = target.max_curve_parameter();
    let start_stats = [
        clamp_stat(
            base_current[0],
            base_current[0].saturating_add(stat_delta[0]),
            limits[0],
            curve_max,
        ),
        clamp_stat(
            base_current[1],
            base_current[1].saturating_add(stat_delta[1]),
            limits[1],
            curve_max,
        ),
        clamp_stat(
            base_current[2],
            base_current[2].saturating_add(stat_delta[2]),
            limits[2],
            curve_max,
        ),
    ];
    let start_growth = [
        base_growth_permil[0].saturating_add(growth_delta_permil[0]),
        base_growth_permil[1].saturating_add(growth_delta_permil[1]),
        base_growth_permil[2].saturating_add(growth_delta_permil[2]),
    ];
    let start_max_stamina = base_max_stamina.saturating_add(max_stamina_delta).max(1);
    let start_stamina = base_stamina
        .saturating_add(max_stamina_delta)
        .clamp(1, start_max_stamina);
    let updated = project_final_stats(
        produce_id,
        start_stats,
        start_growth,
        limits,
        start_stamina,
        start_max_stamina,
        before_audition_recovery_permil,
        target,
        future,
    );
    let mut items = base_items.to_vec();
    items.extend(extra_items.iter().cloned());
    let (mut exam, _) = build_exam_cell(
        master,
        produce_id,
        idol_card_id,
        target,
        updated,
        base_drinks.to_vec(),
        items,
        base_supports.to_vec(),
    )?;
    if !extra_enchant_ids.is_empty() {
        let mut extra_cells = Vec::with_capacity(extra_enchant_ids.len());
        for (idx, eid) in extra_enchant_ids.iter().enumerate() {
            if eid.is_empty() {
                continue;
            }
            if master.enchant(eid).is_null() {
                return Err(format!("unknown memory exam status enchant {eid}"));
            }
            extra_cells.push(data!({
                "id": format!("memory-enchant-{idx}"),
                "effects": [{"id": eid.as_str()}]
            }));
        }
        if !extra_cells.is_empty() {
            let mut merged = engine_core::arr(&exam["items"]).to_vec();
            merged.extend(extra_cells);
            exam["items"] = Cell::Array(merged.into());
        }
    }
    let mut ov = data!({});
    for key in [
        "stamina",
        "maxStamina",
        "parameter",
        "attributePermils",
        "turnPermils",
        "items",
    ] {
        ov[key] = exam[key].clone();
    }
    Ok((ov, updated))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_target() -> Target {
        serde_json::from_value(json!({
            "gimmickId": "",
            "turn": 12,
            "vocal": 2,
            "dance": 1,
            "visual": 3,
            "scoreCurve": [
                {"parameter": 100, "vocal": 2000, "dance": 1200, "visual": 4000},
                {"parameter": 1500, "vocal": 6000, "dance": 4200, "visual": 9000}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn final_multipliers_interpolate_each_axis_and_reject_unordered_data() {
        let mut target: Target = serde_json::from_value(json!({
            "gimmickId":"", "turn":12,"vocal":2,"dance":1,"visual":3,
            "scoreCurve":[{"parameter":100,"vocal":2000,"dance":1200,"visual":4000},
                {"parameter":300,"vocal":3000,"dance":4200,"visual":4100}]
        }))
        .unwrap();
        assert_eq!(target.multiplier(90, |p| p.vocal), 2000);
        assert_eq!(target.multiplier(200, |p| p.dance), 2700);
        assert_eq!(target.multiplier(400, |p| p.visual), 4100);
        assert_eq!(target.schedule().unwrap().last().unwrap(), "visual");
        assert_eq!(target.weights().visual, 3);
        target.score_curve.reverse();
        assert!(target.schedule().is_err());
    }

    #[test]
    fn final_stat_projection_scales_with_remaining_schedule_growth_and_caps() {
        let target = sample_target();
        let future = vec![
            Day::SpLesson,
            Day::Lesson,
            Day::SpLesson,
            Day::Event,
            Day::Midterm,
            Day::SpLesson,
        ];
        let proj = project_final_stats(
            "produce-006",
            [200, 150, 260],
            [100, 50, 250],
            [1200, 1000, 1400],
            5,
            30,
            500,
            &target,
            &future,
        );
        // Primary visual axis with higher weight + growth should grow most.
        assert!(proj.visual > 600 && proj.visual <= 1400);
        assert!(proj.visual - 260 > proj.vocal - 200);
        assert!(proj.vocal - 200 > proj.dance - 150);
        // Early-week low current HP (5) does not cripple final exam stamina.
        assert!(proj.max_stamina >= 32);
        assert!(proj.stamina >= 25);

        // Imminent final (empty future) uses exact current stats & exact post-recovery HP.
        let imminent = project_final_stats(
            "produce-006",
            [900, 700, 1300],
            [100, 50, 250],
            [1200, 1000, 1400],
            10,
            36,
            500,
            &target,
            &[],
        );
        assert_eq!(imminent.vocal, 900);
        assert_eq!(imminent.dance, 700);
        assert_eq!(imminent.visual, 1300);
        assert_eq!(imminent.max_stamina, 36);
        assert_eq!(imminent.stamina, 28); // 10 + 36*500/1000 = 28
    }

    #[test]
    fn default_objectives_match_evaluation_lua_curves() {
        assert!(matches!(
            default_objective("produce-001"),
            Objective::RatingCurve { ref bands } if bands.len() == 7
        ));
        assert!(matches!(
            default_objective("produce-006"),
            Objective::RatingCurve { ref bands } if bands.len() == 5
        ));
        assert!(matches!(
            default_objective("produce-008"),
            Objective::RatingCurve { ref bands }
                if bands.len() == 6
                    && bands[0].slope_permil > 0.0
                    && ((600_000.0 * bands[0].slope_permil / 1000.0 + bands[0].intercept) - (-2_000.0)).abs() < 1e-9
        ));
        assert!(matches!(
            default_objective("produce-004"),
            Objective::TrimmedMean { trim_fraction } if (trim_fraction - 0.10).abs() < 1e-9
        ));
        assert!(matches!(
            default_objective("produce-005"),
            Objective::TrimmedMean { .. }
        ));
        assert_eq!(rating_coefficient("produce-008"), 2.0);
        assert_eq!(rating_coefficient("produce-006"), 2.1);
        assert_eq!(rating_coefficient("produce-004"), 2.3);
    }

    #[test]
    fn growth_rate_bonus_increases_projected_final_stats_on_primary_axis() {
        let target = sample_target();
        let future = vec![
            Day::SpLesson,
            Day::Lesson,
            Day::SpLesson,
            Day::Event,
            Day::Midterm,
            Day::SpLesson,
            Day::Lesson,
        ];
        let base = project_final_stats(
            "produce-006",
            [180, 150, 220],
            [100, 50, 150],
            [1500, 1500, 1500],
            30,
            30,
            500,
            &target,
            &future,
        );
        let with_growth = project_final_stats(
            "produce-006",
            [180, 150, 220],
            [100, 50, 350],
            [1500, 1500, 1500],
            30,
            30,
            500,
            &target,
            &future,
        );
        assert!(with_growth.visual > base.visual + 80);
        assert!(
            (with_growth.vocal + with_growth.dance + with_growth.visual)
                > (base.vocal + base.dance + base.visual) + 50
        );
    }

    #[test]
    fn calibrated_projection_matches_produce_003_007_and_008_entry_hp() {
        // produce-003 (Hajime Master) day 5: realistic gains avoid the old -1430 underestimation.
        let master_target: Target = serde_json::from_value(json!({
            "gimmickId": "",
            "turn": 12,
            "vocal": 1,
            "dance": 3,
            "visual": 2,
            "scoreCurve": [
                {"parameter": 100, "vocal": 1500, "dance": 3000, "visual": 2000},
                {"parameter": 1800, "vocal": 5500, "dance": 9500, "visual": 7000}
            ]
        }))
        .unwrap();
        let future_003 = vec![
            Day::SpLesson,
            Day::Lesson,
            Day::Event,
            Day::SpLesson,
            Day::Shop,
            Day::Midterm,
            Day::SpLesson,
            Day::Lesson,
            Day::Event,
            Day::SpLesson,
            Day::Shop,
        ];
        let p003 = project_final_stats(
            "produce-003",
            [260, 420, 300],
            [120, 260, 140],
            [1800, 1800, 1800],
            24,
            34,
            500,
            &master_target,
            &future_003,
        );
        let sum_003 = p003.vocal + p003.dance + p003.visual;
        assert!(
            sum_003 >= 2700 && p003.dance >= 1450,
            "produce-003 early projected sum should be realistic (>=2700), got {sum_003} ({p003:?})"
        );

        // produce-007 (H.I.F Qualifier) day 3: realistic gains avoid the old -1320..-1875 shortfall.
        let qual_target: Target = serde_json::from_value(json!({
            "gimmickId": "",
            "turn": 12,
            "vocal": 1,
            "dance": 3,
            "visual": 1,
            "scoreCurve": [
                {"parameter": 100, "vocal": 2000, "dance": 3500, "visual": 2000},
                {"parameter": 3000, "vocal": 7500, "dance": 11000, "visual": 7500}
            ]
        }))
        .unwrap();
        let future_007 = vec![
            Day::SpLesson,
            Day::Event,
            Day::SpLesson,
            Day::Lesson,
            Day::Shop,
            Day::Midterm,
            Day::SpLesson,
            Day::Event,
            Day::SpLesson,
            Day::Midterm,
            Day::SpLesson,
            Day::Event,
            Day::Shop,
            Day::SpLesson,
        ];
        let p007 = project_final_stats(
            "produce-007",
            [350, 500, 350],
            [150, 250, 150],
            [3000, 3000, 3000],
            28,
            36,
            500,
            &qual_target,
            &future_007,
        );
        let sum_007 = p007.vocal + p007.dance + p007.visual;
        assert!(
            sum_007 >= 3900,
            "produce-007 early projected sum should be realistic (>=3900), got {sum_007} ({p007:?})"
        );

        // produce-008 (H.I.F Main): no stamina_growth inflation and no fake 85% heal before R2.
        let p008_pre_r1 = project_final_stats(
            "produce-008",
            [1500, 2800, 1400],
            [100, 200, 100],
            [3000, 3000, 3000],
            36,
            36,
            0,
            &qual_target,
            &[Day::Shop, Day::Midterm, Day::Shop],
        );
        assert_eq!(p008_pre_r1.max_stamina, 36);
        assert_eq!(p008_pre_r1.stamina, 26); // accounts for R1 net drain instead of 37

        let p008_interval = project_final_stats(
            "produce-008",
            [1500, 2800, 1400],
            [100, 200, 100],
            [3000, 3000, 3000],
            15,
            36,
            0,
            &qual_target,
            &[Day::Shop],
        );
        assert_eq!(p008_interval.max_stamina, 36);
        assert_eq!(p008_interval.stamina, 15); // never artificially bumped to 31..37

        // produce-008 Week-1 early steps (2 SP lessons + 2 school events + Shop + Midterm + Interval):
        // calibrated gains match ~+989 real Week-1 gains instead of underpredicting by -415.
        let hif_main_target: Target = serde_json::from_value(json!({
            "gimmickId": "",
            "turn": 12,
            "vocal": 3,
            "dance": 1,
            "visual": 1,
            "scoreCurve": [
                {"parameter": 100, "vocal": 2000, "dance": 1200, "visual": 1200},
                {"parameter": 3200, "vocal": 9000, "dance": 5000, "visual": 5000}
            ]
        }))
        .unwrap();
        let p008_w1 = project_final_stats(
            "produce-008",
            [2541, 1221, 807],
            [200, 100, 100],
            [3200, 3200, 3200],
            37,
            37,
            0,
            &hif_main_target,
            &[
                Day::Event,
                Day::SpLesson,
                Day::Event,
                Day::SpLesson,
                Day::Shop,
                Day::Midterm,
                Day::Shop,
            ],
        );
        let gain_008 = (p008_w1.vocal + p008_w1.dance + p008_w1.visual) - (2541 + 1221 + 807);
        assert!(
            (800..=1150).contains(&gain_008) && p008_w1.vocal >= 3100,
            "produce-008 Week-1 projected gain should match ~+989 real gains, got +{gain_008} ({p008_w1:?})"
        );

        // Water-filling cap monotonicity: higher primary growth never lowers total projected stats.
        let low_g = project_final_stats(
            "produce-006",
            [200, 200, 240],
            [50, 50, 100],
            [1500, 1500, 1500],
            30,
            30,
            500,
            &sample_target(),
            &future_003,
        );
        let high_g = project_final_stats(
            "produce-006",
            [200, 200, 240],
            [50, 50, 580],
            [1500, 1500, 1500],
            30,
            30,
            500,
            &sample_target(),
            &future_003,
        );
        assert!(
            (high_g.vocal + high_g.dance + high_g.visual)
                > (low_g.vocal + low_g.dance + low_g.visual),
            "water-filling must overflow capped primary training to secondary axes: low={low_g:?} high={high_g:?}"
        );
    }
}
