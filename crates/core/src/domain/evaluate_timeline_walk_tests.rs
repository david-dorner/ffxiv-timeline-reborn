//! Tests of what `evaluate_timeline` adds after the display pass: the lethal
//! verdict of the damage chips with death-trigger windows, and the conflicts of
//! casts that found nothing to act on.
//!
//! Roster: s0 DRK (300,000 HP), s1 WAR, s2 SCH, s3 WHM, then four DPS; every slot
//! but the first has 200,000 HP. The fixture types carry the job of the slot
//! that casts them, so none is an orphan.

use super::*;
use crate::domain::damage::{PoolEnd, PoolOutcome};
use crate::domain::test_support::{lookup_in, standard_roster};
use crate::domain::types::{
    Barrier, BarrierStatus, DamageType, DeathTrigger, HitCounter, Job, MitAffects, MitigationType,
    RemovesPools, ResourceDef, SpreadsPool, TargetPattern, TimelineMetadata,
    TIMELINE_SCHEMA_VERSION,
};
use crate::logic::damage_chip::player_damage_marks;

// ─── Fixtures ───────────────────────────────────────────────────────────────

fn no_gauges(_: Job) -> &'static [ResourceDef] {
    &[]
}

fn roster() -> Roster {
    let mut r = standard_roster();
    for slot in r.iter_mut() {
        slot.hp = Some(200_000.0);
    }
    r[0].hp = Some(300_000.0);
    r
}

fn status(key: &str, name: &str, priority: u8, slot: Option<&str>, dominance: u8) -> BarrierStatus {
    BarrierStatus {
        key: key.into(),
        name: name.into(),
        priority,
        slot: slot.map(str::to_string),
        dominance,
    }
}

fn galvanize() -> BarrierStatus {
    status("galvanize", "Galvanize", 23, Some("healer_gcd"), 1)
}

fn ty(id: &str, name: &str, job: Job, duration: f64, affects: MitAffects) -> MitigationType {
    MitigationType {
        id: id.into(),
        name: name.into(),
        job,
        cooldown_seconds: 30.0,
        duration_seconds: duration,
        affects,
        ..MitigationType::base()
    }
}

fn types() -> Vec<MitigationType> {
    use MitAffects::{Party, Self_, TargetOrSelf};
    vec![
        // 540 potency = 28,387 HP at the default Mind; cannot be cast during Lock.
        MitigationType {
            barrier: Some(Barrier::potency(540.0).with_status(galvanize())),
            locked_out_by: vec!["sch.lock".into()],
            ..ty("sch.adlo", "Adlo", Job::SCH, 30.0, TargetOrSelf)
        },
        ty("sch.lock", "Lock", Job::SCH, 30.0, Self_),
        MitigationType {
            spreads_pool: Some(SpreadsPool {
                status: galvanize(),
            }),
            ..ty("sch.deploy", "Deploy", Job::SCH, 0.0, TargetOrSelf)
        },
        MitigationType {
            removes_pools: Some(RemovesPools {
                statuses: vec!["galvanize".into()],
            }),
            ..ty("sch.purge", "Purge", Job::SCH, 0.0, Party)
        },
        MitigationType {
            hit_counter: Some(HitCounter {
                stacks: 5,
                min_interval_seconds: 1.0,
            }),
            ..ty("whm.bell", "Bell", Job::WHM, 20.0, Self_)
        },
        MitigationType {
            gated_by: Some("whm.bell".into()),
            ends_parent: true,
            manual_child: true,
            ..ty("whm.bell_end", "Bell (end)", Job::WHM, 0.0, Self_)
        },
        MitigationType {
            death_trigger: Some(DeathTrigger {
                seconds: 10.0,
                name: "Walking Dead".into(),
            }),
            ..ty("drk.living_dead", "Living Dead", Job::DRK, 10.0, Self_)
        },
    ]
}

fn mit(id: &str, type_id: &str, slot: &str, t: f64, targets: &[&str]) -> MitigationInstance {
    MitigationInstance {
        id: id.into(),
        type_id: type_id.into(),
        player_slot_id: slot.into(),
        effect_time: t,
        target_slot_ids: targets.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    }
}

fn child_of(parent: &str, m: MitigationInstance) -> MitigationInstance {
    MitigationInstance {
        parent_instance_id: Some(parent.into()),
        ..m
    }
}

/// A boss hit: (id, time, damage, targets). No targets = a raidwide.
type Hit<'a> = (&'a str, f64, f64, &'a [&'a str]);

fn evaluate(mits: Vec<MitigationInstance>, hits: &[Hit<'_>]) -> TimelineEvaluation {
    let (boss_types, boss_instances): (Vec<BossAbilityType>, Vec<BossAbilityInstance>) = hits
        .iter()
        .map(|&(id, t, damage, targets)| {
            let ty = BossAbilityType {
                id: format!("type-{id}"),
                name: id.into(),
                base_damage: damage,
                damage_type: DamageType::Magical,
                target_pattern: if targets.is_empty() {
                    TargetPattern::Raidwide
                } else {
                    TargetPattern::Targeted
                },
                boss_targetable: true,
                tank_buster: None,
                description: None,
                alias: None,
                multi_hit: None,
            };
            let inst = BossAbilityInstance {
                id: id.into(),
                type_id: ty.id.clone(),
                effect_time: t,
                target_slot_ids: targets.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            };
            (ty, inst)
        })
        .unzip();
    let timeline = TimelineFile {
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
        roster: roster(),
        boss_ability_types: boss_types,
        boss_ability_instances: boss_instances,
        mitigation_instances: mits,
        phases: vec![],
        freeform_notes: vec![],
    };
    let types = types();
    evaluate_timeline(&timeline, &lookup_in!(&types), &no_gauges)
}

fn kinds(e: &TimelineEvaluation) -> Vec<(&'static str, Option<&str>)> {
    e.conflicts
        .iter()
        .map(|c| (c.kind(), c.mit_instance_id()))
        .collect()
}

fn pools<'e>(e: &'e TimelineEvaluation, id: &str) -> &'e [PoolOutcome] {
    e.per_instance.get(id).map_or(&[], |s| s.pools.as_slice())
}

fn taken(e: &TimelineEvaluation, t: f64, slot: usize) -> f64 {
    e.damage_by_time
        .get(t)
        .and_then(|r| r[slot])
        .expect("a chip for the slot")
        .damage_taken_to_hp
}

// ─── Nothing to copy, nothing to remove ─────────────────────────────────────

#[test]
fn a_spreading_cast_without_a_pool_to_copy_is_flagged_after_the_walk() {
    let e = evaluate(
        vec![
            mit("adlo", "sch.adlo", "s2", 0.0, &["s4"]),
            mit("good", "sch.deploy", "s2", 5.0, &["s4"]),
            mit("bare", "sch.deploy", "s2", 40.0, &["s5"]),
        ],
        &[],
    );
    assert_eq!(kinds(&e), vec![("nothing_to_spread", Some("bare"))]);
    assert_eq!(
        e.conflicts[0].message(),
        "Deploy: the target has no Galvanize of this caster"
    );
    assert!(e.conflicted_ids.contains("bare"));
    assert!(!e.conflicted_ids.contains("good"));
    // The cast took part in the display pass and did nothing there.
    assert!(e.blocked_ids.is_empty());
    assert_eq!(e.per_instance["good"].pool_action_count, Some(8));
    assert!(pools(&e, "bare").is_empty());
}

#[test]
fn a_removing_cast_without_a_pool_to_remove_is_flagged_after_the_walk() {
    let e = evaluate(
        vec![
            mit("adlo", "sch.adlo", "s2", 0.0, &["s4"]),
            mit("good", "sch.purge", "s2", 5.0, &[]),
            mit("bare", "sch.purge", "s2", 40.0, &[]),
        ],
        &[],
    );
    assert_eq!(kinds(&e), vec![("nothing_to_remove", Some("bare"))]);
    assert_eq!(
        e.conflicts[0].message(),
        "Purge finds no barrier of its caster to remove"
    );
    assert!(e.conflicted_ids.contains("bare"));
    assert!(e.blocked_ids.is_empty());
    let removed = &pools(&e, "adlo")[0];
    assert_eq!((removed.end, removed.ended_at), (PoolEnd::Removed, 5.0));
    assert_eq!(removed.ended_by.as_deref(), Some("good"));
}

#[test]
fn a_blocked_cast_s_pool_exists_in_neither_walk_so_there_is_nothing_to_copy() {
    // Lock runs 0 to 30, so the barrier cast at 5 is locked out. The spreading
    // cast on its target finds nothing, and the hit meets no barrier anywhere.
    let e = evaluate(
        vec![
            mit("lock", "sch.lock", "s2", 0.0, &[]),
            mit("adlo", "sch.adlo", "s2", 5.0, &["s4"]),
            mit("deploy", "sch.deploy", "s2", 10.0, &["s4"]),
        ],
        &[("h", 12.0, 10_000.0, &[])],
    );
    assert_eq!(
        kinds(&e),
        vec![
            ("locked_out", Some("adlo")),
            ("nothing_to_spread", Some("deploy"))
        ]
    );
    assert!(e.blocked_ids.contains("adlo"));
    assert!(!e.blocked_ids.contains("deploy"));
    assert!(!e.gating_states.contains_key("adlo"));
    assert!(!e.per_instance.contains_key("adlo"));
    assert!(pools(&e, "deploy").is_empty());
    for slot in 2..8 {
        assert_eq!(taken(&e, 12.0, slot), 10_000.0);
    }

    // Without the lock the same plan copies the barrier: 28,387 on everyone.
    let e = evaluate(
        vec![
            mit("adlo", "sch.adlo", "s2", 5.0, &["s4"]),
            mit("deploy", "sch.deploy", "s2", 10.0, &["s4"]),
        ],
        &[("h", 12.0, 10_000.0, &[])],
    );
    assert!(e.conflicts.is_empty());
    for slot in 2..8 {
        assert_eq!(taken(&e, 12.0, slot), 0.0);
    }
}

// ─── A follow-up after the hit counter ran out ──────────────────────────────

/// Hits of 10,000 on the bell's caster (s3).
const ON_CASTER: &[&str] = &["s3"];

fn bell_hits() -> [Hit<'static>; 6] {
    [
        ("h1", 10.0, 10_000.0, ON_CASTER),
        ("h2", 10.5, 10_000.0, ON_CASTER),
        ("h3", 12.0, 10_000.0, ON_CASTER),
        ("h4", 14.0, 10_000.0, ON_CASTER),
        ("h5", 16.0, 10_000.0, ON_CASTER),
        ("h6", 18.0, 10_000.0, ON_CASTER),
    ]
}

#[test]
fn the_hit_counter_ends_with_its_last_stack() {
    let e = evaluate(vec![mit("bell", "whm.bell", "s3", 8.0, &[])], &bell_hits());
    assert!(e.conflicts.is_empty());
    let state = &e.per_instance["bell"];
    assert_eq!(state.counter_hits, vec![10.0, 12.0, 14.0, 16.0, 18.0]);
    assert_eq!(state.counter_ended_at, Some(18.0));
}

#[test]
fn a_follow_up_before_the_last_stack_ends_the_effect_with_stacks_left() {
    let e = evaluate(
        vec![
            mit("bell", "whm.bell", "s3", 8.0, &[]),
            child_of("bell", mit("end", "whm.bell_end", "s3", 13.0, &[])),
        ],
        &bell_hits(),
    );
    assert!(e.conflicts.is_empty());
    let state = &e.per_instance["bell"];
    assert_eq!(state.counter_hits, vec![10.0, 12.0]);
    assert_eq!(state.counter_ended_at, None);
    assert_eq!(state.active_seconds, Some(5.0));
}

#[test]
fn a_follow_up_after_the_last_stack_is_flagged_after_the_walk() {
    // Inside the 20 seconds (8 to 28), so the check before the walk passes; the
    // stacks ran out at 18.
    let e = evaluate(
        vec![
            mit("bell", "whm.bell", "s3", 8.0, &[]),
            child_of("bell", mit("end", "whm.bell_end", "s3", 20.0, &[])),
        ],
        &bell_hits(),
    );
    assert_eq!(kinds(&e), vec![("outside_parent_window", Some("end"))]);
    assert_eq!(
        e.conflicts[0].message(),
        "Bell (end) needs Bell active: its stacks already ran out"
    );
    assert!(e.conflicted_ids.contains("end"));
    assert!(!e.conflicted_ids.contains("bell"));
    assert_eq!(e.per_instance["bell"].counter_ended_at, Some(18.0));
}

// ─── Death trigger ──────────────────────────────────────────────────────────

/// Tankbusters on s0: a raw 400,000 is 320,000 after Tank Mastery.
const ON_TANK: &[&str] = &["s0"];

#[test]
fn a_hit_that_would_kill_starts_the_death_trigger_window() {
    let e = evaluate(
        vec![mit("ld", "drk.living_dead", "s0", 100.0, &[])],
        &[
            ("h104", 104.0, 400_000.0, ON_TANK),
            ("h113", 113.0, 400_000.0, ON_TANK),
            ("h115", 115.0, 400_000.0, ON_TANK),
        ],
    );
    assert!(e.conflicts.is_empty());
    assert_eq!(e.per_instance["ld"].death_triggered_at, Some(104.0));
    let chip = |t: f64| e.damage_by_time.get(t).and_then(|r| r[0]).unwrap();
    assert_eq!(chip(104.0).damage_taken_to_hp, 320_000.0);
    assert_eq!((chip(104.0).hp_after, chip(104.0).lethal), (1.0, false));
    assert!(!chip(113.0).lethal);
    assert!(chip(115.0).lethal);
    // The hit on its own, against full HP, would have killed.
    assert!(e.per_hit["h104"][0].unwrap().lethal);

    // The chips show what the fold decided, not damage against HP.
    let timeline_hits: Vec<BossAbilityInstance> = Vec::new();
    let marks = player_damage_marks(&e.damage_by_time, 0, &timeline_hits, Some("s0"));
    let lethal: Vec<(f64, bool)> = marks.iter().map(|m| (m.effect_time, m.lethal)).collect();
    assert_eq!(lethal, vec![(104.0, false), (113.0, false), (115.0, true)]);
}

#[test]
fn an_untriggered_window_reports_nothing_and_prevents_nothing() {
    let e = evaluate(
        vec![mit("ld", "drk.living_dead", "s0", 100.0, &[])],
        &[
            // 100,000 x 0.8 = 80,000: no reduction from the effect, no trigger.
            ("light", 105.0, 100_000.0, ON_TANK),
            // After the 10 seconds.
            ("late", 111.0, 400_000.0, ON_TANK),
        ],
    );
    assert_eq!(taken(&e, 105.0, 0), 80_000.0);
    assert!(e
        .per_instance
        .get("ld")
        .is_none_or(|s| s.death_triggered_at.is_none()));
    assert!(e.damage_by_time.get(111.0).unwrap()[0].unwrap().lethal);
}

#[test]
fn a_blocked_instance_s_window_does_not_trigger() {
    // The slot is no longer a Dark Knight: the cast is an orphan and left out.
    let types = types();
    let mut roster = roster();
    roster[0].job = Job::WAR.into();
    let hit = BossAbilityType {
        id: "tb".into(),
        name: "tb".into(),
        base_damage: 400_000.0,
        damage_type: DamageType::Magical,
        target_pattern: TargetPattern::Targeted,
        boss_targetable: true,
        tank_buster: None,
        description: None,
        alias: None,
        multi_hit: None,
    };
    let timeline = TimelineFile {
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
        boss_ability_instances: vec![BossAbilityInstance {
            id: "h".into(),
            type_id: hit.id.clone(),
            effect_time: 104.0,
            target_slot_ids: vec!["s0".into()],
            ..Default::default()
        }],
        boss_ability_types: vec![hit],
        mitigation_instances: vec![mit("ld", "drk.living_dead", "s0", 100.0, &[])],
        phases: vec![],
        freeform_notes: vec![],
    };
    let e = evaluate_timeline(&timeline, &lookup_in!(&types), &no_gauges);
    assert_eq!(kinds(&e), vec![("orphan_mit", Some("ld"))]);
    assert!(e.damage_by_time.get(104.0).unwrap()[0].unwrap().lethal);
    assert!(!e.per_instance.contains_key("ld"));
}
