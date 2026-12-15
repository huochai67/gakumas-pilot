use super::{State, SEED};
use engine_core::{
    audit_setup::audit_prepare, data, n, refs, s, tail, Cell, Master, OpenBoardSnapshot, OpenItem,
    R,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Target {
    gimmick_id: String,
    turn: usize,
    vocal: u32,
    dance: u32,
    visual: u32,
    score_curve: Vec<Point>,
}

#[derive(Deserialize)]
struct Point {
    parameter: i32,
    vocal: i32,
    dance: i32,
    visual: i32,
}

impl Target {
    fn multiplier(&self, stat: i32, field: fn(&Point) -> i32) -> i32 {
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

    // This is an independent, shared projection from the visible battle
    // weights. It never uses the actual final's schedule or random state.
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

// OpenBoardSnapshot resolves ordinary passives and their remaining uses.
// Already-fired permanent grants survive an exhausted source. HIF custom
// items resolve by their exact recipe, never by splitting the display ID.
fn subscriptions(master: &Master, items: &mut [OpenItem]) -> R<Vec<Value>> {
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

pub(super) fn project(master: &Master, state: &mut State) -> R<Cell> {
    let plan = tail(s(&master.row("IdolCard", &state.idol_card_id)["planType"]));
    let setting = s(&master.row("Produce", &state.produce_id)["examSettingId"]);
    if !matches!(plan, "Plan1" | "Plan2" | "Plan3") || master.row("ExamSetting", setting).is_null()
    {
        return Err("unknown idol plan or exam setting; run master-sync".into());
    }
    let dc = &mut state.deck_context;
    let target = &dc.forecast.final_exam;
    if dc
        .support_cards
        .iter()
        .any(|c| master.row("SupportCard", &c.support_card_id).is_null())
    {
        return Err("missing support card metadata".into());
    }
    let turn_targets = target.schedule()?;
    let extra = subscriptions(master, &mut dc.items)?;
    let recovery = i64::from(state.max_stamina)
        * i64::from(state.before_audition_refresh_recovery_permil)
        / 1000;
    let stamina = (i64::from(state.stamina) + recovery).min(i64::from(state.max_stamina)) as i32;
    let snap = OpenBoardSnapshot {
        setting_id: setting.into(),
        produce_id: state.produce_id.clone(),
        idol_card_id: state.idol_card_id.clone(),
        plan_type: plan.into(),
        step_type: "AuditionFinal".into(),
        limit_turn: target.turn as i32,
        current_turn: 1,
        max_stamina: state.max_stamina,
        stamina,
        vocal_config_parameter: target.vocal as i32,
        dance_config_parameter: target.dance as i32,
        visual_config_parameter: target.visual as i32,
        vocal_bonus_permil: target.multiplier(state.vocal, |p| p.vocal),
        dance_bonus_permil: target.multiplier(state.dance, |p| p.dance),
        visual_bonus_permil: target.multiplier(state.visual, |p| p.visual),
        turn_targets,
        gimmick_ids: vec![target.gimmick_id.clone()],
        drinks: std::mem::take(&mut state.drinks),
        items: std::mem::take(&mut dc.items),
        support_cards: std::mem::take(&mut dc.support_cards),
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
    Ok(exam)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        target.score_curve.reverse();
        assert!(target.schedule().is_err());
    }
}
