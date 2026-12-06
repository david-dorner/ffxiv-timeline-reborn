//! The Simple grid (and so the image export) shows a cast on a hit row only while one of
//! its effects is still going. Roster: s0 DRK, s1 WAR, s2 SCH, s3 WHM, s4 MNK, s5 DRG,
//! s6 BLM, s7 RDM at 100,000 HP.

use ffxiv_timeline_core::data::mit_library::get_mit_by_id;
use ffxiv_timeline_core::data::resources::resources_for_job;
use ffxiv_timeline_core::domain::evaluate_timeline::{
    evaluate_timeline, resolve_timeline_mits, TimelineEvaluation,
};
use ffxiv_timeline_core::domain::types::{
    BossAbilityInstance, BossAbilityType, DamageType, Job, MitigationInstance, PlayerSlot,
    TargetPattern, TimelineFile, TimelineMetadata, TIMELINE_SCHEMA_VERSION,
};
use ffxiv_timeline_core::logic::simple_grid::{
    build_chip_layout, build_chip_layout_evaluated, ChipLayout, EvaluatedCasts,
};

fn cast(
    id: &str,
    type_id: &str,
    slot: usize,
    at: f64,
    target: Option<usize>,
) -> MitigationInstance {
    MitigationInstance {
        id: id.into(),
        type_id: type_id.into(),
        player_slot_id: format!("s{slot}"),
        effect_time: at,
        target_slot_ids: target.map(|t| vec![format!("s{t}")]).unwrap_or_default(),
        ..Default::default()
    }
}

/// A raidwide of `damage` at each `(time, damage)`.
fn timeline(mits: Vec<MitigationInstance>, hits: &[(f64, f64)]) -> TimelineFile {
    let jobs = [
        Job::DRK,
        Job::WAR,
        Job::SCH,
        Job::WHM,
        Job::MNK,
        Job::DRG,
        Job::BLM,
        Job::RDM,
    ];
    let mut i = 0;
    let roster = jobs.map(|job| {
        let slot = PlayerSlot::new(format!("s{i}"), job);
        i += 1;
        slot
    });
    let mut types = Vec::new();
    let mut instances = Vec::new();
    for (i, (at, damage)) in hits.iter().enumerate() {
        types.push(BossAbilityType {
            id: format!("type-{i}"),
            name: format!("h{i}"),
            base_damage: *damage,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        });
        instances.push(BossAbilityInstance {
            id: format!("h{i}"),
            type_id: format!("type-{i}"),
            effect_time: *at,
            ..Default::default()
        });
    }
    TimelineFile {
        schema_version: TIMELINE_SCHEMA_VERSION,
        kind: "timeline".into(),
        metadata: TimelineMetadata {
            name: "t".into(),
            boss_name: "b".into(),
            fight_duration_sec: 600.0,
            pre_pull_duration_sec: None,
            created_at: String::new(),
            updated_at: String::new(),
        },
        roster,
        boss_ability_types: types,
        boss_ability_instances: instances,
        mitigation_instances: mits,
        phases: vec![],
        freeform_notes: vec![],
    }
}

/// The layout the grid shows with and without the walk's findings.
fn layouts(tl: &TimelineFile) -> (ChipLayout, ChipLayout) {
    let slots: Vec<&PlayerSlot> = tl.roster.iter().collect();
    let hit_times: Vec<f64> = tl
        .boss_ability_instances
        .iter()
        .map(|h| h.effect_time)
        .collect();
    let resolved =
        resolve_timeline_mits(tl, &|id| get_mit_by_id(id), &|job| resources_for_job(job));
    let evaluation: TimelineEvaluation =
        evaluate_timeline(tl, &|id| get_mit_by_id(id), &|job| resources_for_job(job));
    let plain = build_chip_layout(&slots, &tl.mitigation_instances, &hit_times, &resolved);
    let evaluated = build_chip_layout_evaluated(
        &slots,
        &tl.mitigation_instances,
        &hit_times,
        &resolved,
        Some(EvaluatedCasts {
            effects: &evaluation.effects,
            blocked_ids: &evaluation.blocked_ids,
        }),
        &tl.roster,
        None,
    );
    (plain, evaluated)
}

fn shows(layout: &ChipLayout, slot: usize, row: usize, id: &str) -> bool {
    layout
        .chips(&format!("s{slot}"), row)
        .is_some_and(|cells| cells.iter().flatten().any(|c| c.instance_id == id))
}

#[test]
fn a_used_up_shield_is_gone_from_the_hits_after_it() {
    // Adloquium on the Dark Knight lasts 30 s; the hit at 5 uses it up.
    let tl = timeline(
        vec![cast("adl", "sch.adloquium", 2, 0.0, Some(0))],
        &[(5.0, 100_000.0), (10.0, 1_000.0), (25.0, 1_000.0)],
    );
    let (plain, evaluated) = layouts(&tl);
    assert!(
        shows(&plain, 2, 2, "adl"),
        "the whole window without the walk"
    );
    assert!(shows(&evaluated, 2, 0, "adl"), "the hit that used it up");
    assert!(!shows(&evaluated, 2, 1, "adl"));
    assert!(!shows(&evaluated, 2, 2, "adl"));
}

#[test]
fn an_untouched_shield_stays_for_its_whole_window() {
    let tl = timeline(
        vec![cast("adl", "sch.adloquium", 2, 0.0, Some(0))],
        &[(5.0, 1_000.0), (29.0, 1_000.0), (31.0, 1_000.0)],
    );
    let (_, evaluated) = layouts(&tl);
    assert!(shows(&evaluated, 2, 0, "adl") && shows(&evaluated, 2, 1, "adl"));
    assert!(!shows(&evaluated, 2, 2, "adl"));
}

#[test]
fn shake_it_off_stays_while_its_heal_over_time_runs() {
    // The barrier is used up at 5, the regen runs to 15: hits at 12 and 20.
    let tl = timeline(
        vec![cast("sio", "war.shake_it_off", 1, 0.0, None)],
        &[(5.0, 50_000.0), (12.0, 1_000.0), (20.0, 1_000.0)],
    );
    let (plain, evaluated) = layouts(&tl);
    assert!(shows(&plain, 1, 2, "sio"));
    assert!(shows(&evaluated, 1, 1, "sio"));
    assert!(!shows(&evaluated, 1, 2, "sio"));
}

#[test]
fn a_spread_shield_moves_to_the_cast_that_spread_it() {
    let tl = timeline(
        vec![
            cast("adl", "sch.adloquium", 2, 0.0, Some(0)),
            cast("dep", "sch.deployment_tactics", 2, 20.0, Some(0)),
        ],
        &[
            (10.0, 1_000.0),
            (20.0, 1_000.0),
            (25.0, 1_000.0),
            (35.0, 1_000.0),
        ],
    );
    let (_, evaluated) = layouts(&tl);
    // The spreading cast is a badge on the Adloquium, which stays while the spread
    // shield does.
    for row in 0..4 {
        assert!(!shows(&evaluated, 2, row, "dep"), "row {row}");
    }
    assert!(shows(&evaluated, 2, 0, "adl") && shows(&evaluated, 2, 1, "adl"));
    assert!(shows(&evaluated, 2, 2, "adl"));
    assert!(!shows(&evaluated, 2, 3, "adl"));
    let home = evaluated
        .chips("s2", 0)
        .and_then(|cells| cells.iter().flatten().find(|c| c.instance_id == "adl"))
        .expect("adloquium home");
    assert_eq!(home.modifiers.len(), 1);
    assert_eq!(home.modifiers[0].instance_id, "dep");
}

#[test]
fn recitation_and_the_spread_are_both_badges_on_one_adloquium() {
    let tl = timeline(
        vec![
            cast("rec", "sch.recitation", 2, 0.0, None),
            cast("adl", "sch.adloquium", 2, 5.0, Some(0)),
            cast("dep", "sch.deployment_tactics", 2, 20.0, Some(0)),
        ],
        &[(6.0, 1_000.0), (25.0, 1_000.0)],
    );
    let (_, evaluated) = layouts(&tl);
    let home = evaluated
        .chips("s2", 0)
        .and_then(|cells| cells.iter().flatten().find(|c| c.instance_id == "adl"))
        .expect("adloquium home");
    let ids: Vec<&str> = home
        .modifiers
        .iter()
        .map(|m| m.instance_id.as_str())
        .collect();
    assert_eq!(ids, ["rec", "dep"]);
    for id in ["rec", "dep"] {
        assert!(!shows(&evaluated, 2, 0, id) && !shows(&evaluated, 2, 1, id));
    }
}

#[test]
fn a_shield_used_up_by_the_first_of_two_simultaneous_rows_is_first_applied_on_both() {
    // Adloquium at 0 is used up by the hit at 5; the second hit shares that second.
    let mut tl = timeline(
        vec![cast("adl", "sch.adloquium", 2, 0.0, Some(0))],
        &[(5.0, 100_000.0), (5.0, 1_000.0), (25.0, 1_000.0)],
    );
    tl.boss_ability_instances.sort_by(|a, b| a.id.cmp(&b.id));
    let (_, evaluated) = layouts(&tl);
    let home = |row: usize| {
        evaluated
            .chips("s2", row)
            .and_then(|cells| cells.iter().flatten().find(|c| c.instance_id == "adl"))
            .map(|c| c.is_home)
    };
    assert_eq!(home(0), Some(true));
    assert_eq!(home(1), Some(true));
    assert_eq!(home(2), None);
}
