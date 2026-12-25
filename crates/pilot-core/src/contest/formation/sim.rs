//! `NativeAuto` + `SimCore` parallel battle simulator, seed schedule, settlement,
//! and summary statistics (exact parity with `engine-contest`).

use engine_contest::model::*;
use engine_core::{
    audit_setup::contest_opening,
    data, n,
    native_auto::{AutoBoard, Session},
    refs, s, tail, Cell, Master, OpenBoardSnapshot, R,
};
use rayon::prelude::*;
use serde_json::{json, Value};

use super::{Context, SolveError, SolveResult};

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) struct Role {
    pub(super) stage: i32,
    pub(super) position: usize,
    pub(super) rival: bool,
}

impl Role {
    /// Identical to `engine-contest`'s `Role::seed` so re-evaluated series match `mode = "simulate"`.
    pub(super) fn seed(self, root: u32, sample: usize) -> u32 {
        let role = (self.stage as u32 - 1) * 8 + self.position as u32 * 2 + self.rival as u32;
        const MASK: u32 = i32::MAX as u32;
        let counter = (sample as u32) << 5 | role;
        let mut x = ((u64::from(counter) + u64::from(root)) % u64::from(MASK)) as u32 + 1;
        x = (x ^ (x >> 16)).wrapping_mul(0x7feb_352d) & MASK;
        let key = (0x846c_a68b ^ root.rotate_left(9).wrapping_mul(0x9e37_79b9)) | 1;
        x = (x ^ (x >> 15)).wrapping_mul(key) & MASK;
        x ^ (x >> 16)
    }
}

pub(super) fn search_seed(root: u32) -> u32 {
    root ^ (1 << 22)
}

fn common_deck<'a>(rules: &'a PvpRules, plan: &str) -> R<&'a PvpCommonDeck> {
    let mut decks = rules.common_decks.iter().filter(|d| d.plan_type == plan);
    let deck = decks
        .next()
        .ok_or_else(|| format!("no contest deck for {plan}"))?;
    if decks.next().is_some() {
        return Err(format!("duplicate contest deck for {plan}"));
    }
    Ok(deck)
}

pub(super) fn prepare_slot_actor(
    rules: &PvpRules,
    stage: &PvpStage,
    slot: &PvpSlot,
) -> R<Actor> {
    let m = &slot.main;
    let base = common_deck(rules, &m.plan_type)?;
    if base.cards.is_empty() || slot.memory_cards.is_empty() {
        return Err(format!("incomplete contest deck for {}", m.idol_card_id));
    }
    let rounded = |v: i32| -> R<i32> {
        if !(1..=1_000_000).contains(&v) {
            return Err("invalid attribute bonus".into());
        }
        Ok((v + 9) / 10 * 10)
    };
    Ok(Actor {
        character_id: m.character_id.clone(),
        idol_card_id: m.idol_card_id.clone(),
        plan_type: m.plan_type.clone(),
        exam_effect_type: slot.exam_effect_type.clone(),
        cards: base
            .cards
            .iter()
            .map(|c| &c.form)
            .chain(&slot.memory_cards)
            .cloned()
            .collect(),
        item_ids: stage
            .item_ids
            .iter()
            .chain(&slot.memory_item_ids)
            .cloned()
            .collect(),
        max_stamina: slot.stamina,
        vocal_bonus_permil: rounded(slot.vocal_bonus_permil)?,
        dance_bonus_permil: rounded(slot.dance_bonus_permil)?,
        visual_bonus_permil: rounded(slot.visual_bonus_permil)?,
    })
}

fn build_items(master: &Master, ids: &[String]) -> R<Cell> {
    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        if !master.row("ProduceItem", id).is_null() {
            items.push(Cell::from(id.as_str()));
            continue;
        }
        let recipe = master.row("ProduceCustomizeItem", id);
        if recipe.is_null() {
            return Err(format!("unknown contest item {id}"));
        }
        if !refs(&recipe["produceExamEffectIds"], "id").is_empty() {
            return Err(format!("unsupported direct exam recipe {id}"));
        }
        for key in refs(&recipe["produceEffectIds"], "id") {
            let row = master.row("ProduceEffect", key);
            if row.is_null() {
                return Err(format!("missing item effect {key}"));
            }
            if matches!(
                tail(s(&row["produceEffectType"])),
                "ExamStatusEnchant" | "ExamPermanentAuditionStatusEnchant"
            ) {
                let eid = s(&row["produceExamStatusEnchantId"]);
                if master.enchant(eid).is_null() {
                    return Err(format!("unknown item enchant {eid}"));
                }
                items.push(data!({"id":id, "effects":[{"id":eid,"uses":0}]}));
            }
        }
    }
    Ok(Cell::array(items))
}

struct PreparedActor<'a> {
    ctx: &'a Context<'a>,
    rules: &'a PvpRules,
    actor: &'a Actor,
    turns: usize,
    weights: Cell,
    cards: Vec<Cell>,
    opts: Cell,
}

fn prepare_actor<'a>(
    ctx: &'a Context<'a>,
    rules: &'a PvpRules,
    stage: &PvpStage,
    actor: &'a Actor,
) -> SolveResult<PreparedActor<'a>> {
    ctx.check()?;
    let bonus = [
        actor.vocal_bonus_permil,
        actor.dance_bonus_permil,
        actor.visual_bonus_permil,
    ];
    if actor.idol_card_id.is_empty()
        || actor.character_id.is_empty()
        || actor.exam_effect_type.is_empty()
        || !matches!(actor.plan_type.as_str(), "Plan1" | "Plan2" | "Plan3")
        || !(1..=10000).contains(&actor.max_stamina)
        || !(1..=128).contains(&actor.cards.len())
        || bonus.iter().any(|v| !(1..=1_000_000).contains(v))
    {
        return Err(SolveError::Message(format!(
            "invalid contest actor {}",
            actor.idol_card_id
        )));
    }
    let master = &ctx.master;
    let weights = data!({"vocal":stage.vocal,"dance":stage.dance,"visual":stage.visual});
    let mut cards = Vec::with_capacity(actor.cards.len());
    for card in &actor.cards {
        let row = master.card(&card.id, card.upgrade_count);
        if row.is_null() || n(&row["upgradeCount"]) != card.upgrade_count {
            return Err(SolveError::Message(format!(
                "unknown contest card {} +{}",
                card.id, card.upgrade_count
            )));
        }
        if !(0..=127).contains(&card.customize_count)
            || (card.customize_count > 0 && card.customize_grow_effect_ids.is_empty())
            || card
                .customize_grow_effect_ids
                .iter()
                .any(|id| master.grow(id).is_null())
        {
            return Err(SolveError::Message(format!(
                "unresolved customization on {}",
                card.id
            )));
        }
        cards.push(data!({
            "id": card.id,
            "upgradeCount": card.upgrade_count,
            "customizeCount": card.customize_count,
            "customizeGrowEffectIds": card.customize_grow_effect_ids
        }));
    }
    let setting = master.row("ExamSetting", &rules.exam_setting_id);
    let mut opts = data!({
        "planType": actor.plan_type,
        "startTurn": 1,
        "limitTurn": stage.turn,
        "strict": true,
        "drawPerTurn": n(&setting["turnStartDistribute"]),
        "stamina": actor.max_stamina,
        "maxStamina": actor.max_stamina,
        "attributePermils": {"vocal": bonus[0], "dance": bonus[1], "visual": bonus[2]},
        "parameterRouting": "turn",
        "extendLastTurnTarget": true,
        "autoEndTurn": true,
        "rules": setting,
        "items": build_items(master, &actor.item_ids)?,
        "randomState": null,
        "turnTargets": null,
        "turnPermils": null,
        "deck": null,
        "examType": "Contest",
        "autoSelectContext": {
            "examType": "Contest",
            "planType": actor.plan_type,
            "mainEffectType": actor.exam_effect_type
        }
    });
    if !stage.gimmick_id.is_empty() {
        let snapshot = OpenBoardSnapshot {
            setting_id: rules.exam_setting_id.clone(),
            current_turn: 1,
            limit_turn: stage.turn,
            gimmick_ids: vec![stage.gimmick_id.clone()],
            ..Default::default()
        };
        let (mut wire, _) = snapshot.to_board_json(master);
        if wire["turnGimmicks"]
            .as_array()
            .is_none_or(|rows| rows.is_empty())
        {
            return Err(SolveError::Message(format!(
                "unknown contest gimmick {}",
                stage.gimmick_id
            )));
        }
        opts["turnGimmicks"] =
            serde_json::from_value(wire["turnGimmicks"].take()).map_err(|e| e.to_string())?;
    }
    Ok(PreparedActor {
        ctx,
        rules,
        actor,
        turns: stage.turn as usize,
        weights,
        cards,
        opts,
    })
}

fn run_single_exam<'a>(
    prepared: &PreparedActor<'a>,
    seed: u32,
    scratch: &mut Option<Session<'a>>,
) -> SolveResult<i32> {
    let ctx = prepared.ctx;
    let actor = prepared.actor;
    ctx.check()?;
    let (targets, order, rng) = contest_opening(
        seed,
        prepared.turns,
        &prepared.weights,
        prepared.cards.len(),
    )?;
    let mut opts = prepared.opts.clone();
    let bonuses = &prepared.opts["attributePermils"];
    opts["randomState"] = rng.into();
    opts["turnTargets"] = data!(targets);
    opts["turnPermils"] = Cell::array(targets.iter().map(|&t| bonuses[t].clone()).collect());
    opts["deck"] = Cell::array(
        order
            .into_iter()
            .map(|i| prepared.cards[i].clone())
            .collect(),
    );
    let mut board = AutoBoard::from_opening_cell(ctx.master.clone(), opts)?;
    board
        .fire_opening_audition_entry()
        .map_err(|e| format!("contest opening: {e:?} {:?}", board.unmodeled()))?;

    let session = match scratch {
        Some(session) => session,
        None => {
            let d = common_deck(prepared.rules, &actor.plan_type)?;
            scratch.insert(ctx.ai.session(
                &board,
                &actor.exam_effect_type,
                d.search_turns,
                d.search_commands,
            )?)
        }
    };

    let mut ordinal = 0usize;
    while !board.is_finished() {
        let stop_reason = std::cell::RefCell::new(None);
        let search_res = session.search(&mut board, &|| match ctx.check() {
            Ok(()) => Ok(()),
            Err(err) => {
                *stop_reason.borrow_mut() = Some(err);
                Err(String::new())
            }
        });
        let segment = search_res.map_err(|msg| {
            stop_reason
                .into_inner()
                .unwrap_or(SolveError::Message(msg))
        })?;
        for &action in segment.actions() {
            ordinal += 1;
            let turn = board.turn();
            if board.is_finished() {
                return Err(SolveError::Message(format!(
                    "command {ordinal}: exam already finished"
                )));
            }
            if ordinal > 512 || turn > 128 {
                return Err("contest exam exceeded command or turn limit".into());
            }
            if action < -1
                || (action >= 0
                    && (action as usize >= board.hand_len()
                        || !board.can_play_card(action as usize)))
            {
                return Err(SolveError::Message(format!(
                    "command {ordinal}, turn {turn}: illegal action {action}"
                )));
            }
            board.step(action).map_err(|e| {
                format!(
                    "command {ordinal}, turn {turn} action {action}: {e:?} {:?}",
                    board.unmodeled()
                )
            })?;
            if board.is_unsupported() || board.unmodeled_len() > 0 {
                return Err(SolveError::Message(format!(
                    "unsupported contest effects: {:?}",
                    board.unmodeled()
                )));
            }
        }
    }
    Ok(board.score_of())
}

/// Runs `count` exams for a single actor on the calling thread, reusing ONE `Session`.
/// Used when parallelizing across candidates in Stage 2 (avoids N redundant session setups).
pub(super) fn sample_actor_serial(
    ctx: &Context,
    rules: &PvpRules,
    stage: &PvpStage,
    actor: &Actor,
    start_sample: usize,
    count: usize,
    seed_fn: impl Fn(usize) -> u32,
) -> SolveResult<Vec<i32>> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let prepared = prepare_actor(ctx, rules, stage, actor)
        .map_err(|e| e.with_context(|| format!("stage {} {}", stage.stage, actor.idol_card_id)))?;
    let mut scores = Vec::with_capacity(count);
    let mut scratch = None;
    for offset in 0..count {
        let seed = seed_fn(start_sample + offset);
        let score = run_single_exam(&prepared, seed, &mut scratch).map_err(|e| {
            e.with_context(|| format!("stage {} {} seed {seed}", stage.stage, actor.idol_card_id))
        })?;
        scores.push(score);
    }
    Ok(scores)
}

pub(super) fn sample_actor_range(
    ctx: &Context,
    rules: &PvpRules,
    stage: &PvpStage,
    actor: &Actor,
    start_sample: usize,
    count: usize,
    seed_fn: impl Fn(usize) -> u32 + Sync,
) -> SolveResult<Vec<i32>> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let prepared = prepare_actor(ctx, rules, stage, actor)
        .map_err(|e| e.with_context(|| format!("stage {} {}", stage.stage, actor.idol_card_id)))?;
    let width = count.div_ceil(rayon::current_num_threads()).max(1);
    let mut scores = vec![0i32; count];
    scores
        .par_chunks_mut(width)
        .enumerate()
        .try_for_each(|(chunk, out)| -> SolveResult<()> {
            let mut scratch = None;
            for (offset, slot) in out.iter_mut().enumerate() {
                let sample_idx = start_sample + chunk * width + offset;
                let seed = seed_fn(sample_idx);
                *slot = run_single_exam(&prepared, seed, &mut scratch).map_err(|e| {
                    e.with_context(|| {
                        format!("stage {} {} seed {seed}", stage.stage, actor.idol_card_id)
                    })
                })?;
            }
            Ok(())
        })?;
    Ok(scores)
}

pub(super) fn settle(own: &[i32], rival: &[i32], bonus_permil: i32) -> R<Settlement> {
    fn side(scores: &[i32]) -> R<(i32, i32)> {
        let best = *scores.iter().max().ok_or("empty contest stage lineup")?;
        if scores.iter().any(|&x| x < 0) {
            return Err("negative contest score".into());
        }
        let total = scores
            .iter()
            .try_fold(0i32, |acc, &v| acc.checked_add(v))
            .ok_or("contest score overflow")?;
        Ok((best, total))
    }
    let (a, user_battle_score) = side(own)?;
    let (b, rival_battle_score) = side(rival)?;
    let first = a >= b;
    let bonus = (i64::from(a.max(b)) * i64::from(bonus_permil) / 1000) as i32;
    let (user_win_bonus, rival_win_bonus) = if first { (bonus, 0) } else { (0, bonus) };
    let user_total_score = user_battle_score
        .checked_add(user_win_bonus)
        .ok_or("contest total overflow")?;
    let rival_total_score = rival_battle_score
        .checked_add(rival_win_bonus)
        .ok_or("contest total overflow")?;
    Ok(Settlement {
        user_battle_score,
        rival_battle_score,
        user_win_bonus,
        rival_win_bonus,
        user_total_score,
        rival_total_score,
        is_win: user_total_score > rival_total_score
            || (user_total_score == rival_total_score && first),
    })
}

pub(super) fn series_win(won: usize, stages: usize) -> R<bool> {
    if !matches!(stages, 1 | 3) || won > stages {
        return Err("invalid contest series".into());
    }
    Ok(won > stages / 2)
}

pub(super) fn mean_i32(scores: &[i32]) -> f64 {
    if scores.is_empty() {
        return 0.0;
    }
    scores.iter().map(|&s| i64::from(s)).sum::<i64>() as f64 / scores.len() as f64
}

pub(super) fn distribution_json(mut scores: Vec<i32>) -> Value {
    if scores.is_empty() {
        return json!({"mean": 0.0, "p10": 0, "p50": 0, "p90": 0});
    }
    scores.sort_unstable();
    let quantile = |p: usize| scores[(p * scores.len()).div_ceil(100) - 1];
    json!({
        "mean": mean_i32(&scores),
        "p10": quantile(10),
        "p50": quantile(50),
        "p90": quantile(90),
    })
}
