//! Fixtures the per-role library test files share. Each test file is its own
//! crate and uses a part of them.
//!
//! Standard roster: slots 0 and 1 are tanks with 325,000 HP, the other six slots
//! 205,000 HP; healer Mind is unset (6,490). One boss hit is a 100,000 magical
//! raidwide unless a test says otherwise. A potency shield is
//! `potency x 6490 x 81 / 10000`, times the healing modifiers, rounded once.

#![allow(dead_code)]

use std::collections::HashMap;

use ffxiv_timeline_core::data::mit_library::get_mit_by_id;
use ffxiv_timeline_core::domain::damage::{
    compute_damage_timeline, MitInstanceState, PlayerResults,
};
use ffxiv_timeline_core::domain::job_hp::JobHpDefaults;
use ffxiv_timeline_core::domain::placement::{
    first_legal_row, resolve_sub_lane_placement, SubLanePlacement, SubLanePlacementArgs,
};
use ffxiv_timeline_core::domain::types::{
    BossAbilityInstance, BossAbilityType, DamageType, Job, JobOrUnset, MitigationInstance,
    MitigationType, PlayerSlot, Role, Roster, TargetPattern,
};
use ffxiv_timeline_core::state::timeline_store::{MitInstanceInput, TimelineStore};

// ─── Fixtures ───────────────────────────────────────────────────────────────

pub const DEFAULT_JOBS: [Job; 8] = [
    Job::PLD,
    Job::WAR,
    Job::SCH,
    Job::WHM,
    Job::AST,
    Job::SGE,
    Job::DNC,
    Job::RDM,
];

pub const PLD: usize = 0;
pub const WAR: usize = 1;
pub const SCH: usize = 2;
pub const WHM: usize = 3;
pub const AST: usize = 4;
pub const SGE: usize = 5;
pub const DNC: usize = 6;
pub const RDM: usize = 7;

pub fn roster_with(overrides: &[(usize, Job)]) -> Roster {
    let mut jobs = DEFAULT_JOBS;
    for (slot, job) in overrides {
        jobs[*slot] = *job;
    }
    let mut i = 0;
    jobs.map(|job| {
        let mut slot = PlayerSlot::new(format!("s{i}"), job);
        slot.hp = Some(if job.role() == Role::Tank {
            325_000.0
        } else {
            205_000.0
        });
        i += 1;
        slot
    })
}

pub fn roster() -> Roster {
    roster_with(&[])
}

pub fn lookup(id: &str) -> Option<&'static MitigationType> {
    get_mit_by_id(id)
}

/// A placement of library entry `type_id` by slot `caster` at second `t`,
/// reaching the slots in `targets`.
pub fn cast(
    id: &str,
    caster: usize,
    type_id: &str,
    t: f64,
    targets: &[usize],
) -> MitigationInstance {
    assert!(
        get_mit_by_id(type_id).is_some(),
        "{type_id} is not a library entry"
    );
    MitigationInstance {
        id: id.to_string(),
        type_id: type_id.to_string(),
        player_slot_id: format!("s{caster}"),
        effect_time: t,
        target_slot_ids: targets.iter().map(|s| format!("s{s}")).collect(),
        ..Default::default()
    }
}

pub fn states_of(
    mits: &[MitigationInstance],
    roster: &Roster,
) -> HashMap<String, MitInstanceState> {
    let mut states = HashMap::new();
    compute_damage_timeline(&[], &[], mits, &lookup, roster, Some(&mut states));
    states
}

/// The pool instance `id` seeded on `slot`.
pub fn pool(states: &HashMap<String, MitInstanceState>, id: &str, slot: usize) -> Option<f64> {
    states
        .get(id)?
        .pools
        .iter()
        .find(|b| b.slot_index == slot)
        .map(|b| b.applied_hp)
}

/// Size of the instance "x" on `slot`.
pub fn size_on(mits: &[MitigationInstance], roster: &Roster, slot: usize) -> f64 {
    pool(&states_of(mits, roster), "x", slot).expect("the cast seeded a pool on the slot")
}

pub fn hit_damage(mits: &[MitigationInstance], roster: &Roster, t: f64) -> PlayerResults {
    let boss_type = BossAbilityType {
        id: "boss.raidwide".to_string(),
        name: "Raidwide".to_string(),
        base_damage: 100_000.0,
        damage_type: DamageType::Magical,
        target_pattern: TargetPattern::Raidwide,
        boss_targetable: true,
        tank_buster: None,
        description: None,
        alias: None,
        multi_hit: None,
    };
    let hit = BossAbilityInstance {
        id: "hit".to_string(),
        type_id: boss_type.id.clone(),
        effect_time: t,
        target_slot_ids: vec![],
        no_full_heal_slot_ids: vec![],
        observed_damage: vec![],
        overrides: Default::default(),
        label: None,
        series: None,
    };
    let mut map = compute_damage_timeline(&[hit], &[boss_type], mits, &lookup, roster, None);
    map.remove("hit").expect("the hit has a result")
}

pub fn taken_by(result: &PlayerResults, slot: usize) -> f64 {
    result[slot].expect("slot was hit").damage_taken_to_hp
}

pub fn assert_close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-6, "{what}: got {got}, want {want}");
}

// ─── Placement, lanes and stores ─────────────────────────────────────────────

pub fn ty(id: &str) -> &'static MitigationType {
    get_mit_by_id(id).unwrap_or_else(|| panic!("{id} is not a library entry"))
}

pub fn instance(id: &str, type_id: &str, slot: &str, t: f64) -> MitigationInstance {
    MitigationInstance {
        id: id.to_string(),
        type_id: type_id.to_string(),
        player_slot_id: slot.to_string(),
        effect_time: t,
        ..Default::default()
    }
}

pub fn placement_of(type_id: &str, existing: &[MitigationInstance]) -> SubLanePlacement {
    let states: HashMap<String, MitInstanceState> = HashMap::new();
    resolve_sub_lane_placement(&SubLanePlacementArgs {
        mit_type: ty(type_id),
        slot_id: "s2",
        lane_instances: existing,
        partner_types: &[],
        all_mits: existing,
        lookup_mit_type: &lookup,
        mit_states: &states,
    })
}

/// Footprint of a new placement of `type_id`.
pub fn footprint_of(type_id: &str) -> f64 {
    placement_of(type_id, &[]).footprint_sec
}

/// Whether a new placement of `type_id` at `t` is legal on a lane that already
/// holds `existing`.
pub fn legal(type_id: &str, existing: &[MitigationInstance], t: f64) -> bool {
    first_legal_row(&placement_of(type_id, existing), t).is_some()
}

pub fn store_with(job: Job) -> (TimelineStore, String) {
    let mut s = TimelineStore::new();
    s.new_timeline("test");
    s.set_slot_job(0, JobOrUnset::Job(job), &JobHpDefaults::new());
    let slot_id = s.timeline().expect("timeline").roster[0].id.clone();
    (s, slot_id)
}

pub fn place(s: &mut TimelineStore, type_id: &str, slot_id: &str, t: f64) -> String {
    s.add_mitigation_instance(MitInstanceInput {
        type_id: type_id.to_string(),
        player_slot_id: slot_id.to_string(),
        effect_time: t,
        target_slot_ids: Vec::new(),
        ..Default::default()
    })
    .expect("mit added")
}

pub fn of_type(s: &TimelineStore, type_id: &str) -> Vec<MitigationInstance> {
    s.timeline()
        .expect("timeline")
        .mitigation_instances
        .iter()
        .filter(|m| m.type_id == type_id)
        .cloned()
        .collect()
}

pub fn ids(types: &[&MitigationType]) -> Vec<String> {
    types.iter().map(|t| t.id.clone()).collect()
}
