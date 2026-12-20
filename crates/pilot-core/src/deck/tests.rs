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
    for id in ["produce-001", "produce-002", "produce-003", "produce-006"] {
        assert!(!scenario_strips_starters(id), "{id} should retain starters");
    }
    for id in ["produce-004", "produce-005", "produce-007", "produce-008"] {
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
    let (res_last, pen_last) = dynamic_shop_economics(&curve, 400, 40, 0, None);
    assert_eq!(res_last, 0);
    assert_eq!(pen_last, 0.0);

    let (res_mid, pen_mid) = dynamic_shop_economics(&curve, 200, 40, 2, None);
    assert_eq!(res_mid, 40);
    assert!((pen_mid - 0.15).abs() < 1e-9);

    let (res_rich, pen_rich) = dynamic_shop_economics(&curve, 450, 40, 2, None);
    assert_eq!(res_rich, 40);
    assert!(pen_rich < pen_mid);

    let (res_one, pen_one) = dynamic_shop_economics(&curve, 360, 40, 1, None);
    assert_eq!(res_one, 20);
    assert!(pen_one < pen_mid);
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
