//! Inventory indexing, formation constraint checking, and Stage-1 analytical pre-screening.

use std::collections::{HashMap, HashSet};

use engine_contest::model::*;
use engine_core::{s, tail, Master, R};
use serde_json::Value;

use crate::{MasterManager, PilotError, PilotResult};

use super::physics::{find_team, ordered_stages, penalty_multiplier, resolve_cards, Curve};
use super::request::{request_master_hash, unpack_request, PairStrategy};
use super::{interleave_by_key, Board, Pair, POSITIONS};

pub(super) fn known_effect(effect: &str) -> bool {
    !matches!(effect, "" | "Unknown")
}

pub(super) struct IndexedInventory<'a> {
    pub(super) memories: Vec<&'a PvpMemory>,
    pub(super) char_ids: Vec<usize>,
    pub(super) idol_ids: Vec<usize>,
    pub(super) num_chars: usize,
    pub(super) num_idols: usize,
    pub(super) native_effects: HashMap<Pair, String>,
    pub(super) native_powers: HashMap<Pair, i32>,
    pub(super) baseline_slots: HashMap<(usize, Pair), &'a PvpSlot>,
    pub(super) baseline_board: Board,
    pub(super) allow_same_character: bool,
}

impl<'a> IndexedInventory<'a> {
    pub(super) fn build(
        unit: &'a PvpUnit,
        stages: &[&PvpStage],
        pair_strategies: &[PairStrategy],
    ) -> R<Self> {
        if unit.memories.is_empty() {
            return Err("优化编成需要包含记忆库的快照 (includeMemories=true)".into());
        }
        if unit.teams.len() != stages.len() {
            return Err("当前编成的舞台数量与赛季规则不一致".into());
        }
        let mut by_id: HashMap<&'a str, usize> = HashMap::new();
        let mut memories: Vec<&'a PvpMemory> = Vec::with_capacity(unit.memories.len());
        let mut native_effects: HashMap<Pair, String> = HashMap::new();
        let mut native_powers: HashMap<Pair, i32> = HashMap::new();
        let mut baseline_slots: HashMap<(usize, Pair), &'a PvpSlot> = HashMap::new();

        let mut register = |memory: &'a PvpMemory| -> R<usize> {
            if memory.memory_id.is_empty()
                || memory.idol_card_id.is_empty()
                || memory.character_id.is_empty()
                || !matches!(memory.plan_type.as_str(), "Plan1" | "Plan2" | "Plan3")
            {
                return Err("记忆缺少 memoryId / characterId / idolCardId / planType".into());
            }
            let index = *by_id.entry(memory.memory_id.as_str()).or_insert_with(|| {
                memories.push(memory);
                memories.len() - 1
            });
            let prev = memories[index];
            if prev.idol_card_id != memory.idol_card_id
                || prev.character_id != memory.character_id
                || prev.plan_type != memory.plan_type
                || (known_effect(&prev.exam_effect_type)
                    && known_effect(&memory.exam_effect_type)
                    && prev.exam_effect_type != memory.exam_effect_type)
            {
                return Err(format!("记忆 ID 冲突: {}", memory.memory_id));
            }
            if !known_effect(&prev.exam_effect_type) && known_effect(&memory.exam_effect_type) {
                memories[index] = memory;
            }
            Ok(index)
        };

        let mut baseline_board = [[None; POSITIONS]; 3];
        for (s_idx, stage) in stages.iter().enumerate() {
            let team = find_team(&unit.teams, stage.stage)?;
            for (pos, slot) in team.slots.iter().enumerate() {
                let Some(slot) = slot else { continue };
                if pos >= POSITIONS || pos >= stage.unlocked_slots as usize {
                    return Err(format!(
                        "舞台 {} 存在越界或未解锁的已装备位置",
                        stage.stage
                    ));
                }
                if Some(slot.support_bonus_permyriad) != unit.support_bonus_permyriad {
                    return Err("当前编成与记忆库的支援卡加成不一致".into());
                }
                let main = register(&slot.main)?;
                let sub = slot.sub.as_ref().map(&mut register).transpose()?;
                let pair = Pair { main, sub };
                if known_effect(&slot.exam_effect_type) {
                    native_effects.insert(pair, slot.exam_effect_type.clone());
                }
                if slot.power > 0 {
                    native_powers.insert(pair, slot.power);
                }
                baseline_slots.insert((s_idx, pair), slot);
                baseline_board[s_idx][pos] = Some(pair);
            }
        }

        for memory in &unit.memories {
            register(memory)?;
        }
        for (main, &memory) in memories.iter().enumerate() {
            if known_effect(&memory.exam_effect_type) {
                native_effects
                    .entry(Pair { main, sub: None })
                    .or_insert_with(|| memory.exam_effect_type.clone());
            }
            if memory.power > 0 {
                native_powers
                    .entry(Pair { main, sub: None })
                    .or_insert(memory.power);
            }
        }

        for ps in pair_strategies {
            let Some(&main) = by_id.get(ps.main_memory_id.as_str()) else {
                continue;
            };
            let sub = match ps.sub_memory_id.as_deref().filter(|s| !s.is_empty()) {
                Some(id) => match by_id.get(id) {
                    Some(&idx) => Some(idx),
                    None => continue,
                },
                None => None,
            };
            let pair = Pair { main, sub };
            if known_effect(&ps.exam_effect_type) {
                native_effects.insert(pair, ps.exam_effect_type.clone());
            }
            if let Some(power) = ps.power.filter(|&p| p > 0) {
                native_powers.insert(pair, power);
            }
        }

        let mut char_map: HashMap<&'a str, usize> = HashMap::new();
        let mut idol_map: HashMap<&'a str, usize> = HashMap::new();
        let mut char_ids = Vec::with_capacity(memories.len());
        let mut idol_ids = Vec::with_capacity(memories.len());
        for &m in &memories {
            let cid = char_map.len();
            char_ids.push(*char_map.entry(m.character_id.as_str()).or_insert(cid));
            let iid = idol_map.len();
            idol_ids.push(*idol_map.entry(m.idol_card_id.as_str()).or_insert(iid));
        }

        Ok(Self {
            memories,
            char_ids,
            idol_ids,
            num_chars: char_map.len(),
            num_idols: idol_map.len(),
            native_effects,
            native_powers,
            baseline_slots,
            baseline_board,
            allow_same_character: unit.allow_same_character,
        })
    }

    pub(super) fn valid_pair_for_stage(&self, stage: &PvpStage, pair: Pair) -> bool {
        let main = self.memories[pair.main];
        if stage.plan_type != "Common" && stage.plan_type != main.plan_type {
            return false;
        }
        match pair.sub {
            None => true,
            Some(sub_idx) => {
                if sub_idx == pair.main {
                    return false;
                }
                let sub = self.memories[sub_idx];
                sub.character_id == main.character_id
                    && sub.plan_type == main.plan_type
                    && sub.memory_id != main.memory_id
            }
        }
    }

    pub(super) fn resolve_effect(
        &self,
        pair: Pair,
        master: &Master,
        allow_inferred: bool,
    ) -> Option<(String, bool)> {
        if let Some(eff) = self.native_effects.get(&pair) {
            return Some((eff.clone(), false));
        }
        if !allow_inferred {
            return None;
        }
        let main = self.memories[pair.main];
        if known_effect(&main.exam_effect_type) {
            return Some((main.exam_effect_type.clone(), true));
        }
        let row = master.row("IdolCard", &main.idol_card_id);
        let eff = tail(s(&row["examEffectType"]));
        if known_effect(eff) {
            return Some((eff.to_owned(), true));
        }
        None
    }

    pub(super) fn validate_board(
        &self,
        stages: &[&PvpStage],
        board: &Board,
        allow_empty_stage: bool,
    ) -> R<()> {
        let mut used_mem = vec![false; self.memories.len()];
        let mut used_idol = vec![false; self.num_idols];
        let mut used_char_global = vec![false; self.num_chars];
        for (s_idx, stage) in stages.iter().enumerate() {
            let mut used_char_stage = vec![false; self.num_chars];
            let mut populated = 0usize;
            for (pos, slot) in board[s_idx].iter().enumerate() {
                let Some(pair) = *slot else { continue };
                if pos >= stage.unlocked_slots as usize {
                    return Err(format!(
                        "stage {} occupies locked slot {}",
                        stage.stage,
                        pos + 1
                    ));
                }
                if !self.valid_pair_for_stage(stage, pair) {
                    return Err(format!(
                        "stage {} invalid pair at slot {}",
                        stage.stage,
                        pos + 1
                    ));
                }
                if used_mem[pair.main] {
                    return Err("duplicate main memory across formation".into());
                }
                used_mem[pair.main] = true;
                if let Some(sub) = pair.sub {
                    if used_mem[sub] {
                        return Err("duplicate sub memory across formation".into());
                    }
                    used_mem[sub] = true;
                }
                let iid = self.idol_ids[pair.main];
                if used_idol[iid] {
                    return Err("duplicate main idol card across formation".into());
                }
                used_idol[iid] = true;
                let cid = self.char_ids[pair.main];
                if used_char_stage[cid] {
                    return Err(format!("duplicate character on stage {}", stage.stage));
                }
                used_char_stage[cid] = true;
                if !self.allow_same_character && used_char_global[cid] {
                    return Err("duplicate character across stages when disallowed".into());
                }
                used_char_global[cid] = true;
                populated += 1;
            }
            if populated == 0 && !allow_empty_stage {
                return Err(format!("empty lineup for stage {}", stage.stage));
            }
        }
        Ok(())
    }
}

/// Analytical heuristic score for Stage 1 pre-screening (zero hardcoded IDs).
#[derive(Clone, Copy)]
struct PairPrior {
    pair: Pair,
    combined: f64,
    eff_bonus: f64,
    deck_quality: f64,
}

fn card_quality_score(master: &Master, card: &PvpMemoryCard) -> f64 {
    let row = master.card(&card.id, card.upgrade_count);
    let category = tail(s(&row["category"]));
    if category == "Trouble" {
        return -1.5;
    }
    let rarity = match tail(s(&row["rarity"])) {
        "Ssr" => 3.0,
        "Sr" => 2.1,
        "R" => 1.3,
        _ => 0.8,
    };
    let upgrade = if card.upgrade_count > 0 { 0.45 } else { 0.0 };
    let custom = (card.customize_count.max(0) as f64) * 0.55;
    rarity + upgrade + custom
}

fn stage_weighted_bonus(stage: &PvpStage, v: i32, d: i32, vi: i32) -> f64 {
    let wv = stage.vocal.max(0) as f64;
    let wd = stage.dance.max(0) as f64;
    let wvi = stage.visual.max(0) as f64;
    let total = wv + wd + wvi;
    if total <= 0.0 {
        (f64::from(v) + f64::from(d) + f64::from(vi)) / 3.0
    } else {
        (wv * f64::from(v) + wd * f64::from(d) + wvi * f64::from(vi)) / total
    }
}

fn score_pair_prior(
    master: &Master,
    curve: &Curve,
    conversions: &[PvpConversion],
    main: &PvpMemory,
    sub: Option<&PvpMemory>,
) -> Option<(f64, f64, f64)> {
    let stage = curve.stage;
    let vocal = main.vocal.checked_add(sub.map_or(0, |s| s.vocal / 5))?;
    let dance = main.dance.checked_add(sub.map_or(0, |s| s.dance / 5))?;
    let visual = main.visual.checked_add(sub.map_or(0, |s| s.visual / 5))?;
    let stamina = main.stamina.checked_add(sub.map_or(0, |s| s.stamina / 5))?;
    let factor = penalty_multiplier(stage, [vocal, dance, visual])?;
    let vb = curve.bonus(vocal, factor, |p| p.vocal_permil).ok()?;
    let db = curve.bonus(dance, factor, |p| p.dance_permil).ok()?;
    let vib = curve.bonus(visual, factor, |p| p.visual_permil).ok()?;
    if [vb, db, vib].iter().any(|&x| !(1..=1_000_000).contains(&x)) {
        return None;
    }
    let eff_bonus = stage_weighted_bonus(stage, vb, db, vib);
    let (merged, collisions) = resolve_cards(main, sub, conversions, master).ok()?;
    if merged.is_empty() {
        return None;
    }
    let deck_raw: f64 = merged.iter().map(|c| card_quality_score(master, c)).sum();
    let deck_quality = (deck_raw - (collisions as f64) * 0.45).max(0.0);
    let stam_factor = (stamina.clamp(0, 60) as f64) / 60.0;
    let item_factor = (main.item_ids.len().min(6) as f64) * 0.04;
    let power_val = f64::from(main.power) + sub.map_or(0.0, |s| f64::from(s.power) * 0.2);
    let combined = eff_bonus
        * (1.0 + 0.025 * deck_quality + 0.14 * stam_factor + item_factor)
        + power_val * 0.08;
    Some((combined, eff_bonus, deck_quality))
}

pub(super) struct ShortlistPlan {
    pub(super) stage_pairs: Vec<Vec<Pair>>,
    pub(super) total_legal_pairs: usize,
    pub(super) skipped_unknown_pairs: usize,
    pub(super) pairs_needing_strategy: Vec<(String, Option<String>)>,
}

pub(super) fn build_shortlist(
    inv: &IndexedInventory,
    stages: &[&PvpStage],
    curves: &[Curve],
    conversions: &[PvpConversion],
    master: &Master,
    pair_limit: usize,
    require_known_effect: bool,
) -> ShortlistPlan {
    let mut stage_pairs = Vec::with_capacity(stages.len());
    let mut total_legal_pairs = 0usize;
    let mut skipped_unknown_pairs = 0usize;
    let mut need_set: HashSet<Pair> = HashSet::new();
    let mut pairs_needing_strategy: Vec<(String, Option<String>)> = Vec::new();

    // Scale per-group caps cleanly with pair_limit so large limits explore deeper.
    let (max_mains_per_group, max_subs_per_main) = if pair_limit >= 256 {
        (14, 8)
    } else if pair_limit >= 128 {
        (10, 6)
    } else {
        (6, 5)
    };

    for (s_idx, stage) in stages.iter().enumerate() {
        let curve = &curves[s_idx];
        let mut selected: Vec<Pair> = Vec::new();
        let mut seen: HashSet<Pair> = HashSet::new();

        // 1. Always preserve all baseline equipped pairs compatible with this stage.
        for other_s in 0..stages.len() {
            for pos in 0..POSITIONS {
                if let Some(pair) = inv.baseline_board[other_s][pos] {
                    if inv.valid_pair_for_stage(stage, pair) && seen.insert(pair) {
                        selected.push(pair);
                    }
                }
            }
        }

        // 2. Partition plan-compatible memories by (character_id, plan_type).
        let mut groups: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
        for (idx, &m) in inv.memories.iter().enumerate() {
            if stage.plan_type == "Common" || stage.plan_type == m.plan_type {
                groups
                    .entry((m.character_id.as_str(), m.plan_type.as_str()))
                    .or_default()
                    .push(idx);
            }
        }

        // 3. Within each (character, plan) group, shortlist diverse (main, sub) pairs.
        let mut group_lists: Vec<(f64, Vec<Pair>)> = Vec::with_capacity(groups.len());
        let mut group_keys: Vec<_> = groups.into_iter().collect();
        group_keys.sort_unstable_by_key(|(k, _)| *k);

        for (_, mut mems) in group_keys {
            let n = mems.len();
            total_legal_pairs += n * n;

            // Rank individual memories inside this group so even huge boxes (>40 copies of one idol) stay instant.
            // On old snapshots lacking penalty settings, a solo-deficient memory may still cross the threshold
            // once paired with a sub memory (+20% stats), so keep it via a fallback stat/power prior.
            let mut single_scores: Vec<(usize, f64, f64)> = mems
                .iter()
                .filter_map(|&idx| {
                    let m = inv.memories[idx];
                    if let Some((comb, eff, _)) =
                        score_pair_prior(master, curve, conversions, m, None)
                    {
                        return Some((idx, comb, eff));
                    }
                    // Keep valid-card memories that only failed solo deficiency penalty checks.
                    let (cards, _) = resolve_cards(m, None, conversions, master).ok()?;
                    if cards.is_empty() {
                        return None;
                    }
                    let fallback = stage_weighted_bonus(stage, m.vocal, m.dance, m.visual)
                        + f64::from(m.power) * 0.08;
                    Some((idx, fallback, 0.0))
                })
                .collect();
            single_scores.sort_unstable_by(|a, b| {
                b.1.total_cmp(&a.1)
                    .then_with(|| inv.memories[a.0].memory_id.cmp(&inv.memories[b.0].memory_id))
            });
            if single_scores.len() > 40 {
                // Keep top memories per distinct idol card first, then fill to 40.
                let mut kept = Vec::with_capacity(40);
                let mut kept_set = HashSet::new();
                let mut idol_counts: HashMap<usize, usize> = HashMap::new();
                for &(idx, _, _) in &single_scores {
                    let c = idol_counts.entry(inv.idol_ids[idx]).or_insert(0);
                    if *c < 3 {
                        *c += 1;
                        if kept_set.insert(idx) {
                            kept.push(idx);
                        }
                    }
                    if kept.len() >= 40 {
                        break;
                    }
                }
                for &(idx, _, _) in &single_scores {
                    if kept.len() >= 40 {
                        break;
                    }
                    if kept_set.insert(idx) {
                        kept.push(idx);
                    }
                }
                mems = kept;
            } else {
                mems = single_scores.iter().map(|&(idx, _, _)| idx).collect();
            }

            // Pick diverse candidate mains (prioritizing distinct idol cards!).
            let mut candidate_mains = Vec::new();
            let mut chosen_main_set = HashSet::new();
            let mut seen_idols = HashSet::new();
            for &idx in &mems {
                if seen_idols.insert(inv.idol_ids[idx]) {
                    chosen_main_set.insert(idx);
                    candidate_mains.push(idx);
                    if candidate_mains.len() >= max_mains_per_group {
                        break;
                    }
                }
            }
            for &idx in &mems {
                if candidate_mains.len() >= max_mains_per_group {
                    break;
                }
                if chosen_main_set.insert(idx) {
                    candidate_mains.push(idx);
                }
            }

            let mut group_pairs: Vec<(f64, Pair)> = Vec::new();
            let mut group_seen: HashSet<Pair> = HashSet::new();
            for &main_idx in &candidate_mains {
                let main = inv.memories[main_idx];
                let mut sub_priors: Vec<PairPrior> = Vec::new();
                for &sub_idx in &mems {
                    if sub_idx == main_idx {
                        continue;
                    }
                    if let Some((combined, eff_bonus, deck_quality)) = score_pair_prior(
                        master,
                        curve,
                        conversions,
                        main,
                        Some(inv.memories[sub_idx]),
                    ) {
                        sub_priors.push(PairPrior {
                            pair: Pair {
                                main: main_idx,
                                sub: Some(sub_idx),
                            },
                            combined,
                            eff_bonus,
                            deck_quality,
                        });
                    }
                }

                // Always allow top combined subs + top pure-multiplier sub + top deck-quality sub.
                sub_priors.sort_unstable_by(|a, b| {
                    b.combined.total_cmp(&a.combined).then_with(|| {
                        inv.memories[a.pair.sub.unwrap()]
                            .memory_id
                            .cmp(&inv.memories[b.pair.sub.unwrap()].memory_id)
                    })
                });
                for sp in sub_priors.iter().take(max_subs_per_main) {
                    if group_seen.insert(sp.pair) {
                        group_pairs.push((sp.combined, sp.pair));
                    }
                }
                if let Some(best_eff) = sub_priors
                    .iter()
                    .max_by(|a, b| a.eff_bonus.total_cmp(&b.eff_bonus))
                {
                    if group_seen.insert(best_eff.pair) {
                        group_pairs.push((best_eff.combined, best_eff.pair));
                    }
                }
                if let Some(best_deck) = sub_priors
                    .iter()
                    .max_by(|a, b| a.deck_quality.total_cmp(&b.deck_quality))
                {
                    if group_seen.insert(best_deck.pair) {
                        group_pairs.push((best_deck.combined, best_deck.pair));
                    }
                }

                // Always include the solo fallback `(main, None)` for every candidate main:
                // 1) avoids infeasibility when a character's second idol card must field solo
                //    because the other memory is already used on another stage;
                // 2) allows solo memories to beat bad deck-diluting subs;
                // 3) zero extra `pvp_resolve_pairs` cost (standalone strategy is already known).
                if let Some((combined, _, _)) =
                    score_pair_prior(master, curve, conversions, main, None)
                {
                    let single = Pair {
                        main: main_idx,
                        sub: None,
                    };
                    if group_seen.insert(single) {
                        group_pairs.push((combined, single));
                    }
                }
            }

            group_pairs.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            if let Some(&(top_score, _)) = group_pairs.first() {
                // Interleave by distinct `idol_card_id` within this (character, plan) group so
                // multiple sub-variants of SSR #1 never crowd out SSR #2 and SSR #3!
                let interleaved: Vec<Pair> = interleave_by_key(
                    group_pairs.into_iter().map(|(_, pair)| pair),
                    |pair| inv.idol_ids[pair.main],
                )
                .into();
                group_lists.push((top_score, interleaved));
            }
        }

        // 4. Round-robin across character/plan groups (strongest groups first) so every
        //    competitive character gets represented before filling deep sub-variants.
        group_lists.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let mut cursors = vec![0usize; group_lists.len()];
        let target_len = pair_limit.max(selected.len());
        loop {
            let mut progressed = false;
            for (g_idx, (_, list)) in group_lists.iter().enumerate() {
                if selected.len() >= target_len {
                    break;
                }
                while cursors[g_idx] < list.len() {
                    let pair = list[cursors[g_idx]];
                    cursors[g_idx] += 1;
                    if require_known_effect
                        && !inv.native_effects.contains_key(&pair)
                        && !inv.baseline_slots.contains_key(&(s_idx, pair))
                    {
                        skipped_unknown_pairs += 1;
                        continue;
                    }
                    if seen.insert(pair) {
                        selected.push(pair);
                        progressed = true;
                        break;
                    }
                }
            }
            if !progressed || selected.len() >= target_len {
                break;
            }
        }

        for &pair in &selected {
            if !inv.native_effects.contains_key(&pair) && need_set.insert(pair) {
                pairs_needing_strategy.push((
                    inv.memories[pair.main].memory_id.clone(),
                    pair.sub.map(|s| inv.memories[s].memory_id.clone()),
                ));
            }
        }

        stage_pairs.push(selected);
    }

    ShortlistPlan {
        stage_pairs,
        total_legal_pairs,
        skipped_unknown_pairs,
        pairs_needing_strategy,
    }
}

/// Pure CPU Stage-1 pre-screen used by live `PilotEngine` to ask the bridge only for
/// the shortlisted `(mainMemoryId, subMemoryId)` pairs via `pvp_resolve_pairs`.
pub(crate) fn shortlist_pairs_for_live(
    manager: &MasterManager,
    raw_request: &Value,
) -> PilotResult<Vec<(String, Option<String>)>> {
    let hash = request_master_hash(raw_request)?;
    let master = manager.contest_master(&hash)?;
    let req = unpack_request(raw_request.clone())?;
    let rules = req
        .snapshot
        .rules
        .as_ref()
        .ok_or_else(|| PilotError::Solver("missing snapshot.rules".into()))?;
    let own = req
        .snapshot
        .own
        .as_ref()
        .ok_or_else(|| PilotError::Solver("missing snapshot.own".into()))?;
    let support = own
        .support_bonus_permyriad
        .filter(|&v| v >= 0)
        .ok_or_else(|| PilotError::Solver("missing own.supportBonusPermyriad".into()))?;
    let stages = ordered_stages(rules).map_err(PilotError::Solver)?;
    let curves = stages
        .iter()
        .map(|s| Curve::new(s, support))
        .collect::<R<Vec<_>>>()
        .map_err(PilotError::Solver)?;
    let inv = IndexedInventory::build(own, &stages, &req.pair_strategies)
        .map_err(PilotError::Solver)?;
    if !(4..=1024).contains(&req.pair_limit) {
        return Err(PilotError::Solver("pairLimit must be 4..=1024".into()));
    }
    let plan = build_shortlist(
        &inv,
        &stages,
        &curves,
        &own.conversions,
        &master,
        req.pair_limit,
        false,
    );
    Ok(plan.pairs_needing_strategy)
}
