//! Timed benchmarks of the core entry points the app calls on every edit, mouse
//! move or frame, over deterministic stress fixtures.
//!
//! ```text
//! cargo bench -p ffxiv-timeline-core --bench core_bench            # every group
//! cargo bench -p ffxiv-timeline-core --bench core_bench -- eval    # name filter
//! ```
//!
//! Every group prints its median and minimum time per call plus a checksum of the
//! result (an order-independent FNV hash of the outputs), so a before/after run can
//! prove the optimised code returns identical values.

use std::collections::HashMap;
use std::hint::black_box;
use std::time::Instant;

use ffxiv_timeline_core::data::mit_library::{
    get_gated_children_of, get_mit_by_id, get_mits_for_job, statuses,
};
use ffxiv_timeline_core::data::resources::resources_for_job;
use ffxiv_timeline_core::domain::boss_ability_name::AliasDisplay;
use ffxiv_timeline_core::domain::cast_resolution::CastResolution;
use ffxiv_timeline_core::domain::conflicts::detect_conflicts;
use ffxiv_timeline_core::domain::damage::{
    aggregate_damage_by_time, compute_damage_timeline, MitInstanceState,
};
use ffxiv_timeline_core::domain::evaluate_timeline::{
    compute_gating_states, evaluate_timeline, ResolvedMits, TimelineEvaluation,
};
use ffxiv_timeline_core::domain::job_hp::JobHpDefaults;
use ffxiv_timeline_core::domain::mit_windows::precompute_mit_windows;
use ffxiv_timeline_core::domain::placement::{bar_drag_range, first_legal_row, BarDragRangeArgs};
use ffxiv_timeline_core::domain::types::{
    Barrier, BarrierStatus, BossAbilityInstance, BossAbilityType, DamageType, DeathTrigger,
    FormBarrier, FormRule, HitCounter, Job, MitAffects, MitForm, MitigationInstance,
    MitigationType, Phase, PlayerSlot, Prime, PrimeEffect, RemovesPools, SpreadsPool,
    TargetPattern, TimelineFile, MAX_BOSS_ABILITY_INSTANCES, MAX_BOSS_ABILITY_TYPES,
    MAX_MITIGATION_INSTANCES, MAX_PHASES,
};
use ffxiv_timeline_core::logic::damage_chip::player_damage_marks;
use ffxiv_timeline_core::logic::{boss_lane, mit_sub_lane, simple_grid};
use ffxiv_timeline_core::persistence::serialize::{deserialize, new_timeline, serialize};
use ffxiv_timeline_core::state::evaluation::EvaluationCache;
use ffxiv_timeline_core::state::history::History;
use ffxiv_timeline_core::state::timeline_store::{
    BossInstancePatch, MitInstanceInput, MitInstancePatch, TimelineStore,
};

// ─── Deterministic fixtures ─────────────────────────────────────────────────

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    /// A deterministic uuid-shaped id (same length as the app's `new_id`).
    fn id(&mut self) -> String {
        let (a, b) = (self.next(), self.next());
        format!(
            "{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
            (a >> 32) as u32,
            (a >> 16) as u16,
            a as u16 & 0xfff,
            (b >> 52) as u16 & 0xfff,
            b & 0xffff_ffff_ffff
        )
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

const JOBS: [Job; 8] = [
    Job::PLD,
    Job::WAR,
    Job::WHM,
    Job::SCH,
    Job::AST,
    Job::SGE,
    Job::BRD,
    Job::PCT,
];

/// Size of a generated fixture.
struct Shape {
    fight_sec: f64,
    n_types: usize,
    n_hits: usize,
    n_mits: usize,
    n_phases: usize,
    /// Also places gated types, orphans and target-less target mits.
    chaos: bool,
}

/// A valid document with `n_types` boss types, `n_hits` boss instances, `n_mits`
/// mitigation instances over the eight slots, `n_phases` phases.
fn build_fixture(seed: u64, jobs: [Job; 8], shape: Shape) -> TimelineFile {
    let Shape {
        fight_sec,
        n_types,
        n_hits,
        n_mits,
        n_phases,
        chaos,
    } = shape;
    let mut rng = Rng(seed);
    let mut tl = new_timeline("stress");
    tl.metadata.fight_duration_sec = fight_sec;
    // Fixed stamps keep the serialized text (and its checksum) reproducible.
    tl.metadata.created_at = "2026-01-01T00:00:00.000Z".to_string();
    tl.metadata.updated_at = tl.metadata.created_at.clone();
    for (i, job) in jobs.iter().enumerate() {
        tl.roster[i] = PlayerSlot {
            hp: Some(90_000.0 + 5_000.0 * i as f64),
            ..PlayerSlot::new(rng.id(), *job)
        };
    }
    let slot_ids: Vec<String> = tl.roster.iter().map(|s| s.id.clone()).collect();

    for i in 0..n_types {
        let (pattern, dt) = match rng.below(10) {
            0..=5 => (TargetPattern::Raidwide, DamageType::Magical),
            6 => (TargetPattern::Raidwide, DamageType::Physical),
            7 => (TargetPattern::Targeted, DamageType::Physical),
            8 => (TargetPattern::Targeted, DamageType::Magical),
            _ => (TargetPattern::Stack, DamageType::Magical),
        };
        tl.boss_ability_types.push(BossAbilityType {
            id: rng.id(),
            name: format!("Boss Ability Number {i}"),
            base_damage: 20_000.0 + rng.unit() * 140_000.0,
            damage_type: if rng.below(12) == 0 {
                DamageType::Unaspected
            } else {
                dt
            },
            target_pattern: pattern,
            boss_targetable: rng.below(10) != 0,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        });
    }
    for _ in 0..n_hits {
        let ty = &tl.boss_ability_types[rng.below(n_types)];
        let targets = match ty.target_pattern {
            TargetPattern::Raidwide => Vec::new(),
            TargetPattern::Targeted => vec![slot_ids[rng.below(2)].clone()],
            TargetPattern::Stack => {
                let a = rng.below(8);
                vec![
                    slot_ids[a].clone(),
                    slot_ids[(a + 1 + rng.below(7)) % 8].clone(),
                ]
            }
        };
        let no_full_heal = if rng.below(10) == 0 {
            vec![slot_ids[rng.below(8)].clone()]
        } else {
            Vec::new()
        };
        // Half-second grid so several hits share a second.
        let t = (rng.unit() * fight_sec * 2.0).floor() / 2.0;
        tl.boss_ability_instances.push(BossAbilityInstance {
            id: rng.id(),
            type_id: ty.id.clone(),
            effect_time: t,
            target_slot_ids: targets,
            no_full_heal_slot_ids: no_full_heal,
            observed_damage: Vec::new(),
            overrides: Default::default(),
            label: None,
            series: None,
        });
    }
    let by_job: Vec<Vec<&'static MitigationType>> = jobs
        .iter()
        .map(|j| {
            get_mits_for_job(*j)
                .into_iter()
                .filter(|m| chaos || m.gated_by.is_none())
                .collect()
        })
        .collect();
    let mut seen: std::collections::HashSet<(usize, String, u64)> = Default::default();
    while tl.mitigation_instances.len() < n_mits {
        let slot = rng.below(8);
        // Chaos mode also places some types on a slot of another job (orphans).
        let types = if chaos && rng.below(20) == 0 {
            &by_job[rng.below(8)]
        } else {
            &by_job[slot]
        };
        let ty = types[rng.below(types.len())];
        let t = (rng.unit() * fight_sec).floor();
        if !seen.insert((slot, ty.id.clone(), t.to_bits())) {
            continue;
        }
        let targets = match ty.affects {
            MitAffects::Target | MitAffects::TargetOrSelf if !(chaos && rng.below(10) == 0) => {
                vec![slot_ids[rng.below(8)].clone()]
            }
            _ => Vec::new(),
        };
        let held = ty
            .min_duration_seconds
            .map(|min| min + (ty.duration_seconds - min) * rng.unit().floor());
        tl.mitigation_instances.push(MitigationInstance {
            id: rng.id(),
            type_id: ty.id.clone(),
            player_slot_id: slot_ids[slot].clone(),
            effect_time: t,
            target_slot_ids: targets,
            charge_row: Some(0.0),
            coverage_overrides: Vec::new(),
            parent_instance_id: None,
            held_duration_seconds: held,
            end_after_seconds: None,
            only_slot_ids: None,
            crit: false,
            amount: None,
        });
    }
    for i in 0..n_phases {
        tl.phases.push(Phase {
            id: rng.id(),
            start_time: (fight_sec / n_phases as f64 * i as f64).floor(),
            name: format!("Phase {}", i + 1),
            kind: Default::default(),
        });
    }
    tl
}

fn stress_full() -> TimelineFile {
    build_fixture(
        0x5eed_0001,
        JOBS,
        Shape {
            fight_sec: 1800.0,
            n_types: MAX_BOSS_ABILITY_TYPES,
            n_hits: MAX_BOSS_ABILITY_INSTANCES,
            n_mits: MAX_MITIGATION_INSTANCES,
            n_phases: MAX_PHASES,
            chaos: false,
        },
    )
}

/// What a real 10 minute plan looks like (about the size of the sample fixture).
fn typical() -> TimelineFile {
    build_fixture(
        0x5eed_0002,
        JOBS,
        Shape {
            fight_sec: 600.0,
            n_types: 15,
            n_hits: 40,
            n_mits: 60,
            n_phases: 3,
            chaos: false,
        },
    )
}

/// Mid-size: a long fight, busy but under the caps.
fn heavy() -> TimelineFile {
    build_fixture(
        0x5eed_0003,
        JOBS,
        Shape {
            fight_sec: 900.0,
            n_types: 60,
            n_hits: 300,
            n_mits: 500,
            n_phases: 10,
            chaos: false,
        },
    )
}

fn load_fixture(path: &str) -> Option<TimelineFile> {
    let text = std::fs::read_to_string(path).ok()?;
    deserialize(&text, &JobHpDefaults::new()).ok()
}

// ─── Hashing of results ─────────────────────────────────────────────────────

struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, b: &[u8]) {
        for &x in b {
            self.0 ^= u64::from(x);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
        self.bytes(&[0xff]);
    }
    fn f(&mut self, x: f64) {
        self.bytes(&x.to_bits().to_le_bytes());
    }
}

fn hash_results(
    h: &mut Fnv,
    r: &[Option<ffxiv_timeline_core::domain::damage::PerPlayerHitResult>; 8],
) {
    for slot in r {
        match slot {
            None => h.bytes(&[0]),
            Some(p) => {
                h.bytes(&[1]);
                h.f(p.damage_taken_to_hp);
                h.f(p.hp_after);
                h.f(p.hp_before);
                h.f(p.active_shields_after);
                h.f(p.max_hp);
                // Only where a death trigger changed the verdict, so results
                // without one hash as they always did.
                if p.lethal != (p.damage_taken_to_hp >= p.hp_before) {
                    h.bytes(&[u8::from(p.lethal)]);
                }
            }
        }
    }
}

fn hash_states(h: &mut Fnv, m: &HashMap<String, MitInstanceState>) {
    let mut keys: Vec<&String> = m.keys().collect();
    keys.sort();
    for k in keys {
        h.str(k);
        let st = &m[k];
        for v in [st.absorbed_at, st.dispelled_at] {
            h.bytes(&[u8::from(v.is_some())]);
            h.f(v.unwrap_or(0.0));
        }
        h.str(st.consumed_from_instance_id.as_deref().unwrap_or(""));
        h.bytes(&[
            st.conditional_bonus_applied.map_or(2, u8::from),
            st.dispel_bonus_applied.map_or(2, u8::from),
        ]);
        for b in &st.pools {
            h.bytes(&(b.slot_index as u64).to_le_bytes());
            h.str(&b.status_key);
            h.f(b.applied_hp);
            h.f(b.heal_multiplier);
            h.f(b.applied_at);
            h.f(b.ended_at);
            h.bytes(&[b.end as u8, b.stacks_left]);
            h.str(b.ended_by.as_deref().unwrap_or(""));
            for t in &b.breaks {
                h.f(*t);
            }
        }
        // Hashed only when set, so states without them hash as they always did.
        if let Some(n) = st.pool_action_count {
            h.bytes(&n.to_le_bytes());
        }
        for t in st.counter_hits.iter().chain(&st.counter_ended_at) {
            h.f(*t);
        }
        if let Some(t) = st.death_triggered_at {
            h.f(t);
        }
    }
}

fn hash_eval(e: &TimelineEvaluation) -> u64 {
    let mut h = Fnv::new();
    hash_states(&mut h, &e.gating_states);
    hash_states(&mut h, &e.per_instance);
    for c in &e.conflicts {
        h.str(&format!("{c:?}"));
    }
    let mut ids: Vec<&String> = e.conflicted_ids.iter().collect();
    ids.sort();
    for id in ids {
        h.str(id);
    }
    let mut keys: Vec<&String> = e.per_hit.keys().collect();
    keys.sort();
    for k in keys {
        h.str(k);
        hash_results(&mut h, &e.per_hit[k]);
    }
    for (t, r) in e.damage_by_time.iter() {
        h.f(t);
        hash_results(&mut h, r);
    }
    h.0
}

// ─── Harness ────────────────────────────────────────────────────────────────

struct Bench {
    filter: Option<String>,
}

impl Bench {
    /// Runs `f` for about `budget_ms` (at least 3 calls) and prints median / min.
    /// `f` returns a checksum of what it computed.
    fn run(&self, name: &str, mut f: impl FnMut() -> u64) {
        if let Some(filter) = &self.filter {
            if !name.contains(filter.as_str()) {
                return;
            }
        }
        let first_start = Instant::now();
        let sum = black_box(f());
        let first = first_start.elapsed();
        let mut times = vec![first];
        let budget = std::time::Duration::from_millis(1500);
        let started = Instant::now();
        while times.len() < 3 || (started.elapsed() < budget && times.len() < 2000) {
            let s = Instant::now();
            black_box(f());
            times.push(s.elapsed());
        }
        times.sort();
        let median = times[times.len() / 2];
        println!(
            "{name:<46} median {:>12.3} us   min {:>12.3} us   n={:<5} sum={sum:016x}",
            median.as_secs_f64() * 1e6,
            times[0].as_secs_f64() * 1e6,
            times.len(),
        );
    }
}

fn lookup(id: &str) -> Option<&'static MitigationType> {
    get_mit_by_id(id)
}

fn bench_fixture(b: &Bench, label: &str, tl: &TimelineFile) {
    let lk: &dyn Fn(&str) -> Option<&'static MitigationType> = &lookup;

    b.run(&format!("eval/{label}/evaluate_timeline"), || {
        hash_eval(&evaluate_timeline(tl, lk, &resources_for_job))
    });
    b.run(&format!("eval/{label}/gating_pass"), || {
        let s = compute_gating_states(
            &tl.mitigation_instances,
            &tl.boss_ability_instances,
            &tl.boss_ability_types,
            &tl.roster,
            lk,
        );
        let mut h = Fnv::new();
        hash_states(&mut h, &s);
        h.0
    });
    let gating = compute_gating_states(
        &tl.mitigation_instances,
        &tl.boss_ability_instances,
        &tl.boss_ability_types,
        &tl.roster,
        lk,
    );
    b.run(&format!("eval/{label}/detect_conflicts"), || {
        let c = detect_conflicts(
            &tl.mitigation_instances,
            lk,
            &tl.roster,
            &tl.boss_ability_instances,
            &tl.boss_ability_types,
            &gating,
        );
        let mut h = Fnv::new();
        for x in &c {
            h.str(&format!("{x:?}"));
        }
        h.0
    });
    b.run(&format!("eval/{label}/clone_all_mits"), || {
        let v: Vec<MitigationInstance> = tl.mitigation_instances.to_vec();
        v.len() as u64
    });
    {
        use ffxiv_timeline_core::domain::mit_windows::{
            compute_conditional_satisfaction, compute_dispelled_ends, compute_effective_ends,
        };
        let de = compute_dispelled_ends(&tl.mitigation_instances, lk);
        b.run(&format!("eval/{label}/  windows: dispelled_ends"), || {
            compute_dispelled_ends(&tl.mitigation_instances, lk)
                .instance_ends
                .len() as u64
        });
        b.run(&format!("eval/{label}/  windows: effective_ends"), || {
            compute_effective_ends(&tl.mitigation_instances, lk, &tl.roster, &de.instance_ends)
                .len() as u64
        });
        b.run(&format!("eval/{label}/  windows: conditional"), || {
            compute_conditional_satisfaction(&tl.mitigation_instances, lk, &de.instance_ends).len()
                as u64
        });
    }
    b.run(&format!("eval/{label}/precompute_mit_windows"), || {
        let w = precompute_mit_windows(
            &tl.mitigation_instances,
            lk,
            &tl.roster,
            &CastResolution::default(),
        );
        let mut h = Fnv::new();
        let mut k: Vec<_> = w.effective_ends.iter().collect();
        k.sort_by(|a, b| a.0.cmp(b.0));
        for (id, m) in k {
            h.str(id);
            let mut kk: Vec<_> = m.iter().collect();
            kk.sort_by(|a, b| a.0.cmp(b.0));
            for (r, t) in kk {
                h.str(r);
                h.f(*t);
            }
        }
        h.0
    });
    b.run(&format!("eval/{label}/damage_walk"), || {
        let mut states = HashMap::new();
        let per_hit = compute_damage_timeline(
            &tl.boss_ability_instances,
            &tl.boss_ability_types,
            &tl.mitigation_instances,
            lk,
            &tl.roster,
            Some(&mut states),
        );
        let mut h = Fnv::new();
        let mut keys: Vec<&String> = per_hit.keys().collect();
        keys.sort();
        for k in keys {
            h.str(k);
            hash_results(&mut h, &per_hit[k]);
        }
        hash_states(&mut h, &states);
        h.0
    });
    let per_hit = compute_damage_timeline(
        &tl.boss_ability_instances,
        &tl.boss_ability_types,
        &tl.mitigation_instances,
        lk,
        &tl.roster,
        None,
    );
    b.run(&format!("eval/{label}/aggregate_damage_by_time"), || {
        let d = aggregate_damage_by_time(&tl.boss_ability_instances, &per_hit, &tl.roster);
        let mut h = Fnv::new();
        for (t, r) in d.iter() {
            h.f(t);
            hash_results(&mut h, r);
        }
        h.0
    });
}

fn busiest_lane(tl: &TimelineFile) -> (String, String, Vec<MitigationInstance>) {
    let mut counts: HashMap<(&str, &str), usize> = HashMap::new();
    for m in &tl.mitigation_instances {
        *counts
            .entry((m.player_slot_id.as_str(), m.type_id.as_str()))
            .or_default() += 1;
    }
    let ((slot, ty), _) = counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)))
        .expect("fixture has mits");
    let lane: Vec<MitigationInstance> = tl
        .mitigation_instances
        .iter()
        .filter(|m| m.player_slot_id == slot && m.type_id == ty)
        .cloned()
        .collect();
    (slot.to_string(), ty.to_string(), lane)
}

fn bench_placement(b: &Bench, label: &str, tl: &TimelineFile) {
    let eval = evaluate_timeline(tl, &lookup, &resources_for_job);
    let (slot, ty_id, lane) = busiest_lane(tl);
    let ty = get_mit_by_id(&ty_id).expect("type");
    let lane_len = lane.len();

    b.run(
        &format!("placement/{label}/resolve_placement (lane {lane_len})"),
        || {
            let p = mit_sub_lane::resolve_placement(
                ty,
                &slot,
                &lane,
                &tl.mitigation_instances,
                &eval.per_instance,
            );
            let mut h = Fnv::new();
            h.f(p.footprint_sec);
            for row in &p.row_blockers {
                for bi in row {
                    h.f(bi.start_sec);
                    h.f(bi.end_sec);
                }
            }
            for w in &p.partner_windows {
                h.f(w.start_sec);
                h.f(w.end_sec);
            }
            h.0
        },
    );
    let placement = mit_sub_lane::resolve_placement(
        ty,
        &slot,
        &lane,
        &tl.mitigation_instances,
        &eval.per_instance,
    );
    b.run(&format!("placement/{label}/first_legal_row x600"), || {
        let mut h = Fnv::new();
        for s in 0..600 {
            h.bytes(&[first_legal_row(&placement, f64::from(s) * 3.0).map_or(255, |r| r as u8)]);
        }
        h.0
    });

    // bar_drag_range for every bar of the lane (what a drag start / move needs).
    let partners = ffxiv_timeline_core::data::mit_library::get_shared_recast_partners(ty);
    let partner_instances: Vec<MitigationInstance> = tl
        .mitigation_instances
        .iter()
        .filter(|m| m.player_slot_id == slot && partners.iter().any(|p| p.id == m.type_id))
        .cloned()
        .collect();
    b.run(
        &format!("placement/{label}/bar_drag_range x{lane_len}"),
        || {
            let mut h = Fnv::new();
            for inst in &lane {
                let r = bar_drag_range(&BarDragRangeArgs {
                    instance: inst,
                    ty,
                    row_siblings: &lane,
                    partner_instances: &partner_instances,
                    child_instances: &[],
                    fight_duration_sec: tl.metadata.fight_duration_sec,
                    min_sec: None,
                    all_mits: &tl.mitigation_instances,
                    lookup_mit_type: &lookup,
                    mit_states: &eval.per_instance,
                });
                h.f(r.min_sec);
                h.f(r.max_sec);
            }
            h.0
        },
    );

    // Effective cooldown / footprint of every bar in the document (what painting
    // all bars of a frame needs).
    b.run(
        &format!("placement/{label}/effective_cooldown (all bars)"),
        || {
            let mut h = Fnv::new();
            for m in &tl.mitigation_instances {
                if let Some(t) = get_mit_by_id(&m.type_id) {
                    h.f(
                        ffxiv_timeline_core::domain::damage::effective_cooldown_seconds(
                            m,
                            t,
                            &tl.mitigation_instances,
                            &lookup,
                            &eval.per_instance,
                        ),
                    );
                }
            }
            h.0
        },
    );
}

fn bench_logic(b: &Bench, label: &str, tl: &TimelineFile) {
    let eval = evaluate_timeline(tl, &lookup, &resources_for_job);
    b.run(
        &format!("logic/{label}/player_damage_marks x8 slots"),
        || {
            let mut h = Fnv::new();
            for (i, slot) in tl.roster.iter().enumerate() {
                for m in player_damage_marks(
                    &eval.damage_by_time,
                    i,
                    &tl.boss_ability_instances,
                    Some(&slot.id),
                ) {
                    h.str(&m.id);
                    h.f(m.damage);
                    h.f(m.hp_before);
                    h.bytes(&[u8::from(m.lethal), u8::from(m.no_full_heal)]);
                }
            }
            h.0
        },
    );
    let types = &tl.boss_ability_types;
    let insts = &tl.boss_ability_instances;
    b.run(&format!("logic/{label}/pack_boss_labels"), || {
        let prefixes = boss_lane::phase_prefix_by_id(insts, &tl.phases);
        let r = boss_lane::pack_boss_labels(
            insts,
            types,
            &prefixes,
            20.0,
            0.0,
            36_000.0,
            AliasDisplay::default(),
        );
        let mut h = Fnv::new();
        h.bytes(&(r.row_count as u64).to_le_bytes());
        let mut keys: Vec<_> = r.row_by_instance_id.iter().collect();
        keys.sort();
        for (k, v) in keys {
            h.str(k);
            h.bytes(&(*v as u64).to_le_bytes());
        }
        h.0
    });
    let sorted = simple_grid::sort_rows(insts);
    let hit_times: Vec<f64> = sorted.iter().map(|&i| insts[i].effect_time).collect();
    let slots: Vec<&PlayerSlot> = tl.roster.iter().collect();
    b.run(
        &format!("logic/{label}/simple_grid::build_chip_layout"),
        || {
            let l = simple_grid::build_chip_layout(
                &slots,
                &tl.mitigation_instances,
                &hit_times,
                &ResolvedMits::default(),
            );
            let mut h = Fnv::new();
            let mut cols: Vec<_> = l.column_by_id.iter().collect();
            cols.sort();
            for (k, v) in cols {
                h.str(k);
                h.bytes(&(*v as u64).to_le_bytes());
            }
            let mut n = 0u64;
            for s in &tl.roster {
                for row in 0..hit_times.len() {
                    if let Some(chips) = l.chips(&s.id, row) {
                        n += chips.iter().flatten().count() as u64;
                        for c in chips.iter().flatten() {
                            h.str(&c.instance_id);
                            h.bytes(&[u8::from(c.is_home)]);
                        }
                    }
                }
            }
            h.bytes(&n.to_le_bytes());
            h.0
        },
    );
    b.run(
        &format!("logic/{label}/simple_grid::sort_rows+render_items"),
        || {
            let rows = simple_grid::sort_rows(insts);
            let items = simple_grid::build_render_items(insts, &rows, &tl.phases);
            let mut h = Fnv::new();
            h.bytes(&(items.len() as u64).to_le_bytes());
            for r in rows {
                h.bytes(&(r as u64).to_le_bytes());
            }
            h.0
        },
    );
}

fn bench_persistence(b: &Bench, label: &str, tl: &TimelineFile) {
    b.run(&format!("persist/{label}/serialize"), || {
        let s = serialize(tl);
        let mut h = Fnv::new();
        h.bytes(s.as_bytes());
        h.0
    });
    let text = serialize(tl);
    let defaults = JobHpDefaults::new();
    b.run(&format!("persist/{label}/deserialize"), || {
        let t = deserialize(&text, &defaults).expect("round trip");
        let mut h = Fnv::new();
        h.bytes(serialize(&t).as_bytes());
        h.0
    });
}

fn bench_store(b: &Bench, label: &str, tl: &TimelineFile) {
    let mut tl = tl.clone();
    // Leave room under the 2000 cap so the add below succeeds.
    if tl.mitigation_instances.len() >= MAX_MITIGATION_INSTANCES {
        tl.mitigation_instances.pop();
    }
    let tl = &tl;
    let mut store = TimelineStore::new();
    store.load_timeline(tl.clone());
    let mit_id = tl.mitigation_instances[tl.mitigation_instances.len() / 2]
        .id
        .clone();
    let boss_id = tl.boss_ability_instances[0].id.clone();
    let slot_id = tl.roster[0].id.clone();
    let fixed_id = tl.mitigation_instances[0].type_id.clone();
    let slot_for_type = tl.mitigation_instances[0].player_slot_id.clone();

    b.run(&format!("store/{label}/update_mitigation_instance"), || {
        store.update_mitigation_instance(
            &mit_id,
            MitInstancePatch {
                effect_time: Some(1.0),
                ..Default::default()
            },
        );
        store
            .timeline()
            .map_or(0, |t| t.mitigation_instances.len() as u64)
    });
    b.run(&format!("store/{label}/update_boss_instance"), || {
        store.update_boss_ability_instance(
            &boss_id,
            BossInstancePatch {
                effect_time: Some(12.0),
                ..Default::default()
            },
        );
        store
            .timeline()
            .map_or(0, |t| t.boss_ability_instances.len() as u64)
    });
    b.run(&format!("store/{label}/toggle_chip_no_full_heal"), || {
        store.toggle_chip_no_full_heal(12.0, &slot_id);
        store
            .timeline()
            .map_or(0, |t| t.boss_ability_instances.len() as u64)
    });
    b.run(
        &format!("store/{label}/add+remove_mitigation_instance"),
        || {
            // Under the cap: replace one placement (add then remove) per call.
            let id = store
                .add_mitigation_instance(MitInstanceInput {
                    type_id: fixed_id.clone(),
                    player_slot_id: slot_for_type.clone(),
                    effect_time: 5.0,
                    ..Default::default()
                })
                .unwrap_or_default();
            store.remove_mitigation_instance(&id);
            store
                .timeline()
                .map_or(0, |t| t.mitigation_instances.len() as u64)
        },
    );
    b.run(
        &format!("store/{label}/mutate+history_sync+cache_get"),
        || {
            let mut store = TimelineStore::new();
            store.load_timeline(tl.clone());
            let mut hist = History::new();
            let mut cache = EvaluationCache::new();
            hist.sync(store.timeline());
            let mut sum = 0;
            for i in 0..5 {
                store.update_mitigation_instance(
                    &mit_id,
                    MitInstancePatch {
                        effect_time: Some(f64::from(i) + 30.0),
                        ..Default::default()
                    },
                );
                hist.sync(store.timeline());
                let e = cache.get(store.timeline());
                sum += e.per_hit.len() as u64;
            }
            sum
        },
    );
}

fn bench_library(b: &Bench) {
    let lib = ffxiv_timeline_core::data::mit_library::mit_library();
    b.run(&format!("library/get_mit_by_id x{}", lib.len()), || {
        let mut n = 0;
        for m in lib {
            n += u64::from(get_mit_by_id(&m.id).is_some());
        }
        n
    });
    b.run(
        &format!("library/get_gated_children_of x{}", lib.len()),
        || {
            let mut n = 0;
            for m in lib {
                n += get_gated_children_of(&m.id).len() as u64;
            }
            n
        },
    );
    b.run(
        &format!("library/get_shared_recast_partners x{}", lib.len()),
        || {
            let mut n = 0;
            for m in lib {
                n += ffxiv_timeline_core::data::mit_library::get_shared_recast_partners(m).len()
                    as u64;
            }
            n
        },
    );
}

/// Barriers that carry a status: the single-target and area GCD barriers of two
/// healers competing for one slot, two renewing barriers and a tank's party
/// barrier, recast for half an hour with a raidwide every second and a tank
/// buster every fifth. Every hit drains several prioritised pools per slot.
fn barrier_fixture() -> (TimelineFile, Vec<MitigationType>) {
    let ty =
        |id: &str, job: Job, affects: MitAffects, duration: f64, barrier: Barrier| MitigationType {
            id: id.to_string(),
            name: id.to_string(),
            job,
            cooldown_seconds: 2.5,
            duration_seconds: duration,
            affects,
            barrier: Some(barrier),
            ..MitigationType::base()
        };
    let potency = |p: f64, status: BarrierStatus| Barrier::potency(p).with_status(status);
    use MitAffects::{Party, TargetOrSelf};
    let types = vec![
        ty(
            "bench.adloquium",
            Job::SCH,
            TargetOrSelf,
            30.0,
            potency(540.0, statuses::galvanize()),
        ),
        ty(
            "bench.concitation",
            Job::SCH,
            Party,
            30.0,
            potency(360.0, statuses::galvanize()),
        ),
        ty(
            "bench.eukrasian_diagnosis",
            Job::SGE,
            TargetOrSelf,
            30.0,
            potency(540.0, statuses::eukrasian_diagnosis()),
        ),
        ty(
            "bench.eukrasian_prognosis",
            Job::SGE,
            Party,
            30.0,
            potency(360.0, statuses::eukrasian_prognosis()),
        ),
        ty(
            "bench.haima",
            Job::SGE,
            TargetOrSelf,
            15.0,
            potency(300.0, statuses::haima()).renewing(5),
        ),
        ty(
            "bench.panhaima",
            Job::SGE,
            Party,
            15.0,
            potency(200.0, statuses::panhaima()).renewing(5),
        ),
        ty(
            "bench.shake_it_off",
            Job::WAR,
            Party,
            30.0,
            Barrier::max_hp_pct(15.0)
                .from_caster()
                .with_status(statuses::shake_it_off()),
        ),
    ];

    let mut tl = new_timeline("barriers");
    let fight_sec = 1800.0;
    tl.metadata.fight_duration_sec = fight_sec;
    let jobs = [
        Job::WAR,
        Job::DRK,
        Job::SCH,
        Job::SGE,
        Job::MNK,
        Job::DRG,
        Job::BLM,
        Job::BRD,
    ];
    for (i, job) in jobs.iter().enumerate() {
        tl.roster[i] = PlayerSlot {
            hp: Some(200_000.0),
            ..PlayerSlot::new(format!("slot-{i}"), *job)
        };
    }
    tl.boss_ability_types = vec![
        BossAbilityType {
            id: "raidwide".to_string(),
            name: "Raidwide".to_string(),
            base_damage: 9_000.0,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        },
        BossAbilityType {
            id: "buster".to_string(),
            name: "Buster".to_string(),
            base_damage: 60_000.0,
            damage_type: DamageType::Physical,
            target_pattern: TargetPattern::Targeted,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        },
    ];
    let mut t = 1.0;
    while t < fight_sec {
        let n = tl.boss_ability_instances.len();
        tl.boss_ability_instances.push(BossAbilityInstance {
            id: format!("hit-{n}"),
            type_id: "raidwide".to_string(),
            effect_time: t,
            target_slot_ids: Vec::new(),
            no_full_heal_slot_ids: Vec::new(),
            observed_damage: Vec::new(),
            overrides: Default::default(),
            label: None,
            series: None,
        });
        if t % 5.0 == 0.0 {
            tl.boss_ability_instances.push(BossAbilityInstance {
                id: format!("hit-{}", n + 1),
                type_id: "buster".to_string(),
                effect_time: t,
                target_slot_ids: vec!["slot-0".to_string()],
                no_full_heal_slot_ids: Vec::new(),
                observed_damage: Vec::new(),
                overrides: Default::default(),
                label: None,
                series: None,
            });
        }
        t += 1.0;
    }
    // (type, caster, target, first cast, seconds between casts)
    let plan: [(&str, usize, Option<usize>, f64, f64); 7] = [
        ("bench.adloquium", 2, Some(0), 0.0, 10.0),
        ("bench.concitation", 2, None, 4.0, 15.0),
        ("bench.eukrasian_diagnosis", 3, Some(1), 2.0, 20.0),
        ("bench.eukrasian_prognosis", 3, None, 7.0, 25.0),
        ("bench.haima", 3, Some(0), 3.0, 30.0),
        ("bench.panhaima", 3, None, 12.0, 30.0),
        ("bench.shake_it_off", 0, None, 6.0, 30.0),
    ];
    for (type_id, caster, target, first, every) in plan {
        let mut t = first;
        while t < fight_sec {
            tl.mitigation_instances.push(MitigationInstance {
                id: format!("mit-{}", tl.mitigation_instances.len()),
                type_id: type_id.to_string(),
                player_slot_id: format!("slot-{caster}"),
                effect_time: t,
                target_slot_ids: target.map(|i| format!("slot-{i}")).into_iter().collect(),
                charge_row: Some(0.0),
                coverage_overrides: Vec::new(),
                parent_instance_id: None,
                held_duration_seconds: None,
                end_after_seconds: None,
                only_slot_ids: None,
                crit: false,
                amount: None,
            });
            t += every;
        }
    }
    (tl, types)
}

fn bench_barriers(b: &Bench) {
    let (tl, types) = barrier_fixture();
    let lookup = |id: &str| types.iter().find(|t| t.id == id);
    b.run("eval/barriers/damage_walk", || {
        let mut states = HashMap::new();
        let per_hit = compute_damage_timeline(
            &tl.boss_ability_instances,
            &tl.boss_ability_types,
            &tl.mitigation_instances,
            &lookup,
            &tl.roster,
            Some(&mut states),
        );
        let mut h = Fnv::new();
        let mut keys: Vec<&String> = per_hit.keys().collect();
        keys.sort();
        for k in keys {
            h.str(k);
            hash_results(&mut h, &per_hit[k]);
        }
        hash_states(&mut h, &states);
        h.0
    });
    b.run("eval/barriers/evaluate_timeline", || {
        hash_eval(&evaluate_timeline(&tl, &lookup, &resources_for_job))
    });
}

/// The barrier fixture with everything a resolved cast can do to pools on top:
/// critical heals with their second pool, a form with another barrier, a cast
/// that copies a pool to every slot, one that ends pools, a hit counter and a
/// death trigger.
fn cast_effects_fixture() -> (TimelineFile, Vec<MitigationType>) {
    let (mut tl, mut types) = barrier_fixture();
    let plain = |id: &str, job: Job, affects: MitAffects, duration: f64| MitigationType {
        id: id.to_string(),
        name: id.to_string(),
        job,
        cooldown_seconds: 30.0,
        duration_seconds: duration,
        affects,
        ..MitigationType::base()
    };
    for ty in &mut types {
        let Some(barrier) = ty.barrier.take() else {
            continue;
        };
        ty.barrier = Some(match ty.id.as_str() {
            "bench.adloquium" => barrier.with_crit(Some(statuses::catalyze())),
            "bench.concitation" => barrier.with_crit(None),
            "bench.eukrasian_diagnosis" => {
                barrier.with_crit(Some(statuses::differential_diagnosis()))
            }
            _ => barrier,
        });
        if ty.id == "bench.adloquium" {
            ty.forms = vec![MitForm {
                when: FormRule::WhileActive("bench.seraphism".to_string()),
                name: "Manifestation".to_string(),
                icon: None,
                barrier: FormBarrier::Replace(Box::new(
                    Barrier::potency(648.0).with_status(statuses::galvanize()),
                )),
                cooldown_seconds: None,
                resource_effects: None,
                wiki_url: None,
            }];
        }
    }
    use MitAffects::{Party, Self_, TargetOrSelf};
    types.extend([
        plain("bench.seraphism", Job::SCH, Self_, 20.0),
        MitigationType {
            primes: vec![Prime {
                targets: vec![
                    "bench.adloquium".to_string(),
                    "bench.concitation".to_string(),
                ],
                effect: PrimeEffect::ForceCrit,
                base_form_only: true,
            }],
            ..plain("bench.recitation", Job::SCH, Self_, 15.0)
        },
        MitigationType {
            spreads_pool: Some(SpreadsPool {
                status: statuses::galvanize(),
            }),
            ..plain("bench.deployment", Job::SCH, TargetOrSelf, 0.0)
        },
        MitigationType {
            removes_pools: Some(RemovesPools {
                statuses: vec![
                    "eukrasian_diagnosis".to_string(),
                    "eukrasian_prognosis".to_string(),
                ],
            }),
            ..plain("bench.pepsis", Job::SGE, Party, 0.0)
        },
        MitigationType {
            hit_counter: Some(HitCounter {
                stacks: 5,
                min_interval_seconds: 1.0,
            }),
            ..plain("bench.bell", Job::SGE, Self_, 20.0)
        },
        MitigationType {
            death_trigger: Some(DeathTrigger {
                seconds: 10.0,
                name: "Walking Dead".to_string(),
            }),
            ..plain("bench.living_dead", Job::DRK, Self_, 10.0)
        },
    ]);
    // The second tank is hit hard enough to die every 45 seconds.
    tl.boss_ability_types.push(BossAbilityType {
        id: "executioner".to_string(),
        name: "Executioner".to_string(),
        base_damage: 400_000.0,
        damage_type: DamageType::Physical,
        target_pattern: TargetPattern::Targeted,
        boss_targetable: true,
        tank_buster: None,
        description: None,
        alias: None,
        multi_hit: None,
    });
    let fight_sec = tl.metadata.fight_duration_sec;
    let mut t = 44.0;
    while t < fight_sec {
        tl.boss_ability_instances.push(BossAbilityInstance {
            id: format!("hit-{}", tl.boss_ability_instances.len()),
            type_id: "executioner".to_string(),
            effect_time: t,
            target_slot_ids: vec!["slot-1".to_string()],
            no_full_heal_slot_ids: Vec::new(),
            observed_damage: Vec::new(),
            overrides: Default::default(),
            label: None,
            series: None,
        });
        t += 45.0;
    }
    // (type, caster, target, first cast, seconds between casts)
    let plan: [(&str, usize, Option<usize>, f64, f64); 6] = [
        ("bench.seraphism", 2, None, 100.0, 180.0),
        ("bench.recitation", 2, None, 9.0, 90.0),
        ("bench.deployment", 2, Some(0), 11.0, 90.0),
        ("bench.pepsis", 3, None, 8.0, 30.0),
        ("bench.bell", 3, None, 5.0, 180.0),
        ("bench.living_dead", 1, None, 40.0, 300.0),
    ];
    for (type_id, caster, target, first, every) in plan {
        let mut t = first;
        while t < fight_sec {
            tl.mitigation_instances.push(MitigationInstance {
                id: format!("mit-{}", tl.mitigation_instances.len()),
                type_id: type_id.to_string(),
                player_slot_id: format!("slot-{caster}"),
                effect_time: t,
                target_slot_ids: target.map(|i| format!("slot-{i}")).into_iter().collect(),
                charge_row: Some(0.0),
                ..Default::default()
            });
            t += every;
        }
    }
    (tl, types)
}

fn bench_cast_effects(b: &Bench) {
    let (tl, types) = cast_effects_fixture();
    let lookup = |id: &str| types.iter().find(|t| t.id == id);
    b.run("eval/cast_effects/evaluate_timeline", || {
        hash_eval(&evaluate_timeline(&tl, &lookup, &resources_for_job))
    });
}

/// `--check N`: evaluates N small, dense random timelines (random jobs, so every
/// library mit kind appears: barriers, consumers, held, conditional, tiers, buffs)
/// and prints one combined checksum. Run it on two builds to compare them.
fn check(n: u64) {
    let mut total = Fnv::new();
    // How much of the interesting machinery the random timelines reach.
    let mut seen = [0u64; 6];
    for seed in 0..n {
        let mut rng = Rng(0xc0ffee ^ seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let jobs: [Job; 8] =
            std::array::from_fn(|_| ffxiv_timeline_core::domain::types::ALL_JOBS[rng.below(21)]);
        let fight = 60.0 + rng.below(300) as f64;
        let tl = build_fixture(
            seed + 1,
            jobs,
            Shape {
                fight_sec: fight,
                n_types: 5 + rng.below(30),
                n_hits: 5 + rng.below(80),
                n_mits: 10 + rng.below(250),
                n_phases: 1 + rng.below(4),
                chaos: true,
            },
        );
        let e = evaluate_timeline(&tl, &lookup, &resources_for_job);
        let w = precompute_mit_windows(
            &tl.mitigation_instances,
            &lookup,
            &tl.roster,
            &CastResolution::default(),
        );
        let flags = [
            !e.conflicts.is_empty(),
            e.per_instance.values().any(|s| s.absorbed_at.is_some()),
            e.per_instance.values().any(|s| s.dispelled_at.is_some()),
            e.per_instance
                .values()
                .any(|s| s.consumed_from_instance_id.is_some()),
            !w.effective_ends.is_empty(),
            e.per_instance
                .values()
                .any(|s| s.conditional_bonus_applied.is_some()),
        ];
        for (c, f) in seen.iter_mut().zip(flags) {
            *c += u64::from(f);
        }
        total.bytes(&hash_eval(&e).to_le_bytes());
        for (i, slot) in tl.roster.iter().enumerate() {
            for m in player_damage_marks(
                &e.damage_by_time,
                i,
                &tl.boss_ability_instances,
                Some(&slot.id),
            ) {
                total.str(&m.id);
                total.f(m.damage);
                total.f(m.hp_before);
                total.f(m.hp_after);
                total.bytes(&[u8::from(m.lethal), u8::from(m.no_full_heal)]);
            }
        }
        let sorted = simple_grid::sort_rows(&tl.boss_ability_instances);
        let hit_times: Vec<f64> = sorted
            .iter()
            .map(|&i| tl.boss_ability_instances[i].effect_time)
            .collect();
        let slots: Vec<&PlayerSlot> = tl.roster.iter().collect();
        let l = simple_grid::build_chip_layout(
            &slots,
            &tl.mitigation_instances,
            &hit_times,
            &ResolvedMits::default(),
        );
        for s in &tl.roster {
            for row in 0..hit_times.len() {
                if let Some(chips) = l.chips(&s.id, row) {
                    for c in chips.iter().flatten() {
                        total.str(&c.instance_id);
                        total.bytes(&[u8::from(c.is_home)]);
                    }
                }
            }
        }
        for m in &tl.mitigation_instances {
            if let Some(t) = get_mit_by_id(&m.type_id) {
                total.f(
                    ffxiv_timeline_core::domain::damage::effective_cooldown_seconds(
                        m,
                        t,
                        &tl.mitigation_instances,
                        &lookup,
                        &e.per_instance,
                    ),
                );
            }
        }
    }
    println!(
        "reached (conflicts, absorbed, dispelled, consumed, truncated windows, conditional): {seen:?}"
    );
    println!("check {n} timelines: {:016x}", total.0);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--check") {
        let n = args
            .get(pos + 1)
            .and_then(|v| v.parse().ok())
            .unwrap_or(500);
        check(n);
        return;
    }
    // `cargo bench -- <filter>`: the first non-flag argument is a name filter.
    let filter = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let b = Bench { filter };

    println!("== fixtures ==");
    let full = stress_full();
    let heavy = heavy();
    let typical = typical();
    for (n, t) in [("stress", &full), ("heavy", &heavy), ("typical", &typical)] {
        println!(
            "{n}: fight {} s, {} types, {} hits, {} mits, {} phases",
            t.metadata.fight_duration_sec,
            t.boss_ability_types.len(),
            t.boss_ability_instances.len(),
            t.mitigation_instances.len(),
            t.phases.len()
        );
    }
    let scratch = std::env::var("FFXIV_BENCH_FIXTURES").ok();
    let mut file_fixtures: Vec<(String, TimelineFile)> = Vec::new();
    if let Some(dir) = scratch {
        for name in ["sample", "real-working", "long30"] {
            if let Some(t) = load_fixture(&format!("{dir}/{name}.fftl")) {
                println!(
                    "{name}.fftl: {} hits, {} mits",
                    t.boss_ability_instances.len(),
                    t.mitigation_instances.len()
                );
                file_fixtures.push((name.to_string(), t));
            }
        }
    }
    println!("== timings ==");
    bench_library(&b);

    let mut all: Vec<(&str, &TimelineFile)> =
        vec![("stress", &full), ("heavy", &heavy), ("typical", &typical)];
    for (n, t) in &file_fixtures {
        all.push((n.as_str(), t));
    }
    for (label, tl) in &all {
        bench_fixture(&b, label, tl);
    }
    bench_barriers(&b);
    bench_cast_effects(&b);
    for (label, tl) in &all {
        bench_placement(&b, label, tl);
    }
    for (label, tl) in &all {
        bench_logic(&b, label, tl);
    }
    for (label, tl) in [("stress", &full), ("typical", &typical)] {
        bench_persistence(&b, label, tl);
        bench_store(&b, label, tl);
    }
}
