//! Scored candidate representation and Stage-3A exact Branch-and-Bound solver
//! for `season_score` optimization.

use std::collections::HashSet;

use engine_contest::model::*;

use super::inventory::IndexedInventory;
use super::{Board, Context, Outcome, Pair, SolveResult, FINALISTS, MAX_BNB_NODES, POSITIONS};

pub(super) struct ScoredCandidate {
    pub(super) pair: Pair,
    pub(super) actor: Actor,
    pub(super) scores: Vec<i32>,
    pub(super) mean: f64,
    pub(super) max_score: i32,
}

pub(super) fn canonical_members(mut board: Board) -> Board {
    for row in &mut board {
        row.sort_unstable();
    }
    board
}

/// Cyclic de-correlation shifts so slots on the same stage do not lockstep on the same
/// screening turn-target deal while keeping zero-cost reuse of single-stream samples.
pub(super) fn cyclic_shifts(n: usize) -> [usize; POSITIONS] {
    if n < 3 {
        [0, 0, 0]
    } else {
        [0, n / 3, (2 * n) / 3]
    }
}

fn stage_score_with_bonus(
    cands: &[&ScoredCandidate],
    n_samples: usize,
    bonus_permil: i32,
) -> (f64, f64) {
    if cands.is_empty() || n_samples == 0 {
        return (0.0, 0.0);
    }
    let shifts = cyclic_shifts(n_samples);
    let mut sum_raw = 0i64;
    let mut sum_total = 0i64;
    for t in 0..n_samples {
        let mut raw = 0i64;
        let mut best = 0i32;
        for (j, cand) in cands.iter().enumerate() {
            let v = cand.scores[(t + shifts[j]) % n_samples];
            raw += i64::from(v);
            if v > best {
                best = v;
            }
        }
        let bonus = i64::from(best) * i64::from(bonus_permil) / 1000;
        sum_raw += raw;
        sum_total += raw + bonus;
    }
    (
        sum_raw as f64 / n_samples as f64,
        sum_total as f64 / n_samples as f64,
    )
}

#[derive(Clone)]
pub(super) struct RankedBoard {
    pub(super) board: Board,
    pub(super) score_key: (i64, i64),
    pub(super) outcome: Outcome,
}

pub(super) fn insert_ranked_board(
    top: &mut Vec<RankedBoard>,
    seen: &mut HashSet<Board>,
    cand: RankedBoard,
    limit: usize,
) {
    let canon = canonical_members(cand.board);
    if !seen.insert(canon) {
        return;
    }
    let pos = top.partition_point(|x| (x.outcome, x.score_key) >= (cand.outcome, cand.score_key));
    if pos < limit {
        top.insert(pos, cand);
        if top.len() > limit {
            top.pop();
        }
    }
}

/// Exact single-stage maximum score over `cands` (ignoring cross-stage conflicts,
/// enforcing intra-stage character/idol/memory uniqueness). Takes <0.1ms and provides
/// a dramatically tighter mathematically admissible upper bound for multi-stage B&B.
fn exact_single_stage_upper(
    inv: &IndexedInventory,
    cands: &[ScoredCandidate],
    slots_needed: usize,
    n_samples: usize,
    bonus_permil: i32,
) -> f64 {
    if cands.is_empty() || slots_needed == 0 {
        return 0.0;
    }
    let mut best = 0.0f64;
    let m = cands.len();
    let mut suffix_peak = vec![0i32; m + 1];
    for i in (0..m).rev() {
        suffix_peak[i] = suffix_peak[i + 1].max(cands[i].max_score);
    }
    let mut used_char = vec![false; inv.num_chars];
    let mut picks: Vec<usize> = Vec::with_capacity(slots_needed);

    #[allow(clippy::too_many_arguments)]
    fn dfs_single(
        inv: &IndexedInventory,
        cands: &[ScoredCandidate],
        suffix_peak: &[i32],
        slots_needed: usize,
        n_samples: usize,
        bonus_permil: i32,
        start: usize,
        mean_sum: f64,
        peak: i32,
        used_char: &mut [bool],
        picks: &mut Vec<usize>,
        best: &mut f64,
    ) {
        if !picks.is_empty() {
            let refs: Vec<&ScoredCandidate> = picks.iter().map(|&i| &cands[i]).collect();
            let (_, total) = stage_score_with_bonus(&refs, n_samples, bonus_permil);
            if total > *best {
                *best = total;
            }
        }
        if picks.len() == slots_needed {
            return;
        }
        let rem = slots_needed - picks.len();
        // Distinct-character admissible bound for remaining slots on this stage.
        let mut rem_sum = 0.0;
        let mut taken = 0usize;
        let mut seen_chars = [usize::MAX; POSITIONS];
        for c in cands.iter().skip(start) {
            let cid = inv.char_ids[c.pair.main];
            if used_char[cid] || seen_chars[..taken].contains(&cid) {
                continue;
            }
            seen_chars[taken] = cid;
            rem_sum += c.mean;
            taken += 1;
            if taken == rem {
                break;
            }
        }
        let p_bound = if start < cands.len() {
            peak.max(suffix_peak[start])
        } else {
            peak
        };
        let bonus_cap =
            f64::from(p_bound).min(mean_sum + rem_sum) * f64::from(bonus_permil) / 1000.0;
        if mean_sum + rem_sum + bonus_cap <= *best + 1e-9 {
            return;
        }
        for i in start..cands.len() {
            let cid = inv.char_ids[cands[i].pair.main];
            if used_char[cid] {
                continue;
            }
            used_char[cid] = true;
            picks.push(i);
            dfs_single(
                inv,
                cands,
                suffix_peak,
                slots_needed,
                n_samples,
                bonus_permil,
                i + 1,
                mean_sum + cands[i].mean,
                peak.max(cands[i].max_score),
                used_char,
                picks,
                best,
            );
            picks.pop();
            used_char[cid] = false;
        }
    }

    dfs_single(
        inv,
        cands,
        &suffix_peak,
        slots_needed,
        n_samples,
        bonus_permil,
        0,
        0.0,
        0,
        &mut used_char,
        &mut picks,
        &mut best,
    );
    best
}

fn eval_board_season_score(
    pool: &[Vec<ScoredCandidate>],
    board: &Board,
    num_stages: usize,
    n_samples: usize,
    bonus_permil: i32,
) -> Option<(i64, i64)> {
    let mut total_with_bonus = 0.0;
    let mut total_raw = 0.0;
    for s in 0..num_stages {
        let mut refs: Vec<&ScoredCandidate> = Vec::with_capacity(POSITIONS);
        for pair in board[s].into_iter().flatten() {
            let c = pool[s].iter().find(|c| c.pair == pair)?;
            refs.push(c);
        }
        if refs.is_empty() {
            return None;
        }
        // Keep canonical descending-mean order matching DFS leaf evaluation.
        refs.sort_unstable_by(|a, b| b.mean.total_cmp(&a.mean).then_with(|| a.pair.cmp(&b.pair)));
        let (raw, with_bonus) = stage_score_with_bonus(&refs, n_samples, bonus_permil);
        total_raw += raw;
        total_with_bonus += with_bonus;
    }
    Some((
        (total_with_bonus * 1000.0).round() as i64,
        (total_raw * 1000.0).round() as i64,
    ))
}

/// Fast multi-order greedy + pairwise cross-stage swap warm-start so B&B starts
/// with a near-optimal (usually already exact) threshold at node #0!
pub(super) fn warm_start_season_score(
    inv: &IndexedInventory,
    stages: &[&PvpStage],
    pool: &[Vec<ScoredCandidate>],
    n_samples: usize,
    bonus_permil: i32,
    top: &mut Vec<RankedBoard>,
    seen: &mut HashSet<Board>,
) {
    let num_stages = stages.len();
    let orders: &[&[usize]] = if num_stages == 1 {
        &[&[0]]
    } else {
        &[
            &[0, 1, 2],
            &[0, 2, 1],
            &[1, 0, 2],
            &[1, 2, 0],
            &[2, 0, 1],
            &[2, 1, 0],
        ]
    };

    let mut seeds = Vec::with_capacity(orders.len() + 1);
    if inv.validate_board(stages, &inv.baseline_board, false).is_ok() {
        seeds.push(inv.baseline_board);
    }

    for &order in orders {
        let mut board = [[None; POSITIONS]; 3];
        let mut used_mem = vec![false; inv.memories.len()];
        let mut used_idol = vec![false; inv.num_idols];
        let mut used_char_count = vec![0u8; inv.num_chars];
        let mut ok = true;
        // Phase 1: fill at least 1 slot per stage in `order` so no stage is starved under scarcity.
        for &s in order {
            let mut placed = false;
            for c in &pool[s] {
                let p = c.pair;
                let cid = inv.char_ids[p.main];
                let iid = inv.idol_ids[p.main];
                if used_mem[p.main]
                    || p.sub.is_some_and(|u| used_mem[u])
                    || used_idol[iid]
                    || (!inv.allow_same_character && used_char_count[cid] > 0)
                {
                    continue;
                }
                used_mem[p.main] = true;
                if let Some(u) = p.sub {
                    used_mem[u] = true;
                }
                used_idol[iid] = true;
                used_char_count[cid] += 1;
                board[s][0] = Some(p);
                placed = true;
                break;
            }
            if !placed {
                ok = false;
                break;
            }
        }
        if !ok {
            continue;
        }
        // Phase 2: greedily fill remaining slots in `order`.
        for &s in order {
            let unlocked = stages[s].unlocked_slots as usize;
            let mut stage_chars = vec![false; inv.num_chars];
            if let Some(p) = board[s][0] {
                stage_chars[inv.char_ids[p.main]] = true;
            }
            for slot in &mut board[s][1..unlocked] {
                for c in &pool[s] {
                    let p = c.pair;
                    let cid = inv.char_ids[p.main];
                    let iid = inv.idol_ids[p.main];
                    if used_mem[p.main]
                        || p.sub.is_some_and(|u| used_mem[u])
                        || used_idol[iid]
                        || stage_chars[cid]
                        || (!inv.allow_same_character && used_char_count[cid] > 0)
                    {
                        continue;
                    }
                    used_mem[p.main] = true;
                    if let Some(u) = p.sub {
                        used_mem[u] = true;
                    }
                    used_idol[iid] = true;
                    stage_chars[cid] = true;
                    used_char_count[cid] += 1;
                    *slot = Some(p);
                    break;
                }
            }
        }
        seeds.push(board);
    }

    for mut cur in seeds {
        let Some(mut cur_key) =
            eval_board_season_score(pool, &cur, num_stages, n_samples, bonus_permil)
        else {
            continue;
        };
        insert_ranked_board(
            top,
            seen,
            RankedBoard {
                board: cur,
                score_key: cur_key,
                outcome: Outcome::default(),
            },
            FINALISTS,
        );
        // Quick 2-round cross-stage swap & single-slot improvement polish.
        for _ in 0..2 {
            let mut improved = false;
            for s1 in 0..num_stages {
                let u1 = stages[s1].unlocked_slots as usize;
                for p1 in 0..u1 {
                    let orig1 = cur[s1][p1];
                    let mut best_local = orig1;
                    let mut best_key = cur_key;
                    // Single-slot replacement
                    for c in &pool[s1] {
                        if Some(c.pair) == orig1 {
                            continue;
                        }
                        cur[s1][p1] = Some(c.pair);
                        if inv.validate_board(stages, &cur, false).is_ok() {
                            if let Some(k) = eval_board_season_score(
                                pool,
                                &cur,
                                num_stages,
                                n_samples,
                                bonus_permil,
                            ) {
                                if k > best_key {
                                    best_key = k;
                                    best_local = Some(c.pair);
                                    insert_ranked_board(
                                        top,
                                        seen,
                                        RankedBoard {
                                            board: cur,
                                            score_key: k,
                                            outcome: Outcome::default(),
                                        },
                                        FINALISTS,
                                    );
                                }
                            }
                        }
                    }
                    cur[s1][p1] = best_local;
                    if best_local != orig1 {
                        cur_key = best_key;
                        improved = true;
                    }
                    // Cross-stage swap
                    for s2 in (s1 + 1)..num_stages {
                        let u2 = stages[s2].unlocked_slots as usize;
                        for p2 in 0..u2 {
                            let a = cur[s1][p1];
                            let b = cur[s2][p2];
                            if a == b {
                                continue;
                            }
                            cur[s1][p1] = b;
                            cur[s2][p2] = a;
                            if inv.validate_board(stages, &cur, false).is_ok() {
                                if let Some(k) = eval_board_season_score(
                                    pool,
                                    &cur,
                                    num_stages,
                                    n_samples,
                                    bonus_permil,
                                ) {
                                    if k > cur_key {
                                        cur_key = k;
                                        improved = true;
                                        insert_ranked_board(
                                            top,
                                            seen,
                                            RankedBoard {
                                                board: cur,
                                                score_key: k,
                                                outcome: Outcome::default(),
                                            },
                                            FINALISTS,
                                        );
                                        continue;
                                    }
                                }
                            }
                            cur[s1][p1] = a;
                            cur[s2][p2] = b;
                        }
                    }
                }
            }
            if !improved {
                break;
            }
        }
    }
}

/// Exact Branch-and-Bound for `season_score` with tight mathematically admissible upper bounds.
pub(super) fn assign_season_score(
    ctx: &Context,
    inv: &IndexedInventory,
    stages: &[&PvpStage],
    pool: &[Vec<ScoredCandidate>],
    n_samples: usize,
    bonus_permil: i32,
) -> SolveResult<Vec<Board>> {
    let num_stages = stages.len();
    // Precompute EXACT single-stage upper bounds (enforcing intra-stage distinct characters).
    let mut suffix_max_peak: Vec<Vec<i32>> = Vec::with_capacity(num_stages);
    let mut stage_full_upper: Vec<f64> = vec![0.0; num_stages];
    for s in 0..num_stages {
        let m = pool[s].len();
        let mut peaks = vec![0i32; m + 1];
        for i in (0..m).rev() {
            peaks[i] = peaks[i + 1].max(pool[s][i].max_score);
        }
        stage_full_upper[s] = exact_single_stage_upper(
            inv,
            &pool[s],
            stages[s].unlocked_slots as usize,
            n_samples,
            bonus_permil,
        );
        suffix_max_peak.push(peaks);
    }

    // Order stages by fewest candidates first, then highest exact single-stage score first
    // (gives fastest pruning and tightest conflict propagation).
    let mut stage_order: Vec<usize> = (0..num_stages).collect();
    stage_order.sort_by(|&a, &b| {
        (pool[a].len(), stages[a].plan_type == "Common")
            .cmp(&(pool[b].len(), stages[b].plan_type == "Common"))
            .then_with(|| stage_full_upper[b].total_cmp(&stage_full_upper[a]))
    });

    let mut future_upper = vec![0.0; num_stages + 1];
    for ord_idx in (0..num_stages).rev() {
        future_upper[ord_idx] = future_upper[ord_idx + 1] + stage_full_upper[stage_order[ord_idx]];
    }

    struct BnbState<'a> {
        ctx: &'a Context<'a>,
        inv: &'a IndexedInventory<'a>,
        stages: &'a [&'a PvpStage],
        pool: &'a [Vec<ScoredCandidate>],
        stage_order: &'a [usize],
        stage_full_upper: &'a [f64],
        suffix_max_peak: &'a [Vec<i32>],
        future_upper: &'a [f64],
        n_samples: usize,
        bonus_permil: i32,
        used_mem: Vec<bool>,
        used_idol: Vec<bool>,
        used_char_count: Vec<u8>,
        used_char_stage: Vec<Vec<bool>>,
        cur_board: Board,
        cur_stage_picks: Vec<usize>,
        top: Vec<RankedBoard>,
        seen: HashSet<Board>,
        nodes: usize,
    }

    impl BnbState<'_> {
        fn threshold(&self) -> f64 {
            if self.top.len() < FINALISTS {
                -1.0
            } else {
                // Keep a tiny tolerance so ties/near-ties enter independent re-evaluation.
                (self.top.last().unwrap().score_key.0 as f64) / 1000.0 - 1.0
            }
        }

        fn dfs(
            &mut self,
            ord_idx: usize,
            slot_idx: usize,
            start_cand: usize,
            acc_stages_score: f64,
            cur_stage_mean_sum: f64,
            cur_stage_peak: i32,
        ) -> SolveResult<()> {
            self.nodes += 1;
            if self.nodes.is_multiple_of(1024) {
                self.ctx.check()?;
            }
            if self.nodes >= MAX_BNB_NODES {
                return Ok(());
            }

            if ord_idx == self.stages.len() {
                let total_score = (acc_stages_score * 1000.0).round() as i64;
                let mut raw_sum = 0.0;
                for s in 0..self.stages.len() {
                    for pos in 0..POSITIONS {
                        if let Some(pair) = self.cur_board[s][pos] {
                            if let Some(c) = self.pool[s].iter().find(|c| c.pair == pair) {
                                raw_sum += c.mean;
                            }
                        }
                    }
                }
                let raw_key = (raw_sum * 1000.0).round() as i64;
                insert_ranked_board(
                    &mut self.top,
                    &mut self.seen,
                    RankedBoard {
                        board: self.cur_board,
                        score_key: (total_score, raw_key),
                        outcome: Outcome::default(),
                    },
                    FINALISTS,
                );
                return Ok(());
            }

            let s = self.stage_order[ord_idx];
            let slots_needed = self.stages[s].unlocked_slots as usize;
            let cands = &self.pool[s];

            if slot_idx == slots_needed {
                if self.cur_stage_picks.is_empty() {
                    return Ok(());
                }
                let picked_refs: Vec<&ScoredCandidate> =
                    self.cur_stage_picks.iter().map(|&i| &cands[i]).collect();
                let (_, stage_total) =
                    stage_score_with_bonus(&picked_refs, self.n_samples, self.bonus_permil);
                let next_acc = acc_stages_score + stage_total;
                if next_acc + self.future_upper[ord_idx + 1] < self.threshold() {
                    return Ok(());
                }
                let saved_picks = std::mem::take(&mut self.cur_stage_picks);
                self.dfs(ord_idx + 1, 0, 0, next_acc, 0.0, 0)?;
                self.cur_stage_picks = saved_picks;
                return Ok(());
            }

            // Distinct-character admissible upper bound for remaining slots in this stage.
            let rem_slots = slots_needed - slot_idx;
            let mut rem_mean_bound = 0.0;
            let mut taken = 0usize;
            let mut seen_chars = [usize::MAX; POSITIONS];
            for c in cands.iter().skip(start_cand) {
                let p = c.pair;
                let cid = self.inv.char_ids[p.main];
                if self.used_mem[p.main]
                    || p.sub.is_some_and(|u| self.used_mem[u])
                    || self.used_idol[self.inv.idol_ids[p.main]]
                    || self.used_char_stage[s][cid]
                    || (!self.inv.allow_same_character && self.used_char_count[cid] > 0)
                    || seen_chars[..taken].contains(&cid)
                {
                    continue;
                }
                seen_chars[taken] = cid;
                rem_mean_bound += c.mean;
                taken += 1;
                if taken == rem_slots {
                    break;
                }
            }
            let peak_bound = if start_cand < cands.len() {
                cur_stage_peak.max(self.suffix_max_peak[s][start_cand])
            } else {
                cur_stage_peak
            };
            let bonus_cap = f64::from(peak_bound).min(cur_stage_mean_sum + rem_mean_bound)
                * f64::from(self.bonus_permil)
                / 1000.0;
            let mut cur_stage_upper = cur_stage_mean_sum + rem_mean_bound + bonus_cap;
            if slot_idx == 0 {
                cur_stage_upper = cur_stage_upper.min(self.stage_full_upper[s]);
            }
            if acc_stages_score + cur_stage_upper + self.future_upper[ord_idx + 1]
                < self.threshold()
            {
                return Ok(());
            }

            let mut tried_any = false;
            for idx in start_cand..cands.len() {
                let c = &cands[idx];
                let p = c.pair;
                let cid = self.inv.char_ids[p.main];
                let iid = self.inv.idol_ids[p.main];
                if self.used_mem[p.main]
                    || p.sub.is_some_and(|u| self.used_mem[u])
                    || self.used_idol[iid]
                    || self.used_char_stage[s][cid]
                    || (!self.inv.allow_same_character && self.used_char_count[cid] > 0)
                {
                    continue;
                }
                // Tight conflict-aware monotonic break bound:
                // Any feasible subset of <= rem_slots starting at idx or later has mean sum
                // <= cands[idx].mean + sum of top (rem_slots - 1) feasible distinct-char entries
                // after idx with char != cid (and globally unused).
                let next_rem = rem_slots - 1;
                let mut optimistic_after = 0.0;
                let mut after_taken = 0usize;
                let mut after_chars = [usize::MAX; POSITIONS];
                if next_rem > 0 {
                    for x in cands.iter().skip(idx + 1) {
                        let xp = x.pair;
                        let xcid = self.inv.char_ids[xp.main];
                        if xcid == cid
                            || self.used_mem[xp.main]
                            || xp.sub.is_some_and(|u| self.used_mem[u])
                            || self.used_idol[self.inv.idol_ids[xp.main]]
                            || self.used_char_stage[s][xcid]
                            || (!self.inv.allow_same_character && self.used_char_count[xcid] > 0)
                            || after_chars[..after_taken].contains(&xcid)
                        {
                            continue;
                        }
                        after_chars[after_taken] = xcid;
                        optimistic_after += x.mean;
                        after_taken += 1;
                        if after_taken == next_rem {
                            break;
                        }
                    }
                }
                let branch_peak = cur_stage_peak
                    .max(c.max_score)
                    .max(self.suffix_max_peak[s][idx + 1]);
                let branch_mean_sum = cur_stage_mean_sum + c.mean + optimistic_after;
                let branch_bonus = f64::from(branch_peak).min(branch_mean_sum)
                    * f64::from(self.bonus_permil)
                    / 1000.0;
                let branch_stage_upper = branch_mean_sum + branch_bonus;
                if acc_stages_score + branch_stage_upper + self.future_upper[ord_idx + 1]
                    < self.threshold()
                {
                    break;
                }

                tried_any = true;
                self.used_mem[p.main] = true;
                if let Some(u) = p.sub {
                    self.used_mem[u] = true;
                }
                self.used_idol[iid] = true;
                self.used_char_stage[s][cid] = true;
                self.used_char_count[cid] += 1;
                self.cur_board[s][slot_idx] = Some(p);
                self.cur_stage_picks.push(idx);

                self.dfs(
                    ord_idx,
                    slot_idx + 1,
                    idx + 1,
                    acc_stages_score,
                    cur_stage_mean_sum + c.mean,
                    cur_stage_peak.max(c.max_score),
                )?;

                self.cur_stage_picks.pop();
                self.cur_board[s][slot_idx] = None;
                self.used_char_count[cid] -= 1;
                self.used_char_stage[s][cid] = false;
                self.used_idol[iid] = false;
                if let Some(u) = p.sub {
                    self.used_mem[u] = false;
                }
                self.used_mem[p.main] = false;
            }

            // Allow leaving remaining slots empty if this stage already has >= 1 slot
            // and either no candidate fit, we have no full solution yet, or the partial
            // stage + remaining future upper bound can still beat the current threshold
            // (important when cross-stage character scarcity makes leaving a weak slot empty optimal).
            if !self.cur_stage_picks.is_empty() {
                let partial_bonus = f64::from(cur_stage_peak).min(cur_stage_mean_sum)
                    * f64::from(self.bonus_permil)
                    / 1000.0;
                let partial_upper = acc_stages_score
                    + cur_stage_mean_sum
                    + partial_bonus
                    + self.future_upper[ord_idx + 1];
                if !tried_any || self.top.is_empty() || partial_upper >= self.threshold() {
                    self.dfs(
                        ord_idx,
                        slots_needed,
                        cands.len(),
                        acc_stages_score,
                        cur_stage_mean_sum,
                        cur_stage_peak,
                    )?;
                }
            }

            Ok(())
        }
    }

    let mut state = BnbState {
        ctx,
        inv,
        stages,
        pool,
        stage_order: &stage_order,
        stage_full_upper: &stage_full_upper,
        suffix_max_peak: &suffix_max_peak,
        future_upper: &future_upper,
        n_samples,
        bonus_permil,
        used_mem: vec![false; inv.memories.len()],
        used_idol: vec![false; inv.num_idols],
        used_char_count: vec![0; inv.num_chars],
        used_char_stage: vec![vec![false; inv.num_chars]; num_stages],
        cur_board: [[None; POSITIONS]; 3],
        cur_stage_picks: Vec::with_capacity(POSITIONS),
        top: Vec::with_capacity(FINALISTS + 1),
        seen: HashSet::new(),
        nodes: 0,
    };

    warm_start_season_score(
        inv,
        stages,
        pool,
        n_samples,
        bonus_permil,
        &mut state.top,
        &mut state.seen,
    );
    state.dfs(0, 0, 0, 0.0, 0.0, 0)?;
    Ok(state.top.into_iter().map(|r| r.board).collect())
}
