//! Healer entries on the real library: placement and auto-spawn on their lanes,
//! lane visibility, file round trips, and the damage and shield scenarios.
//! Sizes are read from the engine's per-instance state; potency sizes are whole
//! numbers, so they are compared exactly. The roster and its numbers are in
//! `library_common`.

mod library_common;

use std::collections::HashMap;

use ffxiv_timeline_core::data::mit_library::{get_gated_children_of, get_mit_by_id};
use ffxiv_timeline_core::domain::damage::{effective_bar_footprint_seconds, PoolEnd};
use ffxiv_timeline_core::domain::job_hp::JobHpDefaults;
use ffxiv_timeline_core::domain::types::{child_auto_spawns, Job, MitigationInstance};
use ffxiv_timeline_core::logic::mit_lane_order::ordered_slot_mits;
use ffxiv_timeline_core::persistence::serialize::{deserialize, serialize};
use ffxiv_timeline_core::prefs::mit_lane_layout::MitLaneLayout;

use library_common::*;

// ─── Placement, auto-spawn, lane order and files ───────────────────────────

#[test]
fn a_second_adloquium_is_legal_three_seconds_later_but_not_two() {
    let first = [instance("a", "sch.adloquium", "s2", 100.0)];
    assert!(!legal("sch.adloquium", &first, 102.0));
    assert!(legal("sch.adloquium", &first, 103.0));
    assert!(!legal("sch.adloquium", &first, 100.0));
}

#[test]
fn the_same_holds_for_every_gcd_shield_lane() {
    for id in [
        "sch.concitation",
        "sge.eukrasian_diagnosis",
        "sge.eukrasian_prognosis_ii",
    ] {
        let first = [instance("a", id, "s2", 100.0)];
        assert!(!legal(id, &first, 102.0), "{id} at +2");
        assert!(legal(id, &first, 103.0), "{id} at +3");
    }
}

#[test]
fn a_gcd_cast_blocks_for_its_recast_only() {
    let adloquium = ty("sch.adloquium");
    let inst = instance("a", "sch.adloquium", "s2", 55.0);
    let footprint = effective_bar_footprint_seconds(
        &inst,
        adloquium,
        std::slice::from_ref(&inst),
        &lookup,
        &HashMap::new(),
    );
    assert_eq!(footprint, 2.5);
    assert_eq!(footprint_of("sch.adloquium"), 2.5);
}

#[test]
fn entries_that_are_not_gcd_casts_keep_the_longer_of_recast_and_duration() {
    for (id, want) in [
        ("whm.divine_benison", 30.0),
        ("ast.the_spire", 30.0),
        ("ast.celestial_intersection", 30.0),
        ("sge.holos", 120.0),
        ("pld.limit_break_3", 8.0),
    ] {
        assert_eq!(footprint_of(id), want, "{id}");
        assert!(!ty(id).gcd, "{id}");
    }
}

#[test]
fn seraphism_spawns_nothing_because_accession_and_manifestation_are_forms_of_two_casts() {
    let (mut s, slot) = store_with(Job::SCH);
    place(&mut s, "sch.seraphism", &slot, 10.0);
    assert!(get_mit_by_id("sch.accession").is_none());
    assert!(get_mit_by_id("sch.manifestation").is_none());
    assert_eq!(
        s.timeline().expect("timeline").mitigation_instances.len(),
        1
    );
}

#[test]
fn neutral_sect_spawns_sun_sign_only() {
    let (mut s, slot) = store_with(Job::AST);
    place(&mut s, "ast.neutral_sect", &slot, 10.0);
    let sun_sign = of_type(&s, "ast.sun_sign");
    assert_eq!(sun_sign.len(), 1);
    assert_eq!(sun_sign[0].effect_time, 12.0);
    assert!(of_type(&s, "ast.helios_conjunction").is_empty());
    assert!(of_type(&s, "ast.aspected_benefic").is_empty());
    assert_eq!(
        s.timeline().expect("timeline").mitigation_instances.len(),
        2
    );
}

#[test]
fn a_follow_up_is_never_created_with_its_parent() {
    for (job, parent, child) in [
        (Job::AST, "ast.macrocosmos", "ast.microcosmos"),
        (Job::AST, "ast.horoscope", "ast.horoscope_activate"),
        (Job::AST, "ast.earthly_star", "ast.stellar_detonation"),
        (Job::WHM, "whm.liturgy_of_the_bell", "whm.liturgy_end"),
    ] {
        let (mut s, slot) = store_with(job);
        place(&mut s, parent, &slot, 10.0);
        assert!(of_type(&s, child).is_empty(), "{child}");
        assert_eq!(
            s.timeline().expect("timeline").mitigation_instances.len(),
            1,
            "{parent}"
        );
    }
}

#[test]
fn temperance_still_spawns_divine_caress() {
    let (mut s, slot) = store_with(Job::WHM);
    place(&mut s, "whm.temperance", &slot, 10.0);
    let caress = of_type(&s, "whm.divine_caress");
    assert_eq!(caress.len(), 1);
    assert_eq!(caress[0].effect_time, 12.0);
}

#[test]
fn seraphism_has_no_gated_children_and_neutral_sect_has_only_sun_sign() {
    assert!(get_gated_children_of("sch.seraphism").is_empty());
    let sect: Vec<&str> = get_gated_children_of("ast.neutral_sect")
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(sect, ["ast.sun_sign"]);
    assert!(child_auto_spawns(ty("ast.sun_sign")));
}

#[test]
fn no_existing_child_is_targeted() {
    // Nothing that spawned before stops spawning.
    for id in [
        "whm.divine_caress",
        "sch.consolation",
        "ast.sun_sign",
        "pct.tempera_grassa",
    ] {
        assert!(child_auto_spawns(ty(id)), "{id}");
    }
}

/// A timeline written before Mind existed (no such key) reads and writes back
/// byte for byte.
#[test]
fn a_file_without_mind_round_trips_byte_for_byte() {
    let (mut s, slot) = store_with(Job::WHM);
    place(&mut s, "whm.temperance", &slot, 12.0);
    place(&mut s, "whm.divine_benison", &slot, 30.0);
    // A healer gets its Mind when it gets its job; drop it to get an older file's shape.
    let mut legacy = s.timeline().expect("timeline").clone();
    let slot = &mut std::sync::Arc::make_mut(&mut legacy).roster[0];
    slot.mind = None;
    slot.mind_manual = None;
    let json = serialize(&legacy);
    assert!(!json.contains("\"mind\""), "{json}");
    let loaded = deserialize(&json, &JobHpDefaults::new()).expect("loads");
    assert_eq!(serialize(&loaded), json);
}

/// A saved timeline from before Mind existed: healers on the roster,
/// held and child instances, phases, a pre-pull. It loads and writes back byte
/// for byte.
#[test]
fn a_saved_timeline_from_before_mind_reserializes_byte_for_byte() {
    // Windows checkouts may store the fixture with CRLF line endings.
    let text = include_str!("fixtures/plain_timeline.fftl").replace("\r\n", "\n");
    assert!(!text.contains("\"mind\""));
    let loaded = deserialize(&text, &JobHpDefaults::new()).expect("loads");
    assert!(loaded.roster.iter().any(|s| s.job == Job::WHM.into()));
    assert!(loaded.roster.iter().all(|s| s.mind.is_none()));
    // The fixture is a version-3 file; only its version changes on the way back.
    assert_eq!(
        serialize(&loaded),
        text.replacen("\"schema_version\": 3,", "\"schema_version\": 5,", 1)
    );
}

#[test]
fn an_untouched_healer_job_takes_the_library_visibility() {
    let sge = ids(&ordered_slot_mits(Job::SGE.into(), &MitLaneLayout::new()));
    for hidden in ["sge.pepsis", "sge.druochole"] {
        assert!(!sge.contains(&hidden.to_string()), "{hidden}");
    }
    for shown in [
        "sge.eukrasian_diagnosis",
        "sge.ixochole",
        "sge.zoe",
        "sge.krasis",
        "sge.rhizomata",
    ] {
        assert!(sge.contains(&shown.to_string()), "{shown}");
    }
}

// ─── Damage and shield scenarios ───────────────────────────────────────────

#[test]
fn potency_sizes_of_every_healer_shield() {
    // (entry, caster slot, parent entry for a gated child, expected HP)
    let table: [(&str, usize, Option<&str>, f64); 14] = [
        // Accession and Manifestation are Concitation and Adloquium under Seraphism.
        ("sch.concitation", SCH, Some("sch.seraphism"), 22_710.0),
        ("sch.adloquium", SCH, Some("sch.seraphism"), 34_065.0),
        ("sch.concitation", SCH, None, 18_925.0),
        ("sge.eukrasian_prognosis_ii", SGE, None, 18_925.0),
        ("ast.celestial_intersection", AST, None, 21_028.0),
        ("whm.divine_benison", WHM, None, 26_285.0),
        ("sch.adloquium", SCH, None, 28_387.0),
        ("sge.eukrasian_diagnosis", SGE, None, 28_387.0),
        ("sch.consolation", SCH, Some("sch.summon_seraph"), 8_542.0),
        ("sge.panhaima", SGE, None, 10_514.0),
        ("sge.holos", SGE, None, 15_771.0),
        ("sge.haima", SGE, None, 15_771.0),
        ("ast.the_spire", AST, None, 21_028.0),
        ("whm.divine_caress", WHM, Some("whm.temperance"), 21_028.0),
    ];
    let roster = roster();
    for (type_id, caster, parent, expected) in table {
        let mut mits = Vec::new();
        if let Some(parent) = parent {
            // Divine Caress is cast 25 s into Temperance's zone, after its 20 s
            // window ended; the others sit inside their parent's window.
            let parent_time = if type_id == "whm.divine_caress" {
                30.0
            } else {
                53.0
            };
            mits.push(cast("parent", caster, parent, parent_time, &[]));
        }
        // Targeted entries reach the Warrior, party entries everyone.
        mits.push(cast("x", caster, type_id, 55.0, &[WAR]));
        assert_eq!(size_on(&mits, &roster, WAR), expected, "{type_id}");
    }
}

#[test]
fn neutral_sect_enlarges_the_astrologian_shields() {
    let roster = roster();
    // 312.5 potency gives 16,427.8125 and 625 gives 32,855.625 before the
    // 1.2 of Neutral Sect.
    let helios = [
        cast("ns", AST, "ast.neutral_sect", 53.0, &[]),
        cast("x", AST, "ast.helios_conjunction", 55.0, &[]),
    ];
    assert_eq!(size_on(&helios, &roster, WAR), 19_713.0);
    let benefic = [
        cast("ns", AST, "ast.neutral_sect", 53.0, &[]),
        cast("x", AST, "ast.aspected_benefic", 55.0, &[WAR]),
    ];
    assert_eq!(size_on(&benefic, &roster, WAR), 39_427.0);
}

/// Adloquium cast by the Scholar on the Warrior at 55, after `extra`.
fn adloquium_with(extra: Vec<MitigationInstance>) -> f64 {
    let mut mits = extra;
    mits.push(cast("x", SCH, "sch.adloquium", 55.0, &[WAR]));
    size_on(&mits, &roster(), WAR)
}

fn war_rampart() -> MitigationInstance {
    cast("rampart", WAR, "war.rampart", 50.0, &[])
}

fn asylum() -> MitigationInstance {
    cast("asylum", WHM, "whm.asylum", 50.0, &[])
}

fn dissipation() -> MitigationInstance {
    cast("dissipation", SCH, "sch.dissipation", 50.0, &[])
}

fn fey_illumination() -> MitigationInstance {
    cast("fey", SCH, "sch.fey_illumination", 50.0, &[])
}

#[test]
fn rampart_asylum_and_thrill_enlarge_a_shield_on_the_recipient() {
    assert_eq!(adloquium_with(vec![war_rampart()]), 32_645.0);
    assert_eq!(adloquium_with(vec![war_rampart(), asylum()]), 35_910.0);
    let thrill = cast("thrill", WAR, "war.thrill_of_battle", 50.0, &[]);
    assert_eq!(adloquium_with(vec![thrill]), 34_065.0);
}

#[test]
fn dissipation_enlarges_the_scholars_own_gcd_shield() {
    assert_eq!(adloquium_with(vec![dissipation()]), 34_065.0);
    assert_eq!(adloquium_with(vec![dissipation(), asylum()]), 37_471.0);
}

#[test]
fn modifiers_multiply_across_entries() {
    let roster = roster();
    let size = |type_id: &str, extra: Vec<MitigationInstance>| {
        let mut mits = extra;
        mits.push(cast("x", SCH, type_id, 55.0, &[WAR]));
        size_on(&mits, &roster, WAR)
    };
    assert_eq!(
        size("sch.concitation", vec![dissipation(), fey_illumination()]),
        24_981.0
    );
    let seraphism = cast("seraphism", SCH, "sch.seraphism", 53.0, &[]);
    assert_eq!(
        size(
            "sch.concitation",
            vec![seraphism.clone(), asylum(), fey_illumination()]
        ),
        27_479.0
    );
    // 648 potency is 34,064.712 before the modifiers; 1.1 x 1.1 gives 41,218.
    assert_eq!(
        size(
            "sch.adloquium",
            vec![seraphism, asylum(), fey_illumination()]
        ),
        41_218.0
    );
}

#[test]
fn temperance_reaches_neither_divine_caress_nor_an_ogcd_shield() {
    // Both are abilities, not spells: Temperance's +20% healing is for spells.
    let roster = roster();
    let temperance = cast("temperance", WHM, "whm.temperance", 53.0, &[]);
    let caress = cast("x", WHM, "whm.divine_caress", 55.0, &[]);
    assert_eq!(
        size_on(&[temperance.clone(), caress], &roster, WAR),
        21_028.0
    );
    let benison = cast("x", WHM, "whm.divine_benison", 55.0, &[WAR]);
    assert_eq!(size_on(&[temperance, benison], &roster, WAR), 26_285.0);
}

#[test]
fn fey_illumination_does_not_reach_an_ogcd_shield() {
    let panhaima = cast("x", SGE, "sge.panhaima", 55.0, &[]);
    assert_eq!(
        size_on(&[fey_illumination(), panhaima], &roster(), WAR),
        10_514.0
    );
}

#[test]
fn sage_modifiers() {
    let roster = roster();
    let with = |modifier_id: &str, type_id: &str| {
        let m = cast("mod", SGE, modifier_id, 50.0, &[]);
        size_on(&[m, cast("x", SGE, type_id, 55.0, &[WAR])], &roster, WAR)
    };
    assert_eq!(
        with("sge.physis_ii", "sge.eukrasian_prognosis_ii"),
        20_817.0
    );
    assert_eq!(
        with("sge.philosophia", "sge.eukrasian_prognosis_ii"),
        22_710.0
    );
    assert_eq!(with("sge.zoe", "sge.eukrasian_prognosis_ii"), 28_387.0);
    assert_eq!(with("sge.zoe", "sge.eukrasian_diagnosis"), 42_581.0);
}

#[test]
fn mind_scales_the_shield() {
    let mut roster = roster();
    let mits = [cast("x", SCH, "sch.adloquium", 55.0, &[WAR])];
    roster[SCH].mind = Some(7_000.0);
    assert_eq!(size_on(&mits, &roster, WAR), 30_618.0);
    roster[SCH].mind = Some(5_000.0);
    assert_eq!(size_on(&mits, &roster, WAR), 21_870.0);
}

#[test]
fn a_rampart_on_one_tank_enlarges_only_that_tanks_party_shield() {
    // Applied per recipient: the app's rule for party shields.
    let roster = roster();
    let mits = [
        cast("rampart", PLD, "pld.rampart", 50.0, &[]),
        cast("x", SCH, "sch.concitation", 55.0, &[]),
    ];
    let states = states_of(&mits, &roster);
    assert_eq!(pool(&states, "x", PLD), Some(21_764.0));
    for slot in 1..8 {
        assert_eq!(pool(&states, "x", slot), Some(18_925.0), "slot {slot}");
    }
}

#[test]
fn the_holos_shield_outlasts_its_mitigation() {
    let roster = roster();
    let mits = [cast("x", SGE, "sge.holos", 100.0, &[])];
    let at = |t: f64| taken_by(&hit_damage(&mits, &roster, t), DNC);
    assert_close(at(105.0), 100_000.0 * 0.9 - 15_771.0, "inside both");
    assert_close(
        at(125.0),
        100_000.0 - 15_771.0,
        "mitigation ended, pool alive",
    );
    assert_close(at(130.0), 100_000.0 - 15_771.0, "the last second counts");
    assert_close(at(131.0), 100_000.0, "pool expired");
}

#[test]
fn a_shield_on_a_tank_under_its_rampart() {
    let mits = [war_rampart(), cast("x", SCH, "sch.adloquium", 55.0, &[WAR])];
    let result = hit_damage(&mits, &roster(), 60.0);
    // 100,000 x 0.8 (Rampart) x 0.8 (tank mastery) - 32,645.
    assert_close(taken_by(&result, WAR), 31_355.0, "tank");
}

#[test]
fn reprisal_and_a_party_shield_combine() {
    let mits = [
        cast("rep", PLD, "pld.reprisal", 55.0, &[]),
        cast("x", SCH, "sch.concitation", 55.0, &[]),
    ];
    let result = hit_damage(&mits, &roster(), 60.0);
    assert_close(taken_by(&result, SGE), 90_000.0 - 18_925.0, "non-tank");
}

#[test]
fn a_scholar_and_a_sage_shield_do_not_stack() {
    let mits = [
        cast("a", SCH, "sch.concitation", 50.0, &[]),
        cast("b", SGE, "sge.eukrasian_prognosis_ii", 55.0, &[]),
    ];
    let result = hit_damage(&mits, &roster(), 60.0);
    // One 18,925 pool, not 37,850.
    assert_close(taken_by(&result, DNC), 100_000.0 - 18_925.0, "non-tank");
}

#[test]
fn a_sage_gcd_shield_wins_over_a_scholar_shield_in_either_order() {
    // The Sage's Eukrasian shield replaces a Galvanize and is never replaced by one.
    let scholar_first = [
        cast("a", SCH, "sch.concitation", 50.0, &[]),
        cast("b", SGE, "sge.eukrasian_prognosis_ii", 55.0, &[]),
    ];
    let sage_first = [
        cast("b", SGE, "sge.eukrasian_prognosis_ii", 50.0, &[]),
        cast("a", SCH, "sch.concitation", 55.0, &[]),
    ];
    for (mits, lost_end) in [
        (&scholar_first, PoolEnd::Replaced),
        (&sage_first, PoolEnd::NotApplied),
    ] {
        let states = states_of(mits, &roster());
        let outcome = |id: &str| {
            states[id]
                .pools
                .iter()
                .find(|p| p.slot_index == DNC)
                .expect("a pool outcome on the Dancer")
                .clone()
        };
        assert_eq!(outcome("b").end, PoolEnd::Expired);
        assert_eq!(outcome("b").applied_hp, 18_925.0);
        assert_eq!(outcome("a").end, lost_end);
        assert_eq!(outcome("a").ended_by.as_deref(), Some("b"));
    }
}
