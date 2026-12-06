//! Generates a sample timeline for trying out the screens (development aid).
//!
//! ```text
//! cargo run -p ffxiv-timeline --example gen_fixture -- <out.fftl>
//! ```
//!
//! The file is built through the real `TimelineStore` actions and written with the core
//! serializer, so it is exactly what the app would save. Coverage: an 8-slot roster
//! (PLD, WAR, WHM, SCH, AST, MNK, BRD, PCT), 15 boss ability types (all damage types and
//! target patterns, one untargetable boss), ~40 boss instances (simultaneous hits, one
//! with an unset target), ~44 mit instances including the auto-spawned children
//! (multi-charge, held, tiered, shared recast, gated parents, target mits with and
//! without a target, a pre-pull mit), 3 phases, a 10s pre-pull section and a few no-full-heal chips.

use std::{env, path::PathBuf, process::ExitCode};

use ffxiv_timeline_core::{
    domain::{
        job_hp::JobHpDefaults,
        types::{DamageType, Job, JobOrUnset, TargetPattern, TimelineFile},
    },
    persistence::storage::write_timeline_file,
    state::timeline_store::{
        BossInstanceInput, BossTypeInput, MitInstanceInput, PhaseInput, TimelineStore,
    },
};

/// `(name, base damage, damage type, pattern, boss targetable, description)`.
const BOSS_TYPES: [(&str, f64, DamageType, TargetPattern, bool, &str); 15] = [
    (
        "Void Cleave",
        120_000.0,
        DamageType::Physical,
        TargetPattern::Targeted,
        true,
        "Tank buster.",
    ),
    (
        "Crimson Fang",
        95_000.0,
        DamageType::Physical,
        TargetPattern::Targeted,
        true,
        "",
    ),
    (
        "Gravity Well",
        60_000.0,
        DamageType::Magical,
        TargetPattern::Stack,
        true,
        "Stack marker.",
    ),
    (
        "Cataclysm",
        140_000.0,
        DamageType::Magical,
        TargetPattern::Raidwide,
        true,
        "Big raidwide.",
    ),
    (
        "Aether Pulse",
        80_000.0,
        DamageType::Magical,
        TargetPattern::Raidwide,
        true,
        "",
    ),
    (
        "Soul Rend",
        70_000.0,
        DamageType::Unaspected,
        TargetPattern::Raidwide,
        true,
        "",
    ),
    (
        "Umbral Spear",
        110_000.0,
        DamageType::Physical,
        TargetPattern::Targeted,
        true,
        "",
    ),
    (
        "Frost Nova",
        55_000.0,
        DamageType::Magical,
        TargetPattern::Raidwide,
        true,
        "",
    ),
    (
        "Heavy Slam",
        100_000.0,
        DamageType::Physical,
        TargetPattern::Stack,
        true,
        "",
    ),
    (
        "Null Wave",
        40_000.0,
        DamageType::Unaspected,
        TargetPattern::Stack,
        true,
        "",
    ),
    (
        "Tether Burst",
        65_000.0,
        DamageType::Unaspected,
        TargetPattern::Targeted,
        true,
        "",
    ),
    (
        "Flare Storm",
        75_000.0,
        DamageType::Magical,
        TargetPattern::Raidwide,
        true,
        "",
    ),
    (
        "Shadow Lash",
        90_000.0,
        DamageType::Physical,
        TargetPattern::Raidwide,
        true,
        "",
    ),
    (
        "Sundering Light",
        130_000.0,
        DamageType::Magical,
        TargetPattern::Targeted,
        true,
        "",
    ),
    (
        "Phase Shift",
        85_000.0,
        DamageType::Magical,
        TargetPattern::Raidwide,
        false,
        "Boss untargetable.",
    ),
];

/// `(boss type index, effect time, target roster indices)`. Raidwides have no targets;
/// the Gravity Well at 140s is a stack with its target still unset.
#[rustfmt::skip]
const BOSS_HITS: [(usize, f64, &[usize]); 40] = [
    (0, 15.0, &[0]), (3, 30.0, &[]), (4, 44.0, &[]),
    (0, 47.0, &[0]), (1, 47.0, &[1]),
    (2, 62.0, &[3]), (5, 78.0, &[]), (7, 90.0, &[]), (8, 104.0, &[2]), (9, 112.0, &[5]),
    (10, 120.0, &[2, 4]), (11, 128.0, &[]), (12, 140.0, &[]), (2, 140.0, &[]),
    (13, 150.0, &[0, 1, 6]), (6, 160.0, &[0]), (3, 175.0, &[]), (4, 190.0, &[]),
    (0, 198.0, &[1]), (1, 198.0, &[0]), (12, 198.0, &[]),
    (14, 210.0, &[]), (7, 222.0, &[]), (5, 232.0, &[]), (8, 244.0, &[4]), (9, 252.0, &[7]),
    (10, 260.0, &[3]), (11, 270.0, &[]), (6, 280.0, &[1]), (3, 292.0, &[]),
    (13, 305.0, &[0, 1]), (4, 318.0, &[]), (0, 330.0, &[0]), (12, 340.0, &[]),
    (5, 350.0, &[]), (4, 355.0, &[]), (1, 100.0, &[0]), (6, 205.0, &[1]), (8, 300.0, &[2]),
    (9, 338.0, &[6]),
];

/// `(library id, roster index of the caster, effect time, target roster indices,
/// charge row, held duration)`. Targets: Intervention / Nascent Flash / Aquaveil /
/// Protraction / Exaltation name a target; the Intervention at 150s and the Aquaveil at
/// 170s leave it unset. Gated parents (Temperance, Summon Seraph, Neutral Sect, Tempera
/// Coat) auto-spawn their children.
#[allow(clippy::type_complexity)]
#[rustfmt::skip]
const MIT_PLACEMENTS: [(&str, usize, f64, &[usize], Option<u32>, Option<f64>); 44] = [
    // PLD
    ("pld.reprisal", 0, -5.0, &[], None, None), ("pld.rampart", 0, 20.0, &[], None, None),
    ("pld.guardian", 0, 45.0, &[], None, None), ("pld.holy_sheltron", 0, 46.0, &[], None, None),
    ("pld.intervention", 0, 50.0, &[1], None, None), ("pld.divine_veil", 0, 60.0, &[], None, None),
    ("pld.reprisal", 0, 75.0, &[], None, None), ("pld.passage_of_arms", 0, 100.0, &[], None, Some(12.0)),
    ("pld.rampart", 0, 125.0, &[], None, None), ("pld.intervention", 0, 150.0, &[], None, None),
    ("pld.guardian", 0, 170.0, &[], None, None), ("pld.reprisal", 0, 200.0, &[], None, None),
    // WAR
    ("war.rampart", 1, 25.0, &[], None, None), ("war.bloodwhetting", 1, 47.0, &[], None, None),
    ("war.shake_it_off", 1, 62.0, &[], None, None), ("war.nascent_flash", 1, 75.0, &[0], None, None),
    ("war.reprisal", 1, 120.0, &[], None, None), ("war.rampart", 1, 135.0, &[], None, None),
    ("war.thrill_of_battle", 1, 140.0, &[], None, None), ("war.damnation", 1, 190.0, &[], None, None),
    // WHM
    ("whm.divine_benison", 2, 30.0, &[], Some(0), None), ("whm.divine_benison", 2, 40.0, &[], Some(1), None),
    ("whm.temperance", 2, 44.0, &[], None, None), ("whm.aquaveil", 2, 100.0, &[1], None, None),
    ("whm.divine_benison", 2, 110.0, &[], Some(0), None), ("whm.plenary_indulgence", 2, 150.0, &[], None, None),
    ("whm.aquaveil", 2, 170.0, &[], None, None),
    // SCH
    ("sch.sacred_soil", 3, -8.0, &[], None, None), ("sch.sacred_soil", 3, 60.0, &[], None, None),
    ("sch.protraction", 3, 70.0, &[0], None, None), ("sch.fey_illumination", 3, 98.0, &[], None, None),
    ("sch.summon_seraph", 3, 120.0, &[], None, None), ("sch.expedient", 3, 190.0, &[], None, None),
    // AST
    ("ast.collective_unconscious", 4, 10.0, &[], None, None), ("ast.neutral_sect", 4, 52.0, &[], None, None),
    ("ast.exaltation", 4, 90.0, &[1], None, None), ("ast.collective_unconscious", 4, 130.0, &[], None, None),
    ("ast.macrocosmos", 4, 175.0, &[], None, None),
    // MNK, BRD, PCT
    ("mnk.feint", 5, 18.0, &[], None, None), ("mnk.riddle_of_earth", 5, 100.0, &[], None, None),
    ("mnk.feint", 5, 160.0, &[], None, None), ("brd.troubadour", 6, 58.0, &[], None, None),
    ("pct.addle", 7, 22.0, &[], None, None), ("pct.tempera_coat", 7, 170.0, &[], None, None),
];

/// Builds the fixture timeline through the store actions.
pub fn build() -> TimelineFile {
    let defaults = JobHpDefaults::new();
    let mut store = TimelineStore::new();
    store.new_timeline("Sample Savage Timeline");
    store.set_boss_name("Test Dummy Prime");
    store.set_fight_duration(360.0);
    store.set_pre_pull_duration(10.0);
    let jobs = [
        Job::PLD,
        Job::WAR,
        Job::WHM,
        Job::SCH,
        Job::AST,
        Job::MNK,
        Job::BRD,
        Job::PCT,
    ];
    for (i, job) in jobs.iter().enumerate() {
        store.set_slot_job(i, JobOrUnset::Job(*job), &defaults);
    }
    store.set_slot_label(0, Some("MT"));
    store.set_slot_label(1, Some("OT"));

    let slot_ids: Vec<String> = store
        .timeline()
        .map(|t| t.roster.iter().map(|s| s.id.clone()).collect())
        .unwrap_or_default();
    let slots =
        |idx: &[usize]| -> Vec<String> { idx.iter().map(|i| slot_ids[*i].clone()).collect() };

    let mut type_ids = Vec::new();
    for (name, dmg, damage_type, pattern, targetable, description) in BOSS_TYPES {
        let id = store
            .add_boss_ability_type(BossTypeInput {
                name: name.to_string(),
                base_damage: dmg,
                damage_type,
                target_pattern: pattern,
                boss_targetable: targetable,
                tank_buster: None,
                description: (!description.is_empty()).then(|| description.to_string()),
                alias: None,
                multi_hit: None,
            })
            .expect("boss type");
        type_ids.push(id);
    }
    for (type_idx, time, targets) in BOSS_HITS {
        store
            .add_boss_ability_instance(BossInstanceInput {
                type_id: type_ids[type_idx].clone(),
                effect_time: time,
                target_slot_ids: slots(targets),
                ..Default::default()
            })
            .expect("boss instance");
    }
    for (type_id, caster, time, targets, charge_row, held) in MIT_PLACEMENTS {
        store
            .add_mitigation_instance(MitInstanceInput {
                type_id: type_id.to_string(),
                player_slot_id: slot_ids[caster].clone(),
                effect_time: time,
                target_slot_ids: slots(targets),
                charge_row,
                parent_instance_id: None,
                held_duration_seconds: held,
            })
            .expect("mit instance");
    }

    store
        .add_phase(PhaseInput {
            start_time: 120.0,
            name: "Mid-fight".to_string(),
            kind: Default::default(),
        })
        .expect("phase");
    store
        .add_phase(PhaseInput {
            start_time: 240.0,
            name: "Enrage".to_string(),
            kind: Default::default(),
        })
        .expect("phase");
    let first_phase = store
        .timeline()
        .and_then(|t| t.phases.first().map(|p| p.id.clone()));
    if let Some(id) = first_phase {
        store.rename_phase(&id, "Adds");
    }

    // A few "no Full heal" chips: (effect time, roster index).
    for (time, idx) in [(47.0, 0), (198.0, 1), (30.0, 2)] {
        store.toggle_chip_no_full_heal(time, &slot_ids[idx]);
    }
    store
        .timeline()
        .map(|t| (**t).clone())
        .expect("a timeline was built")
}

fn main() -> ExitCode {
    let Some(out) = env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: gen_fixture <out.fftl>");
        return ExitCode::from(2);
    };
    let timeline = build();
    if let Err(e) = write_timeline_file(&out, &timeline) {
        eprintln!("write {} failed: {e}", out.display());
        return ExitCode::FAILURE;
    }
    println!(
        "wrote {}: {} boss types, {} boss instances, {} mit instances, {} phases",
        out.display(),
        timeline.boss_ability_types.len(),
        timeline.boss_ability_instances.len(),
        timeline.mitigation_instances.len(),
        timeline.phases.len()
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffxiv_timeline_core::persistence::serialize::{deserialize, serialize};

    #[test]
    fn fixture_has_the_promised_coverage_and_round_trips() {
        let tl = build();
        assert_eq!(tl.roster.len(), 8);
        assert_eq!(tl.boss_ability_types.len(), 15);
        assert_eq!(tl.boss_ability_instances.len(), 40);
        assert!(tl.mitigation_instances.len() >= 44);
        assert_eq!(tl.phases.len(), 3);
        assert!(tl.boss_ability_types.iter().any(|t| !t.boss_targetable));
        for dt in [
            DamageType::Magical,
            DamageType::Physical,
            DamageType::Unaspected,
        ] {
            assert!(tl.boss_ability_types.iter().any(|t| t.damage_type == dt));
        }
        for p in [
            TargetPattern::Raidwide,
            TargetPattern::Targeted,
            TargetPattern::Stack,
        ] {
            assert!(tl.boss_ability_types.iter().any(|t| t.target_pattern == p));
        }
        // A pre-pull mit, gated children (parent_instance_id), a held bar.
        assert!(tl.mitigation_instances.iter().any(|m| m.effect_time < 0.0));
        assert!(tl
            .mitigation_instances
            .iter()
            .any(|m| m.parent_instance_id.is_some()));
        assert!(tl
            .mitigation_instances
            .iter()
            .any(|m| m.held_duration_seconds.is_some()));
        assert!(tl
            .boss_ability_instances
            .iter()
            .any(|i| !i.no_full_heal_slot_ids.is_empty()));
        let json = serialize(&tl);
        let back = deserialize(&json, &JobHpDefaults::new()).expect("round trip");
        assert_eq!(
            back.mitigation_instances.len(),
            tl.mitigation_instances.len()
        );
    }
}
