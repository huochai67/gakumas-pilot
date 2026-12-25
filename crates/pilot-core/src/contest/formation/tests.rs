use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine_contest::model::*;
use engine_core::{data, native_auto::NativeAuto, s, tail, Cell, Master};
use serde_json::{json, Value};

use crate::{MasterManager, PilotError};

use super::assign_rival::{
    assign_rival_win_rate, eval_stage_vs_rival, select_diverse_stage_indices,
};
use super::assign_score::{assign_season_score, warm_start_season_score, ScoredCandidate};
use super::inventory::{known_effect, IndexedInventory};
use super::physics::{assemble_slot, ordered_stages, Curve};
use super::request::{validate_rival_teams, OptimizeRequest, PairStrategy};
use super::sim::{mean_i32, prepare_slot_actor, sample_actor_range};
use super::{run, run_with_master, Context, Pair, SolveError, MAX_RIVAL_SEARCH_SAMPLES};

fn scoring_master(version: &str) -> Arc<Master> {
    let mut tables = data!({});
    for &name in engine_core::master_pack::REQUIRED_TABLES {
        tables[name] = data!([]);
    }
    let features = "
        Parameter Block Stamina ExamLessonBuff ExamReview ExamCardPlayAggressive
        ExamParameterBuff ExamStaminaConsumptionDown ExamStaminaConsumptionAdd
        ExamBlockAddDown ExamGimmickLessonDebuff ExamGimmickParameterDebuff
        ExamGimmickSleepy ExamGimmickSlump ExamStaminaConsumptionDownFix
        PlayableValueAdd ParameterBuffMultiplePerTurn ParameterBuffOverTurn
        ExamExtraTurn ExamConcentration ExamPreservation ExamFullPower
        ExamFullPowerPointTotal ExamConcentrationCount ExamPreservationCount
        ExamFullPowerCount HoldCount DrawCardCount RemainTurn ExamAntiDebuff
        StanceLock ExamBlockRestriction ExamLessonValueMultiple ExamReviewMultiple
        ExamEnthusiasticAdditive ExamEnthusiasticMultiple ExamFullPowerLessonMultipleAdditive
        ExamConcentrationLessonMultipleAdditive ExamLessonBuffAdditive
        ExamParameterBuffAdditive ExamAggressiveAdditive ExamReviewAdditive
        ExamFullPowerPointAdditive ExamGrowEffectLessonAddAdditive
        ExamLessonValueMultipleDependReviewOrAggressive StanceLockConcentration
        StanceLockFullPower StanceLockPreservation ExamReviewCountAdd
        ExamReviewTurnEndReduceLock ExamParameterBuffTurnEndReduceLock
        ExamBuffConsumptionDown ExamBuffConsumptionAdd ExamMetamorphose";
    let profiles = ["ExamLessonBuff", "ExamParameterBuff", "ExamReview"];
    let mut eval_rows = Vec::new();
    let mut grow_rows = Vec::new();
    for prof in profiles {
        for key in features.split_ascii_whitespace() {
            eval_rows.push(data!({
                "type": "AutoPlay",
                "examEffectType": prof,
                "remainingTerm": -1,
                "evaluationType": key,
                "evaluation": (key == "Parameter") as i32
            }));
        }
        grow_rows.push(data!({
            "type": "AutoPlay",
            "examEffectType": prof,
            "remainingTerm": -1,
            "growEffectType": "LessonAdd",
            "evaluation": 0
        }));
    }
    tables["ProduceExamAutoEvaluation"] = Cell::array(eval_rows);
    tables["ProduceExamAutoResourceEvaluation"] = data!([]);
    tables["ProduceExamAutoGrowEffectEvaluation"] = Cell::array(grow_rows);
    tables["ProduceExamEffect"] = data!([
        {"id": "weak_hit", "effectType": "ExamLesson", "effectValue1": 10},
        {"id": "strong_hit", "effectType": "ExamLesson", "effectValue1": 45},
        {"id": "mega_hit", "effectType": "ExamLesson", "effectValue1": 90},
        {"id": "boss_hit", "effectType": "ExamLesson", "effectValue1": 300}
    ]);
    tables["ProduceCard"] = data!([
        {"id": "plain", "name": "平庸卡", "rarity": "N", "category": "MentalSkill", "playEffects": []},
        {"id": "weak", "name": "基础卡", "rarity": "R", "category": "ActiveSkill", "playEffects": [{"produceExamEffectId": "weak_hit"}]},
        {"id": "strong", "name": "强力卡", "rarity": "Sr", "category": "ActiveSkill", "noDeckDuplication": true, "playEffects": [{"produceExamEffectId": "strong_hit"}]},
        {"id": "strong", "upgradeCount": 1, "name": "强力卡+", "rarity": "Sr", "category": "ActiveSkill", "noDeckDuplication": true, "playEffects": [{"produceExamEffectId": "mega_hit"}]},
        {"id": "mega", "name": "核心SSR", "rarity": "Ssr", "category": "ActiveSkill", "noDeckDuplication": true, "playEffects": [{"produceExamEffectId": "mega_hit"}]},
        {"id": "old_conv", "name": "旧卡", "rarity": "R", "category": "MentalSkill", "playEffects": []},
        {"id": "boss_card", "name": "Boss压制卡", "rarity": "Ssr", "category": "ActiveSkill", "playEffects": [{"produceExamEffectId": "boss_hit"}]}
    ]);
    tables["IdolCard"] = data!([
        {"id": "idol-a1", "characterId": "a", "name": "A卡1", "characterName": "角色A", "rarity": "Ssr", "planType": "Plan1", "examEffectType": "ExamLessonBuff"},
        {"id": "idol-a2", "characterId": "a", "name": "A卡2", "characterName": "角色A", "rarity": "Ssr", "planType": "Plan1", "examEffectType": "ExamLessonBuff"},
        {"id": "idol-b1", "characterId": "b", "name": "B卡1", "characterName": "角色B", "rarity": "Ssr", "planType": "Plan1", "examEffectType": "ExamLessonBuff"},
        {"id": "idol-c1", "characterId": "c", "name": "C卡1", "characterName": "角色C", "rarity": "Ssr", "planType": "Plan2", "examEffectType": "ExamReview"},
        {"id": "idol-d1", "characterId": "d", "name": "D卡1", "characterName": "角色D", "rarity": "Ssr", "planType": "Plan1", "examEffectType": "ExamLessonBuff"}
    ]);
    tables["ExamSetting"] = data!([{"id": "normal", "turnStartDistribute": 2}]);
    Arc::new(
        Master::from_pack(data!({
            "version": 2,
            "masterVersion": version,
            "rules": {"handLimit": 5},
            "tables": tables
        }))
        .unwrap(),
    )
}

fn make_card(id: &str) -> PvpCard {
    PvpCard {
        form: PvpMemoryCard {
            id: id.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn make_mem(
    id: &str,
    ch: &str,
    idol: &str,
    plan: &str,
    effect: &str,
    vo: i32,
    da: i32,
    vi: i32,
    cards: &[&str],
) -> PvpMemory {
    PvpMemory {
        memory_id: id.into(),
        exam_effect_type: effect.into(),
        character_id: ch.into(),
        idol_card_id: idol.into(),
        plan_type: plan.into(),
        power: vo + da + vi,
        vocal: vo,
        dance: da,
        visual: vi,
        stamina: 25,
        cards: cards.iter().map(|c| make_card(c)).collect(),
        ..Default::default()
    }
}

fn make_stage(stage: i32, plan: &str, unlocked: i32, vo: i32, da: i32, vi: i32) -> PvpStage {
    PvpStage {
        stage,
        unlocked_slots: unlocked,
        plan_type: plan.into(),
        turn: 4,
        vocal: vo,
        dance: da,
        visual: vi,
        score_table: vec![
            PvpScorePoint {
                parameter: 500,
                vocal_permil: 2000,
                dance_permil: 2000,
                visual_permil: 2000,
            },
            PvpScorePoint {
                parameter: 1500,
                vocal_permil: 12000,
                dance_permil: 12000,
                visual_permil: 12000,
            },
        ],
        penalty_min_permil: Some(100),
        penalty_max_permil: Some(250),
        ..Default::default()
    }
}

fn make_rules(stages: Vec<PvpStage>) -> PvpRules {
    PvpRules {
        app_version: "1".into(),
        master_hash: "test-v1".into(),
        config_id: "season-1".into(),
        exam_setting_id: "normal".into(),
        exam_battle_first_rank_bonus_permil: 200,
        search_version: "V2".into(),
        common_decks: vec![
            PvpCommonDeck {
                plan_type: "Plan1".into(),
                cards: vec![make_card("plain"), make_card("plain")],
                search_turns: 2,
                search_commands: 3,
            },
            PvpCommonDeck {
                plan_type: "Plan2".into(),
                cards: vec![make_card("plain"), make_card("plain")],
                search_turns: 2,
                search_commands: 3,
            },
        ],
        stages,
    }
}

#[test]
fn reevaluation_matches_engine_contest_simulate_bit_for_bit() {
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![make_stage(1, "Plan1", 1, 100, 100, 100)]);
    let m1 = make_mem("m1", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1200, 800, 700, &["strong", "weak"]);
    let m2 = make_mem("m2", "a", "idol-a1", "Plan1", "ExamLessonBuff", 900, 900, 900, &["mega"]);
    let rival_mem = make_mem("rm1", "b", "idol-b1", "Plan1", "ExamLessonBuff", 1100, 1000, 800, &["strong", "weak"]);

    let curve = Curve::new(&rules.stages[0], 200).unwrap();
    let own_slot = assemble_slot(&master, &curve, &[], &m1, Some(&m2), "ExamLessonBuff", Some(3000))
        .unwrap()
        .unwrap();
    let mut rival_slot = assemble_slot(&master, &curve, &[], &rival_mem, None, "ExamLessonBuff", Some(2900))
        .unwrap()
        .unwrap();
    rival_slot.conversions = Some(vec![]);

    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 3000,
            conversions: vec![],
            teams: vec![PvpTeam { stage: 1, slots: vec![Some(own_slot)] }],
            memories: vec![m1, m2],
            allow_same_character: true,
            support_bonus_permyriad: Some(200),
        }),
        rivals: vec![PvpRival {
            slot: "high".into(),
            name: "Rival".into(),
            power: 2900,
            earned_rate: Some(100),
            is_npc: Some(false),
            teams: Some(vec![PvpTeam { stage: 1, slots: vec![Some(rival_slot)] }]),
        }],
        battle: None,
    };

    // Run engine-contest simulate with seed=42, samples=16
    let sim_req = engine_contest::Input::new(json!({
        "mode": "simulate",
        "seed": 42,
        "samples": 16,
        "threads": 2,
        "snapshot": &snapshot,
    }))
    .unwrap();
    let sim_out = engine_contest::run(Arc::clone(&master), sim_req, &|| false).unwrap();

    // Run our formation optimizer with exact same seed=42, samples=16
    let opt_req = OptimizeRequest {
        snapshot,
        objective: "season_score".into(),
        rival: None,
        seed: 42,
        samples: 16,
        threads: 2,
        budget_ms: 30_000,
        pair_limit: 16,
        pair_strategies: vec![PairStrategy {
            main_memory_id: "m2".into(),
            sub_memory_id: Some("m1".into()),
            exam_effect_type: "ExamLessonBuff".into(),
            power: Some(3000),
        }],
        allow_inferred_strategy: false,
    };
    let opt_out = run_with_master(master, opt_req, Instant::now(), &|| false, &|_| {}).unwrap();

    assert_eq!(
        opt_out["rivals"][0]["baselineWins"],
        sim_out["rivals"][0]["wins"]
    );
    assert_eq!(
        opt_out["rivals"][0]["baselineWinRate"],
        sim_out["rivals"][0]["winRate"]
    );
}

#[test]
fn optimizer_discovers_new_main_sub_pair_and_respects_all_constraints() {
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![
        make_stage(1, "Plan1", 1, 1000, 100, 100), // Vocal stage
        make_stage(2, "Common", 1, 100, 1000, 100), // Dance stage
        make_stage(3, "Plan2", 1, 100, 100, 1000), // Visual Plan2 stage
    ]);
    // Weak equipped memories vs strong bench memories that genuinely benefit from (main, sub) pairing
    // (stats below the 1500 curve cap + complementary high-impact cards without diluting deck!).
    let a_weak = make_mem("a_weak", "a", "idol-a1", "Plan1", "ExamLessonBuff", 500, 500, 500, &["weak", "weak"]);
    let a_vo_main = make_mem("a_vo", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1100, 600, 600, &["mega"]);
    let a_vo_sub = make_mem("a_sub", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1400, 600, 600, &["strong"]);
    // Second character b excels at Dance; sub adds +280 Dance (1100 -> 1380) + strong card
    let b_da_main = make_mem("b_da", "b", "idol-b1", "Plan1", "ExamLessonBuff", 600, 1100, 600, &["mega"]);
    let b_da_sub = make_mem("b_sub", "b", "idol-b1", "Plan1", "ExamLessonBuff", 600, 1400, 600, &["strong"]);
    // Character c for Plan2 Visual
    let c_vi_main = make_mem("c_vi", "c", "idol-c1", "Plan2", "ExamReview", 600, 600, 1100, &["mega"]);
    let c_weak = make_mem("c_weak", "c", "idol-c1", "Plan2", "ExamReview", 500, 500, 1000, &["strong"]);

    let curve0 = Curve::new(&rules.stages[0], 0).unwrap();
    let curve1 = Curve::new(&rules.stages[1], 0).unwrap();
    let curve2 = Curve::new(&rules.stages[2], 0).unwrap();
    let s0 = assemble_slot(&master, &curve0, &[], &a_weak, None, "ExamLessonBuff", None).unwrap().unwrap();
    let s1 = assemble_slot(&master, &curve1, &[], &b_da_sub, None, "ExamLessonBuff", None).unwrap().unwrap();
    let s2 = assemble_slot(&master, &curve2, &[], &c_weak, None, "ExamReview", None).unwrap().unwrap();

    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 1000,
            conversions: vec![],
            teams: vec![
                PvpTeam { stage: 1, slots: vec![Some(s0)] },
                PvpTeam { stage: 2, slots: vec![Some(s1)] },
                PvpTeam { stage: 3, slots: vec![Some(s2)] },
            ],
            memories: vec![a_weak, a_vo_main, a_vo_sub, b_da_main, b_da_sub, c_vi_main, c_weak],
            allow_same_character: false,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };

    let strategies = vec![
        PairStrategy { main_memory_id: "a_vo".into(), sub_memory_id: Some("a_sub".into()), exam_effect_type: "ExamLessonBuff".into(), power: None },
        PairStrategy { main_memory_id: "b_da".into(), sub_memory_id: Some("b_sub".into()), exam_effect_type: "ExamLessonBuff".into(), power: None },
        PairStrategy { main_memory_id: "c_vi".into(), sub_memory_id: Some("c_weak".into()), exam_effect_type: "ExamReview".into(), power: None },
    ];

    let req = OptimizeRequest {
        snapshot,
        objective: "season_score".into(),
        rival: None,
        seed: 7,
        samples: 12,
        threads: 2,
        budget_ms: 30_000,
        pair_limit: 32,
        pair_strategies: strategies,
        allow_inferred_strategy: false,
    };
    let out = run_with_master(master, req, Instant::now(), &|| false, &|_| {}).unwrap();
    assert_eq!(out["improved"], true, "expected optimal pairs to strictly beat weak baseline: {out}");
    assert!(out["scoreWithBonusDelta"].as_f64().unwrap() > 0.0);
    assert_eq!(out["recommended"]["stages"][0]["slots"][0]["main"]["memoryId"], "a_vo");
    assert_eq!(out["recommended"]["stages"][0]["slots"][0]["sub"]["memoryId"], "a_sub");
    assert_eq!(out["recommended"]["stages"][1]["slots"][0]["main"]["memoryId"], "b_da");
    assert_eq!(out["recommended"]["stages"][1]["slots"][0]["sub"]["memoryId"], "b_sub");
    assert_eq!(out["recommended"]["stages"][2]["slots"][0]["main"]["memoryId"], "c_vi");
    assert_eq!(out["recommended"]["stages"][2]["slots"][0]["sub"]["memoryId"], "c_weak");
    // Master name enrichment works!
    assert_eq!(out["recommended"]["stages"][0]["slots"][0]["main"]["idolCardName"], "A卡1");
    assert_eq!(out["recommended"]["stages"][0]["slots"][0]["main"]["characterName"], "角色A");
    assert_eq!(out["recommended"]["stages"][0]["slots"][0]["main"]["cards"][0]["name"], "核心SSR");
}

#[test]
fn global_assignment_respects_allow_same_character_flag() {
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![
        make_stage(1, "Plan1", 1, 1000, 100, 100),
        make_stage(2, "Common", 1, 100, 1000, 100),
        make_stage(3, "Plan2", 1, 100, 100, 1000),
    ]);
    // Character `a` has TWO super strong distinct idol cards (idol-a1 for Vo, idol-a2 for Da).
    // Character `b` is weak.
    let a1 = make_mem("a1", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1500, 600, 600, &["mega", "strong"]);
    let a2 = make_mem("a2", "a", "idol-a2", "Plan1", "ExamLessonBuff", 600, 1500, 600, &["mega", "strong"]);
    let b1 = make_mem("b1", "b", "idol-b1", "Plan1", "ExamLessonBuff", 500, 500, 500, &["weak"]);
    let c1 = make_mem("c1", "c", "idol-c1", "Plan2", "ExamReview", 600, 600, 1400, &["mega"]);

    let curves: Vec<_> = rules.stages.iter().map(|s| Curve::new(s, 0).unwrap()).collect();
    let base_teams = vec![
        PvpTeam { stage: 1, slots: vec![Some(assemble_slot(&master, &curves[0], &[], &a1, None, "ExamLessonBuff", None).unwrap().unwrap())] },
        PvpTeam { stage: 2, slots: vec![Some(assemble_slot(&master, &curves[1], &[], &b1, None, "ExamLessonBuff", None).unwrap().unwrap())] },
        PvpTeam { stage: 3, slots: vec![Some(assemble_slot(&master, &curves[2], &[], &c1, None, "ExamReview", None).unwrap().unwrap())] },
    ];

    // With allow_same_character = false: character `a` CANNOT appear on both Stage 1 and Stage 2!
    let snap_disallow = PvpSnapshot {
        rules: Some(rules.clone()),
        own: Some(PvpUnit {
            power: 1000,
            conversions: vec![],
            teams: base_teams.clone(),
            memories: vec![a1.clone(), a2.clone(), b1.clone(), c1.clone()],
            allow_same_character: false,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };
    let out_disallow = run_with_master(
        Arc::clone(&master),
        OptimizeRequest {
            snapshot: snap_disallow,
            objective: "season_score".into(),
            rival: None,
            seed: 11,
            samples: 8,
            threads: 2,
            budget_ms: 20_000,
            pair_limit: 24,
            pair_strategies: vec![],
            allow_inferred_strategy: true,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    let ch0 = out_disallow["recommended"]["stages"][0]["slots"][0]["main"]["characterId"].as_str().unwrap();
    let ch1 = out_disallow["recommended"]["stages"][1]["slots"][0]["main"]["characterId"].as_str().unwrap();
    assert_ne!(ch0, ch1, "allow_same_character=false must forbid same character across stages");

    // With allow_same_character = true: character `a` SHOULD appear on BOTH Stage 1 (a1) and Stage 2 (a2)!
    let snap_allow = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 1000,
            conversions: vec![],
            teams: base_teams,
            memories: vec![a1, a2, b1, c1],
            allow_same_character: true,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };
    let out_allow = run_with_master(
        master,
        OptimizeRequest {
            snapshot: snap_allow,
            objective: "season_score".into(),
            rival: None,
            seed: 11,
            samples: 8,
            threads: 2,
            budget_ms: 20_000,
            pair_limit: 24,
            pair_strategies: vec![],
            allow_inferred_strategy: true,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    assert_eq!(out_allow["improved"], true);
    assert_eq!(out_allow["recommended"]["stages"][0]["slots"][0]["main"]["memoryId"], "a1");
    assert_eq!(out_allow["recommended"]["stages"][1]["slots"][0]["main"]["memoryId"], "a2");
}

#[test]
fn rival_win_rate_mode_optimizes_head_to_head_matchup() {
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![
        make_stage(1, "Common", 1, 1000, 100, 100),
        make_stage(2, "Common", 1, 1000, 100, 100),
        make_stage(3, "Common", 1, 1000, 100, 100),
    ]);
    // Rival has: Stage 1 UNBEATABLE boss (high stats + multiple mega cards),
    // Stage 2 medium (consistent strong cards), Stage 3 medium (consistent strong cards).
    // We have: a1 & b1 (consistently beat medium, lose to boss), d1 (weak, loses to medium).
    // Baseline puts a1 on Stage 1 (wasted vs boss), d1 on Stage 2 (loses), b1 on Stage 3 (wins) => 1-2 LOSS!
    // Optimal rival_win_rate formation sacrifices Stage 1 (d1) and puts a1 + b1 on Stages 2 & 3 => 2-1 WIN!
    let a1 = make_mem("a1", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1150, 600, 600, &["mega", "strong", "strong"]);
    let b1 = make_mem("b1", "b", "idol-b1", "Plan1", "ExamLessonBuff", 1150, 600, 600, &["mega", "strong", "strong"]);
    let d1 = make_mem("d1", "d", "idol-d1", "Plan1", "ExamLessonBuff", 500, 500, 500, &["weak", "weak", "weak"]);

    let r_boss = make_mem("rb", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1500, 1500, 1500, &["mega", "mega", "mega", "mega"]);
    let r_mid1 = make_mem("rm1", "b", "idol-b1", "Plan1", "ExamLessonBuff", 850, 600, 600, &["strong", "strong", "strong"]);
    let r_mid2 = make_mem("rm2", "d", "idol-d1", "Plan1", "ExamLessonBuff", 850, 600, 600, &["strong", "strong", "strong"]);

    let curves: Vec<_> = rules.stages.iter().map(|s| Curve::new(s, 0).unwrap()).collect();
    let mk_slot = |s: usize, m: &PvpMemory, rival: bool| {
        let mut slot = assemble_slot(&master, &curves[s], &[], m, None, "ExamLessonBuff", None).unwrap().unwrap();
        if rival { slot.conversions = Some(vec![]); }
        slot
    };

    let own_teams = vec![
        PvpTeam { stage: 1, slots: vec![Some(mk_slot(0, &a1, false))] },
        PvpTeam { stage: 2, slots: vec![Some(mk_slot(1, &d1, false))] },
        PvpTeam { stage: 3, slots: vec![Some(mk_slot(2, &b1, false))] },
    ];
    let rival_teams = vec![
        PvpTeam { stage: 1, slots: vec![Some(mk_slot(0, &r_boss, true))] },
        PvpTeam { stage: 2, slots: vec![Some(mk_slot(1, &r_mid1, true))] },
        PvpTeam { stage: 3, slots: vec![Some(mk_slot(2, &r_mid2, true))] },
    ];
    drop(curves);

    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 1000,
            conversions: vec![],
            teams: own_teams,
            memories: vec![a1, b1, d1],
            allow_same_character: false,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![PvpRival {
            slot: "high".into(),
            name: "BossRival".into(),
            power: 5000,
            earned_rate: Some(100),
            is_npc: Some(false),
            teams: Some(rival_teams),
        }],
        battle: None,
    };

    let out = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "rival_win_rate".into(),
            rival: Some("high".into()),
            seed: 99,
            samples: 16,
            threads: 2,
            budget_ms: 30_000,
            pair_limit: 16,
            pair_strategies: vec![],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();

    assert_eq!(out["improved"], true, "expected counter-placement to turn loss into win: {out}");
    assert!(out["winRate"].as_f64().unwrap() > out["baselineWinRate"].as_f64().unwrap());
    // Weak d1 should be sacrificed to Stage 1 against the boss!
    assert_eq!(out["recommended"]["stages"][0]["slots"][0]["main"]["memoryId"], "d1");
}

#[test]
fn cancellation_stops_optimizer_immediately() {
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![make_stage(1, "Plan1", 1, 100, 100, 100)]);
    let m1 = make_mem("m1", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1200, 800, 700, &["strong"]);
    let curve = Curve::new(&rules.stages[0], 0).unwrap();
    let s0 = assemble_slot(&master, &curve, &[], &m1, None, "ExamLessonBuff", None).unwrap().unwrap();
    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 1000,
            conversions: vec![],
            teams: vec![PvpTeam { stage: 1, slots: vec![Some(s0)] }],
            memories: vec![m1],
            allow_same_character: true,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };
    let err = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "season_score".into(),
            rival: None,
            seed: 1,
            samples: 8,
            threads: 1,
            budget_ms: 10_000,
            pair_limit: 8,
            pair_strategies: vec![],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| true,
        &|_| {},
    )
    .unwrap_err();
    assert_eq!(err, SolveError::Cancelled);
}

#[test]
fn empty_baseline_on_edit_screen_produces_valid_full_formation() {
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![
        make_stage(1, "Plan1", 2, 1000, 100, 100),
        make_stage(2, "Plan2", 1, 100, 100, 1000),
        make_stage(3, "Common", 1, 100, 1000, 100),
    ]);
    let a1 = make_mem("a1", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1100, 600, 600, &["mega"]);
    let b1 = make_mem("b1", "b", "idol-b1", "Plan1", "ExamLessonBuff", 1050, 600, 600, &["strong"]);
    let c1 = make_mem("c1", "c", "idol-c1", "Plan2", "ExamReview", 600, 600, 1100, &["mega"]);
    let d1 = make_mem("d1", "d", "idol-d1", "Plan1", "ExamLessonBuff", 600, 1100, 600, &["strong"]);

    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 0,
            conversions: vec![],
            teams: vec![
                PvpTeam { stage: 1, slots: vec![None, None] },
                PvpTeam { stage: 2, slots: vec![None] },
                PvpTeam { stage: 3, slots: vec![None] },
            ],
            memories: vec![a1, b1, c1, d1],
            allow_same_character: false,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };
    let out = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "season_score".into(),
            rival: None,
            seed: 5,
            samples: 8,
            threads: 2,
            budget_ms: 20_000,
            pair_limit: 16,
            pair_strategies: vec![],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    assert_eq!(out["improved"], true);
    assert_eq!(out["baseline"]["totalMean"], 0.0);
    assert!(out["recommended"]["totalMean"].as_f64().unwrap() > 0.0);
    assert_eq!(out["recommended"]["stages"][0]["slots"].as_array().unwrap().iter().filter(|s| !s.is_null()).count(), 2);
    assert!(!out["recommended"]["stages"][1]["slots"][0].is_null());
    assert!(!out["recommended"]["stages"][2]["slots"][0].is_null());
}

#[test]
fn sub_can_share_idol_card_with_other_stage_main_while_two_mains_cannot() {
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![
        make_stage(1, "Plan1", 1, 1000, 100, 100),
        make_stage(2, "Common", 1, 100, 1000, 100),
        make_stage(3, "Plan2", 1, 100, 100, 1000),
    ]);
    // Two copies of idol-a1 (`a1_main`, `a1_copy`) + one copy of idol-a2 (`a2_main`).
    // With allow_same_character = true:
    // - Stage 1 can use Main=a1_main (idol-a1), Stage 2 can use Main=a2_main (idol-a2) + Sub=a1_copy (idol-a1)!
    // - Two stages can NEVER both use idol-a1 as Main!
    let a1_main = make_mem("a1_main", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1100, 600, 600, &["mega"]);
    let a1_copy = make_mem("a1_copy", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1050, 1300, 600, &["strong"]);
    let a2_main = make_mem("a2_main", "a", "idol-a2", "Plan1", "ExamLessonBuff", 600, 1100, 600, &["mega"]);
    let c1 = make_mem("c1", "c", "idol-c1", "Plan2", "ExamReview", 600, 600, 1100, &["mega"]);
    let curve0 = Curve::new(&rules.stages[0], 0).unwrap();
    let curve1 = Curve::new(&rules.stages[1], 0).unwrap();
    let curve2 = Curve::new(&rules.stages[2], 0).unwrap();
    let base_teams = vec![
        PvpTeam { stage: 1, slots: vec![Some(assemble_slot(&master, &curve0, &[], &a1_main, None, "ExamLessonBuff", None).unwrap().unwrap())] },
        PvpTeam { stage: 2, slots: vec![Some(assemble_slot(&master, &curve1, &[], &a2_main, None, "ExamLessonBuff", None).unwrap().unwrap())] },
        PvpTeam { stage: 3, slots: vec![Some(assemble_slot(&master, &curve2, &[], &c1, None, "ExamReview", None).unwrap().unwrap())] },
    ];
    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 1000,
            conversions: vec![],
            teams: base_teams,
            memories: vec![a1_main, a1_copy, a2_main, c1],
            allow_same_character: true,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };
    let strategies = vec![
        PairStrategy { main_memory_id: "a1_main".into(), sub_memory_id: Some("a1_copy".into()), exam_effect_type: "ExamLessonBuff".into(), power: None },
        PairStrategy { main_memory_id: "a2_main".into(), sub_memory_id: Some("a1_copy".into()), exam_effect_type: "ExamLessonBuff".into(), power: None },
    ];
    let out = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "season_score".into(),
            rival: None,
            seed: 19,
            samples: 12,
            threads: 2,
            budget_ms: 20_000,
            pair_limit: 24,
            pair_strategies: strategies,
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    assert_eq!(out["improved"], true, "sub should be paired onto one of the stages: {out}");
    let s0_main_idol = out["recommended"]["stages"][0]["slots"][0]["main"]["idolCardId"].as_str().unwrap();
    let s1_main_idol = out["recommended"]["stages"][1]["slots"][0]["main"]["idolCardId"].as_str().unwrap();
    assert_ne!(s0_main_idol, s1_main_idol, "mains must have distinct idolCardIds");
    // Verify a1_copy is used as a sub on either stage 0 or stage 1 without memoryId reuse.
    let s0_sub = out["recommended"]["stages"][0]["slots"][0]["sub"]["memoryId"].as_str();
    let s1_sub = out["recommended"]["stages"][1]["slots"][0]["sub"]["memoryId"].as_str();
    assert!(s0_sub == Some("a1_copy") || s1_sub == Some("a1_copy"), "expected a1_copy to be paired as sub");
    assert_ne!(s0_sub, s1_sub);
}

#[test]
fn unknown_pair_strategies_fail_closed_unless_inferred_opt_in() {
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![make_stage(1, "Plan1", 1, 1000, 100, 100)]);
    let a_main = make_mem("a_main", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1200, 600, 600, &["mega"]);
    let a_sub = make_mem("a_sub", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1000, 600, 600, &["strong"]);
    let curve = Curve::new(&rules.stages[0], 0).unwrap();
    let base_slot = assemble_slot(&master, &curve, &[], &a_main, None, "ExamLessonBuff", None).unwrap().unwrap();
    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 1000,
            conversions: vec![],
            teams: vec![PvpTeam { stage: 1, slots: vec![Some(base_slot)] }],
            memories: vec![a_main, a_sub],
            allow_same_character: true,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };
    // Without pairStrategies and allow_inferred_strategy=false: must NOT fabricate a strategy for (a_main, a_sub).
    let strict = run_with_master(
        Arc::clone(&master),
        OptimizeRequest {
            snapshot: snapshot.clone(),
            objective: "season_score".into(),
            rival: None,
            seed: 3,
            samples: 8,
            threads: 2,
            budget_ms: 20_000,
            pair_limit: 16,
            pair_strategies: vec![],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    assert!(strict["unknownStrategyPairs"].as_u64().unwrap() > 0);
    assert_eq!(strict["inferredStrategyPairs"], 0);
    assert!(strict["recommended"]["stages"][0]["slots"][0].get("sub").is_none());

    // With allow_inferred_strategy=true: pairs (a_main, a_sub) and explicitly flags inferredStrategyPairs > 0.
    let inferred = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "season_score".into(),
            rival: None,
            seed: 3,
            samples: 8,
            threads: 2,
            budget_ms: 20_000,
            pair_limit: 16,
            pair_strategies: vec![],
            allow_inferred_strategy: true,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    assert_eq!(inferred["improved"], true);
    assert!(inferred["inferredStrategyPairs"].as_u64().unwrap() > 0);
    assert_ne!(inferred["strategySource"], "native");
    assert_eq!(inferred["recommended"]["stages"][0]["slots"][0]["sub"]["memoryId"], "a_sub");
}

#[test]
fn real_master_pack_multi_stage_formation_optimization() {
    let pack_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/master.gkmp");
    if !pack_path.is_file() {
        return;
    }
    let manager = MasterManager::new(&pack_path);
    let meta = manager.load_cached().unwrap();
    let Some(hash) = meta.master_hash else { return };
    let Ok(master) = manager.contest_master(&hash) else { return };

    let score_table = vec![
        PvpScorePoint { parameter: 600, vocal_permil: 3000, dance_permil: 3000, visual_permil: 3000 },
        PvpScorePoint { parameter: 1200, vocal_permil: 9000, dance_permil: 9000, visual_permil: 9000 },
        PvpScorePoint { parameter: 1800, vocal_permil: 18000, dance_permil: 18000, visual_permil: 18000 },
    ];
    let mk_real_stage = |stage: i32, plan: &str, vo: i32, da: i32, vi: i32| PvpStage {
        stage,
        unlocked_slots: 2,
        plan_type: plan.into(),
        turn: 8,
        vocal: vo,
        dance: da,
        visual: vi,
        score_table: score_table.clone(),
        penalty_min_permil: Some(100),
        penalty_max_permil: Some(250),
        ..Default::default()
    };
    let rules = PvpRules {
        app_version: "3.6.0".into(),
        master_hash: hash.clone(),
        config_id: "real-season".into(),
        exam_setting_id: "p_exam_setting-1".into(),
        exam_battle_first_rank_bonus_permil: 200,
        search_version: "V2".into(),
        common_decks: vec![
            PvpCommonDeck {
                plan_type: "Plan1".into(),
                cards: vec![make_card("p_card-00-act-0_001"), make_card("p_card-00-act-0_002")],
                search_turns: 2,
                search_commands: 3,
            },
            PvpCommonDeck {
                plan_type: "Plan2".into(),
                cards: vec![make_card("p_card-00-act-0_001"), make_card("p_card-00-act-0_002")],
                search_turns: 2,
                search_commands: 3,
            },
            PvpCommonDeck {
                plan_type: "Plan3".into(),
                cards: vec![make_card("p_card-00-act-0_001"), make_card("p_card-00-act-0_002")],
                search_turns: 2,
                search_commands: 3,
            },
        ],
        stages: vec![
            mk_real_stage(1, "Plan1", 800, 300, 200),
            mk_real_stage(2, "Plan2", 200, 800, 300),
            mk_real_stage(3, "Common", 300, 200, 800),
        ],
    };

    // Pick real SSR idol cards from the loaded Master across characters and plans.
    let mut memories = Vec::new();
    let mut used_chars_by_plan: HashMap<String, HashSet<String>> = HashMap::new();
    for row in master.table("IdolCard") {
        let plan = s(&row["planType"]);
        let rarity = tail(s(&row["rarity"]));
        let ch = s(&row["characterId"]);
        let id = s(&row["id"]);
        let eff = tail(s(&row["examEffectType"]));
        if rarity != "Ssr" || !matches!(plan, "Plan1" | "Plan2" | "Plan3") || !known_effect(eff) {
            continue;
        }
        let set = used_chars_by_plan.entry(plan.to_owned()).or_default();
        if set.len() >= 4 || !set.insert(ch.to_owned()) {
            continue;
        }
        let idx = memories.len() as i32;
        // Create 2 physical memories per idol (main + sub candidate) with distinct stats.
        memories.push(make_mem(
            &format!("real-{idx}-a"),
            ch,
            id,
            plan,
            eff,
            1000 + (idx % 3) * 180,
            950 + ((idx + 1) % 3) * 180,
            900 + ((idx + 2) % 3) * 180,
            &["p_card-00-act-2_009", "p_card-00-sup-2_025"],
        ));
        memories.push(make_mem(
            &format!("real-{idx}-b"),
            ch,
            id,
            plan,
            eff,
            850 + (idx % 3) * 140,
            850 + ((idx + 1) % 3) * 140,
            850 + ((idx + 2) % 3) * 140,
            &["p_card-00-act-0_001", "p_card-00-sup-2_027"],
        ));
    }
    assert!(memories.len() >= 18, "expected real SSR idol cards from master.gkmp");

    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 0,
            conversions: vec![],
            teams: vec![
                PvpTeam { stage: 1, slots: vec![None, None] },
                PvpTeam { stage: 2, slots: vec![None, None] },
                PvpTeam { stage: 3, slots: vec![None, None] },
            ],
            memories,
            allow_same_character: true,
            support_bonus_permyriad: Some(200),
        }),
        rivals: vec![],
        battle: None,
    };
    let out = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "season_score".into(),
            rival: None,
            seed: 42,
            samples: 12,
            threads: 4,
            budget_ms: 30_000,
            pair_limit: 24,
            pair_strategies: vec![],
            allow_inferred_strategy: true,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    assert_eq!(out["improved"], true);
    assert!(out["recommended"]["totalWithBonusMean"].as_f64().unwrap() > 0.0);
    // Every stage filled 2 unlocked slots with real Japanese IdolCard & ProduceCard names!
    for s in 0..3 {
        let slots = out["recommended"]["stages"][s]["slots"].as_array().unwrap();
        assert_eq!(slots.len(), 2);
        for slot in slots {
            assert!(!slot.is_null());
            let name = slot["main"]["idolCardName"].as_str().unwrap();
            assert!(!name.starts_with("i_card-"), "expected real idolCardName from master.gkmp, got {name}");
        }
    }
}

#[test]
fn second_idol_of_same_character_can_field_solo_across_identical_stages() {
    let master = scoring_master("test-v1");
    // Two identical Vocal stages + one Plan2 stage, allow_same_character = true.
    let rules = make_rules(vec![
        make_stage(1, "Common", 1, 1000, 100, 100),
        make_stage(2, "Common", 1, 1000, 100, 100),
        make_stage(3, "Plan2", 1, 100, 100, 1000),
    ]);
    // Character `a` has TWO distinct strong SSR idol cards (both high Vocal, a1 slightly > a2).
    // Character `b` is super weak.
    // Putting (a1, None) on Stage 1 and (a2, None) on Stage 2 crushes putting (a1, a2) + b1!
    let a1 = make_mem("a1", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1450, 600, 600, &["mega", "strong"]);
    let a2 = make_mem("a2", "a", "idol-a2", "Plan1", "ExamLessonBuff", 1400, 600, 600, &["mega", "strong"]);
    let b1 = make_mem("b1", "b", "idol-b1", "Plan1", "ExamLessonBuff", 400, 400, 400, &["weak"]);
    let c1 = make_mem("c1", "c", "idol-c1", "Plan2", "ExamReview", 600, 600, 1300, &["mega"]);

    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 0,
            conversions: vec![],
            teams: vec![
                PvpTeam { stage: 1, slots: vec![None] },
                PvpTeam { stage: 2, slots: vec![None] },
                PvpTeam { stage: 3, slots: vec![None] },
            ],
            memories: vec![a1, a2, b1, c1],
            allow_same_character: true,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };
    let out = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "season_score".into(),
            rival: None,
            seed: 13,
            samples: 12,
            threads: 2,
            budget_ms: 20_000,
            pair_limit: 24,
            pair_strategies: vec![],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    let m0 = out["recommended"]["stages"][0]["slots"][0]["main"]["memoryId"].as_str().unwrap();
    let m1 = out["recommended"]["stages"][1]["slots"][0]["main"]["memoryId"].as_str().unwrap();
    let pair_set: HashSet<&str> = [m0, m1].into_iter().collect();
    assert_eq!(pair_set, HashSet::from(["a1", "a2"]), "expected a1 and a2 solo on stages 1 & 2, got {m0} and {m1}");
}

#[test]
fn rival_win_rate_discovers_grade7_boss_sacrifice_beyond_64_stage_teams() {
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![
        make_stage(1, "Common", 3, 1000, 100, 100),
        make_stage(2, "Common", 3, 1000, 100, 100),
        make_stage(3, "Common", 3, 1000, 100, 100),
    ]);
    // 9 distinct characters (C(9,3) = 84 > STAGE_TEAM_POOL=64!):
    // 6 strong characters (s0..s5) + 3 weak characters (w0..w2).
    let mut memories = Vec::new();
    for i in 0..6 {
        memories.push(make_mem(
            &format!("s{i}"),
            &format!("cs{i}"),
            &format!("is{i}"),
            "Plan1",
            "ExamLessonBuff",
            1250,
            600,
            600,
            &["mega", "strong", "weak", "weak"],
        ));
    }
    for i in 0..3 {
        memories.push(make_mem(
            &format!("w{i}"),
            &format!("cw{i}"),
            &format!("iw{i}"),
            "Plan1",
            "ExamLessonBuff",
            450,
            450,
            450,
            &["weak", "weak", "weak"],
        ));
    }
    // Rival Stage 1: unbeatable whales (3x boss_card + max stats).
    // Rival Stage 2 & 3: strong teams that lose to 3 strong chars (~2500+),
    // but consistently beat 2 strong + 1 weak (~1700)!
    let r_boss = |k: usize| make_mem(&format!("rb{k}"), &format!("crb{k}"), &format!("irb{k}"), "Plan1", "ExamLessonBuff", 1500, 1500, 1500, &["boss_card", "boss_card", "boss_card"]);
    let r_mid = |k: usize| make_mem(&format!("rm{k}"), &format!("crm{k}"), &format!("irm{k}"), "Plan1", "ExamLessonBuff", 1050, 600, 600, &["strong", "weak", "weak", "weak"]);

    let curves: Vec<_> = rules.stages.iter().map(|s| Curve::new(s, 0).unwrap()).collect();
    let mk_slot = |s: usize, m: &PvpMemory, rival: bool| {
        let mut slot = assemble_slot(&master, &curves[s], &[], m, None, "ExamLessonBuff", None).unwrap().unwrap();
        if rival { slot.conversions = Some(vec![]); }
        slot
    };
    // Bad baseline: puts 3 strong chars against Stage 1 whale boss, and splits weak chars into Stages 2 & 3 -> 0% win rate!
    let own_teams = vec![
        PvpTeam { stage: 1, slots: vec![Some(mk_slot(0, &memories[0], false)), Some(mk_slot(0, &memories[1], false)), Some(mk_slot(0, &memories[2], false))] },
        PvpTeam { stage: 2, slots: vec![Some(mk_slot(1, &memories[3], false)), Some(mk_slot(1, &memories[6], false)), Some(mk_slot(1, &memories[7], false))] },
        PvpTeam { stage: 3, slots: vec![Some(mk_slot(2, &memories[4], false)), Some(mk_slot(2, &memories[5], false)), Some(mk_slot(2, &memories[8], false))] },
    ];
    let rival_teams = vec![
        PvpTeam { stage: 1, slots: vec![Some(mk_slot(0, &r_boss(0), true)), Some(mk_slot(0, &r_boss(1), true)), Some(mk_slot(0, &r_boss(2), true))] },
        PvpTeam { stage: 2, slots: vec![Some(mk_slot(1, &r_mid(0), true)), Some(mk_slot(1, &r_mid(1), true)), Some(mk_slot(1, &r_mid(2), true))] },
        PvpTeam { stage: 3, slots: vec![Some(mk_slot(2, &r_mid(3), true)), Some(mk_slot(2, &r_mid(4), true)), Some(mk_slot(2, &r_mid(5), true))] },
    ];
    drop(curves);

    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 1000,
            conversions: vec![],
            teams: own_teams,
            memories,
            allow_same_character: false,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![PvpRival {
            slot: "high".into(),
            name: "WhaleBoss".into(),
            power: 9999,
            earned_rate: Some(100),
            is_npc: Some(false),
            teams: Some(rival_teams),
        }],
        battle: None,
    };
    let out = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "rival_win_rate".into(),
            rival: Some("high".into()),
            seed: 21,
            samples: 16,
            threads: 2,
            budget_ms: 30_000,
            pair_limit: 24,
            pair_strategies: vec![],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    let s0_ids: HashSet<&str> = out["recommended"]["stages"][0]["slots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["main"]["memoryId"].as_str().unwrap())
        .collect();
    assert_eq!(
        s0_ids,
        HashSet::from(["w0", "w1", "w2"]),
        "expected all 3 weak characters sacrificed on Stage 1 boss; winRate={} baseline={} s0={s0_ids:?}",
        out["winRate"],
        out["baselineWinRate"]
    );
    let rec_wr = out["winRate"].as_f64().unwrap();
    let base_wr = out["baselineWinRate"].as_f64().unwrap();
    assert!(
        rec_wr >= 0.85 && rec_wr > base_wr + 0.3,
        "expected huge win-rate gain from boss sacrifice, got rec={rec_wr} base={base_wr}"
    );
}

#[test]
fn rival_win_rate_handles_character_scarcity_with_partial_sacrifice_stage() {
    let master = scoring_master("test-v1");
    // 3 stages x 2 unlocked slots = 6 slots, allow_same_character = false, ONLY 5 characters!
    let rules = make_rules(vec![
        make_stage(1, "Common", 2, 1000, 100, 100),
        make_stage(2, "Common", 2, 1000, 100, 100),
        make_stage(3, "Common", 2, 1000, 100, 100),
    ]);
    let mut memories = Vec::new();
    for i in 0..4 {
        memories.push(make_mem(
            &format!("s{i}"),
            &format!("cs{i}"),
            &format!("is{i}"),
            "Plan1",
            "ExamLessonBuff",
            1250,
            600,
            600,
            &["mega", "strong", "strong"],
        ));
    }
    memories.push(make_mem("w0", "cw0", "iw0", "Plan1", "ExamLessonBuff", 450, 450, 450, &["weak", "weak"]));

    let r_boss = |k: usize| make_mem(&format!("rb{k}"), &format!("crb{k}"), &format!("irb{k}"), "Plan1", "ExamLessonBuff", 1500, 1500, 1500, &["boss_card", "boss_card", "boss_card"]);
    let r_mid = |k: usize| make_mem(&format!("rm{k}"), &format!("crm{k}"), &format!("irm{k}"), "Plan1", "ExamLessonBuff", 850, 600, 600, &["strong", "weak", "weak"]);

    let curves: Vec<_> = rules.stages.iter().map(|s| Curve::new(s, 0).unwrap()).collect();
    let mk_slot = |s: usize, m: &PvpMemory, rival: bool| {
        let mut slot = assemble_slot(&master, &curves[s], &[], m, None, "ExamLessonBuff", None).unwrap().unwrap();
        if rival { slot.conversions = Some(vec![]); }
        slot
    };
    // Bad baseline: 2 strong on Stage 1 (wasted vs boss), 2 strong on Stage 2 (wins), 1 weak on Stage 3 (loses) -> 1-2 LOSS!
    let own_teams = vec![
        PvpTeam { stage: 1, slots: vec![Some(mk_slot(0, &memories[0], false)), Some(mk_slot(0, &memories[1], false))] },
        PvpTeam { stage: 2, slots: vec![Some(mk_slot(1, &memories[2], false)), Some(mk_slot(1, &memories[3], false))] },
        PvpTeam { stage: 3, slots: vec![Some(mk_slot(2, &memories[4], false)), None] },
    ];
    let rival_teams = vec![
        PvpTeam { stage: 1, slots: vec![Some(mk_slot(0, &r_boss(0), true)), Some(mk_slot(0, &r_boss(1), true))] },
        PvpTeam { stage: 2, slots: vec![Some(mk_slot(1, &r_mid(0), true)), Some(mk_slot(1, &r_mid(1), true))] },
        PvpTeam { stage: 3, slots: vec![Some(mk_slot(2, &r_mid(2), true)), Some(mk_slot(2, &r_mid(3), true))] },
    ];
    drop(curves);

    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 1000,
            conversions: vec![],
            teams: own_teams,
            memories,
            allow_same_character: false,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![PvpRival {
            slot: "high".into(),
            name: "ScarceBoss".into(),
            power: 8000,
            earned_rate: Some(100),
            is_npc: Some(false),
            teams: Some(rival_teams),
        }],
        battle: None,
    };
    let out = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "rival_win_rate".into(),
            rival: Some("high".into()),
            seed: 23,
            samples: 16,
            threads: 2,
            budget_ms: 30_000,
            pair_limit: 24,
            pair_strategies: vec![],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    let s0_count = out["recommended"]["stages"][0]["slots"].as_array().unwrap().iter().filter(|s| !s.is_null()).count();
    assert_eq!(s0_count, 1, "expected 1-slot sacrifice on Stage 1 boss; out={out}");
    assert!(out["changedSlots"].as_u64().unwrap() >= 3, "cleared slot on Stage 1 must be counted in changedSlots");
    assert!(out["winRate"].as_f64().unwrap() > out["baselineWinRate"].as_f64().unwrap());
    let rec_wr = out["winRate"].as_f64().unwrap();
    let base_wr = out["baselineWinRate"].as_f64().unwrap();
    assert!(
        rec_wr >= 0.85 && rec_wr > base_wr + 0.3,
        "expected huge win-rate gain from boss sacrifice, got rec={rec_wr} base={base_wr}"
    );
}

#[test]
fn old_snapshot_without_penalty_still_considers_sub_paired_non_deficient_memories() {
    let master = scoring_master("test-v1");
    let mut stage = make_stage(1, "Plan1", 1, 600, 100, 100);
    stage.penalty_min_permil = None;
    stage.penalty_max_permil = None;
    let rules = make_rules(vec![stage]);
    // Solo m1 (550) and m2 (500) are BOTH deficient (< 600), so penalty_multiplier(solo) = None.
    // Paired (m1, Some(m2)) has Vocal = 550 + 500/5 = 650 >= 600 -> completely legal!
    let m1 = make_mem("m1", "a", "idol-a1", "Plan1", "ExamLessonBuff", 550, 600, 600, &["mega"]);
    let m2 = make_mem("m2", "a", "idol-a1", "Plan1", "ExamLessonBuff", 500, 600, 600, &["strong"]);
    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 0,
            conversions: vec![],
            teams: vec![PvpTeam { stage: 1, slots: vec![None] }],
            memories: vec![m1, m2],
            allow_same_character: true,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };
    let out = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "season_score".into(),
            rival: None,
            seed: 5,
            samples: 8,
            threads: 1,
            budget_ms: 15_000,
            pair_limit: 16,
            pair_strategies: vec![PairStrategy {
                main_memory_id: "m1".into(),
                sub_memory_id: Some("m2".into()),
                exam_effect_type: "ExamLessonBuff".into(),
                power: Some(2000),
            }],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    assert_eq!(out["recommended"]["stages"][0]["slots"][0]["main"]["memoryId"], "m1");
    assert_eq!(out["recommended"]["stages"][0]["slots"][0]["sub"]["memoryId"], "m2");
}

#[test]
fn assign_season_score_finds_exact_optimum_on_grade7_multi_variant_pool() {
    // Synthetic Grade 7 pool: 3 stages x 3 slots, 12 characters x 4 variants = 48 cands per stage!
    // Character 0 has huge single-sample peak variance (max_score = 95_000 vs mean ~ 42_000) and
    // 4 variants at the top of Stage 0. Moving Character 0 to Stage 2 (where it gains +8_000 over
    // the next alternative) instead of Stage 0 (where Character 0 only gains +500 over Character 3)
    // is strictly globally optimal by +7_500!
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![
        make_stage(1, "Common", 3, 1000, 100, 100),
        make_stage(2, "Common", 3, 1000, 100, 100),
        make_stage(3, "Common", 3, 1000, 100, 100),
    ]);
    let stages = ordered_stages(&rules).unwrap();
    let mut memories = Vec::new();
    for c in 0..12 {
        for v in 0..4 {
            memories.push(make_mem(
                &format!("m{c}_{v}"),
                &format!("ch{c}"),
                &format!("id{c}"),
                "Plan1",
                "ExamLessonBuff",
                1000,
                1000,
                1000,
                &["strong"],
            ));
        }
    }
    let unit = PvpUnit {
        power: 0,
        conversions: vec![],
        teams: vec![
            PvpTeam { stage: 1, slots: vec![None, None, None] },
            PvpTeam { stage: 2, slots: vec![None, None, None] },
            PvpTeam { stage: 3, slots: vec![None, None, None] },
        ],
        memories,
        allow_same_character: false,
        support_bonus_permyriad: Some(0),
    };
    let inv = IndexedInventory::build(&unit, &stages, &[]).unwrap();
    let make_cand = |mem_idx: usize, base_mean: i32, spike: i32| -> ScoredCandidate {
        let mut scores = vec![base_mean; 32];
        scores[0] = spike;
        let mean = mean_i32(&scores);
        let max_score = scores.iter().copied().max().unwrap();
        ScoredCandidate {
            pair: Pair { main: mem_idx, sub: None },
            actor: Actor::default(),
            scores,
            mean,
            max_score,
        }
    };
    // Stage 0: ch0 has 42000 (spike 95000), ch1..ch5 have 41500..41100, ch6..ch11 have 35000..34500.
    // Stage 1: ch1..ch3 have 40000, ch4..ch11 have 35000..34000, ch0 has 30000.
    // Stage 2: ch0 has 55000 (huge!), ch4..ch6 have 40000, rest 30000.
    let mut pool: Vec<Vec<ScoredCandidate>> = vec![Vec::new(), Vec::new(), Vec::new()];
    for c in 0..12usize {
        for v in 0..4usize {
            let idx = c * 4 + v;
            let s0 = if c == 0 { 42000 - v as i32 * 50 } else if c <= 5 { 41500 - (c as i32) * 80 - v as i32 * 20 } else { 35000 - (c as i32) * 50 - v as i32 * 10 };
            let s1 = if c == 0 { 30000 - v as i32 * 50 } else if c <= 3 { 40000 - (c as i32) * 80 - v as i32 * 20 } else { 35000 - (c as i32) * 50 - v as i32 * 10 };
            let s2 = if c == 0 { 55000 - v as i32 * 50 } else if (4..=6).contains(&c) { 40000 - (c as i32) * 80 - v as i32 * 20 } else { 30000 - (c as i32) * 50 - v as i32 * 10 };
            pool[0].push(make_cand(idx, s0, if c == 0 { 95000 } else { s0 + 15000 }));
            pool[1].push(make_cand(idx, s1, s1 + 15000));
            pool[2].push(make_cand(idx, s2, if c == 0 { 95000 } else { s2 + 15000 }));
        }
    }
    for list in &mut pool {
        list.sort_unstable_by(|a, b| b.mean.total_cmp(&a.mean).then_with(|| a.pair.cmp(&b.pair)));
    }
    let ctx = Context {
        master: Arc::clone(&master),
        ai: NativeAuto::load(&master).unwrap(),
        start: Instant::now(),
        deadline: Instant::now() + Duration::from_secs(10),
        cancelled: &|| false,
    };
    let boards = assign_season_score(&ctx, &inv, &stages, &pool, 32, 200).unwrap();
    let best = boards.first().expect("expected valid formation");
    // ch0 MUST be assigned to Stage 2 (55000 vs 40000 = +15k gain!), NOT greedily trapped on Stage 0!
    let s2_chars: HashSet<usize> = best[2].iter().flatten().map(|p| inv.char_ids[p.main]).collect();
    let ch0_id = inv.char_ids[0];
    assert!(
        s2_chars.contains(&ch0_id),
        "B&B missed global optimum! Expected ch0 on Stage 2, got board={best:?}"
    );
}

#[test]
fn out_of_order_stages_and_conversions_match_engine_contest_simulate() {
    let master = scoring_master("test-v1");
    // Deliberately scramble stage order in rules ([3, 1, 2]), own ([2, 3, 1]), and rival ([1, 3, 2])!
    let st1 = make_stage(1, "Plan1", 1, 900, 200, 200);
    let st2 = make_stage(2, "Common", 1, 200, 900, 200);
    let st3 = make_stage(3, "Plan2", 1, 200, 200, 900);
    let rules = make_rules(vec![st3.clone(), st1.clone(), st2.clone()]);

    // Include conversion (`old_conv` removed) and `noDeckDuplication` upgrade collision
    // (`strong` +0 on main vs `strong` +1 on sub -> must keep +1!).
    let mut strong_plus = make_card("strong");
    strong_plus.form.upgrade_count = 1;
    let a_main = make_mem("a_main", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1100, 600, 600, &["strong", "old_conv"]);
    let mut a_sub = make_mem("a_sub", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1200, 600, 600, &["weak"]);
    a_sub.cards.push(strong_plus);
    let b_main = make_mem("b_main", "b", "idol-b1", "Plan1", "ExamLessonBuff", 600, 1200, 600, &["mega"]);
    let c_main = make_mem("c_main", "c", "idol-c1", "Plan2", "ExamReview", 600, 600, 1200, &["mega"]);
    let a_weak = make_mem("a_weak", "a", "idol-a1", "Plan1", "ExamLessonBuff", 600, 600, 600, &["weak"]);

    let conversions = vec![PvpConversion {
        before_produce_card_id: "old_conv".into(),
        after_produce_card_id: "strong".into(),
    }];
    let c1 = Curve::new(&st1, 200).unwrap();
    let c2 = Curve::new(&st2, 200).unwrap();
    let c3 = Curve::new(&st3, 200).unwrap();
    let own_s1 = assemble_slot(&master, &c1, &conversions, &a_weak, None, "ExamLessonBuff", Some(1800)).unwrap().unwrap();
    let own_s2 = assemble_slot(&master, &c2, &conversions, &b_main, None, "ExamLessonBuff", Some(2400)).unwrap().unwrap();
    let own_s3 = assemble_slot(&master, &c3, &conversions, &c_main, None, "ExamReview", Some(2400)).unwrap().unwrap();

    let mk_rival = |cv: &Curve, m: &PvpMemory, eff: &str| {
        let mut sl = assemble_slot(&master, cv, &[], m, None, eff, Some(2200)).unwrap().unwrap();
        sl.conversions = Some(vec![]);
        sl
    };
    let r1 = make_mem("r1", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1050, 600, 600, &["strong", "weak"]);
    let r2 = make_mem("r2", "b", "idol-b1", "Plan1", "ExamLessonBuff", 600, 1050, 600, &["strong", "weak"]);
    let r3 = make_mem("r3", "c", "idol-c1", "Plan2", "ExamReview", 600, 600, 1050, &["strong", "weak"]);

    let snapshot = PvpSnapshot {
        rules: Some(rules.clone()),
        own: Some(PvpUnit {
            power: 6600,
            conversions: conversions.clone(),
            teams: vec![
                PvpTeam { stage: 2, slots: vec![Some(own_s2.clone())] },
                PvpTeam { stage: 3, slots: vec![Some(own_s3.clone())] },
                PvpTeam { stage: 1, slots: vec![Some(own_s1)] },
            ],
            memories: vec![a_weak, a_main.clone(), a_sub.clone(), b_main, c_main],
            allow_same_character: false,
            support_bonus_permyriad: Some(200),
        }),
        rivals: vec![PvpRival {
            slot: "high".into(),
            name: "ScrambledRival".into(),
            power: 6600,
            earned_rate: Some(120),
            is_npc: Some(false),
            teams: Some(vec![
                PvpTeam { stage: 1, slots: vec![Some(mk_rival(&c1, &r1, "ExamLessonBuff"))] },
                PvpTeam { stage: 3, slots: vec![Some(mk_rival(&c3, &r3, "ExamReview"))] },
                PvpTeam { stage: 2, slots: vec![Some(mk_rival(&c2, &r2, "ExamLessonBuff"))] },
            ]),
        }],
        battle: None,
    };

    let seed = 777;
    let samples = 16;
    let sim_base = engine_contest::run(
        Arc::clone(&master),
        engine_contest::Input::new(json!({
            "mode": "simulate", "seed": seed, "samples": samples, "threads": 2, "snapshot": &snapshot
        })).unwrap(),
        &|| false,
    ).unwrap();

    let opt_out = run_with_master(
        Arc::clone(&master),
        OptimizeRequest {
            snapshot: snapshot.clone(),
            objective: "season_score".into(),
            rival: None,
            seed,
            samples,
            threads: 2,
            budget_ms: 30_000,
            pair_limit: 24,
            pair_strategies: vec![PairStrategy {
                main_memory_id: "a_main".into(),
                sub_memory_id: Some("a_sub".into()),
                exam_effect_type: "ExamLessonBuff".into(),
                power: Some(2900),
            }],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    ).unwrap();

    // 1. Baseline parity against engine-contest simulate on scrambled stages.
    assert_eq!(opt_out["rivals"][0]["baselineWins"], sim_base["rivals"][0]["wins"]);
    assert_eq!(opt_out["rivals"][0]["baselineWinRate"], sim_base["rivals"][0]["winRate"]);
    // 2. Optimizer must discover (a_main, a_sub) on Stage 1 (which gets strong+1 via noDeckDuplication and strips old_conv!).
    assert_eq!(opt_out["recommended"]["stages"][0]["stage"], 1);
    assert_eq!(opt_out["recommended"]["stages"][0]["slots"][0]["main"]["memoryId"], "a_main");
    assert_eq!(opt_out["recommended"]["stages"][0]["slots"][0]["sub"]["memoryId"], "a_sub");

    // 3. Cross-check recommended formation bit-for-bit against engine-contest simulate!
    let rec_s1 = assemble_slot(&master, &c1, &conversions, &a_main, Some(&a_sub), "ExamLessonBuff", Some(2900)).unwrap().unwrap();
    assert!(rec_s1.memory_cards.iter().all(|c| c.id != "old_conv"));
    assert!(rec_s1.memory_cards.iter().any(|c| c.id == "strong" && c.upgrade_count == 1));
    let mut rec_snap = snapshot;
    rec_snap.own.as_mut().unwrap().teams = vec![
        PvpTeam { stage: 2, slots: vec![Some(own_s2)] },
        PvpTeam { stage: 3, slots: vec![Some(own_s3)] },
        PvpTeam { stage: 1, slots: vec![Some(rec_s1)] },
    ];
    let sim_rec = engine_contest::run(
        master,
        engine_contest::Input::new(json!({
            "mode": "simulate", "seed": seed, "samples": samples, "threads": 2, "snapshot": &rec_snap
        })).unwrap(),
        &|| false,
    ).unwrap();
    assert_eq!(opt_out["rivals"][0]["recommendedWins"], sim_rec["rivals"][0]["wins"]);
    assert_eq!(opt_out["rivals"][0]["recommendedWinRate"], sim_rec["rivals"][0]["winRate"]);
}

#[test]
fn validate_rival_teams_rejects_overflow_slots_and_invalid_rival_metadata() {
    let master = scoring_master("test-v1");
    let rules = make_rules(vec![
        make_stage(1, "Plan1", 3, 1000, 100, 100),
        make_stage(2, "Common", 3, 1000, 100, 100),
        make_stage(3, "Plan2", 3, 1000, 100, 100),
    ]);
    let stages = ordered_stages(&rules).unwrap();
    let curves: Vec<_> = stages.iter().map(|s| Curve::new(s, 0).unwrap()).collect();
    let mk_rival_slot = |s: usize, id: &str, ch: &str, idol: &str, plan: &str| {
        let mem = make_mem(id, ch, idol, plan, "ExamLessonBuff", 900, 600, 600, &["strong"]);
        let mut slot = assemble_slot(&master, &curves[s], &[], &mem, None, "ExamLessonBuff", None)
            .unwrap()
            .unwrap();
        slot.conversions = Some(vec![]);
        slot
    };

    // 1. Valid baseline rival (including same character across different stages with distinct idol cards & empty memory_id).
    let base_teams = vec![
        PvpTeam { stage: 1, slots: vec![Some(mk_rival_slot(0, "", "a", "idol-a1", "Plan1"))] },
        PvpTeam { stage: 2, slots: vec![Some(mk_rival_slot(1, "", "a", "idol-a2", "Plan1"))] },
        PvpTeam { stage: 3, slots: vec![Some(mk_rival_slot(2, "", "c", "idol-c1", "Plan2"))] },
    ];
    assert!(validate_rival_teams(&stages, &base_teams));

    // 2. Rival with 4 occupied slots (pos >= POSITIONS) must be rejected (previously panicked!).
    let mut overflow_4 = base_teams.clone();
    overflow_4[0].slots = vec![
        Some(mk_rival_slot(0, "", "a", "idol-a1", "Plan1")),
        Some(mk_rival_slot(0, "", "b", "idol-b1", "Plan1")),
        Some(mk_rival_slot(0, "", "d", "idol-d1", "Plan1")),
        Some(mk_rival_slot(0, "", "e", "idol-e1", "Plan1")),
    ];
    assert!(!validate_rival_teams(&stages, &overflow_4));

    // 3. Rival with single occupied slot at index 3 (pos == POSITIONS) must be rejected.
    let mut overflow_sparse = base_teams.clone();
    overflow_sparse[0].slots = vec![
        None,
        None,
        None,
        Some(mk_rival_slot(0, "", "a", "idol-a1", "Plan1")),
    ];
    assert!(!validate_rival_teams(&stages, &overflow_sparse));

    // 4. Empty character_id, empty idol_card_id, invalid plan_type, or wrong stage plan must be rejected.
    let mut bad_char = base_teams.clone();
    bad_char[0].slots[0].as_mut().unwrap().main.character_id.clear();
    assert!(!validate_rival_teams(&stages, &bad_char));

    let mut bad_idol = base_teams.clone();
    bad_idol[0].slots[0].as_mut().unwrap().main.idol_card_id.clear();
    assert!(!validate_rival_teams(&stages, &bad_idol));

    let mut bad_plan = base_teams.clone();
    bad_plan[0].slots[0].as_mut().unwrap().main.plan_type = "Plan9".into();
    assert!(!validate_rival_teams(&stages, &bad_plan));

    let mut wrong_stage_plan = base_teams.clone();
    wrong_stage_plan[0].slots[0].as_mut().unwrap().main.plan_type = "Plan2".into();
    assert!(!validate_rival_teams(&stages, &wrong_stage_plan));

    // 5. Invalid sub metadata or duplicate character on same stage or duplicate main idol across stages must be rejected.
    let mut bad_sub_char = base_teams.clone();
    bad_sub_char[0].slots[0].as_mut().unwrap().sub =
        Some(make_mem("", "b", "idol-b1", "Plan1", "ExamLessonBuff", 700, 600, 600, &["weak"]));
    assert!(!validate_rival_teams(&stages, &bad_sub_char));

    let mut bad_sub_idol = base_teams.clone();
    bad_sub_idol[0].slots[0].as_mut().unwrap().sub =
        Some(make_mem("", "a", "", "Plan1", "ExamLessonBuff", 700, 600, 600, &["weak"]));
    assert!(!validate_rival_teams(&stages, &bad_sub_idol));

    let mut dup_same_stage_char = base_teams.clone();
    dup_same_stage_char[0].slots.push(Some(mk_rival_slot(0, "", "a", "idol-a3", "Plan1")));
    assert!(!validate_rival_teams(&stages, &dup_same_stage_char));

    let mut dup_cross_stage_idol = base_teams.clone();
    dup_cross_stage_idol[1].slots[0].as_mut().unwrap().main.idol_card_id = "idol-a1".into();
    assert!(!validate_rival_teams(&stages, &dup_cross_stage_idol));

    // 6. End-to-end: running optimizer with a 4-slot rival must NOT panic in either objective mode.
    let own_a = make_mem("own_a", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1100, 600, 600, &["mega"]);
    let own_b = make_mem("own_b", "b", "idol-b1", "Plan1", "ExamLessonBuff", 1100, 600, 600, &["mega"]);
    let own_c = make_mem("own_c", "c", "idol-c1", "Plan2", "ExamReview", 1100, 600, 600, &["mega"]);
    let s0 = assemble_slot(&master, &curves[0], &[], &own_a, None, "ExamLessonBuff", None).unwrap().unwrap();
    let s1 = assemble_slot(&master, &curves[1], &[], &own_b, None, "ExamLessonBuff", None).unwrap().unwrap();
    let s2 = assemble_slot(&master, &curves[2], &[], &own_c, None, "ExamReview", None).unwrap().unwrap();
    drop(curves);

    let snap = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 3000,
            conversions: vec![],
            teams: vec![
                PvpTeam { stage: 1, slots: vec![Some(s0)] },
                PvpTeam { stage: 2, slots: vec![Some(s1)] },
                PvpTeam { stage: 3, slots: vec![Some(s2)] },
            ],
            memories: vec![own_a, own_b, own_c],
            allow_same_character: false,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![PvpRival {
            slot: "high".into(),
            name: "Bad4SlotRival".into(),
            power: 9999,
            earned_rate: Some(100),
            is_npc: Some(false),
            teams: Some(overflow_4),
        }],
        battle: None,
    };

    // season_score ignores malformed rival instead of panicking in eval_rival_teams.
    let season_out = run_with_master(
        Arc::clone(&master),
        OptimizeRequest {
            snapshot: snap.clone(),
            objective: "season_score".into(),
            rival: None,
            seed: 1,
            samples: 4,
            threads: 1,
            budget_ms: 15_000,
            pair_limit: 16,
            pair_strategies: vec![],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();
    assert_eq!(season_out["rivals"].as_array().unwrap().len(), 0);

    // rival_win_rate returns a clean error instead of panicking in eval_stage_vs_rival.
    let rival_err = run_with_master(
        master,
        OptimizeRequest {
            snapshot: snap,
            objective: "rival_win_rate".into(),
            rival: Some("high".into()),
            seed: 1,
            samples: 4,
            threads: 1,
            budget_ms: 15_000,
            pair_limit: 16,
            pair_strategies: vec![],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap_err()
    .to_string();
    assert!(rival_err.contains("缺少对手 high 的完整阵容"), "unexpected error: {rival_err}");
}

#[test]
fn rival_win_rate_1_slot_boss_sacrifice_frees_sub_memories_when_resources_not_scarce() {
    let master = scoring_master("test-v1");
    // Grade 7: 3 stages x 3 unlocked slots = 9 slots, allow_same_character = true.
    // We have 6 strong characters (cs0..cs5), EACH with 2 distinct idol-card memories
    // (s{i}_main + s{i}_sub), plus 1 weak throwaway character (w0).
    // Total distinct idols = 13 >= 9 and memories = 13 >= 9 => scarce_resources == false!
    //
    // Stage 1: unbeatable whale boss.
    // Stages 2 & 3: rival teams that BEAT our mains when any main loses its sub memory,
    //               but LOSE decisively when all 6 strong mains equip their sub memories!
    // If Stage 1 fills all 3 slots (e.g. w0 + s0_sub + s1_sub), it steals 2 sub memories
    // from Stages 2 & 3 -> 0-3 or 1-2 LOSS.
    // Sacrificing Stage 1 with ONLY 1 solo slot (w0) frees BOTH sub memories for Stages 2 & 3 -> 2-1 WIN!
    let mk_penalized_stage = |stage: i32| {
        let mut st = make_stage(stage, "Common", 3, 1000, 0, 0);
        st.penalty_min_permil = Some(500);
        st.penalty_max_permil = Some(700);
        st
    };
    let mut rules = make_rules(vec![
        mk_penalized_stage(1),
        mk_penalized_stage(2),
        mk_penalized_stage(3),
    ]);
    // Single common card ensures every 3-card deck deterministically plays a 90-hit card,
    // eliminating draw-order noise so the 1-slot sub-freeing effect is clean 0% -> 100%.
    rules.common_decks[0].cards = vec![make_card("weak")];

    let mut memories = Vec::new();
    let mut pair_strategies = Vec::new();
    let mut strong_plus = make_card("strong");
    strong_plus.form.upgrade_count = 1;
    for i in 0..6 {
        // Main (Vo=850) and Sub (Vo=950) are BOTH below the 1000 Vocal threshold solo (-55% penalty -> ~323/377).
        // Paired `(s{i}_main, Some(s{i}_sub))` hits Vo = 850 + 950/5 = 1040 >= 1000 (NO penalty -> 756)
        // with `mega` deduplicated cleanly via `noDeckDuplication`.
        let main_id = format!("s{i}_main");
        let sub_id = format!("s{i}_sub");
        let mut main_mem = make_mem(
            &main_id,
            &format!("cs{i}"),
            &format!("is{i}_a"),
            "Plan1",
            "ExamLessonBuff",
            850,
            600,
            600,
            &["mega"],
        );
        main_mem.cards.push(strong_plus.clone());
        memories.push(main_mem);
        memories.push(make_mem(
            &sub_id,
            &format!("cs{i}"),
            &format!("is{i}_b"),
            "Plan1",
            "ExamLessonBuff",
            950,
            600,
            600,
            &["mega"],
        ));
        pair_strategies.push(PairStrategy {
            main_memory_id: main_id,
            sub_memory_id: Some(sub_id),
            exam_effect_type: "ExamLessonBuff".into(),
            power: None,
        });
        pair_strategies.push(PairStrategy {
            main_memory_id: format!("s{i}_sub"),
            sub_memory_id: Some(format!("s{i}_main")),
            exam_effect_type: "ExamLessonBuff".into(),
            power: None,
        });
    }
    // Single weak filler character (index 12 in `memories`).
    memories.push(make_mem(
        "w0",
        "cw0",
        "iw0",
        "Plan1",
        "ExamLessonBuff",
        450,
        450,
        450,
        &["weak"],
    ));

    let r_boss = |k: usize| {
        make_mem(
            &format!("rb{k}"),
            &format!("crb{k}"),
            &format!("irb{k}"),
            "Plan1",
            "ExamLessonBuff",
            1500,
            1500,
            1500,
            &["boss_card", "boss_card", "boss_card"],
        )
    };
    // Rival Stages 2 & 3 (Vo=1030, no penalty -> ~2102 total) sit strictly between:
    // - 2 paired + 1 solo (~2040 total) -> 0% win rate!
    // - 3 paired (~2419 total) -> 100% win rate!
    let r_mid = |k: usize| {
        let mut m = make_mem(
            &format!("rm{k}"),
            &format!("crm{k}"),
            &format!("irm{k}"),
            "Plan1",
            "ExamLessonBuff",
            1030,
            600,
            600,
            &["mega"],
        );
        m.cards.push(strong_plus.clone());
        m
    };

    let curves: Vec<_> = rules.stages.iter().map(|s| Curve::new(s, 0).unwrap()).collect();
    let mk_slot = |s: usize, main: &PvpMemory, sub: Option<&PvpMemory>, rival: bool| {
        let mut slot = assemble_slot(&master, &curves[s], &[], main, sub, "ExamLessonBuff", None)
            .unwrap()
            .unwrap();
        if rival {
            slot.conversions = Some(vec![]);
        }
        slot
    };

    // Baseline fills Stage 1 with 3 slots (w0, s0_sub, s3_sub), starving s0_main (Stage 2)
    // and s3_main (Stage 3) of their sub memories!
    let own_teams = vec![
        PvpTeam {
            stage: 1,
            slots: vec![
                Some(mk_slot(0, &memories[12], None, false)), // w0
                Some(mk_slot(0, &memories[1], None, false)),  // s0_sub stolen!
                Some(mk_slot(0, &memories[7], None, false)),  // s3_sub stolen!
            ],
        },
        PvpTeam {
            stage: 2,
            slots: vec![
                Some(mk_slot(1, &memories[0], None, false)),                 // s0_main solo (starved!)
                Some(mk_slot(1, &memories[2], Some(&memories[3]), false)),   // s1 paired
                Some(mk_slot(1, &memories[4], Some(&memories[5]), false)),   // s2 paired
            ],
        },
        PvpTeam {
            stage: 3,
            slots: vec![
                Some(mk_slot(2, &memories[6], None, false)),                 // s3_main solo (starved!)
                Some(mk_slot(2, &memories[8], Some(&memories[9]), false)),   // s4 paired
                Some(mk_slot(2, &memories[10], Some(&memories[11]), false)), // s5 paired
            ],
        },
    ];
    let rival_teams = vec![
        PvpTeam {
            stage: 1,
            slots: vec![
                Some(mk_slot(0, &r_boss(0), None, true)),
                Some(mk_slot(0, &r_boss(1), None, true)),
                Some(mk_slot(0, &r_boss(2), None, true)),
            ],
        },
        PvpTeam {
            stage: 2,
            slots: vec![
                Some(mk_slot(1, &r_mid(0), None, true)),
                Some(mk_slot(1, &r_mid(1), None, true)),
                Some(mk_slot(1, &r_mid(2), None, true)),
            ],
        },
        PvpTeam {
            stage: 3,
            slots: vec![
                Some(mk_slot(2, &r_mid(3), None, true)),
                Some(mk_slot(2, &r_mid(4), None, true)),
                Some(mk_slot(2, &r_mid(5), None, true)),
            ],
        },
    ];
    drop(curves);

    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 5000,
            conversions: vec![],
            teams: own_teams,
            memories,
            allow_same_character: true,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![PvpRival {
            slot: "high".into(),
            name: "SubStarvationBoss".into(),
            power: 9999,
            earned_rate: Some(100),
            is_npc: Some(false),
            teams: Some(rival_teams),
        }],
        battle: None,
    };

    let out = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "rival_win_rate".into(),
            rival: Some("high".into()),
            seed: 31,
            samples: 24,
            threads: 2,
            budget_ms: 30_000,
            pair_limit: 32,
            pair_strategies,
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap();

    let s0_populated = out["recommended"]["stages"][0]["slots"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| !s.is_null())
        .count();
    assert_eq!(
        s0_populated, 1,
        "expected 1-slot sacrifice on Stage 1 boss to free 2 sub memories; winRate={} base={} out={out}",
        out["winRate"], out["baselineWinRate"]
    );
    // All 6 slots on Stages 2 & 3 must now have sub memories equipped!
    for stage_idx in [1usize, 2] {
        let slots = out["recommended"]["stages"][stage_idx]["slots"].as_array().unwrap();
        assert_eq!(slots.len(), 3);
        for slot in slots {
            assert!(
                slot.get("sub").is_some_and(|v| !v.is_null()),
                "expected sub memory freed for stage {}: {slot}",
                stage_idx + 1
            );
        }
    }
    let rec_wr = out["winRate"].as_f64().unwrap();
    let base_wr = out["baselineWinRate"].as_f64().unwrap();
    assert_eq!(out["improved"], true);
    assert!(
        rec_wr > base_wr + 0.25 && rec_wr >= 0.85,
        "expected 1-slot sacrifice freeing sub memories to dramatically raise win rate, got rec={rec_wr} base={base_wr}"
    );
}

#[test]
fn infeasible_empty_baseline_returns_clear_chinese_error() {
    let master = scoring_master("test-v1");
    // 3 stages, allow_same_character = false, empty baseline (after Reset on PvpRateUnitEdit),
    // ONLY 2 distinct characters in inventory => each stage has legal candidates, but NO
    // complete 3-stage cross-stage conflict-free board exists!
    let rules = make_rules(vec![
        make_stage(1, "Common", 1, 1000, 100, 100),
        make_stage(2, "Common", 1, 1000, 100, 100),
        make_stage(3, "Common", 1, 1000, 100, 100),
    ]);
    let a1 = make_mem("a1", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1100, 600, 600, &["mega"]);
    let b1 = make_mem("b1", "b", "idol-b1", "Plan1", "ExamLessonBuff", 1100, 600, 600, &["mega"]);
    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 0,
            conversions: vec![],
            teams: vec![
                PvpTeam { stage: 1, slots: vec![None] },
                PvpTeam { stage: 2, slots: vec![None] },
                PvpTeam { stage: 3, slots: vec![None] },
            ],
            memories: vec![a1, b1],
            allow_same_character: false,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };
    let err = run_with_master(
        master,
        OptimizeRequest {
            snapshot,
            objective: "season_score".into(),
            rival: None,
            seed: 1,
            samples: 4,
            threads: 1,
            budget_ms: 15_000,
            pair_limit: 16,
            pair_strategies: vec![],
            allow_inferred_strategy: false,
        },
        Instant::now(),
        &|| false,
        &|_| {},
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("无法为所有舞台凑出满足跨舞台约束的完整合法编成"),
        "expected clear Chinese infeasibility error, got: {err}"
    );
    assert!(
        !err.contains("empty lineup"),
        "must not leak internal validate_board error, got: {err}"
    );
}

#[test]
fn rival_win_rate_polish_releases_sub_from_winnable_stage_for_outside_top24_candidate() {
    let master = scoring_master("test-v1");
    // Grade 7 (3 stages x 3 slots, allow_same_character = true):
    // - Character `cs0` has 3 distinct idol cards (`s0_v1`, `s0_v2`, `s0_main`) + 1 shared sub (`s0_sub`).
    // - 11 other characters (`c1..c11`) fill out `pool[1]` so `select_diverse_stage_indices(..., 24)`
    //   only picks 2 variants per character (`s0_v1`, `s0_v2`), pushing `(s0_main, Some(s0_sub))`
    //   OUTSIDE top-24 `cands` on Stage 2!
    // - Stage 1 (winnable): `(s0_v1, Some(s0_sub))` scores 1050 and `(s0_v1, None)` scores 980;
    //   with teammates `t1a=1000, t1b=1000`, BOTH beat Rival Stage 1 (`2850`), whereas dropping
    //   the entire slot to `None` drops Stage 1 to `2000` (LOSES!).
    // - Stage 2 (winnable): `(s0_main, Some(s0_sub))` (ranked outside top-24!) scores 1200,
    //   beating Rival Stage 2 (`2850`) alongside `t2a=900, t2b=900` (total 3000 > 2850),
    //   while `(s0_main, None)` and every other free candidate score <= 750 (total <= 2550, LOSES!).
    // - Stage 3: unbeatable whale boss (`9000`).
    // Optimal strategy: strip `s0_sub` from Stage 1 (`(s0_v1, s0_sub) -> (s0_v1, None)`) so Stage 1
    // STILL wins and Stage 2 upgrades to `(s0_main, Some(s0_sub))` -> 0% turns into 100%!
    let rules = make_rules(vec![
        make_stage(1, "Common", 3, 1000, 100, 100),
        make_stage(2, "Common", 3, 1000, 100, 100),
        make_stage(3, "Common", 3, 1000, 100, 100),
    ]);
    let stages = ordered_stages(&rules).unwrap();

    // 0: s0_v1, 1: s0_v2, 2: s0_main, 3: s0_sub (all character cs0, distinct idol cards for mains)
    let mut memories = vec![
        make_mem("s0_v1", "cs0", "is0_1", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
        make_mem("s0_v2", "cs0", "is0_2", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
        make_mem("s0_main", "cs0", "is0_3", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
        make_mem("s0_sub", "cs0", "is0_4", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
    ];
    // 4..=14: 11 other characters (`c1..c11`), each with 2 distinct idol cards (22 memories -> indices 4..26).
    for c in 1..=11 {
        memories.push(make_mem(&format!("c{c}_a"), &format!("ch{c}"), &format!("id{c}_a"), "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]));
        memories.push(make_mem(&format!("c{c}_b"), &format!("ch{c}"), &format!("id{c}_b"), "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]));
    }
    let unit = PvpUnit {
        power: 0,
        conversions: vec![],
        teams: vec![
            PvpTeam { stage: 1, slots: vec![None, None, None] },
            PvpTeam { stage: 2, slots: vec![None, None, None] },
            PvpTeam { stage: 3, slots: vec![None, None, None] },
        ],
        memories,
        allow_same_character: true,
        support_bonus_permyriad: Some(0),
    };
    let inv = IndexedInventory::build(&unit, &stages, &[]).unwrap();
    let n_samples = 16usize;
    let mk = |main: usize, sub: Option<usize>, score: i32| ScoredCandidate {
        pair: Pair { main, sub },
        actor: Actor::default(),
        scores: vec![score; n_samples],
        mean: f64::from(score),
        max_score: score,
    };

    // Stage 0 pool: `(s0_v1, s0_sub)` = 1050, `(s0_v1, None)` = 980, `c1_a` = 1000, `c2_a` = 1000, others weak (500).
    let mut p0 = vec![
        mk(0, Some(3), 1050),
        mk(4, None, 1000),  // c1_a
        mk(6, None, 1000),  // c2_a
        mk(0, None, 980),   // s0_v1 solo (keeps Stage 0 winning while freeing s0_sub!)
        mk(1, None, 600),   // s0_v2
    ];
    for c in 3..=11 {
        p0.push(mk(4 + (c - 1) * 2, None, 500));
    }

    // Stage 1 pool:
    // For cs0, variants 1 & 2 (`s0_v1`, `s0_v2`) appear BEFORE `(s0_main, Some(s0_sub))` in `pool[1]`,
    // AND `s0_v1` is used on Stage 0 while `s0_v2` only scores 740 (still > 720 for `(s0_main, s0_sub)`? No:
    // to put `(s0_main, s0_sub)` OUTSIDE top-24 while being the best legal pick, put `s0_v1` (used on S0) and
    // `(s0_v1, s0_sub)` (used on S0) at higher mean for cs0 so select_diverse_stage_indices picks those 2 for cs0
    // and leaves `(s0_main, Some(s0_sub))` at index >= 24 outside top-24 `cands`!).
    let mut p1 = vec![
        mk(0, Some(3), 1350), // cs0 #1 (idol is0_1, conflicts with S0!)
        mk(1, Some(3), 1320), // cs0 #2 (idol is0_2, conflicts with S2 or lower when paired? Wait: make it conflict with S0 via s0_sub, OR put s0_v2 on S0!)
        mk(2, Some(3), 1250), // cs0 #3 -> OUTSIDE top-24 `cands` (since 12 chars x 2 = 24)!
        mk(2, None, 700),     // s0_main solo (loses!)
        mk(8, None, 900),     // c3_a
        mk(10, None, 900),    // c4_a
    ];
    // Make `s0_v2` ALSO needed on Stage 0 (`p0` has `s0_v2` = 1000 instead of `c2_a`) so `s0_v1` and `s0_v2`
    // can't just be moved to Stage 1; wait — simpler: give `s0_v2` (idol is0_2) TWO pairs `(s0_v1, None)` = 1350
    // and `(s0_v1, s0_sub)` = 1360? No, `select_diverse_stage_indices` interleaves by `idol_card_id`!
    // So cs0's 2 picks in top-24 are its top 2 distinct idol cards: `is0_1` (`s0_v1`) and `is0_2` (`s0_v2`)!
    // Put `s0_v1` on Stage 0 and `s0_v2` on Stage 0 (wait: same char on same stage is forbidden!),
    // OR put `s0_v1` on Stage 0 (slot 0) and give `s0_v2` a pair `(s0_v2, Some(4))`? Can't cross-char sub.
    // Simpler: `s0_v2` only has `(s0_v2, Some(0))` (uses `s0_v1` as sub -> conflicts with Stage 0!),
    // while `s0_v1` conflicts with Stage 0 directly!
    p1[1] = mk(1, Some(0), 1320); // cs0 idol is0_2 paired with s0_v1 -> conflicts with Stage 0!
    for c in 1..=11 {
        let a = 4 + (c - 1) * 2;
        let b = a + 1;
        if c != 3 && c != 4 {
            p1.push(mk(a, None, 720 - (c as i32) * 5));
        }
        p1.push(mk(b, None, 710 - (c as i32) * 5));
    }
    // Stage 2 pool (boss): weak candidates.
    let mut p2 = vec![mk(12, None, 500)];
    for c in 6..=11 {
        p2.push(mk(4 + (c - 1) * 2, None, 480 - (c as i32) * 5));
    }

    let mut pool = vec![p0, p1, p2];
    for list in &mut pool {
        list.sort_unstable_by(|a, b| b.mean.total_cmp(&a.mean).then_with(|| a.pair.cmp(&b.pair)));
    }
    // Confirm `(s0_main, Some(s0_sub))` really is OUTSIDE top-24 `cands` on Stage 1!
    let top24 = select_diverse_stage_indices(&inv, &pool[1], 24);
    assert!(
        !top24.iter().any(|&i| pool[1][i].pair == Pair { main: 2, sub: Some(3) }),
        "test setup error: (s0_main, s0_sub) must be outside top-24 cands"
    );

    // Rival scores (bonus_permil = 0 for crystal-clear arithmetic):
    // Stage 0 rival total = 2900 (Stage 0 with s0_v1+s0_sub = 3050 wins, s0_v1 solo = 2980 wins, 2-slot = 2000 loses!)
    // Stage 1 rival total = 2900 (Stage 1 with (s0_main, s0_sub) + c3_a + c4_a = 3050 wins, any free candidate <= 2520 loses!)
    // Stage 2 rival total = 9000 (unbeatable boss)
    let rival_scores = vec![
        vec![vec![1000; n_samples], vec![950; n_samples], vec![950; n_samples]],
        vec![vec![1000; n_samples], vec![950; n_samples], vec![950; n_samples]],
        vec![vec![3000; n_samples], vec![3000; n_samples], vec![3000; n_samples]],
    ];

    let ctx = Context {
        master: Arc::clone(&master),
        ai: NativeAuto::load(&master).unwrap(),
        start: Instant::now(),
        deadline: Instant::now() + Duration::from_secs(10),
        cancelled: &|| false,
    };
    let boards =
        assign_rival_win_rate(&ctx, &inv, &stages, &pool, &rival_scores, n_samples, 0).unwrap();
    let best = boards.first().expect("expected valid formation");
    assert!(
        best[1].contains(&Some(Pair { main: 2, sub: Some(3) })),
        "expected polish to strip s0_sub from winnable Stage 1 and upgrade Stage 2 to outside-top-24 (s0_main, s0_sub), got {best:?}"
    );
    assert!(
        best[0].contains(&Some(Pair { main: 0, sub: None })),
        "expected Stage 1 to retain s0_v1 solo so Stage 1 still wins, got {best:?}"
    );
}

#[test]
fn rival_win_rate_polish_swaps_1_slot_stage_memory_for_outside_top24_candidate() {
    let master = scoring_master("test-v1");
    // Stage 1 has ONLY 1 unlocked slot (unbeatable boss) and holds `s0_sub` (highest margin on Stage 1),
    // while `w0` sits on the bench. Stage 2 needs `(s0_main, Some(s0_sub))` (ranked outside top-24 `cands`!),
    // and Stage 3 wins. Polish must swap `s0_sub -> w0` on the 1-slot Stage 1 to free `s0_sub` for Stage 2!
    let rules = make_rules(vec![
        make_stage(1, "Common", 1, 1000, 100, 100),
        make_stage(2, "Common", 3, 1000, 100, 100),
        make_stage(3, "Common", 1, 1000, 100, 100),
    ]);
    let stages = ordered_stages(&rules).unwrap();

    // 0: s0_v1, 1: s0_v2, 2: s0_main, 3: s0_sub (char cs0)
    let mut memories = vec![
        make_mem("s0_v1", "cs0", "is0_1", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
        make_mem("s0_v2", "cs0", "is0_2", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
        make_mem("s0_main", "cs0", "is0_3", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
        make_mem("s0_sub", "cs0", "is0_4", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
    ];
    // 4..=25: 11 other characters (`c1..c11`), 2 idols each
    for c in 1..=11 {
        memories.push(make_mem(&format!("c{c}_a"), &format!("ch{c}"), &format!("id{c}_a"), "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]));
        memories.push(make_mem(&format!("c{c}_b"), &format!("ch{c}"), &format!("id{c}_b"), "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]));
    }
    // 26: weak filler w0
    memories.push(make_mem("w0", "cw0", "iw0", "Plan1", "ExamLessonBuff", 400, 400, 400, &["weak"]));

    let unit = PvpUnit {
        power: 0,
        conversions: vec![],
        teams: vec![
            PvpTeam { stage: 1, slots: vec![None] },
            PvpTeam { stage: 2, slots: vec![None, None, None] },
            PvpTeam { stage: 3, slots: vec![None] },
        ],
        memories,
        allow_same_character: true,
        support_bonus_permyriad: Some(0),
    };
    let inv = IndexedInventory::build(&unit, &stages, &[]).unwrap();
    let n_samples = 16usize;
    let mk = |main: usize, sub: Option<usize>, score: i32| ScoredCandidate {
        pair: Pair { main, sub },
        actor: Actor::default(),
        scores: vec![score; n_samples],
        mean: f64::from(score),
        max_score: score,
    };

    // Stage 0 (1-slot boss): `s0_sub` scores highest (900) so join_stage_pools prefers it on margin; `w0` = 400.
    let p0 = vec![mk(3, None, 900), mk(26, None, 400)];
    // Stage 1: `s0_v1` (used on S2!) and `(s0_v2, s0_v1)` (conflicts with S2!) push `(s0_main, s0_sub)` outside top-24!
    let mut p1 = vec![
        mk(0, None, 1350),    // cs0 #1 (conflicts with S2!)
        mk(1, Some(0), 1320), // cs0 #2 (conflicts with S2!)
        mk(2, Some(3), 1250), // cs0 #3 -> OUTSIDE top-24!
        mk(8, None, 900),     // c3_a
        mk(10, None, 900),    // c4_a
    ];
    for c in 1..=11 {
        let a = 4 + (c - 1) * 2;
        let b = a + 1;
        if c != 3 && c != 4 {
            p1.push(mk(a, None, 720 - (c as i32) * 5));
        }
        p1.push(mk(b, None, 710 - (c as i32) * 5));
    }
    // Stage 2 (1-slot winnable): only `s0_v1` (1200) beats rival 1100!
    let p2 = vec![mk(0, None, 1200), mk(26, None, 400)];

    let mut pool = vec![p0, p1, p2];
    for list in &mut pool {
        list.sort_unstable_by(|a, b| b.mean.total_cmp(&a.mean).then_with(|| a.pair.cmp(&b.pair)));
    }
    let top24 = select_diverse_stage_indices(&inv, &pool[1], 24);
    assert!(
        !top24.iter().any(|&i| pool[1][i].pair == Pair { main: 2, sub: Some(3) }),
        "test setup error: (s0_main, s0_sub) must be outside top-24 cands"
    );

    let rival_scores = vec![
        vec![vec![5000; n_samples]],
        vec![vec![1000; n_samples], vec![950; n_samples], vec![950; n_samples]],
        vec![vec![1100; n_samples]],
    ];

    let ctx = Context {
        master: Arc::clone(&master),
        ai: NativeAuto::load(&master).unwrap(),
        start: Instant::now(),
        deadline: Instant::now() + Duration::from_secs(10),
        cancelled: &|| false,
    };
    let boards =
        assign_rival_win_rate(&ctx, &inv, &stages, &pool, &rival_scores, n_samples, 0).unwrap();
    let best = boards.first().expect("expected valid formation");
    assert!(
        best[1].contains(&Some(Pair { main: 2, sub: Some(3) })),
        "expected polish to swap s0_sub -> w0 on 1-slot Stage 1 and upgrade Stage 2 to (s0_main, s0_sub), got {best:?}"
    );
    assert_eq!(best[0][0], Some(Pair { main: 26, sub: None }));
}

#[test]
fn rival_win_rate_2_slot_stage_frees_sub_memory_when_resources_not_scarce() {
    let master = scoring_master("test-v1");
    // Grade 7 (3 stages x 3 slots = 9 unlocked slots, allow_same_character = true):
    // Inventory has 9 distinct idols & 9 memories => scarce_resources == false!
    // - Stage 1: 2 medium-strong slots `[m0, m1]` (total 2000) BEAT rival 1800; 1 slot loses (1000 < 1800);
    //            adding a 3rd slot MUST steal a sub memory from Stage 2!
    // - Stage 2: 3 paired slots `[s0+s0_sub, s1+s1_sub, s2+s2_sub]` (total 3000) BEAT rival 2800;
    //            losing ANY sub drops total to 2500 (LOSES!).
    // - Stage 3: unbeatable whale boss (9000), takes 1 solo `[w0]`.
    let rules = make_rules(vec![
        make_stage(1, "Common", 3, 1000, 100, 100),
        make_stage(2, "Common", 3, 1000, 100, 100),
        make_stage(3, "Common", 3, 1000, 100, 100),
    ]);
    let stages = ordered_stages(&rules).unwrap();

    let mut memories = Vec::new();
    for i in 0..3 {
        memories.push(make_mem(&format!("s{i}_main"), &format!("cs{i}"), &format!("is{i}_a"), "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]));
        memories.push(make_mem(&format!("s{i}_sub"), &format!("cs{i}"), &format!("is{i}_b"), "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]));
    }
    // 6: m0, 7: m1, 8: w0 (total 9 distinct idols & memories => scarce_resources == false)
    memories.push(make_mem("m0", "cm0", "im0", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]));
    memories.push(make_mem("m1", "cm1", "im1", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]));
    memories.push(make_mem("w0", "cw0", "iw0", "Plan1", "ExamLessonBuff", 400, 400, 400, &["weak"]));

    let unit = PvpUnit {
        power: 0,
        conversions: vec![],
        teams: vec![
            PvpTeam { stage: 1, slots: vec![None, None, None] },
            PvpTeam { stage: 2, slots: vec![None, None, None] },
            PvpTeam { stage: 3, slots: vec![None, None, None] },
        ],
        memories,
        allow_same_character: true,
        support_bonus_permyriad: Some(0),
    };
    let inv = IndexedInventory::build(&unit, &stages, &[]).unwrap();
    let n_samples = 16usize;
    let mk = |main: usize, sub: Option<usize>, score: i32| ScoredCandidate {
        pair: Pair { main, sub },
        actor: Actor::default(),
        scores: vec![score; n_samples],
        mean: f64::from(score),
        max_score: score,
    };

    let mut pool = vec![Vec::new(), Vec::new(), Vec::new()];
    for (s, p) in pool.iter_mut().enumerate() {
        for i in 0..3 {
            let m = i * 2;
            let sub = m + 1;
            p.push(mk(m, Some(sub), if s == 1 { 1000 } else { 850 }));
            p.push(mk(m, None, 500));
            p.push(mk(sub, None, 500));
        }
        p.push(mk(6, None, if s == 0 { 1000 } else { 550 }));
        p.push(mk(7, None, if s == 0 { 1000 } else { 550 }));
        p.push(mk(8, None, 300));
        p.sort_unstable_by(|a, b| b.mean.total_cmp(&a.mean).then_with(|| a.pair.cmp(&b.pair)));
    }

    let rival_scores = vec![
        vec![vec![600; n_samples], vec![600; n_samples], vec![600; n_samples]],   // 1800
        vec![vec![950; n_samples], vec![950; n_samples], vec![900; n_samples]],   // 2800
        vec![vec![3000; n_samples], vec![3000; n_samples], vec![3000; n_samples]], // 9000
    ];

    let ctx = Context {
        master: Arc::clone(&master),
        ai: NativeAuto::load(&master).unwrap(),
        start: Instant::now(),
        deadline: Instant::now() + Duration::from_secs(10),
        cancelled: &|| false,
    };
    let boards =
        assign_rival_win_rate(&ctx, &inv, &stages, &pool, &rival_scores, n_samples, 0).unwrap();
    let best = boards.first().expect("expected valid formation");
    assert_eq!(
        best[0].iter().flatten().count(),
        2,
        "expected 2-slot winning Stage 1 (freeing sub memories for Stage 2), got {best:?}"
    );
    assert_eq!(best[1].iter().flatten().count(), 3);
    assert!(best[1].iter().flatten().all(|p| p.sub.is_some()));
    assert_eq!(best[2].iter().flatten().count(), 1);
}

#[test]
fn infeasible_empty_baseline_rival_win_rate_and_plan_conflict_return_chinese_error() {
    let master = scoring_master("test-v1");
    // 3 stages (Plan1, Plan1, Plan2), allow_same_character = false, empty baseline:
    // Total distinct characters = 3 (a=Plan1, c=Plan2, d=Plan2) >= total_unlocked (3),
    // so `scarce_resources == false`, YET Stage 1 (Plan1) and Stage 2 (Plan1) cannot both
    // be filled with only 1 Plan1 character!
    let rules = make_rules(vec![
        make_stage(1, "Plan1", 1, 1000, 100, 100),
        make_stage(2, "Plan1", 1, 1000, 100, 100),
        make_stage(3, "Plan2", 1, 100, 100, 1000),
    ]);
    let a1 = make_mem("a1", "a", "idol-a1", "Plan1", "ExamLessonBuff", 1100, 600, 600, &["mega"]);
    let c1 = make_mem("c1", "c", "idol-c1", "Plan2", "ExamReview", 600, 600, 1100, &["mega"]);
    let d1 = make_mem("d1", "d", "idol-d1", "Plan2", "ExamReview", 600, 600, 1050, &["strong"]);
    let curves: Vec<_> = rules.stages.iter().map(|s| Curve::new(s, 0).unwrap()).collect();
    let mk_r = |s: usize, id: &str, ch: &str, idol: &str, plan: &str, eff: &str| {
        let m = make_mem(id, ch, idol, plan, eff, 900, 600, 600, &["strong"]);
        let mut slot = assemble_slot(&master, &curves[s], &[], &m, None, eff, None).unwrap().unwrap();
        slot.conversions = Some(vec![]);
        slot
    };
    let rival_teams = vec![
        PvpTeam { stage: 1, slots: vec![Some(mk_r(0, "", "ra", "ira", "Plan1", "ExamLessonBuff"))] },
        PvpTeam { stage: 2, slots: vec![Some(mk_r(1, "", "rb", "irb", "Plan1", "ExamLessonBuff"))] },
        PvpTeam { stage: 3, slots: vec![Some(mk_r(2, "", "rc", "irc", "Plan2", "ExamReview"))] },
    ];
    drop(curves);

    let snapshot = PvpSnapshot {
        rules: Some(rules),
        own: Some(PvpUnit {
            power: 0,
            conversions: vec![],
            teams: vec![
                PvpTeam { stage: 1, slots: vec![None] },
                PvpTeam { stage: 2, slots: vec![None] },
                PvpTeam { stage: 3, slots: vec![None] },
            ],
            memories: vec![a1, c1, d1],
            allow_same_character: false,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![PvpRival {
            slot: "high".into(),
            name: "PlanConflictRival".into(),
            power: 3000,
            earned_rate: Some(100),
            is_npc: Some(false),
            teams: Some(rival_teams),
        }],
        battle: None,
    };
    for (objective, rival) in [("rival_win_rate", Some("high".into())), ("season_score", None)] {
        let err = run_with_master(
            Arc::clone(&master),
            OptimizeRequest {
                snapshot: snapshot.clone(),
                objective: objective.into(),
                rival,
                seed: 1,
                samples: 4,
                threads: 1,
                budget_ms: 15_000,
                pair_limit: 16,
                pair_strategies: vec![],
                allow_inferred_strategy: false,
            },
            Instant::now(),
            &|| false,
            &|_| {},
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("无法为所有舞台凑出满足跨舞台约束的完整合法编成"),
            "expected clear Chinese error for {objective}, got: {err}"
        );
        assert!(
            !err.contains("empty lineup"),
            "must not leak internal validate_board error for {objective}, got: {err}"
        );
    }
}

#[test]
fn warm_start_season_score_preserves_accepted_slot_swap_when_later_candidate_is_worse() {
    let rules = make_rules(vec![make_stage(1, "Common", 2, 1000, 100, 100)]);
    let stages = ordered_stages(&rules).unwrap();
    let memories = vec![
        make_mem("c0", "ch0", "id0", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
        make_mem("c1", "ch1", "id1", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
        make_mem("c2", "ch2", "id2", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
        make_mem("c3", "ch3", "id3", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["strong"]),
        make_mem("c4", "ch4", "id4", "Plan1", "ExamLessonBuff", 1000, 1000, 1000, &["weak"]),
    ];
    let unit = PvpUnit {
        power: 0,
        conversions: vec![],
        teams: vec![PvpTeam { stage: 1, slots: vec![None, None] }],
        memories,
        allow_same_character: false,
        support_bonus_permyriad: Some(0),
    };
    let inv = IndexedInventory::build(&unit, &stages, &[]).unwrap();

    let mk = |idx: usize, scores: Vec<i32>| {
        let mean = mean_i32(&scores);
        let max_score = scores.iter().copied().max().unwrap();
        ScoredCandidate {
            pair: Pair { main: idx, sub: None },
            actor: Actor::default(),
            scores,
            mean,
            max_score,
        }
    };
    // Descending mean order: c0 (96) == c1 (96) > c2 (95) > c3 (94) > c4 (10).
    // Greedy starts at [c0, c1] (288.0 with bonus_permil = 1000).
    // On slot 0, c2 improves [c0, c1] -> [c2, c1] (366.0), followed by worse c3 (364.0) & c4 (202.0).
    // Slot 0 MUST retain c2 so slot 1 discovers [c2, c3] (378.0 via non-colliding cyclic spikes).
    let pool = vec![vec![
        mk(0, vec![96, 96, 96, 96, 96, 96]),
        mk(1, vec![96, 96, 96, 96, 96, 96]),
        mk(2, vec![0, 570, 0, 0, 0, 0]),
        mk(3, vec![564, 0, 0, 0, 0, 0]),
        mk(4, vec![10, 10, 10, 10, 10, 10]),
    ]];

    let mut top = Vec::new();
    let mut seen = HashSet::new();
    warm_start_season_score(&inv, &stages, &pool, 6, 1000, &mut top, &mut seen);

    let best = top.first().expect("expected warm-start board");
    let picked: HashSet<usize> = best.board[0].iter().flatten().map(|p| p.main).collect();
    assert_eq!(
        picked,
        HashSet::from([2, 3]),
        "warm_start must preserve accepted slot-0 swap (c2) across worse trailing candidates to reach [c2, c3]; got board={:?} score_key={:?}",
        best.board[0],
        best.score_key
    );
    assert_eq!(best.score_key.0, 378_000);
}

#[test]
fn formation_run_mid_simulation_cancellation_returns_pilot_error_cancelled() {
    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let root = TempDir(
        std::env::temp_dir().join(format!("pilot-formation-cancel-{}", uuid::Uuid::new_v4())),
    );
    let dump = crate::master::MasterDump::new(&root.0).unwrap();
    let version = "test-v1";
    let features = "
        Parameter Block Stamina ExamLessonBuff ExamReview ExamCardPlayAggressive
        ExamParameterBuff ExamStaminaConsumptionDown ExamStaminaConsumptionAdd
        ExamBlockAddDown ExamGimmickLessonDebuff ExamGimmickParameterDebuff
        ExamGimmickSleepy ExamGimmickSlump ExamStaminaConsumptionDownFix
        PlayableValueAdd ParameterBuffMultiplePerTurn ParameterBuffOverTurn
        ExamExtraTurn ExamConcentration ExamPreservation ExamFullPower
        ExamFullPowerPointTotal ExamConcentrationCount ExamPreservationCount
        ExamFullPowerCount HoldCount DrawCardCount RemainTurn ExamAntiDebuff
        StanceLock ExamBlockRestriction ExamLessonValueMultiple ExamReviewMultiple
        ExamEnthusiasticAdditive ExamEnthusiasticMultiple ExamFullPowerLessonMultipleAdditive
        ExamConcentrationLessonMultipleAdditive ExamLessonBuffAdditive
        ExamParameterBuffAdditive ExamAggressiveAdditive ExamReviewAdditive
        ExamFullPowerPointAdditive ExamGrowEffectLessonAddAdditive
        ExamLessonValueMultipleDependReviewOrAggressive StanceLockConcentration
        StanceLockFullPower StanceLockPreservation ExamReviewCountAdd
        ExamReviewTurnEndReduceLock ExamParameterBuffTurnEndReduceLock
        ExamBuffConsumptionDown ExamBuffConsumptionAdd ExamMetamorphose";
    let mut eval_rows = Vec::new();
    let mut grow_rows = Vec::new();
    for prof in ["ExamLessonBuff", "ExamParameterBuff", "ExamReview"] {
        for key in features.split_ascii_whitespace() {
            eval_rows.push(json!({
                "type": "AutoPlay",
                "examEffectType": prof,
                "remainingTerm": -1,
                "evaluationType": key,
                "evaluation": (key == "Parameter") as i32
            }));
        }
        grow_rows.push(json!({
            "type": "AutoPlay",
            "examEffectType": prof,
            "remainingTerm": -1,
            "growEffectType": "LessonAdd",
            "evaluation": 0
        }));
    }
    const EXTRA_TABLES: &[&str] = &[
        "ProduceStepAuditionDifficulty",
        "ProduceCustomizeItem",
        "ProduceExamAutoEvaluation",
        "ProduceExamAutoGrowEffectEvaluation",
        "ProduceExamAutoResourceEvaluation",
        "IdolCard",
    ];
    let mut files = Vec::new();
    for &name in engine_core::master_pack::REQUIRED_TABLES
        .iter()
        .chain(EXTRA_TABLES.iter())
    {
        let rows: Vec<Value> = match name {
            "ProduceExamAutoEvaluation" => eval_rows.clone(),
            "ProduceExamAutoResourceEvaluation" => vec![],
            "ProduceExamAutoGrowEffectEvaluation" => grow_rows.clone(),
            "ProduceExamEffect" => vec![
                json!({"id": "weak_hit", "effectType": "ExamLesson", "effectValue1": 10}),
                json!({"id": "strong_hit", "effectType": "ExamLesson", "effectValue1": 45}),
            ],
            "ProduceCard" => vec![
                json!({"id": "plain", "name": "平庸卡", "rarity": "N", "category": "MentalSkill", "playEffects": []}),
                json!({"id": "weak", "name": "基础卡", "rarity": "R", "category": "ActiveSkill", "playEffects": [{"produceExamEffectId": "weak_hit"}]}),
                json!({"id": "strong", "name": "强力卡", "rarity": "Sr", "category": "ActiveSkill", "noDeckDuplication": true, "playEffects": [{"produceExamEffectId": "strong_hit"}]}),
            ],
            "IdolCard" => vec![json!({
                "id": "idol-a1",
                "characterId": "a",
                "name": "A卡1",
                "characterName": "角色A",
                "rarity": "Ssr",
                "planType": "Plan1",
                "examEffectType": "ExamLessonBuff"
            })],
            "ExamSetting" => vec![json!({"id": "normal", "turnStartDistribute": 2})],
            "ProduceCardPool" => vec![json!({"id": "pool", "produceCardRatios": []})],
            "ProduceCardGrowEffect" => {
                vec![json!({"id": "dummy_grow", "effectType": "LessonAdd", "value": 1})]
            }
            _ => vec![json!({"id": name})],
        };
        let table = json!({"table": name, "count": rows.len(), "data": rows});
        std::fs::write(dump.path().join(format!("{name}.json")), table.to_string()).unwrap();
        files.push(json!({"table": name, "rows": rows.len()}));
    }
    let manager = Arc::new(MasterManager::new(root.0.join("rules.gkmp")));
    manager
        .rebuild_from_dump_dir(&dump, &json!({"masterHash": version, "files": files}), version)
        .unwrap();
    let master = manager.contest_master(version).unwrap();

    let rules = make_rules(vec![make_stage(1, "Plan1", 1, 100, 100, 100)]);
    let m1 = make_mem(
        "m1",
        "a",
        "idol-a1",
        "Plan1",
        "ExamLessonBuff",
        1200,
        800,
        700,
        &["strong", "weak"],
    );
    let curve = Curve::new(&rules.stages[0], 0).unwrap();
    let s0 = assemble_slot(&master, &curve, &[], &m1, None, "ExamLessonBuff", None)
        .unwrap()
        .unwrap();
    let actor = prepare_slot_actor(&rules, &rules.stages[0], &s0).unwrap();
    let snapshot: PvpSnapshot = PvpSnapshot {
        rules: Some(rules.clone()),
        own: Some(PvpUnit {
            power: 1000,
            conversions: vec![],
            teams: vec![PvpTeam { stage: 1, slots: vec![Some(s0)] }],
            memories: vec![m1],
            allow_same_character: true,
            support_bonus_permyriad: Some(0),
        }),
        rivals: vec![],
        battle: None,
    };
    let raw_request = json!({
        "snapshot": snapshot,
        "objective": "season_score",
        "seed": 1,
        "samples": 4,
        "threads": 1,
        "budgetMs": 10_000,
        "pairLimit": 8,
    });

    // Allow the 7 pre-search checks (2 in run + 3 in run_with_master + prepare_actor +
    // run_single_exam entry) to pass so cancellation triggers inside `session.search`
    // underneath `sample_actor_serial`.
    let calls = AtomicUsize::new(0);
    let err = run(
        Arc::clone(&manager),
        raw_request,
        &|| calls.fetch_add(1, AtomicOrdering::SeqCst) >= 7,
        &|_| {},
    )
    .unwrap_err();
    assert!(
        matches!(err, PilotError::Cancelled),
        "expected PilotError::Cancelled from mid-simulation cancellation, got: {err:?}"
    );
    assert!(
        calls.load(AtomicOrdering::SeqCst) >= 8,
        "expected cancellation to trigger inside exam simulation, got {} checks",
        calls.load(AtomicOrdering::SeqCst)
    );

    // Also verify `sample_actor_range` preserves `SolveError::Cancelled` without wrapping.
    let range_calls = AtomicUsize::new(0);
    let range_cancel = || range_calls.fetch_add(1, AtomicOrdering::SeqCst) >= 2;
    let ctx = Context {
        master: Arc::clone(&master),
        ai: NativeAuto::load(&master).unwrap(),
        start: Instant::now(),
        deadline: Instant::now() + Duration::from_secs(10),
        cancelled: &range_cancel,
    };
    let range_err =
        sample_actor_range(&ctx, &rules, &rules.stages[0], &actor, 0, 4, |i| i as u32 + 1)
            .unwrap_err();
    assert_eq!(range_err, SolveError::Cancelled);
}

#[test]
fn eval_stage_vs_rival_rejects_sample_count_over_u64_limit() {
    let own = vec![100i32; MAX_RIVAL_SEARCH_SAMPLES + 1];
    let rival = vec![90i32; MAX_RIVAL_SEARCH_SAMPLES + 1];

    let (mask, wins, margin) = eval_stage_vs_rival(
        &[&own[..MAX_RIVAL_SEARCH_SAMPLES]],
        &[&rival[..MAX_RIVAL_SEARCH_SAMPLES]],
        MAX_RIVAL_SEARCH_SAMPLES,
        200,
    )
    .unwrap();
    assert_eq!(mask, u64::MAX);
    assert_eq!(wins, MAX_RIVAL_SEARCH_SAMPLES);
    assert_eq!(margin, (MAX_RIVAL_SEARCH_SAMPLES as i64) * 30);

    let err = eval_stage_vs_rival(
        &[own.as_slice()],
        &[rival.as_slice()],
        MAX_RIVAL_SEARCH_SAMPLES + 1,
        200,
    )
    .unwrap_err();
    assert!(
        err.contains(&MAX_RIVAL_SEARCH_SAMPLES.to_string()),
        "expected bitmask limit error mentioning {MAX_RIVAL_SEARCH_SAMPLES}, got: {err}"
    );
}
