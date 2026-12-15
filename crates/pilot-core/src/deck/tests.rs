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
