//! Tests for timeline-file (de)serialization: version/kind gates, field
//! validation, caps, sanitization and round trips, plus number formatting, key
//! order, the UTF-16 length gate, error rendering and error order.

use std::fmt::Debug;

use serde_json::{json, Value};

use super::*;
use crate::domain::types::{FirstDraw, Job, MAX_PRE_PULL_SEC};

// ─── helpers ────────────────────────────────────────────────────────────────

fn empty_defaults() -> JobHpDefaults {
    JobHpDefaults::new()
}

fn de(json: &str) -> R<TimelineFile> {
    deserialize(json, &empty_defaults())
}

fn de_ok(json: &str) -> TimelineFile {
    de(json).expect("expected the file to load")
}

fn de_err(json: &str) -> TimelineFileError {
    de(json).expect_err("expected a load error")
}

fn boss_de_err(json: &str) -> TimelineFileError {
    deserialize_boss_timeline(json).expect_err("expected a load error")
}

fn msg(json: &str) -> String {
    de_err(json).to_string()
}

fn validation(e: TimelineFileError) -> (String, String) {
    match e {
        TimelineFileError::Validation { path, reason } => (path, reason),
        other => panic!("expected a validation error, got {other:?}"),
    }
}

fn is_validation<T: Debug>(r: R<T>) -> bool {
    matches!(r, Err(TimelineFileError::Validation { .. }))
}

/// A fresh timeline as a JSON object.
fn base() -> Value {
    serde_json::from_str(&serialize(&new_timeline("fixture"))).expect("fixture json")
}

/// A fresh timeline serialized to JSON text, with the edit
/// applied by `f`.
fn tl_json(f: impl FnOnce(&mut Value)) -> String {
    let mut v = base();
    f(&mut v);
    v.to_string()
}

fn remove_key(v: &mut Value, key: &str) {
    v.as_object_mut().expect("object").remove(key);
}

fn boss_type(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "base_damage": 0,
        "damage_type": "magical",
        "target_pattern": "raidwide",
        "boss_targetable": true,
    })
}

/// A legacy-shaped boss instance (no `no_full_heal_slot_ids`).
fn boss_inst(id: &str, type_id: &str, effect_time: f64) -> Value {
    json!({
        "id": id,
        "type_id": type_id,
        "effect_time": effect_time,
        "target_slot_ids": [],
        "observed_damage": [],
    })
}

fn full_boss_inst(id: &str, type_id: &str, effect_time: f64) -> Value {
    let mut v = boss_inst(id, type_id, effect_time);
    v["no_full_heal_slot_ids"] = json!([]);
    v
}

fn mit_json(id: &str, slot: &str, effect_time: f64) -> Value {
    json!({
        "id": id,
        "type_id": "drk.rampart",
        "player_slot_id": slot,
        "effect_time": effect_time,
        "target_slot_ids": [],
        "coverage_overrides": [],
    })
}

fn phase_json_v(id: &str, start: f64, name: &str) -> Value {
    json!({ "id": id, "start_time": start, "name": name })
}

fn boss_file(f: impl FnOnce(&mut Value)) -> String {
    let mut v = json!({
        "schema_version": TIMELINE_SCHEMA_VERSION,
        "kind": "boss_timeline",
        "boss_name": "Lindwurm",
        "fight_duration_sec": 600,
        "boss_ability_types": [],
        "boss_ability_instances": [],
        "phases": [],
    });
    f(&mut v);
    v.to_string()
}

fn typed_type() -> BossAbilityType {
    BossAbilityType {
        id: "type-1".to_string(),
        name: "Death Sentence".to_string(),
        base_damage: 220_000.0,
        damage_type: DamageType::Physical,
        target_pattern: TargetPattern::Targeted,
        boss_targetable: true,
        tank_buster: None,
        description: Some("test".to_string()),
        alias: None,
        multi_hit: None,
    }
}

fn make_typed_timeline() -> TimelineFile {
    let mut tl = new_timeline("fixture");
    tl.metadata.boss_name = "Lindwurm".to_string();
    tl.boss_ability_types = vec![typed_type()];
    tl.boss_ability_instances = vec![BossAbilityInstance {
        id: "inst-1".to_string(),
        type_id: "type-1".to_string(),
        effect_time: 120.0,
        target_slot_ids: vec!["slot-a".to_string(), "slot-b".to_string()],
        no_full_heal_slot_ids: vec![],
        observed_damage: vec![ObservedDamageEntry {
            source_label: "test pull".to_string(),
            imported_at: "2026-01-01T00:00:00.000Z".to_string(),
            damage_per_player: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0],
        }],
        overrides: Default::default(),
        label: None,
        series: None,
    }];
    tl.phases = vec![
        Phase {
            id: "phase-1".to_string(),
            start_time: 0.0,
            name: "Phase 1".to_string(),
            kind: Default::default(),
        },
        Phase {
            id: "phase-2".to_string(),
            start_time: 105.0,
            name: "Adds".to_string(),
            kind: Default::default(),
        },
    ];
    tl
}

fn big_string(unit: &str, count: usize) -> String {
    unit.repeat(count)
}

// ─── deserialize -- version gate ────────────────────────────────────────────

#[test]
fn rejects_an_unknown_future_version() {
    let json = json!({"schema_version": 999, "kind": "timeline"}).to_string();
    assert!(matches!(
        de_err(&json),
        TimelineFileError::SchemaVersion { .. }
    ));
}

#[test]
fn rejects_versions_older_than_2_and_newer_than_the_current_one() {
    for version in [0, 1, 6, 7] {
        let json = json!({"schema_version": version, "kind": "timeline"}).to_string();
        assert!(
            matches!(de_err(&json), TimelineFileError::SchemaVersion { .. }),
            "{version}"
        );
    }
}

#[test]
fn rejects_non_object_json() {
    assert!(matches!(
        de_err("null"),
        TimelineFileError::SchemaVersion { .. }
    ));
}

#[test]
fn round_trips_a_current_version_timeline_unchanged() {
    let tl = new_timeline("fixture");
    let json = serialize(&tl);
    let tl2 = de_ok(&json);
    assert_eq!(tl2, tl);
    assert_eq!(tl2.schema_version, TIMELINE_SCHEMA_VERSION);
    assert_eq!(tl2.kind, "timeline");
}

// ─── deserialize -- kind gate ───────────────────────────────────────────────

#[test]
fn rejects_a_boss_timeline_payload_through_the_full_timeline_loader() {
    let json =
        json!({"schema_version": TIMELINE_SCHEMA_VERSION, "kind": "boss_timeline"}).to_string();
    assert!(matches!(
        de_err(&json),
        TimelineFileError::KindMismatch { .. }
    ));
}

#[test]
fn rejects_a_payload_with_no_kind_field_forces_the_bump_to_be_load_bearing() {
    let json = json!({"schema_version": TIMELINE_SCHEMA_VERSION}).to_string();
    assert!(matches!(
        de_err(&json),
        TimelineFileError::KindMismatch { .. }
    ));
}

// ─── serialize_boss_timeline ────────────────────────────────────────────────

#[test]
fn strips_target_slot_ids_and_observed_damage_from_every_instance() {
    let tl = make_typed_timeline();
    let json = serialize_boss_timeline(&tl);
    let parsed: Value = serde_json::from_str(&json).expect("json");
    let insts = parsed["boss_ability_instances"].as_array().expect("array");
    assert_eq!(insts.len(), 1);
    assert_eq!(insts[0]["target_slot_ids"], json!([]));
    assert_eq!(insts[0]["observed_damage"], json!([]));
    // ID and effect_time survive untouched.
    assert_eq!(insts[0]["id"], "inst-1");
    assert_eq!(insts[0]["effect_time"], 120);
}

#[test]
fn carries_kind_schema_version_boss_name_and_fight_duration_sec() {
    let tl = make_typed_timeline();
    let parsed: Value = serde_json::from_str(&serialize_boss_timeline(&tl)).expect("json");
    assert_eq!(parsed["kind"], "boss_timeline");
    assert_eq!(parsed["schema_version"], TIMELINE_SCHEMA_VERSION);
    assert_eq!(parsed["boss_name"], "Lindwurm");
    assert_eq!(
        parsed["fight_duration_sec"].as_f64(),
        Some(tl.metadata.fight_duration_sec)
    );
}

#[test]
fn round_trips_through_deserialize_boss_timeline() {
    let tl = make_typed_timeline();
    let json = serialize_boss_timeline(&tl);
    let back = deserialize_boss_timeline(&json).expect("loads");
    assert_eq!(back.kind, "boss_timeline");
    assert_eq!(back.boss_ability_types, tl.boss_ability_types);
    assert_eq!(
        back.boss_ability_instances,
        vec![BossAbilityInstance {
            target_slot_ids: vec![],
            observed_damage: vec![],
            ..tl.boss_ability_instances[0].clone()
        }]
    );
    assert_eq!(back.phases, tl.phases);
}

#[test]
fn carries_an_empty_phases_array_when_none_are_defined() {
    let mut tl = make_typed_timeline();
    tl.phases = vec![];
    let parsed: Value = serde_json::from_str(&serialize_boss_timeline(&tl)).expect("json");
    assert_eq!(parsed["phases"], json!([]));
}

// ─── deserialize_boss_timeline -- gates ─────────────────────────────────────

#[test]
fn boss_rejects_wrong_schema_version() {
    let json = json!({"schema_version": 999, "kind": "boss_timeline"}).to_string();
    assert!(matches!(
        boss_de_err(&json),
        TimelineFileError::SchemaVersion { .. }
    ));
}

#[test]
fn boss_rejects_wrong_kind_full_timeline_payload() {
    let json = json!({"schema_version": TIMELINE_SCHEMA_VERSION, "kind": "timeline"}).to_string();
    assert!(matches!(
        boss_de_err(&json),
        TimelineFileError::KindMismatch { .. }
    ));
}

#[test]
fn boss_rejects_missing_kind() {
    let json = json!({"schema_version": TIMELINE_SCHEMA_VERSION}).to_string();
    assert!(matches!(
        boss_de_err(&json),
        TimelineFileError::KindMismatch { .. }
    ));
}

#[test]
fn boss_rejects_non_object_json() {
    assert!(matches!(
        boss_de_err("null"),
        TimelineFileError::SchemaVersion { .. }
    ));
}

// ─── deserialize -- field validation ────────────────────────────────────────

#[test]
fn rejects_missing_metadata() {
    let json = tl_json(|v| remove_key(v, "metadata"));
    assert!(is_validation(de(&json)));
}

#[test]
fn rejects_metadata_fight_duration_sec_below_1() {
    let json = tl_json(|v| v["metadata"]["fight_duration_sec"] = json!(0));
    assert!(msg(&json).contains("fight_duration_sec"));
}

#[test]
fn rejects_a_roster_with_the_wrong_length() {
    let json = tl_json(|v| v["roster"] = json!([]));
    assert!(msg(&json).contains("roster"));
}

#[test]
fn rejects_a_roster_slot_with_an_unknown_job() {
    let json = tl_json(|v| v["roster"][0]["job"] = json!("NONESUCH"));
    assert!(msg(&json).contains("roster[0].job"));
}

#[test]
fn rejects_a_boss_ability_type_with_a_negative_base_damage() {
    let mut bad = boss_type("t1", "Bad");
    bad["base_damage"] = json!(-5);
    let json = tl_json(|v| v["boss_ability_types"] = json!([bad]));
    assert!(msg(&json).contains("base_damage"));
}

#[test]
fn rejects_a_boss_ability_instance_with_a_negative_effect_time() {
    let json = tl_json(|v| v["boss_ability_instances"] = json!([boss_inst("i1", "t1", -10.0)]));
    assert!(msg(&json).contains("effect_time"));
}

#[test]
fn rejects_a_boss_ability_type_with_an_invalid_damage_type() {
    let mut bad = boss_type("t1", "Bad");
    bad["damage_type"] = json!("holy");
    let json = tl_json(|v| v["boss_ability_types"] = json!([bad]));
    assert!(msg(&json).contains("damage_type"));
}

#[test]
fn rejects_a_mitigation_instance_missing_player_slot_id() {
    let mut bad = mit_json("m1", "x", 0.0);
    bad["type_id"] = json!("x");
    remove_key(&mut bad, "player_slot_id");
    let json = tl_json(|v| v["mitigation_instances"] = json!([bad]));
    assert!(msg(&json).contains("player_slot_id"));
}

#[test]
fn round_trips_a_freshly_created_timeline_through_the_validator() {
    let tl = new_timeline("fixture");
    assert_eq!(de_ok(&serialize(&tl)), tl);
}

#[test]
fn truncates_metadata_name_to_max_name_len_on_deserialize() {
    let huge = big_string("z", MAX_NAME_LEN + 500);
    let json = tl_json(|v| v["metadata"]["name"] = json!(huge));
    assert_eq!(utf16_len(&de_ok(&json).metadata.name), MAX_NAME_LEN);
}

#[test]
fn truncates_metadata_boss_name_to_max_name_len_on_deserialize() {
    let huge = big_string("b", MAX_NAME_LEN + 500);
    let json = tl_json(|v| v["metadata"]["boss_name"] = json!(huge));
    assert_eq!(utf16_len(&de_ok(&json).metadata.boss_name), MAX_NAME_LEN);
}

#[test]
fn truncates_boss_ability_types_name_to_max_name_len_on_deserialize() {
    let huge = big_string("t", MAX_NAME_LEN + 500);
    let bad = boss_type("t1", &huge);
    let json = tl_json(|v| v["boss_ability_types"] = json!([bad]));
    assert_eq!(
        utf16_len(&de_ok(&json).boss_ability_types[0].name),
        MAX_NAME_LEN
    );
}

#[test]
fn falls_back_to_untitled_timeline_when_metadata_name_is_whitespace_only() {
    let json = tl_json(|v| v["metadata"]["name"] = json!("   \t  "));
    assert_eq!(de_ok(&json).metadata.name, "Untitled Timeline");
}

#[test]
fn falls_back_to_boss_name_when_metadata_boss_name_is_whitespace_only() {
    let json = tl_json(|v| v["metadata"]["boss_name"] = json!("   "));
    assert_eq!(de_ok(&json).metadata.boss_name, "Boss Name");
}

#[test]
fn rejects_a_boss_ability_type_with_a_whitespace_only_name() {
    let bad = boss_type("t1", "   ");
    let json = tl_json(|v| v["boss_ability_types"] = json!([bad]));
    assert!(msg(&json).contains("name"));
}

#[test]
fn falls_back_to_phase_n_when_a_phase_name_is_whitespace_only() {
    let phases = json!([
        phase_json_v("p0", 0.0, "First"),
        phase_json_v("p1", 100.0, "   ")
    ]);
    let json = tl_json(|v| v["phases"] = phases);
    assert_eq!(de_ok(&json).phases[1].name, "Phase 2");
}

#[test]
fn clears_a_whitespace_only_name_label_on_deserialize() {
    let json = tl_json(|v| v["roster"][0]["name_label"] = json!("   "));
    assert_eq!(de_ok(&json).roster[0].name_label, None);
}

#[test]
fn truncates_roster_name_label_to_max_name_len_on_deserialize() {
    let huge = big_string("s", MAX_NAME_LEN + 500);
    let json = tl_json(|v| v["roster"][0]["name_label"] = json!(huge));
    let label = de_ok(&json).roster[0].name_label.clone();
    assert_eq!(label.map(|l| utf16_len(&l)), Some(MAX_NAME_LEN));
}

#[test]
fn truncates_phases_name_to_max_name_len_on_deserialize() {
    let huge = big_string("p", MAX_NAME_LEN + 500);
    let phases = json!([phase_json_v("phase-x", 60.0, &huge)]);
    let json = tl_json(|v| v["phases"] = phases);
    assert_eq!(utf16_len(&de_ok(&json).phases[0].name), MAX_NAME_LEN);
}

// ─── deserialize -- Job HP default normalization ────────────────────────────

/// Build a one-slot-with-job roster from a fresh timeline: slot 0 becomes
/// `{ id, job: "WAR", ...slot }`.
fn with_slot0(slot: Value) -> String {
    tl_json(|v| {
        let id = v["roster"][0]["id"].clone();
        let mut s = json!({ "id": id, "job": "WAR" });
        for (k, val) in slot.as_object().expect("object") {
            s[k] = val.clone();
        }
        v["roster"][0] = s;
    })
}

#[test]
fn pre_feature_a_set_hp_with_no_hp_manual_becomes_hand_tuned() {
    let slot = de_ok(&with_slot0(json!({"hp": 250_000}))).roster[0].clone();
    assert_eq!(slot.hp, Some(250_000.0));
    assert_eq!(slot.hp_manual, Some(true));
}

#[test]
fn pre_feature_a_blank_job_holding_slot_materializes_to_the_current_default() {
    let defaults: JobHpDefaults = [(Job::WAR, 200_000.0)].into_iter().collect();
    let slot = deserialize(&with_slot0(json!({})), &defaults)
        .expect("loads")
        .roster[0]
        .clone();
    assert_eq!(slot.hp, Some(200_000.0));
    assert_eq!(slot.hp_manual, Some(false));
}

#[test]
fn pre_feature_a_blank_slot_with_no_matching_default_falls_back_to_100k() {
    let slot = de_ok(&with_slot0(json!({}))).roster[0].clone();
    assert_eq!(slot.hp, Some(100_000.0));
    assert_eq!(slot.hp_manual, Some(false));
}

#[test]
fn post_feature_an_explicit_hp_manual_false_is_preserved_not_flipped() {
    let slot = de_ok(&with_slot0(json!({"hp": 148_000, "hp_manual": false}))).roster[0].clone();
    assert_eq!(slot.hp, Some(148_000.0));
    assert_eq!(slot.hp_manual, Some(false));
}

#[test]
fn post_feature_an_explicit_hp_manual_true_round_trips() {
    let slot = de_ok(&with_slot0(json!({"hp": 300_000, "hp_manual": true}))).roster[0].clone();
    assert_eq!(slot.hp, Some(300_000.0));
    assert_eq!(slot.hp_manual, Some(true));
}

#[test]
fn unset_slots_get_neither_hp_nor_hp_manual() {
    let defaults: JobHpDefaults = [(Job::WAR, 200_000.0)].into_iter().collect();
    let slot = deserialize(&serialize(&new_timeline("fixture")), &defaults)
        .expect("loads")
        .roster[0]
        .clone();
    assert_eq!(slot.hp, None);
    assert_eq!(slot.hp_manual, None);
}

#[test]
fn rejects_a_non_boolean_hp_manual() {
    let m = msg(&with_slot0(json!({"hp": 1000, "hp_manual": "yes"})));
    assert!(m.contains("hp_manual"));
}

#[test]
fn truncates_boss_ability_types_description_to_max_desc_len_on_deserialize() {
    let huge = big_string("d", MAX_DESC_LEN + 500);
    let mut bad = boss_type("t1", "short");
    bad["description"] = json!(huge);
    let json = tl_json(|v| v["boss_ability_types"] = json!([bad]));
    let d = de_ok(&json).boss_ability_types[0].description.clone();
    assert_eq!(d.map(|d| utf16_len(&d)), Some(MAX_DESC_LEN));
}

// §5.5 -- CONTEXT.md "Bar": no two mit instances may share a slot+type+
// effect_time. UI placement enforces this; this catches the hand-edited file.
#[test]
fn rejects_two_mit_instances_on_the_same_slot_type_and_effect_time() {
    let tl = new_timeline("fixture");
    let slot_id = tl.roster[0].id.clone();
    let dupes = json!([
        mit_json("m1", &slot_id, 30.0),
        mit_json("m2", &slot_id, 30.0)
    ]);
    let json = tl_json(|v| v["mitigation_instances"] = dupes);
    assert!(msg(&json).contains("mitigation_instances[1]"));
}

#[test]
fn accepts_mit_instances_with_same_slot_type_at_different_effect_time() {
    // Real-world: two Rampart casts on the same player a cooldown apart.
    let tl = new_timeline("fixture");
    let slot_id = tl.roster[0].id.clone();
    let mits = json!([
        mit_json("m1", &slot_id, 0.0),
        mit_json("m2", &slot_id, 90.0)
    ]);
    let json = tl_json(|v| v["mitigation_instances"] = mits);
    assert_eq!(de_ok(&json).mitigation_instances.len(), 2);
}

// ─── deserialize_boss_timeline -- field validation ──────────────────────────

#[test]
fn boss_rejects_missing_boss_name() {
    let json = boss_file(|v| remove_key(v, "boss_name"));
    assert!(boss_de_err(&json).to_string().contains("boss_name"));
}

#[test]
fn boss_rejects_fight_duration_sec_below_1() {
    let json = boss_file(|v| v["fight_duration_sec"] = json!(0));
    assert!(boss_de_err(&json)
        .to_string()
        .contains("fight_duration_sec"));
}

#[test]
fn boss_rejects_a_phase_with_a_non_numeric_start_time() {
    let json = boss_file(|v| {
        v["phases"] = json!([{"id": "p1", "start_time": "soon", "name": "Start"}]);
    });
    assert!(boss_de_err(&json).to_string().contains("start_time"));
}

#[test]
fn boss_truncates_boss_name_to_max_name_len() {
    let huge = big_string("b", MAX_NAME_LEN + 500);
    let json = boss_file(|v| v["boss_name"] = json!(huge));
    let back = deserialize_boss_timeline(&json).expect("loads");
    assert_eq!(utf16_len(&back.boss_name), MAX_NAME_LEN);
}

#[test]
fn boss_rejects_an_instance_with_a_non_string_target_slot_ids_entry() {
    let json = boss_file(|v| {
        v["boss_ability_instances"] = json!([
            {"id": "i1", "type_id": "t1", "effect_time": 0, "target_slot_ids": [42], "observed_damage": []}
        ]);
    });
    assert!(boss_de_err(&json).to_string().contains("target_slot_ids"));
}

// ─── deserialize -- dangerous unicode sanitization ──────────────────────────

#[test]
fn strips_an_rlo_from_boss_name_on_import() {
    let json = tl_json(|v| v["metadata"]["boss_name"] = json!("Boss\u{202e}Name"));
    assert_eq!(de_ok(&json).metadata.boss_name, "BossName");
}

#[test]
fn strips_a_bom_from_the_fight_name_on_import() {
    let json = tl_json(|v| v["metadata"]["name"] = json!("\u{feff}MyFight"));
    assert_eq!(de_ok(&json).metadata.name, "MyFight");
}

#[test]
fn converts_nbsp_inside_a_type_name_to_a_regular_space_on_import() {
    let bad = boss_type("t1", "Death\u{a0}Sentence");
    let json = tl_json(|v| v["boss_ability_types"] = json!([bad]));
    assert_eq!(de_ok(&json).boss_ability_types[0].name, "Death Sentence");
}

#[test]
fn strips_c0_control_chars_from_a_phase_name_on_import() {
    let phases = json!([phase_json_v("phase-x", 60.0, "Phase\u{7} 2\u{1b}")]);
    let json = tl_json(|v| v["phases"] = phases);
    assert_eq!(de_ok(&json).phases[0].name, "Phase 2");
}

#[test]
fn preserves_newlines_but_strips_bidi_overrides_in_a_description_on_import() {
    let mut bad = boss_type("t1", "with-desc");
    bad["description"] = json!("intro\n\u{202e}bad text\nend");
    let json = tl_json(|v| v["boss_ability_types"] = json!([bad]));
    assert_eq!(
        de_ok(&json).boss_ability_types[0].description.as_deref(),
        Some("intro\nbad text\nend")
    );
}

// ─── deserialize -- quantity caps ───────────────────────────────────────────

#[test]
fn rejects_more_than_max_boss_ability_types() {
    let oversized: Vec<Value> = (0..=MAX_BOSS_ABILITY_TYPES)
        .map(|i| boss_type(&format!("t{i}"), &format!("T{i}")))
        .collect();
    let json = tl_json(|v| v["boss_ability_types"] = json!(oversized));
    assert!(is_validation(de(&json)));
}

#[test]
fn rejects_more_than_max_boss_ability_instances() {
    let oversized: Vec<Value> = (0..=MAX_BOSS_ABILITY_INSTANCES)
        .map(|i| boss_inst(&format!("i{i}"), "t0", (i % 600) as f64))
        .collect();
    let json = tl_json(|v| {
        v["boss_ability_types"] = json!([boss_type("t0", "T0")]);
        v["boss_ability_instances"] = json!(oversized);
    });
    assert!(is_validation(de(&json)));
}

#[test]
fn rejects_more_than_max_mitigation_instances() {
    let tl = new_timeline("fixture");
    let slot_id = tl.roster[0].id.clone();
    let oversized: Vec<Value> = (0..=MAX_MITIGATION_INSTANCES)
        .map(|i| mit_json(&format!("m{i}"), &slot_id, (i % 600) as f64))
        .collect();
    let json = tl_json(|v| v["mitigation_instances"] = json!(oversized));
    assert!(is_validation(de(&json)));
}

#[test]
fn rejects_more_than_max_phases() {
    let oversized: Vec<Value> = (0..=MAX_PHASES)
        .map(|i| phase_json_v(&format!("p{i}"), i as f64, &format!("Phase {}", i + 1)))
        .collect();
    let json = tl_json(|v| v["phases"] = json!(oversized));
    assert!(is_validation(de(&json)));
}

#[test]
fn boss_timeline_import_rejects_more_than_max_boss_ability_instances() {
    let oversized: Vec<Value> = (0..=MAX_BOSS_ABILITY_INSTANCES)
        .map(|i| boss_inst(&format!("i{i}"), "t0", (i % 600) as f64))
        .collect();
    let json = boss_file(|v| {
        v["boss_name"] = json!("Boss");
        v["boss_ability_types"] = json!([boss_type("t0", "T0")]);
        v["boss_ability_instances"] = json!(oversized);
    });
    assert!(is_validation(deserialize_boss_timeline(&json)));
}

// ─── deserialize -- schema_version edges ────────────────────────────────────

#[test]
fn rejects_schema_version_0_with_the_same_schema_version_error() {
    let json = json!({"schema_version": 0, "kind": "timeline"}).to_string();
    assert!(matches!(
        de_err(&json),
        TimelineFileError::SchemaVersion { .. }
    ));
}

#[test]
fn schema_version_error_message_names_the_file_version_and_the_expected_version() {
    let json = json!({"schema_version": 99, "kind": "timeline"}).to_string();
    let m = msg(&json);
    assert!(m.contains("99"));
    assert!(m.contains(&TIMELINE_SCHEMA_VERSION.to_string()));
}

// ─── deserialize -- base_damage clamp ───────────────────────────────────────

#[test]
fn silently_clamps_base_damage_over_max_on_the_full_timeline_path() {
    let mut huge = boss_type("t1", "OverflowingHit");
    huge["base_damage"] = json!(MAX_BASE_DAMAGE * 10.0);
    let json = tl_json(|v| v["boss_ability_types"] = json!([huge]));
    assert_eq!(
        de_ok(&json).boss_ability_types[0].base_damage,
        MAX_BASE_DAMAGE
    );
}

#[test]
fn silently_clamps_base_damage_over_max_on_the_boss_timeline_path() {
    let mut huge = boss_type("t1", "OverflowingHit");
    huge["base_damage"] = json!(MAX_BASE_DAMAGE + 1.0);
    let json = boss_file(|v| {
        v["boss_name"] = json!("Boss");
        v["boss_ability_types"] = json!([huge]);
    });
    let back = deserialize_boss_timeline(&json).expect("loads");
    assert_eq!(back.boss_ability_types[0].base_damage, MAX_BASE_DAMAGE);
}

// ─── deserialize -- duplicate type names ────────────────────────────────────

#[test]
fn rejects_two_types_with_the_same_name() {
    let json = tl_json(|v| {
        v["boss_ability_types"] = json!([
            boss_type("t1", "Death Sentence"),
            boss_type("t2", "Death Sentence")
        ]);
    });
    assert!(msg(&json).contains("boss_ability_types[1].name"));
}

#[test]
fn rejects_names_that_differ_only_in_case() {
    let json = tl_json(|v| {
        v["boss_ability_types"] = json!([
            boss_type("t1", "Death Sentence"),
            boss_type("t2", "death sentence")
        ]);
    });
    assert!(is_validation(de(&json)));
}

#[test]
fn rejects_names_that_collide_only_after_sanitization_nbsp() {
    // Same word with a non-breaking space vs. a normal space.
    let json = tl_json(|v| {
        v["boss_ability_types"] = json!([
            boss_type("t1", "Death Sentence"),
            boss_type("t2", "Death\u{a0}Sentence")
        ]);
    });
    assert!(is_validation(de(&json)));
}

#[test]
fn boss_timeline_import_path_also_rejects_duplicate_names() {
    let json = boss_file(|v| {
        v["boss_name"] = json!("Boss");
        v["boss_ability_types"] = json!([boss_type("t1", "X"), boss_type("t2", "X")]);
    });
    assert!(is_validation(deserialize_boss_timeline(&json)));
}

// ─── deserialize -- fight_duration_sec clamp ────────────────────────────────

#[test]
fn silently_clamps_fight_duration_sec_over_max() {
    let json = tl_json(|v| {
        v["metadata"]["fight_duration_sec"] = json!(MAX_FIGHT_DURATION_SEC + 5000.0);
    });
    assert_eq!(
        de_ok(&json).metadata.fight_duration_sec,
        MAX_FIGHT_DURATION_SEC
    );
}

#[test]
fn culls_boss_ability_instances_past_the_clamped_fight_duration_sec() {
    let json = tl_json(|v| {
        v["metadata"]["fight_duration_sec"] = json!(MAX_FIGHT_DURATION_SEC + 1000.0);
        v["boss_ability_types"] = json!([boss_type("t1", "X")]);
        v["boss_ability_instances"] = json!([
            full_boss_inst("i1", "t1", 100.0),
            full_boss_inst("i2", "t1", MAX_FIGHT_DURATION_SEC + 100.0)
        ]);
    });
    let out = de_ok(&json);
    assert_eq!(out.metadata.fight_duration_sec, MAX_FIGHT_DURATION_SEC);
    assert_eq!(
        out.boss_ability_instances
            .iter()
            .map(|i| i.id.as_str())
            .collect::<Vec<_>>(),
        vec!["i1"]
    );
}

#[test]
fn boss_timeline_import_path_also_clamps_and_culls() {
    let json = boss_file(|v| {
        v["boss_name"] = json!("Boss");
        v["fight_duration_sec"] = json!(MAX_FIGHT_DURATION_SEC + 500.0);
        v["boss_ability_types"] = json!([boss_type("t1", "X")]);
        v["boss_ability_instances"] =
            json!([boss_inst("i1", "t1", MAX_FIGHT_DURATION_SEC + 100.0)]);
    });
    let back = deserialize_boss_timeline(&json).expect("loads");
    assert_eq!(back.fight_duration_sec, MAX_FIGHT_DURATION_SEC);
    assert!(back.boss_ability_instances.is_empty());
}

// ─── deserialize -- missing required fields ─────────────────────────────────

#[test]
fn rejects_a_missing_metadata_fight_duration_sec_with_a_precise_path() {
    let json = tl_json(|v| remove_key(&mut v["metadata"], "fight_duration_sec"));
    let (path, _) = validation(de_err(&json));
    assert_eq!(path, "$.metadata.fight_duration_sec");
}

#[test]
fn rejects_a_missing_roster_with_a_precise_path() {
    let json = tl_json(|v| remove_key(v, "roster"));
    let (path, _) = validation(de_err(&json));
    assert_eq!(path, "$.roster");
}

#[test]
fn rejects_a_7_slot_roster_with_a_precise_path() {
    let json = tl_json(|v| {
        let short: Vec<Value> = v["roster"].as_array().expect("array")[..7].to_vec();
        v["roster"] = json!(short);
    });
    let e = de_err(&json);
    assert!(e.to_string().contains("8 slots"));
    let (path, _) = validation(e);
    assert_eq!(path, "$.roster");
}

// ─── deserialize -- wrong types ─────────────────────────────────────────────

#[test]
fn rejects_fight_duration_sec_as_a_string() {
    let json = tl_json(|v| v["metadata"]["fight_duration_sec"] = json!("600"));
    assert!(msg(&json).contains("fight_duration_sec"));
}

#[test]
fn rejects_hp_as_null_on_a_roster_slot() {
    let json = tl_json(|v| v["roster"][0]["hp"] = Value::Null);
    assert!(msg(&json).contains("roster[0].hp"));
}

#[test]
fn rejects_boss_ability_types_as_an_object_not_array() {
    let json = tl_json(|v| v["boss_ability_types"] = json!({}));
    assert!(msg(&json).contains("boss_ability_types"));
}

// ─── deserialize -- extra unknown fields ────────────────────────────────────

#[test]
fn silently_drops_extra_top_level_fields_on_round_trip() {
    let json = tl_json(|v| {
        v["_my_app_metadata"] = json!({"tag": "foo"});
        v["future_field"] = json!(42);
    });
    let back = de_ok(&json);
    // The deserialized value has only the known TimelineFile keys.
    let parsed: Value = serde_json::from_str(&serialize(&back)).expect("json");
    let mut keys: Vec<&str> = parsed
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    let mut want = vec![
        "boss_ability_instances",
        "boss_ability_types",
        "freeform_notes",
        "kind",
        "metadata",
        "mitigation_instances",
        "phases",
        "roster",
        "schema_version",
    ];
    want.sort_unstable();
    assert_eq!(keys, want);
}

#[test]
fn re_serializing_a_sanitized_file_does_not_carry_unknown_fields_back_out() {
    let json = tl_json(|v| v["_my_app_metadata"] = json!({"tag": "foo"}));
    let back = de_ok(&json);
    let re_exported: Value = serde_json::from_str(&serialize(&back)).expect("json");
    assert!(re_exported.get("_my_app_metadata").is_none());
}

// ─── deserialize -- cross-reference integrity ───────────────────────────────

#[test]
fn rejects_a_boss_ability_instance_with_a_dangling_type_id() {
    let json = tl_json(|v| {
        v["boss_ability_types"] = json!([boss_type("t1", "X")]);
        // "GHOST" is not in boss_ability_types
        v["boss_ability_instances"] = json!([full_boss_inst("i1", "GHOST", 10.0)]);
    });
    let (path, _) = validation(de_err(&json));
    assert_eq!(path, "$.boss_ability_instances[0].type_id");
}

#[test]
fn boss_timeline_import_rejects_dangling_type_id_with_a_precise_path() {
    let json = boss_file(|v| {
        v["boss_name"] = json!("Boss");
        v["boss_ability_types"] = json!([boss_type("t1", "X")]);
        v["boss_ability_instances"] = json!([boss_inst("i1", "GHOST", 10.0)]);
    });
    let (path, _) = validation(boss_de_err(&json));
    assert_eq!(path, "$.boss_ability_instances[0].type_id");
}

#[test]
fn accepts_boss_instances_with_target_slot_ids_pointing_at_unknown_slot_ids_engine_handles() {
    // Cross-reference integrity for target_slot_ids is *not* enforced at
    // import -- the damage engine's `hit_lands_on` returns false for any unknown
    // slot id, so the instance still renders, it just lands on no one. This
    // matches the legitimate intermediate state where a planner has not yet
    // picked targets.
    let mut t1 = boss_type("t1", "X");
    t1["target_pattern"] = json!("targeted");
    let mut inst = full_boss_inst("i1", "t1", 10.0);
    inst["target_slot_ids"] = json!(["nonexistent-slot-id"]);
    let json = tl_json(|v| {
        v["boss_ability_types"] = json!([t1]);
        v["boss_ability_instances"] = json!([inst]);
    });
    let out = de_ok(&json);
    assert_eq!(
        out.boss_ability_instances[0].target_slot_ids,
        vec!["nonexistent-slot-id".to_string()]
    );
}

// ─── deserialize -- file-size cap ───────────────────────────────────────────

#[test]
fn rejects_an_oversize_json_string_before_parsing() {
    // A 100 MB-shaped string never reaches the parser -- the gate trips first so
    // the UI does not freeze on an adversarial import.
    let huge = format!("{{\"_\": \"{}\"}}", "x".repeat(MAX_IMPORT_CHARS + 10));
    let e = de_err(&huge);
    assert!(e.to_string().contains("too large"));
    let (path, _) = validation(e);
    assert_eq!(path, "$");
}

#[test]
fn rejects_an_oversize_boss_timeline_json_string_before_parsing() {
    let huge = format!("{{\"_\": \"{}\"}}", "x".repeat(MAX_IMPORT_CHARS + 10));
    assert!(is_validation(deserialize_boss_timeline(&huge)));
}

// ─── deserialize -- malformed JSON ──────────────────────────────────────────

#[test]
fn truncated_json_surfaces_as_a_syntax_error_store_untouched() {
    // A user picking a half-downloaded file should get a clean parse error, not a
    // partially-applied timeline. The catch sites fall through to
    // import_error_message's generic "Couldn't read this file" message for
    // non-Schema/Kind/Validation errors.
    let truncated = format!(
        "{{\"schema_version\": {TIMELINE_SCHEMA_VERSION}, \"kind\": \"timeline\", \"metadata\": {{ \"name\": \"test\""
    );
    assert!(matches!(de_err(&truncated), TimelineFileError::Syntax(_)));
}

#[test]
fn non_json_content_random_text_surfaces_as_a_syntax_error() {
    assert!(matches!(
        de_err("not json at all"),
        TimelineFileError::Syntax(_)
    ));
}

// ─── deserialize -- BOM and line endings ────────────────────────────────────

#[test]
fn strips_a_leading_utf8_bom_before_parsing() {
    // A JSON parser rejects a leading BOM. Files hand-edited in Notepad or re-saved
    // by Windows PowerShell can pick one up; strip so they parse.
    let tl = new_timeline("fixture");
    let json = format!("\u{feff}{}", serialize(&tl));
    assert_eq!(de_ok(&json), tl);
}

#[test]
fn strips_a_leading_bom_on_the_boss_timeline_path() {
    let mut tl = new_timeline("fixture");
    tl.metadata.boss_name = "Boss".to_string();
    let json = format!("\u{feff}{}", serialize_boss_timeline(&tl));
    assert!(deserialize_boss_timeline(&json).is_ok());
}

#[test]
fn accepts_crlf_line_endings_inside_the_json_whitespace() {
    // JSON treats \r\n as whitespace between tokens -- re-emit a serialized
    // file with CRLF and confirm it still round-trips.
    let tl = new_timeline("fixture");
    let crlf = serialize(&tl).replace('\n', "\r\n");
    assert_eq!(de_ok(&crlf), tl);
}

// ─── deserialize -- hand-edit round-trip ────────────────────────────────────

#[test]
fn accepts_a_roster_slot_job_edited_to_unset() {
    let json = tl_json(|v| v["roster"][0]["job"] = json!("PLD"));
    let back = de_ok(&json);
    assert_eq!(back.roster[0].job, JobOrUnset::Job(Job::PLD));
    // And flip it back to unset by hand-edit
    let mut v: Value = serde_json::from_str(&serialize(&back)).expect("json");
    v["roster"][0]["job"] = json!("unset");
    assert_eq!(de_ok(&v.to_string()).roster[0].job, JobOrUnset::Unset);
}

#[test]
fn accepts_boss_targetable_flipped_between_true_and_false() {
    let mut t = boss_type("t1", "X");
    t["boss_targetable"] = json!(false);
    let json = tl_json(|v| v["boss_ability_types"] = json!([t]));
    assert!(!de_ok(&json).boss_ability_types[0].boss_targetable);
}

#[test]
fn rejects_a_string_field_hand_edited_to_a_number_with_the_right_path() {
    let json = tl_json(|v| v["metadata"]["name"] = json!(42));
    let (path, _) = validation(de_err(&json));
    assert_eq!(path, "$.metadata.name");
}

#[test]
fn rejects_boss_targetable_hand_edited_to_a_string() {
    let mut t = boss_type("t1", "X");
    t["boss_targetable"] = json!("true");
    let json = tl_json(|v| v["boss_ability_types"] = json!([t]));
    assert!(msg(&json).contains("boss_targetable"));
}

// ─── tank_buster (optional key of a boss ability type) ─────────────────────

fn tank_buster_type(target_pattern: &str, tank_buster: Value) -> Value {
    let mut t = boss_type("t1", "Buster");
    t["target_pattern"] = json!(target_pattern);
    t["tank_buster"] = tank_buster;
    t
}

fn tank_buster_of(t: Value) -> R<Option<TankBuster>> {
    de(&tl_json(|v| v["boss_ability_types"] = json!([t])))
        .map(|tl| tl.boss_ability_types[0].tank_buster)
}

#[test]
fn a_type_without_the_key_is_not_a_tank_buster_and_writes_no_key() {
    let tl = de_ok(&tl_json(|v| {
        v["boss_ability_types"] = json!([boss_type("t1", "X")])
    }));
    assert_eq!(tl.boss_ability_types[0].tank_buster, None);
    assert!(!serialize(&tl).contains("tank_buster"));
}

#[test]
fn a_tank_buster_round_trips_with_its_hits_and_spacing() {
    let mut tl = make_typed_timeline();
    tl.boss_ability_types[0].tank_buster = Some(TankBuster {
        all_tanks: false,
        hits: 3,
        hit_spacing_sec: 4.0,
    });
    let back = de_ok(&serialize(&tl));
    assert_eq!(back, tl);
    assert_eq!(
        back.boss_ability_types[0].tank_buster,
        Some(TankBuster {
            all_tanks: false,
            hits: 3,
            hit_spacing_sec: 4.0
        })
    );
}

#[test]
fn a_tank_buster_object_may_leave_out_every_field() {
    let got = tank_buster_of(tank_buster_type("stack", json!({}))).expect("valid");
    assert_eq!(got, Some(TankBuster::DEFAULT));
}

#[test]
fn a_tank_buster_may_not_be_raidwide() {
    let json =
        tl_json(|v| v["boss_ability_types"] = json!([tank_buster_type("raidwide", json!({}))]));
    let (path, _) = validation(de_err(&json));
    assert!(path.ends_with(".target_pattern"), "{path}");
}

#[test]
fn rejects_tank_buster_values_out_of_range_with_the_right_path() {
    for (key, value) in [
        ("hits", json!(0)),
        ("hits", json!(9)),
        ("hits", json!(2.5)),
        ("hit_spacing_sec", json!(0)),
        ("hit_spacing_sec", json!(61)),
        ("hit_spacing_sec", json!(1.5)),
        ("all_tanks", json!("yes")),
    ] {
        let json = tl_json(|v| {
            v["boss_ability_types"] =
                json!([tank_buster_type("targeted", json!({ key: value.clone() }))])
        });
        let (path, _) = validation(de_err(&json));
        assert_eq!(
            path,
            format!("$.boss_ability_types[0].tank_buster.{key}"),
            "{key}={value}"
        );
    }
}

#[test]
fn rejects_a_tank_buster_that_is_not_an_object() {
    let json =
        tl_json(|v| v["boss_ability_types"] = json!([tank_buster_type("targeted", json!(true))]));
    let (path, _) = validation(de_err(&json));
    assert_eq!(path, "$.boss_ability_types[0].tank_buster");
}

#[test]
fn a_boss_timeline_export_keeps_the_tank_buster() {
    let mut tl = make_typed_timeline();
    tl.boss_ability_types[0].tank_buster = Some(TankBuster::DEFAULT);
    let back = deserialize_boss_timeline(&serialize_boss_timeline(&tl)).expect("valid");
    assert_eq!(
        back.boss_ability_types[0].tank_buster,
        Some(TankBuster::DEFAULT)
    );
}

// ─── deserialize -- no_full_heal_slot_ids (the Full heal flag) ──────────────

/// A complete timeline carrying one boss type + one flagged instance.
fn flagged_timeline() -> TimelineFile {
    let mut tl = new_timeline("flag fixture");
    tl.boss_ability_types = vec![BossAbilityType {
        id: "t1".to_string(),
        name: "Replication".to_string(),
        base_damage: 50_000.0,
        damage_type: DamageType::Magical,
        target_pattern: TargetPattern::Raidwide,
        boss_targetable: true,
        tank_buster: None,
        description: None,
        alias: None,
        multi_hit: None,
    }];
    tl.boss_ability_instances = vec![BossAbilityInstance {
        id: "i1".to_string(),
        type_id: "t1".to_string(),
        effect_time: 30.0,
        target_slot_ids: vec![],
        no_full_heal_slot_ids: vec![tl.roster[6].id.clone()],
        observed_damage: vec![],
        overrides: Default::default(),
        label: None,
        series: None,
    }];
    tl
}

#[test]
fn round_trips_a_set_flag_through_save_load_ac9() {
    let tl = flagged_timeline();
    let tl2 = de_ok(&serialize(&tl));
    assert_eq!(
        tl2.boss_ability_instances[0].no_full_heal_slot_ids,
        vec![tl.roster[6].id.clone()]
    );
}

#[test]
fn defaults_a_missing_legacy_field_to_empty_unchanged_meaning() {
    let tl = flagged_timeline();
    let mut obj: Value = serde_json::from_str(&serialize(&tl)).expect("json");
    remove_key(
        &mut obj["boss_ability_instances"][0],
        "no_full_heal_slot_ids",
    ); // drop the key
    let tl2 = de_ok(&obj.to_string());
    assert!(tl2.boss_ability_instances[0]
        .no_full_heal_slot_ids
        .is_empty());
}

#[test]
fn rejects_a_non_string_array_flag() {
    let tl = flagged_timeline();
    let mut obj: Value = serde_json::from_str(&serialize(&tl)).expect("json");
    obj["boss_ability_instances"][0]["no_full_heal_slot_ids"] = json!([42]);
    assert!(is_validation(de(&obj.to_string())));
}

#[test]
fn strips_the_flag_from_a_boss_timeline_export_per_roster_field() {
    let tl = flagged_timeline();
    let exported = deserialize_boss_timeline(&serialize_boss_timeline(&tl)).expect("loads");
    assert!(exported.boss_ability_instances[0]
        .no_full_heal_slot_ids
        .is_empty());
}

// ─── deserialize -- pre_pull_duration_sec (the Pre-pull section) ────────────

fn pre_pull_mit_at(effect_time: f64) -> Value {
    let mut m = mit_json("m1", "slot-0", effect_time);
    m["type_id"] = json!("drk.rampart");
    m
}

fn with_pre_pull(pre_pull: Option<f64>, mits: Vec<Value>) -> String {
    tl_json(|v| {
        match pre_pull {
            None => remove_key(&mut v["metadata"], "pre_pull_duration_sec"),
            Some(p) => v["metadata"]["pre_pull_duration_sec"] = json!(p),
        }
        v["mitigation_instances"] = json!(mits);
    })
}

#[test]
fn defaults_a_missing_pre_pull_field_to_0_pre_feature_files_keep_loading_unchanged() {
    let tl = de_ok(&with_pre_pull(None, vec![]));
    assert_eq!(tl.metadata.pre_pull_duration_sec, Some(0.0));
}

#[test]
fn round_trips_a_pre_pull_section_with_a_negative_mit_effect_time() {
    let mut tl = new_timeline("fixture");
    tl.metadata.pre_pull_duration_sec = Some(15.0);
    tl.mitigation_instances = vec![MitigationInstance {
        id: "m1".to_string(),
        type_id: "drk.rampart".to_string(),
        player_slot_id: "slot-0".to_string(),
        effect_time: -5.0,
        ..MitigationInstance::default()
    }];
    let tl2 = de_ok(&serialize(&tl));
    assert_eq!(tl2.metadata.pre_pull_duration_sec, Some(15.0));
    assert_eq!(tl2.mitigation_instances[0].effect_time, -5.0);
}

#[test]
fn rejects_a_mit_effect_time_left_of_the_start() {
    let m = msg(&with_pre_pull(Some(5.0), vec![pre_pull_mit_at(-10.0)]));
    assert!(m.contains("effect_time"));
}

#[test]
fn rejects_a_negative_mit_effect_time_when_the_file_has_no_pre_pull_section() {
    let m = msg(&with_pre_pull(None, vec![pre_pull_mit_at(-1.0)]));
    assert!(m.contains("effect_time"));
}

#[test]
fn keeps_rejecting_negative_boss_instance_effect_time_even_with_a_pre_pull_section() {
    let json = tl_json(|v| {
        v["metadata"]["pre_pull_duration_sec"] = json!(30);
        v["boss_ability_instances"] = json!([boss_inst("i1", "t1", -5.0)]);
    });
    assert!(msg(&json).contains("effect_time"));
}

#[test]
fn silently_clamps_an_over_cap_pre_pull_duration_sec_to_max_pre_pull_sec() {
    let tl = de_ok(&with_pre_pull(Some(120.0), vec![]));
    assert_eq!(tl.metadata.pre_pull_duration_sec, Some(MAX_PRE_PULL_SEC));
}

#[test]
fn rejects_a_negative_pre_pull_duration_sec() {
    assert!(msg(&with_pre_pull(Some(-5.0), vec![])).contains("pre_pull_duration_sec"));
}

// ─── Additional coverage ────────────────────────────────────────────────────

#[test]
fn serialize_writes_whole_numbers_without_a_fractional_part() {
    let mut tl = new_timeline("numbers");
    tl.metadata.fight_duration_sec = 600.0;
    tl.metadata.pre_pull_duration_sec = Some(15.0);
    tl.boss_ability_types = vec![typed_type()];
    tl.boss_ability_instances = vec![BossAbilityInstance {
        id: "i".to_string(),
        type_id: "type-1".to_string(),
        effect_time: 12.5,
        observed_damage: vec![ObservedDamageEntry {
            source_label: "s".to_string(),
            imported_at: "t".to_string(),
            damage_per_player: vec![0.0, 1.0, 2.5],
        }],
        ..BossAbilityInstance::default()
    }];
    let json = serialize(&tl);
    assert!(json.contains("\"fight_duration_sec\": 600,"), "{json}");
    assert!(json.contains("\"pre_pull_duration_sec\": 15,"), "{json}");
    assert!(json.contains("\"base_damage\": 220000,"), "{json}");
    assert!(json.contains("\"schema_version\": 5,"), "{json}");
    assert!(json.contains("\"effect_time\": 12.5,"), "{json}");
    // The timestamps carry milliseconds (`.012Z`), so only a `.0` that ends a number counts.
    assert!(
        !json.contains(".0,") && !json.contains(".0\n"),
        "no `.0` number: {json}"
    );
}

#[test]
fn serialize_uses_shortest_round_trip_number_text_for_extreme_values() {
    let mut tl = new_timeline("numbers");
    tl.boss_ability_types = vec![BossAbilityType {
        base_damage: 1e21,
        ..typed_type()
    }];
    tl.freeform_notes = vec![FreeformNote {
        id: "n".to_string(),
        timestamp: 1e-7,
        lane_id: None,
        text: "t".to_string(),
    }];
    let json = serialize(&tl);
    assert!(json.contains("\"base_damage\": 1e+21,"), "{json}");
    assert!(json.contains("\"timestamp\": 1e-7,"), "{json}");
}

#[test]
fn serialize_matches_json_stringify_byte_for_byte() {
    let mut tl = new_timeline("Golden");
    tl.metadata.created_at = "2026-01-02T03:04:05.678Z".to_string();
    tl.metadata.updated_at = "2026-01-02T03:04:05.678Z".to_string();
    for (i, s) in tl.roster.iter_mut().enumerate() {
        s.id = format!("s{i}");
    }
    tl.roster[0].job = JobOrUnset::Job(Job::PLD);
    tl.roster[0].name_label = Some("Tank \"A\"".to_string());
    tl.roster[0].hp = Some(145_000.0);
    tl.roster[0].hp_manual = Some(false);
    tl.boss_ability_types = vec![typed_type()];
    tl.mitigation_instances = vec![MitigationInstance {
        id: "m1".to_string(),
        type_id: "pld.rampart".to_string(),
        player_slot_id: "s0".to_string(),
        effect_time: -5.0,
        target_slot_ids: vec!["s1".to_string()],
        charge_row: Some(1.0),
        coverage_overrides: vec![CoverageOverride {
            ability_instance_id: "i1".to_string(),
            mode: CoverageOverrideMode::ForceInclude,
        }],
        parent_instance_id: Some("m0".to_string()),
        held_duration_seconds: Some(7.5),
        end_after_seconds: None,
        only_slot_ids: None,
        crit: false,
        amount: None,
    }];
    tl.metadata.pre_pull_duration_sec = Some(15.0);
    tl.phases = vec![Phase {
        id: "p1".to_string(),
        start_time: 0.0,
        name: "Phase 1".to_string(),
        kind: Default::default(),
    }];
    tl.freeform_notes = vec![FreeformNote {
        id: "n1".to_string(),
        timestamp: 3.0,
        lane_id: Some("lane".to_string()),
        text: "line1\nline2".to_string(),
    }];
    // Expected text is the 2-space-indented, insertion-ordered form (`[]` for
    // empty arrays).
    let want = r#"{
  "schema_version": 5,
  "kind": "timeline",
  "metadata": {
    "name": "Golden",
    "boss_name": "Boss Name",
    "fight_duration_sec": 600,
    "pre_pull_duration_sec": 15,
    "created_at": "2026-01-02T03:04:05.678Z",
    "updated_at": "2026-01-02T03:04:05.678Z"
  },
  "roster": [
    {
      "id": "s0",
      "job": "PLD",
      "name_label": "Tank \"A\"",
      "hp": 145000,
      "hp_manual": false
    },
    {
      "id": "s1",
      "job": "unset"
    },
    {
      "id": "s2",
      "job": "unset"
    },
    {
      "id": "s3",
      "job": "unset"
    },
    {
      "id": "s4",
      "job": "unset"
    },
    {
      "id": "s5",
      "job": "unset"
    },
    {
      "id": "s6",
      "job": "unset"
    },
    {
      "id": "s7",
      "job": "unset"
    }
  ],
  "boss_ability_types": [
    {
      "id": "type-1",
      "name": "Death Sentence",
      "base_damage": 220000,
      "damage_type": "physical",
      "target_pattern": "targeted",
      "boss_targetable": true,
      "description": "test"
    }
  ],
  "boss_ability_instances": [],
  "mitigation_instances": [
    {
      "id": "m1",
      "type_id": "pld.rampart",
      "player_slot_id": "s0",
      "effect_time": -5,
      "target_slot_ids": [
        "s1"
      ],
      "charge_row": 1,
      "coverage_overrides": [
        {
          "ability_instance_id": "i1",
          "mode": "force_include"
        }
      ],
      "parent_instance_id": "m0",
      "held_duration_seconds": 7.5
    }
  ],
  "phases": [
    {
      "id": "p1",
      "start_time": 0,
      "name": "Phase 1"
    }
  ],
  "freeform_notes": [
    {
      "id": "n1",
      "timestamp": 3,
      "lane_id": "lane",
      "text": "line1\nline2"
    }
  ]
}"#;
    assert_eq!(serialize(&tl), want);
    // ...and it loads back unchanged (pld.rampart effect_time -5 within pre-pull 15).
    assert_eq!(de_ok(&serialize(&tl)), tl);
}

#[test]
fn optional_keys_are_omitted_when_absent() {
    let tl = new_timeline("x");
    let json = serialize(&tl);
    for key in [
        "name_label",
        "hp",
        "hp_manual",
        "description",
        "charge_row",
        "parent_instance_id",
        "held_duration_seconds",
        "lane_id",
    ] {
        assert!(!json.contains(&format!("\"{key}\"")), "{key} in {json}");
    }
    let mut tl = new_timeline("x");
    tl.metadata.pre_pull_duration_sec = None;
    assert!(!serialize(&tl).contains("pre_pull_duration_sec"));
}

#[test]
fn boss_timeline_export_matches_json_stringify_byte_for_byte() {
    let mut tl = make_typed_timeline();
    tl.boss_ability_types[0].description = None;
    let want = r#"{
  "schema_version": 5,
  "kind": "boss_timeline",
  "boss_name": "Lindwurm",
  "fight_duration_sec": 600,
  "boss_ability_types": [
    {
      "id": "type-1",
      "name": "Death Sentence",
      "base_damage": 220000,
      "damage_type": "physical",
      "target_pattern": "targeted",
      "boss_targetable": true
    }
  ],
  "boss_ability_instances": [
    {
      "id": "inst-1",
      "type_id": "type-1",
      "effect_time": 120,
      "target_slot_ids": [],
      "no_full_heal_slot_ids": [],
      "observed_damage": []
    }
  ],
  "phases": [
    {
      "id": "phase-1",
      "start_time": 0,
      "name": "Phase 1"
    },
    {
      "id": "phase-2",
      "start_time": 105,
      "name": "Adds"
    }
  ]
}"#;
    assert_eq!(serialize_boss_timeline(&tl), want);
}

#[test]
fn every_optional_field_survives_a_round_trip() {
    let mut tl = new_timeline("full");
    tl.roster[0].job = JobOrUnset::Job(Job::WAR);
    tl.roster[0].name_label = Some("Main".to_string());
    tl.roster[0].hp = Some(148_000.0);
    tl.roster[0].hp_manual = Some(true);
    tl.boss_ability_types = vec![typed_type()];
    tl.boss_ability_instances = vec![BossAbilityInstance {
        id: "i1".to_string(),
        type_id: "type-1".to_string(),
        effect_time: 10.0,
        target_slot_ids: vec![tl.roster[0].id.clone()],
        no_full_heal_slot_ids: vec![tl.roster[1].id.clone()],
        observed_damage: vec![ObservedDamageEntry {
            source_label: "pull".to_string(),
            imported_at: "2026-01-01T00:00:00.000Z".to_string(),
            damage_per_player: vec![1.5, 2.0],
        }],
        overrides: Default::default(),
        label: None,
        series: None,
    }];
    tl.metadata.pre_pull_duration_sec = Some(10.0);
    tl.mitigation_instances = vec![MitigationInstance {
        id: "m1".to_string(),
        type_id: "war.rampart".to_string(),
        player_slot_id: tl.roster[0].id.clone(),
        effect_time: -2.5,
        target_slot_ids: vec![tl.roster[1].id.clone()],
        charge_row: Some(2.0),
        coverage_overrides: vec![CoverageOverride {
            ability_instance_id: "i1".to_string(),
            mode: CoverageOverrideMode::ForceExclude,
        }],
        parent_instance_id: Some("m0".to_string()),
        held_duration_seconds: Some(12.0),
        end_after_seconds: None,
        only_slot_ids: None,
        crit: false,
        amount: None,
    }];
    tl.phases = vec![
        Phase {
            id: "p1".to_string(),
            start_time: 0.0,
            name: "A".to_string(),
            kind: Default::default(),
        },
        Phase {
            id: "p2".to_string(),
            start_time: 100.0,
            name: "B".to_string(),
            kind: Default::default(),
        },
    ];
    tl.freeform_notes = vec![
        FreeformNote {
            id: "n1".to_string(),
            timestamp: -4.0,
            lane_id: Some("l".to_string()),
            text: "  keep  spaces\n".to_string(),
        },
        FreeformNote {
            id: "n2".to_string(),
            timestamp: 4.0,
            lane_id: None,
            text: String::new(),
        },
    ];
    assert_eq!(de_ok(&serialize(&tl)), tl);
}

#[test]
fn the_size_gate_counts_utf16_code_units_not_bytes() {
    // 4,000,000 euro signs: 12 MB of UTF-8 but only 4M UTF-16 units -> not too
    // large (it fails later, as a validation/schema error, not the size gate).
    let json = format!("{{\"_\": \"{}\"}}", "\u{20ac}".repeat(4_000_000));
    assert!(json.len() > MAX_IMPORT_CHARS);
    assert!(matches!(
        de_err(&json),
        TimelineFileError::SchemaVersion { .. }
    ));
    // 5,300,000 emoji = 10.6M UTF-16 units (> max) in 21 MB of UTF-8 -> too large,
    // reporting the UTF-16 length (as `utf16_len` counts it).
    let json = format!("{{\"_\": \"{}\"}}", "\u{1f600}".repeat(5_300_000));
    let units = 10_600_000 + "{\"_\": \"\"}".len();
    assert_eq!(
        de_err(&json).to_string(),
        format!("Invalid timeline at $: file is too large ({units} chars; max {MAX_IMPORT_CHARS})")
    );
}

#[test]
fn a_file_of_exactly_max_import_chars_passes_the_gate() {
    let prefix = "{\"_\": \"";
    let suffix = "\"}";
    let pad = MAX_IMPORT_CHARS - prefix.len() - suffix.len();
    let json = format!("{prefix}{}{suffix}", "x".repeat(pad));
    assert_eq!(json.len(), MAX_IMPORT_CHARS);
    assert!(matches!(
        de_err(&json),
        TimelineFileError::SchemaVersion { .. }
    ));
    let json = format!("{prefix}{}{suffix}", "x".repeat(pad + 1));
    assert!(matches!(
        de_err(&json),
        TimelineFileError::Validation { .. }
    ));
}

#[test]
fn name_truncation_counts_utf16_units_and_never_splits_a_surrogate_pair() {
    // 79 ASCII + one emoji (2 units) straddles the 80-unit limit: the whole emoji is
    // dropped (a lone surrogate cannot be held in a Rust string).
    let name = format!("{}\u{1f600}tail", "a".repeat(79));
    let json = tl_json(|v| v["metadata"]["name"] = json!(name));
    assert_eq!(de_ok(&json).metadata.name, "a".repeat(79));
    // 78 ASCII + emoji fits exactly in 80 units.
    let name = format!("{}\u{1f600}tail", "a".repeat(78));
    let json = tl_json(|v| v["metadata"]["name"] = json!(name));
    assert_eq!(
        de_ok(&json).metadata.name,
        format!("{}\u{1f600}", "a".repeat(78))
    );
}

#[test]
fn names_are_trimmed_after_truncation_with_the_trim_whitespace_set() {
    let name = format!("{}   tail", "a".repeat(77));
    let json = tl_json(|v| v["metadata"]["name"] = json!(name));
    assert_eq!(de_ok(&json).metadata.name, "a".repeat(77));
}

#[test]
fn error_messages_have_the_expected_text() {
    let e = TimelineFileError::SchemaVersion {
        file_version: Some(json!(99)),
    };
    assert_eq!(
        e.to_string(),
        "Unsupported timeline schema version: 99. This app reads version 5."
    );
    let none = TimelineFileError::SchemaVersion { file_version: None };
    assert_eq!(
        none.to_string(),
        "Unsupported timeline schema version: undefined. This app reads version 5."
    );
    let s = TimelineFileError::SchemaVersion {
        file_version: Some(json!("2")),
    };
    assert_eq!(
        s.to_string(),
        "Unsupported timeline schema version: 2. This app reads version 5."
    );
    let n = TimelineFileError::SchemaVersion {
        file_version: Some(Value::Null),
    };
    assert!(n.to_string().contains("version: null."));
    let a = TimelineFileError::SchemaVersion {
        file_version: Some(json!([1, null, [2, 3]])),
    };
    assert!(a.to_string().contains("version: 1,,2,3."));
    let o = TimelineFileError::SchemaVersion {
        file_version: Some(json!({})),
    };
    assert!(o.to_string().contains("version: [object Object]."));
    let f = TimelineFileError::SchemaVersion {
        file_version: Some(json!(1.5)),
    };
    assert!(f.to_string().contains("version: 1.5."));
    let v = TimelineFileError::Validation {
        path: "$.a".to_string(),
        reason: "bad".to_string(),
    };
    assert_eq!(v.to_string(), "Invalid timeline at $.a: bad");
    let k = TimelineFileError::KindMismatch {
        file_kind: None,
        expected_kind: "timeline".to_string(),
    };
    assert_eq!(k.to_string(), "This file is not a timeline.");
    let k = TimelineFileError::KindMismatch {
        file_kind: None,
        expected_kind: "boss_timeline".to_string(),
    };
    assert_eq!(k.to_string(), "This file is not a boss-timeline export.");
}

#[test]
fn schema_version_accepts_any_json_spelling_of_2_3_or_4() {
    for spelling in [
        "2", "2.0", "2e0", "20e-1", "3", "3.0", "3e0", "30e-1", "4", "4.0", "4e0", "40e-1",
    ] {
        let json = format!("{{\"schema_version\": {spelling}, \"kind\": \"timeline\"}}");
        // Passes both gates, then fails field validation on the missing arrays.
        assert!(
            matches!(de_err(&json), TimelineFileError::Validation { .. }),
            "{spelling}"
        );
    }
    for text in [r#""2""#, r#""3""#, r#""4""#] {
        assert!(matches!(
            de_err(&format!(
                "{{\"schema_version\": {text}, \"kind\": \"timeline\"}}"
            )),
            TimelineFileError::SchemaVersion { .. }
        ));
    }
    assert!(matches!(
        de_err("[1, 2]"),
        TimelineFileError::SchemaVersion { file_version: None }
    ));
}

#[test]
fn validation_error_texts_have_the_expected_reasons() {
    let reason = |json: String| validation(de_err(&json)).1;
    assert_eq!(
        reason(tl_json(|v| v["boss_ability_types"] = json!({}))),
        "expected an array"
    );
    assert_eq!(
        reason(tl_json(|v| v["metadata"] = json!(1))),
        "expected an object"
    );
    assert_eq!(
        reason(tl_json(|v| v["metadata"]["name"] = json!(1))),
        "expected a string"
    );
    assert_eq!(
        reason(tl_json(|v| v["metadata"]["fight_duration_sec"] = json!("x"))),
        "expected a finite number"
    );
    assert_eq!(
        reason(tl_json(|v| v["metadata"]["fight_duration_sec"] = json!(0.5))),
        "must be >= 1"
    );
    assert_eq!(
        reason(tl_json(
            |v| v["metadata"]["pre_pull_duration_sec"] = json!(-1)
        )),
        "must be >= 0"
    );
    assert_eq!(
        reason(tl_json(|v| v["roster"][1]["job"] = json!("NOPE"))),
        "must be a known job or 'unset'"
    );
    assert_eq!(
        reason(tl_json(|v| v["roster"][1]["hp"] = json!(-1))),
        "must be >= 0"
    );
    assert_eq!(
        reason(tl_json(|v| v["roster"][1]["hp_manual"] = json!(1))),
        "expected a boolean"
    );
    assert_eq!(
        reason(tl_json(|v| v["roster"] = json!([1]))),
        "must have exactly 8 slots (got 1)"
    );
    let mut t = boss_type("t", "X");
    t["damage_type"] = json!("holy");
    assert_eq!(
        reason(tl_json(|v| v["boss_ability_types"] = json!([t]))),
        "must be one of magical, physical, unaspected"
    );
    let mut t = boss_type("t", "X");
    t["target_pattern"] = json!("x");
    assert_eq!(
        reason(tl_json(|v| v["boss_ability_types"] = json!([t]))),
        "must be one of raidwide, targeted, stack"
    );
    assert_eq!(
        reason(tl_json(
            |v| v["boss_ability_types"] = json!([boss_type("t", "  ")])
        )),
        "must not be empty"
    );
    let mut m = mit_json("m", "s", 0.0);
    m["coverage_overrides"] = json!([{"ability_instance_id": "a", "mode": "sometimes"}]);
    let (path, why) = validation(de_err(&tl_json(|v| v["mitigation_instances"] = json!([m]))));
    assert_eq!(path, "$.mitigation_instances[0].coverage_overrides[0].mode");
    assert_eq!(why, "must be one of force_include, force_exclude");
    let types: Vec<Value> = (0..=MAX_BOSS_ABILITY_TYPES)
        .map(|i| boss_type(&format!("t{i}"), &format!("T{i}")))
        .collect();
    assert_eq!(
        reason(tl_json(|v| v["boss_ability_types"] = json!(types))),
        "must have at most 200 entries (got 201)"
    );
    // negative pre-pull edge: the lower bound prints as `0`, not `-0`
    assert_eq!(
        reason(tl_json(|v| {
            v["mitigation_instances"] = json!([mit_json("m", "s", -1.0)]);
        })),
        "must be >= 0"
    );
    let (path, why) = validation(de_err(&with_pre_pull(
        Some(5.0),
        vec![pre_pull_mit_at(-10.0)],
    )));
    assert_eq!(path, "$.mitigation_instances[0].effect_time");
    assert_eq!(why, "must be >= -5");
    let dup = json!([mit_json("m1", "s", 3.0), mit_json("m2", "s", 3.0)]);
    let (path, why) = validation(de_err(&tl_json(|v| v["mitigation_instances"] = dup)));
    assert_eq!(path, "$.mitigation_instances[1]");
    assert_eq!(
        why,
        "duplicates $.mitigation_instances[0]: another mitigation instance on the same slot, type, and effect_time"
    );
    let (path, why) = validation(de_err(&tl_json(|v| {
        v["boss_ability_types"] = json!([boss_type("a", "X"), boss_type("b", "x")]);
    })));
    assert_eq!(path, "$.boss_ability_types[1].name");
    assert_eq!(
        why,
        "duplicates $.boss_ability_types[0].name (case-insensitive)"
    );
}

#[test]
fn the_same_name_is_allowed_across_kinds_but_not_within_one() {
    let mut buster = tank_buster_type("targeted", json!({}));
    buster["id"] = json!("b");
    buster["name"] = json!("X");
    let plain = boss_type("a", "X");
    let across = tl_json(|v| v["boss_ability_types"] = json!([plain.clone(), buster.clone()]));
    assert!(de(&across).is_ok());

    let mut other = buster.clone();
    other["id"] = json!("c");
    other["name"] = json!("x");
    let (path, _) = validation(de_err(&tl_json(|v| {
        v["boss_ability_types"] = json!([plain, buster, other]);
    })));
    assert_eq!(path, "$.boss_ability_types[2].name");
}

#[test]
fn array_element_paths_are_indexed() {
    let mut inst = full_boss_inst("i", "t", 1.0);
    inst["target_slot_ids"] = json!(["ok", 5]);
    let (path, _) = validation(de_err(&tl_json(|v| {
        v["boss_ability_types"] = json!([boss_type("t", "T")]);
        v["boss_ability_instances"] = json!([inst]);
    })));
    assert_eq!(path, "$.boss_ability_instances[0].target_slot_ids[1]");
    let mut inst = full_boss_inst("i", "t", 1.0);
    inst["observed_damage"] =
        json!([{"source_label": "a", "imported_at": "b", "damage_per_player": [1, "x"]}]);
    let (path, _) = validation(de_err(&tl_json(|v| {
        v["boss_ability_types"] = json!([boss_type("t", "T")]);
        v["boss_ability_instances"] = json!([inst]);
    })));
    assert_eq!(
        path,
        "$.boss_ability_instances[0].observed_damage[0].damage_per_player[1]"
    );
}

#[test]
fn first_error_wins_in_the_fixed_evaluation_order() {
    // Caps are checked before anything else is validated.
    let types: Vec<Value> = (0..=MAX_BOSS_ABILITY_TYPES)
        .map(|i| boss_type(&format!("t{i}"), &format!("T{i}")))
        .collect();
    let (path, _) = validation(de_err(&tl_json(|v| {
        v["boss_ability_types"] = json!(types);
        remove_key(&mut v["metadata"], "name");
    })));
    assert_eq!(path, "$.boss_ability_types");
    // metadata is validated before the boss types.
    let (path, _) = validation(de_err(&tl_json(|v| {
        v["metadata"]["name"] = json!(1);
        v["boss_ability_types"] = json!([boss_type("t", "")]);
    })));
    assert_eq!(path, "$.metadata.name");
    // The roster is validated AFTER mits/phases, freeform notes last.
    let (path, _) = validation(de_err(&tl_json(|v| {
        v["roster"] = json!([]);
        v["phases"] = json!([phase_json_v("p", -1.0, "x")]);
    })));
    assert_eq!(path, "$.phases[0].start_time");
    let (path, _) = validation(de_err(&tl_json(|v| {
        v["roster"] = json!([]);
        v["freeform_notes"] = json!({});
    })));
    assert_eq!(path, "$.roster");
    let (path, _) = validation(de_err(&tl_json(|v| v["freeform_notes"] = json!({}))));
    assert_eq!(path, "$.freeform_notes");
    // Within a boss type: name is read before id; within a phase: name before id.
    let (path, _) = validation(de_err(&tl_json(|v| {
        v["boss_ability_types"] = json!([{"id": 1}]);
    })));
    assert_eq!(path, "$.boss_ability_types[0].name");
    let (path, _) = validation(de_err(&tl_json(|v| v["phases"] = json!([{"id": 1}]))));
    assert_eq!(path, "$.phases[0].name");
    // Within a mit: effect_time is read before id.
    let (path, _) = validation(de_err(&tl_json(|v| {
        v["mitigation_instances"] = json!([{"id": 1}]);
    })));
    assert_eq!(path, "$.mitigation_instances[0].effect_time");
}

#[test]
fn culls_mit_instances_and_phases_past_the_duration_but_keeps_a_single_phase() {
    let json = tl_json(|v| {
        v["metadata"]["fight_duration_sec"] = json!(100);
        v["mitigation_instances"] =
            json!([mit_json("keep", "s", 100.0), mit_json("drop", "s", 100.5)]);
        v["phases"] = json!([phase_json_v("a", 0.0, "A"), phase_json_v("b", 100.0, "B")]);
    });
    let out = de_ok(&json);
    assert_eq!(out.mitigation_instances.len(), 1);
    assert_eq!(out.mitigation_instances[0].id, "keep");
    // phase.start_time < clamped: the phase starting AT the end is dropped, and the
    // single survivor is NOT collapsed to [].
    assert_eq!(out.phases.len(), 1);
    assert_eq!(out.phases[0].id, "a");
}

#[test]
fn optional_mit_fields_validate_and_charge_row_is_kept_as_a_number() {
    let mut m = mit_json("m", "s", 1.0);
    m["charge_row"] = json!(-1);
    assert_eq!(
        validation(de_err(&tl_json(|v| v["mitigation_instances"] = json!([m])))).0,
        "$.mitigation_instances[0].charge_row"
    );
    let mut m = mit_json("m", "s", 1.0);
    m["held_duration_seconds"] = json!(-1);
    assert_eq!(
        validation(de_err(&tl_json(|v| v["mitigation_instances"] = json!([m])))).0,
        "$.mitigation_instances[0].held_duration_seconds"
    );
    let mut m = mit_json("m", "s", 1.0);
    m["charge_row"] = json!(1.9);
    m["parent_instance_id"] = json!("p");
    let out = de_ok(&tl_json(|v| v["mitigation_instances"] = json!([m])));
    assert_eq!(out.mitigation_instances[0].charge_row, Some(1.9));
    assert_eq!(
        out.mitigation_instances[0].parent_instance_id.as_deref(),
        Some("p")
    );
}

#[test]
fn charge_row_keeps_any_non_negative_number() {
    for n in [
        json!(1.5),
        json!(4_294_967_296_u64),
        json!(1e10),
        json!(1e-300),
    ] {
        let mut m = mit_json("m", "s", 1.0);
        m["charge_row"] = n.clone();
        let out = de_ok(&tl_json(|v| v["mitigation_instances"] = json!([m])));
        assert_eq!(out.mitigation_instances[0].charge_row, n.as_f64());
    }
}

#[test]
fn freeform_note_text_is_not_sanitized_and_negative_timestamps_load() {
    let json = tl_json(|v| {
        v["freeform_notes"] =
            json!([{"id": "n", "timestamp": -3, "text": "\u{202e}  raw \u{7}", "lane_id": "x"}]);
    });
    let n = &de_ok(&json).freeform_notes[0];
    assert_eq!(n.timestamp, -3.0);
    assert_eq!(n.text, "\u{202e}  raw \u{7}");
    assert_eq!(n.lane_id.as_deref(), Some("x"));
}

#[test]
fn hp_zero_is_kept_and_unset_slots_ignore_hp_but_still_validate_it() {
    let out = de_ok(&with_slot0(json!({"hp": 0, "hp_manual": true})));
    assert_eq!(out.roster[0].hp, Some(0.0));
    // hp_manual present with no hp: resolve the default.
    let out = de_ok(&with_slot0(json!({"hp_manual": true})));
    assert_eq!(out.roster[0].hp, Some(100_000.0));
    assert_eq!(out.roster[0].hp_manual, Some(true));
    // An unset slot's hp is dropped...
    let json = tl_json(|v| v["roster"][2]["hp"] = json!(5));
    let out = de_ok(&json);
    assert_eq!(out.roster[2].hp, None);
    // ...but a bad one is still rejected.
    let json = tl_json(|v| v["roster"][2]["hp"] = json!(-5));
    assert_eq!(validation(de_err(&json)).0, "$.roster[2].hp");
}

#[test]
fn new_timeline_has_the_default_values() {
    let tl = new_timeline("My Plan");
    assert_eq!(tl.schema_version, 5);
    assert_eq!(tl.kind, "timeline");
    assert_eq!(tl.metadata.name, "My Plan");
    assert_eq!(tl.metadata.boss_name, "Boss Name");
    assert_eq!(tl.metadata.fight_duration_sec, 600.0);
    assert_eq!(tl.metadata.pre_pull_duration_sec, Some(0.0));
    assert_eq!(tl.metadata.created_at, tl.metadata.updated_at);
    assert_eq!(tl.metadata.created_at.len(), 24);
    assert!(tl.roster.iter().all(|s| s.job == JobOrUnset::Unset
        && s.name_label.is_none()
        && s.hp.is_none()
        && s.hp_manual.is_none()));
    let mut ids: Vec<&str> = tl.roster.iter().map(|s| s.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 8);
    assert!(
        tl.boss_ability_types.is_empty()
            && tl.boss_ability_instances.is_empty()
            && tl.mitigation_instances.is_empty()
            && tl.phases.is_empty()
            && tl.freeform_notes.is_empty()
    );
}

#[test]
fn duplicate_json_keys_take_the_last_value_like_json_parse() {
    let json = r#"{"schema_version": 1, "schema_version": 2, "kind": "timeline"}"#;
    // Passes both gates (last duplicate wins), then fails field validation.
    assert!(matches!(de_err(json), TimelineFileError::Validation { .. }));
}

#[test]
fn numbers_survive_a_serialize_deserialize_round_trip_bit_for_bit() {
    // Shortest-round-trip output + a correctly rounded parse (serde_json's
    // `float_roundtrip` feature) means every finite double comes back unchanged.
    for x in [
        0.1,
        0.1 + 0.2,
        1e-7,
        5e-324,
        123_456.789,
        171_646_604_798.265_62,
        f64::MAX,
        -4.35,
        2.225_073_858_507_201_4e-308,
    ] {
        let mut tl = new_timeline("n");
        tl.freeform_notes = vec![FreeformNote {
            id: "n".to_string(),
            timestamp: x,
            lane_id: None,
            text: String::new(),
        }];
        let back = de_ok(&serialize(&tl));
        assert_eq!(
            back.freeform_notes[0].timestamp.to_bits(),
            x.to_bits(),
            "{x:e}"
        );
    }
}

#[test]
fn seventeen_digit_times_load_bit_exact_like_json_parse() {
    // Without serde_json's `float_roundtrip` the default parser can land 1 ULP off
    // (20.576999999999998 reads back as 20.577), which moves a hit across an
    // inclusive Rampart-window boundary.
    let json = tl_json(|v| {
        v["boss_ability_types"] = json!([boss_type("t1", "T")]);
        v["boss_ability_instances"] = json!([boss_inst("i1", "t1", 20.576999999999998)]);
    });
    let out = de_ok(&json);
    assert_eq!(
        out.boss_ability_instances[0].effect_time,
        20.576999999999998
    );
    assert_ne!(out.boss_ability_instances[0].effect_time, 20.577);
}

// ─── Mind ───────────────────────────────────────────────────────────────────

fn healer_slot0(extra: Value) -> String {
    let mut slot = json!({"job": "SCH", "hp": 120_000, "hp_manual": true});
    for (k, val) in extra.as_object().expect("object") {
        slot[k] = val.clone();
    }
    with_slot0(slot)
}

#[test]
fn mind_on_a_healer_slot_round_trips_and_is_written_after_hp_manual() {
    let tl = de_ok(&healer_slot0(json!({"mind": 7000})));
    assert_eq!(tl.roster[0].mind, Some(7000.0));
    let out = serialize(&tl);
    let hp_manual = out.find("\"hp_manual\"").expect("hp_manual");
    let mind = out.find("\"mind\": 7000").expect("mind");
    assert!(mind > hp_manual, "{out}");
    assert_eq!(de_ok(&out).roster[0].mind, Some(7000.0));
}

#[test]
fn mind_is_not_clamped_at_load() {
    let tl = de_ok(&healer_slot0(json!({"mind": 99_999.5})));
    assert_eq!(tl.roster[0].mind, Some(99_999.5));
}

#[test]
fn a_negative_mind_is_rejected_at_the_mind_path() {
    let e = validation(de_err(&healer_slot0(json!({"mind": -1}))));
    assert_eq!(
        e,
        ("$.roster[0].mind".to_string(), "must be >= 0".to_string())
    );
}

#[test]
fn a_non_numeric_mind_is_rejected() {
    assert!(is_validation(de(&healer_slot0(json!({"mind": "high"})))));
}

#[test]
fn mind_on_a_non_healer_slot_is_dropped_without_error() {
    let tl = de_ok(&with_slot0(
        json!({"job": "PLD", "hp": 300_000, "mind": 7000}),
    ));
    assert_eq!(tl.roster[0].mind, None);
    assert!(!serialize(&tl).contains("\"mind\""));
    // An unset slot drops it too.
    let unset = tl_json(|v| v["roster"][0]["mind"] = json!(7000));
    assert_eq!(de_ok(&unset).roster[0].mind, None);
}

#[test]
fn a_rank_key_from_an_older_file_is_ignored_and_not_written_back() {
    for value in [json!(3), json!(9), json!(-1), json!("2")] {
        let mut m = mit_json("m", "s", 1.0);
        m["rank"] = value.clone();
        let tl = de_ok(&tl_json(|v| v["mitigation_instances"] = json!([m])));
        assert_eq!(tl.mitigation_instances.len(), 1, "{value}");
        assert!(!serialize(&tl).contains("\"rank\""), "{value}");
    }
}

#[test]
fn a_file_without_mind_reserializes_byte_identically() {
    let mut tl = new_timeline("Plain");
    tl.roster[4] = PlayerSlot {
        hp: Some(205_000.0),
        hp_manual: Some(false),
        ..PlayerSlot::new("s4", Job::WHM)
    };
    tl.mitigation_instances = vec![MitigationInstance {
        id: "m1".to_string(),
        type_id: "whm.temperance".to_string(),
        player_slot_id: "s4".to_string(),
        effect_time: 12.0,
        ..Default::default()
    }];
    let json = serialize(&tl);
    assert!(!json.contains("\"mind\""));
    assert_eq!(serialize(&de_ok(&json)), json);
}

// ─── Strength ───────────────────────────────────────────────────────────────

fn tank_slot0(extra: Value) -> String {
    let mut slot = json!({"job": "WAR", "hp": 300_000, "hp_manual": true});
    for (k, val) in extra.as_object().expect("object") {
        slot[k] = val.clone();
    }
    with_slot0(slot)
}

#[test]
fn strength_on_a_tank_slot_round_trips_and_is_written_after_the_mind_keys() {
    let tl = de_ok(&tank_slot0(
        json!({"strength": 6127, "strength_manual": true}),
    ));
    assert_eq!(tl.roster[0].strength, Some(6127.0));
    assert_eq!(tl.roster[0].strength_manual, Some(true));
    let out = serialize(&tl);
    let hp_manual = out.find("\"hp_manual\"").expect("hp_manual");
    let strength = out.find("\"strength\": 6127").expect("strength");
    let flag = out.find("\"strength_manual\": true").expect("flag");
    assert!(hp_manual < strength && strength < flag, "{out}");
    let back = de_ok(&out);
    assert_eq!(back.roster[0].strength, Some(6127.0));
    assert_eq!(back.roster[0].strength_manual, Some(true));
    assert_eq!(serialize(&back), out);
}

#[test]
fn a_tank_without_a_strength_writes_no_strength_key() {
    let tl = de_ok(&tank_slot0(json!({})));
    assert_eq!(tl.roster[0].strength, None);
    let out = serialize(&tl);
    assert!(!out.contains("strength"), "{out}");
    assert_eq!(serialize(&de_ok(&out)), out);
}

#[test]
fn strength_is_not_clamped_at_load() {
    let tl = de_ok(&tank_slot0(json!({"strength": 99_999.5})));
    assert_eq!(tl.roster[0].strength, Some(99_999.5));
}

#[test]
fn a_negative_strength_is_rejected_at_the_strength_path() {
    let e = validation(de_err(&tank_slot0(json!({"strength": -1}))));
    assert_eq!(
        e,
        (
            "$.roster[0].strength".to_string(),
            "must be >= 0".to_string()
        )
    );
}

#[test]
fn a_non_numeric_strength_or_flag_is_rejected() {
    assert!(is_validation(de(&tank_slot0(json!({"strength": "x"})))));
    assert!(is_validation(de(&tank_slot0(
        json!({"strength": 6127, "strength_manual": "yes"})
    ))));
}

#[test]
fn strength_on_a_non_tank_slot_is_dropped_without_error() {
    let tl = de_ok(&healer_slot0(
        json!({"strength": 6127, "strength_manual": true}),
    ));
    assert_eq!(
        (tl.roster[0].strength, tl.roster[0].strength_manual),
        (None, None)
    );
    assert!(!serialize(&tl).contains("strength"));
    // An unset slot drops it too.
    let unset = tl_json(|v| v["roster"][0]["strength"] = json!(6127));
    assert_eq!(de_ok(&unset).roster[0].strength, None);
}

#[test]
fn strength_on_a_version_2_file_loads_and_is_written_as_version_5() {
    let (tl, summary) = de_summary(&v2_file(|v| {
        let id = v["roster"][0]["id"].clone();
        v["roster"][0] = json!({"id": id, "job": "PLD", "hp": 300_000, "hp_manual": true});
    }));
    assert_eq!(summary.from_version, 2);
    assert_eq!(tl.roster[0].strength, None);
    assert!(!serialize(&tl).contains("strength"));
}

#[test]
fn a_file_with_a_strength_keeps_its_other_slots_byte_for_byte() {
    let mut tl = new_timeline("Tanks");
    tl.roster[0] = PlayerSlot {
        hp: Some(325_000.0),
        hp_manual: Some(false),
        strength: Some(6_127.0),
        strength_manual: Some(false),
        ..PlayerSlot::new("s0", Job::WAR)
    };
    tl.roster[1] = PlayerSlot {
        hp: Some(325_000.0),
        hp_manual: Some(false),
        ..PlayerSlot::new("s1", Job::PLD)
    };
    let json = serialize(&tl);
    assert_eq!(json.matches("\"strength\"").count(), 1);
    let back = de_ok(&json);
    assert_eq!(back.roster[0], tl.roster[0]);
    assert_eq!(back.roster[1], tl.roster[1]);
    assert_eq!(serialize(&back), json);
}

// ─── Schema versions 3 and 4 ────────────────────────────────────────────────

const PLAIN_V2: &str = include_str!("../../../tests/fixtures/plain_timeline_v2.fftl");

fn de_summary(json: &str) -> (TimelineFile, UpgradeSummary) {
    deserialize_with_summary(json, &empty_defaults()).expect("expected the file to load")
}

fn v2_file(f: impl FnOnce(&mut Value)) -> String {
    tl_json(|v| {
        v["schema_version"] = json!(2);
        f(v);
    })
}

#[test]
fn a_current_version_file_loads_with_an_empty_summary() {
    let (tl, summary) = de_summary(&serialize(&new_timeline("x")));
    assert_eq!(tl.schema_version, 5);
    assert_eq!(summary, UpgradeSummary::default());
    assert!(!summary.upgraded());
}

#[test]
fn a_version_2_file_loads_as_version_5_and_is_written_as_5() {
    let (tl, summary) = de_summary(&v2_file(|_| {}));
    assert_eq!(tl.schema_version, 5);
    assert_eq!(summary.from_version, 2);
    assert!(summary.upgraded());
    assert!(serialize(&tl).contains("\"schema_version\": 5,"));
}

#[test]
fn deserialize_is_deserialize_with_summary_without_the_summary() {
    let json = v2_file(|v| {
        v["mitigation_instances"] = json!([mit_json("m", "s", 1.0)]);
    });
    assert_eq!(de_ok(&json), de_summary(&json).0);
}

#[test]
fn an_older_plain_file_loads_and_reserializes_as_the_same_file_at_version_5() {
    let (tl, summary) = de_summary(PLAIN_V2);
    assert_eq!(
        summary,
        UpgradeSummary {
            from_version: 2,
            ..UpgradeSummary::default()
        }
    );
    assert_eq!(
        serialize(&tl),
        // Windows checkouts may store the fixture with CRLF line endings.
        PLAIN_V2.replace("\r\n", "\n").replacen(
            "\"schema_version\": 2,",
            "\"schema_version\": 5,",
            1
        )
    );
}

const PLAIN_V3: &str = include_str!("../../../tests/fixtures/plain_timeline.fftl");

#[test]
fn a_version_3_file_loads_and_reserializes_with_only_its_version_changed() {
    let (tl, summary) = de_summary(PLAIN_V3);
    assert_eq!(
        summary,
        UpgradeSummary {
            from_version: 3,
            ..UpgradeSummary::default()
        }
    );
    assert!(summary.upgraded());
    assert_eq!(tl.schema_version, 5);
    let out = serialize(&tl);
    assert_eq!(
        out,
        // Windows checkouts may store the fixture with CRLF line endings.
        PLAIN_V3.replace("\r\n", "\n").replacen(
            "\"schema_version\": 3,",
            "\"schema_version\": 5,",
            1
        )
    );
    // Reading the saved file back is a no-op upgrade and writes the same bytes.
    let (again, second) = de_summary(&out);
    assert_eq!(second, UpgradeSummary::default());
    assert_eq!(again, tl);
    assert_eq!(serialize(&again), out);
}

#[test]
fn a_version_4_file_with_every_new_field_round_trips() {
    let mut tl = make_typed_timeline();
    tl.boss_ability_types[0].alias = Some("DS".to_string());
    tl.boss_ability_types[0].multi_hit = Some(MultiHit {
        hits: 3,
        hit_spacing_sec: 2.0,
    });
    tl.boss_ability_instances[0].overrides = BossInstanceOverrides {
        base_damage: Some(5000.0),
        damage_type: Some(DamageType::Magical),
        target_pattern: Some(TargetPattern::Stack),
        boss_targetable: Some(false),
        all_tanks: None,
    };
    tl.phases[1].kind = PhaseKind::Intermission;
    let out = serialize(&tl);
    assert!(out.starts_with("{\n  \"schema_version\": 5,"), "{out}");
    let (back, summary) = de_summary(&out);
    assert_eq!(summary, UpgradeSummary::default());
    assert_eq!(back, tl);
    assert_eq!(serialize(&back), out);
}

#[test]
fn a_version_3_boss_timeline_loads_as_version_5() {
    let json = boss_file(|v| {
        v["schema_version"] = json!(3);
        v["boss_ability_types"] = json!([boss_type("t1", "Hit")]);
        v["boss_ability_instances"] = json!([full_boss_inst("i1", "t1", 12.5)]);
    });
    let boss = deserialize_boss_timeline(&json).expect("loads");
    assert_eq!(boss.schema_version, 5);
    assert_eq!(boss.boss_ability_instances[0].effect_time, 12.5);
}

#[test]
fn a_version_2_boss_timeline_loads_unchanged() {
    let json = boss_file(|v| {
        v["schema_version"] = json!(2);
        v["boss_ability_types"] = json!([boss_type("t1", "Hit")]);
        v["boss_ability_instances"] = json!([full_boss_inst("i1", "t1", 12.5)]);
    });
    let boss = deserialize_boss_timeline(&json).expect("loads");
    assert_eq!(boss.schema_version, 5);
    assert_eq!(boss.boss_name, "Lindwurm");
    assert_eq!(boss.boss_ability_instances[0].effect_time, 12.5);
    let boss3 = deserialize_boss_timeline(&boss_file(|v| {
        v["boss_ability_types"] = json!([boss_type("t1", "Hit")]);
        v["boss_ability_instances"] = json!([full_boss_inst("i1", "t1", 12.5)]);
    }))
    .expect("loads");
    assert_eq!(boss, boss3);
}

#[test]
fn boss_timelines_of_other_versions_are_rejected() {
    for version in [0, 1, 6] {
        let json = boss_file(|v| v["schema_version"] = json!(version));
        assert!(
            matches!(boss_de_err(&json), TimelineFileError::SchemaVersion { .. }),
            "{version}"
        );
    }
}

#[test]
fn a_version_2_rank_is_gone_after_a_save() {
    let mut m = mit_json("m", "s", 1.0);
    m["rank"] = json!(3);
    let (tl, _) = de_summary(&v2_file(|v| v["mitigation_instances"] = json!([m])));
    assert!(!serialize(&tl).contains("rank"));
}

#[test]
fn an_upgraded_file_is_validated_after_the_upgrade() {
    // A Finish at 60 with rank 3 and a Seraphism cast with an Accession child.
    let mut finish = mit_json("f", "s1", 60.0);
    finish["type_id"] = json!("dnc.improvised_finish");
    finish["rank"] = json!(3);
    finish["charge_row"] = json!(0);
    let mut accession = mit_json("a", "s0", 14.0);
    accession["type_id"] = json!("sch.accession");
    accession["parent_instance_id"] = json!("sp");
    accession["charge_row"] = json!(0);
    let mut seraphism = mit_json("sp", "s0", 10.0);
    seraphism["type_id"] = json!("sch.seraphism");
    let (tl, summary) = de_summary(&v2_file(|v| {
        v["mitigation_instances"] = json!([seraphism, accession, finish]);
    }));
    let by_id = |id: &str| {
        tl.mitigation_instances
            .iter()
            .find(|m| m.id == id)
            .unwrap_or_else(|| panic!("no instance {id}"))
    };
    assert_eq!(by_id("a").type_id, "sch.concitation");
    assert_eq!(by_id("a").parent_instance_id, None);
    assert_eq!(by_id("a").charge_row, None);
    assert_eq!(by_id("f-improvisation").type_id, "dnc.improvisation");
    assert_eq!(by_id("f-improvisation").effect_time, 51.0);
    assert_eq!(
        by_id("f").parent_instance_id.as_deref(),
        Some("f-improvisation")
    );
    assert_eq!(summary.improvisations_added, 1);
}

#[test]
fn the_duplicate_placement_check_runs_after_the_upgrade() {
    // A converted cast on top of a lane cast is dropped, so the file loads...
    let mut accession = mit_json("a", "s", 13.0);
    accession["type_id"] = json!("sch.accession");
    let mut concitation = mit_json("c", "s", 13.0);
    concitation["type_id"] = json!("sch.concitation");
    let (tl, summary) = de_summary(&v2_file(|v| {
        v["mitigation_instances"] = json!([accession, concitation]);
    }));
    assert_eq!(tl.mitigation_instances.len(), 1);
    assert_eq!(summary.duplicates_dropped, 1);
    // ...but two plain duplicates are still rejected.
    let json = v2_file(|v| {
        v["mitigation_instances"] = json!([mit_json("a", "s", 5.0), mit_json("b", "s", 5.0)]);
    });
    assert!(is_validation(de(&json)));
}

#[test]
fn a_malformed_version_2_file_still_reports_its_validation_error() {
    let json = v2_file(|v| v["mitigation_instances"] = json!([7, {"type_id": "sch.accession"}]));
    assert_eq!(validation(de_err(&json)).0, "$.mitigation_instances[0]");
}

// ─── new keys ───────────────────────────────────────────────────────────────

fn mit_with(key: &str, value: Value) -> String {
    let mut m = mit_json("m", "s", 1.0);
    m[key] = value;
    tl_json(|v| v["mitigation_instances"] = json!([m]))
}

fn slot_with(key: &str, value: Value) -> String {
    tl_json(|v| v["roster"][0][key] = value)
}

#[test]
fn an_instance_with_every_new_key_round_trips_byte_for_byte_in_a_fixed_key_order() {
    let mut tl = new_timeline("Keys");
    tl.roster[0] = PlayerSlot {
        hp: Some(205_000.0),
        hp_manual: Some(false),
        mind: Some(6490.0),
        mind_manual: Some(false),
        first_draw: Some(FirstDraw::Umbral),
        ..PlayerSlot::new("s0", Job::AST)
    };
    tl.mitigation_instances = vec![MitigationInstance {
        id: "m1".to_string(),
        type_id: "ast.collective_unconscious".to_string(),
        player_slot_id: "s0".to_string(),
        effect_time: 12.0,
        held_duration_seconds: Some(4.0),
        end_after_seconds: Some(6.5),
        only_slot_ids: Some(vec!["s2".to_string(), "s3".to_string()]),
        crit: true,
        amount: Some(20),
        ..Default::default()
    }];
    let json = serialize(&tl);
    let at = |key: &str| {
        json.find(&format!("\"{key}\""))
            .unwrap_or_else(|| panic!("{key}"))
    };
    assert!(at("mind_manual") < at("first_draw"));
    assert!(at("held_duration_seconds") < at("end_after_seconds"));
    assert!(at("end_after_seconds") < at("only_slot_ids"));
    assert!(at("only_slot_ids") < at("crit"));
    assert!(at("crit") < at("amount"));
    assert!(json.contains("\"first_draw\": \"umbral\""), "{json}");
    assert!(json.contains("\"end_after_seconds\": 6.5"), "{json}");
    assert!(json.contains("\"crit\": true"), "{json}");
    assert!(json.contains("\"amount\": 20"), "{json}");
    let loaded = de_ok(&json);
    assert_eq!(loaded, tl);
    assert_eq!(serialize(&loaded), json);
}

#[test]
fn unset_new_keys_are_not_written() {
    let mut tl = new_timeline("Plain");
    tl.mitigation_instances = vec![MitigationInstance {
        id: "m1".to_string(),
        type_id: "drk.rampart".to_string(),
        player_slot_id: "s0".to_string(),
        ..Default::default()
    }];
    let json = serialize(&tl);
    for key in [
        "end_after_seconds",
        "only_slot_ids",
        "crit",
        "amount",
        "first_draw",
    ] {
        assert!(!json.contains(&format!("\"{key}\"")), "{key} in {json}");
    }
}

#[test]
fn end_after_seconds_must_be_a_positive_number() {
    for bad in [json!(0), json!(-1), json!(-0.5)] {
        let e = validation(de_err(&mit_with("end_after_seconds", bad.clone())));
        assert_eq!(
            e,
            (
                "$.mitigation_instances[0].end_after_seconds".to_string(),
                "must be > 0".to_string()
            ),
            "{bad}"
        );
    }
    for bad in [json!("5"), json!(null), json!(true)] {
        let (path, reason) = validation(de_err(&mit_with("end_after_seconds", bad)));
        assert_eq!(path, "$.mitigation_instances[0].end_after_seconds");
        assert_eq!(reason, "expected a finite number");
    }
    let tl = de_ok(&mit_with("end_after_seconds", json!(0.25)));
    assert_eq!(tl.mitigation_instances[0].end_after_seconds, Some(0.25));
}

#[test]
fn only_slot_ids_must_be_a_non_empty_list_of_distinct_non_empty_strings() {
    let path = "$.mitigation_instances[0].only_slot_ids";
    let e = validation(de_err(&mit_with("only_slot_ids", json!([]))));
    assert_eq!(e, (path.to_string(), "must not be empty".to_string()));
    let e = validation(de_err(&mit_with("only_slot_ids", json!(["a", ""]))));
    assert_eq!(e, (format!("{path}[1]"), "must not be empty".to_string()));
    let e = validation(de_err(&mit_with("only_slot_ids", json!(["a", "b", "a"]))));
    assert_eq!(e.0, format!("{path}[2]"));
    let e = validation(de_err(&mit_with("only_slot_ids", json!(["a", 3]))));
    assert_eq!(e, (format!("{path}[1]"), "expected a string".to_string()));
    let e = validation(de_err(&mit_with("only_slot_ids", json!("a"))));
    assert_eq!(e, (path.to_string(), "expected an array".to_string()));
    let e = validation(de_err(&mit_with("only_slot_ids", json!(null))));
    assert_eq!(e.0, path);
}

#[test]
fn only_slot_ids_is_kept_as_written_even_for_ids_that_are_not_roster_slots() {
    let tl = de_ok(&mit_with("only_slot_ids", json!(["nobody", "s3"])));
    assert_eq!(
        tl.mitigation_instances[0].only_slot_ids,
        Some(vec!["nobody".to_string(), "s3".to_string()])
    );
}

#[test]
fn crit_is_a_boolean_and_only_true_is_written() {
    let e = validation(de_err(&mit_with("crit", json!("yes"))));
    assert_eq!(
        e,
        (
            "$.mitigation_instances[0].crit".to_string(),
            "expected a boolean".to_string()
        )
    );
    let tl = de_ok(&mit_with("crit", json!(true)));
    assert!(tl.mitigation_instances[0].crit);
    let tl = de_ok(&mit_with("crit", json!(false)));
    assert!(!tl.mitigation_instances[0].crit);
    assert!(!serialize(&tl).contains("\"crit\""));
}

#[test]
fn amount_must_be_a_non_negative_whole_number() {
    for bad in [json!(-1), json!(2.5), json!("3"), json!(1e12)] {
        let (path, _) = validation(de_err(&mit_with("amount", bad.clone())));
        assert_eq!(path, "$.mitigation_instances[0].amount", "{bad}");
    }
    let e = validation(de_err(&mit_with("amount", json!(-1))));
    assert_eq!(e.1, "must be a non-negative integer");
    for (good, want) in [(json!(0), 0), (json!(25), 25), (json!(30.0), 30)] {
        let tl = de_ok(&mit_with("amount", good));
        assert_eq!(tl.mitigation_instances[0].amount, Some(want));
    }
}

#[test]
fn first_draw_is_only_umbral() {
    for bad in [json!("astral"), json!(""), json!(1), json!(null)] {
        let (path, _) = validation(de_err(&slot_with("first_draw", bad.clone())));
        assert_eq!(path, "$.roster[0].first_draw", "{bad}");
    }
    let e = validation(de_err(&slot_with("first_draw", json!("astral"))));
    assert_eq!(e.1, "must be 'umbral'");
    let tl = de_ok(&slot_with("first_draw", json!("umbral")));
    assert_eq!(tl.roster[0].first_draw, Some(FirstDraw::Umbral));
}

#[test]
fn first_draw_is_kept_on_any_slot_and_left_to_the_engine_to_ignore() {
    let json = with_slot0(json!({"job": "PLD", "hp": 300_000, "first_draw": "umbral"}));
    assert_eq!(de_ok(&json).roster[0].first_draw, Some(FirstDraw::Umbral));
    let unset = slot_with("first_draw", json!("umbral"));
    assert_eq!(de_ok(&unset).roster[0].first_draw, Some(FirstDraw::Umbral));
}

// ─── alias, multi_hit, overrides, phase kind ───────────────────────────────

fn load_with_types_and_insts(types: Value, insts: Value) -> R<TimelineFile> {
    de(&tl_json(|v| {
        v["boss_ability_types"] = types;
        v["boss_ability_instances"] = insts;
    }))
}

#[test]
fn files_without_the_new_keys_load_with_defaults_and_write_none_of_them() {
    let tl = load_with_types_and_insts(
        json!([boss_type("t", "T")]),
        json!([full_boss_inst("i", "t", 1.0)]),
    )
    .expect("valid");
    assert_eq!(tl.boss_ability_types[0].alias, None);
    assert_eq!(tl.boss_ability_types[0].multi_hit, None);
    assert!(tl.boss_ability_instances[0].overrides.is_empty());
    let out = serialize(&tl);
    for key in [
        "alias",
        "multi_hit",
        "overrides",
        "\"kind\": \"intermission\"",
    ] {
        assert!(!out.contains(key), "{key} should not be written");
    }
}

#[test]
fn alias_and_multi_hit_round_trip() {
    let mut tl = make_typed_timeline();
    tl.boss_ability_types[0].alias = Some("DS".to_string());
    tl.boss_ability_types[0].multi_hit = Some(MultiHit {
        hits: 3,
        hit_spacing_sec: 4.0,
    });
    let out = serialize(&tl);
    assert!(out.contains("\"alias\": \"DS\""));
    assert!(out.contains("\"multi_hit\""));
    assert_eq!(de_ok(&out), tl);
}

#[test]
fn a_blank_alias_and_a_one_hit_multi_hit_load_as_absent() {
    let mut t = boss_type("t", "T");
    t["alias"] = json!("   ");
    t["multi_hit"] = json!({ "hits": 1 });
    let tl = load_with_types_and_insts(json!([t]), json!([])).expect("valid");
    assert_eq!(tl.boss_ability_types[0].alias, None);
    assert_eq!(tl.boss_ability_types[0].multi_hit, None);
}

#[test]
fn rejects_multi_hit_on_a_buster_and_out_of_range_values() {
    let mut buster = tank_buster_type("targeted", json!({}));
    buster["multi_hit"] = json!({ "hits": 2 });
    let (path, _) =
        validation(load_with_types_and_insts(json!([buster]), json!([])).expect_err("rejected"));
    assert_eq!(path, "$.boss_ability_types[0].multi_hit");

    for (key, value) in [("hits", json!(9)), ("hit_spacing_sec", json!(0))] {
        let mut t = boss_type("t", "T");
        t["multi_hit"] = json!({ key: value });
        let (path, _) =
            validation(load_with_types_and_insts(json!([t]), json!([])).expect_err("rejected"));
        assert_eq!(path, format!("$.boss_ability_types[0].multi_hit.{key}"));
    }
}

#[test]
fn instance_overrides_round_trip_with_only_the_set_keys() {
    let mut tl = make_typed_timeline();
    tl.boss_ability_instances[0].overrides = BossInstanceOverrides {
        base_damage: Some(5000.0),
        damage_type: Some(DamageType::Magical),
        target_pattern: Some(TargetPattern::Stack),
        boss_targetable: Some(false),
        all_tanks: None,
    };
    let out = serialize(&tl);
    assert!(out.contains("\"overrides\""));
    assert!(!out.contains("all_tanks"));
    assert_eq!(de_ok(&out), tl);
}

#[test]
fn rejects_overrides_that_do_not_fit_the_type() {
    let mut raidwide_on_buster = full_boss_inst("i", "b", 1.0);
    raidwide_on_buster["overrides"] = json!({ "target_pattern": "raidwide" });
    let (path, _) = validation(
        load_with_types_and_insts(
            json!([tank_buster_type("targeted", json!({})).with_id("b")]),
            json!([raidwide_on_buster]),
        )
        .expect_err("rejected"),
    );
    assert_eq!(path, "$.boss_ability_instances[0].overrides.target_pattern");

    let mut all_tanks_on_plain = full_boss_inst("i", "t", 1.0);
    all_tanks_on_plain["overrides"] = json!({ "all_tanks": true });
    let (path, _) = validation(
        load_with_types_and_insts(json!([boss_type("t", "T")]), json!([all_tanks_on_plain]))
            .expect_err("rejected"),
    );
    assert_eq!(path, "$.boss_ability_instances[0].overrides.all_tanks");

    let mut bad = full_boss_inst("i", "t", 1.0);
    bad["overrides"] = json!({ "damage_type": "nope" });
    assert!(is_validation(load_with_types_and_insts(
        json!([boss_type("t", "T")]),
        json!([bad])
    )));
}

trait WithId {
    fn with_id(self, id: &str) -> Value;
}

impl WithId for Value {
    fn with_id(mut self, id: &str) -> Value {
        self["id"] = json!(id);
        self
    }
}

#[test]
fn an_intermission_round_trips_and_plain_phases_write_no_kind() {
    let mut tl = make_typed_timeline();
    tl.phases[1].kind = PhaseKind::Intermission;
    tl.phases[1].name = "Intermission 1".to_string();
    let out = serialize(&tl);
    assert_eq!(out.matches("\"kind\": \"intermission\"").count(), 1);
    assert_eq!(de_ok(&out), tl);
}

#[test]
fn rejects_an_intermission_first_and_an_unknown_kind() {
    let mut first = phase_json_v("p1", 0.0, "Phase 1");
    first["kind"] = json!("intermission");
    let (path, _) = validation(de_err(&tl_json(|v| v["phases"] = json!([first]))));
    assert_eq!(path, "$.phases[0].kind");

    let mut second = phase_json_v("p2", 10.0, "Phase 2");
    second["kind"] = json!("burst");
    let (path, _) = validation(de_err(&tl_json(|v| {
        v["phases"] = json!([phase_json_v("p1", 0.0, "Phase 1"), second]);
    })));
    assert_eq!(path, "$.phases[1].kind");
}

#[test]
fn blank_phase_names_fall_back_per_kind() {
    let mut inter = phase_json_v("p2", 10.0, " ");
    inter["kind"] = json!("intermission");
    let tl = de_ok(&tl_json(|v| {
        v["phases"] = json!([
            phase_json_v("p1", 0.0, ""),
            inter,
            phase_json_v("p3", 20.0, "")
        ]);
    }));
    let names: Vec<&str> = tl.phases.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Phase 1", "Intermission 1", "Phase 2"]);
}

#[test]
fn the_boss_timeline_file_carries_the_new_data() {
    let mut tl = make_typed_timeline();
    tl.boss_ability_types[0].alias = Some("DS".to_string());
    tl.boss_ability_types[0].multi_hit = Some(MultiHit {
        hits: 2,
        hit_spacing_sec: 3.0,
    });
    tl.boss_ability_instances[0].overrides = BossInstanceOverrides {
        base_damage: Some(1.0),
        ..Default::default()
    };
    tl.phases[1].kind = PhaseKind::Intermission;
    let back = deserialize_boss_timeline(&serialize_boss_timeline(&tl)).expect("loads");
    assert_eq!(back.boss_ability_types, tl.boss_ability_types);
    assert_eq!(
        back.boss_ability_instances[0].overrides,
        tl.boss_ability_instances[0].overrides
    );
    assert_eq!(back.phases, tl.phases);
}

// ─── multi-hit placements (version 5) ───────────────────────────────────────

fn series_timeline() -> TimelineFile {
    let mut tl = make_typed_timeline();
    let inst = &mut tl.boss_ability_instances[0];
    inst.label = Some("Flurry".to_string());
    inst.series = Some(HitSeries {
        hit_spacing_sec: 3.0,
        hits: vec![
            SeriesHit {
                id: "inst-1".to_string(),
                no_full_heal_slot_ids: vec!["slot-a".to_string()],
                ..SeriesHit::default()
            },
            SeriesHit {
                id: "hit-2".to_string(),
                offset_sec: Some(5.0),
                label: Some("Second".to_string()),
                overrides: BossInstanceOverrides {
                    base_damage: Some(9000.0),
                    damage_type: Some(DamageType::Magical),
                    ..Default::default()
                },
                no_full_heal_slot_ids: vec!["slot-b".to_string()],
                target_slot_ids: Some(vec!["slot-b".to_string()]),
            },
            SeriesHit {
                id: "hit-3".to_string(),
                ..SeriesHit::default()
            },
        ],
    });
    tl
}

fn series_json_value() -> Value {
    serde_json::from_str(&serialize(&series_timeline())).expect("json")
}

#[test]
fn a_multi_hit_placement_round_trips() {
    let tl = series_timeline();
    let out = serialize(&tl);
    let (back, summary) = de_summary(&out);
    assert_eq!(summary, UpgradeSummary::default());
    assert_eq!(back, tl);
    assert_eq!(serialize(&back), out);
    let v: Value = serde_json::from_str(&out).unwrap();
    let inst = &v["boss_ability_instances"][0];
    assert_eq!(inst["label"], "Flurry");
    assert_eq!(inst["series"]["hit_spacing_sec"], 3);
    assert_eq!(inst["series"]["hits"][1]["offset_sec"], 5);
    assert_eq!(inst["series"]["hits"][1]["overrides"]["base_damage"], 9000);
    assert!(inst["series"]["hits"][2].get("offset_sec").is_none());
    assert_eq!(
        inst["series"]["hits"][1]["target_slot_ids"],
        json!(["slot-b"])
    );
    assert!(inst["series"]["hits"][2].get("target_slot_ids").is_none());
}

#[test]
fn a_series_hit_id_repeating_another_placement_or_hit_is_rejected() {
    let mut v = series_json_value();
    let other = v["boss_ability_instances"][0].clone();
    // Hit 2 of the series reuses the id of a second placement.
    let mut b = other.clone();
    b["id"] = json!("hit-2");
    b.as_object_mut().unwrap().remove("series");
    v["boss_ability_instances"].as_array_mut().unwrap().push(b);
    assert!(deserialize_with_summary(&v.to_string(), &empty_defaults()).is_err());
    // Two series sharing a hit id.
    let mut v = series_json_value();
    let mut c = v["boss_ability_instances"][0].clone();
    c["id"] = json!("inst-other");
    c["series"]["hits"][0]["id"] = json!("inst-other");
    v["boss_ability_instances"].as_array_mut().unwrap().push(c);
    assert!(deserialize_with_summary(&v.to_string(), &empty_defaults()).is_err());
}

#[test]
fn a_version_4_file_keeps_its_separate_placements() {
    let json = tl_json(|v| {
        v["schema_version"] = json!(4);
        v["boss_ability_types"] = json!([boss_type("t1", "Hit")]);
        v["boss_ability_instances"] = json!([
            full_boss_inst("a", "t1", 10.0),
            full_boss_inst("b", "t1", 13.0),
            full_boss_inst("c", "t1", 16.0),
        ]);
    });
    let (tl, summary) = de_summary(&json);
    assert_eq!(summary.from_version, 4);
    assert_eq!(tl.schema_version, 5);
    assert_eq!(tl.boss_ability_instances.len(), 3);
    assert!(tl
        .boss_ability_instances
        .iter()
        .all(|i| i.series.is_none() && i.label.is_none()));
}

#[test]
fn a_placement_list_of_no_full_heal_slots_moves_onto_its_first_hit() {
    let mut v = series_json_value();
    v["boss_ability_instances"][0]["no_full_heal_slot_ids"] = json!(["slot-c", "slot-a"]);
    let tl = de_ok(&v.to_string());
    let inst = &tl.boss_ability_instances[0];
    assert!(inst.no_full_heal_slot_ids.is_empty());
    assert_eq!(
        inst.series.as_ref().unwrap().hits[0].no_full_heal_slot_ids,
        ["slot-a", "slot-c"]
    );
}

#[test]
fn rejects_malformed_series_with_the_right_path() {
    type Edit = Box<dyn Fn(&mut Value)>;
    let cases: Vec<(Edit, &str)> = vec![
        (
            Box::new(|v| v["series"]["hits"] = json!([v["series"]["hits"][0].clone()])),
            "$.boss_ability_instances[0].series.hits",
        ),
        (
            Box::new(|v| v["series"]["hits"][0]["id"] = json!("other")),
            "$.boss_ability_instances[0].series.hits[0].id",
        ),
        (
            Box::new(|v| v["series"]["hits"][2]["id"] = json!("hit-2")),
            "$.boss_ability_instances[0].series.hits[2].id",
        ),
        (
            Box::new(|v| v["series"]["hits"][0]["offset_sec"] = json!(1)),
            "$.boss_ability_instances[0].series.hits[0].offset_sec",
        ),
        (
            Box::new(|v| v["series"]["hits"][1]["offset_sec"] = json!(-1)),
            "$.boss_ability_instances[0].series.hits[1].offset_sec",
        ),
        (
            Box::new(|v| v["series"]["hit_spacing_sec"] = json!(0.5)),
            "$.boss_ability_instances[0].series.hit_spacing_sec",
        ),
        (
            Box::new(|v| v["series"]["hits"][1]["overrides"]["all_tanks"] = json!(true)),
            "$.boss_ability_instances[0].series.hits[1].overrides.all_tanks",
        ),
        (
            Box::new(|v| v["series"]["hits"][2]["target_slot_ids"] = json!("slot-a")),
            "$.boss_ability_instances[0].series.hits[2].target_slot_ids",
        ),
    ];
    for (edit, path) in cases {
        let mut v = series_json_value();
        edit(&mut v["boss_ability_instances"][0]);
        let (got, _) = validation(de_err(&v.to_string()));
        assert_eq!(got, path);
    }
}

#[test]
fn loading_drops_the_hits_past_the_fight_end() {
    let mut v = series_json_value();
    v["metadata"]["fight_duration_sec"] = json!(125);
    let tl = de_ok(&v.to_string());
    let hits = &tl.boss_ability_instances[0].series.as_ref().unwrap().hits;
    let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids, ["inst-1", "hit-2"]);
}

#[test]
fn a_boss_timeline_export_keeps_the_series_without_roster_fields() {
    let out = serialize_boss_timeline(&series_timeline());
    let boss = deserialize_boss_timeline(&out).expect("loads");
    let inst = &boss.boss_ability_instances[0];
    let series = inst.series.as_ref().unwrap();
    assert_eq!(series.hits.len(), 3);
    assert_eq!(series.hits[1].label.as_deref(), Some("Second"));
    assert_eq!(series.hits[1].offset_sec, Some(5.0));
    assert!(series
        .hits
        .iter()
        .all(|h| h.no_full_heal_slot_ids.is_empty() && h.target_slot_ids.is_none()));
    assert_eq!(inst.label.as_deref(), Some("Flurry"));
}
