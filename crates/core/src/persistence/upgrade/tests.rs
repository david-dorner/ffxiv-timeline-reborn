//! Tests for the version-2 to version-3, version-3 to version-4 and version-4 to
//! version-5 upgrades, on hand-written JSON.

use serde_json::{json, Value};

use super::*;

// ─── helpers ────────────────────────────────────────────────────────────────

fn inst(id: &str, type_id: &str, slot: &str, time: f64) -> Value {
    json!({
        "id": id,
        "type_id": type_id,
        "player_slot_id": slot,
        "effect_time": time,
        "target_slot_ids": [],
        "coverage_overrides": [],
    })
}

fn with(mut v: Value, key: &str, value: Value) -> Value {
    v[key] = value;
    v
}

fn file(pre_pull: f64, instances: Vec<Value>) -> Value {
    json!({
        "schema_version": 2,
        "kind": "timeline",
        "metadata": {"pre_pull_duration_sec": pre_pull},
        "mitigation_instances": instances,
    })
}

fn run(pre_pull: f64, instances: Vec<Value>) -> (Vec<Value>, UpgradeSummary) {
    let mut f = file(pre_pull, instances);
    let summary = upgrade_v2_to_v3(&mut f);
    assert_eq!(f["schema_version"], 3);
    let list = f["mitigation_instances"].as_array().expect("array").clone();
    (list, summary)
}

fn find<'a>(list: &'a [Value], id: &str) -> &'a Value {
    list.iter()
        .find(|v| v["id"] == id)
        .unwrap_or_else(|| panic!("no instance {id}"))
}

fn ids(list: &[Value]) -> Vec<&str> {
    list.iter().map(|v| v["id"].as_str().expect("id")).collect()
}

fn blank_summary() -> UpgradeSummary {
    UpgradeSummary {
        from_version: 2,
        ..UpgradeSummary::default()
    }
}

// ─── envelope ───────────────────────────────────────────────────────────────

#[test]
fn the_version_becomes_3_and_the_summary_names_version_2() {
    let (list, summary) = run(0.0, vec![]);
    assert!(list.is_empty());
    assert_eq!(summary, blank_summary());
    assert!(summary.upgraded());
}

#[test]
fn a_summary_of_nothing_upgraded_names_the_current_version() {
    let none = UpgradeSummary::default();
    assert_eq!(none.from_version, 5);
    assert!(!none.upgraded());
}

#[test]
fn the_version_3_step_changes_only_the_version() {
    let mut f = file(5.0, vec![inst("m", "sch.adloquium", "s", 1.0)]);
    f["schema_version"] = json!(3);
    let mut want = f.clone();
    want["schema_version"] = json!(4);
    upgrade_v3_to_v4(&mut f);
    assert_eq!(f, want);
    let mut not_an_object = json!([1, 2]);
    upgrade_v3_to_v4(&mut not_an_object);
    assert_eq!(not_an_object, json!([1, 2]));
}

#[test]
fn the_version_4_step_changes_only_the_version() {
    let mut f = file(5.0, vec![inst("m", "sch.adloquium", "s", 1.0)]);
    f["schema_version"] = json!(4);
    let mut want = f.clone();
    want["schema_version"] = json!(5);
    upgrade_v4_to_v5(&mut f);
    assert_eq!(f, want);
    let mut not_an_object = json!([1, 2]);
    upgrade_v4_to_v5(&mut not_an_object);
    assert_eq!(not_an_object, json!([1, 2]));
}

#[test]
fn a_file_without_instances_or_metadata_is_tolerated() {
    let mut f = json!({"schema_version": 2, "kind": "timeline"});
    assert_eq!(upgrade_v2_to_v3(&mut f), blank_summary());
    assert_eq!(f["schema_version"], 3);
    let mut not_an_object = json!([1, 2]);
    assert_eq!(upgrade_v2_to_v3(&mut not_an_object), blank_summary());
    let mut bad_list = json!({"schema_version": 2, "mitigation_instances": 7});
    assert_eq!(upgrade_v2_to_v3(&mut bad_list), blank_summary());
    assert_eq!(bad_list["mitigation_instances"], 7);
}

#[test]
fn malformed_elements_are_left_for_the_validator() {
    let odd = vec![
        json!("text"),
        json!(null),
        json!({"type_id": "dnc.improvised_finish"}),
        json!({"id": "x", "type_id": "sch.accession"}),
    ];
    let (list, summary) = run(0.0, odd);
    assert_eq!(list[0], "text");
    assert!(list[1].is_null());
    // The finish cannot be read, so it gets no parent.
    assert_eq!(list.len(), 4);
    assert_eq!(summary.improvisations_added, 0);
    // The accession is still converted.
    assert_eq!(list[3]["type_id"], "sch.concitation");
}

// ─── step 1: ranks ──────────────────────────────────────────────────────────

#[test]
fn rank_is_dropped_from_every_instance() {
    let (list, _) = run(
        0.0,
        vec![
            with(inst("a", "drk.rampart", "s0", 1.0), "rank", json!(2)),
            with(inst("b", "drk.rampart", "s0", 5.0), "rank", json!("junk")),
        ],
    );
    assert!(list.iter().all(|v| v.get("rank").is_none()));
}

#[test]
fn an_unreadable_or_out_of_range_rank_is_tolerated() {
    // Garbage counts as rank 0; anything above the old maximum counts as 4.
    let finish = |rank: Value| {
        let f = with(inst("f", "dnc.improvised_finish", "s0", 60.0), "rank", rank);
        let (list, _) = run(0.0, vec![f]);
        find(&list, "f-improvisation")["effect_time"]
            .as_f64()
            .expect("time")
    };
    assert_eq!(finish(json!("junk")), 59.0);
    assert_eq!(finish(json!(-3)), 59.0);
    assert_eq!(finish(json!(9)), 48.0);
    assert_eq!(finish(json!(2.9)), 54.0);
}

// ─── step 2: Seraphism casts ────────────────────────────────────────────────

#[test]
fn accession_and_manifestation_become_plain_gcd_casts_without_a_parent() {
    let seraphism = inst("sp", "sch.seraphism", "s0", 10.0);
    let manifestation = with(
        with(
            with(
                inst("m", "sch.manifestation", "s0", 12.0),
                "parent_instance_id",
                json!("sp"),
            ),
            "charge_row",
            json!(0),
        ),
        "target_slot_ids",
        json!(["d1"]),
    );
    let accession = with(
        with(
            inst("a", "sch.accession", "s0", 14.0),
            "parent_instance_id",
            json!("sp"),
        ),
        "charge_row",
        json!(0),
    );
    let (list, summary) = run(0.0, vec![seraphism.clone(), manifestation, accession]);
    assert_eq!(list[0], seraphism);
    let m = find(&list, "m");
    assert_eq!(m["type_id"], "sch.adloquium");
    assert_eq!(m["target_slot_ids"], json!(["d1"]));
    let a = find(&list, "a");
    assert_eq!(a["type_id"], "sch.concitation");
    for v in [m, a] {
        assert!(v.get("parent_instance_id").is_none() && v.get("charge_row").is_none());
        assert_eq!(v["player_slot_id"], "s0");
    }
    assert_eq!(summary.duplicates_dropped, 0);
    assert_eq!(summary.gcd_overlaps, 0);
}

// ─── step 3: Neutral Sect casts ─────────────────────────────────────────────

#[test]
fn neutral_sect_casts_keep_their_type_and_lose_the_parent() {
    let mk = |id: &str, ty: &str, t: f64| {
        with(
            with(inst(id, ty, "s0", t), "parent_instance_id", json!("ns")),
            "charge_row",
            json!(1),
        )
    };
    let (list, _) = run(
        0.0,
        vec![
            inst("ns", "ast.neutral_sect", "s0", 10.0),
            mk("b", "ast.aspected_benefic", 12.0),
            mk("h", "ast.helios_conjunction", 20.0),
            with(
                inst("sun", "ast.sun_sign", "s0", 30.0),
                "parent_instance_id",
                json!("ns"),
            ),
        ],
    );
    for id in ["b", "h"] {
        let v = find(&list, id);
        assert!(v.get("parent_instance_id").is_none() && v.get("charge_row").is_none());
    }
    assert_eq!(find(&list, "b")["type_id"], "ast.aspected_benefic");
    assert_eq!(find(&list, "h")["type_id"], "ast.helios_conjunction");
    // Sun Sign stays a child.
    assert_eq!(find(&list, "sun")["parent_instance_id"], "ns");
}

// ─── step 4: Improvised Finish ──────────────────────────────────────────────

fn ranked_finish(id: &str, slot: &str, time: f64, rank: u32) -> Value {
    with(
        with(
            inst(id, "dnc.improvised_finish", slot, time),
            "rank",
            json!(rank),
        ),
        "charge_row",
        json!(0),
    )
}

#[test]
fn a_ranked_finish_gets_an_improvisation_parent_three_seconds_per_rank_earlier() {
    let (list, summary) = run(0.0, vec![ranked_finish("f", "s1", 60.0, 3)]);
    assert_eq!(ids(&list), ["f-improvisation", "f"]);
    let parent = &list[0];
    assert_eq!(
        *parent,
        json!({
            "id": "f-improvisation",
            "type_id": "dnc.improvisation",
            "player_slot_id": "s1",
            "effect_time": 51.0,
            "target_slot_ids": [],
            "coverage_overrides": [],
        })
    );
    let finish = &list[1];
    assert_eq!(finish["parent_instance_id"], "f-improvisation");
    assert!(finish.get("charge_row").is_none() && finish.get("rank").is_none());
    assert_eq!(finish["effect_time"], 60.0);
    assert_eq!(
        summary,
        UpgradeSummary {
            improvisations_added: 1,
            ..blank_summary()
        }
    );
}

#[test]
fn rank_zero_puts_the_parent_one_second_earlier() {
    let (list, summary) = run(0.0, vec![ranked_finish("f", "s1", 60.0, 0)]);
    assert_eq!(find(&list, "f-improvisation")["effect_time"], 59.0);
    assert_eq!(summary.finish_ranks_reduced, 0);
}

#[test]
fn a_finish_without_a_rank_counts_as_rank_zero() {
    let f = inst("f", "dnc.improvised_finish", "s1", 40.0);
    let (list, _) = run(0.0, vec![f]);
    assert_eq!(find(&list, "f-improvisation")["effect_time"], 39.0);
}

#[test]
fn the_start_of_the_timeline_limits_the_parent_and_the_rank_is_reduced() {
    // No pre-pull, rank 4 at 4: the parent is clamped to 0, floor(4 / 3) = 1 stack.
    let (list, summary) = run(0.0, vec![ranked_finish("f", "s1", 4.0, 4)]);
    assert_eq!(find(&list, "f-improvisation")["effect_time"], 0.0);
    assert_eq!(summary.finish_ranks_reduced, 1);
    // With a 15 s pre-pull the full 12 s fit: -8.
    let (list, summary) = run(15.0, vec![ranked_finish("f", "s1", 4.0, 4)]);
    assert_eq!(find(&list, "f-improvisation")["effect_time"], -8.0);
    assert_eq!(summary.finish_ranks_reduced, 0);
    // The pre-pull is bounded like the validator bounds it.
    let (list, _) = run(99.0, vec![ranked_finish("f", "s1", 0.0, 4)]);
    assert_eq!(find(&list, "f-improvisation")["effect_time"], -12.0);
}

#[test]
fn a_finish_at_the_start_with_rank_zero_is_not_reduced() {
    let (list, summary) = run(0.0, vec![ranked_finish("f", "s1", 0.0, 0)]);
    assert_eq!(find(&list, "f-improvisation")["effect_time"], 0.0);
    assert_eq!(summary.finish_ranks_reduced, 0);
}

#[test]
fn a_full_instance_list_gets_no_parent() {
    let filler = |n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| inst(&format!("r{i}"), "drk.rampart", "s0", i as f64 * 0.01))
            .collect()
    };
    // One place short of the cap: the parent fits.
    let mut room = filler(MAX_MITIGATION_INSTANCES - 2);
    room.push(ranked_finish("f", "s1", 60.0, 3));
    let (list, summary) = run(0.0, room);
    assert_eq!(list.len(), MAX_MITIGATION_INSTANCES);
    assert_eq!(summary.improvisations_added, 1);
    // At the cap: the finish is left without a parent.
    let mut full = filler(MAX_MITIGATION_INSTANCES - 1);
    full.push(ranked_finish("f", "s1", 60.0, 3));
    let (list, summary) = run(0.0, full);
    assert_eq!(list.len(), MAX_MITIGATION_INSTANCES);
    assert_eq!(summary.improvisations_added, 0);
    assert_eq!(summary.improvisations_skipped, 1);
    let finish = find(&list, "f");
    assert!(finish.get("parent_instance_id").is_none() && finish.get("charge_row").is_none());
}

#[test]
fn two_finishes_that_resolve_to_the_same_parent_share_it() {
    // 60 - 9 and 57 - 6 are both 51.
    let (list, summary) = run(
        0.0,
        vec![
            ranked_finish("f1", "s1", 60.0, 3),
            ranked_finish("f2", "s1", 57.0, 2),
            // Another slot does not share.
            ranked_finish("f3", "s2", 60.0, 3),
        ],
    );
    assert_eq!(
        ids(&list),
        ["f1-improvisation", "f1", "f2", "f3-improvisation", "f3"]
    );
    assert_eq!(find(&list, "f2")["parent_instance_id"], "f1-improvisation");
    assert_eq!(summary.improvisations_added, 2);
}

// ─── steps 5 to 7: targets ──────────────────────────────────────────────────

fn deployment(time: f64) -> Value {
    inst("dt", "sch.deployment_tactics", "s0", time)
}

fn deployment_target(list: &[Value]) -> Value {
    find(list, "dt")["target_slot_ids"].clone()
}

fn adloquium_on(id: &str, ty: &str, slot: &str, time: f64, target: &str) -> Value {
    with(inst(id, ty, slot, time), "target_slot_ids", json!([target]))
}

#[test]
fn deployment_tactics_takes_the_target_of_the_adloquium_before_it() {
    let (list, summary) = run(
        0.0,
        vec![
            adloquium_on("a", "sch.adloquium", "s0", 10.0, "d1"),
            deployment(14.0),
        ],
    );
    assert_eq!(deployment_target(&list), json!(["d1"]));
    assert_eq!(summary.targets_guessed, 1);
}

#[test]
fn a_converted_manifestation_counts_as_an_adloquium() {
    let (list, _) = run(
        0.0,
        vec![
            adloquium_on("m", "sch.manifestation", "s0", 10.0, "d2"),
            deployment(14.0),
        ],
    );
    assert_eq!(deployment_target(&list), json!(["d2"]));
}

#[test]
fn deployment_tactics_uses_the_latest_adloquium_within_thirty_seconds_of_the_same_slot() {
    let (list, summary) = run(
        0.0,
        vec![
            adloquium_on("a1", "sch.adloquium", "s0", 5.0, "d1"),
            adloquium_on("a2", "sch.adloquium", "s0", 20.0, "d2"),
            // The same slot, but after the Deployment: not before it.
            adloquium_on("a3", "sch.adloquium", "s0", 40.0, "d3"),
            // Another Scholar.
            adloquium_on("a4", "sch.adloquium", "s5", 30.0, "d4"),
            deployment(35.0),
        ],
    );
    assert_eq!(deployment_target(&list), json!(["d2"]));
    assert_eq!(summary.targets_guessed, 1);
    // Exactly thirty seconds is in reach; one hundredth more is not.
    let far = |dt: f64| {
        let (list, _) = run(
            0.0,
            vec![
                adloquium_on("a", "sch.adloquium", "s0", 10.0, "d1"),
                deployment(dt),
            ],
        );
        deployment_target(&list)
    };
    assert_eq!(far(40.0), json!(["d1"]));
    assert_eq!(far(40.01), json!([]));
}

#[test]
fn deployment_tactics_without_a_recent_adloquium_keeps_an_empty_target() {
    let (list, summary) = run(
        0.0,
        vec![
            adloquium_on("a", "sch.adloquium", "s0", 100.0, "d1"),
            deployment(14.0),
        ],
    );
    assert_eq!(deployment_target(&list), json!([]));
    assert_eq!(summary.targets_guessed, 0);
    // An Adloquium that has no target gives none either.
    let (list, summary) = run(
        0.0,
        vec![inst("a", "sch.adloquium", "s0", 10.0), deployment(14.0)],
    );
    assert_eq!(deployment_target(&list), json!([]));
    assert_eq!(summary.targets_guessed, 0);
}

#[test]
fn a_deployment_tactics_that_already_has_a_target_is_left_alone() {
    let mine = with(deployment(14.0), "target_slot_ids", json!(["d5"]));
    let (list, summary) = run(
        0.0,
        vec![adloquium_on("a", "sch.adloquium", "s0", 10.0, "d1"), mine],
    );
    assert_eq!(deployment_target(&list), json!(["d5"]));
    assert_eq!(summary.targets_guessed, 0);
}

#[test]
fn aurora_gets_its_caster_as_target_and_keeps_a_target_it_has() {
    let (list, _) = run(
        0.0,
        vec![
            inst("au", "gnb.aurora", "s3", 10.0),
            adloquium_on("au2", "gnb.aurora", "s3", 100.0, "s6"),
        ],
    );
    assert_eq!(find(&list, "au")["target_slot_ids"], json!(["s3"]));
    assert_eq!(find(&list, "au2")["target_slot_ids"], json!(["s6"]));
}

#[test]
fn natures_minne_loses_its_target() {
    let (list, _) = run(
        0.0,
        vec![adloquium_on("nm", "brd.natures_minne", "s6", 10.0, "s2")],
    );
    assert_eq!(find(&list, "nm")["target_slot_ids"], json!([]));
}

// ─── steps 8 and 9: collisions ──────────────────────────────────────────────

#[test]
fn manifestation_casts_two_seconds_apart_are_both_kept_and_counted() {
    let (list, summary) = run(
        0.0,
        vec![
            with(
                inst("m1", "sch.manifestation", "s0", 12.0),
                "parent_instance_id",
                json!("sp"),
            ),
            with(
                inst("m2", "sch.manifestation", "s0", 14.0),
                "parent_instance_id",
                json!("sp"),
            ),
        ],
    );
    assert_eq!(ids(&list), ["m1", "m2"]);
    assert!(list.iter().all(|v| v["type_id"] == "sch.adloquium"));
    assert_eq!(summary.gcd_overlaps, 1);
    assert_eq!(summary.duplicates_dropped, 0);
    // Times are not moved.
    assert_eq!(find(&list, "m2")["effect_time"], 14.0);
}

#[test]
fn casts_a_full_gcd_apart_are_not_overlaps() {
    let (_, summary) = run(
        0.0,
        vec![
            inst("m1", "sch.manifestation", "s0", 12.0),
            inst("m2", "sch.manifestation", "s0", 14.5),
            inst("m3", "sch.manifestation", "s1", 14.0),
        ],
    );
    assert_eq!(summary.gcd_overlaps, 0);
}

#[test]
fn a_run_of_close_casts_counts_each_one_that_follows_too_close() {
    let (_, summary) = run(
        0.0,
        vec![
            inst("b1", "ast.aspected_benefic", "s0", 12.0),
            inst("b2", "ast.aspected_benefic", "s0", 13.0),
            inst("b3", "ast.aspected_benefic", "s0", 14.0),
        ],
    );
    assert_eq!(summary.gcd_overlaps, 2);
}

#[test]
fn a_converted_cast_close_to_a_lane_cast_is_counted_but_two_untouched_casts_are_not() {
    let (_, summary) = run(
        0.0,
        vec![
            inst("c1", "sch.concitation", "s0", 20.0),
            inst("a1", "sch.accession", "s0", 21.0),
            // Two untouched lane casts that v2 already allowed to be this close.
            inst("c2", "sch.concitation", "s2", 20.0),
            inst("c3", "sch.concitation", "s2", 21.0),
        ],
    );
    assert_eq!(summary.gcd_overlaps, 1);
}

#[test]
fn a_converted_cast_on_top_of_a_lane_cast_is_dropped_as_a_duplicate() {
    let (list, summary) = run(
        0.0,
        vec![
            inst("a", "sch.accession", "s0", 13.0),
            inst("c", "sch.concitation", "s0", 13.0),
        ],
    );
    assert_eq!(ids(&list), ["a"]);
    assert_eq!(list[0]["type_id"], "sch.concitation");
    assert_eq!(summary.duplicates_dropped, 1);
    assert_eq!(summary.gcd_overlaps, 0);
    // The other order: the first stays.
    let (list, summary) = run(
        0.0,
        vec![
            inst("c", "sch.concitation", "s0", 13.0),
            inst("a", "sch.accession", "s0", 13.0),
        ],
    );
    assert_eq!(ids(&list), ["c"]);
    assert_eq!(summary.duplicates_dropped, 1);
}

#[test]
fn what_hung_under_a_dropped_duplicate_goes_with_it() {
    let (list, summary) = run(
        0.0,
        vec![
            inst("c", "sch.concitation", "s0", 13.0),
            inst("a", "sch.accession", "s0", 13.0),
            with(
                inst("kid", "x.child", "s0", 14.0),
                "parent_instance_id",
                json!("a"),
            ),
            with(
                inst("grandkid", "x.child", "s0", 15.0),
                "parent_instance_id",
                json!("kid"),
            ),
            with(
                inst("other", "x.child", "s0", 16.0),
                "parent_instance_id",
                json!("c"),
            ),
        ],
    );
    assert_eq!(ids(&list), ["c", "other"]);
    assert_eq!(summary.duplicates_dropped, 3);
}

#[test]
fn duplicates_the_upgrade_did_not_create_are_left_for_the_validator() {
    let (list, summary) = run(
        0.0,
        vec![
            inst("r1", "drk.rampart", "s0", 5.0),
            inst("r2", "drk.rampart", "s0", 5.0),
        ],
    );
    assert_eq!(list.len(), 2);
    assert_eq!(summary.duplicates_dropped, 0);
}

#[test]
fn the_whole_list_is_otherwise_untouched() {
    let plain = vec![
        inst("r", "drk.rampart", "s0", 5.0),
        with(
            inst("t", "whm.temperance", "s4", 9.0),
            "charge_row",
            json!(0),
        ),
        with(
            inst("k", "sch.consolation", "s5", 12.0),
            "parent_instance_id",
            json!("sp"),
        ),
    ];
    let (list, summary) = run(0.0, plain.clone());
    assert_eq!(list, plain);
    assert_eq!(summary, blank_summary());
}
