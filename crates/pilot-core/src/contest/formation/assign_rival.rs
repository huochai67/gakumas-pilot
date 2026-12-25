//! Stage-3B exact paired Best-of-3 assignment and coordinate-descent local polish
//! for `rival_win_rate` optimization.

use std::collections::{HashMap, HashSet, VecDeque};

use engine_contest::model::*;
use engine_core::R;

use super::assign_score::{
    assign_season_score, cyclic_shifts, insert_ranked_board, RankedBoard, ScoredCandidate,
};
use super::inventory::IndexedInventory;
use super::sim::settle;
use super::{
    interleave_by_key, Board, Context, Outcome, Pair, SolveResult, FINALISTS,
    MAX_RIVAL_SEARCH_SAMPLES, POSITIONS, STAGE_TEAM_POOL,
};

const SACRIFICE_TEAM_POOL: usize = 24;

struct StageTeamEval {
    slots: [Option<Pair>; POSITIONS],
    win_mask: u64,
    wins: usize,
    margin: i64,
    mems: [Option<usize>; POSITIONS * 2],
    mem_len: usize,
    idols: [usize; POSITIONS],
    chars: [usize; POSITIONS],
    slot_len: usize,
}

impl StageTeamEval {
    fn conflicts_cross_stage(&self, other: &Self, allow_same_character: bool) -> bool {
        for &m in &self.mems[..self.mem_len] {
            if other.mems[..other.mem_len].contains(&m) {
                return true;
            }
        }
        for &id in &self.idols[..self.slot_len] {
            if other.idols[..other.slot_len].contains(&id) {
                return true;
            }
        }
        if !allow_same_character {
            for &ch in &self.chars[..self.slot_len] {
                if other.chars[..other.slot_len].contains(&ch) {
                    return true;
                }
            }
        }
        false
    }
}

pub(super) fn eval_stage_vs_rival(
    own_scores: &[&[i32]],
    rival_scores: &[&[i32]],
    n_samples: usize,
    bonus_permil: i32,
) -> R<(u64, usize, i64)> {
    if n_samples > MAX_RIVAL_SEARCH_SAMPLES {
        return Err(format!(
            "rival search sample count {n_samples} exceeds u64 bitmask limit {MAX_RIVAL_SEARCH_SAMPLES}"
        ));
    }
    if own_scores.len() > POSITIONS || rival_scores.len() > POSITIONS {
        return Err("stage lineup exceeds maximum slot count".into());
    }
    let shifts = cyclic_shifts(n_samples);
    let mut mask = 0u64;
    let mut wins = 0usize;
    let mut margin = 0i64;
    let mut own_buf = [0i32; POSITIONS];
    let mut rival_buf = [0i32; POSITIONS];
    for t in 0..n_samples {
        for (j, s) in own_scores.iter().enumerate() {
            own_buf[j] = s[(t + shifts[j]) % n_samples];
        }
        for (j, s) in rival_scores.iter().enumerate() {
            rival_buf[j] = s[t];
        }
        let row = settle(
            &own_buf[..own_scores.len()],
            &rival_buf[..rival_scores.len()],
            bonus_permil,
        )?;
        if row.is_win {
            mask |= 1u64 << t;
            wins += 1;
        }
        margin += i64::from(row.user_total_score) - i64::from(row.rival_total_score);
    }
    Ok((mask, wins, margin))
}

fn build_stage_team_eval(
    inv: &IndexedInventory,
    slots: [Option<Pair>; POSITIONS],
    win_mask: u64,
    wins: usize,
    margin: i64,
) -> StageTeamEval {
    let mut mems = [None; POSITIONS * 2];
    let mut mem_len = 0;
    let mut idols = [0; POSITIONS];
    let mut chars = [0; POSITIONS];
    let mut slot_len = 0;
    for pair in slots.into_iter().flatten() {
        mems[mem_len] = Some(pair.main);
        mem_len += 1;
        if let Some(u) = pair.sub {
            mems[mem_len] = Some(u);
            mem_len += 1;
        }
        idols[slot_len] = inv.idol_ids[pair.main];
        chars[slot_len] = inv.char_ids[pair.main];
        slot_len += 1;
    }
    StageTeamEval {
        slots,
        win_mask,
        wins,
        margin,
        mems,
        mem_len,
        idols,
        chars,
        slot_len,
    }
}

/// Pick up to `cap` diverse candidate indices from `pool_stage`, round-robin by character
/// and interleaved by distinct `idol_card_id` within each character so multi-SSR idols
/// never crowd out their other idol cards.
pub(super) fn select_diverse_stage_indices(
    inv: &IndexedInventory,
    pool_stage: &[ScoredCandidate],
    cap: usize,
) -> Vec<usize> {
    let mut by_char: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut char_order: Vec<usize> = Vec::new();
    for (idx, cand) in pool_stage.iter().enumerate() {
        let cid = inv.char_ids[cand.pair.main];
        if !by_char.contains_key(&cid) {
            char_order.push(cid);
        }
        by_char.entry(cid).or_default().push(idx);
    }
    let mut queues: Vec<VecDeque<usize>> = char_order
        .into_iter()
        .map(|cid| {
            let list = by_char.remove(&cid).unwrap();
            interleave_by_key(list, |&idx| inv.idol_ids[pool_stage[idx].pair.main])
        })
        .collect();
    let mut selected = Vec::with_capacity(cap);
    while selected.len() < cap {
        let mut progressed = false;
        for q in &mut queues {
            if selected.len() >= cap {
                break;
            }
            if let Some(idx) = q.pop_front() {
                selected.push(idx);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    selected.sort_unstable();
    selected
}

struct OtherStageDemand {
    char_demand: Vec<Vec<f64>>,
    idol_demand: Vec<Vec<f64>>,
    mem_demand: Vec<Vec<f64>>,
}

impl OtherStageDemand {
    /// For each stage `s`, compute other-stage opportunity cost per character/idol/memory
    /// so boss-sacrifice teams (weakest demand on other stages) are ALWAYS retained alongside
    /// the highest-win-rate teams even when C(24, 3) >> STAGE_TEAM_POOL.
    fn compute(inv: &IndexedInventory, pool: &[Vec<ScoredCandidate>], num_stages: usize) -> Self {
        let mut char_demand = vec![vec![0.0f64; inv.num_chars]; num_stages];
        let mut idol_demand = vec![vec![0.0f64; inv.num_idols]; num_stages];
        let mut mem_demand = vec![vec![0.0f64; inv.memories.len()]; num_stages];
        for s in 0..num_stages {
            for (other_s, other_list) in pool.iter().enumerate() {
                if other_s == s {
                    continue;
                }
                for c in other_list {
                    let cid = inv.char_ids[c.pair.main];
                    let iid = inv.idol_ids[c.pair.main];
                    if c.mean > char_demand[s][cid] {
                        char_demand[s][cid] = c.mean;
                    }
                    if c.mean > idol_demand[s][iid] {
                        idol_demand[s][iid] = c.mean;
                    }
                    if c.mean > mem_demand[s][c.pair.main] {
                        mem_demand[s][c.pair.main] = c.mean;
                    }
                    if let Some(u) = c.pair.sub {
                        if c.mean > mem_demand[s][u] {
                            mem_demand[s][u] = c.mean;
                        }
                    }
                }
            }
        }
        Self {
            char_demand,
            idol_demand,
            mem_demand,
        }
    }

    fn team_cost(&self, inv: &IndexedInventory, s: usize, t: &StageTeamEval) -> f64 {
        let mut cost = 0.0;
        for pair in t.slots.into_iter().flatten() {
            if !inv.allow_same_character {
                cost += self.char_demand[s][inv.char_ids[pair.main]];
            }
            cost += self.idol_demand[s][inv.idol_ids[pair.main]].max(self.mem_demand[s][pair.main]);
            if let Some(u) = pair.sub {
                cost += self.mem_demand[s][u];
            }
        }
        cost
    }
}

struct RivalAssignEnv<'a> {
    ctx: &'a Context<'a>,
    inv: &'a IndexedInventory<'a>,
    stages: &'a [&'a PvpStage],
    pool: &'a [Vec<ScoredCandidate>],
    rival_stage_scores: &'a [Vec<Vec<i32>>],
    n_samples: usize,
    bonus_permil: i32,
}

impl RivalAssignEnv<'_> {
    fn num_stages(&self) -> usize {
        self.stages.len()
    }

    /// Detect character/idol/memory scarcity across stages so partial sacrifice stages
    /// (1..=slots_needed) are enumerated natively instead of producing an empty cross-stage join.
    fn has_scarce_resources(&self) -> bool {
        let num_stages = self.num_stages();
        let total_unlocked: usize = self.stages.iter().map(|s| s.unlocked_slots as usize).sum();
        let mut all_chars = HashSet::new();
        let mut all_idols = HashSet::new();
        let mut all_mems = HashSet::new();
        for list in self.pool {
            for c in list {
                all_chars.insert(self.inv.char_ids[c.pair.main]);
                all_idols.insert(self.inv.idol_ids[c.pair.main]);
                all_mems.insert(c.pair.main);
                if let Some(u) = c.pair.sub {
                    all_mems.insert(u);
                }
            }
        }
        num_stages > 1
            && ((!self.inv.allow_same_character && all_chars.len() < total_unlocked)
                || all_idols.len() < total_unlocked
                || all_mems.len() < total_unlocked)
    }

    fn build_stage_pools(
        &self,
        demand: &OtherStageDemand,
        include_partials: bool,
    ) -> SolveResult<Vec<Vec<StageTeamEval>>> {
        let num_stages = self.num_stages();
        let mut stage_pools: Vec<Vec<StageTeamEval>> = Vec::with_capacity(num_stages);
        for s in 0..num_stages {
            self.ctx.check()?;
            let rival_refs: Vec<&[i32]> =
                self.rival_stage_scores[s].iter().map(Vec::as_slice).collect();
            let slots_needed = self.stages[s].unlocked_slots as usize;
            let cap = self.pool[s].len().min(24);
            let selected_indices = select_diverse_stage_indices(self.inv, &self.pool[s], cap);
            let cands: Vec<&ScoredCandidate> =
                selected_indices.iter().map(|&i| &self.pool[s][i]).collect();

            let mut teams: Vec<StageTeamEval> = Vec::new();
            let mut seen_stage: HashSet<[Option<Pair>; POSITIONS]> = HashSet::new();

            // Always include the baseline stage lineup if all its pairs are in `pool[s]`.
            let mut base_slots = [None; POSITIONS];
            let mut base_cands: Vec<&ScoredCandidate> = Vec::new();
            let mut base_ok = true;
            for (base_slot, &pair) in base_slots.iter_mut().zip(&self.inv.baseline_board[s]) {
                if let Some(pair) = pair {
                    if let Some(c) = self.pool[s].iter().find(|c| c.pair == pair) {
                        *base_slot = Some(pair);
                        base_cands.push(c);
                    } else {
                        base_ok = false;
                    }
                }
            }
            if base_ok && !base_cands.is_empty() {
                base_cands.sort_unstable_by(|a, b| {
                    b.mean.total_cmp(&a.mean).then_with(|| a.pair.cmp(&b.pair))
                });
                let base_refs: Vec<&[i32]> =
                    base_cands.iter().map(|c| c.scores.as_slice()).collect();
                let mut canon = base_slots;
                canon.sort_unstable();
                if seen_stage.insert(canon) {
                    let (mask, wins, margin) = eval_stage_vs_rival(
                        &base_refs,
                        &rival_refs,
                        self.n_samples,
                        self.bonus_permil,
                    )?;
                    teams.push(build_stage_team_eval(
                        self.inv, base_slots, mask, wins, margin,
                    ));
                }
            }

            let mut enumerator = StageEnumerator {
                inv: self.inv,
                cands: &cands,
                rival_refs: &rival_refs,
                n_samples: self.n_samples,
                bonus_permil: self.bonus_permil,
                pick: Vec::with_capacity(slots_needed),
                used_mem: vec![false; self.inv.memories.len()],
                used_idol: vec![false; self.inv.num_idols],
                used_char: vec![false; self.inv.num_chars],
                teams: &mut teams,
                seen: &mut seen_stage,
            };
            for target_k in (1..=slots_needed).rev() {
                let before = enumerator.teams.len();
                enumerator.visit(target_k, 0)?;
                // In 3-slot multi-stage formats, also enumerate 2-slot teams so a stage can
                // win with 2 slots while freeing a sub memory for another stage.
                if !include_partials
                    && !(num_stages > 1 && target_k == 3)
                    && enumerator.teams.len() > before
                {
                    break;
                }
            }
            // Against an unbeatable boss stage, a 1-slot solo sacrifice frees up to 2 physical
            // memories to act as sub memories (or mains) on the other 2 winnable stages.
            if num_stages > 1 && slots_needed > 1 {
                for cand in &self.pool[s] {
                    let slots = [Some(cand.pair), None, None];
                    let mut canon = slots;
                    canon.sort_unstable();
                    if seen_stage.insert(canon) {
                        let (mask, wins, margin) = eval_stage_vs_rival(
                            &[cand.scores.as_slice()],
                            &rival_refs,
                            self.n_samples,
                            self.bonus_permil,
                        )?;
                        teams.push(build_stage_team_eval(self.inv, slots, mask, wins, margin));
                    }
                }
            }

            let pruned = prune_stage_teams(self.inv, demand, s, num_stages, slots_needed, teams);
            stage_pools.push(pruned);
        }
        Ok(stage_pools)
    }

    fn join_stage_pools(
        &self,
        stage_pools: &[Vec<StageTeamEval>],
        top: &mut Vec<RankedBoard>,
        seen: &mut HashSet<Board>,
    ) -> SolveResult<()> {
        if self.num_stages() == 1 {
            for t0 in &stage_pools[0] {
                let mut board = [[None; POSITIONS]; 3];
                board[0] = t0.slots;
                let outcome = Outcome {
                    wins: t0.wins,
                    stage_wins: t0.wins,
                    margin: t0.margin,
                };
                insert_ranked_board(
                    top,
                    seen,
                    RankedBoard {
                        board,
                        score_key: (t0.margin, 0),
                        outcome,
                    },
                    FINALISTS,
                );
            }
        } else {
            for t0 in &stage_pools[0] {
                self.ctx.check()?;
                for t1 in &stage_pools[1] {
                    if t0.conflicts_cross_stage(t1, self.inv.allow_same_character) {
                        continue;
                    }
                    let both_01 = t0.win_mask & t1.win_mask;
                    let either_01 = t0.win_mask | t1.win_mask;
                    for t2 in &stage_pools[2] {
                        if t0.conflicts_cross_stage(t2, self.inv.allow_same_character)
                            || t1.conflicts_cross_stage(t2, self.inv.allow_same_character)
                        {
                            continue;
                        }
                        let series_mask = both_01 | (either_01 & t2.win_mask);
                        let outcome = Outcome {
                            wins: series_mask.count_ones() as usize,
                            stage_wins: t0.wins + t1.wins + t2.wins,
                            margin: t0.margin + t1.margin + t2.margin,
                        };
                        if top.len() == FINALISTS && outcome < top.last().unwrap().outcome {
                            continue;
                        }
                        let mut board = [[None; POSITIONS]; 3];
                        board[0] = t0.slots;
                        board[1] = t1.slots;
                        board[2] = t2.slots;
                        insert_ranked_board(
                            top,
                            seen,
                            RankedBoard {
                                board,
                                score_key: (outcome.margin, 0),
                                outcome,
                            },
                            FINALISTS,
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn score_board(&self, board: &Board) -> SolveResult<Option<Outcome>> {
        if self.inv.validate_board(self.stages, board, false).is_err() {
            return Ok(None);
        }
        let num_stages = self.num_stages();
        let mut masks = [0u64; 3];
        let mut stage_wins = 0usize;
        let mut total_margin = 0i64;
        for s in 0..num_stages {
            let rival_refs: Vec<&[i32]> =
                self.rival_stage_scores[s].iter().map(Vec::as_slice).collect();
            let mut own_cands: Vec<&ScoredCandidate> = Vec::with_capacity(POSITIONS);
            for pair in board[s].into_iter().flatten() {
                let Some(c) = self.pool[s].iter().find(|c| c.pair == pair) else {
                    return Ok(None);
                };
                own_cands.push(c);
            }
            if own_cands.is_empty() {
                return Ok(None);
            }
            // Keep canonical descending-mean order matching `build_stage_pools` cyclic shifts.
            own_cands.sort_unstable_by(|a, b| {
                b.mean.total_cmp(&a.mean).then_with(|| a.pair.cmp(&b.pair))
            });
            let own_refs: Vec<&[i32]> = own_cands.iter().map(|c| c.scores.as_slice()).collect();
            let (mask, w, m) =
                eval_stage_vs_rival(&own_refs, &rival_refs, self.n_samples, self.bonus_permil)?;
            masks[s] = mask;
            stage_wins += w;
            total_margin += m;
        }
        let series_wins = if num_stages == 1 {
            masks[0].count_ones() as usize
        } else {
            ((masks[0] & masks[1]) | (masks[1] & masks[2]) | (masks[0] & masks[2])).count_ones()
                as usize
        };
        Ok(Some(Outcome {
            wins: series_wins,
            stage_wins,
            margin: total_margin,
        }))
    }

    /// Coordinate-descent + cross-stage swap + resource-release polish over the FULL refined pool.
    fn polish_seeds(
        &self,
        seeds: Vec<Board>,
        top: &mut Vec<RankedBoard>,
        seen: &mut HashSet<Board>,
    ) -> SolveResult<()> {
        for mut current in seeds {
            let Some(mut cur_out) = self.score_board(&current)? else {
                continue;
            };
            for _round in 0..3 {
                let mut improved = false;
                if self.polish_single_slots(&mut current, &mut cur_out, top, seen)? {
                    improved = true;
                }
                if self.polish_cross_stage_swaps(&mut current, &mut cur_out, top, seen)? {
                    improved = true;
                }
                if self.num_stages() > 1
                    && self.polish_resource_releases(&mut current, &mut cur_out, top, seen)?
                {
                    improved = true;
                }
                if !improved {
                    break;
                }
            }
        }
        Ok(())
    }

    /// 1. Single-slot replacements (and optional clears when >= 2 slots remain) across the full refined pool.
    fn polish_single_slots(
        &self,
        current: &mut Board,
        cur_out: &mut Outcome,
        top: &mut Vec<RankedBoard>,
        seen: &mut HashSet<Board>,
    ) -> SolveResult<bool> {
        let mut improved = false;
        for s in 0..self.num_stages() {
            let unlocked = self.stages[s].unlocked_slots as usize;
            for pos in 0..unlocked {
                self.ctx.check()?;
                let orig = current[s][pos];
                let mut best_local = orig;
                let mut best_out = *cur_out;
                let populated_s = current[s][..unlocked]
                    .iter()
                    .filter(|x| x.is_some())
                    .count();
                if orig.is_some() && populated_s >= 2 {
                    current[s][pos] = None;
                    if let Some(out) = self.score_board(current)? {
                        if out > best_out {
                            best_out = out;
                            best_local = None;
                        }
                        maybe_record_finalist(top, seen, *current, out);
                    }
                }
                for cand in &self.pool[s] {
                    if Some(cand.pair) == orig {
                        continue;
                    }
                    current[s][pos] = Some(cand.pair);
                    if let Some(out) = self.score_board(current)? {
                        if out > best_out {
                            best_out = out;
                            best_local = Some(cand.pair);
                        }
                        maybe_record_finalist(top, seen, *current, out);
                    }
                }
                current[s][pos] = best_local;
                if best_local != orig {
                    *cur_out = best_out;
                    improved = true;
                }
            }
        }
        Ok(improved)
    }

    /// 2. Cross-stage pairwise swaps (including moving a member into an empty slot
    ///    on another stage, essential for boss-sacrifice and character scarcity).
    fn polish_cross_stage_swaps(
        &self,
        current: &mut Board,
        cur_out: &mut Outcome,
        top: &mut Vec<RankedBoard>,
        seen: &mut HashSet<Board>,
    ) -> SolveResult<bool> {
        let mut improved = false;
        let num_stages = self.num_stages();
        for s1 in 0..num_stages {
            let u1 = self.stages[s1].unlocked_slots as usize;
            for p1 in 0..u1 {
                for s2 in (s1 + 1)..num_stages {
                    let u2 = self.stages[s2].unlocked_slots as usize;
                    for p2 in 0..u2 {
                        self.ctx.check()?;
                        let a = current[s1][p1];
                        let b = current[s2][p2];
                        if a == b {
                            continue;
                        }
                        current[s1][p1] = b;
                        current[s2][p2] = a;
                        if let Some(out) = self.score_board(current)? {
                            maybe_record_finalist(top, seen, *current, out);
                            if out > *cur_out {
                                *cur_out = out;
                                improved = true;
                                continue;
                            }
                        }
                        current[s1][p1] = a;
                        current[s2][p2] = b;
                    }
                }
            }
        }
        Ok(improved)
    }

    /// 3. Cross-stage resource release + upgrade: freeing a memory/idol/character held
    ///    on `s1` (by clearing the slot when >= 2 slots remain, stripping its sub memory,
    ///    or substituting the strongest non-conflicting bench candidate on `s1`) may unlock
    ///    a higher-impact pair (including candidates ranked outside top-24) on `s2`.
    fn polish_resource_releases(
        &self,
        current: &mut Board,
        cur_out: &mut Outcome,
        top: &mut Vec<RankedBoard>,
        seen: &mut HashSet<Board>,
    ) -> SolveResult<bool> {
        let mut improved = false;
        let num_stages = self.num_stages();
        for s1 in 0..num_stages {
            let u1 = self.stages[s1].unlocked_slots as usize;
            for p1 in 0..u1 {
                let Some(orig1) = current[s1][p1] else {
                    continue;
                };
                let populated_s1 = current[s1][..u1].iter().filter(|x| x.is_some()).count();
                let mut freed_upgrade: Option<(Option<Pair>, usize, usize, Pair, Outcome)> = None;
                let solo_orig1 = orig1.sub.and_then(|_| {
                    let solo = Pair {
                        main: orig1.main,
                        sub: None,
                    };
                    self.pool[s1].iter().any(|c| c.pair == solo).then_some(solo)
                });
                current[s1][p1] = None;
                for s2 in 0..num_stages {
                    if s2 == s1 {
                        continue;
                    }
                    let u2 = self.stages[s2].unlocked_slots as usize;
                    for p2 in 0..u2 {
                        self.ctx.check()?;
                        let orig2 = current[s2][p2];
                        for cand in &self.pool[s2] {
                            if Some(cand.pair) == orig2 {
                                continue;
                            }
                            let cp = cand.pair;
                            let overlaps_freed = cp.main == orig1.main
                                || cp.sub == Some(orig1.main)
                                || orig1
                                    .sub
                                    .is_some_and(|u| cp.main == u || cp.sub == Some(u))
                                || self.inv.idol_ids[cp.main] == self.inv.idol_ids[orig1.main]
                                || (!self.inv.allow_same_character
                                    && self.inv.char_ids[cp.main] == self.inv.char_ids[orig1.main]);
                            if !overlaps_freed {
                                continue;
                            }
                            current[s2][p2] = Some(cp);

                            // Build up to 3 legal replacements for `current[s1][p1]`:
                            // - `None` (sacrifice-drop when `s1` retains >= 1 slot)
                            // - `(orig1.main, None)` (strip only the sub memory)
                            // - strongest valid non-conflicting bench substitute in `pool[s1]`
                            let mut rep_options: [Option<Option<Pair>>; 3] = [None; 3];
                            let mut rep_len = 0usize;
                            if populated_s1 >= 2 {
                                rep_options[rep_len] = Some(None);
                                rep_len += 1;
                            }
                            if let Some(solo) = solo_orig1 {
                                current[s1][p1] = Some(solo);
                                if self.inv.validate_board(self.stages, current, false).is_ok() {
                                    rep_options[rep_len] = Some(Some(solo));
                                    rep_len += 1;
                                }
                            }
                            for alt in &self.pool[s1] {
                                if alt.pair == orig1 || Some(alt.pair) == solo_orig1 {
                                    continue;
                                }
                                current[s1][p1] = Some(alt.pair);
                                if self.inv.validate_board(self.stages, current, false).is_ok() {
                                    rep_options[rep_len] = Some(Some(alt.pair));
                                    rep_len += 1;
                                    break;
                                }
                            }

                            for rep1 in rep_options[..rep_len].iter().flatten().copied() {
                                current[s1][p1] = rep1;
                                if let Some(out) = self.score_board(current)? {
                                    maybe_record_finalist(top, seen, *current, out);
                                    if out > freed_upgrade.map_or(*cur_out, |x| x.4) {
                                        freed_upgrade = Some((rep1, s2, p2, cp, out));
                                    }
                                }
                            }
                            current[s1][p1] = None;
                        }
                        current[s2][p2] = orig2;
                    }
                }
                if let Some((rep1, s2, p2, cp, out)) = freed_upgrade {
                    current[s1][p1] = rep1;
                    current[s2][p2] = Some(cp);
                    *cur_out = out;
                    improved = true;
                } else {
                    current[s1][p1] = Some(orig1);
                }
            }
        }
        Ok(improved)
    }
}

fn maybe_record_finalist(
    top: &mut Vec<RankedBoard>,
    seen: &mut HashSet<Board>,
    board: Board,
    outcome: Outcome,
) {
    if top.len() < FINALISTS || outcome > top.last().unwrap().outcome {
        insert_ranked_board(
            top,
            seen,
            RankedBoard {
                board,
                score_key: (outcome.margin, 0),
                outcome,
            },
            FINALISTS,
        );
    }
}

struct StageEnumerator<'a> {
    inv: &'a IndexedInventory<'a>,
    cands: &'a [&'a ScoredCandidate],
    rival_refs: &'a [&'a [i32]],
    n_samples: usize,
    bonus_permil: i32,
    pick: Vec<usize>,
    used_mem: Vec<bool>,
    used_idol: Vec<bool>,
    used_char: Vec<bool>,
    teams: &'a mut Vec<StageTeamEval>,
    seen: &'a mut HashSet<[Option<Pair>; POSITIONS]>,
}

impl StageEnumerator<'_> {
    fn visit(&mut self, slots_needed: usize, start: usize) -> SolveResult<()> {
        if self.pick.len() == slots_needed {
            let mut slots = [None; POSITIONS];
            let mut refs = Vec::with_capacity(self.pick.len());
            for (j, &idx) in self.pick.iter().enumerate() {
                slots[j] = Some(self.cands[idx].pair);
                refs.push(self.cands[idx].scores.as_slice());
            }
            let mut canon = slots;
            canon.sort_unstable();
            if self.seen.insert(canon) {
                let (mask, wins, margin) = eval_stage_vs_rival(
                    &refs,
                    self.rival_refs,
                    self.n_samples,
                    self.bonus_permil,
                )?;
                self.teams
                    .push(build_stage_team_eval(self.inv, slots, mask, wins, margin));
            }
            return Ok(());
        }
        for i in start..self.cands.len() {
            let p = self.cands[i].pair;
            let cid = self.inv.char_ids[p.main];
            let iid = self.inv.idol_ids[p.main];
            if self.used_mem[p.main]
                || p.sub.is_some_and(|u| self.used_mem[u])
                || self.used_idol[iid]
                || self.used_char[cid]
            {
                continue;
            }
            self.used_mem[p.main] = true;
            if let Some(u) = p.sub {
                self.used_mem[u] = true;
            }
            self.used_idol[iid] = true;
            self.used_char[cid] = true;
            self.pick.push(i);
            self.visit(slots_needed, i + 1)?;
            self.pick.pop();
            self.used_char[cid] = false;
            self.used_idol[iid] = false;
            if let Some(u) = p.sub {
                self.used_mem[u] = false;
            }
            self.used_mem[p.main] = false;
        }
        Ok(())
    }
}

/// Retain BOTH:
/// 1) top `STAGE_TEAM_POOL` diverse high-(wins, margin) teams for winning this stage;
/// 2) top `SACRIFICE_TEAM_POOL` diverse lowest-opportunity-cost teams across 1-slot,
///    2-slot (when 3 slots unlocked), and full-slot tiers so unbeatable boss stages
///    can sacrifice memories to free sub memories for the 2 winnable stages.
fn prune_stage_teams(
    inv: &IndexedInventory,
    demand: &OtherStageDemand,
    stage_idx: usize,
    num_stages: usize,
    slots_needed: usize,
    mut teams: Vec<StageTeamEval>,
) -> Vec<StageTeamEval> {
    teams.sort_unstable_by_key(|a| std::cmp::Reverse((a.wins, a.margin)));
    let max_total = STAGE_TEAM_POOL + if num_stages > 1 { SACRIFICE_TEAM_POOL } else { 0 };
    if teams.len() <= max_total {
        return teams;
    }

    let mut kept = Vec::with_capacity(max_total);
    let mut kept_canon: HashSet<[Option<Pair>; POSITIONS]> = HashSet::new();
    let mut char_sig_counts: HashMap<(usize, [usize; POSITIONS]), usize> = HashMap::new();
    let mut remainder = Vec::new();
    for t in teams {
        let mut sig = t.chars;
        sig[..t.slot_len].sort_unstable();
        let count = char_sig_counts.entry((t.slot_len, sig)).or_insert(0);
        if *count < 4 && kept.len() < STAGE_TEAM_POOL {
            *count += 1;
            let mut canon = t.slots;
            canon.sort_unstable();
            kept_canon.insert(canon);
            kept.push(t);
        } else {
            remainder.push(t);
        }
    }

    if num_stages > 1 && !remainder.is_empty() {
        // Sort remaining candidates by lowest opportunity cost on OTHER stages first,
        // breaking ties by highest (wins, margin) on this stage.
        let mut scored_rem: Vec<(f64, StageTeamEval)> = remainder
            .into_iter()
            .map(|t| (demand.team_cost(inv, stage_idx, &t), t))
            .collect();
        scored_rem.sort_unstable_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| (b.1.wins, b.1.margin).cmp(&(a.1.wins, a.1.margin)))
        });
        let (single_quota, pair_quota, full_quota) = match slots_needed {
            3 => (10usize, 8usize, SACRIFICE_TEAM_POOL - 18),
            2 => (
                SACRIFICE_TEAM_POOL / 2,
                0usize,
                SACRIFICE_TEAM_POOL - SACRIFICE_TEAM_POOL / 2,
            ),
            _ => (0usize, 0usize, SACRIFICE_TEAM_POOL),
        };
        let mut sac_sig_counts: HashMap<(usize, [usize; POSITIONS]), usize> = HashMap::new();
        let mut single_added = 0usize;
        let mut pair_added = 0usize;
        let mut full_added = 0usize;
        let mut overflow = Vec::new();
        for (_, t) in scored_rem {
            let mut canon = t.slots;
            canon.sort_unstable();
            if kept_canon.contains(&canon) {
                continue;
            }
            let is_single = t.slot_len == 1 && slots_needed > 1;
            let is_pair = t.slot_len == 2 && slots_needed == 3;
            let sig_key = if is_single {
                let id_or_ch = if inv.allow_same_character {
                    t.idols[0]
                } else {
                    t.chars[0]
                };
                (1usize, [id_or_ch, 0, 0])
            } else {
                let mut sig = t.chars;
                sig[..t.slot_len].sort_unstable();
                (t.slot_len, sig)
            };
            let max_per_sig = if is_single { 1 } else { 2 };
            let under_quota = if is_single {
                single_added < single_quota
            } else if is_pair {
                pair_added < pair_quota
            } else {
                full_added < full_quota
            };
            let count = sac_sig_counts.entry(sig_key).or_insert(0);
            if *count < max_per_sig && under_quota {
                *count += 1;
                if is_single {
                    single_added += 1;
                } else if is_pair {
                    pair_added += 1;
                } else {
                    full_added += 1;
                }
                kept_canon.insert(canon);
                kept.push(t);
            } else {
                overflow.push(t);
            }
        }
        for t in overflow {
            if kept.len() >= max_total {
                break;
            }
            kept.push(t);
        }
    } else {
        for t in remainder {
            if kept.len() >= max_total {
                break;
            }
            kept.push(t);
        }
    }
    kept
}

pub(super) fn assign_rival_win_rate(
    ctx: &Context,
    inv: &IndexedInventory,
    stages: &[&PvpStage],
    pool: &[Vec<ScoredCandidate>],
    rival_stage_scores: &[Vec<Vec<i32>>],
    n_samples: usize,
    bonus_permil: i32,
) -> SolveResult<Vec<Board>> {
    let env = RivalAssignEnv {
        ctx,
        inv,
        stages,
        pool,
        rival_stage_scores,
        n_samples,
        bonus_permil,
    };
    let scarce_resources = env.has_scarce_resources();
    let demand = OtherStageDemand::compute(inv, pool, stages.len());

    let mut top: Vec<RankedBoard> = Vec::with_capacity(FINALISTS + 1);
    let mut seen: HashSet<Board> = HashSet::new();

    let stage_pools = env.build_stage_pools(&demand, scarce_resources)?;
    env.join_stage_pools(&stage_pools, &mut top, &mut seen)?;
    // If plan/character overlap still made full-stage teams mutually infeasible, retry with partial teams!
    if top.is_empty() && !scarce_resources && stages.len() > 1 {
        let partial_pools = env.build_stage_pools(&demand, true)?;
        env.join_stage_pools(&partial_pools, &mut top, &mut seen)?;
    }

    // Fallback seed only if pool constraints couldn't form any team above.
    if top.is_empty() {
        for seed_board in assign_season_score(ctx, inv, stages, pool, n_samples, bonus_permil)? {
            if let Some(out) = env.score_board(&seed_board)? {
                insert_ranked_board(
                    &mut top,
                    &mut seen,
                    RankedBoard {
                        board: seed_board,
                        score_key: (out.margin, 0),
                        outcome: out,
                    },
                    FINALISTS,
                );
            }
        }
    }

    let seeds: Vec<Board> = top
        .iter()
        .take(3)
        .map(|r| r.board)
        .chain(std::iter::once(inv.baseline_board))
        .collect();
    env.polish_seeds(seeds, &mut top, &mut seen)?;

    Ok(top.into_iter().map(|r| r.board).collect())
}
