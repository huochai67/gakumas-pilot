//! Position alignment, Stage-4 independent full-precision re-evaluation cache,
//! and Master name enrichment / JSON presentation.

use std::collections::{hash_map::Entry, HashMap, HashSet};

use engine_contest::model::*;
use engine_core::{s, tail, Master};
use serde_json::{json, Value};

use super::inventory::IndexedInventory;
use super::physics::{assemble_slot, find_team, Curve};
use super::request::Objective;
use super::sim::{
    distribution_json, mean_i32, prepare_slot_actor, sample_actor_range, series_win, settle, Role,
};
use super::{Board, Context, Outcome, Pair, SolveError, SolveResult, TeamCols, POSITIONS};

/// Keep unchanged pairs in their original physical slots for CRN reuse and minimal player edits.
pub(super) fn align_board_positions(
    baseline: &Board,
    target: &Board,
    stages: &[&PvpStage],
) -> Board {
    let mut aligned = [[None; POSITIONS]; 3];
    for (s, stage) in stages.iter().enumerate() {
        let unlocked = stage.unlocked_slots as usize;
        let mut remaining: Vec<Pair> = target[s].iter().flatten().copied().collect();
        for pos in 0..unlocked {
            if let Some(base_pair) = baseline[s][pos] {
                if let Some(idx) = remaining.iter().position(|&p| p == base_pair) {
                    aligned[s][pos] = Some(base_pair);
                    remaining.remove(idx);
                }
            }
        }
        let mut iter = remaining.into_iter();
        for slot in &mut aligned[s][..unlocked] {
            if slot.is_none() {
                *slot = iter.next();
            }
        }
    }
    aligned
}

pub(super) struct ReevalCache<'a> {
    ctx: &'a Context<'a>,
    rules: &'a PvpRules,
    seed: u32,
    samples: usize,
    index: HashMap<(Role, Actor), usize>,
    scores: Vec<Vec<i32>>,
}

impl<'a> ReevalCache<'a> {
    pub(super) fn new(ctx: &'a Context<'a>, rules: &'a PvpRules, seed: u32, samples: usize) -> Self {
        Self {
            ctx,
            rules,
            seed,
            samples,
            index: HashMap::new(),
            scores: Vec::new(),
        }
    }

    fn column(
        &mut self,
        stage: &PvpStage,
        position: usize,
        rival: bool,
        slot: &PvpSlot,
    ) -> SolveResult<usize> {
        let actor = prepare_slot_actor(self.rules, stage, slot)?;
        let role = Role {
            stage: stage.stage,
            position,
            rival,
        };
        let entry = match self.index.entry((role, actor)) {
            Entry::Occupied(found) => return Ok(*found.get()),
            Entry::Vacant(new) => new,
        };
        let scores = sample_actor_range(
            self.ctx,
            self.rules,
            stage,
            &entry.key().1,
            0,
            self.samples,
            |i| role.seed(self.seed, i),
        )?;
        let id = self.scores.len();
        entry.insert(id);
        self.scores.push(scores);
        Ok(id)
    }

    pub(super) fn eval_rival_teams(
        &mut self,
        stages: &[&PvpStage],
        teams: &[PvpTeam],
    ) -> SolveResult<Vec<TeamCols>> {
        let mut cols = Vec::with_capacity(stages.len());
        for stage in stages {
            let mut row = [None; POSITIONS];
            let team = find_team(teams, stage.stage)?;
            for (pos, slot) in team.slots.iter().enumerate() {
                if let Some(slot) = slot {
                    if pos >= POSITIONS {
                        return Err(SolveError::Message(format!(
                            "stage {} rival occupies out-of-range slot {}",
                            stage.stage,
                            pos + 1
                        )));
                    }
                    row[pos] = Some(self.column(stage, pos, true, slot)?);
                }
            }
            cols.push(row);
        }
        Ok(cols)
    }

    pub(super) fn compare_vs_rival(
        &self,
        own: &[TeamCols],
        rival: &[TeamCols],
        bonus_permil: i32,
    ) -> SolveResult<(Outcome, Vec<usize>)> {
        let mut outcome = Outcome::default();
        let mut stage_wins = vec![0usize; own.len()];
        let mut own_buf = [0i32; POSITIONS];
        let mut rival_buf = [0i32; POSITIONS];
        for i in 0..self.samples {
            let mut won = 0usize;
            for (s, (a, b)) in own.iter().zip(rival).enumerate() {
                let mut n = 0;
                for id in a.iter().flatten() {
                    own_buf[n] = self.scores[*id][i];
                    n += 1;
                }
                let mut m = 0;
                for id in b.iter().flatten() {
                    rival_buf[m] = self.scores[*id][i];
                    m += 1;
                }
                if n == 0 {
                    // Unpopulated baseline stage loses automatically (rival still earns first-place bonus).
                    let r_sum: i64 = rival_buf[..m].iter().map(|&v| i64::from(v)).sum();
                    let r_max: i64 = rival_buf[..m].iter().copied().max().unwrap_or(0).into();
                    let r_bonus = r_max * i64::from(bonus_permil) / 1000;
                    outcome.margin -= r_sum + r_bonus;
                    continue;
                }
                let row = settle(&own_buf[..n], &rival_buf[..m], bonus_permil)?;
                if row.is_win {
                    won += 1;
                    stage_wins[s] += 1;
                }
                outcome.margin +=
                    i64::from(row.user_total_score) - i64::from(row.rival_total_score);
            }
            outcome.stage_wins += won;
            outcome.wins += series_win(won, own.len())? as usize;
        }
        Ok((outcome, stage_wins))
    }
}

pub(super) struct EvaluatedFormation {
    pub(super) board: Board,
    pub(super) cols: Vec<TeamCols>,
    slots: Vec<[Option<PvpSlot>; POSITIONS]>,
    stage_raw_scores: Vec<Vec<i32>>,
    stage_with_bonus_scores: Vec<Vec<i32>>,
    pub(super) total_mean: f64,
    pub(super) total_with_bonus_mean: f64,
    pub(super) total_power: i64,
    pub(super) target_outcome: Option<Outcome>,
}

pub(super) struct ReevalEnv<'a> {
    pub(super) inv: &'a IndexedInventory<'a>,
    pub(super) stages: &'a [&'a PvpStage],
    pub(super) curves: &'a [Curve<'a>],
    pub(super) conversions: &'a [PvpConversion],
    pub(super) master: &'a Master,
    pub(super) allow_inferred: bool,
    pub(super) target_rival_cols: Option<&'a [TeamCols]>,
    pub(super) bonus_permil: i32,
}

pub(super) fn evaluate_board_full(
    cache: &mut ReevalCache,
    env: &ReevalEnv,
    board: Board,
) -> SolveResult<EvaluatedFormation> {
    let mut cols = Vec::with_capacity(env.stages.len());
    let mut slots_out = Vec::with_capacity(env.stages.len());
    let mut stage_raw_scores = Vec::with_capacity(env.stages.len());
    let mut stage_with_bonus_scores = Vec::with_capacity(env.stages.len());
    let mut total_mean = 0.0;
    let mut total_with_bonus_mean = 0.0;
    let mut total_power = 0i64;

    for (s, stage) in env.stages.iter().enumerate() {
        let mut row_cols = [None; POSITIONS];
        let mut row_slots: [Option<PvpSlot>; POSITIONS] = Default::default();
        for pos in 0..POSITIONS {
            let Some(pair) = board[s][pos] else { continue };
            let slot = if let Some(&base_slot) = env.inv.baseline_slots.get(&(s, pair)) {
                base_slot.clone()
            } else {
                let (effect, _) = env
                    .inv
                    .resolve_effect(pair, env.master, env.allow_inferred)
                    .ok_or("missing strategy during re-evaluation")?;
                let native_power = env.inv.native_powers.get(&pair).copied();
                assemble_slot(
                    env.master,
                    &env.curves[s],
                    env.conversions,
                    env.inv.memories[pair.main],
                    pair.sub.map(|u| env.inv.memories[u]),
                    &effect,
                    native_power,
                )?
                .ok_or("failed to assemble finalist slot")?
            };
            total_power += i64::from(slot.power);
            row_cols[pos] = Some(cache.column(stage, pos, false, &slot)?);
            row_slots[pos] = Some(slot);
        }

        let mut raw_vec = Vec::with_capacity(cache.samples);
        let mut with_bonus_vec = Vec::with_capacity(cache.samples);
        for i in 0..cache.samples {
            let mut raw = 0i32;
            let mut best = 0i32;
            for col in row_cols.iter().flatten() {
                let v = cache.scores[*col][i];
                raw = raw.saturating_add(v);
                if v > best {
                    best = v;
                }
            }
            let bonus = (i64::from(best) * i64::from(env.bonus_permil) / 1000) as i32;
            raw_vec.push(raw);
            with_bonus_vec.push(raw.saturating_add(bonus));
        }
        total_mean += mean_i32(&raw_vec);
        total_with_bonus_mean += mean_i32(&with_bonus_vec);
        cols.push(row_cols);
        slots_out.push(row_slots);
        stage_raw_scores.push(raw_vec);
        stage_with_bonus_scores.push(with_bonus_vec);
    }

    let target_outcome = match env.target_rival_cols {
        Some(rival_cols) => Some(cache.compare_vs_rival(&cols, rival_cols, env.bonus_permil)?.0),
        None => None,
    };

    Ok(EvaluatedFormation {
        board,
        cols,
        slots: slots_out,
        stage_raw_scores,
        stage_with_bonus_scores,
        total_mean,
        total_with_bonus_mean,
        total_power,
        target_outcome,
    })
}

fn idol_names(master: &Master, idol_card_id: &str, character_id: &str) -> (String, String, String) {
    let row = master.row("IdolCard", idol_card_id);
    let card_name = s(&row["name"]);
    let char_name = s(&row["characterName"]);
    let rarity = tail(s(&row["rarity"]));
    (
        if card_name.is_empty() {
            idol_card_id.to_owned()
        } else {
            card_name.to_owned()
        },
        if char_name.is_empty() {
            character_id.to_owned()
        } else {
            char_name.to_owned()
        },
        rarity.to_owned(),
    )
}

fn card_display(master: &Master, card: &PvpMemoryCard) -> Value {
    let row = master.card(&card.id, card.upgrade_count);
    let name = s(&row["name"]);
    let rarity = tail(s(&row["rarity"]));
    json!({
        "id": card.id,
        "name": if name.is_empty() { card.id.as_str() } else { name },
        "rarity": rarity,
        "upgradeCount": card.upgrade_count,
        "customizeCount": card.customize_count,
    })
}

fn item_display(master: &Master, id: &str) -> Value {
    let row = master.row("ProduceItem", id);
    let name = if !row.is_null() {
        s(&row["name"])
    } else {
        s(&master.row("ProduceCustomizeItem", id)["name"])
    };
    json!({
        "id": id,
        "name": if name.is_empty() { id } else { name },
    })
}

fn memory_json(master: &Master, m: &PvpMemory) -> Value {
    let (idol_card_name, character_name, rarity) =
        idol_names(master, &m.idol_card_id, &m.character_id);
    let cards: Vec<Value> = m.cards.iter().map(|c| card_display(master, &c.form)).collect();
    let items: Vec<Value> = m.item_ids.iter().map(|id| item_display(master, id)).collect();
    json!({
        "memoryId": m.memory_id,
        "characterId": m.character_id,
        "characterName": character_name,
        "idolCardId": m.idol_card_id,
        "idolCardName": idol_card_name,
        "rarity": rarity,
        "planType": m.plan_type,
        "examEffectType": m.exam_effect_type,
        "power": m.power,
        "vocal": m.vocal,
        "dance": m.dance,
        "visual": m.visual,
        "stamina": m.stamina,
        "cards": cards,
        "items": items,
    })
}

pub(super) fn formation_json(
    master: &Master,
    stages: &[&PvpStage],
    eval: &EvaluatedFormation,
    cache: &ReevalCache,
    baseline: Option<&EvaluatedFormation>,
) -> Value {
    let mut changed_slots = 0usize;
    let stage_rows: Vec<Value> = stages
        .iter()
        .enumerate()
        .map(|(s, stage)| {
            let unlocked = stage.unlocked_slots as usize;
            let base_set: HashSet<Pair> = baseline
                .map(|b| b.board[s].iter().flatten().copied().collect())
                .unwrap_or_default();
            let slots: Vec<Value> = (0..unlocked)
                .map(|pos| {
                    let base_pair = baseline.and_then(|b| b.board[s][pos]);
                    let Some(pair) = eval.board[s][pos] else {
                        if base_pair.is_some() {
                            changed_slots += 1;
                        }
                        return Value::Null;
                    };
                    let slot = eval.slots[s][pos].as_ref().expect("evaluated slot");
                    let col = eval.cols[s][pos].expect("evaluated column");
                    let dist = distribution_json(cache.scores[col].clone());
                    let status = match baseline {
                        None => "baseline",
                        Some(_) if base_pair == Some(pair) => "unchanged",
                        Some(_) if base_set.contains(&pair) => "reordered",
                        Some(_) => "changed",
                    };
                    if status == "changed" {
                        changed_slots += 1;
                    }
                    let base_slot_mean = baseline.and_then(|b| {
                        b.cols[s][pos].map(|c| mean_i32(&cache.scores[c]))
                    });
                    let mut val = json!({
                        "position": pos + 1,
                        "status": status,
                        "changed": status == "changed",
                        "main": memory_json(master, &slot.main),
                        "power": slot.power,
                        "examEffectType": slot.exam_effect_type,
                        "vocal": slot.vocal,
                        "dance": slot.dance,
                        "visual": slot.visual,
                        "stamina": slot.stamina,
                        "vocalBonusPermil": slot.vocal_bonus_permil,
                        "danceBonusPermil": slot.dance_bonus_permil,
                        "visualBonusPermil": slot.visual_bonus_permil,
                        "score": dist,
                        "mean": mean_i32(&cache.scores[col]),
                    });
                    if let Some(sub) = &slot.sub {
                        val["sub"] = memory_json(master, sub);
                    }
                    if let Some(bm) = base_slot_mean {
                        val["baselineMean"] = json!(bm);
                        val["meanDelta"] = json!(mean_i32(&cache.scores[col]) - bm);
                    }
                    val
                })
                .collect();
            let raw_dist = distribution_json(eval.stage_raw_scores[s].clone());
            let bonus_dist = distribution_json(eval.stage_with_bonus_scores[s].clone());
            json!({
                "stage": stage.stage,
                "unlockedSlots": stage.unlocked_slots,
                "planType": stage.plan_type,
                "turn": stage.turn,
                "vocal": stage.vocal,
                "dance": stage.dance,
                "visual": stage.visual,
                "rawScore": raw_dist,
                "withBonusScore": bonus_dist,
                "mean": mean_i32(&eval.stage_raw_scores[s]),
                "withBonusMean": mean_i32(&eval.stage_with_bonus_scores[s]),
                "slots": slots,
            })
        })
        .collect();

    json!({
        "totalMean": eval.total_mean,
        "totalWithBonusMean": eval.total_with_bonus_mean,
        "power": eval.total_power,
        "changedSlots": changed_slots,
        "stages": stage_rows,
    })
}

pub(super) fn build_rival_comparison_rows(
    stages: &[&PvpStage],
    rival_comparisons: &[(&PvpRival, Vec<TeamCols>)],
    cache: &ReevalCache,
    baseline_eval: &EvaluatedFormation,
    best_eval: &EvaluatedFormation,
    samples: usize,
    bonus_permil: i32,
) -> SolveResult<Vec<Value>> {
    let mut rival_rows = Vec::with_capacity(rival_comparisons.len());
    for (rival, rival_cols) in rival_comparisons {
        let (base_out, base_stage_wins) =
            cache.compare_vs_rival(&baseline_eval.cols, rival_cols, bonus_permil)?;
        let (rec_out, rec_stage_wins) =
            cache.compare_vs_rival(&best_eval.cols, rival_cols, bonus_permil)?;
        let stage_cmp: Vec<Value> = stages
            .iter()
            .enumerate()
            .map(|(i, s)| {
                json!({
                    "stage": s.stage,
                    "baselineWinRate": base_stage_wins[i] as f64 / samples as f64,
                    "recommendedWinRate": rec_stage_wins[i] as f64 / samples as f64,
                })
            })
            .collect();
        let base_wr = base_out.wins as f64 / samples as f64;
        let rec_wr = rec_out.wins as f64 / samples as f64;
        rival_rows.push(json!({
            "slot": rival.slot,
            "name": rival.name,
            "power": rival.power,
            "earnedRate": rival.earned_rate,
            "baselineWins": base_out.wins,
            "baselineWinRate": base_wr,
            "recommendedWins": rec_out.wins,
            "recommendedWinRate": rec_wr,
            "winRateDelta": rec_wr - base_wr,
            "stages": stage_cmp,
        }));
    }
    Ok(rival_rows)
}

pub(super) fn build_alternatives_json(
    master: &Master,
    stages: &[&PvpStage],
    evaluated: &[EvaluatedFormation],
    best_idx: usize,
    objective: Objective,
    cache: &ReevalCache,
    samples: usize,
) -> Vec<Value> {
    let baseline_eval = &evaluated[0];
    let mut alt_indices: Vec<usize> = (1..evaluated.len()).filter(|&i| i != best_idx).collect();
    alt_indices.sort_by(|&a, &b| match objective {
        Objective::SeasonScore => evaluated[b]
            .total_with_bonus_mean
            .total_cmp(&evaluated[a].total_with_bonus_mean),
        Objective::RivalWinRate => evaluated[b].target_outcome.cmp(&evaluated[a].target_outcome),
    });
    alt_indices
        .into_iter()
        .take(3)
        .map(|i| {
            let ev = &evaluated[i];
            let mut row = formation_json(master, stages, ev, cache, Some(baseline_eval));
            if let Some(out) = ev.target_outcome {
                row["targetWins"] = json!(out.wins);
                row["targetWinRate"] = json!(out.wins as f64 / samples as f64);
            }
            row
        })
        .collect()
}
