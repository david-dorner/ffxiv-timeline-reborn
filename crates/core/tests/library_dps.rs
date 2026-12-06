//! Damage dealer entries on the real library: file round trips and the damage
//! and shield scenarios. The roster and its numbers are in `library_common`.

mod library_common;

use std::collections::HashMap;

use ffxiv_timeline_core::data::resources::resources_for_job;
use ffxiv_timeline_core::domain::conflicts::Conflict;
use ffxiv_timeline_core::domain::damage::{
    compute_damage_timeline, effective_bar_footprint_seconds,
};
use ffxiv_timeline_core::domain::evaluate_timeline::evaluate_timeline;
use ffxiv_timeline_core::domain::job_hp::JobHpDefaults;
use ffxiv_timeline_core::domain::mit_windows::resolved_active_seconds;
use ffxiv_timeline_core::domain::types::{
    BossAbilityInstance, BossAbilityType, DamageType, Job, JobOrUnset, MitigationInstance,
    TargetPattern, TimelineFile,
};
use ffxiv_timeline_core::logic::mit_lane_order::ordered_slot_mits;
use ffxiv_timeline_core::persistence::serialize::{deserialize, serialize};
use ffxiv_timeline_core::prefs::mit_lane_layout::MitLaneLayout;
use ffxiv_timeline_core::state::timeline_store::MitInstanceInput;

use library_common::*;

// ─── Files ─────────────────────────────────────────────────────────────────

/// A saved timeline holding Mind drives the engine the same after a round trip
/// through the file.
#[test]
fn mind_survives_the_file_and_still_sizes_the_shields() {
    let (mut s, slot) = store_with(Job::SCH);
    s.set_slot_mind(0, Some(7_000.0), &JobHpDefaults::new());
    let finish_slot = {
        s.set_slot_job(1, JobOrUnset::Job(Job::DNC), &JobHpDefaults::new());
        s.timeline().expect("timeline").roster[1].id.clone()
    };
    let adloquium = s
        .add_mitigation_instance(MitInstanceInput {
            type_id: "sch.adloquium".to_string(),
            player_slot_id: slot.clone(),
            effect_time: 20.0,
            target_slot_ids: vec![slot.clone()],
            ..Default::default()
        })
        .expect("added");
    let finish = place(&mut s, "dnc.improvised_finish", &finish_slot, 40.0);
    let saved: TimelineFile = (**s.timeline().expect("timeline")).clone();
    let json = serialize(&saved);
    assert!(json.contains("\"mind\": 7000"), "{json}");
    let loaded = deserialize(&json, &JobHpDefaults::new()).expect("loads");
    assert_eq!(loaded, saved);
    assert_eq!(serialize(&loaded), json);

    let mut states = HashMap::new();
    compute_damage_timeline(
        &[],
        &[],
        &loaded.mitigation_instances,
        &lookup,
        &loaded.roster,
        Some(&mut states),
    );
    let hp_of = |id: &str, slot: usize| {
        states[id]
            .pools
            .iter()
            .find(|b| b.slot_index == slot)
            .map(|b| b.applied_hp)
    };
    // Mind 7,000: 540 x 7000 x 81 / 10000.
    assert_eq!(hp_of(&adloquium, 0), Some(30_618.0));
    // 5% of the recipient's HP; the Dancer slot has the DNC job default.
    let want = loaded.roster[1].hp.expect("HP seeded") * 5.0 / 100.0;
    let got = hp_of(&finish, 1).expect("the finish seeded a pool");
    assert!((got - want).abs() < 1e-6, "got {got}, want {want}");
}

// ─── Damage and shield scenarios ───────────────────────────────────────────

#[test]
fn received_modifiers_that_are_not_gcd_only_reach_ogcd_shields() {
    let roster = roster_with(&[(DNC, Job::MNK)]);
    let barrier = cast("mb", RDM, "rdm.magick_barrier", 50.0, &[]);
    let benison = cast("x", WHM, "whm.divine_benison", 55.0, &[WAR]);
    assert_eq!(size_on(&[barrier, benison], &roster, WAR), 27_599.0);
    let mantra = cast("mantra", DNC, "mnk.mantra", 50.0, &[]);
    let panhaima = cast("x", SGE, "sge.panhaima", 55.0, &[]);
    assert_eq!(size_on(&[mantra, panhaima], &roster, WAR), 11_565.0);
}

#[test]
fn natures_minne_reaches_every_slot_whichever_target_was_left_on_it() {
    let roster = roster_with(&[(DNC, Job::BRD)]);
    for targets in [&[][..], &[WAR][..]] {
        let mits = [
            cast("minne", DNC, "brd.natures_minne", 50.0, targets),
            cast("on-war", SCH, "sch.adloquium", 55.0, &[WAR]),
            cast("on-rdm", SCH, "sch.adloquium", 55.0, &[RDM]),
        ];
        let states = states_of(&mits, &roster);
        // 540 potency x 1.15.
        assert_eq!(pool(&states, "on-war", WAR), Some(32_645.0), "{targets:?}");
        assert_eq!(pool(&states, "on-rdm", RDM), Some(32_645.0), "{targets:?}");
    }
}

#[test]
fn a_single_ally_modifier_reaches_only_the_ally_it_was_cast_on() {
    let roster = roster_with(&[(DNC, Job::BRD)]);
    let mits = [
        cast("arrow", AST, "ast.the_arrow", 50.0, &[WAR]),
        cast("x", AST, "ast.celestial_intersection", 55.0, &[WAR]),
    ];
    assert_eq!(size_on(&mits, &roster, WAR), 23_130.0);
    let mits = [
        cast("arrow", AST, "ast.the_arrow", 50.0, &[WAR]),
        cast("x", AST, "ast.celestial_intersection", 55.0, &[RDM]),
    ];
    assert_eq!(size_on(&mits, &roster, RDM), 21_028.0);
}

// ─── Improvisation and Rising Rhythm ───────────────────────────────────────

/// An Improvisation by the Dancer at `improvisation` and its Finish at `finish`.
fn improvisation_with_finish(improvisation: f64, finish: f64) -> [MitigationInstance; 2] {
    [
        cast("imp", DNC, "dnc.improvisation", improvisation, &[]),
        MitigationInstance {
            parent_instance_id: Some("imp".to_string()),
            ..cast("x", DNC, "dnc.improvised_finish", finish, &[])
        },
    ]
}

#[test]
fn improvised_finish_grows_with_the_time_danced() {
    let roster = roster();
    // (finish time, stacks, percent of the recipient's max HP)
    let table = [
        (101.0, 0, 5.0),
        (103.0, 1, 6.0),
        (107.0, 2, 7.0),
        (109.0, 3, 8.0),
        (112.0, 4, 10.0),
        (115.0, 4, 10.0),
    ];
    for (finish, stacks, pct) in table {
        let mits = improvisation_with_finish(100.0, finish);
        for (slot, max_hp) in [(DNC, 205_000.0), (PLD, 325_000.0)] {
            let want = (max_hp * pct / 100.0_f64).round();
            assert_eq!(
                size_on(&mits, &roster, slot),
                want,
                "finish at {finish} ({stacks} stacks) on slot {slot}"
            );
        }
    }
    // Spot checks in HP: 7% of 205,000 and 10% of 205,000.
    assert_eq!(
        size_on(&improvisation_with_finish(100.0, 107.0), &roster, DNC),
        14_350.0
    );
    assert_eq!(
        size_on(&improvisation_with_finish(100.0, 112.0), &roster, DNC),
        20_500.0
    );
}

#[test]
fn improvised_finish_reaches_every_slot() {
    let roster = roster();
    let states = states_of(&improvisation_with_finish(100.0, 109.0), &roster);
    for slot in 0..roster.len() {
        assert!(pool(&states, "x", slot).is_some(), "slot {slot}");
    }
    // The dance itself carries no shield.
    assert!(states["imp"].pools.is_empty());
}

fn evaluated(
    timeline: &TimelineFile,
) -> ffxiv_timeline_core::domain::evaluate_timeline::TimelineEvaluation {
    evaluate_timeline(timeline, &lookup, &resources_for_job)
}

#[test]
fn a_placed_improvisation_gets_its_finish_at_fifteen_seconds_and_runs_to_its_end() {
    let (mut s, slot) = store_with(Job::DNC);
    let improvisation = place(&mut s, "dnc.improvisation", &slot, 100.0);
    let finishes = of_type(&s, "dnc.improvised_finish");
    assert_eq!(finishes.len(), 1);
    assert_eq!(finishes[0].effect_time, 115.0);
    assert_eq!(
        finishes[0].parent_instance_id.as_deref(),
        Some(improvisation.as_str())
    );
    let timeline = (**s.timeline().expect("timeline")).clone();
    let eval = evaluated(&timeline);
    assert!(eval.conflicts.is_empty(), "{:?}", eval.conflicts);
    let imp = timeline
        .mitigation_instances
        .iter()
        .find(|m| m.id == improvisation)
        .expect("placed");
    // The dance ends where the Finish is pressed (its full 15 s here); its recast
    // runs on regardless.
    assert_eq!(
        resolved_active_seconds(&eval.windows, imp, ty("dnc.improvisation")),
        15.0
    );
    let footprint = effective_bar_footprint_seconds(
        imp,
        ty("dnc.improvisation"),
        &timeline.mitigation_instances,
        &lookup,
        &eval.per_instance,
    );
    assert_eq!(footprint, 120.0);
    // 4 stacks: 10% of the recipient's max HP.
    let finish = &finishes[0];
    let hp = timeline.roster[0].hp.expect("HP seeded");
    let got = eval.per_instance[&finish.id]
        .pools
        .iter()
        .find(|p| p.slot_index == 0)
        .map(|p| p.applied_hp)
        .expect("a pool on the Dancer");
    assert_eq!(got, (hp * 0.10).round());
}

#[test]
fn without_a_finish_the_dance_runs_its_full_length_and_shields_nobody() {
    let (mut s, slot) = store_with(Job::DNC);
    let improvisation = place(&mut s, "dnc.improvisation", &slot, 100.0);
    let finish = of_type(&s, "dnc.improvised_finish")[0].id.clone();
    s.remove_mitigation_instance(&finish);
    let timeline = (**s.timeline().expect("timeline")).clone();
    let eval = evaluated(&timeline);
    let imp = timeline
        .mitigation_instances
        .iter()
        .find(|m| m.id == improvisation)
        .expect("placed");
    assert_eq!(
        resolved_active_seconds(&eval.windows, imp, ty("dnc.improvisation")),
        15.0
    );
    assert!(eval
        .per_instance
        .values()
        .all(|state| state.pools.is_empty()));
}

#[test]
fn a_finish_is_legal_up_to_the_last_second_of_the_dance_and_not_after() {
    let (mut s, slot) = store_with(Job::DNC);
    place(&mut s, "dnc.improvisation", &slot, 100.0);
    let mut timeline = (**s.timeline().expect("timeline")).clone();
    let finish = timeline
        .mitigation_instances
        .iter()
        .position(|m| m.type_id == "dnc.improvised_finish")
        .expect("spawned");
    for (at, outside) in [(101.0, false), (115.0, false), (116.0, true), (100.0, true)] {
        timeline.mitigation_instances[finish].effect_time = at;
        let eval = evaluated(&timeline);
        let flagged = eval
            .conflicts
            .iter()
            .any(|c| matches!(c, Conflict::OutsideParentWindow { .. }));
        assert_eq!(flagged, outside, "finish at {at}: {:?}", eval.conflicts);
    }
}

// ─── Barriers that other casts and hits act on ─────────────────────────────

/// A 100,000 magical hit on `slots` at `t` (every slot when empty).
fn hit_on(
    mits: &[MitigationInstance],
    roster: &ffxiv_timeline_core::domain::types::Roster,
    t: f64,
    slots: &[usize],
) -> HashMap<String, ffxiv_timeline_core::domain::damage::MitInstanceState> {
    let targeted = !slots.is_empty();
    let boss_type = BossAbilityType {
        id: "boss.hit".to_string(),
        name: "Hit".to_string(),
        base_damage: 100_000.0,
        damage_type: DamageType::Magical,
        target_pattern: if targeted {
            TargetPattern::Targeted
        } else {
            TargetPattern::Raidwide
        },
        boss_targetable: true,
        tank_buster: None,
        description: None,
        alias: None,
        multi_hit: None,
    };
    let hit = BossAbilityInstance {
        id: format!("hit-{t}"),
        type_id: boss_type.id.clone(),
        effect_time: t,
        target_slot_ids: slots.iter().map(|s| format!("s{s}")).collect(),
        no_full_heal_slot_ids: vec![],
        observed_damage: vec![],
        overrides: Default::default(),
        label: None,
        series: None,
    };
    let mut states = HashMap::new();
    compute_damage_timeline(
        &[hit],
        &[boss_type],
        mits,
        &lookup,
        roster,
        Some(&mut states),
    );
    states
}

#[test]
fn tempera_grassa_shortens_the_coat_recast_only_when_the_painters_own_shield_breaks() {
    let roster = roster_with(&[(DNC, Job::PCT)]);
    let mits = [
        cast("coat", DNC, "pct.tempera_coat", 0.0, &[]),
        MitigationInstance {
            parent_instance_id: Some("coat".to_string()),
            ..cast("grassa", DNC, "pct.tempera_grassa", 5.0, &[])
        },
    ];
    // A hit on the Warrior breaks the Warrior's copy of the shield only.
    let states = hit_on(&mits, &roster, 7.0, &[WAR]);
    assert_eq!(states["grassa"].absorbed_at, None);
    assert_eq!(states["coat"].absorbed_at, None);
    // A hit on the painter breaks the painter's own: 10% of 205,000 is 20,500.
    let states = hit_on(&mits, &roster, 7.0, &[DNC]);
    assert_eq!(states["grassa"].absorbed_at, Some(7.0));
}

#[test]
fn tempera_coat_reports_its_absorption_from_the_painters_own_pool() {
    // 20% of 205,000 is 41,000; a hit of 100,000 on the painter breaks it.
    let roster = roster_with(&[(DNC, Job::PCT)]);
    let mits = [cast("coat", DNC, "pct.tempera_coat", 0.0, &[])];
    let states = hit_on(&mits, &roster, 3.0, &[DNC]);
    assert_eq!(states["coat"].absorbed_at, Some(3.0));
    assert_eq!(pool(&states, "coat", DNC), Some(41_000.0));
    // The same hit on another slot leaves it alone.
    let states = hit_on(&mits, &roster, 3.0, &[WAR]);
    assert_eq!(states["coat"].absorbed_at, None);
}

// ─── Mitigation that must not stack, and single-hit windows ────────────────

#[test]
fn the_three_physical_ranged_party_mits_do_not_stack() {
    let table = [
        (Job::BRD, "brd.troubadour", Job::DNC, "dnc.shield_samba"),
        (Job::MCH, "mch.tactician", Job::DNC, "dnc.shield_samba"),
        (Job::BRD, "brd.troubadour", Job::MCH, "mch.tactician"),
    ];
    for (first_job, first, second_job, second) in table {
        // The first caster is slot 2, the second slot 6.
        let roster = roster_with(&[(SCH, first_job), (DNC, second_job)]);
        let mits = [
            cast("a", SCH, first, 0.0, &[]),
            cast("b", DNC, second, 5.0, &[]),
        ];
        // A hit at 8 takes 15% once (not 28% of the whole): 85,000, not 72,250.
        let at_8 = taken_by(&hit_damage(&mits, &roster, 8.0), RDM);
        assert_eq!(at_8, 85_000.0, "{first} then {second}");
        // The earlier one was cut when the later began: the later one runs to 20.
        let at_18 = taken_by(&hit_damage(&mits, &roster, 18.0), RDM);
        assert_eq!(at_18, 85_000.0, "{first} then {second} at 18");
        let at_21 = taken_by(&hit_damage(&mits, &roster, 21.0), RDM);
        assert_eq!(at_21, 100_000.0, "{first} then {second} at 21");
    }
}

#[test]
fn tengentsu_covers_four_seconds_on_its_caster_alone() {
    let roster = roster_with(&[(DNC, Job::SAM)]);
    let mits = [cast("t", DNC, "sam.third_eye", 50.0, &[])];
    assert_eq!(taken_by(&hit_damage(&mits, &roster, 52.0), DNC), 90_000.0);
    assert_eq!(taken_by(&hit_damage(&mits, &roster, 52.0), RDM), 100_000.0);
    assert_eq!(taken_by(&hit_damage(&mits, &roster, 55.0), DNC), 100_000.0);
}

// ─── Default lane order ─────────────────────────────────────────────────────

#[test]
fn an_untouched_damage_dealer_lane_lists_the_boss_debuff_first_and_personal_last() {
    let layout = MitLaneLayout::new();
    let order = |job: Job| ids(&ordered_slot_mits(job.into(), &layout));
    assert_eq!(
        order(Job::MNK),
        ["mnk.feint", "mnk.riddle_of_earth", "mnk.mantra"]
    );
    assert_eq!(order(Job::MCH), ["mch.tactician", "mch.dismantle"]);
    assert_eq!(order(Job::DNC), ["dnc.shield_samba", "dnc.improvisation"]);
    assert_eq!(order(Job::PCT), ["pct.addle", "pct.tempera_coat"]);
}
