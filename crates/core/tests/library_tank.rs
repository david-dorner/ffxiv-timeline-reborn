//! Tank entries on the real library: placement, lane order, and the damage and
//! shield scenarios. The roster and its numbers are in `library_common`.

mod library_common;

use std::collections::HashMap;

use ffxiv_timeline_core::domain::damage::{
    compute_damage_timeline, MitInstanceState, PlayerResults, PoolEnd,
};
use ffxiv_timeline_core::domain::effects::SpanEnd;
use ffxiv_timeline_core::domain::evaluate_timeline::{evaluate_timeline, TimelineEvaluation};
use ffxiv_timeline_core::domain::types::{
    BossAbilityInstance, BossAbilityType, DamageType, Job, MitigationInstance, ResourceDef, Roster,
    TargetPattern,
};
use ffxiv_timeline_core::logic::mit_lane_order::ordered_slot_mits;
use ffxiv_timeline_core::prefs::mit_lane_layout::{MitLaneEntry, MitLaneLayout};

use library_common::*;

// ─── Placement and lane order ──────────────────────────────────────────────

#[test]
fn a_limit_break_blocks_for_its_duration() {
    // Recast 0, so the shield duration is the footprint: LB2 lasts 12 s.
    let first = [instance("a", "pld.limit_break_2", "s2", 100.0)];
    assert!(!legal("pld.limit_break_2", &first, 111.0));
    assert!(legal("pld.limit_break_2", &first, 112.0));
}

#[test]
fn a_stored_layout_appends_new_default_hidden_types_hidden() {
    // A layout saved before the new entries existed lists the old Gunbreaker
    // entries, all visible.
    let old = [
        "gnb.rampart",
        "gnb.reprisal",
        "gnb.camouflage",
        "gnb.great_nebula",
        "gnb.heart_of_light",
        "gnb.heart_of_corundum",
        "gnb.superbolide",
    ];
    let stored: Vec<MitLaneEntry> = old
        .iter()
        .map(|id| MitLaneEntry {
            type_id: (*id).to_string(),
            hidden: false,
        })
        .collect();
    let mut layout = MitLaneLayout::new();
    layout.insert(Job::GNB, stored);
    let visible = ids(&ordered_slot_mits(Job::GNB.into(), &layout));
    // Aurora sits after the entry before it in the library (Heart of Corundum) and
    // Limit Break 3 after the hidden Limit Breaks that follow the Superbolide.
    let mut want: Vec<String> = old.iter().map(|s| (*s).to_string()).collect();
    want.insert(6, "gnb.aurora".to_string());
    want.push("gnb.limit_break_3".to_string());
    assert_eq!(visible, want);
}

#[test]
fn an_untouched_tank_job_takes_the_library_visibility() {
    let visible = ids(&ordered_slot_mits(Job::GNB.into(), &MitLaneLayout::new()));
    assert!(visible.contains(&"gnb.limit_break_3".to_string()));
    assert!(visible.contains(&"gnb.rampart".to_string()));
    assert!(visible.contains(&"gnb.aurora".to_string()));
    for hidden in ["gnb.limit_break_1", "gnb.limit_break_2"] {
        assert!(!visible.contains(&hidden.to_string()), "{hidden}");
    }
}

// ─── Damage and shield scenarios ───────────────────────────────────────────

#[test]
fn shake_it_off_ends_thrill_of_battle_at_the_dispel_second() {
    let roster = roster();
    let size_at = |t: f64| {
        let mits = [
            cast("thrill", WAR, "war.thrill_of_battle", 50.0, &[]),
            cast("shake", WAR, "war.shake_it_off", 55.0, &[]),
            cast("x", SCH, "sch.adloquium", t, &[WAR]),
        ];
        size_on(&mits, &roster, WAR)
    };
    assert_eq!(size_at(54.0), 34_065.0);
    assert_eq!(size_at(55.0), 28_387.0);
}

#[test]
fn divine_veil_is_ten_percent_of_the_paladins_hp_for_everyone() {
    let roster = roster();
    let states = states_of(&[cast("x", PLD, "pld.divine_veil", 55.0, &[])], &roster);
    for slot in 0..8 {
        assert_eq!(pool(&states, "x", slot), Some(32_500.0), "slot {slot}");
    }
}

#[test]
fn divine_veil_without_its_caster_falls_back_to_each_recipients_hp() {
    let roster = roster();
    let mut veil = cast("x", PLD, "pld.divine_veil", 55.0, &[]);
    veil.player_slot_id = "ghost".to_string();
    let states = states_of(&[veil], &roster);
    assert_eq!(pool(&states, "x", PLD), Some(32_500.0));
    assert_eq!(pool(&states, "x", DNC), Some(20_500.0));
}

#[test]
fn shake_it_off_grows_two_points_per_ended_effect_of_the_warriors_hp() {
    let roster = roster();
    let effects = [
        cast("thrill", WAR, "war.thrill_of_battle", 50.0, &[]),
        cast("damnation", WAR, "war.damnation", 50.0, &[]),
        cast("bloodwhetting", WAR, "war.bloodwhetting", 50.0, &[]),
    ];
    for (n, want) in [48_750.0, 55_250.0, 61_750.0, 68_250.0]
        .into_iter()
        .enumerate()
    {
        let mut mits: Vec<MitigationInstance> = effects[..n].to_vec();
        mits.push(cast("x", WAR, "war.shake_it_off", 55.0, &[]));
        assert_eq!(size_on(&mits, &roster, DNC), want, "n = {n}");
        assert_eq!(size_on(&mits, &roster, WAR), want, "n = {n}");
    }
}

#[test]
fn shake_it_off_with_thrill_up_uses_the_unbuffed_hp() {
    // Thrill of Battle (+20% max HP) is dispelled at the cast second.
    let mits = [
        cast("thrill", WAR, "war.thrill_of_battle", 50.0, &[]),
        cast("x", WAR, "war.shake_it_off", 55.0, &[]),
    ];
    assert_eq!(size_on(&mits, &roster(), WAR), 55_250.0);
}

#[test]
fn the_blackest_night_is_a_quarter_of_the_recipients_hp() {
    let roster = roster_with(&[(DNC, Job::DRK)]);
    let mits = [cast("x", DNC, "drk.the_blackest_night", 55.0, &[PLD])];
    assert_eq!(size_on(&mits, &roster, PLD), 81_250.0);
}

#[test]
fn reprisal_addle_and_feint_stack_on_magical_damage() {
    let roster = roster_with(&[(DNC, Job::MNK)]);
    let mits = [
        cast("a", PLD, "pld.reprisal", 55.0, &[]),
        cast("b", RDM, "rdm.addle", 55.0, &[]),
        cast("c", DNC, "mnk.feint", 55.0, &[]),
    ];
    let result = hit_damage(&mits, &roster, 60.0);
    // 100,000 x 0.9 x 0.9 x 0.95; a tank takes 80% of that.
    assert_close(taken_by(&result, SGE), 76_950.0, "non-tank");
    assert_close(taken_by(&result, PLD), 61_560.0, "tank");
}

#[test]
fn divine_veil_alone_against_a_raidwide() {
    let result = hit_damage(
        &[cast("v", PLD, "pld.divine_veil", 55.0, &[])],
        &roster(),
        60.0,
    );
    assert_close(taken_by(&result, SGE), 67_500.0, "non-tank");
    assert_close(taken_by(&result, WAR), 47_500.0, "tank");
}

/// Intervention from the Paladin on the Warrior at 50 after `extra`, hit at `t`;
/// the Warrior's damage.
fn intervention_damage(roster: &Roster, extra: Vec<MitigationInstance>, t: f64) -> f64 {
    let mut mits = extra;
    mits.push(cast("int", PLD, "pld.intervention", 50.0, &[WAR]));
    taken_by(&hit_damage(&mits, roster, t), WAR)
}

#[test]
fn intervention_under_the_paladins_rampart_is_twenty_percent() {
    let roster = roster();
    let rampart = cast("r", PLD, "pld.rampart", 40.0, &[]);
    // After the 4-second tier: (1 - 20%) x tank mastery.
    assert_close(
        intervention_damage(&roster, vec![rampart.clone()], 55.0),
        64_000.0,
        "after 4 s",
    );
    // Inside it, a further 10%.
    assert_close(
        intervention_damage(&roster, vec![rampart], 52.0),
        57_600.0,
        "inside 4 s",
    );
}

#[test]
fn intervention_without_a_gate_is_ten_percent() {
    let roster = roster();
    assert_close(
        intervention_damage(&roster, vec![], 55.0),
        72_000.0,
        "after 4 s",
    );
    assert_close(
        intervention_damage(&roster, vec![], 52.0),
        64_800.0,
        "inside 4 s",
    );
}

#[test]
fn intervention_ignores_a_rampart_held_by_another_tank() {
    // A third tank holds Rampart; the Warrior, who receives Intervention, does not.
    let roster = roster_with(&[(DNC, Job::DRK)]);
    let rampart = cast("r", DNC, "drk.rampart", 40.0, &[]);
    assert_close(
        intervention_damage(&roster, vec![rampart], 55.0),
        72_000.0,
        "gate on another slot",
    );
}

#[test]
fn tank_limit_breaks_cut_damage_for_everyone() {
    let roster = roster();
    for (id, want) in [
        ("pld.limit_break_1", 80_000.0),
        ("pld.limit_break_2", 60_000.0),
        ("pld.limit_break_3", 20_000.0),
    ] {
        let result = hit_damage(&[cast("x", PLD, id, 55.0, &[])], &roster, 58.0);
        assert_close(taken_by(&result, SGE), want, id);
    }
}

#[test]
fn two_overlapping_limit_breaks_do_not_stack() {
    let mits = [
        cast("a", PLD, "pld.limit_break_3", 55.0, &[]),
        cast("b", WAR, "war.limit_break_3", 56.0, &[]),
    ];
    let result = hit_damage(&mits, &roster(), 58.0);
    assert_close(taken_by(&result, SGE), 20_000.0, "not 4,000");
}

// ─── Scenarios with their own hits ─────────────────────────────────────────

/// Magical raidwides, one per `(second, raw damage)`, ids `hit0`, `hit1`, ...
fn raidwides(list: &[(f64, f64)]) -> (Vec<BossAbilityInstance>, Vec<BossAbilityType>) {
    let mut instances = Vec::new();
    let mut types = Vec::new();
    for (i, (t, damage)) in list.iter().enumerate() {
        types.push(BossAbilityType {
            id: format!("boss.{i}"),
            name: format!("Hit {i}"),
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
            id: format!("hit{i}"),
            type_id: format!("boss.{i}"),
            effect_time: *t,
            target_slot_ids: vec![],
            no_full_heal_slot_ids: vec![],
            observed_damage: vec![],
            overrides: Default::default(),
            label: None,
            series: None,
        });
    }
    (instances, types)
}

type Walk = (
    HashMap<String, PlayerResults>,
    HashMap<String, MitInstanceState>,
);

/// The damage walk of `hits` against `mits`: results by hit id, states by instance id.
fn walk(mits: &[MitigationInstance], roster: &Roster, hits: &[(f64, f64)]) -> Walk {
    let (instances, types) = raidwides(hits);
    let mut states = HashMap::new();
    let results =
        compute_damage_timeline(&instances, &types, mits, &lookup, roster, Some(&mut states));
    (results, states)
}

/// What the slot took to HP at the hit with id `hit`.
fn taken(walk: &Walk, hit: &str, slot: usize) -> f64 {
    taken_by(&walk.0[hit], slot)
}

/// The pool instance `id` put on `slot`, when it has one.
fn pool_end(walk: &Walk, id: &str, slot: usize) -> Option<(PoolEnd, f64)> {
    walk.1[id]
        .pools
        .iter()
        .find(|p| p.slot_index == slot)
        .map(|p| (p.end, p.ended_at))
}

fn no_gauges(_: Job) -> &'static [ResourceDef] {
    &[]
}

/// The whole evaluation of `mits` against raidwides.
fn evaluate(
    mits: &[MitigationInstance],
    roster: Roster,
    hits: &[(f64, f64)],
) -> TimelineEvaluation {
    let (store, _) = store_with(Job::DRK);
    let mut timeline = (**store.timeline().expect("timeline")).clone();
    let (instances, types) = raidwides(hits);
    timeline.roster = roster;
    timeline.boss_ability_instances = instances;
    timeline.boss_ability_types = types;
    timeline.mitigation_instances = mits.to_vec();
    evaluate_timeline(&timeline, &lookup, &no_gauges)
}

/// The standard roster with the Warrior at 200,000 HP, so a percentage of it is
/// told apart from a percentage of the 205,000 HP the other slots have.
fn warrior_200k() -> Roster {
    let mut roster = roster();
    roster[WAR].hp = Some(200_000.0);
    roster
}

#[test]
fn bloodwhetting_shields_the_warrior_for_six_percent_of_the_warriors_hp() {
    let roster = warrior_200k();
    let mits = [cast("x", WAR, "war.bloodwhetting", 50.0, &[])];
    let states = states_of(&mits, &roster);
    assert_eq!(pool(&states, "x", WAR), Some(12_000.0));
    assert_eq!(pool(&states, "x", DNC), None);
}

#[test]
fn nascent_flash_shields_the_target_for_six_percent_of_the_warriors_hp() {
    let roster = warrior_200k();
    let mits = [cast("x", WAR, "war.nascent_flash", 50.0, &[DNC])];
    let states = states_of(&mits, &roster);
    // The Warrior's 200,000 HP, not the dancer's 205,000.
    assert_eq!(pool(&states, "x", DNC), Some(12_000.0));
    assert_eq!(pool(&states, "x", WAR), None);
}

/// The standard roster with the Warrior and the Paladin holding a Strength.
fn tanks_with_strength(war: f64, pld: f64) -> Roster {
    let mut roster = warrior_200k();
    roster[WAR].strength = Some(war);
    roster[PLD].strength = Some(pld);
    roster
}

#[test]
fn bloodwhetting_with_a_strength_is_potency_times_strength_times_the_factor() {
    // 400 x 6,127 x 0.0085 = 20,831.8, rounded to a whole HP like every pool.
    let roster = tanks_with_strength(6_127.0, 6_127.0);
    let states = states_of(&[cast("x", WAR, "war.bloodwhetting", 50.0, &[])], &roster);
    assert_eq!(pool(&states, "x", WAR), Some(20_832.0));
    // The Warrior's 200,000 HP no longer matters.
    let mut roster = tanks_with_strength(6_127.0, 6_127.0);
    roster[WAR].hp = Some(325_000.0);
    let states = states_of(&[cast("x", WAR, "war.bloodwhetting", 50.0, &[])], &roster);
    assert_eq!(pool(&states, "x", WAR), Some(20_832.0));
}

#[test]
fn guardian_with_a_strength_is_a_thousand_potency_and_rounds_the_half_up() {
    // 1,000 x 6,127 x 0.0085 = 52,079.5 exactly.
    let roster = tanks_with_strength(6_127.0, 6_127.0);
    let states = states_of(&[cast("x", PLD, "pld.guardian", 50.0, &[])], &roster);
    assert_eq!(pool(&states, "x", PLD), Some(52_080.0));
}

#[test]
fn without_a_strength_the_percent_stand_ins_stay() {
    let roster = warrior_200k();
    let states = states_of(
        &[
            cast("bw", WAR, "war.bloodwhetting", 50.0, &[]),
            cast("g", PLD, "pld.guardian", 50.0, &[]),
        ],
        &roster,
    );
    assert_eq!(pool(&states, "bw", WAR), Some(12_000.0));
    // 15% of the Paladin's 325,000 HP.
    assert_eq!(pool(&states, "g", PLD), Some(48_750.0));
    // A Strength that is not a number counts as none.
    let mut roster = warrior_200k();
    roster[WAR].strength = Some(f64::NAN);
    let states = states_of(&[cast("x", WAR, "war.bloodwhetting", 50.0, &[])], &roster);
    assert_eq!(pool(&states, "x", WAR), Some(12_000.0));
}

#[test]
fn a_strength_outside_the_range_is_clamped_like_a_typed_one() {
    let size = |strength: f64| {
        let roster = tanks_with_strength(strength, strength);
        size_on(
            &[cast("x", WAR, "war.bloodwhetting", 50.0, &[])],
            &roster,
            WAR,
        )
    };
    assert_eq!(size(5.0), 340.0);
    assert_eq!(size(1e9), 68_000.0);
}

#[test]
fn nascent_flash_takes_the_size_from_the_warriors_strength_on_the_target() {
    // Strength 6,000: 400 x 6,000 x 0.0085 = 20,400 on the dancer; the dancer's
    // HP, the Warrior's HP and the Paladin's Strength do not enter.
    let roster = tanks_with_strength(6_000.0, 9_000.0);
    let states = states_of(
        &[cast("x", WAR, "war.nascent_flash", 50.0, &[DNC])],
        &roster,
    );
    assert_eq!(pool(&states, "x", DNC), Some(20_400.0));
    assert_eq!(pool(&states, "x", WAR), None);
}

#[test]
fn a_potency_shield_without_its_casters_slot_uses_the_recipients_percent() {
    let roster = tanks_with_strength(6_127.0, 6_127.0);
    let mut flash = cast("x", WAR, "war.nascent_flash", 50.0, &[DNC]);
    flash.player_slot_id = "ghost".to_string();
    let states = states_of(&[flash], &roster);
    // 6% of the dancer's 205,000 HP.
    assert_eq!(pool(&states, "x", DNC), Some(12_300.0));
}

#[test]
fn a_strength_shield_takes_the_hit_before_the_player_hp() {
    // 100,000 x 0.9 x 0.9 x 0.8 = 64,800 after both parts of Bloodwhetting and
    // Tank Mastery; the 20,832 shield takes its share.
    let roster = tanks_with_strength(6_127.0, 6_127.0);
    let mits = [cast("x", WAR, "war.bloodwhetting", 0.0, &[])];
    let w = walk(&mits, &roster, &[(2.0, 100_000.0)]);
    assert_close(taken(&w, "hit0", WAR), 43_968.0, "taken");
    // Without a Strength: the 6% of 200,000 stand-in.
    let w = walk(&mits, &warrior_200k(), &[(2.0, 100_000.0)]);
    assert_close(taken(&w, "hit0", WAR), 64_800.0 - 12_000.0, "no strength");
}

#[test]
fn stem_the_tide_lasts_twenty_seconds() {
    let roster = warrior_200k();
    let mits = [cast("x", WAR, "war.nascent_flash", 50.0, &[DNC])];
    // The 10% lasts 8 s; at 69 only the shield is left: 100,000 - 12,000.
    assert_close(
        taken(&walk(&mits, &roster, &[(69.0, 100_000.0)]), "hit0", DNC),
        88_000.0,
        "69",
    );
    assert_close(
        taken(&walk(&mits, &roster, &[(71.0, 100_000.0)]), "hit0", DNC),
        100_000.0,
        "71",
    );
}

#[test]
fn shake_it_off_ends_bloodwhettings_mitigation_but_not_its_shield() {
    let roster = warrior_200k();
    let mits = [
        cast("bw", WAR, "war.bloodwhetting", 50.0, &[]),
        cast("x", WAR, "war.shake_it_off", 53.0, &[]),
    ];
    // A raw 100,000 at 55 is 80,000 after Tank Mastery; Bloodwhetting's 10% is gone.
    // Stem the Tide (12,000) and Shake It Off with one effect ended
    // (17% of 200,000 = 34,000) take 46,000 of it.
    let w = walk(&mits, &roster, &[(55.0, 100_000.0)]);
    assert_close(taken(&w, "hit0", WAR), 34_000.0, "after the dispel");
    // The same hit at 52, before the dispel: both 10% parts, no Shake It Off yet.
    let w = walk(&mits, &roster, &[(52.0, 100_000.0)]);
    assert_close(
        taken(&w, "hit0", WAR),
        100_000.0 * 0.9 * 0.9 * 0.8 - 12_000.0,
        "before",
    );
}

#[test]
fn stem_the_tide_drains_before_shake_it_off() {
    let roster = warrior_200k();
    let mits = [
        cast("bw", WAR, "war.bloodwhetting", 50.0, &[]),
        cast("x", WAR, "war.shake_it_off", 53.0, &[]),
    ];
    // 16,000 raw is 12,800 after Tank Mastery: the 12,000 of Stem the Tide go first,
    // 800 come out of Shake It Off's 34,000.
    let w = walk(&mits, &roster, &[(55.0, 16_000.0)]);
    assert_close(taken(&w, "hit0", WAR), 0.0, "taken");
    assert_close(
        w.0["hit0"][WAR].expect("hit").active_shields_after,
        33_200.0,
        "left",
    );
    assert_eq!(pool_end(&w, "bw", WAR), Some((PoolEnd::Consumed, 55.0)));
    assert_eq!(pool_end(&w, "x", WAR).map(|p| p.0), Some(PoolEnd::Expired));
}

#[test]
fn shields_drain_in_the_order_of_their_statuses() {
    // Shake It Off (priority 19) is cast first and expires first of the three
    // after The Blackest Night, yet Stem the Tide (8) still drains before it.
    let roster = roster_with(&[(DNC, Job::DRK)]);
    let mut roster = roster;
    roster[WAR].hp = Some(200_000.0);
    let mits = [
        cast("x", WAR, "war.shake_it_off", 30.0, &[]),
        cast("bw", WAR, "war.bloodwhetting", 45.0, &[]),
        cast("tbn", DNC, "drk.the_blackest_night", 50.0, &[WAR]),
    ];
    // 85,000 raw is 68,000 after Tank Mastery at 54, past Bloodwhetting's 8 s. The
    // Blackest Night (25% of 200,000 = 50,000) goes first, then Stem the Tide
    // (12,000), then 6,000 of Shake It Off (15% of 200,000 = 30,000).
    let w = walk(&mits, &roster, &[(54.0, 85_000.0)]);
    assert_close(taken(&w, "hit0", WAR), 0.0, "taken");
    assert_close(
        w.0["hit0"][WAR].expect("hit").active_shields_after,
        24_000.0,
        "left",
    );
    assert_eq!(pool_end(&w, "tbn", WAR), Some((PoolEnd::Consumed, 54.0)));
    assert_eq!(pool_end(&w, "bw", WAR), Some((PoolEnd::Consumed, 54.0)));
    assert_eq!(pool_end(&w, "x", WAR).map(|p| p.0), Some(PoolEnd::Expired));
}

#[test]
fn shake_it_off_ends_damnations_mitigation_and_its_primeval_impulse() {
    let roster = warrior_200k();
    let dispelled = [
        cast("dam", WAR, "war.damnation", 50.0, &[]),
        cast("x", WAR, "war.shake_it_off", 53.0, &[]),
    ];
    // 52: Damnation's 40% in force, no shield yet: 100,000 x 0.6 x 0.8.
    let w = walk(&dispelled, &roster, &[(52.0, 100_000.0)]);
    assert_close(taken(&w, "hit0", WAR), 48_000.0, "before the dispel");
    // 54: 80,000 less the shield (15% + 2% of 200,000); Damnation is gone.
    let w = walk(&dispelled, &roster, &[(54.0, 100_000.0)]);
    assert_close(taken(&w, "hit0", WAR), 46_000.0, "after the dispel");
    // The dispel ends Damnation and what it was waiting to start: no regen.
    let e = evaluate(&dispelled, roster.clone(), &[(54.0, 100_000.0)]);
    let regen = &e.effects["dam"][1];
    assert_eq!(regen.name, "Primeval Impulse");
    assert_eq!((regen.armed_until, regen.end), (Some(53.0), 53.0));
    assert_eq!(regen.cause, SpanEnd::CutShort);
    // Without the dispel, damage taken starts it (a hit at 54 takes HP).
    let alone = [dispelled[0].clone()];
    let e = evaluate(&alone, roster.clone(), &[(54.0, 100_000.0)]);
    let regen = &e.effects["dam"][1];
    assert_eq!(
        (regen.start, regen.armed_until, regen.end),
        (50.0, Some(54.0), 69.0)
    );
    // With no hit it starts when the effect ends.
    let e = evaluate(&alone, roster, &[]);
    let regen = &e.effects["dam"][1];
    assert_eq!((regen.armed_until, regen.end), (Some(65.0), 80.0));
}

#[test]
fn shake_it_off_draws_its_regen_for_fifteen_seconds() {
    let roster = warrior_200k();
    let mits = [cast("x", WAR, "war.shake_it_off", 53.0, &[])];
    let e = evaluate(&mits, roster, &[(54.0, 1.0)]);
    let regen = &e.effects["x"][1];
    assert_eq!(
        (regen.name.as_str(), regen.start, regen.end),
        ("Shake It Off regen", 53.0, 68.0)
    );
}

#[test]
fn shadowed_vigil_draws_vigilant_for_twenty_seconds_and_mitigates_for_fifteen() {
    let roster = roster_with(&[(PLD, Job::DRK)]);
    let mits = [cast("x", PLD, "drk.shadowed_vigil", 50.0, &[])];
    let w = walk(&mits, &roster, &[(64.0, 100_000.0), (66.0, 100_000.0)]);
    // 100,000 x 0.6 x 0.8 inside the 15 s, 80,000 after it.
    assert_close(taken(&w, "hit0", PLD), 48_000.0, "inside");
    assert_close(taken(&w, "hit1", PLD), 80_000.0, "after");
    // The first hit leaves 52% HP, so the heal waits out its 20 s.
    let e = evaluate(&mits, roster, &[(64.0, 100_000.0)]);
    let vigilant = e.effects["x"].last().expect("Vigilant span");
    assert_eq!(
        (vigilant.name.as_str(), vigilant.start, vigilant.end),
        ("Vigilant", 50.0, 70.0)
    );
}

#[test]
fn limit_break_two_lasts_twelve_seconds() {
    let roster = roster();
    let lb = [cast("x", PLD, "pld.limit_break_2", 55.0, &[])];
    assert_close(
        taken_by(&hit_damage(&lb, &roster, 66.0), SGE),
        60_000.0,
        "inside",
    );
    assert_close(
        taken_by(&hit_damage(&lb, &roster, 68.0), SGE),
        100_000.0,
        "after",
    );
}

#[test]
fn aurora_can_be_given_to_another_player() {
    let roster = roster_with(&[(PLD, Job::GNB)]);
    let mits = [cast("a", PLD, "gnb.aurora", 50.0, &[WAR])];
    let evaluation = evaluate(&mits, roster, &[]);
    assert!(
        evaluation.conflicts.is_empty(),
        "{:?}",
        evaluation.conflicts
    );
    let regen = &evaluation.effects["a"][0];
    assert_eq!(
        (regen.name.as_str(), regen.start, regen.end),
        ("Aurora regen", 50.0, 68.0)
    );
}

#[test]
fn aurora_has_two_charges_of_sixty_seconds() {
    let two = [
        instance("a", "gnb.aurora", "s2", 100.0),
        instance("b", "gnb.aurora", "s2", 101.0),
    ];
    assert!(legal("gnb.aurora", &two[..1], 101.0));
    assert!(!legal("gnb.aurora", &two, 159.0));
    assert!(legal("gnb.aurora", &two, 160.0));
}

// ─── Living Dead ───────────────────────────────────────────────────────────

/// The Dark Knight is slot 0 with 300,000 HP; a raw hit of 400,000 is 320,000
/// after Tank Mastery and a raw hit of 100,000 is 80,000.
fn dark_knight_evaluation(living_dead_at: f64, hits: &[(f64, f64)]) -> TimelineEvaluation {
    let mut roster = roster_with(&[(PLD, Job::DRK)]);
    roster[PLD].hp = Some(300_000.0);
    let mits = [cast("ld", PLD, "drk.living_dead", living_dead_at, &[])];
    let evaluation = evaluate(&mits, roster, hits);
    assert!(
        evaluation.conflicts.is_empty(),
        "{:?}",
        evaluation.conflicts
    );
    evaluation
}

/// (damage to HP, HP after, lethal) of the Dark Knight's chip at `t`.
fn chip(evaluation: &TimelineEvaluation, t: f64) -> (f64, f64, bool) {
    let r = evaluation
        .damage_by_time
        .get(t)
        .and_then(|r| r[PLD])
        .expect("a chip");
    (r.damage_taken_to_hp, r.hp_after, r.lethal)
}

/// When Walking Dead started, if it did.
fn triggered_at(evaluation: &TimelineEvaluation) -> Option<f64> {
    evaluation
        .per_instance
        .get("ld")
        .and_then(|state| state.death_triggered_at)
}

#[test]
fn a_lethal_hit_inside_living_dead_starts_walking_dead() {
    let e = dark_knight_evaluation(
        100.0,
        &[(104.0, 400_000.0), (113.0, 400_000.0), (115.0, 400_000.0)],
    );
    assert_eq!(chip(&e, 104.0), (320_000.0, 1.0, false));
    assert_eq!(triggered_at(&e), Some(104.0));
    // Walking Dead runs from 104 to 114.
    assert_eq!(chip(&e, 113.0), (320_000.0, 1.0, false));
    assert_eq!(chip(&e, 115.0), (320_000.0, 0.0, true));
}

#[test]
fn living_dead_does_not_trigger_when_the_hit_comes_after_it() {
    let e = dark_knight_evaluation(100.0, &[(111.0, 400_000.0)]);
    assert!(chip(&e, 111.0).2, "the window ended at 110");
    assert_eq!(triggered_at(&e), None);
}

#[test]
fn a_hit_on_the_last_second_of_living_dead_still_triggers_it() {
    let e = dark_knight_evaluation(100.0, &[(110.0, 400_000.0)]);
    assert!(!chip(&e, 110.0).2);
    assert_eq!(triggered_at(&e), Some(110.0));
}

#[test]
fn a_hit_that_does_not_kill_triggers_nothing_and_living_dead_does_not_mitigate() {
    let e = dark_knight_evaluation(100.0, &[(104.0, 100_000.0), (105.0, 100_000.0)]);
    assert_eq!(chip(&e, 104.0).0, 80_000.0);
    assert_eq!(chip(&e, 105.0).0, 80_000.0);
    assert_eq!(triggered_at(&e), None);
}

// ─── Default order ─────────────────────────────────────────────────────────

#[test]
fn an_untouched_tank_job_shows_its_visible_entries_in_the_same_order() {
    let want: [(Job, &[&str]); 4] = [
        (
            Job::PLD,
            &[
                "pld.rampart",
                "pld.guardian",
                "pld.bulwark",
                "pld.holy_sheltron",
                "pld.intervention",
                "pld.reprisal",
                "pld.divine_veil",
                "pld.passage_of_arms",
                "pld.hallowed_ground",
                "pld.limit_break_3",
            ],
        ),
        (
            Job::WAR,
            &[
                "war.rampart",
                "war.damnation",
                "war.thrill_of_battle",
                "war.equilibrium",
                "war.bloodwhetting",
                "war.nascent_flash",
                "war.reprisal",
                "war.shake_it_off",
                "war.holmgang",
                "war.limit_break_3",
            ],
        ),
        (
            Job::DRK,
            &[
                "drk.rampart",
                "drk.shadowed_vigil",
                "drk.dark_mind",
                "drk.the_blackest_night",
                "drk.oblation",
                "drk.reprisal",
                "drk.dark_missionary",
                "drk.living_dead",
                "drk.limit_break_3",
            ],
        ),
        (
            Job::GNB,
            &[
                "gnb.rampart",
                "gnb.great_nebula",
                "gnb.camouflage",
                "gnb.heart_of_corundum",
                "gnb.aurora",
                "gnb.reprisal",
                "gnb.heart_of_light",
                "gnb.superbolide",
                "gnb.limit_break_3",
            ],
        ),
    ];
    for (job, ids_want) in want {
        let visible = ids(&ordered_slot_mits(job.into(), &MitLaneLayout::new()));
        assert_eq!(visible, ids_want, "{job:?}");
    }
}
