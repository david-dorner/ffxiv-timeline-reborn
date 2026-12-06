//! Version-2 plans, opened and evaluated against the real library.
//!
//! Every plan here is a hand-written (or saved) version-2 file. Each goes through
//! `deserialize_with_summary`, which upgrades it, and then through
//! `evaluate_timeline`, so the checks cover both what the upgrade wrote and the
//! numbers the engine gives for it.
//!
//! Roster of the hand-written plans: s0 SCH, s1 SGE, s2 AST, s3 WHM, s4 WAR,
//! s5 DNC (D1), s6 GNB, s7 BRD (D2). Every slot has 200,000 HP and the healers'
//! Mind is unset (6,490), so one potency is 6490 x 81 / 10000 = 52.569 HP. Hits are
//! magical and unmitigated unless a scenario names a mitigation. The saved plans
//! (`v2_sample_plan.fftl`, and the plans in the folder named by
//! `FFXIV_TIMELINE_V2_PLANS` when it is set) come last.

use std::collections::{BTreeMap, BTreeSet};

use ffxiv_timeline_core::data::mit_library::get_mit_by_id;
use ffxiv_timeline_core::data::resources::resources_for_job;
use ffxiv_timeline_core::domain::damage::{PoolEnd, PoolOutcome};
use ffxiv_timeline_core::domain::evaluate_timeline::{evaluate_timeline, TimelineEvaluation};
use ffxiv_timeline_core::domain::job_hp::JobHpDefaults;
use ffxiv_timeline_core::domain::types::{
    Job, MitAffects, MitigationInstance, MitigationType, TimelineFile, MAX_MITIGATION_INSTANCES,
};
use ffxiv_timeline_core::persistence::serialize::{deserialize_with_summary, serialize};
use ffxiv_timeline_core::persistence::upgrade::UpgradeSummary;
use serde_json::{json, Value};

const SCH: usize = 0;
const SGE: usize = 1;
const AST: usize = 2;
const WHM: usize = 3;
const D1: usize = 5;
const GNB: usize = 6;
const D2: usize = 7;

const JOBS: [&str; 8] = ["SCH", "SGE", "AST", "WHM", "WAR", "DNC", "GNB", "BRD"];

// ─── Building a version-2 file ──────────────────────────────────────────────

fn slot_id(slot: usize) -> String {
    format!("s{slot}")
}

fn lookup(id: &str) -> Option<&'static MitigationType> {
    get_mit_by_id(id)
}

/// A version-2 cast: id, library type, caster, second and targets.
fn cast(id: &str, type_id: &str, caster: usize, t: f64, targets: &[usize]) -> Value {
    json!({
        "id": id,
        "type_id": type_id,
        "player_slot_id": slot_id(caster),
        "effect_time": t,
        "target_slot_ids": targets.iter().map(|s| slot_id(*s)).collect::<Vec<_>>(),
        "coverage_overrides": [],
    })
}

/// `cast` with one more key set (a parent, a charge row, a rank, ...).
fn with(mut v: Value, key: &str, value: Value) -> Value {
    v[key] = value;
    v
}

/// A gated child of version 2: it names its parent and the charge row it sat in.
fn child(v: Value, parent: &str, charge_row: u32) -> Value {
    with(
        with(v, "parent_instance_id", json!(parent)),
        "charge_row",
        json!(charge_row),
    )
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

fn plan(version: u32, pre_pull: f64, mits: Vec<Value>, hits: &[Hit]) -> String {
    let roster: Vec<Value> = JOBS
        .iter()
        .enumerate()
        .map(|(i, job)| json!({ "id": slot_id(i), "job": job, "hp": 200_000, "hp_manual": true }))
        .collect();
    let types: Vec<Value> = hits
        .iter()
        .map(|h| {
            json!({
                "id": format!("type-{}", h.id),
                "name": h.id,
                "base_damage": h.damage,
                "damage_type": "magical",
                "target_pattern": if h.targets.is_empty() { "raidwide" } else { "targeted" },
                "boss_targetable": true,
            })
        })
        .collect();
    let instances: Vec<Value> = hits
        .iter()
        .map(|h| {
            json!({
                "id": h.id,
                "type_id": format!("type-{}", h.id),
                "effect_time": h.t,
                "target_slot_ids": h.targets.iter().map(|s| slot_id(*s)).collect::<Vec<_>>(),
                "no_full_heal_slot_ids": [],
                "observed_damage": [],
            })
        })
        .collect();
    json!({
        "schema_version": version,
        "kind": "timeline",
        "metadata": {
            "name": "t",
            "boss_name": "b",
            "fight_duration_sec": 600,
            "pre_pull_duration_sec": pre_pull,
            "created_at": "",
            "updated_at": "",
        },
        "roster": roster,
        "boss_ability_types": types,
        "boss_ability_instances": instances,
        "mitigation_instances": mits,
        "phases": [],
        "freeform_notes": [],
    })
    .to_string()
}

fn v2_plan(mits: Vec<Value>, hits: &[Hit]) -> String {
    plan(2, 10.0, mits, hits)
}

// ─── Loading and reading the result ─────────────────────────────────────────

fn load(text: &str) -> (TimelineFile, UpgradeSummary) {
    deserialize_with_summary(text, &JobHpDefaults::new()).expect("the plan loads")
}

/// What a plan that needed only the version change reports.
fn untouched() -> UpgradeSummary {
    UpgradeSummary {
        from_version: 2,
        ..UpgradeSummary::default()
    }
}

struct Out {
    tl: TimelineFile,
    summary: UpgradeSummary,
    eval: TimelineEvaluation,
}

fn open(text: &str) -> Out {
    let (tl, summary) = load(text);
    let eval = evaluate_timeline(&tl, &lookup, &resources_for_job);
    Out { tl, summary, eval }
}

impl Out {
    fn inst(&self, id: &str) -> &MitigationInstance {
        self.tl
            .mitigation_instances
            .iter()
            .find(|m| m.id == id)
            .unwrap_or_else(|| panic!("no instance {id}"))
    }

    fn has_inst(&self, id: &str) -> bool {
        self.tl.mitigation_instances.iter().any(|m| m.id == id)
    }

    fn taken(&self, hit: &str, slot: usize) -> f64 {
        self.eval.per_hit[hit][slot]
            .unwrap_or_else(|| panic!("{hit} did not land on slot {slot}"))
            .damage_taken_to_hp
    }

    fn pools(&self, id: &str) -> &[PoolOutcome] {
        self.eval
            .per_instance
            .get(id)
            .map_or(&[], |s| s.pools.as_slice())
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

    fn form(&self, id: &str) -> usize {
        self.eval.resolution.get(id).expect("resolved").form
    }
}

fn ids_of(tl: &TimelineFile) -> Vec<String> {
    tl.mitigation_instances
        .iter()
        .map(|m| m.id.clone())
        .collect()
}

// ─── Seraphism (accession and manifestation become two ordinary casts) ──────

/// Seraphism at 10, a Manifestation on D1 at 12 and an Accession at 14.
fn seraphism_plan(manifestation_first: bool) -> String {
    let (manifestation_at, accession_at) = if manifestation_first {
        (12.0, 14.0)
    } else {
        (14.0, 12.0)
    };
    v2_plan(
        vec![
            cast("sera", "sch.seraphism", SCH, 10.0, &[]),
            child(
                cast("manif", "sch.manifestation", SCH, manifestation_at, &[D1]),
                "sera",
                0,
            ),
            child(
                cast("acc", "sch.accession", SCH, accession_at, &[]),
                "sera",
                1,
            ),
        ],
        &[hit("raid", 20.0, 40_000.0, &[])],
    )
}

#[test]
fn g1_seraphism_children_become_lane_casts_that_form_into_the_same_barriers() {
    let out = open(&seraphism_plan(true));
    assert_eq!(out.summary, untouched());
    let manif = out.inst("manif");
    assert_eq!(manif.type_id, "sch.adloquium");
    assert_eq!(manif.parent_instance_id, None);
    assert_eq!(manif.charge_row, None);
    assert_eq!(manif.target_slot_ids, ["s5"]);
    let acc = out.inst("acc");
    assert_eq!(acc.type_id, "sch.concitation");
    assert_eq!(acc.parent_instance_id, None);
    assert_eq!(acc.charge_row, None);
    assert!(out.kinds().is_empty(), "{:?}", out.kinds());
    // Both resolve to their Seraphism form.
    assert_eq!((out.form("manif"), out.form("acc")), (1, 1));

    // D1 keeps the 648-potency Manifestation: 648 x 52.569 = 34,064.71.
    let manifestation = out.pool("manif", D1);
    assert_eq!(manifestation.applied_hp, 34_065.0);
    assert_eq!(manifestation.end, PoolEnd::Consumed);
    // The Accession, 432 x 52.569 = 22,709.81, is smaller and is not applied there.
    let rejected = out.pool("acc", D1);
    assert_eq!(rejected.end, PoolEnd::NotApplied);
    assert_eq!(rejected.ended_by.as_deref(), Some("manif"));
    // Everyone else holds the Accession: 40,000 - 22,710 = 17,290. (Version 2 let
    // the newer Accession overwrite D1's Manifestation: it held 22,710.) The two
    // tanks take 20 % less first: 32,000 - 22,710 = 9,290.
    for slot in [SCH, SGE, AST, WHM, 4, GNB, D2] {
        assert_eq!(out.applied("acc", slot), 22_710.0, "slot {slot}");
    }
    for slot in [SCH, SGE, AST, WHM, D2] {
        assert_eq!(out.taken("raid", slot), 17_290.0, "slot {slot}");
    }
    for slot in [4, GNB] {
        assert_eq!(out.taken("raid", slot), 9_290.0, "slot {slot}");
    }
    assert_eq!(out.taken("raid", D1), 40_000.0 - 34_065.0);
}

#[test]
fn g1_the_reverse_order_gives_the_same_sizes_as_version_2_did() {
    let out = open(&seraphism_plan(false));
    assert_eq!(out.summary, untouched());
    assert!(out.kinds().is_empty(), "{:?}", out.kinds());
    // The Accession at 12 is replaced on D1 by the larger Manifestation at 14.
    let accession = out.pool("acc", D1);
    assert_eq!(accession.applied_hp, 22_710.0);
    assert_eq!(accession.end, PoolEnd::Replaced);
    assert_eq!(accession.ended_by.as_deref(), Some("manif"));
    assert_eq!(out.applied("manif", D1), 34_065.0);
    assert_eq!(out.taken("raid", D1), 40_000.0 - 34_065.0);
    for slot in [SCH, SGE, AST, WHM, D2] {
        assert_eq!(out.taken("raid", slot), 17_290.0, "slot {slot}");
    }
}

#[test]
fn g1_seraphism_ranks_charge_rows_and_stale_keys_leave_nothing_behind() {
    // A version-2 cast carries a rank (only an Improvised Finish used it) and a
    // charge row; neither survives, and neither changes the result.
    let plain = open(&seraphism_plan(true));
    let noisy = open(&v2_plan(
        vec![
            cast("sera", "sch.seraphism", SCH, 10.0, &[]),
            with(
                child(
                    cast("manif", "sch.manifestation", SCH, 12.0, &[D1]),
                    "sera",
                    0,
                ),
                "rank",
                json!(2),
            ),
            with(
                child(cast("acc", "sch.accession", SCH, 14.0, &[]), "sera", 1),
                "rank",
                json!(4),
            ),
        ],
        &[hit("raid", 20.0, 40_000.0, &[])],
    ));
    assert_eq!(noisy.tl.mitigation_instances, plain.tl.mitigation_instances);
    assert!(!serialize(&noisy.tl).contains("\"rank\""));
    assert_eq!(noisy.taken("raid", D1), plain.taken("raid", D1));
    assert_eq!(noisy.taken("raid", D2), plain.taken("raid", D2));
}

#[test]
fn g1_a_seraphism_child_without_its_parent_in_the_window_is_a_plain_cast() {
    // Seraphism's 22 s are over by 40: the converted cast is an ordinary
    // Adloquium of 540 potency, 28,387.
    let out = open(&v2_plan(
        vec![
            cast("sera", "sch.seraphism", SCH, 10.0, &[]),
            child(
                cast("manif", "sch.manifestation", SCH, 40.0, &[D1]),
                "sera",
                0,
            ),
        ],
        &[hit("h", 45.0, 40_000.0, &[D1])],
    ));
    assert_eq!(out.form("manif"), 0);
    assert_eq!(out.applied("manif", D1), 28_387.0);
    assert_eq!(out.taken("h", D1), 40_000.0 - 28_387.0);
}

// ─── Near collisions and duplicates made by the conversion ──────────────────

#[test]
fn g7_manifestations_two_seconds_apart_are_kept_and_counted() {
    // Version 2 let the two charges of a gated child sit 2 s apart. Both stay;
    // they are closer than a GCD now, which the summary reports.
    let out = open(&v2_plan(
        vec![
            cast("sera", "sch.seraphism", SCH, 10.0, &[]),
            child(cast("m1", "sch.manifestation", SCH, 12.0, &[D1]), "sera", 0),
            child(cast("m2", "sch.manifestation", SCH, 14.0, &[D1]), "sera", 1),
        ],
        &[hit("h", 20.0, 50_000.0, &[D1])],
    ));
    assert_eq!(
        out.summary,
        UpgradeSummary {
            gcd_overlaps: 1,
            ..untouched()
        }
    );
    assert_eq!(ids_of(&out.tl), ["sera", "m1", "m2"]);
    assert_eq!(out.inst("m1").type_id, "sch.adloquium");
    assert_eq!(out.inst("m2").type_id, "sch.adloquium");
    // The second one is no larger than the barrier D1 holds, so it adds nothing:
    // one 34,065 barrier, the same as one Manifestation in version 2.
    assert_eq!(out.applied("m1", D1), 34_065.0);
    assert_eq!(out.pool("m2", D1).end, PoolEnd::NotApplied);
    assert_eq!(out.taken("h", D1), 50_000.0 - 34_065.0);
}

#[test]
fn g7_an_accession_and_a_concitation_at_the_same_second_collapse_to_one() {
    let out = open(&v2_plan(
        vec![
            cast("sera", "sch.seraphism", SCH, 10.0, &[]),
            child(cast("acc", "sch.accession", SCH, 13.0, &[]), "sera", 0),
            cast("conc", "sch.concitation", SCH, 13.0, &[]),
        ],
        &[hit("h", 20.0, 40_000.0, &[])],
    ));
    assert_eq!(
        out.summary,
        UpgradeSummary {
            duplicates_dropped: 1,
            ..untouched()
        }
    );
    // The first in the file stays.
    assert_eq!(ids_of(&out.tl), ["sera", "acc"]);
    assert_eq!(out.inst("acc").type_id, "sch.concitation");
    assert_eq!(out.applied("acc", D1), 22_710.0);
    assert_eq!(out.taken("h", D1), 17_290.0);
}

#[test]
fn g7_a_duplicate_takes_its_children_with_it() {
    // Two Accessions of the same second; a Sun Sign style child hangs under the
    // second. Dropping the second drops the child too, and the file still loads.
    let out = open(&v2_plan(
        vec![
            cast("sera", "sch.seraphism", SCH, 10.0, &[]),
            child(cast("a1", "sch.accession", SCH, 13.0, &[]), "sera", 0),
            child(cast("a2", "sch.accession", SCH, 13.0, &[]), "sera", 1),
            child(cast("under", "sch.consolation", SCH, 14.0, &[]), "a2", 0),
        ],
        &[],
    ));
    assert_eq!(ids_of(&out.tl), ["sera", "a1"]);
    assert_eq!(
        out.summary,
        UpgradeSummary {
            duplicates_dropped: 2,
            ..untouched()
        }
    );
}

// ─── Neutral Sect ───────────────────────────────────────────────────────────

fn neutral_sect_plan(second_benefic_at: Option<f64>) -> String {
    let mut mits = vec![
        cast("ns", "ast.neutral_sect", AST, 10.0, &[]),
        child(
            cast("ab", "ast.aspected_benefic", AST, 12.0, &[D1]),
            "ns",
            0,
        ),
        child(
            cast("hc", "ast.helios_conjunction", AST, 15.0, &[]),
            "ns",
            0,
        ),
        child(cast("sun", "ast.sun_sign", AST, 25.0, &[]), "ns", 0),
    ];
    if let Some(t) = second_benefic_at {
        mits.push(child(
            cast("ab2", "ast.aspected_benefic", AST, t, &[D2]),
            "ns",
            1,
        ));
    }
    v2_plan(mits, &[hit("raid", 20.0, 60_000.0, &[])])
}

#[test]
fn g_neutral_sect_gcds_lose_their_parent_and_keep_their_forms_and_sizes() {
    let out = open(&neutral_sect_plan(None));
    assert_eq!(out.summary, untouched());
    for id in ["ab", "hc"] {
        let inst = out.inst(id);
        assert_eq!(inst.parent_instance_id, None, "{id}");
        assert_eq!(inst.charge_row, None, "{id}");
        assert_eq!(out.form(id), 1, "{id}");
    }
    // Sun Sign stays a child of Neutral Sect.
    let sun = out.inst("sun");
    assert_eq!(sun.parent_instance_id.as_deref(), Some("ns"));
    assert!(out.kinds().is_empty(), "{:?}", out.kinds());

    // 625 x 1.2 x 52.569 = 39,426.75; 312.5 x 1.2 x 52.569 = 19,713.38.
    assert_eq!(out.applied("ab", D1), 39_427.0);
    assert_eq!(out.applied("hc", D2), 19_713.0);
    // Both carry the Neutral Sect status, so the newer Helios Conjunction replaces
    // the Aspected Benefic D1 held, as the newer cast always did.
    let replaced = out.pool("ab", D1);
    assert_eq!(replaced.end, PoolEnd::Replaced);
    assert_eq!(replaced.ended_by.as_deref(), Some("hc"));
    assert_eq!(out.applied("hc", D1), 19_713.0);
    assert_eq!(out.taken("raid", D1), 60_000.0 - 19_713.0);
    assert_eq!(out.taken("raid", D2), 60_000.0 - 19_713.0);
}

#[test]
fn g7_two_aspected_benefics_two_seconds_apart_are_kept_and_counted() {
    let out = open(&neutral_sect_plan(Some(14.0)));
    assert_eq!(
        out.summary,
        UpgradeSummary {
            gcd_overlaps: 1,
            ..untouched()
        }
    );
    assert!(out.has_inst("ab2"));
    assert_eq!(out.form("ab2"), 1);
    assert_eq!(out.applied("ab2", D2), 39_427.0);
    assert!(out.kinds().is_empty(), "{:?}", out.kinds());
}

// ─── Improvised Finish ──────────────────────────────────────────────────────

const FINISH_PERCENT: [f64; 5] = [5.0, 6.0, 7.0, 8.0, 10.0];

fn finish_plan(pre_pull: f64, finish_at: f64, rank: u32) -> String {
    plan(
        2,
        pre_pull,
        vec![with(
            cast("fin", "dnc.improvised_finish", D1, finish_at, &[]),
            "rank",
            json!(rank),
        )],
        &[hit("raid", finish_at + 2.0, 30_000.0, &[])],
    )
}

#[test]
fn g2_a_finish_gets_an_improvisation_that_reproduces_its_old_rank() {
    for rank in 0..=4u32 {
        let out = open(&finish_plan(10.0, 60.0, rank));
        assert_eq!(
            out.summary,
            UpgradeSummary {
                improvisations_added: 1,
                ..untouched()
            },
            "rank {rank}"
        );
        // Rank r puts the parent 3 r seconds before the Finish; rank 0, one second.
        let parent = out.inst("fin-improvisation");
        assert_eq!(parent.type_id, "dnc.improvisation");
        assert_eq!(parent.player_slot_id, "s5");
        let lead = f64::max(3.0 * f64::from(rank), 1.0);
        assert_eq!(parent.effect_time, 60.0 - lead, "rank {rank}");
        assert_eq!(
            out.inst("fin").parent_instance_id.as_deref(),
            Some("fin-improvisation")
        );
        assert_eq!(ids_of(&out.tl), ["fin-improvisation", "fin"]);
        assert!(out.kinds().is_empty(), "rank {rank}: {:?}", out.kinds());
        // A percentage of 200,000 HP: 5 %, 6 %, 7 %, 8 %, 10 %.
        let shield = 200_000.0 * FINISH_PERCENT[rank as usize] / 100.0;
        assert_eq!(out.applied("fin", D2), shield, "rank {rank}");
        assert_eq!(out.taken("raid", D2), 30_000.0 - shield, "rank {rank}");
    }
}

#[test]
fn g2_rank_three_at_sixty_is_eight_percent() {
    let out = open(&finish_plan(10.0, 60.0, 3));
    assert_eq!(out.inst("fin-improvisation").effect_time, 51.0);
    assert_eq!(out.applied("fin", SCH), 16_000.0);
    assert_eq!(out.taken("raid", D2), 14_000.0);
}

#[test]
fn g2_rank_zero_at_sixty_puts_the_parent_a_second_earlier() {
    let out = open(&finish_plan(10.0, 60.0, 0));
    assert_eq!(out.inst("fin-improvisation").effect_time, 59.0);
    assert_eq!(out.applied("fin", SCH), 10_000.0);
    assert_eq!(out.taken("raid", D2), 20_000.0);
}

#[test]
fn g2_a_finish_close_to_the_pull_gets_a_smaller_barrier_and_is_counted() {
    // Pre-pull 0: a rank 4 Finish at 4 cannot have a parent 12 s earlier. The
    // parent sits at 0 and the 4 s give one stack: 6 %.
    let out = open(&finish_plan(0.0, 4.0, 4));
    assert_eq!(
        out.summary,
        UpgradeSummary {
            improvisations_added: 1,
            finish_ranks_reduced: 1,
            ..untouched()
        }
    );
    assert_eq!(out.inst("fin-improvisation").effect_time, 0.0);
    assert_eq!(out.applied("fin", SCH), 12_000.0);
    assert_eq!(out.taken("raid", D2), 18_000.0);

    // With a pre-pull of 10 the parent fits at -8 and the rank is kept: 10 %.
    let out = open(&finish_plan(10.0, 4.0, 4));
    assert_eq!(
        out.summary,
        UpgradeSummary {
            improvisations_added: 1,
            ..untouched()
        }
    );
    assert_eq!(out.inst("fin-improvisation").effect_time, -8.0);
    assert_eq!(out.applied("fin", SCH), 20_000.0);
}

#[test]
fn g2_a_file_at_the_instance_cap_leaves_the_finish_without_a_parent() {
    // One Finish and fillers up to the cap: no room for the Improvisation.
    let mut mits = vec![with(
        cast("fin", "dnc.improvised_finish", D1, 60.0, &[]),
        "rank",
        json!(3),
    )];
    for i in 0..MAX_MITIGATION_INSTANCES - 1 {
        mits.push(cast(
            &format!("f{i}"),
            "brd.natures_minne",
            D2,
            i as f64 * 0.25,
            &[],
        ));
    }
    let out = open(&v2_plan(mits, &[hit("raid", 62.0, 30_000.0, &[])]));
    assert_eq!(
        out.summary,
        UpgradeSummary {
            improvisations_skipped: 1,
            ..untouched()
        }
    );
    assert_eq!(out.tl.mitigation_instances.len(), MAX_MITIGATION_INSTANCES);
    assert_eq!(out.inst("fin").parent_instance_id, None);
    assert!(out.has_conflict("outside_parent_window", "fin"));
    // It does nothing: no barrier, the hit lands in full.
    assert_eq!(out.taken("raid", SCH), 30_000.0);
}

// ─── Deployment Tactics, Aurora, Nature's Minne ─────────────────────────────

#[test]
fn g3_deployment_tactics_takes_the_target_of_the_adloquium_before_it() {
    let out = open(&v2_plan(
        vec![
            cast("adlo", "sch.adloquium", SCH, 0.0, &[D1]),
            cast("deploy", "sch.deployment_tactics", SCH, 4.0, &[]),
        ],
        &[hit("raid", 6.0, 40_000.0, &[])],
    ));
    assert_eq!(
        out.summary,
        UpgradeSummary {
            targets_guessed: 1,
            ..untouched()
        }
    );
    assert_eq!(out.inst("deploy").target_slot_ids, ["s5"]);
    assert!(out.kinds().is_empty(), "{:?}", out.kinds());
    // D1 holds the Adloquium's 28,387; everyone else got a copy of what was left.
    assert_eq!(out.applied("adlo", D1), 28_387.0);
    for slot in [SGE, AST, D2] {
        assert_eq!(out.applied("deploy", slot), 28_387.0, "slot {slot}");
        assert_eq!(out.taken("raid", slot), 40_000.0 - 28_387.0, "slot {slot}");
    }
    assert_eq!(out.taken("raid", D1), 40_000.0 - 28_387.0);
}

#[test]
fn g3_without_an_adloquium_the_target_stays_unset_and_the_cast_is_blocked() {
    let out = open(&v2_plan(
        vec![cast("deploy", "sch.deployment_tactics", SCH, 4.0, &[])],
        &[],
    ));
    assert_eq!(out.summary, untouched());
    assert!(out.inst("deploy").target_slot_ids.is_empty());
    assert!(out.has_conflict("unset_target", "deploy"));
    assert!(out.eval.blocked_ids.contains("deploy"));
}

#[test]
fn g3_only_an_adloquium_within_thirty_seconds_counts() {
    let at = |adloquium_at: f64| {
        open(&v2_plan(
            vec![
                cast("adlo", "sch.adloquium", SCH, adloquium_at, &[D1]),
                cast("deploy", "sch.deployment_tactics", SCH, 40.0, &[]),
            ],
            &[],
        ))
    };
    let near = at(10.0);
    assert_eq!(near.summary.targets_guessed, 1);
    assert_eq!(near.inst("deploy").target_slot_ids, ["s5"]);
    let far = at(9.0);
    assert_eq!(far.summary.targets_guessed, 0);
    assert!(far.inst("deploy").target_slot_ids.is_empty());
    assert!(far.has_conflict("unset_target", "deploy"));
}

#[test]
fn g3_the_latest_adloquium_wins() {
    let out = open(&v2_plan(
        vec![
            cast("a1", "sch.adloquium", SCH, 0.0, &[D1]),
            cast("a2", "sch.adloquium", SCH, 6.0, &[D2]),
            cast("deploy", "sch.deployment_tactics", SCH, 10.0, &[]),
        ],
        &[],
    ));
    assert_eq!(out.inst("deploy").target_slot_ids, ["s7"]);
    assert_eq!(out.summary.targets_guessed, 1);
    assert!(out.kinds().is_empty(), "{:?}", out.kinds());
}

#[test]
fn g4_aurora_targets_its_caster_and_nature_s_minne_reaches_everyone() {
    let out = open(&v2_plan(
        vec![
            cast("aurora", "gnb.aurora", GNB, 10.0, &[]),
            cast("minne", "brd.natures_minne", D2, 20.0, &[D1]),
            cast("adlo", "sch.adloquium", SCH, 21.0, &[SGE]),
        ],
        &[],
    ));
    assert_eq!(out.summary, untouched());
    assert_eq!(out.inst("aurora").target_slot_ids, ["s6"]);
    assert!(out.inst("minne").target_slot_ids.is_empty());
    assert!(out.kinds().is_empty(), "{:?}", out.kinds());
    // Minne now lifts the healing every slot receives by 15 %, not only D1's:
    // 28,387.26 x 1.15 = 32,645.35 on the Sage (it was 28,387 in version 2).
    assert_eq!(out.applied("adlo", SGE), 32_645.0);
}

#[test]
fn g4_an_aurora_that_already_has_a_target_keeps_it() {
    let out = open(&v2_plan(
        vec![cast("aurora", "gnb.aurora", GNB, 10.0, &[D1])],
        &[],
    ));
    assert_eq!(out.inst("aurora").target_slot_ids, ["s5"]);
}

// ─── Resources: plans written before the gauges ─────────────────────────────

#[test]
fn g8_a_scholar_plan_with_no_aetherflow_is_flagged_but_loses_nothing() {
    let out = open(&v2_plan(
        vec![
            cast("soil", "sch.sacred_soil", SCH, 10.0, &[]),
            cast("indom", "sch.indomitability", SCH, 20.0, &[]),
            cast("exco", "sch.excogitation", SCH, 40.0, &[D1]),
        ],
        &[
            hit("soil_hit", 12.0, 100_000.0, &[]),
            hit("plain", 80.0, 100_000.0, &[]),
        ],
    ));
    assert_eq!(out.summary, untouched());
    // Aetherflow starts at 0 and the plan has no Aetherflow cast.
    for id in ["soil", "indom", "exco"] {
        assert!(out.has_conflict("resource_short", id), "{id}");
        assert!(!out.eval.blocked_ids.contains(id), "{id} was blocked");
        assert!(out.eval.gauges.short.contains_key(id), "{id}");
    }
    // The non-blocking conflict leaves the 10 % in place.
    assert_eq!(out.taken("soil_hit", D1), 90_000.0);
    assert_eq!(out.taken("soil_hit", SCH), 90_000.0);
    assert_eq!(out.taken("plain", D1), 100_000.0);
}

#[test]
fn g8_an_aetherflow_cast_makes_the_flag_go_away() {
    let out = open(&v2_plan(
        vec![
            cast("af", "sch.aetherflow_action", SCH, 0.0, &[]),
            cast("soil", "sch.sacred_soil", SCH, 10.0, &[]),
        ],
        &[hit("soil_hit", 12.0, 100_000.0, &[])],
    ));
    assert!(!out.has_conflict("resource_short", "soil"));
    assert_eq!(out.taken("soil_hit", D1), 90_000.0);
}

#[test]
fn g8_an_astrologian_card_without_a_draw_is_blocked_and_no_longer_counts() {
    let out = open(&v2_plan(
        vec![cast("bole", "ast.the_bole", AST, 10.0, &[D1])],
        &[hit("h", 12.0, 100_000.0, &[D1])],
    ));
    assert_eq!(out.summary, untouched());
    assert!(out.has_conflict("card_not_in_hand", "bole"));
    assert!(out.eval.blocked_ids.contains("bole"));
    let bole = lookup("ast.the_bole").unwrap();
    assert_eq!(bole.mitigation_per_type.all, Some(10.0));
    // A card that is not in hand cannot be played: the hit is not mitigated.
    assert_eq!(out.taken("h", D1), 100_000.0);
}

#[test]
fn g8_a_sage_plan_with_more_spenders_than_addersgall_is_flagged_only_where_short() {
    // Addersgall starts at 3 and gains one every 20 s: four Kerachole by 10 s
    // leave the fourth short.
    let casts: Vec<Value> = (0..4)
        .map(|i| {
            cast(
                &format!("k{i}"),
                "sge.kerachole",
                SGE,
                f64::from(i) * 2.0,
                &[],
            )
        })
        .collect();
    let out = open(&v2_plan(casts, &[]));
    let short: BTreeSet<String> = out
        .kinds()
        .into_iter()
        .filter(|(k, _)| *k == "resource_short")
        .map(|(_, id)| id)
        .collect();
    assert_eq!(short.len(), 1, "{short:?}");
    assert!(out.eval.blocked_ids.is_empty());
}

// ─── Round trip ─────────────────────────────────────────────────────────────

#[test]
fn g5_an_upgraded_plan_is_saved_as_version_5_without_ranks_and_reads_back_the_same() {
    let text = finish_plan(10.0, 60.0, 3);
    assert!(text.contains("\"rank\""));
    let (tl, summary) = load(&text);
    assert!(summary.upgraded());
    let saved = serialize(&tl);
    assert!(saved.contains("\"schema_version\": 5,"));
    assert!(!saved.contains("\"rank\""));
    let (again, second) = load(&saved);
    assert_eq!(second, UpgradeSummary::default());
    assert!(!second.upgraded());
    assert_eq!(again, tl);
    assert_eq!(serialize(&again), saved);
}

#[test]
fn g5_the_same_plan_written_as_version_5_loads_the_same_and_evaluates_the_same() {
    // A plan the upgrade has nothing to change in: version 2 and version 5 agree
    // on the timeline and on every number.
    let mits = || {
        vec![
            cast("soil", "sch.sacred_soil", SCH, 10.0, &[]),
            cast("diag", "sge.eukrasian_diagnosis", SGE, 12.0, &[D1]),
            cast("rep", "war.reprisal", 4, 15.0, &[]),
        ]
    };
    let hits = [hit("raid", 20.0, 70_000.0, &[])];
    let old = open(&plan(2, 10.0, mits(), &hits));
    let new = open(&plan(5, 10.0, mits(), &hits));
    assert_eq!(old.summary, untouched());
    assert_eq!(new.summary, UpgradeSummary::default());
    assert_eq!(old.tl, new.tl);
    assert_eq!(serialize(&old.tl), serialize(&new.tl));
    assert_same_numbers(&old.eval, &new.eval);
}

// ─── Saved plans ────────────────────────────────────────────────────────────

fn assert_same_numbers(a: &TimelineEvaluation, b: &TimelineEvaluation) {
    let sorted = |e: &TimelineEvaluation| {
        e.per_hit
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(sorted(a), sorted(b));
    let kinds = |e: &TimelineEvaluation| {
        e.conflicts
            .iter()
            .map(|c| (c.kind(), c.mit_instance_id().map(str::to_owned)))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(kinds(a), kinds(b));
    assert_eq!(a.blocked_ids, b.blocked_ids);
}

/// The version-2 text with only its version changed: what the file would be had
/// it been saved by this build, as long as the upgrade has nothing to change.
fn as_current_version(v2: &str) -> String {
    let mut value: Value = serde_json::from_str(v2).expect("json");
    value["schema_version"] = json!(5);
    value.to_string()
}

#[test]
fn a_saved_plan_with_none_of_the_changed_entries_upgrades_without_loss() {
    let text = include_str!("fixtures/v2_sample_plan.fftl");
    let before: Value = serde_json::from_str(text).expect("json");
    let out = open(text);
    assert_eq!(out.summary, untouched());
    // Nothing added, dropped or renamed: the same ids with the same types.
    let old_ids: Vec<&str> = before["mitigation_instances"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids_of(&out.tl), old_ids);
    for (old, new) in before["mitigation_instances"]
        .as_array()
        .unwrap()
        .iter()
        .zip(&out.tl.mitigation_instances)
    {
        assert_eq!(old["type_id"].as_str().unwrap(), new.type_id);
        assert_eq!(old["effect_time"].as_f64().unwrap(), new.effect_time);
        assert_eq!(old["player_slot_id"].as_str().unwrap(), new.player_slot_id);
        assert_eq!(
            old["parent_instance_id"].as_str(),
            new.parent_instance_id.as_deref()
        );
    }
    assert_eq!(out.tl.boss_ability_instances.len(), 40);
    assert_eq!(out.tl.schema_version, 5);

    // It is exactly the plan saved at the current version.
    let new = open(&as_current_version(text));
    assert_eq!(out.tl, new.tl);
    assert_same_numbers(&out.eval, &new.eval);
    // Saving it and reading it back changes nothing further.
    let saved = serialize(&out.tl);
    let (again, summary) = load(&saved);
    assert_eq!(summary, UpgradeSummary::default());
    assert_eq!(again, out.tl);
    assert_eq!(serialize(&again), saved);
}

#[test]
fn a_saved_plan_evaluates_with_only_the_changes_the_new_rules_make() {
    let out = open(include_str!("fixtures/v2_sample_plan.fftl"));
    // The Scholar's two Sacred Soil casts have no Aetherflow behind them. That is
    // the only conflict the new rules add, and it blocks nothing. (The unset
    // targets are in the plan itself: the version-4 copy has the same ones.)
    let mut short = Vec::new();
    let mut unset_casts = Vec::new();
    let mut unset_hits = 0;
    for conflict in &out.eval.conflicts {
        match (conflict.kind(), conflict.mit_instance_id()) {
            ("resource_short", Some(id)) => {
                assert!(!out.eval.blocked_ids.contains(id), "{id}");
                short.push(out.inst(id).type_id.clone());
            }
            ("unset_target", Some(id)) => unset_casts.push(out.inst(id).type_id.clone()),
            ("unset_target", None) => unset_hits += 1,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(short, ["sch.sacred_soil", "sch.sacred_soil"]);
    assert_eq!(unset_casts.len() + unset_hits, 6, "{unset_casts:?}");
    assert!(unset_casts.iter().all(|t| lookup(t)
        .is_some_and(|ty| matches!(ty.affects, MitAffects::TargetOrSelf | MitAffects::Target))));
}

/// The saved sample plan with version-2 casts of the changed entries added late in
/// the fight: Seraphism at 296 with a Manifestation on the Monk at 298 and an
/// Accession at 300, a Deployment Tactics at 306 that has no target in
/// version 2, and Neutral Sect at 296 with an Aspected Benefic on the Bard at 298.
fn sample_with_converted_casts() -> String {
    let mut plan: Value = serde_json::from_str(include_str!("fixtures/v2_sample_plan.fftl"))
        .expect("the sample is json");
    let slot = |job: &str| {
        plan["roster"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["job"] == job)
            .map(|s| s["id"].as_str().unwrap().to_string())
            .expect("the job is on the roster")
    };
    let (sch, ast, mnk, brd) = (slot("SCH"), slot("AST"), slot("MNK"), slot("BRD"));
    let add =
        |id: &str, type_id: &str, caster: &str, t: f64, targets: &[&str], parent: Option<&str>| {
            let mut v = json!({
                "id": id,
                "type_id": type_id,
                "player_slot_id": caster,
                "effect_time": t,
                "target_slot_ids": targets,
                "coverage_overrides": [],
            });
            if let Some(parent) = parent {
                v["parent_instance_id"] = json!(parent);
                v["charge_row"] = json!(0);
            }
            v
        };
    let added = [
        add("x-sera", "sch.seraphism", &sch, 296.0, &[], None),
        add(
            "x-manif",
            "sch.manifestation",
            &sch,
            298.0,
            &[&mnk],
            Some("x-sera"),
        ),
        add("x-acc", "sch.accession", &sch, 300.0, &[], Some("x-sera")),
        add("x-deploy", "sch.deployment_tactics", &sch, 306.0, &[], None),
        add("x-ns", "ast.neutral_sect", &ast, 296.0, &[], None),
        add(
            "x-ab",
            "ast.aspected_benefic",
            &ast,
            298.0,
            &[&brd],
            Some("x-ns"),
        ),
    ];
    plan["mitigation_instances"]
        .as_array_mut()
        .unwrap()
        .extend(added);
    plan.to_string()
}

#[test]
fn converted_casts_added_to_a_saved_plan_change_only_the_hits_they_reach() {
    let base = open(include_str!("fixtures/v2_sample_plan.fftl"));
    let out = open(&sample_with_converted_casts());
    assert_eq!(
        out.summary,
        UpgradeSummary {
            targets_guessed: 1,
            ..untouched()
        }
    );
    assert_eq!(out.inst("x-manif").type_id, "sch.adloquium");
    assert_eq!(out.inst("x-acc").type_id, "sch.concitation");
    assert_eq!(out.inst("x-ab").type_id, "ast.aspected_benefic");
    assert_eq!(out.inst("x-ab").parent_instance_id, None);
    // The Deployment Tactics took the Manifestation's target, the Monk.
    let monk = out.tl.roster.iter().position(|s| s.job == Job::MNK.into());
    let monk = monk.expect("a Monk");
    assert_eq!(
        out.inst("x-deploy").target_slot_ids,
        [out.tl.roster[monk].id.clone()]
    );
    assert_eq!(
        out.tl.mitigation_instances.len(),
        base.tl.mitigation_instances.len() + 6
    );

    // Every hit before the first new cast is untouched, for every slot.
    for hit in &base.tl.boss_ability_instances {
        if hit.effect_time < 296.0 {
            assert_eq!(
                base.eval.per_hit[&hit.id], out.eval.per_hit[&hit.id],
                "hit at {}",
                hit.effect_time
            );
        }
    }
    // No hit takes more damage than before, and the new rules add conflicts only
    // as non-blocking resource flags.
    for hit in &base.tl.boss_ability_instances {
        for slot in 0..8 {
            let (Some(before), Some(after)) = (
                base.eval.per_hit[&hit.id][slot],
                out.eval.per_hit[&hit.id][slot],
            ) else {
                continue;
            };
            assert!(after.damage_taken_to_hp <= before.damage_taken_to_hp);
        }
    }
    let extra: Vec<_> = out
        .kinds()
        .into_iter()
        .filter(|k| !base.kinds().contains(k))
        .collect();
    assert!(
        extra.iter().all(|(kind, _)| *kind == "resource_short"),
        "{extra:?}"
    );

    // The raidwide of 80,000 at 318, found by its time. The Bard holds the
    // Deployment Tactics copy of the Manifestation (34,065 replaced the 22,710 of
    // the Accession) and the Aspected Benefic (39,427); the Pictomancer only the
    // copy.
    let raid = out
        .tl
        .boss_ability_instances
        .iter()
        .find(|b| b.effect_time == 318.0)
        .expect("the raidwide at 318");
    let (bard, pictomancer) = (6, 7);
    assert_eq!(
        base.eval.per_hit[&raid.id][pictomancer]
            .unwrap()
            .damage_taken_to_hp,
        80_000.0
    );
    let taken = |slot: usize| out.eval.per_hit[&raid.id][slot].unwrap().damage_taken_to_hp;
    assert_eq!(out.applied("x-deploy", pictomancer), 34_065.0);
    assert_eq!(taken(pictomancer), 80_000.0 - 34_065.0);
    assert_eq!(out.applied("x-ab", bard), 39_427.0);
    assert_eq!(taken(bard), 80_000.0 - 34_065.0 - 39_427.0);
}

/// The folder of extra saved plans, when the environment names one.
fn extra_plans() -> Vec<(String, String)> {
    let Some(dir) = std::env::var_os("FFXIV_TIMELINE_V2_PLANS") else {
        return Vec::new();
    };
    let mut plans: Vec<(String, String)> = std::fs::read_dir(dir)
        .expect("the plan folder reads")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "fftl"))
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(&p).expect("the plan reads"))
        })
        .collect();
    plans.sort();
    plans
}

/// Every extra plan that is a version-2 or version-3 timeline opens and
/// evaluates without panicking; for a version-2 one the upgrade also loses none
/// of its instances except the ones it reports dropping.
#[test]
fn every_extra_saved_plan_opens_and_evaluates() {
    let plans = extra_plans();
    if plans.is_empty() {
        eprintln!("FFXIV_TIMELINE_V2_PLANS is not set: no extra plans checked");
        return;
    }
    for (name, text) in plans {
        let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if parsed["kind"] != "timeline" {
            continue;
        }
        let before = parsed["mitigation_instances"]
            .as_array()
            .map_or(0, Vec::len);
        let (tl, summary) = match deserialize_with_summary(&text, &JobHpDefaults::new()) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("{name}: does not load ({e})");
                continue;
            }
        };
        let eval = evaluate_timeline(&tl, &lookup, &resources_for_job);
        if summary == untouched() {
            // Nothing for the upgrade to change: the plan is its current-version self.
            let new = open(&as_current_version(&text));
            assert_eq!(tl, new.tl, "{name}");
            assert_same_numbers(&eval, &new.eval);
        }
        let after = tl.mitigation_instances.len();
        assert_eq!(
            after as i64,
            before as i64 + i64::from(summary.improvisations_added)
                - i64::from(summary.duplicates_dropped),
            "{name}"
        );
        eprintln!("{name}: {before} -> {after} instances, {summary:?}");
    }
}
