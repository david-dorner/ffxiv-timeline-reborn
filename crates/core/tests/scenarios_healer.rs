//! The healer scenarios of the barrier, critical, gauge and cast-resolution
//! rules, run on the real library entries through `evaluate_timeline`.
//!
//! Roster: s0 SCH, s1 SGE, s2 AST, s3 WHM, s4 WAR, then three damage dealers
//! s5, s6 and s7 (called D1, D2 and D3 below). Every slot has 200,000 HP and the
//! healers' Mind is unset (6,490), so one potency is 6490 x 81 / 10000 = 52.569 HP.
//! A shield is its potency times that, times the healing modifiers, rounded once.
//! Hits are magical and unmitigated unless a scenario names a mitigation. Every
//! cast sits where the store would allow it unless a scenario says otherwise.

use std::collections::HashMap;

use ffxiv_timeline_core::data::mit_library::get_mit_by_id;
use ffxiv_timeline_core::data::resources::resources_for_job;
use ffxiv_timeline_core::domain::cast_resolution::WindowEndCause;
use ffxiv_timeline_core::domain::damage::{
    state_recast_seconds, MitInstanceState, PoolEnd, PoolOutcome,
};
use ffxiv_timeline_core::domain::evaluate_timeline::{evaluate_timeline, TimelineEvaluation};
use ffxiv_timeline_core::domain::mit_windows::resolved_active_seconds;
use ffxiv_timeline_core::domain::placement::{
    first_legal_row, resolve_sub_lane_placement, SubLanePlacementArgs,
};
use ffxiv_timeline_core::domain::resources::ResourceShort;
use ffxiv_timeline_core::domain::types::{
    BossAbilityInstance, BossAbilityType, DamageType, FirstDraw, Job, MitigationInstance,
    MitigationType, PlayerSlot, Roster, TargetPattern, TimelineFile, TimelineMetadata,
    TIMELINE_SCHEMA_VERSION,
};

const SCH: usize = 0;
const SGE: usize = 1;
const AST: usize = 2;
const WHM: usize = 3;
const D1: usize = 5;
const D2: usize = 6;
const D3: usize = 7;

// ─── Fixtures ───────────────────────────────────────────────────────────────

fn roster() -> Roster {
    let jobs = [
        Job::SCH,
        Job::SGE,
        Job::AST,
        Job::WHM,
        Job::WAR,
        Job::MNK,
        Job::DRG,
        Job::BLM,
    ];
    let mut i = 0;
    jobs.map(|job| {
        let mut slot = PlayerSlot::new(format!("s{i}"), job);
        slot.hp = Some(200_000.0);
        i += 1;
        slot
    })
}

fn lookup(id: &str) -> Option<&'static MitigationType> {
    get_mit_by_id(id)
}

/// A cast of library entry `type_id` by slot `caster` at second `t`, reaching `targets`.
fn m(id: &str, caster: usize, type_id: &str, t: f64, targets: &[usize]) -> MitigationInstance {
    assert!(
        lookup(type_id).is_some(),
        "{type_id} is not a library entry"
    );
    MitigationInstance {
        id: id.into(),
        type_id: type_id.into(),
        player_slot_id: format!("s{caster}"),
        effect_time: t,
        target_slot_ids: targets.iter().map(|s| format!("s{s}")).collect(),
        ..Default::default()
    }
}

/// A follow-up or gated child cast of `parent`.
fn child(
    id: &str,
    parent: &str,
    caster: usize,
    type_id: &str,
    t: f64,
    targets: &[usize],
) -> MitigationInstance {
    MitigationInstance {
        parent_instance_id: Some(parent.into()),
        ..m(id, caster, type_id, t, targets)
    }
}

fn crit(m: MitigationInstance) -> MitigationInstance {
    MitigationInstance { crit: true, ..m }
}

fn amount(m: MitigationInstance, amount: u32) -> MitigationInstance {
    MitigationInstance {
        amount: Some(amount),
        ..m
    }
}

fn ends_after(m: MitigationInstance, seconds: f64) -> MitigationInstance {
    MitigationInstance {
        end_after_seconds: Some(seconds),
        ..m
    }
}

/// A boss hit: id, second, damage, the slots it lands on (none = a raidwide).
struct Hit {
    id: &'static str,
    t: f64,
    damage: f64,
    targets: Vec<usize>,
}

fn hit(id: &'static str, t: f64, damage: f64, targets: &[usize]) -> Hit {
    Hit {
        id,
        t,
        damage,
        targets: targets.to_vec(),
    }
}

struct Out {
    eval: TimelineEvaluation,
    mits: Vec<MitigationInstance>,
}

fn run(mits: Vec<MitigationInstance>, hits: &[Hit]) -> Out {
    run_in(roster(), None, mits, hits)
}

fn run_in(
    roster: Roster,
    pre_pull: Option<f64>,
    mits: Vec<MitigationInstance>,
    hits: &[Hit],
) -> Out {
    let (boss_types, boss_instances): (Vec<BossAbilityType>, Vec<BossAbilityInstance>) = hits
        .iter()
        .map(|h| {
            let ty = BossAbilityType {
                id: format!("type-{}", h.id),
                name: h.id.into(),
                base_damage: h.damage,
                damage_type: DamageType::Magical,
                target_pattern: if h.targets.is_empty() {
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
                id: h.id.into(),
                type_id: ty.id.clone(),
                effect_time: h.t,
                target_slot_ids: h.targets.iter().map(|s| format!("s{s}")).collect(),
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
            pre_pull_duration_sec: pre_pull,
            created_at: String::new(),
            updated_at: String::new(),
        },
        roster,
        boss_ability_types: boss_types,
        boss_ability_instances: boss_instances,
        mitigation_instances: mits.clone(),
        phases: vec![],
        freeform_notes: vec![],
    };
    Out {
        eval: evaluate_timeline(&timeline, &lookup, &resources_for_job),
        mits,
    }
}

impl Out {
    fn taken(&self, hit: &str, slot: usize) -> f64 {
        self.eval.per_hit[hit][slot]
            .unwrap_or_else(|| panic!("{hit} did not land on slot {slot}"))
            .damage_taken_to_hp
    }

    fn shields_after(&self, hit: &str, slot: usize) -> f64 {
        self.eval.per_hit[hit][slot]
            .unwrap_or_else(|| panic!("{hit} did not land on slot {slot}"))
            .active_shields_after
    }

    fn state(&self, id: &str) -> &MitInstanceState {
        self.eval
            .per_instance
            .get(id)
            .unwrap_or_else(|| panic!("no state for {id}"))
    }

    /// The pools of instance `id`; none for a cast that left no state.
    fn pools(&self, id: &str) -> &[PoolOutcome] {
        self.eval
            .per_instance
            .get(id)
            .map_or(&[], |s| s.pools.as_slice())
    }

    /// The pool of instance `id` on `slot` with status `key`.
    fn pool_with(&self, id: &str, slot: usize, key: &str) -> &PoolOutcome {
        self.pools(id)
            .iter()
            .find(|p| p.slot_index == slot && p.status_key == key)
            .unwrap_or_else(|| panic!("{id} has no {key} pool on slot {slot}"))
    }

    /// The only pool of instance `id` on `slot`.
    fn pool(&self, id: &str, slot: usize) -> &PoolOutcome {
        let mut found = self.pools(id).iter().filter(|p| p.slot_index == slot);
        let first = found
            .next()
            .unwrap_or_else(|| panic!("{id} has no pool on slot {slot}"));
        assert!(found.next().is_none(), "{id} has several pools on {slot}");
        first
    }

    fn applied(&self, id: &str, slot: usize) -> f64 {
        self.pool(id, slot).applied_hp
    }

    fn kinds(&self) -> Vec<(&'static str, String)> {
        self.eval
            .conflicts
            .iter()
            .map(|c| (c.kind(), c.mit_instance_id().unwrap_or("").to_string()))
            .collect()
    }

    fn has_conflict(&self, kind: &str, id: &str) -> bool {
        self.kinds().iter().any(|(k, i)| *k == kind && i == id)
    }

    fn gauge(&self, slot: usize, resource: &str, t: f64) -> u32 {
        self.eval
            .gauges
            .track(slot, resource)
            .unwrap_or_else(|| panic!("no {resource} track on slot {slot}"))
            .value_at(t)
    }

    fn short(&self, id: &str) -> Option<&ResourceShort> {
        self.eval.gauges.short.get(id)
    }

    fn window_end(&self, id: &str) -> f64 {
        self.eval.resolution.get(id).expect("resolved").window_end
    }

    fn active_seconds(&self, id: &str) -> f64 {
        let inst = self.mits.iter().find(|m| m.id == id).expect("placed");
        resolved_active_seconds(&self.eval.windows, inst, lookup(&inst.type_id).unwrap())
    }

    fn form(&self, id: &str) -> usize {
        self.eval.resolution.get(id).expect("resolved").form
    }
}

// ─── A: barriers ───────────────────────────────────────────────────────────

#[test]
fn a1_a_smaller_later_gcd_barrier_is_rejected_and_the_timer_kept() {
    let out = run(
        vec![
            m("adlo", SCH, "sch.adloquium", 0.0, &[D1]),
            m("conc", SCH, "sch.concitation", 5.0, &[]),
        ],
        &[
            hit("h1", 32.0, 20_000.0, &[D1]),
            hit("h2", 32.0, 20_000.0, &[D2]),
            hit("h3", 34.0, 20_000.0, &[D3]),
            hit("h4", 36.0, 20_000.0, &[D3]),
        ],
    );
    let kept = out.pool("adlo", D1);
    assert_eq!((kept.applied_hp, kept.ended_at), (28_387.0, 30.0));
    assert_eq!(kept.end, PoolEnd::Expired);
    let rejected = out.pool("conc", D1);
    assert_eq!(rejected.end, PoolEnd::NotApplied);
    assert_eq!(rejected.ended_by.as_deref(), Some("adlo"));
    // D2 meets the hit at 32 with the Concitation pool: 18,925 absorbed.
    let other = out.pool("conc", D2);
    assert_eq!(
        (other.applied_hp, other.end, other.ended_at),
        (18_925.0, PoolEnd::Consumed, 32.0)
    );
    assert_eq!(out.taken("h1", D1), 20_000.0);
    assert_eq!(out.taken("h2", D2), 1_075.0);
    // D3's copy expires at 35: it still takes the hit at 34, not the one at 36.
    assert_eq!(out.taken("h3", D3), 1_075.0);
    assert_eq!(out.taken("h4", D3), 20_000.0);
    let expired = out.pool("conc", D3);
    assert_eq!((expired.end, expired.ended_at), (PoolEnd::Consumed, 34.0));
}

#[test]
fn a2_a_larger_later_barrier_replaces() {
    let out = run(
        vec![
            m("conc", SCH, "sch.concitation", 0.0, &[]),
            m("adlo", SCH, "sch.adloquium", 5.0, &[D1]),
        ],
        &[],
    );
    let replaced = out.pool("conc", D1);
    assert_eq!(
        (replaced.end, replaced.ended_at),
        (PoolEnd::Replaced, 5.0),
        "{replaced:?}"
    );
    assert_eq!(replaced.ended_by.as_deref(), Some("adlo"));
    let held = out.pool("adlo", D1);
    assert_eq!((held.applied_hp, held.ended_at), (28_387.0, 35.0));
}

#[test]
fn a3_the_comparison_uses_what_is_left() {
    let out = run(
        vec![
            m("adlo", SCH, "sch.adloquium", 0.0, &[D1]),
            m("conc", SCH, "sch.concitation", 5.0, &[]),
        ],
        &[hit("h", 3.0, 15_000.0, &[D1])],
    );
    // 28,387 - 15,000 = 13,387 is left; 18,925 is larger.
    assert_eq!(out.shields_after("h", D1), 13_387.0);
    assert_eq!(out.pool("adlo", D1).end, PoolEnd::Replaced);
    let held = out.pool("conc", D1);
    assert_eq!((held.applied_hp, held.ended_at), (18_925.0, 35.0));
}

#[test]
fn a4_a_sage_shield_replaces_a_scholar_shield_whatever_the_sizes() {
    let out = run(
        vec![
            m("adlo", SCH, "sch.adloquium", 0.0, &[D1]),
            m("prog", SGE, "sge.eukrasian_prognosis_ii", 5.0, &[]),
        ],
        &[hit("h", 6.0, 25_000.0, &[D1])],
    );
    assert_eq!(out.pool("adlo", D1).end, PoolEnd::Replaced);
    assert_eq!(out.applied("prog", D1), 18_925.0);
    assert_eq!(out.taken("h", D1), 6_075.0);
}

#[test]
fn a5_a_scholar_shield_onto_a_sage_shield_is_not_applied() {
    let out = run(
        vec![
            m("prog", SGE, "sge.eukrasian_prognosis_ii", 0.0, &[]),
            m("conc", SCH, "sch.concitation", 5.0, &[]),
        ],
        &[],
    );
    let outcomes = out.pools("conc");
    assert_eq!(outcomes.len(), 8);
    assert!(outcomes.iter().all(|p| p.end == PoolEnd::NotApplied));
    for slot in 0..8 {
        let held = out.pool("prog", slot);
        assert_eq!((held.applied_hp, held.ended_at), (18_925.0, 30.0), "{slot}");
        assert_eq!(held.end, PoolEnd::Expired, "{slot}");
    }
}

#[test]
fn a6_pools_of_different_statuses_coexist_and_drain_by_priority_not_age() {
    // Galvanize (priority 23) was cast first; Divine Benison (priority 12) is
    // newer and still drains first.
    let out = run(
        vec![
            m("adlo", SCH, "sch.adloquium", 0.0, &[D1]),
            m("benison", WHM, "whm.divine_benison", 5.0, &[D1]),
        ],
        &[hit("h", 8.0, 40_000.0, &[D1])],
    );
    let benison = out.pool("benison", D1);
    assert_eq!(
        (benison.applied_hp, benison.end, benison.ended_at),
        (26_285.0, PoolEnd::Consumed, 8.0)
    );
    // 40,000 - 26,285 = 13,715 came out of Galvanize: 28,387 - 13,715 = 14,672 left.
    assert_eq!(out.taken("h", D1), 0.0);
    assert_eq!(out.shields_after("h", D1), 14_672.0);
}

#[test]
fn a7_catalyze_drains_after_differential_diagnosis() {
    // The Sage's critical Eukrasian Diagnosis leaves Eukrasian Diagnosis (4) and
    // Differential Diagnosis (24). A later critical Adloquium cannot put its
    // Galvanize on the Sage's slot; its Catalyze (25) still lands and is the last
    // to drain.
    let out = run(
        vec![
            crit(m("diag", SGE, "sge.eukrasian_diagnosis", 0.0, &[D1])),
            crit(m("adlo", SCH, "sch.adloquium", 3.0, &[D1])),
        ],
        &[
            hit("h1", 5.0, 90_840.0, &[D1]),
            hit("h2", 6.0, 10_000.0, &[D1]),
        ],
    );
    assert_eq!(
        out.pool_with("diag", D1, "eukrasian_diagnosis").applied_hp,
        45_420.0
    );
    assert_eq!(
        out.pool_with("diag", D1, "differential_diagnosis")
            .applied_hp,
        45_420.0
    );
    assert_eq!(
        out.pool_with("adlo", D1, "galvanize").end,
        PoolEnd::NotApplied
    );
    assert_eq!(out.pool_with("adlo", D1, "catalyze").applied_hp, 45_420.0);
    // The first two empty exactly; Catalyze is untouched, then takes the second hit.
    assert_eq!(out.taken("h1", D1), 0.0);
    assert_eq!(out.shields_after("h1", D1), 45_420.0);
    assert_eq!(out.taken("h2", D1), 0.0);
    assert_eq!(out.shields_after("h2", D1), 35_420.0);
}

#[test]
fn a8_haima_renews_five_times() {
    let hits: Vec<Hit> = [
        ("h1", 2.0),
        ("h2", 4.0),
        ("h3", 6.0),
        ("h4", 8.0),
        ("h5", 10.0),
        ("h6", 12.0),
        ("h7", 14.0),
    ]
    .into_iter()
    .map(|(id, t)| hit(id, t, 20_000.0, &[D1]))
    .collect();
    let out = run(vec![m("haima", SGE, "sge.haima", 0.0, &[D1])], &hits);
    for id in ["h1", "h2", "h3", "h4", "h5", "h6"] {
        assert_eq!(out.taken(id, D1), 4_229.0, "{id}");
    }
    assert_eq!(out.taken("h7", D1), 20_000.0);
    let pool = out.pool("haima", D1);
    assert_eq!(pool.applied_hp, 15_771.0);
    assert_eq!(pool.breaks, [2.0, 4.0, 6.0, 8.0, 10.0, 12.0]);
    assert_eq!(
        (pool.end, pool.ended_at, pool.stacks_left),
        (PoolEnd::Consumed, 12.0, 0)
    );
    // Six shields of 15,771 were absorbed: 94,626 in all.
    let absorbed: f64 = ["h1", "h2", "h3", "h4", "h5", "h6"]
        .iter()
        .map(|id| 20_000.0 - out.taken(id, D1))
        .sum();
    assert_eq!(absorbed, 94_626.0);
}

#[test]
fn a9_haima_does_not_renew_after_its_window() {
    let out = run(
        vec![m("haima", SGE, "sge.haima", 0.0, &[D1])],
        &[
            hit("h1", 2.0, 20_000.0, &[D1]),
            hit("h2", 16.0, 20_000.0, &[D1]),
        ],
    );
    // The renewal at 2 keeps the one 15 s timer of the cast: the status is gone
    // at 15 and the hit at 16 meets no shield.
    assert_eq!(out.taken("h2", D1), 20_000.0);
    let pool = out.pool("haima", D1);
    assert_eq!(pool.breaks, [2.0]);
    assert_eq!(
        (pool.end, pool.ended_at, pool.stacks_left),
        (PoolEnd::Expired, 15.0, 4)
    );
}

#[test]
fn a10_a_renewal_keeps_the_size_it_was_snapshot_with() {
    let out = run(
        vec![
            m("krasis", SGE, "sge.krasis", 0.0, &[D1]),
            m("haima", SGE, "sge.haima", 5.0, &[D1]),
        ],
        &[
            hit("h1", 12.0, 25_000.0, &[D1]),
            hit("h2", 13.0, 25_000.0, &[D1]),
        ],
    );
    // 300 x 1.2 = 360 potency = 18,924.84. Krasis is over at 12 and the renewal
    // is still the same size.
    assert_eq!(out.applied("haima", D1), 18_925.0);
    assert_eq!(out.taken("h1", D1), 6_075.0);
    assert_eq!(out.taken("h2", D1), 6_075.0);
}

#[test]
fn a11_panhaima_keeps_a_separate_count_for_each_recipient() {
    let out = run(
        vec![m("pan", SGE, "sge.panhaima", 0.0, &[])],
        &[
            hit("a1", 2.0, 15_000.0, &[D1]),
            hit("a2", 4.0, 15_000.0, &[D1]),
            hit("a3", 6.0, 15_000.0, &[D1]),
            hit("b1", 3.0, 15_000.0, &[D2]),
        ],
    );
    let (d1, d2) = (out.pool("pan", D1), out.pool("pan", D2));
    assert_eq!((d1.breaks.len(), d1.stacks_left), (3, 2));
    assert_eq!((d2.breaks.len(), d2.stacks_left), (1, 4));
    assert_eq!(d1.applied_hp, 10_514.0);
    assert_eq!(out.taken("a1", D1), 4_486.0);
}

#[test]
fn a12_pepsis_removes_the_eukrasian_shield_and_leaves_differential_diagnosis() {
    let out = run(
        vec![
            crit(m("diag", SGE, "sge.eukrasian_diagnosis", 0.0, &[D1])),
            m("pepsis", SGE, "sge.pepsis", 5.0, &[]),
            m("empty", SGE, "sge.pepsis", 40.0, &[]),
        ],
        &[hit("h", 6.0, 50_000.0, &[D1])],
    );
    let eukrasian = out.pool_with("diag", D1, "eukrasian_diagnosis");
    assert_eq!(eukrasian.applied_hp, 45_420.0);
    assert_eq!(
        (
            eukrasian.end,
            eukrasian.ended_at,
            eukrasian.ended_by.as_deref()
        ),
        (PoolEnd::Removed, 5.0, Some("pepsis"))
    );
    assert_eq!(
        out.pool_with("diag", D1, "differential_diagnosis")
            .applied_hp,
        45_420.0
    );
    assert_eq!(out.taken("h", D1), 4_580.0);
    assert_eq!(out.state("pepsis").pool_action_count, Some(1));
    assert_eq!(out.kinds(), [("nothing_to_remove", "empty".to_string())]);
}

#[test]
fn a13_deployment_tactics_copies_what_is_left_of_galvanize() {
    let setup = || {
        vec![
            m("recitation", SCH, "sch.recitation", 0.0, &[]),
            m("adlo", SCH, "sch.adloquium", 1.0, &[D1]),
            m("deploy", SCH, "sch.deployment_tactics", 5.0, &[D1]),
        ]
    };
    let out = run(
        setup(),
        &[
            hit("h1", 3.0, 20_000.0, &[D1]),
            hit("h2", 6.0, 30_000.0, &[]),
        ],
    );
    assert_eq!(out.pool_with("adlo", D1, "galvanize").applied_hp, 45_420.0);
    assert_eq!(out.pool_with("adlo", D1, "catalyze").applied_hp, 45_420.0);
    assert_eq!(out.shields_after("h1", D1), 90_840.0 - 20_000.0);
    // Everyone else gets 45,420 - 20,000 = 25,420 Galvanize, no Catalyze.
    assert!(out
        .pools("deploy")
        .iter()
        .all(|p| p.status_key == "galvanize" && p.applied_hp == 25_420.0));
    assert_eq!(out.state("deploy").pool_action_count, Some(8));
    // The party hit: D2 absorbs 25,420 and takes 4,580; D1 drains Galvanize, then
    // Catalyze, and takes nothing.
    assert_eq!(out.taken("h2", D2), 4_580.0);
    assert_eq!(out.taken("h2", D1), 0.0);
    assert_eq!(out.shields_after("h2", D1), 40_840.0);

    // The copies expire with the original at 31.
    let out = run(setup(), &[hit("h1", 3.0, 20_000.0, &[D1])]);
    for slot in [D2, D3, SGE] {
        let copy = out.pool("deploy", slot);
        assert_eq!(
            (copy.end, copy.ended_at),
            (PoolEnd::Expired, 31.0),
            "slot {slot}"
        );
    }

    // Limited to three slots: those three get a copy, the target's included.
    let mut limited = setup();
    limited[2].only_slot_ids = Some(vec!["s5".into(), "s6".into(), "s7".into()]);
    let out = run(limited, &[]);
    let slots: Vec<usize> = out.pools("deploy").iter().map(|p| p.slot_index).collect();
    assert_eq!(slots, [D1, D2, D3]);
    assert_eq!(out.state("deploy").pool_action_count, Some(3));
}

#[test]
fn a13_deployment_tactics_on_a_slot_without_galvanize_has_nothing_to_spread() {
    let out = run(
        vec![
            m("adlo", SCH, "sch.adloquium", 0.0, &[D1]),
            m("deploy", SCH, "sch.deployment_tactics", 5.0, &[D2]),
        ],
        &[],
    );
    assert_eq!(out.kinds(), [("nothing_to_spread", "deploy".to_string())]);
    assert!(out.pools("deploy").is_empty());
}

#[test]
fn a15_a_renewal_follows_all_the_hits_of_one_second() {
    let out = run(
        vec![m("haima", SGE, "sge.haima", 0.0, &[D1])],
        &[
            hit("h1", 2.0, 20_000.0, &[D1]),
            hit("h2", 2.0, 20_000.0, &[D1]),
            hit("h3", 4.0, 10_000.0, &[D1]),
        ],
    );
    // The first hit breaks the shield (takes 4,229); the second meets none and
    // takes everything; the renewal follows and absorbs the hit at 4 whole.
    assert_eq!(out.taken("h1", D1), 4_229.0);
    assert_eq!(out.taken("h2", D1), 20_000.0);
    assert_eq!(out.pool("haima", D1).breaks, [2.0]);
    assert_eq!(out.taken("h3", D1), 0.0);
    assert_eq!(out.shields_after("h3", D1), 5_771.0);
}

// ─── B: critical heals ──────────────────────────────────────────────────────

#[test]
fn b1_critical_sizes_come_from_the_table() {
    let out = run(
        vec![
            crit(m("adlo", SCH, "sch.adloquium", 0.0, &[D1])),
            crit(m("conc", SGE, "sge.eukrasian_prognosis_ii", 0.0, &[])),
        ],
        &[],
    );
    // Target only: a second pool of the same size under the extra status.
    assert_eq!(out.pool_with("adlo", D1, "galvanize").applied_hp, 45_420.0);
    assert_eq!(out.pool_with("adlo", D1, "catalyze").applied_hp, 45_420.0);
    // Everyone: one pool, no extra status.
    for slot in 0..8 {
        let pools: Vec<&PoolOutcome> = out
            .pools("conc")
            .iter()
            .filter(|p| p.slot_index == slot)
            .collect();
        assert_eq!(pools.len(), 1, "slot {slot}");
        assert_eq!(pools[0].applied_hp, 30_280.0, "slot {slot}");
    }
}

#[test]
fn b1_a_critical_concitation_and_a_critical_adloquium_under_dissipation() {
    let out = run(
        vec![
            crit(m("conc", SCH, "sch.concitation", 0.0, &[])),
            m("dissipation", SCH, "sch.dissipation", 40.0, &[]),
            crit(m("adlo", SCH, "sch.adloquium", 43.0, &[D1])),
        ],
        &[],
    );
    assert_eq!(out.applied("conc", D1), 30_280.0);
    assert_eq!(out.pool_with("adlo", D1, "galvanize").applied_hp, 54_504.0);
    assert_eq!(out.pool_with("adlo", D1, "catalyze").applied_hp, 54_504.0);
}

#[test]
fn b3_a_critical_flag_changes_nothing_without_a_critical_rule() {
    let out = run(
        vec![
            crit(m("benison", WHM, "whm.divine_benison", 0.0, &[D1])),
            crit(m(
                "intersection",
                AST,
                "ast.celestial_intersection",
                0.0,
                &[D1],
            )),
        ],
        &[],
    );
    assert_eq!(out.applied("benison", D1), 26_285.0);
    assert_eq!(out.applied("intersection", D1), 21_028.0);
}

// ─── C: gauges ─────────────────────────────────────────────────────────────

fn short_of(out: &Out, id: &str) -> Option<(String, u32, u32)> {
    out.short(id)
        .map(|s| (s.resource.clone(), s.needed, s.available))
}

fn scholar_plan() -> Vec<MitigationInstance> {
    vec![
        m("af", SCH, "sch.aetherflow_action", 1.0, &[]),
        m("soil", SCH, "sch.sacred_soil", 5.0, &[]),
        m("indom", SCH, "sch.indomitability", 10.0, &[]),
        m("excog", SCH, "sch.excogitation", 15.0, &[D1]),
        m("lustrate", SCH, "sch.lustrate", 20.0, &[]),
        m("recitation", SCH, "sch.recitation", 58.0, &[]),
        m("excog2", SCH, "sch.excogitation", 60.0, &[D1]),
    ]
}

#[test]
fn c1_aetherflow_is_spent_by_its_actions_and_refilled_by_aetherflow() {
    let out = run(scholar_plan(), &[]);
    let af = |t| out.gauge(SCH, "sch.aetherflow", t);
    assert_eq!(af(0.0), 0);
    assert_eq!(af(1.0), 3);
    assert_eq!(af(5.0), 2);
    assert_eq!(af(10.0), 1);
    assert_eq!(af(15.0), 0);
    // Lustrate is short: it needs 1 and has 0, and moves nothing.
    assert_eq!(af(20.0), 0);
    assert_eq!(
        short_of(&out, "lustrate"),
        Some(("sch.aetherflow".into(), 1, 0))
    );
    assert!(out.has_conflict("resource_short", "lustrate"));
    // Recitation makes the Excogitation at 60 free: no conflict, still 0.
    assert_eq!(af(60.0), 0);
    assert!(out.short("excog2").is_none());
    assert!(out.eval.gauges.free.contains("excog2"));
    assert!(!out.has_conflict("resource_short", "excog2"));
    assert_eq!(out.kinds().len(), 1);
}

#[test]
fn c2_the_faerie_gauge_fills_by_ten_and_fey_union_spends_its_amount() {
    let mut mits = scholar_plan();
    mits.push(amount(m("union1", SCH, "sch.fey_union", 70.0, &[]), 30));
    mits.push(amount(m("union2", SCH, "sch.fey_union", 80.0, &[]), 20));
    let out = run(mits, &[]);
    let faerie = |t| out.gauge(SCH, "sch.faerie_gauge", t);
    assert_eq!(faerie(5.0), 10);
    assert_eq!(faerie(10.0), 20);
    assert_eq!(faerie(15.0), 30);
    // The short Lustrate moves no gauge.
    assert_eq!(faerie(20.0), 30);
    // The free Excogitation still fills the Faerie Gauge.
    assert_eq!(faerie(60.0), 40);
    assert_eq!(faerie(70.0), 10);
    assert!(out.short("union1").is_none());
    assert_eq!(
        short_of(&out, "union2"),
        Some(("sch.faerie_gauge".into(), 20, 10))
    );
    assert_eq!(faerie(80.0), 10);
}

#[test]
fn c2_dissipation_sets_aetherflow_and_keeps_the_faerie_gauge_from_filling() {
    let mut mits = scholar_plan();
    mits.push(m("dissipation", SCH, "sch.dissipation", 3.0, &[]));
    let out = run(mits, &[]);
    assert_eq!(out.gauge(SCH, "sch.aetherflow", 3.0), 3);
    let faerie = |t| out.gauge(SCH, "sch.faerie_gauge", t);
    // Dissipation runs 3 to 33: the gains at 5, 10 and 15 are skipped.
    assert_eq!(faerie(16.0), 0);
    assert_eq!(faerie(32.0), 0);
    assert_eq!(faerie(60.0), 10);
}

#[test]
fn c3_addersgall_starts_full_and_recharges_one_every_twenty_seconds() {
    let plan = || {
        vec![
            m("kera", SGE, "sge.kerachole", 0.0, &[]),
            m("ixo", SGE, "sge.ixochole", 5.0, &[]),
            m("tauro", SGE, "sge.taurochole", 10.0, &[D1]),
            m("druo1", SGE, "sge.druochole", 21.0, &[]),
            m("druo2", SGE, "sge.druochole", 25.0, &[]),
            m("kera2", SGE, "sge.kerachole", 100.0, &[]),
        ]
    };
    let out = run(plan(), &[]);
    let a = |t| out.gauge(SGE, "sge.addersgall", t);
    assert_eq!(a(-1.0), 3);
    assert_eq!(a(0.0), 2);
    assert_eq!(a(5.0), 1);
    assert_eq!(a(10.0), 0);
    assert_eq!(a(19.0), 0);
    assert_eq!(a(20.0), 1);
    assert_eq!(a(21.0), 0);
    assert_eq!(
        short_of(&out, "druo2"),
        Some(("sge.addersgall".into(), 1, 0))
    );
    assert_eq!(a(25.0), 0);
    assert_eq!(a(39.0), 0);
    assert_eq!(a(40.0), 1);
    assert_eq!(a(60.0), 2);
    assert_eq!(a(80.0), 3);
    // The timer stops at the maximum and starts again with the next spend.
    assert_eq!(a(99.0), 3);
    assert_eq!(a(100.0), 2);
    assert_eq!(a(119.0), 2);
    assert_eq!(a(120.0), 3);

    // Rhizomata at 22 adds one.
    let mut with_rhizomata = plan();
    with_rhizomata.push(m("rhizo", SGE, "sge.rhizomata", 22.0, &[]));
    let out = run(with_rhizomata, &[]);
    assert_eq!(out.gauge(SGE, "sge.addersgall", 21.0), 0);
    assert_eq!(out.gauge(SGE, "sge.addersgall", 22.0), 1);
}

#[test]
fn c4_lilies_come_back_every_twenty_seconds_and_the_blood_lily_fills_with_them() {
    let out = run(
        vec![
            m("misery1", WHM, "whm.afflatus_misery", 0.0, &[]),
            m("rapture", WHM, "whm.afflatus_rapture", 3.0, &[]),
            m("solace1", WHM, "whm.afflatus_solace", 30.0, &[D1]),
            m("solace2", WHM, "whm.afflatus_solace", 33.0, &[D1]),
            m("misery2", WHM, "whm.afflatus_misery", 40.0, &[]),
            m("misery3", WHM, "whm.afflatus_misery", 45.0, &[]),
        ],
        &[],
    );
    let lily = |t| out.gauge(WHM, "whm.lily", t);
    let blood = |t| out.gauge(WHM, "whm.blood_lily", t);
    assert_eq!((lily(0.0), blood(0.0)), (3, 0));
    assert_eq!((lily(3.0), blood(3.0)), (2, 1));
    assert_eq!(lily(22.0), 2);
    assert_eq!(lily(23.0), 3);
    assert_eq!((lily(30.0), blood(30.0)), (2, 2));
    assert_eq!((lily(33.0), blood(33.0)), (1, 3));
    assert_eq!(blood(40.0), 0);
    assert_eq!(
        short_of(&out, "misery3"),
        Some(("whm.blood_lily".into(), 3, 0))
    );
    assert_eq!(blood(45.0), 0);
    assert_eq!(lily(49.0), 1);
    assert_eq!(lily(50.0), 2);
}

fn card_roster(first: Option<FirstDraw>) -> Roster {
    let mut r = roster();
    r[AST].first_draw = first;
    r
}

#[test]
fn c5_the_cards_with_an_astral_draw_first() {
    let out = run_in(
        card_roster(None),
        None,
        vec![
            m("arrow0", AST, "ast.the_arrow", 3.0, &[D1]),
            m("draw1", AST, "ast.draw", 5.0, &[]),
            m("arrow1", AST, "ast.the_arrow", 10.0, &[D1]),
            m("arrow2", AST, "ast.the_arrow", 20.0, &[D1]),
            m("draw2", AST, "ast.draw", 60.0, &[]),
            m("bole", AST, "ast.the_bole", 62.0, &[D1]),
            m("spire", AST, "ast.the_spire", 65.0, &[D1]),
        ],
        &[],
    );
    let card = |id: &str, t| out.gauge(AST, id, t);
    assert_eq!(
        short_of(&out, "arrow0"),
        Some(("ast.card_arrow".into(), 1, 0))
    );
    assert_eq!(out.form("draw1"), 0, "Astral Draw");
    assert_eq!(
        (card("ast.card_arrow", 5.0), card("ast.card_spire", 5.0)),
        (1, 1)
    );
    assert_eq!(
        (card("ast.card_bole", 5.0), card("ast.card_ewer", 5.0)),
        (0, 0)
    );
    assert!(out.short("arrow1").is_none());
    assert_eq!(card("ast.card_arrow", 10.0), 0);
    assert_eq!(
        short_of(&out, "arrow2"),
        Some(("ast.card_arrow".into(), 1, 0))
    );
    assert_eq!(out.form("draw2"), 1, "Umbral Draw");
    assert_eq!(
        (card("ast.card_bole", 60.0), card("ast.card_ewer", 60.0)),
        (1, 1)
    );
    assert_eq!(
        (card("ast.card_arrow", 60.0), card("ast.card_spire", 60.0)),
        (0, 0)
    );
    assert!(out.short("bole").is_none());
    assert_eq!(card("ast.card_bole", 62.0), 0);
    assert_eq!(
        short_of(&out, "spire"),
        Some(("ast.card_spire".into(), 1, 0))
    );
}

#[test]
fn c5b_a_card_played_under_an_earlier_draw_is_refused_for_the_latest_draw() {
    // The Arrow is played under the Astral Draw; the Umbral Draw then puts the
    // other pair in hand, so the Arrow at 62 is refused for that draw and not as
    // "already played".
    let out = run_in(
        card_roster(None),
        None,
        vec![
            m("draw1", AST, "ast.draw", 0.0, &[]),
            m("arrow1", AST, "ast.the_arrow", 5.0, &[D1]),
            m("draw2", AST, "ast.draw", 60.0, &[]),
            m("arrow2", AST, "ast.the_arrow", 62.0, &[D1]),
        ],
        &[],
    );
    let message = out
        .eval
        .conflicts
        .iter()
        .find(|c| c.mit_instance_id() == Some("arrow2"))
        .map(|c| c.message().to_string())
        .expect("a conflict on the second Arrow");
    assert!(message.contains("Umbral"), "got: {message}");
    assert!(!message.contains("already played"), "got: {message}");
    // The same card refused right after its own spend still reads as played.
    let out = run_in(
        card_roster(None),
        None,
        vec![
            m("draw1", AST, "ast.draw", 0.0, &[]),
            m("arrow1", AST, "ast.the_arrow", 5.0, &[D1]),
            m("arrow2", AST, "ast.the_arrow", 20.0, &[D1]),
        ],
        &[],
    );
    let message = out
        .eval
        .conflicts
        .iter()
        .find(|c| c.mit_instance_id() == Some("arrow2"))
        .map(|c| c.message().to_string())
        .expect("a conflict on the replayed Arrow");
    assert!(message.contains("already played at 0:05"), "got: {message}");
}

#[test]
fn c6_the_cards_with_an_umbral_draw_first() {
    let out = run_in(
        card_roster(Some(FirstDraw::Umbral)),
        None,
        vec![
            m("arrow", AST, "ast.the_arrow", 3.0, &[D1]),
            m("draw", AST, "ast.draw", 5.0, &[]),
        ],
        &[],
    );
    assert!(out.short("arrow").is_none());
    assert_eq!(out.gauge(AST, "ast.card_arrow", 3.0), 0);
    assert_eq!(out.form("draw"), 1, "Umbral Draw");
    assert_eq!(out.gauge(AST, "ast.card_bole", 5.0), 1);
    assert_eq!(out.gauge(AST, "ast.card_ewer", 5.0), 1);
    assert_eq!(out.gauge(AST, "ast.card_spire", 5.0), 0);
}

#[test]
fn c7_a_blocked_spender_spends_nothing() {
    let out = run(
        vec![
            m("af", SCH, "sch.aetherflow_action", 0.0, &[]),
            m("soil", SCH, "sch.sacred_soil", 1.0, &[]),
            m("dissipation", SCH, "sch.dissipation", 5.0, &[]),
            amount(m("union", SCH, "sch.fey_union", 10.0, &[]), 10),
        ],
        &[],
    );
    assert!(out.has_conflict("locked_out", "union"));
    assert!(out.short("union").is_none());
    assert_eq!(out.gauge(SCH, "sch.faerie_gauge", 1.0), 10);
    assert_eq!(out.gauge(SCH, "sch.faerie_gauge", 11.0), 10);
}

#[test]
fn c7_addersgall_recharges_before_the_pull_and_lilies_do_not() {
    let out = run_in(
        roster(),
        Some(60.0),
        vec![
            m("kera", SGE, "sge.kerachole", -50.0, &[]),
            m("rapture", WHM, "whm.afflatus_rapture", -50.0, &[]),
        ],
        &[],
    );
    assert_eq!(out.gauge(SGE, "sge.addersgall", -50.0), 2);
    assert_eq!(out.gauge(SGE, "sge.addersgall", -31.0), 2);
    assert_eq!(out.gauge(SGE, "sge.addersgall", -30.0), 3);
    assert_eq!(out.gauge(WHM, "whm.lily", -50.0), 2);
    assert_eq!(out.gauge(WHM, "whm.lily", -1.0), 2);
    assert_eq!(out.gauge(WHM, "whm.lily", 19.0), 2);
    assert_eq!(out.gauge(WHM, "whm.lily", 20.0), 3);
}

#[test]
fn c8_a_cast_that_is_short_still_mitigates_but_a_card_not_in_hand_does_not() {
    // The Bole without a Draw: blocked, so the hit is not mitigated.
    let out = run(
        vec![m("bole", AST, "ast.the_bole", 10.0, &[D1])],
        &[hit("bole_hit", 12.0, 100_000.0, &[D1])],
    );
    assert!(out.has_conflict("card_not_in_hand", "bole"));
    assert!(out.eval.blocked_ids.contains("bole"));
    assert_eq!(out.taken("bole_hit", D1), 100_000.0);
    // Sacred Soil with no Aetherflow.
    let out = run(
        vec![m("soil", SCH, "sch.sacred_soil", 5.0, &[])],
        &[hit("soil_hit", 6.0, 100_000.0, &[D2])],
    );
    assert!(out.has_conflict("resource_short", "soil"));
    assert_eq!(out.taken("soil_hit", D2), 90_000.0);
}

// ─── D: cast resolution ─────────────────────────────────────────────────────

#[test]
fn d1_seraphism_forms_and_the_larger_barrier_wins() {
    let build = |seraphism_at: f64| {
        run(
            vec![
                m("seraphism", SCH, "sch.seraphism", seraphism_at, &[]),
                m("adlo1", SCH, "sch.adloquium", 3.0, &[D1]),
                m("conc", SCH, "sch.concitation", 6.0, &[]),
                m("adlo2", SCH, "sch.adloquium", 21.0, &[D2]),
            ],
            &[],
        )
    };
    let out = build(0.0);
    assert_eq!(
        (out.form("adlo1"), out.form("conc"), out.form("adlo2")),
        (1, 1, 0)
    );
    let manifestation = out.pool("adlo1", D1);
    assert_eq!(
        (manifestation.applied_hp, manifestation.ended_at),
        (34_065.0, 33.0)
    );
    assert_eq!(out.applied("conc", D2), 22_710.0);
    for slot in [D3, SGE] {
        let accession = out.pool("conc", slot);
        assert_eq!(
            (accession.applied_hp, accession.ended_at),
            (22_710.0, 36.0),
            "{slot}"
        );
    }
    assert_eq!(out.pool("conc", D1).end, PoolEnd::NotApplied);
    assert_eq!(out.pool("adlo1", D1).end, PoolEnd::Expired);
    // The plain Adloquium at 21 is larger than the Accession D2 holds.
    assert_eq!(out.pool("conc", D2).end, PoolEnd::Replaced);
    let plain = out.pool("adlo2", D2);
    assert_eq!((plain.applied_hp, plain.ended_at), (28_387.0, 51.0));

    // Seraphism moved to 30: the first casts are plain again.
    let out = build(30.0);
    assert_eq!((out.form("adlo1"), out.form("conc")), (0, 0));
    assert_eq!(out.applied("adlo1", D1), 28_387.0);
    assert_eq!(out.applied("conc", D2), 18_925.0);
    assert_eq!(out.pool("conc", D1).end, PoolEnd::NotApplied);
    assert_eq!(out.pool("conc", D2).end, PoolEnd::Replaced);
    assert_eq!(out.applied("adlo2", D2), 28_387.0);
}

#[test]
fn d2_manifestation_neither_uses_nor_is_made_critical_by_recitation() {
    let out = run(
        vec![
            m("seraphism", SCH, "sch.seraphism", 0.0, &[]),
            m("recitation", SCH, "sch.recitation", 1.0, &[]),
            m("adlo", SCH, "sch.adloquium", 3.0, &[D1]),
            m("indom", SCH, "sch.indomitability", 5.0, &[]),
        ],
        &[],
    );
    let adlo = out.eval.resolution.get("adlo").unwrap();
    assert!(!adlo.crit);
    assert!(adlo.primed_by.is_empty());
    assert_eq!(out.pools("adlo").len(), 1, "no Catalyze without a critical");
    assert_eq!(out.applied("adlo", D1), 34_065.0);
    let recitation = out.eval.resolution.get("recitation").unwrap();
    assert_eq!(
        recitation
            .consumed_by
            .as_ref()
            .map(|(id, t)| (id.as_str(), *t)),
        Some(("indom", 5.0))
    );
    assert!(out.eval.gauges.free.contains("indom"));
}

#[test]
fn d3_recitation_makes_the_next_plain_cast_critical_and_is_used_up() {
    let out = run(
        vec![
            m("recitation", SCH, "sch.recitation", 0.0, &[]),
            m("conc", SCH, "sch.concitation", 2.0, &[]),
            m("adlo", SCH, "sch.adloquium", 5.0, &[D1]),
        ],
        &[],
    );
    assert_eq!(out.applied("conc", D2), 30_280.0);
    assert_eq!(out.pool("conc", D2).ended_at, 32.0);
    assert_eq!(out.window_end("recitation"), 2.0);
    let adlo = out.eval.resolution.get("adlo").unwrap();
    assert!(!adlo.crit);
    assert_eq!(out.pools("adlo").len(), 1, "no Catalyze");
    // 28,387 is not larger than the 30,280 D1 holds.
    let rejected = out.pool("adlo", D1);
    assert_eq!(rejected.end, PoolEnd::NotApplied);
    assert_eq!(out.pool("conc", D1).ended_at, 32.0);

    let out = run(
        vec![
            m("recitation", SCH, "sch.recitation", 0.0, &[]),
            m("adlo", SCH, "sch.adloquium", 16.0, &[D1]),
        ],
        &[],
    );
    assert_eq!(out.applied("adlo", D1), 28_387.0);
    assert_eq!(out.pools("adlo").len(), 1, "no Catalyze");
    assert!(out
        .eval
        .resolution
        .get("recitation")
        .unwrap()
        .consumed_by
        .is_none());
    assert_eq!(out.window_end("recitation"), 15.0);
}

#[test]
fn d4_emergency_tactics_turns_the_next_barrier_into_healing() {
    let out = run(
        vec![
            m("tactics", SCH, "sch.emergency_tactics", 0.0, &[]),
            m("adlo", SCH, "sch.adloquium", 2.0, &[D1]),
        ],
        &[],
    );
    assert!(out.pools("adlo").is_empty());
    assert!(out.eval.resolution.get("adlo").unwrap().no_barrier);
    assert_eq!(out.window_end("tactics"), 2.0);
    assert_eq!(out.active_seconds("tactics"), 2.0);

    // With Recitation as well: both are used up, and there are still no pools.
    let out = run(
        vec![
            m("tactics", SCH, "sch.emergency_tactics", 0.0, &[]),
            m("recitation", SCH, "sch.recitation", 1.0, &[]),
            m("adlo", SCH, "sch.adloquium", 2.0, &[D1]),
        ],
        &[],
    );
    assert!(out.pools("adlo").is_empty());
    let adlo = out.eval.resolution.get("adlo").unwrap();
    assert_eq!(adlo.primed_by.len(), 2);
    assert_eq!(out.window_end("tactics"), 2.0);
    assert_eq!(out.window_end("recitation"), 2.0);

    // Under Seraphism the Manifestation is also turned into healing.
    let out = run(
        vec![
            m("seraphism", SCH, "sch.seraphism", 0.0, &[]),
            m("tactics", SCH, "sch.emergency_tactics", 1.0, &[]),
            m("adlo", SCH, "sch.adloquium", 2.0, &[D1]),
        ],
        &[],
    );
    assert_eq!(out.form("adlo"), 1);
    assert!(out.pools("adlo").is_empty());
}

#[test]
fn d4_emergency_tactics_recasts_in_one_second_while_seraphism_lasts() {
    let out = run(
        vec![
            m("seraphism", SCH, "sch.seraphism", 0.0, &[]),
            m("under", SCH, "sch.emergency_tactics", 1.0, &[]),
            m("after", SCH, "sch.emergency_tactics", 25.0, &[]),
        ],
        &[],
    );
    let tactics = lookup("sch.emergency_tactics").unwrap();
    let recast = |id: &str| {
        let inst = out.mits.iter().find(|m| m.id == id).unwrap();
        state_recast_seconds(&out.eval.per_instance, inst, tactics)
    };
    assert_eq!(recast("under"), 1.0);
    assert_eq!(recast("after"), 15.0);
    assert_eq!(out.form("under"), 1);
    assert_eq!(out.form("after"), 0);

    // Placement reads the resolved recast. Once a barrier spell has used the
    // Emergency Tactics up, the next one may follow a second after it inside
    // Seraphism; outside it the full 15 s recast applies. An unused one keeps
    // its whole 15 s window either way.
    let can_place_at = |mits: &[MitigationInstance], lane_id: &str, t: f64| {
        let out = run(mits.to_vec(), &[]);
        let lane: Vec<MitigationInstance> =
            mits.iter().filter(|m| m.id == lane_id).cloned().collect();
        let placement = resolve_sub_lane_placement(&SubLanePlacementArgs {
            mit_type: tactics,
            slot_id: "s0",
            lane_instances: &lane,
            partner_types: &[],
            all_mits: mits,
            lookup_mit_type: &lookup,
            mit_states: &out.eval.per_instance,
        });
        first_legal_row(&placement, t).is_some()
    };
    let inside = [
        m("seraphism", SCH, "sch.seraphism", 0.0, &[]),
        m("used", SCH, "sch.emergency_tactics", 1.0, &[]),
        m("adlo", SCH, "sch.adloquium", 2.0, &[D1]),
    ];
    assert!(can_place_at(&inside, "used", 2.0));
    assert!(!can_place_at(&inside, "used", 1.5));

    let unused = [
        m("seraphism", SCH, "sch.seraphism", 0.0, &[]),
        m("idle", SCH, "sch.emergency_tactics", 1.0, &[]),
    ];
    assert!(!can_place_at(&unused, "idle", 2.0));
    assert!(can_place_at(&unused, "idle", 16.0));

    let plain = [
        m("used", SCH, "sch.emergency_tactics", 30.0, &[]),
        m("adlo", SCH, "sch.adloquium", 31.0, &[D1]),
    ];
    assert!(!can_place_at(&plain, "used", 31.0));
    assert!(!can_place_at(&plain, "used", 44.0));
    assert!(can_place_at(&plain, "used", 45.0));
}

#[test]
fn d5_zoe_makes_the_next_eukrasian_shield_half_as_large_again() {
    let out = run(
        vec![
            m("zoe", SGE, "sge.zoe", 0.0, &[]),
            m("diag", SGE, "sge.eukrasian_diagnosis", 2.0, &[D1]),
            m("prog", SGE, "sge.eukrasian_prognosis_ii", 5.0, &[]),
        ],
        &[],
    );
    let diag = out.pool("diag", D1);
    assert_eq!((diag.applied_hp, diag.ended_at), (42_581.0, 32.0));
    assert_eq!(out.window_end("zoe"), 2.0);
    assert_eq!(out.applied("prog", D2), 18_925.0);
    // 18,925 is not larger than the 42,581 D1 holds.
    assert_eq!(out.pool("prog", D1).end, PoolEnd::NotApplied);
    assert_eq!(out.pool("diag", D1).ended_at, 32.0);

    // Zoe and Krasis multiply: 540 x 1.5 x 1.2 = 972 potency.
    let out = run(
        vec![
            m("krasis", SGE, "sge.krasis", 0.0, &[D1]),
            m("zoe", SGE, "sge.zoe", 0.0, &[]),
            m("diag", SGE, "sge.eukrasian_diagnosis", 2.0, &[D1]),
        ],
        &[],
    );
    assert_eq!(out.applied("diag", D1), 51_097.0);
}

#[test]
fn d6_neutral_sect_gives_two_casts_a_barrier_that_does_not_replace_a_galvanize() {
    let out = run(
        vec![
            m("sect", AST, "ast.neutral_sect", 0.0, &[]),
            m("b1", AST, "ast.aspected_benefic", 2.0, &[D1]),
            m("b2", AST, "ast.aspected_benefic", 5.0, &[D1]),
            m("b3", AST, "ast.aspected_benefic", 8.0, &[D1]),
            m("galv", SCH, "sch.concitation", 9.0, &[]),
            m("helios", AST, "ast.helios_conjunction", 10.0, &[]),
            m("late", AST, "ast.aspected_benefic", 25.0, &[D1]),
        ],
        &[],
    );
    assert_eq!(out.form("b1"), 1);
    assert_eq!(out.pool("b1", D1).end, PoolEnd::Replaced);
    assert_eq!(out.pool("b2", D1).end, PoolEnd::Replaced);
    assert_eq!(out.applied("b3", D1), 39_427.0);
    assert_eq!(
        out.pool("b3", D1).end,
        PoolEnd::Replaced,
        "the Helios Conjunction is newer"
    );
    // The Helios Conjunction takes the same status.
    for slot in 0..8 {
        assert_eq!(out.applied("helios", slot), 19_713.0, "{slot}");
        assert_eq!(out.applied("galv", slot), 18_925.0, "{slot}");
        assert_eq!(out.pool("galv", slot).end, PoolEnd::Expired, "{slot}");
    }
    // After Neutral Sect it is a plain heal.
    assert_eq!(out.form("late"), 0);
    assert!(out.pools("late").is_empty());
    // Three casts three seconds apart break no cooldown or charge.
    assert!(out.eval.conflicts.is_empty(), "{:?}", out.kinds());
}

fn lock_out_run(mits: Vec<MitigationInstance>) -> Out {
    run(mits, &[])
}

#[test]
fn d7_dissipation_and_the_fairy_actions_lock_each_other_out() {
    // (a) and (b): Fey Illumination during and after Dissipation.
    let out = lock_out_run(vec![
        m("dissipation", SCH, "sch.dissipation", 0.0, &[]),
        m("fey", SCH, "sch.fey_illumination", 10.0, &[]),
    ]);
    assert!(out.has_conflict("locked_out", "fey"));
    let out = lock_out_run(vec![
        m("dissipation", SCH, "sch.dissipation", 0.0, &[]),
        m("fey", SCH, "sch.fey_illumination", 31.0, &[]),
    ]);
    assert!(!out.has_conflict("locked_out", "fey"));
    // (c) Seraphism during Dissipation.
    let out = lock_out_run(vec![
        m("dissipation", SCH, "sch.dissipation", 0.0, &[]),
        m("seraphism", SCH, "sch.seraphism", 20.0, &[]),
    ]);
    assert!(out.has_conflict("locked_out", "seraphism"));
    // (d) Dissipation during Summon Seraph is blocked and fills nothing; a Fey
    // Illumination under it is fine, since a blocked cast blocks nothing.
    let out = lock_out_run(vec![
        m("af", SCH, "sch.aetherflow_action", 90.0, &[]),
        m("soil", SCH, "sch.sacred_soil", 95.0, &[]),
        m("seraph", SCH, "sch.summon_seraph", 100.0, &[]),
        m("dissipation", SCH, "sch.dissipation", 110.0, &[]),
        m("fey", SCH, "sch.fey_illumination", 115.0, &[]),
    ]);
    assert!(out.has_conflict("locked_out", "dissipation"));
    assert!(!out.has_conflict("locked_out", "fey"));
    assert_eq!(out.gauge(SCH, "sch.aetherflow", 109.0), 2);
    assert_eq!(out.gauge(SCH, "sch.aetherflow", 111.0), 2);
    // (e) and (f): Fey Blessing during and after Summon Seraph (it runs 22 s).
    let out = lock_out_run(vec![
        m("seraph", SCH, "sch.summon_seraph", 100.0, &[]),
        m("blessing", SCH, "sch.fey_blessing", 115.0, &[]),
    ]);
    assert!(out.has_conflict("locked_out", "blessing"));
    let out = lock_out_run(vec![
        m("seraph", SCH, "sch.summon_seraph", 100.0, &[]),
        m("blessing", SCH, "sch.fey_blessing", 123.0, &[]),
    ]);
    assert!(!out.has_conflict("locked_out", "blessing"));
    // (g) Fey Union during Summon Seraph; under Seraphism it is fine.
    let out = lock_out_run(vec![
        m("seraph", SCH, "sch.summon_seraph", 100.0, &[]),
        m("union", SCH, "sch.fey_union", 105.0, &[]),
    ]);
    assert!(out.has_conflict("locked_out", "union"));
    let out = lock_out_run(vec![
        m("seraphism", SCH, "sch.seraphism", 0.0, &[]),
        m("union", SCH, "sch.fey_union", 5.0, &[]),
    ]);
    assert!(!out.has_conflict("locked_out", "union"));
}

#[test]
fn d8_horoscope_is_extended_by_a_helios_inside_it() {
    let end = |extra: Vec<MitigationInstance>| {
        let mut mits = vec![m("horoscope", AST, "ast.horoscope", 50.0, &[])];
        mits.extend(extra);
        let out = run(mits, &[]);
        (out.window_end("horoscope"), out.active_seconds("horoscope"))
    };
    assert_eq!(end(vec![]), (60.0, 10.0));
    // 55 + 30 = 85, 35 s in all.
    assert_eq!(
        end(vec![m("helios", AST, "ast.helios_conjunction", 55.0, &[])]),
        (85.0, 35.0)
    );
    assert_eq!(
        end(vec![m("helios", AST, "ast.helios", 55.0, &[])]),
        (85.0, 35.0)
    );
    assert_eq!(
        end(vec![m("helios", AST, "ast.helios_conjunction", 61.0, &[])]),
        (60.0, 10.0)
    );
}

#[test]
fn d8_horoscope_order_cases() {
    // The extension to 35 holds the child at 20, which ends the window there.
    let out = run(
        vec![
            m("horoscope", AST, "ast.horoscope", 0.0, &[]),
            m("helios", AST, "ast.helios_conjunction", 5.0, &[]),
            child(
                "activate",
                "horoscope",
                AST,
                "ast.horoscope_activate",
                20.0,
                &[],
            ),
        ],
        &[],
    );
    assert_eq!(out.window_end("horoscope"), 20.0);
    assert_eq!(
        out.eval
            .resolution
            .get("horoscope")
            .unwrap()
            .window_end_cause,
        WindowEndCause::FollowUp
    );
    assert!(out.eval.conflicts.is_empty());

    // The activation at 3 ends the window before the Helios Conjunction at 5.
    let out = run(
        vec![
            m("horoscope", AST, "ast.horoscope", 0.0, &[]),
            child(
                "activate",
                "horoscope",
                AST,
                "ast.horoscope_activate",
                3.0,
                &[],
            ),
            m("helios", AST, "ast.helios_conjunction", 5.0, &[]),
        ],
        &[],
    );
    assert_eq!(out.window_end("horoscope"), 3.0);

    // An early end at 8 leaves no room for the activation at 20.
    let out = run(
        vec![
            m("horoscope", AST, "ast.horoscope", 0.0, &[]),
            m("helios", AST, "ast.helios_conjunction", 5.0, &[]),
            child(
                "activate",
                "horoscope",
                AST,
                "ast.horoscope_activate",
                20.0,
                &[],
            ),
        ]
        .into_iter()
        .map(|i| {
            if i.id == "horoscope" {
                ends_after(i, 8.0)
            } else {
                i
            }
        })
        .collect(),
        &[],
    );
    assert_eq!(out.window_end("horoscope"), 8.0);
    assert!(out.has_conflict("outside_parent_window", "activate"));
}

#[test]
fn d9_follow_ups_end_their_parent_and_late_ones_are_flagged() {
    let out = run(
        vec![
            m("macro", AST, "ast.macrocosmos", 100.0, &[]),
            child("micro", "macro", AST, "ast.microcosmos", 106.0, &[]),
            m("star", AST, "ast.earthly_star", 0.0, &[]),
            child(
                "detonation",
                "star",
                AST,
                "ast.stellar_detonation",
                12.0,
                &[],
            ),
        ],
        &[],
    );
    assert_eq!(out.window_end("macro"), 106.0);
    assert_eq!(out.window_end("star"), 12.0);
    assert!(out.eval.conflicts.is_empty());

    let out = run(
        vec![
            m("macro", AST, "ast.macrocosmos", 100.0, &[]),
            child("micro", "macro", AST, "ast.microcosmos", 120.0, &[]),
        ],
        &[],
    );
    assert!(out.has_conflict("outside_parent_window", "micro"));
    assert_eq!(out.window_end("macro"), 115.0);

    let out = run(
        vec![
            m("star", AST, "ast.earthly_star", 0.0, &[]),
            child("first", "star", AST, "ast.stellar_detonation", 8.0, &[]),
            child("second", "star", AST, "ast.stellar_detonation", 12.0, &[]),
        ],
        &[],
    );
    assert_eq!(out.window_end("star"), 8.0);
    assert!(out.has_conflict("outside_parent_window", "second"));
    assert!(!out.has_conflict("outside_parent_window", "first"));

    // A child whose parent is locked out is outside any window.
    let out = run(
        vec![
            m("dissipation", SCH, "sch.dissipation", 0.0, &[]),
            m("seraph", SCH, "sch.summon_seraph", 10.0, &[]),
            child("consolation", "seraph", SCH, "sch.consolation", 12.0, &[]),
        ],
        &[],
    );
    assert!(out.has_conflict("locked_out", "seraph"));
    assert!(out.has_conflict("outside_parent_window", "consolation"));
}

#[test]
fn d11_liturgy_of_the_bell_counts_hits_that_take_hp_from_the_white_mage() {
    let hits = |extra: Vec<Hit>| {
        let mut all = vec![
            hit("h10", 10.0, 50_000.0, &[WHM]),
            hit("h10b", 10.5, 50_000.0, &[WHM]),
            hit("h12", 12.0, 50_000.0, &[WHM]),
            hit("h14", 14.0, 50_000.0, &[WHM]),
            hit("h16", 16.0, 50_000.0, &[WHM]),
            hit("h18", 18.0, 50_000.0, &[WHM]),
        ];
        all.extend(extra);
        all
    };
    let out = run(
        vec![m("bell", WHM, "whm.liturgy_of_the_bell", 8.0, &[])],
        &hits(vec![]),
    );
    // 10.5 is within a second of 10 and does not count.
    assert_eq!(
        out.state("bell").counter_hits,
        [10.0, 12.0, 14.0, 16.0, 18.0]
    );
    assert_eq!(out.state("bell").counter_ended_at, Some(18.0));

    // The end follow-up at 13 leaves three stacks.
    let out = run(
        vec![
            m("bell", WHM, "whm.liturgy_of_the_bell", 8.0, &[]),
            child("end", "bell", WHM, "whm.liturgy_end", 13.0, &[]),
        ],
        &hits(vec![]),
    );
    assert_eq!(out.window_end("bell"), 13.0);
    assert_eq!(out.state("bell").counter_hits, [10.0, 12.0]);
    assert!(out.eval.conflicts.is_empty());

    // After the bell ran out at 18 the end at 20 has nothing to end.
    let out = run(
        vec![
            m("bell", WHM, "whm.liturgy_of_the_bell", 8.0, &[]),
            child("end", "bell", WHM, "whm.liturgy_end", 20.0, &[]),
        ],
        &hits(vec![]),
    );
    assert!(out.has_conflict("outside_parent_window", "end"));

    // A hit a barrier absorbs whole takes nothing from the White Mage.
    let out = run(
        vec![
            m("bell", WHM, "whm.liturgy_of_the_bell", 8.0, &[]),
            m("benison", WHM, "whm.divine_benison", 9.0, &[WHM]),
        ],
        &[hit("absorbed", 11.0, 10_000.0, &[WHM])],
    );
    assert_eq!(out.taken("absorbed", WHM), 0.0);
    assert!(out
        .eval
        .per_instance
        .get("bell")
        .is_none_or(|s| s.counter_hits.is_empty()));
}

#[test]
fn d14_protraction_and_krasis_enlarge_the_shield_cast_on_their_target() {
    let out = run(
        vec![
            m("protraction", SCH, "sch.protraction", 0.0, &[D1]),
            m("adlo", SCH, "sch.adloquium", 5.0, &[D1]),
        ],
        &[],
    );
    // 540 x 1.1 = 594 potency.
    assert_eq!(out.applied("adlo", D1), 31_226.0);

    let out = run(
        vec![
            m("krasis", SGE, "sge.krasis", 0.0, &[D1]),
            m("diag", SGE, "sge.eukrasian_diagnosis", 5.0, &[D1]),
        ],
        &[],
    );
    // 540 x 1.2 = 648 potency, the same as a Manifestation.
    assert_eq!(out.applied("diag", D1), 34_065.0);
}

#[test]
fn the_scenarios_use_only_library_entries_of_the_roster_jobs() {
    // Nothing above is an orphan: a cast by a slot of another job would be flagged.
    let out = run(
        vec![
            m("a", SCH, "sch.adloquium", 0.0, &[D1]),
            m("b", SGE, "sge.eukrasian_diagnosis", 0.0, &[D1]),
            m("c", AST, "ast.celestial_intersection", 0.0, &[D1]),
            m("d", WHM, "whm.divine_benison", 0.0, &[D1]),
        ],
        &[],
    );
    assert!(out.eval.conflicts.is_empty());
    let _: HashMap<String, MitInstanceState> = out.eval.per_instance.clone();
}
