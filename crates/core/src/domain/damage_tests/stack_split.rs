//! A stack splits the hit's damage between the players in it, before their own mitigation.

use super::*;
use crate::domain::damage::compute_damage_timeline;
use crate::domain::types::{HitSeries, SeriesHit};

fn stack_type(base_damage: f64) -> BossAbilityType {
    BossAbilityType {
        base_damage,
        target_pattern: TargetPattern::Stack,
        ..boss_type()
    }
}

fn run(
    hits: &[BossAbilityInstance],
    ty: BossAbilityType,
) -> std::collections::HashMap<String, PlayerResults> {
    compute_damage_timeline(hits, &[ty], &[], &lookup, &roster(), None)
}

#[test]
fn a_500k_stack_on_two_players_costs_each_250k() {
    let hit = BossAbilityInstance {
        target_slot_ids: strings(&["s2", "s3"]),
        ..boss_instance()
    };
    let out = run(&[hit], stack_type(500_000.0));
    assert_eq!(
        &dmg(&out["hit-1"])[..5],
        &[None, None, Some(250_000.0), Some(250_000.0), None]
    );
}

#[test]
fn a_stack_split_comes_before_mitigation() {
    // Reprisal (10%): 500k / 2 = 250k, then x 0.9 = 225k each.
    let hit = BossAbilityInstance {
        target_slot_ids: strings(&["s2", "s3"]),
        ..boss_instance()
    };
    let guard = MitigationInstance {
        id: "guard".to_string(),
        effect_time: 55.0,
        ..mit("s0", "drk.reprisal")
    };
    let out = compute_damage_timeline(
        &[hit],
        &[stack_type(500_000.0)],
        &[guard],
        &lookup,
        &roster(),
        None,
    );
    assert_eq!(&dmg(&out["hit-1"])[2..4], &[Some(225_000.0); 2]);
}

#[test]
fn a_placement_overridden_to_a_stack_splits_its_damage() {
    let mut hit = BossAbilityInstance {
        target_slot_ids: strings(&["s2", "s3", "s4", "s5"]),
        ..boss_instance()
    };
    hit.overrides.target_pattern = Some(TargetPattern::Stack);
    let out = run(&[hit], boss_type());
    assert_eq!(&dmg(&out["hit-1"])[2..6], &[Some(25_000.0); 4]);
}

#[test]
fn a_series_hit_splits_by_its_own_targets() {
    // The first hit (placement targets) is a stack of two, the second hit picks three.
    let hit = BossAbilityInstance {
        target_slot_ids: strings(&["s2", "s3"]),
        series: Some(HitSeries {
            hit_spacing_sec: 3.0,
            hits: vec![
                SeriesHit {
                    id: "hit-1".to_string(),
                    ..SeriesHit::default()
                },
                SeriesHit {
                    id: "hit-2".to_string(),
                    target_slot_ids: Some(strings(&["s4", "s5", "s6"])),
                    ..SeriesHit::default()
                },
            ],
        }),
        ..boss_instance()
    };
    let out = run(&[hit], stack_type(300_000.0));
    assert_eq!(&dmg(&out["hit-1"])[2..4], &[Some(150_000.0); 2]);
    assert_eq!(&dmg(&out["hit-2"])[4..7], &[Some(100_000.0); 3]);
    assert_eq!(dmg(&out["hit-2"])[2], None);
}

#[test]
fn a_series_hit_overridden_to_a_stack_splits_only_that_hit() {
    let mut second = SeriesHit {
        id: "hit-2".to_string(),
        ..SeriesHit::default()
    };
    second.overrides.target_pattern = Some(TargetPattern::Stack);
    let hit = BossAbilityInstance {
        target_slot_ids: strings(&["s2", "s3"]),
        series: Some(HitSeries {
            hit_spacing_sec: 3.0,
            hits: vec![
                SeriesHit {
                    id: "hit-1".to_string(),
                    ..SeriesHit::default()
                },
                second,
            ],
        }),
        ..boss_instance()
    };
    let ty = BossAbilityType {
        target_pattern: TargetPattern::Targeted,
        ..boss_type()
    };
    let out = run(&[hit], ty);
    assert_eq!(&dmg(&out["hit-1"])[2..4], &[Some(100_000.0); 2]);
    assert_eq!(&dmg(&out["hit-2"])[2..4], &[Some(50_000.0); 2]);
}

#[test]
fn damage_per_person_matches_what_the_engine_charges_each_player() {
    use crate::domain::coverage::damage_per_person;
    let hit = BossAbilityInstance {
        target_slot_ids: strings(&["s2", "s3"]),
        ..boss_instance()
    };
    let ty = stack_type(500_000.0);
    assert_eq!(damage_per_person(&hit, &ty, &roster()), 250_000.0);
    let out = run(&[hit], ty);
    assert_eq!(dmg(&out["hit-1"])[2], Some(250_000.0));
}

#[test]
fn damage_per_person_is_the_full_damage_for_other_patterns_and_unset_stacks() {
    use crate::domain::coverage::damage_per_person;
    let hit = BossAbilityInstance {
        target_slot_ids: strings(&["s2", "s3"]),
        ..boss_instance()
    };
    let raidwide = BossAbilityType {
        base_damage: 500_000.0,
        ..boss_type()
    };
    assert_eq!(damage_per_person(&hit, &raidwide, &roster()), 500_000.0);
    let unset = BossAbilityInstance {
        target_slot_ids: Vec::new(),
        ..boss_instance()
    };
    assert_eq!(
        damage_per_person(&unset, &stack_type(500_000.0), &roster()),
        500_000.0
    );
}
