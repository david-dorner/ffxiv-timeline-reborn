//! Tests for `effects`: the spans of a cast, from the whole evaluation. Standard
//! roster (s0 DRK, s1 WAR, s2 SCH, s3 WHM, s4 MNK, s5 DRG, s6 BLM, s7 RDM), every
//! slot at 100,000 HP and the default Mind of 6,490. Entries that gain a trigger in
//! the library later are fixtures here, cloned from the real entry and changed.

use super::*;
use crate::data::mit_library::get_mit_by_id;
use crate::domain::evaluate_timeline::{evaluate_timeline, TimelineEvaluation};
use crate::domain::resources::ResourceLookup;
use crate::domain::test_support::{lookup_in, standard_roster, with_slot_job};
use crate::domain::types::{
    Barrier, BossAbilityInstance, BossAbilityType, DamageType, Job, MitAffects, MitPerType,
    MitigationInstance, TargetPattern, TimelineFile, TimelineMetadata, TIMELINE_SCHEMA_VERSION,
};

// ─── Fixtures ───────────────────────────────────────────────────────────────

fn no_gauges(_: Job) -> &'static [crate::domain::types::ResourceDef] {
    &[]
}

fn library(id: &str) -> MitigationType {
    get_mit_by_id(id).expect("library entry").clone()
}

fn boss_types() -> Vec<BossAbilityType> {
    let make = |id: &str, pattern| BossAbilityType {
        id: id.into(),
        name: id.into(),
        base_damage: 1.0,
        damage_type: DamageType::Magical,
        target_pattern: pattern,
        boss_targetable: true,
        tank_buster: None,
        description: None,
        alias: None,
        multi_hit: None,
    };
    vec![
        make("raid", TargetPattern::Raidwide),
        make("buster", TargetPattern::Targeted),
    ]
}

/// A hit of `damage` on everyone (`targets` empty) or on the listed slots.
struct Hit {
    id: String,
    at: f64,
    damage: f64,
    targets: Vec<&'static str>,
    not_healed: Vec<&'static str>,
}

fn hit(id: &str, at: f64, damage: f64) -> Hit {
    Hit {
        id: id.into(),
        at,
        damage,
        targets: Vec::new(),
        not_healed: Vec::new(),
    }
}

impl Hit {
    fn on(self, targets: &[&'static str]) -> Hit {
        Hit {
            targets: targets.to_vec(),
            ..self
        }
    }

    fn not_fully_healed(self, slots: &[&'static str]) -> Hit {
        Hit {
            not_healed: slots.to_vec(),
            ..self
        }
    }
}

fn cast(id: &str, type_id: &str, slot: &str, at: f64) -> MitigationInstance {
    MitigationInstance {
        id: id.into(),
        type_id: type_id.into(),
        player_slot_id: slot.into(),
        effect_time: at,
        ..Default::default()
    }
}

fn on(mut m: MitigationInstance, targets: &[&str]) -> MitigationInstance {
    m.target_slot_ids = targets.iter().map(|s| s.to_string()).collect();
    m
}

fn child_of(mut m: MitigationInstance, parent: &str) -> MitigationInstance {
    m.parent_instance_id = Some(parent.into());
    m
}

/// Evaluates `mits` against `hits`. Each hit's damage is its own type's base
/// damage: the fixture hit types are copies of "raid" / "buster" with that damage.
fn evaluate(
    roster: Roster,
    types: &[MitigationType],
    mits: Vec<MitigationInstance>,
    hits: Vec<Hit>,
) -> TimelineEvaluation {
    let mut boss = Vec::new();
    let mut instances = Vec::new();
    for h in hits {
        let base = if h.targets.is_empty() {
            "raid"
        } else {
            "buster"
        };
        let mut ty = boss_types().into_iter().find(|t| t.id == base).unwrap();
        ty.id = format!("type-{}", h.id);
        ty.base_damage = h.damage;
        instances.push(BossAbilityInstance {
            id: h.id.clone(),
            type_id: ty.id.clone(),
            effect_time: h.at,
            target_slot_ids: h.targets.iter().map(|s| s.to_string()).collect(),
            no_full_heal_slot_ids: h.not_healed.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        });
        boss.push(ty);
    }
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
        boss_ability_types: boss,
        boss_ability_instances: instances,
        mitigation_instances: mits,
        phases: vec![],
        freeform_notes: vec![],
    };
    let lookup = lookup_in!(types);
    let gauges: ResourceLookup<'_> = &no_gauges;
    evaluate_timeline(&timeline, &lookup, gauges)
}

/// The library entries the cast types name, for a test that uses real ones.
fn library_types(ids: &[&str]) -> Vec<MitigationType> {
    ids.iter().map(|id| library(id)).collect()
}

fn taken(e: &TimelineEvaluation, hit: &str, slot: usize) -> f64 {
    e.per_hit[hit][slot]
        .expect("the hit landed on the slot")
        .damage_taken_to_hp
}

fn spans<'e>(e: &'e TimelineEvaluation, id: &str) -> &'e [EffectSpan] {
    e.effects.get(id).expect("spans of the instance")
}

/// (kind, name, start, end, armed_until, cause) of a span.
type Shape<'a> = (EffectKind, &'a str, f64, f64, Option<f64>, SpanEnd);

fn shape(s: &EffectSpan) -> Shape<'_> {
    (
        s.kind,
        s.name.as_str(),
        s.start,
        s.end,
        s.armed_until,
        s.cause,
    )
}

fn shapes<'e>(e: &'e TimelineEvaluation, id: &str) -> Vec<Shape<'e>> {
    spans(e, id).iter().map(shape).collect()
}

fn roster_with(slot: usize, job: Job) -> Roster {
    with_slot_job(&standard_roster(), slot, job.into())
}

// ─── Barriers: what each holder lost and when ───────────────────────────────

#[test]
fn e1_shake_it_off_ends_its_barrier_when_it_is_used_up_and_its_regen_at_fifteen() {
    let types = library_types(&["war.shake_it_off"]);
    let e = evaluate(
        standard_roster(),
        &types,
        vec![cast("sio", "war.shake_it_off", "s1", 0.0)],
        vec![hit("h", 5.0, 50_000.0)],
    );
    let s = spans(&e, "sio");
    assert_eq!(s.len(), 2);
    assert_eq!(
        shapes(&e, "sio"),
        vec![
            (
                EffectKind::Barrier,
                "Shake It Off",
                0.0,
                5.0,
                None,
                SpanEnd::Absorbed
            ),
            (
                EffectKind::Regen,
                "Shake It Off regen",
                0.0,
                15.0,
                None,
                SpanEnd::Natural
            ),
        ]
    );
    assert!(s.iter().all(|x| !x.main));
    assert_eq!(s[0].holders.len(), 8);
    assert!(s[0]
        .holders
        .iter()
        .all(|h| h.end == 5.0 && h.cause == SpanEnd::Absorbed));
    assert_eq!(s[0].full_until(), 5.0);
    assert_eq!(effects_end(s), Some(15.0));
    assert!(s[0].counts && !s[1].counts);
    // The damage is what it was: 15,000 absorbed on everyone.
    assert_eq!(taken(&e, "h", 2), 35_000.0);
    assert_eq!(taken(&e, "h", 0), 25_000.0);
}

#[test]
fn e2_shake_it_off_without_a_hit_keeps_its_barrier_for_thirty_seconds() {
    let types = library_types(&["war.shake_it_off"]);
    let e = evaluate(
        standard_roster(),
        &types,
        vec![cast("sio", "war.shake_it_off", "s1", 0.0)],
        vec![],
    );
    let s = spans(&e, "sio");
    assert_eq!(
        (s[0].start, s[0].end, s[0].cause),
        (0.0, 30.0, SpanEnd::Natural)
    );
    assert_eq!((s[1].start, s[1].end), (0.0, 15.0));
    assert_eq!(effects_end(s), Some(30.0));
}

#[test]
fn e2b_a_mitigation_put_out_by_a_cast_of_its_group_ends_where_that_cast_starts() {
    // Tactician at 0, Shield Samba at 3 and a Troubadour at 6 share one slot of
    // the phys_range_mit group: each later cast puts the earlier out.
    let roster = with_slot_job(&roster_with(4, Job::MCH), 5, Job::DNC.into());
    let roster = with_slot_job(&roster, 6, Job::BRD.into());
    let types = library_types(&["mch.tactician", "dnc.shield_samba", "brd.troubadour"]);
    let e = evaluate(
        roster,
        &types,
        vec![
            cast("t", "mch.tactician", "s4", 0.0),
            cast("s", "dnc.shield_samba", "s5", 3.0),
            cast("b", "brd.troubadour", "s6", 6.0),
        ],
        vec![],
    );
    let t = &spans(&e, "t")[0];
    assert_eq!((t.start, t.end, t.cause), (0.0, 3.0, SpanEnd::Replaced));
    assert_eq!(t.ended_by.as_deref(), Some("s"));
    let s = &spans(&e, "s")[0];
    assert_eq!((s.start, s.end, s.cause), (3.0, 6.0, SpanEnd::Replaced));
    assert_eq!(s.ended_by.as_deref(), Some("b"));
    // The last one runs its time.
    let b = &spans(&e, "b")[0];
    assert_eq!((b.start, b.end, b.cause), (6.0, 21.0, SpanEnd::Natural));
    assert_eq!(b.ended_by, None);
}

#[test]
fn e3_rampart_is_one_main_span() {
    let types = library_types(&["drk.rampart"]);
    let e = evaluate(
        standard_roster(),
        &types,
        vec![cast("r", "drk.rampart", "s0", 0.0)],
        vec![],
    );
    let s = spans(&e, "r");
    assert_eq!(s.len(), 1);
    assert_eq!(
        shape(&s[0]),
        (
            EffectKind::Mitigation,
            "Rampart",
            0.0,
            20.0,
            None,
            SpanEnd::Natural
        )
    );
    assert!(s[0].main && s[0].counts);
}

fn consolation_types() -> Vec<MitigationType> {
    library_types(&["sch.summon_seraph", "sch.consolation"])
}

fn consolation_casts() -> Vec<MitigationInstance> {
    vec![
        cast("seraph", "sch.summon_seraph", "s2", 0.0),
        child_of(cast("consolation", "sch.consolation", "s2", 2.0), "seraph"),
    ]
}

#[test]
fn e4_consolation_ends_where_every_holder_used_it_up() {
    let e = evaluate(
        standard_roster(),
        &consolation_types(),
        consolation_casts(),
        vec![hit("h", 10.0, 50_000.0)],
    );
    // 162.5 x 6,490 x 0.0081 = 8,542.46.
    let s = spans(&e, "consolation");
    assert_eq!(s.len(), 1);
    assert_eq!(
        shape(&s[0]),
        (
            EffectKind::Barrier,
            "Seraphic Veil",
            2.0,
            10.0,
            None,
            SpanEnd::Absorbed
        )
    );
    assert_eq!(s[0].holders.len(), 8);
    assert_eq!(s[0].full_until(), 10.0);
    // Summon Seraph itself is a plain 22 s window, shown only.
    let seraph = spans(&e, "seraph");
    assert_eq!(seraph.len(), 1);
    assert_eq!(
        shape(&seraph[0]),
        (
            EffectKind::Window,
            "Summon Seraph",
            0.0,
            22.0,
            None,
            SpanEnd::Natural
        )
    );
    assert!(seraph[0].main && !seraph[0].counts);
}

#[test]
fn e5_a_holder_that_keeps_a_sliver_keeps_the_span_open_but_not_whole() {
    let e = evaluate(
        standard_roster(),
        &consolation_types(),
        consolation_casts(),
        vec![hit("h", 10.0, 10_000.0)],
    );
    // Non-tanks take 10,000 and lose the barrier (1,458 to HP); tanks take 8,000
    // after Tank Mastery and keep 542.
    assert_eq!(taken(&e, "h", 2), 1_458.0);
    assert_eq!(taken(&e, "h", 0), 0.0);
    let s = &spans(&e, "consolation")[0];
    assert_eq!((s.start, s.end, s.cause), (2.0, 32.0, SpanEnd::Natural));
    assert_eq!(s.full_until(), 10.0);
    for h in &s.holders {
        let tank = h.slot_index < 2;
        assert_eq!(h.end, if tank { 32.0 } else { 10.0 });
        assert_eq!(
            h.cause,
            if tank {
                SpanEnd::Natural
            } else {
                SpanEnd::Absorbed
            }
        );
    }
}

#[test]
fn e6_a_tankbuster_ends_the_barrier_of_its_target_only() {
    let e = evaluate(
        standard_roster(),
        &consolation_types(),
        consolation_casts(),
        vec![hit("h", 10.0, 90_000.0).on(&["s0"])],
    );
    let s = &spans(&e, "consolation")[0];
    assert_eq!((s.end, s.full_until()), (32.0, 10.0));
    let tank = s.holders.iter().find(|h| h.slot_index == 0).unwrap();
    assert_eq!((tank.end, tank.cause), (10.0, SpanEnd::Absorbed));
    assert_eq!(s.holders.iter().filter(|h| h.end == 32.0).count(), 7);
}

#[test]
fn e7_a_renewing_barrier_ticks_at_every_break_and_ends_on_the_last() {
    let types = library_types(&["sge.panhaima"]);
    let e = evaluate(
        roster_with(2, Job::SGE),
        &types,
        vec![cast("pan", "sge.panhaima", "s2", 40.0)],
        [41.0, 43.0, 45.0, 47.0, 49.0, 51.0]
            .iter()
            .enumerate()
            .map(|(i, t)| hit(&format!("h{i}"), *t, 50_000.0))
            .collect(),
    );
    let s = spans(&e, "pan");
    assert_eq!(s.len(), 1);
    let barrier = &s[0];
    let ticks: Vec<(f64, u8)> = barrier.ticks.iter().map(|t| (t.at, t.left)).collect();
    assert_eq!(
        ticks,
        vec![(41.0, 4), (43.0, 3), (45.0, 2), (47.0, 1), (49.0, 0)]
    );
    assert!(barrier
        .ticks
        .iter()
        .all(|t| t.kind == SpanTickKind::ShieldBroke));
    // The sixth hit used the last shield up: that break is the end, not a tick.
    assert_eq!((barrier.end, barrier.cause), (51.0, SpanEnd::Absorbed));
}

#[test]
fn a_renewing_barrier_keeps_the_one_timer_of_the_cast() {
    let types = library_types(&["sge.panhaima"]);
    let e = evaluate(
        roster_with(2, Job::SGE),
        &types,
        vec![cast("pan", "sge.panhaima", "s2", 40.0)],
        [43.0, 47.0, 51.0, 54.0]
            .iter()
            .enumerate()
            .map(|(i, t)| hit(&format!("h{i}"), *t, 50_000.0))
            .collect(),
    );
    let barrier = &spans(&e, "pan")[0];
    // Four shields broke and came back, none of it moved the 15 s end.
    assert_eq!(barrier.ticks.len(), 4);
    assert_eq!((barrier.end, barrier.cause), (55.0, SpanEnd::Natural));
    assert!(barrier.holders.iter().all(|h| h.end == 55.0));
}

#[test]
fn e8_a_hit_counter_ends_its_window_on_the_last_stack() {
    let types = library_types(&["whm.liturgy_of_the_bell"]);
    let e = evaluate(
        standard_roster(),
        &types,
        vec![cast("bell", "whm.liturgy_of_the_bell", "s3", 5.0)],
        [10.0, 12.0, 14.0, 16.0, 18.0]
            .iter()
            .enumerate()
            .map(|(i, t)| hit(&format!("h{i}"), *t, 20_000.0))
            .collect(),
    );
    let s = spans(&e, "bell");
    assert_eq!(s.len(), 1);
    assert_eq!(
        shape(&s[0]),
        (
            EffectKind::Window,
            "Liturgy of the Bell",
            5.0,
            18.0,
            None,
            SpanEnd::Triggered
        )
    );
    let ticks: Vec<(f64, u8)> = s[0].ticks.iter().map(|t| (t.at, t.left)).collect();
    assert_eq!(
        ticks,
        vec![(10.0, 4), (12.0, 3), (14.0, 2), (16.0, 1), (18.0, 0)]
    );
    assert!(s[0].ticks.iter().all(|t| t.kind == SpanTickKind::StackUsed));
}

#[test]
fn e9_a_death_trigger_is_armed_until_it_fires() {
    let types = library_types(&["drk.living_dead"]);
    let quiet = evaluate(
        standard_roster(),
        &types,
        vec![cast("ld", "drk.living_dead", "s0", 0.0)],
        vec![],
    );
    let s = &spans(&quiet, "ld")[0];
    assert!(s.main);
    assert_eq!((s.end, s.armed_until), (10.0, Some(10.0)));
    assert_ne!(s.name, "Walking Dead");
    // 200,000 x 0.8 kills the Dark Knight at 4: Walking Dead runs 10 s from there.
    let fired = evaluate(
        standard_roster(),
        &types,
        vec![cast("ld", "drk.living_dead", "s0", 0.0)],
        vec![hit("h", 4.0, 200_000.0)],
    );
    let s = &spans(&fired, "ld")[0];
    assert_eq!(
        (s.name.as_str(), s.armed_until, s.end),
        ("Walking Dead", Some(4.0), 14.0)
    );
}

#[test]
fn e10_a_blocked_cast_gets_its_natural_spans() {
    let types = library_types(&["sch.adloquium"]);
    // No target picked: the cast is blocked and took no part in the walk.
    let e = evaluate(
        standard_roster(),
        &types,
        vec![cast("adlo", "sch.adloquium", "s2", 0.0)],
        vec![hit("h", 5.0, 50_000.0)],
    );
    assert!(e.blocked_ids.contains("adlo"));
    let s = spans(&e, "adlo");
    assert_eq!(s.len(), 1);
    assert_eq!(
        shape(&s[0]),
        (
            EffectKind::Barrier,
            "Galvanize",
            0.0,
            30.0,
            None,
            SpanEnd::Natural
        )
    );
    assert!(s[0].holders.is_empty());
}

// ─── Effects that start or end on an event ──────────────────────────────────

/// Riddle of Earth with Earth's Resolve starting when damage is taken.
fn riddle() -> MitigationType {
    let mut ty = library("mnk.riddle_of_earth");
    ty.secondary = vec![SecondaryEffect {
        start: EffectStart::OnTrigger {
            trigger: HitTrigger::HpLoss,
            else_at_window_end: false,
        },
        ..SecondaryEffect::at_cast("Earth's Resolve", EffectKind::Regen, 0.0, 15.0)
    }];
    ty
}

#[test]
fn t1_a_regen_that_starts_on_damage_starts_at_the_hit() {
    let e = evaluate(
        standard_roster(),
        &[riddle()],
        vec![cast("rise", "mnk.riddle_of_earth", "s4", 0.0)],
        vec![hit("h", 4.0, 50_000.0)],
    );
    assert_eq!(taken(&e, "h", 4), 40_000.0);
    assert_eq!(
        shapes(&e, "rise"),
        vec![
            (
                EffectKind::Mitigation,
                "Riddle of Earth",
                0.0,
                10.0,
                None,
                SpanEnd::Natural
            ),
            (
                EffectKind::Regen,
                "Earth's Resolve",
                0.0,
                19.0,
                Some(4.0),
                SpanEnd::Natural
            ),
        ]
    );
    assert_eq!(effects_end(spans(&e, "rise")), Some(19.0));
}

#[test]
fn t2_without_a_hit_inside_the_window_it_never_starts() {
    let e = evaluate(
        standard_roster(),
        &[riddle()],
        vec![cast("rise", "mnk.riddle_of_earth", "s4", 0.0)],
        vec![hit("h", 11.0, 50_000.0)],
    );
    assert_eq!(taken(&e, "h", 4), 50_000.0);
    assert_eq!(
        shape(&spans(&e, "rise")[1]),
        (
            EffectKind::Regen,
            "Earth's Resolve",
            0.0,
            10.0,
            Some(10.0),
            SpanEnd::NotTriggered
        )
    );
    // No hit at all reads the same.
    let quiet = evaluate(
        standard_roster(),
        &[riddle()],
        vec![cast("rise", "mnk.riddle_of_earth", "s4", 0.0)],
        vec![],
    );
    assert_eq!(shapes(&quiet, "rise")[1], shapes(&e, "rise")[1]);
}

#[test]
fn t3_a_hit_the_barrier_takes_whole_does_not_take_hp() {
    let mut shield = library("mnk.riddle_of_earth");
    shield.id = "fx.monk_shield".into();
    shield.name = "Monk shield".into();
    shield.mitigation_per_type = MitPerType::NONE;
    shield.secondary = Vec::new();
    shield.barrier = Some(Barrier::max_hp_pct(60.0));
    let e = evaluate(
        standard_roster(),
        &[riddle(), shield],
        vec![
            cast("shield", "fx.monk_shield", "s4", 0.0),
            cast("rise", "mnk.riddle_of_earth", "s4", 0.0),
        ],
        vec![hit("h", 4.0, 50_000.0)],
    );
    assert_eq!(taken(&e, "h", 4), 0.0);
    let regen = &spans(&e, "rise")[1];
    assert_eq!(
        (regen.armed_until, regen.end, regen.cause),
        (Some(10.0), 10.0, SpanEnd::NotTriggered)
    );
}

fn damnation() -> MitigationType {
    let mut ty = library("war.damnation");
    ty.secondary = vec![SecondaryEffect {
        start: EffectStart::OnTrigger {
            trigger: HitTrigger::HpLoss,
            else_at_window_end: true,
        },
        ..SecondaryEffect::at_cast("Primeval Impulse", EffectKind::Regen, 0.0, 15.0)
    }];
    ty
}

#[test]
fn t4_a_regen_that_starts_on_damage_or_when_the_effect_ends() {
    let hit_at_6 = evaluate(
        standard_roster(),
        &[damnation()],
        vec![cast("dam", "war.damnation", "s1", 0.0)],
        vec![hit("h", 6.0, 50_000.0)],
    );
    let regen = &spans(&hit_at_6, "dam")[1];
    assert_eq!(
        (
            regen.name.as_str(),
            regen.armed_until,
            regen.end,
            regen.cause
        ),
        ("Primeval Impulse", Some(6.0), 21.0, SpanEnd::Natural)
    );
    let quiet = evaluate(
        standard_roster(),
        &[damnation()],
        vec![cast("dam", "war.damnation", "s1", 0.0)],
        vec![],
    );
    let regen = &spans(&quiet, "dam")[1];
    assert_eq!((regen.armed_until, regen.end), (Some(15.0), 30.0));
}

#[test]
fn t4b_a_dispelled_damnation_starts_nothing() {
    let types = vec![damnation(), library("war.shake_it_off")];
    let e = evaluate(
        standard_roster(),
        &types,
        vec![
            cast("dam", "war.damnation", "s1", 0.0),
            cast("sio", "war.shake_it_off", "s1", 8.0),
        ],
        vec![],
    );
    let regen = &spans(&e, "dam")[1];
    assert_eq!(
        (regen.armed_until, regen.end, regen.cause),
        (Some(8.0), 8.0, SpanEnd::CutShort)
    );
}

fn arcane_crest() -> MitigationType {
    let mut ty = library("rpr.arcane_crest");
    ty.secondary = vec![SecondaryEffect {
        start: EffectStart::OnTrigger {
            trigger: HitTrigger::BarrierAbsorbed,
            else_at_window_end: false,
        },
        ..SecondaryEffect::at_cast("Crest of Time Returned", EffectKind::Regen, 0.0, 15.0)
    }];
    ty
}

#[test]
fn t5_a_regen_that_waits_for_the_barrier_to_be_absorbed() {
    let absorbed = evaluate(
        roster_with(5, Job::RPR),
        &[arcane_crest()],
        vec![cast("crest", "rpr.arcane_crest", "s5", 0.0)],
        vec![hit("h", 3.0, 12_000.0)],
    );
    assert_eq!(taken(&absorbed, "h", 5), 2_000.0);
    let regen = &spans(&absorbed, "crest")[1];
    assert_eq!(
        (regen.armed_until, regen.end, regen.cause),
        (Some(3.0), 18.0, SpanEnd::Natural)
    );
    // 8,000 leaves 2,000 of the 10,000: the barrier runs out at 5 and nothing starts.
    let left = evaluate(
        roster_with(5, Job::RPR),
        &[arcane_crest()],
        vec![cast("crest", "rpr.arcane_crest", "s5", 0.0)],
        vec![hit("h", 3.0, 8_000.0)],
    );
    assert_eq!(taken(&left, "h", 5), 0.0);
    let regen = &spans(&left, "crest")[1];
    assert_eq!(
        (regen.armed_until, regen.end, regen.cause),
        (Some(5.0), 5.0, SpanEnd::NotTriggered)
    );
}

fn heart_of_corundum() -> MitigationType {
    let mut ty = library("gnb.heart_of_corundum");
    ty.secondary = vec![SecondaryEffect {
        ends_on: Some(HitTrigger::HpAtOrBelow(50.0)),
        ..SecondaryEffect::at_cast("Catharsis of Corundum", EffectKind::PendingHeal, 0.0, 20.0)
    }];
    ty
}

#[test]
fn t6_a_pending_heal_resolves_at_the_hit_that_reaches_its_threshold() {
    let cast_heart = || {
        vec![on(
            cast("heart", "gnb.heart_of_corundum", "s0", 0.0),
            &["s0"],
        )]
    };
    let roster = || roster_with(0, Job::GNB);
    // 100,000 x 0.85 x 0.85 x 0.8 = 57,800: HP 42,200, at or below half.
    let low = evaluate(
        roster(),
        &[heart_of_corundum()],
        cast_heart(),
        vec![hit("h", 2.0, 100_000.0).on(&["s0"])],
    );
    assert_eq!(taken(&low, "h", 0), 57_800.0);
    let pending = spans(&low, "heart").last().unwrap();
    assert_eq!(
        shape(pending),
        (
            EffectKind::PendingHeal,
            "Catharsis of Corundum",
            0.0,
            2.0,
            Some(2.0),
            SpanEnd::Triggered
        )
    );
    // 80,000 leaves 53,760: not reached, so it heals when it runs out.
    let high = evaluate(
        roster(),
        &[heart_of_corundum()],
        cast_heart(),
        vec![hit("h", 2.0, 80_000.0).on(&["s0"])],
    );
    assert_eq!(taken(&high, "h", 0), 46_240.0);
    let pending = spans(&high, "heart").last().unwrap();
    assert_eq!(
        (pending.end, pending.armed_until, pending.cause),
        (20.0, Some(20.0), SpanEnd::Expired)
    );
}

fn vigil(threshold: HitTrigger) -> MitigationType {
    let mut ty = library("drk.shadowed_vigil");
    ty.secondary = vec![SecondaryEffect {
        ends_on: Some(threshold),
        ..SecondaryEffect::at_cast("Vigilant", EffectKind::PendingHeal, 0.0, 20.0)
    }];
    ty
}

#[test]
fn t7_below_and_at_or_below_differ_at_exactly_the_threshold() {
    let run = |threshold, damage| {
        evaluate(
            standard_roster(),
            &[vigil(threshold)],
            vec![cast("vigil", "drk.shadowed_vigil", "s0", 0.0)],
            vec![hit("h", 2.0, damage).on(&["s0"])],
        )
    };
    // 105,000 x 0.6 x 0.8 = 50,400: HP 49,600, below half.
    let below = run(HitTrigger::HpBelow(50.0), 105_000.0);
    assert_eq!(taken(&below, "h", 0), 50_400.0);
    let pending = spans(&below, "vigil").last().unwrap();
    assert_eq!((pending.end, pending.cause), (2.0, SpanEnd::Triggered));
    // 104,000 leaves 50,080: stays to its 20 s and heals then.
    let above = run(HitTrigger::HpBelow(50.0), 104_000.0);
    let pending = spans(&above, "vigil").last().unwrap();
    assert_eq!((pending.end, pending.cause), (20.0, SpanEnd::Expired));
}

#[test]
fn t7b_exactly_half_reaches_an_at_or_below_threshold_only() {
    let mut twenty = library("drk.rampart");
    twenty.id = "fx.heal".into();
    twenty.job = Job::MNK;
    twenty.mitigation_per_type = MitPerType::with_all(20.0);
    twenty.affects = MitAffects::Self_;
    twenty.secondary = Vec::new();
    let pending = |threshold| {
        let mut ty = twenty.clone();
        ty.secondary = vec![SecondaryEffect {
            ends_on: Some(threshold),
            ..SecondaryEffect::at_cast("Heal", EffectKind::PendingHeal, 0.0, 20.0)
        }];
        ty
    };
    // 62,500 x 0.8 = 50,000 to HP: exactly half.
    let run = |threshold| {
        evaluate(
            standard_roster(),
            &[pending(threshold)],
            vec![cast("heal", "fx.heal", "s4", 0.0)],
            vec![hit("h", 2.0, 62_500.0)],
        )
    };
    let at_or_below = run(HitTrigger::HpAtOrBelow(50.0));
    assert_eq!(taken(&at_or_below, "h", 4), 50_000.0);
    assert_eq!(
        spans(&at_or_below, "heal").last().unwrap().cause,
        SpanEnd::Triggered
    );
    let below = run(HitTrigger::HpBelow(50.0));
    assert_eq!(
        spans(&below, "heal").last().unwrap().cause,
        SpanEnd::Expired
    );
}

/// Tengentsu: the next hit ends the window and starts a 10% effect for nine seconds.
fn tengentsu() -> MitigationType {
    let mut ty = library("sam.third_eye");
    ty.ends_on = Some(HitTrigger::Hit);
    ty.mitigation_per_type = MitPerType::with_all(10.0);
    ty.duration_seconds = 4.0;
    ty.secondary = vec![SecondaryEffect {
        start: EffectStart::OnTrigger {
            trigger: HitTrigger::Hit,
            else_at_window_end: false,
        },
        kind: EffectKind::Mitigation,
        mitigation_per_type: MitPerType::with_all(10.0),
        ..SecondaryEffect::at_cast("Tengentsu's Foresight", EffectKind::Mitigation, 0.0, 9.0)
    }];
    ty
}

#[test]
fn t8_a_percentage_that_starts_on_the_hit_that_ended_the_window() {
    let e = evaluate(
        roster_with(5, Job::SAM),
        &[tengentsu()],
        vec![cast("teng", "sam.third_eye", "s5", 0.0)],
        vec![
            hit("h2", 2.0, 10_000.0),
            hit("h8", 8.0, 10_000.0),
            hit("h11", 11.0, 10_000.0),
            hit("h12", 12.0, 10_000.0),
        ],
    );
    assert_eq!(taken(&e, "h2", 5), 9_000.0);
    assert_eq!(taken(&e, "h8", 5), 9_000.0);
    // Two plus nine is the last second of the effect, still covered.
    assert_eq!(taken(&e, "h11", 5), 9_000.0);
    assert_eq!(taken(&e, "h12", 5), 10_000.0);
    // Everyone else is untouched.
    assert_eq!(taken(&e, "h8", 2), 10_000.0);
    let s = spans(&e, "teng");
    assert_eq!(
        shape(&s[0]),
        (
            EffectKind::Mitigation,
            "Tengentsu",
            0.0,
            2.0,
            None,
            SpanEnd::Triggered
        )
    );
    assert_eq!(
        shape(&s[1]),
        (
            EffectKind::Mitigation,
            "Tengentsu's Foresight",
            0.0,
            11.0,
            Some(2.0),
            SpanEnd::Natural
        )
    );
    assert!(s[0].counts && s[1].counts);
}

#[test]
fn t8b_hits_on_the_second_of_the_first_hit_are_all_still_covered() {
    let e = evaluate(
        roster_with(5, Job::SAM),
        &[tengentsu()],
        vec![cast("teng", "sam.third_eye", "s5", 0.0)],
        vec![hit("a", 2.0, 10_000.0), hit("b", 2.0, 10_000.0)],
    );
    assert_eq!(taken(&e, "a", 5), 9_000.0);
    assert_eq!(taken(&e, "b", 5), 9_000.0);
}

#[test]
fn t9_a_window_nothing_hit_inside_ends_and_starts_nothing() {
    let e = evaluate(
        roster_with(5, Job::SAM),
        &[tengentsu()],
        vec![cast("teng", "sam.third_eye", "s5", 0.0)],
        vec![hit("late", 5.0, 10_000.0)],
    );
    assert_eq!(taken(&e, "late", 5), 10_000.0);
    let s = spans(&e, "teng");
    assert_eq!((s[0].end, s[0].cause), (4.0, SpanEnd::Natural));
    assert_eq!(
        (s[1].armed_until, s[1].end, s[1].cause),
        (Some(4.0), 4.0, SpanEnd::NotTriggered)
    );
}

#[test]
fn t10_a_regen_that_starts_when_the_barrier_ends() {
    let mut caress = library("whm.divine_caress");
    caress.secondary = vec![SecondaryEffect {
        start: EffectStart::OnTrigger {
            trigger: HitTrigger::BarrierEnded,
            else_at_window_end: false,
        },
        ..SecondaryEffect::at_cast("Divine Aura", EffectKind::Regen, 0.0, 15.0)
    }];
    let types = vec![library("whm.temperance"), caress];
    let casts = || {
        vec![
            cast("temp", "whm.temperance", "s3", 0.0),
            child_of(cast("caress", "whm.divine_caress", "s3", 5.0), "temp"),
        ]
    };
    let quiet = evaluate(standard_roster(), &types, casts(), vec![]);
    let aura = spans(&quiet, "caress").last().unwrap();
    assert_eq!(
        (aura.name.as_str(), aura.armed_until, aura.end),
        ("Divine Aura", Some(15.0), 30.0)
    );
    let hit_at_8 = evaluate(
        standard_roster(),
        &types,
        casts(),
        vec![hit("h", 8.0, 100_000.0)],
    );
    let aura = spans(&hit_at_8, "caress").last().unwrap();
    assert_eq!((aura.armed_until, aura.end), (Some(8.0), 23.0));
}

fn excogitation() -> MitigationType {
    let mut ty = library("sch.excogitation");
    ty.affects = MitAffects::TargetOrSelf;
    ty.secondary = vec![SecondaryEffect {
        ends_on: Some(HitTrigger::HpAtOrBelow(50.0)),
        ..SecondaryEffect::at_cast("Excogitation", EffectKind::PendingHeal, 0.0, 45.0)
    }];
    ty
}

fn excogitation_on(hits: Vec<Hit>) -> EffectSpan {
    let e = evaluate(
        standard_roster(),
        &[excogitation()],
        vec![on(cast("exc", "sch.excogitation", "s2", 0.0), &["s4"])],
        hits,
    );
    spans(&e, "exc")[0].clone()
}

#[test]
fn t11_excogitation_ends_when_its_target_drops_to_half() {
    // x1: 60,000 left, then 45,000.
    let s = excogitation_on(vec![hit("a", 10.0, 40_000.0), hit("b", 20.0, 55_000.0)]);
    assert_eq!((s.start, s.end, s.cause), (0.0, 20.0, SpanEnd::Triggered));
    // x2: exactly half.
    let s = excogitation_on(vec![hit("a", 10.0, 50_000.0)]);
    assert_eq!((s.end, s.cause), (10.0, SpanEnd::Triggered));
    // x4: no hit; it heals when it runs out.
    let s = excogitation_on(vec![]);
    assert_eq!(
        (s.end, s.armed_until, s.cause, s.kind),
        (45.0, Some(45.0), SpanEnd::Expired, EffectKind::PendingHeal)
    );
}

#[test]
fn t11b_a_hit_marked_not_fully_healed_carries_the_hp_before_it() {
    // x3: 40,000 at 10 leaves 60,000; 15,000 at 20 not fully healed leaves 45,000.
    let carried = excogitation_on(vec![
        hit("a", 10.0, 40_000.0),
        hit("b", 20.0, 15_000.0).not_fully_healed(&["s4"]),
    ]);
    assert_eq!((carried.end, carried.cause), (20.0, SpanEnd::Triggered));
    // Without the mark the player is back at full: 85,000.
    let healed = excogitation_on(vec![hit("a", 10.0, 40_000.0), hit("b", 20.0, 15_000.0)]);
    assert_eq!((healed.end, healed.cause), (45.0, SpanEnd::Expired));
}

#[test]
fn a_hit_on_another_player_does_not_trigger_a_threshold_of_the_target() {
    let s = excogitation_on(vec![hit("a", 10.0, 90_000.0).on(&["s5"])]);
    assert_eq!((s.end, s.cause), (45.0, SpanEnd::Expired));
}

#[test]
fn a_cut_short_pending_heal_ends_cut_short() {
    // Seraphism-style early end: the heal does not wait for its 45 s.
    let mut m = on(cast("exc", "sch.excogitation", "s2", 0.0), &["s4"]);
    m.end_after_seconds = Some(8.0);
    let mut ty = excogitation();
    ty.duration_seconds = 45.0;
    let e = evaluate(standard_roster(), &[ty], vec![m], vec![]);
    let s = &spans(&e, "exc")[0];
    // The early end of an instance cuts the effect where it falls.
    assert_eq!((s.end, s.cause), (8.0, SpanEnd::CutShort));
}

// ─── Deployment Tactics takes Galvanize over ────────────────────────────────

fn deployment_types() -> Vec<MitigationType> {
    library_types(&["sch.adloquium", "sch.deployment_tactics"])
}

fn adloquium_then_deployment(crit: bool, deploy_at: f64, hits: Vec<Hit>) -> TimelineEvaluation {
    let mut adlo = on(cast("adlo", "sch.adloquium", "s2", 0.0), &["s0"]);
    adlo.crit = crit;
    evaluate(
        standard_roster(),
        &deployment_types(),
        vec![
            adlo,
            on(
                cast("deploy", "sch.deployment_tactics", "s2", deploy_at),
                &["s0"],
            ),
        ],
        hits,
    )
}

fn pool_of<'e>(e: &'e TimelineEvaluation, id: &str, slot: usize, key: &str) -> &'e PoolOutcome {
    e.per_instance[id]
        .pools
        .iter()
        .find(|p| p.slot_index == slot && p.status_key == key)
        .expect("a pool")
}

#[test]
fn d1_galvanize_ends_on_the_adloquium_and_goes_on_under_deployment_tactics() {
    let e = adloquium_then_deployment(
        false,
        20.0,
        vec![hit("h25", 25.0, 1_000.0), hit("h31", 31.0, 1_000.0)],
    );
    // 540 x 6,490 x 0.0081 = 28,387.26.
    let source = pool_of(&e, "adlo", 0, "galvanize");
    assert_eq!(source.applied_hp, 28_387.0);
    assert_eq!((source.ended_at, source.end), (20.0, PoolEnd::Spread));
    assert_eq!(source.ended_by.as_deref(), Some("deploy"));
    let state = &e.per_instance["deploy"];
    assert_eq!(state.pools.len(), 8);
    assert_eq!(state.pool_action_count, Some(8));
    assert_eq!(state.spread_from_instance_id.as_deref(), Some("adlo"));
    for p in &state.pools {
        assert_eq!(
            (p.applied_hp, p.applied_at, p.ended_at, p.end),
            (28_387.0, 20.0, 30.0, PoolEnd::Expired)
        );
    }
    assert_eq!(taken(&e, "h25", 0), 0.0);
    assert_eq!(taken(&e, "h25", 2), 0.0);
    assert_eq!(e.per_hit["h25"][0].unwrap().active_shields_after, 27_587.0);
    assert_eq!(e.per_hit["h25"][2].unwrap().active_shields_after, 27_387.0);
    assert_eq!(taken(&e, "h31", 0), 800.0);
    assert_eq!(taken(&e, "h31", 2), 1_000.0);
    // Neither end counts as the barrier being replaced or used up by damage.
    assert_eq!(e.per_instance["adlo"].replaced_at(), None);
    assert!(!e.per_instance["adlo"].barrier_ended_by_damage());
}

#[test]
fn d2_a_critical_adloquium_keeps_its_catalyze_and_hands_on_its_galvanize() {
    let e = adloquium_then_deployment(true, 20.0, vec![hit("h25", 25.0, 1_000.0)]);
    let galvanize = pool_of(&e, "adlo", 0, "galvanize");
    assert_eq!(galvanize.applied_hp, 45_420.0);
    assert_eq!((galvanize.ended_at, galvanize.end), (20.0, PoolEnd::Spread));
    let catalyze = pool_of(&e, "adlo", 0, "catalyze");
    assert_eq!(catalyze.applied_hp, 45_420.0);
    assert_eq!((catalyze.ended_at, catalyze.end), (30.0, PoolEnd::Expired));
    // 45,420 - 800 + 45,420.
    assert_eq!(e.per_hit["h25"][0].unwrap().active_shields_after, 90_040.0);
}

#[test]
fn d3_the_copy_takes_what_is_left_and_keeps_the_expiry() {
    let e = adloquium_then_deployment(false, 20.0, vec![hit("h10", 10.0, 10_000.0)]);
    // The tank absorbs 8,000 of the 28,387.
    assert_eq!(taken(&e, "h10", 0), 0.0);
    for p in &e.per_instance["deploy"].pools {
        assert_eq!((p.applied_hp, p.ended_at), (20_387.0, 30.0));
    }
    assert_eq!(e.per_instance["deploy"].pools.len(), 8);
}

#[test]
fn d4_a_deployment_late_in_the_barrier_or_after_it_is_what_it_was() {
    let late = adloquium_then_deployment(false, 28.0, vec![]);
    for p in &late.per_instance["deploy"].pools {
        assert_eq!((p.applied_at, p.ended_at), (28.0, 30.0));
    }
    let gone = adloquium_then_deployment(false, 31.0, vec![]);
    assert!(gone
        .conflicts
        .iter()
        .any(|c| c.kind() == "nothing_to_spread"));
    assert!(gone
        .per_instance
        .get("deploy")
        .is_none_or(|s| s.pools.is_empty()));
    assert_eq!(pool_of(&gone, "adlo", 0, "galvanize").end, PoolEnd::Expired);
}

#[test]
fn d5_the_spans_follow_the_barrier_from_cast_to_cast() {
    let e = adloquium_then_deployment(false, 20.0, vec![]);
    let adlo = spans(&e, "adlo");
    assert_eq!(adlo.len(), 1);
    assert_eq!(
        shape(&adlo[0]),
        (
            EffectKind::Barrier,
            "Galvanize",
            0.0,
            20.0,
            None,
            SpanEnd::Spread
        )
    );
    assert_eq!(adlo[0].continues_on.as_deref(), Some("deploy"));
    assert_eq!(adlo[0].ended_by.as_deref(), Some("deploy"));
    let deploy = spans(&e, "deploy");
    assert_eq!(deploy.len(), 1);
    assert_eq!(
        shape(&deploy[0]),
        (
            EffectKind::Barrier,
            "Galvanize",
            20.0,
            30.0,
            None,
            SpanEnd::Natural
        )
    );
    assert_eq!(deploy[0].continued_from.as_deref(), Some("adlo"));
    assert_eq!(deploy[0].holders.len(), 8);
    assert!(!deploy[0].main);

    let crit = adloquium_then_deployment(true, 20.0, vec![]);
    let adlo = spans(&crit, "adlo");
    assert_eq!(adlo.len(), 2);
    assert_eq!(adlo[0].name, "Galvanize");
    assert_eq!(adlo[0].cause, SpanEnd::Spread);
    assert_eq!(
        shape(&adlo[1]),
        (
            EffectKind::Barrier,
            "Catalyze",
            0.0,
            30.0,
            None,
            SpanEnd::Natural
        )
    );
    assert_eq!(adlo[1].continues_on, None);
}

// ─── Smaller rules ──────────────────────────────────────────────────────────

#[test]
fn an_extended_window_remembers_where_the_extension_begins() {
    let types = library_types(&["ast.horoscope", "ast.helios_conjunction"]);
    let e = evaluate(
        roster_with(3, Job::AST),
        &types,
        vec![
            cast("horo", "ast.horoscope", "s3", 0.0),
            cast("helios", "ast.helios_conjunction", "s3", 4.0),
        ],
        vec![],
    );
    let main = &spans(&e, "horo")[0];
    assert!(main.main);
    assert_eq!(main.end, 34.0);
    assert_eq!(main.extended_from, Some(10.0));
}

#[test]
fn a_cast_whose_window_a_follow_up_cut_ends_cut_short() {
    let types = library_types(&["whm.liturgy_of_the_bell", "whm.liturgy_end"]);
    let e = evaluate(
        standard_roster(),
        &types,
        vec![
            cast("bell", "whm.liturgy_of_the_bell", "s3", 0.0),
            child_of(cast("end", "whm.liturgy_end", "s3", 6.0), "bell"),
        ],
        vec![],
    );
    let main = &spans(&e, "bell")[0];
    assert_eq!((main.end, main.cause), (6.0, SpanEnd::CutShort));
}

#[test]
fn the_span_that_ends_last_decides_the_cause_of_a_party_barrier() {
    // Everyone loses the barrier at 10 except the tanks, who keep a sliver.
    let e = evaluate(
        standard_roster(),
        &consolation_types(),
        consolation_casts(),
        vec![hit("h", 10.0, 10_000.0)],
    );
    let s = &spans(&e, "consolation")[0];
    assert_eq!(s.cause, SpanEnd::Natural);
    assert_eq!(s.ended_by, None);
}

#[test]
fn effects_end_of_nothing_is_none() {
    assert_eq!(effects_end(&[]), None);
}

#[test]
fn an_effect_from_the_cast_is_cut_where_the_cast_is_dispelled_and_one_that_would_start_after_is_left_out(
) {
    let mut ty = damnation();
    ty.secondary = vec![
        SecondaryEffect::at_cast("Regen", EffectKind::Regen, 0.0, 20.0),
        SecondaryEffect::at_cast("Afterglow", EffectKind::Regen, 10.0, 10.0),
    ];
    let types = vec![ty, library("war.shake_it_off")];
    let run = |dispel_at: f64| {
        let e = evaluate(
            standard_roster(),
            &types,
            vec![
                cast("dam", "war.damnation", "s1", 0.0),
                cast("sio", "war.shake_it_off", "s1", dispel_at),
            ],
            vec![],
        );
        spans(&e, "dam")
            .iter()
            .filter(|s| !s.main)
            .map(|s| (s.name.clone(), s.start, s.end))
            .collect::<Vec<_>>()
    };
    // Past the 15 s window nothing cuts them but the dispel.
    assert_eq!(
        run(12.0),
        vec![
            ("Regen".to_string(), 0.0, 12.0),
            ("Afterglow".to_string(), 10.0, 12.0)
        ]
    );
    assert_eq!(run(10.0), vec![("Regen".to_string(), 0.0, 10.0)]);
}
