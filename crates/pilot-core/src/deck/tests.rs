use super::*;

#[test]
fn deleted_memory_consumes_its_slot_but_a_shop_copy_does_not() {
    let form =
        |id| json!({"id":id,"upgradeCount":1,"customizeCount":1,"customizeGrowEffectIds":["grow"]});
    let gift = |id, slot, phase| {
        let mut c = form(id);
        c["slot"] = json!(slot);
        c["phase"] = json!(phase);
        c["valid"] = json!(true);
        serde_json::from_value(c).unwrap()
    };
    let physical = |id, origin, number| {
        let mut c = form(id);
        c["number"] = json!(number);
        c["originType"] = json!(origin);
        c["deleted"] = json!(true);
        serde_json::from_value(c).unwrap()
    };
    let held = [
        physical("a", "MemoryAbility", 1),
        physical("b", "StepShop", 2),
    ];
    let pending = || {
        vec![
            gift("a", 1, "EndAuditionMid"),
            gift("b", 2, "EndAuditionMid"),
        ]
    };
    let result = grants(pending(), &held, false, true).unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0]["id"], "b");
    assert_eq!(result[0]["customizeGrowEffectIds"][0], "grow");
    assert!(grants(pending(), &held, false, false).unwrap().is_empty());
    let mut repeated = pending();
    repeated.push(gift("a", 3, "ProduceStart"));
    assert_eq!(grants(repeated, &held, false, true).unwrap().len(), 2);
}

#[test]
fn only_future_days_before_final_are_opportunities_not_every_alternative() {
    let days = serde_json::from_value(json!({"3":["Event|event"], "4":["A|lesson","BSp|lesson"],
        "6":["Shop|shop","Event|outing"], "7":["AuditionMid1|exam"], "8":["AuditionFinal|exam"],
        "9":["Lesson|lesson"]}))
    .unwrap();
    assert!(matches!(
        itinerary(3, &days).unwrap().as_slice(),
        [Day::SpLesson, Day::Shop, Day::Midterm]
    ));
    assert!(itinerary(7, &days).unwrap().is_empty());
    assert!(itinerary(8, &days).is_err());
}

#[test]
fn repeated_memory_slots_are_not_counted_as_two_pending_cards() {
    let raw = json!({"slot":1,"phase":"EndAuditionMid","valid":true,"id":"skill",
        "upgradeCount":1,"customizeCount":0,"customizeGrowEffectIds":[]});
    let memories = serde_json::from_value(json!([raw, raw])).unwrap();
    assert!(grants(memories, &[], false, true)
        .unwrap_err()
        .contains("duplicate memory"));
}

#[test]
fn starter_stripping_matches_scenario_rules() {
    for id in [
        "produce-001",
        "produce-002",
        "produce-003",
        "produce-006",
        "produce-008",
    ] {
        assert!(!scenario_strips_starters(id), "{id} should retain starters");
    }
    for id in ["produce-004", "produce-005", "produce-007"] {
        assert!(scenario_strips_starters(id), "{id} should strip starters");
    }
}

#[test]
fn overlay_deck_index_prefers_uncustomized_and_distinct_copies() {
    let make = |num, id: &str, up, cust| Held {
        number: num,
        origin_type: "StepReward".into(),
        deleted: false,
        form: Form {
            id: id.into(),
            upgrade_count: up,
            customize_count: cust,
            customize_grow_effect_ids: if cust > 0 { vec!["g".into()] } else { vec![] },
        },
    };
    let meta = vec![
        make(1, "card_a", 0, 1),
        make(2, "card_a", 0, 0),
        make(3, "card_a", 0, 0),
    ];
    let mut used = HashSet::new();
    let first = find_deck_index(&meta, "card_a", 0, &used).unwrap();
    assert_eq!(first, 1); // uncustomized #2 preferred over customized #1
    used.insert(first);
    let second = find_deck_index(&meta, "card_a", 0, &used).unwrap();
    assert_eq!(second, 2); // second uncustomized copy #3
    used.insert(second);
    let third = find_deck_index(&meta, "card_a", 0, &used).unwrap();
    assert_eq!(third, 0); // falls back to remaining customized copy #1
}

#[test]
fn reroll_config_forwards_remaining_rerolls_and_disables_at_zero() {
    let rc = build_reroll_config(true, 3, Some(4), true).unwrap();
    assert!(rc.enabled);
    assert_eq!(rc.offer_size, 3);
    assert_eq!(rc.remaining_charges, 4);
    assert_eq!(rc.remaining_rerolls, Some(4));
    assert!(rc.allow_skip);

    assert!(build_reroll_config(true, 3, Some(0), false).is_none());
    assert!(build_reroll_config(false, 3, Some(4), false).is_none());

    let fallback = build_reroll_config(true, 3, None, false).unwrap();
    assert_eq!(fallback.remaining_charges, 1);
    assert_eq!(fallback.remaining_rerolls, None);
}

#[test]
fn dynamic_shop_economics_drops_reserve_and_penalty_on_last_shop() {
    let days: BTreeMap<u32, Vec<String>> = serde_json::from_value(json!({
        "12": ["Shop|shop"],
        "14": ["Customize|customize"],
        "16": ["Shop|shop"],
        "19": ["Shop|shop"],
        "20": ["AuditionFinal|exam"],
        "21": ["Shop|shop"]
    }))
    .unwrap();
    assert_eq!(future_spend_days(12, &days), 3);
    assert_eq!(future_spend_days(16, &days), 1);
    assert_eq!(future_spend_days(19, &days), 0);

    let curve = exam::default_objective("produce-003");
    let (res_last, pen_last) = dynamic_shop_economics(&curve, 400, 40, 0, None, 4000.0);
    assert_eq!(res_last, 0);
    assert_eq!(pen_last, 0.0);

    let (res_mid, pen_mid) = dynamic_shop_economics(&curve, 200, 40, 2, None, 4000.0);
    assert_eq!(res_mid, 40);
    assert!((pen_mid - 0.15).abs() < 1e-9);

    let (res_rich, pen_rich) = dynamic_shop_economics(&curve, 450, 40, 2, None, 4000.0);
    assert_eq!(res_rich, 40);
    assert!(pen_rich < pen_mid);

    let (res_one, pen_one) = dynamic_shop_economics(&curve, 360, 40, 1, None, 4000.0);
    assert_eq!(res_one, 20);
    assert!(pen_one < pen_mid);

    // TrimmedMean (produce-007/005) pp_penalty scales gently with projected multiplier
    // and stays well below the legacy flat 10.0/PP so Day-1 S-tier cards aren't rejected.
    let trimmed = exam::default_objective("produce-007");
    let (_, pen_low_mult) = dynamic_shop_economics(&trimmed, 200, 40, 3, None, 2000.0);
    let (_, pen_high_mult) = dynamic_shop_economics(&trimmed, 200, 40, 3, None, 6000.0);
    assert!(pen_low_mult >= 1.5 && pen_low_mult < pen_high_mult);
    assert!(pen_high_mult <= 6.5);
}

#[test]
fn adaptive_min_samples_raises_floor_for_early_high_variance_offers() {
    let early = vec![
        Day::SpLesson,
        Day::Lesson,
        Day::Event,
        Day::SpLesson,
        Day::Shop,
        Day::Midterm,
        Day::SpLesson,
        Day::Lesson,
        Day::SpLesson,
    ];
    assert!(estimated_future_slots(&early) >= 8);
    assert_eq!(adaptive_min_samples(&early), 48);

    let late = vec![Day::SpLesson, Day::Shop, Day::Lesson];
    assert!(estimated_future_slots(&late) < 8);
    assert_eq!(adaptive_min_samples(&late), 24);
    assert_eq!(adaptive_min_samples(&[]), 24);

    let cfg_early = SolveOptions::default().into_config_for_future("produce-007", &early);
    assert_eq!(cfg_early.min_samples, 48);
    let cfg_late = SolveOptions::default().into_config_for_future("produce-007", &late);
    assert_eq!(cfg_late.min_samples, 24);
    let cfg_override = SolveOptions {
        min_samples: Some(12),
        ..Default::default()
    }
    .into_config_for_future("produce-007", &early);
    assert_eq!(cfg_override.min_samples, 12);
}

#[test]
fn interval_customize_entry_does_not_blindly_block_refresh_without_positive_buy() {
    let shop: ShopSnapshot = serde_json::from_value(json!({
        "producePoint": 245,
        "shopKind": "interval",
        "refreshEnabled": true,
        "refreshReady": true,
        "refreshUsesProducePoint": true,
        "refreshPrice": 50,
        "refreshRemainCount": -1,
        "items": [
            {"index": 0, "resourceType": "ProduceCard", "resourceId": "c1", "price": 80},
            {"index": 9, "resourceType": "CardCustomize", "resourceId": "", "price": 0, "remainCount": 2, "canBuy": true}
        ]
    }))
    .unwrap();
    // Interval #9 CardCustomize has 0-PP entry ONLY; actual recipes cost 40-70+ PP.
    // When solver found no positive-EV buy (including customize), refresh is allowed!
    let res_skip = evaluate_shop_refresh(&shop, 0, 0, 0, 4, false);
    assert_eq!(res_skip["recommend"], true);
    assert_eq!(res_skip["reason"], "pre_final_leftover_pp");

    // When solver found a positive-EV buy on the shelf (including a worthwhile customize), buy first.
    let res_buy = evaluate_shop_refresh(&shop, 0, 0, 0, 4, true);
    assert_eq!(res_buy["recommend"], false);
    assert_eq!(res_buy["reason"], "buy_current_shelf_first");

    // Customize PP penalty prices optional interval customizes cleanly against Skip.
    let hif_obj = exam::default_objective("produce-008");
    let pen_skip_final = customize_pp_penalty(&hif_obj, 0, true, None, 3000.0);
    assert!(pen_skip_final > 0.0, "optional interval customize must price recipe PP cost");
    assert_eq!(customize_pp_penalty(&hif_obj, 0, false, None, 3000.0), 0.0);
    assert!((customize_pp_penalty(&hif_obj, 0, true, Some(0.25), 3000.0) - 0.25).abs() < 1e-9);
}

#[test]
fn interval_steps_count_as_shop_and_shop_refresh_evaluates_pre_final_and_caps() {
    let hif_days: BTreeMap<u32, Vec<String>> = serde_json::from_value(json!({
        "6": ["Interval|interval"],
        "7": ["AuditionMid1|exam"],
        "8": ["Interval|interval"],
        "9": ["AuditionFinal|exam"]
    }))
    .unwrap();
    assert!(matches!(
        itinerary(5, &hif_days).unwrap().as_slice(),
        [Day::Shop, Day::Midterm, Day::Shop]
    ));
    assert_eq!(future_spend_days(6, &hif_days), 1);
    assert_eq!(future_spend_days(8, &hif_days), 0);

    let make_shop = |pp: i32, price: i32, enabled: bool| -> ShopSnapshot {
        serde_json::from_value(json!({
            "producePoint": pp,
            "shopKind": "interval",
            "refreshEnabled": enabled,
            "refreshReady": true,
            "refreshUsesProducePoint": true,
            "refreshPrice": price,
            "refreshRemainCount": -1,
            "items": [
                {"index": 0, "resourceType": "ProduceCard", "resourceId": "c1", "price": 80},
                {"index": 1, "resourceType": "ProduceDrink", "resourceId": "d1", "price": 60}
            ]
        }))
        .unwrap()
    };

    // Pre-final shop (future_spend_days == 0): recommends PP refresh when pp - price >= minTarget (60).
    let pre_final = evaluate_shop_refresh(&make_shop(140, 50, true), 0, 0, 0, 4, false);
    assert_eq!(pre_final["recommend"], true);
    assert_eq!(pre_final["reason"], "pre_final_leftover_pp");
    assert_eq!(pre_final["ppAfterRefresh"], 90);

    // Pre-final shop with low PP (100 - 50 = 50 < 60 minTarget): does NOT waste PP refreshing.
    let low_pp = evaluate_shop_refresh(&make_shop(100, 50, true), 0, 0, 0, 4, false);
    assert_eq!(low_pp["recommend"], false);
    assert_eq!(low_pp["reason"], "insufficient_pp_after_refresh");

    // Buy current shelf first if solver found a positive-EV buy.
    let buy_first = evaluate_shop_refresh(&make_shop(250, 50, true), 0, 0, 0, 4, true);
    assert_eq!(buy_first["recommend"], false);
    assert_eq!(buy_first["reason"], "buy_current_shelf_first");

    // Respects hard refresh cap.
    let capped = evaluate_shop_refresh(&make_shop(300, 50, true), 0, 0, 4, 4, false);
    assert_eq!(capped["recommend"], false);
    assert_eq!(capped["reason"], "max_refreshes_reached");

    // Earlier shop (future_spend_days > 0): conserves PP unless abundant surplus & cheap first refresh.
    let early_conserve = evaluate_shop_refresh(&make_shop(180, 50, true), 40, 1, 0, 4, false);
    assert_eq!(early_conserve["recommend"], false);
    assert_eq!(early_conserve["reason"], "conserve_pp_for_future_shops");

    let early_rich = evaluate_shop_refresh(&make_shop(320, 50, true), 40, 1, 0, 4, false);
    assert_eq!(early_rich["recommend"], true);
    assert_eq!(early_rich["reason"], "abundant_pp_cheap_refresh");
}

#[test]
fn unified_shop_drinks_and_multi_card_customize_solve_when_master_present() {
    let paths = [
        std::path::PathBuf::from("data/master.gkmp"),
        std::path::PathBuf::from("../../data/master.gkmp"),
        std::path::PathBuf::from("../gakumas-engine/data/master.gkmp"),
        std::path::PathBuf::from("../../../gakumas-engine/data/master.gkmp"),
    ];
    let Some(path) = paths.into_iter().find(|p| p.exists()) else {
        return;
    };
    let master = Arc::new(Master::open(&path).expect("open master.gkmp"));

    let idol_id = master
        .table("IdolCard")
        .iter()
        .find_map(|row| (tail(s(&row["planType"])) == "Plan1").then(|| s(&row["id"]).to_owned()))
        .expect("Plan1 idol");

    // Pick 2 legal Plan1 cards (at upgradeCount 0 or 1 with legal customize recipes) and 3 real drinks from Master.
    let mut customizable_cards: Vec<(String, u32)> = Vec::new();
    let mut shop_card_id = None;
    for row in master.table("ProduceCard") {
        let base_id = s(&row["id"]);
        if base_id.is_empty() {
            continue;
        }
        let row0 = master.card(base_id, 0);
        if row0.is_null()
            || tail(s(&row0["planType"])) != "Plan1"
            || b(&row0["isRestrict"])
            || b(&row0["isInitialDeckProduceCard"])
            || b(&row0["noDeckDuplication"])
            || tail(s(&row0["category"])) == "Trouble"
        {
            continue;
        }
        let mut found_cust = false;
        if customizable_cards.len() < 2
            && !customizable_cards.iter().any(|(c, _)| c == base_id)
        {
            for up in [1u32, 0u32] {
                let held = Held {
                    number: 1,
                    origin_type: "StepReward".into(),
                    deleted: false,
                    form: Form {
                        id: base_id.to_owned(),
                        upgrade_count: up,
                        customize_count: 0,
                        customize_grow_effect_ids: Vec::new(),
                    },
                };
                if !enumerate_master_customize_options(&master, 0, &held).is_empty() {
                    customizable_cards.push((base_id.to_owned(), up));
                    found_cust = true;
                    break;
                }
            }
        }
        if !found_cust
            && shop_card_id.is_none()
            && !customizable_cards.iter().any(|(c, _)| c == base_id)
        {
            shop_card_id = Some(base_id.to_owned());
        }
        if customizable_cards.len() >= 2 && shop_card_id.is_some() {
            break;
        }
    }
    let shop_card_id = shop_card_id.expect("shop card");
    assert!(customizable_cards.len() >= 2, "need 2 customizable Plan1 cards");

    let mut drinks = Vec::new();
    let mut r_drink = None;
    for row in master.table("ProduceDrink") {
        let id = s(&row["id"]);
        let pt = tail(s(&row["planType"]));
        let rarity = tail(s(&row["rarity"]));
        if id.is_empty()
            || !(pt == "Plan1" || pt == "Common")
            || arr(&row["produceDrinkEffectIds"]).is_empty()
        {
            continue;
        }
        if matches!(rarity, "Sr" | "Ssr") && drinks.len() < 3 && !drinks.iter().any(|d| d == id) {
            drinks.push(id.to_owned());
        } else if rarity == "R" && r_drink.is_none() {
            r_drink = Some(id.to_owned());
        }
        if drinks.len() >= 3 && r_drink.is_some() {
            break;
        }
    }
    assert!(drinks.len() >= 3, "need 3 Plan1/Common SR/SSR drinks");
    let r_drink = r_drink.expect("need 1 Plan1/Common R drink");

    let base_state = |held_drinks: Vec<Value>, is_drink_max: bool| {
        json!({
            "produceId": "produce-008",
            "idolCardId": idol_id,
            "stepNumber": 8,
            "stamina": 30,
            "maxStamina": 36,
            "vocal": 1400,
            "dance": 2200,
            "visual": 1200,
            "vocalLimit": 3000,
            "danceLimit": 3000,
            "visualLimit": 3000,
            "drinkLimit": 3,
            "isDrinkMax": is_drink_max,
            "drinks": held_drinks,
            "deckContext": {
                "cards": [
                    {"number": 10, "originType": "StepReward", "id": customizable_cards[0].0, "upgradeCount": customizable_cards[0].1, "customizeCount": 0, "customizeGrowEffectIds": []},
                    {"number": 20, "originType": "StepReward", "id": customizable_cards[1].0, "upgradeCount": customizable_cards[1].1, "customizeCount": 0, "customizeGrowEffectIds": []}
                ],
                "items": [],
                "supportCards": [],
                "remaining": {"9": ["AuditionFinal|exam"]},
                "errors": [],
                "forecast": {
                    "producerLevel": 60,
                    "excludedCardIds": [],
                    "disabledCardIds": [],
                    "memoryCards": [],
                    "finalExam": {
                        "gimmickId": "",
                        "turn": 10,
                        "vocal": 1,
                        "dance": 3,
                        "visual": 1,
                        "scoreCurve": [
                            {"parameter": 100, "vocal": 2000, "dance": 3500, "visual": 2000},
                            {"parameter": 3000, "vocal": 7500, "dance": 11000, "visual": 7500}
                        ]
                    }
                }
            }
        })
    };

    // 1. Unified Shop Drink + Card + Free 0-PP CardCustomize evaluation (empty drink slot)
    let shop_res = choose_mutation(
        Arc::clone(&master),
        json!({
            "kind": "shop",
            "state": base_state(vec![], false),
            "shop": {
                "producePoint": 220,
                "shopKind": "interval",
                "items": [
                    {"index": 0, "resourceType": "ProduceCard", "resourceId": shop_card_id, "upgradeCount": 0, "price": 70, "canBuy": true},
                    {"index": 4, "resourceType": "ProduceDrink", "resourceId": drinks[0], "price": 60, "canBuy": true},
                    {"index": 5, "resourceType": "ProduceDrink", "resourceId": r_drink, "price": 35, "canBuy": true},
                    {"index": 9, "resourceType": "CardCustomize", "resourceId": "", "price": 0, "remainCount": 2, "canBuy": true}
                ]
            },
            "reservePP": 0,
            "includeServices": true,
            "options": {"maxSamples": 12, "minSamples": 8}
        }),
        Instant::now(),
    )
    .expect("unified shop solve");
    assert_eq!(shop_res["drinksEvaluated"], true);
    let rankings = shop_res["rankings"].as_array().unwrap();
    assert!(rankings.iter().any(|r| r["index"] == 4 && r["resourceType"] == "ProduceDrink"));
    assert!(
        !rankings.iter().any(|r| r["index"] == 5),
        "R-rarity drink must be excluded from shop rankings: {rankings:?}"
    );
    assert!(rankings.iter().any(|r| r["index"] == 9 && r["resourceType"] == "CardCustomize"));

    // 2. Full drink rack (`isDrinkMax = true`): evaluates replacing held drinks via Mutation::Loadout.
    let full_res = choose_mutation(
        Arc::clone(&master),
        json!({
            "kind": "shop",
            "state": base_state(
                vec![
                    json!({"id": drinks[0], "canUse": true}),
                    json!({"id": drinks[1], "canUse": true}),
                    json!({"id": drinks[1], "canUse": true}),
                ],
                true,
            ),
            "shop": {
                "producePoint": 200,
                "shopKind": "shop",
                "items": [
                    {"index": 4, "resourceType": "ProduceDrink", "resourceId": drinks[2], "price": 70, "canBuy": true}
                ]
            },
            "reservePP": 0,
            "includeServices": false,
            "options": {"maxSamples": 12, "minSamples": 8}
        }),
        Instant::now(),
    )
    .expect("full-rack shop drink solve");
    assert_eq!(full_res["drinksEvaluated"], true);
    assert!(full_res["rankings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["index"] == 4 && r["resourceType"] == "ProduceDrink"));

    // 3. Multi-card `kind = "customize"` (`cardNumbers` ranking for `select_card`)
    let cust_res = choose_mutation(
        Arc::clone(&master),
        json!({
            "kind": "customize",
            "state": base_state(vec![], false),
            "cardNumbers": [10, 20],
            "allowSkip": false,
            "options": {"maxSamples": 12, "minSamples": 8}
        }),
        Instant::now(),
    )
    .expect("multi-card customize solve");
    assert_eq!(cust_res["action"], "customize");
    let chosen_num = cust_res["cardNumber"].as_u64().unwrap();
    assert!(chosen_num == 10 || chosen_num == 20);
    let cust_ranks = cust_res["rankings"].as_array().unwrap();
    assert!(cust_ranks.iter().any(|r| r["cardNumber"] == 10));
    assert!(cust_ranks.iter().any(|r| r["cardNumber"] == 20));
    assert!(cust_ranks.iter().all(|r| r["cost"].is_i64()));

    // 4. Interval customize with insufficient PP (`availablePP = 10`, `allowSkip = true`) returns clean Skip!
    let low_pp_cust = choose_mutation(
        Arc::clone(&master),
        json!({
            "kind": "customize",
            "state": base_state(vec![], false),
            "cardNumbers": [10, 20],
            "allowSkip": true,
            "availablePP": 10,
            "options": {"maxSamples": 8, "minSamples": 8}
        }),
        Instant::now(),
    )
    .expect("low-pp customize skip");
    assert_eq!(low_pp_cust["action"], "skip");
    assert_eq!(low_pp_cust["customizeIndex"], -1);

    // 5. Interval shop with PP < 40 excludes #9 CardCustomize (recipes cost >=40 PP even if entry is 0 PP).
    let low_pp_shop = choose_mutation(
        Arc::clone(&master),
        json!({
            "kind": "shop",
            "state": base_state(vec![], false),
            "shop": {
                "producePoint": 30,
                "shopKind": "interval",
                "items": [
                    {"index": 9, "resourceType": "CardCustomize", "resourceId": "", "price": 0, "remainCount": 2, "canBuy": true}
                ]
            },
            "reservePP": 0,
            "includeServices": true,
            "options": {"maxSamples": 8, "minSamples": 8}
        }),
        Instant::now(),
    )
    .expect("low-pp interval shop");
    assert_eq!(low_pp_shop["action"], "skip");
    assert!(low_pp_shop["rankings"].as_array().unwrap().is_empty());
}
