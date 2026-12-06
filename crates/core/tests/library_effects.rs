//! The effects of the real library entries that wait for an event, and the card
//! hand of the Astrologian, on the whole evaluation. Roster: s0 DRK, s1 WAR, s2
//! SCH, s3 WHM, s4 MNK, s5 DRG, s6 BLM, s7 RDM (a test swaps a slot's job), every
//! slot at 100,000 HP and the default Mind of 6,490. Tanks take 80% of what the
//! mitigation lets through.

use std::collections::HashSet;

use ffxiv_timeline_core::data::mit_library::get_mit_by_id;
use ffxiv_timeline_core::data::resources::resources_for_job;
use ffxiv_timeline_core::domain::cast_resolution::resolve_casts;
use ffxiv_timeline_core::domain::effects::{EffectSpan, SpanEnd};
use ffxiv_timeline_core::domain::evaluate_timeline::{
    evaluate_timeline, resolve_timeline_mits, TimelineEvaluation,
};
use ffxiv_timeline_core::domain::resources::{
    evaluate_resources, in_hand_spans, not_in_hand_message, HandCheck, NotInHand,
};
use ffxiv_timeline_core::domain::types::{
    BossAbilityInstance, BossAbilityType, DamageType, EffectKind, FirstDraw, Job,
    MitigationInstance, PlayerSlot, Roster, TargetPattern, TimelineFile, TimelineMetadata,
    TIMELINE_SCHEMA_VERSION,
};

// ─── Fixtures ───────────────────────────────────────────────────────────────

fn roster(swaps: &[(usize, Job)]) -> Roster {
    let mut jobs = [
        Job::DRK,
        Job::WAR,
        Job::SCH,
        Job::WHM,
        Job::MNK,
        Job::DRG,
        Job::BLM,
        Job::RDM,
    ];
    for (slot, job) in swaps {
        jobs[*slot] = *job;
    }
    let mut i = 0;
    jobs.map(|job| {
        let slot = PlayerSlot::new(format!("s{i}"), job);
        i += 1;
        slot
    })
}

/// A hit of `damage` on everyone, or on the listed slots.
struct Hit {
    at: f64,
    damage: f64,
    targets: Vec<&'static str>,
    not_healed: Vec<&'static str>,
}

fn hit(at: f64, damage: f64) -> Hit {
    Hit {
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

fn cast(id: &str, type_id: &str, slot: usize, at: f64) -> MitigationInstance {
    assert!(get_mit_by_id(type_id).is_some(), "{type_id}");
    MitigationInstance {
        id: id.into(),
        type_id: type_id.into(),
        player_slot_id: format!("s{slot}"),
        effect_time: at,
        ..Default::default()
    }
}

fn on(mut m: MitigationInstance, targets: &[usize]) -> MitigationInstance {
    m.target_slot_ids = targets.iter().map(|s| format!("s{s}")).collect();
    m
}

fn child_of(mut m: MitigationInstance, parent: &str) -> MitigationInstance {
    m.parent_instance_id = Some(parent.into());
    m
}

fn timeline(
    roster: Roster,
    mits: Vec<MitigationInstance>,
    hits: Vec<Hit>,
    pre_pull: Option<f64>,
) -> TimelineFile {
    let mut types = Vec::new();
    let mut instances = Vec::new();
    for (i, h) in hits.into_iter().enumerate() {
        let id = format!("h{i}");
        types.push(BossAbilityType {
            id: format!("type-{id}"),
            name: id.clone(),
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
        });
        instances.push(BossAbilityInstance {
            id,
            type_id: format!("type-h{i}"),
            effect_time: h.at,
            target_slot_ids: h.targets.iter().map(|s| s.to_string()).collect(),
            no_full_heal_slot_ids: h.not_healed.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        });
    }
    TimelineFile {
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
        boss_ability_types: types,
        boss_ability_instances: instances,
        mitigation_instances: mits,
        phases: vec![],
        freeform_notes: vec![],
    }
}

fn evaluate_file(tl: &TimelineFile) -> TimelineEvaluation {
    evaluate_timeline(tl, &|id| get_mit_by_id(id), &|job| resources_for_job(job))
}

fn evaluate(roster: Roster, mits: Vec<MitigationInstance>, hits: Vec<Hit>) -> TimelineEvaluation {
    evaluate_file(&timeline(roster, mits, hits, None))
}

fn taken(e: &TimelineEvaluation, hit: usize, slot: usize) -> f64 {
    e.per_hit[&format!("h{hit}")][slot]
        .expect("the hit landed on the slot")
        .damage_taken_to_hp
}

fn spans<'e>(e: &'e TimelineEvaluation, id: &str) -> &'e [EffectSpan] {
    e.effects.get(id).expect("spans of the instance")
}

/// (kind, name, start, end, armed_until, cause) of a span.
type Shape<'a> = (EffectKind, &'a str, f64, f64, Option<f64>, SpanEnd);

fn shapes<'e>(e: &'e TimelineEvaluation, id: &str) -> Vec<Shape<'e>> {
    spans(e, id)
        .iter()
        .map(|s| {
            (
                s.kind,
                s.name.as_str(),
                s.start,
                s.end,
                s.armed_until,
                s.cause,
            )
        })
        .collect()
}

fn named<'e>(e: &'e TimelineEvaluation, id: &str, name: &str) -> Shape<'e> {
    shapes(e, id)
        .into_iter()
        .find(|s| s.1 == name)
        .expect("span")
}

const MNK: usize = 4;

// ─── Riddle of Earth ────────────────────────────────────────────────────────

#[test]
fn t1_earths_resolve_starts_at_the_hit_that_takes_hp() {
    let e = evaluate(
        roster(&[]),
        vec![cast("roe", "mnk.riddle_of_earth", MNK, 0.0)],
        vec![hit(4.0, 50_000.0)],
    );
    assert_eq!(taken(&e, 0, MNK), 40_000.0);
    assert_eq!(
        shapes(&e, "roe"),
        [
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
}

#[test]
fn t2_without_a_hit_inside_the_window_earths_resolve_never_starts() {
    let quiet = evaluate(
        roster(&[]),
        vec![cast("roe", "mnk.riddle_of_earth", MNK, 0.0)],
        vec![hit(11.0, 50_000.0)],
    );
    assert_eq!(taken(&quiet, 0, MNK), 50_000.0);
    assert_eq!(
        shapes(&quiet, "roe")[1],
        (
            EffectKind::Regen,
            "Earth's Resolve",
            0.0,
            10.0,
            Some(10.0),
            SpanEnd::NotTriggered
        )
    );
}

#[test]
fn t3_a_hit_the_barrier_takes_whole_does_not_start_earths_resolve() {
    // Adloquium is 28,387 on the Monk; 20,000 x 0.8 is 16,000.
    let e = evaluate(
        roster(&[]),
        vec![
            cast("roe", "mnk.riddle_of_earth", MNK, 0.0),
            on(cast("adlo", "sch.adloquium", 2, 0.0), &[MNK]),
        ],
        vec![hit(4.0, 20_000.0)],
    );
    assert_eq!(taken(&e, 0, MNK), 0.0);
    let regen = &spans(&e, "roe")[1];
    assert_eq!(
        (regen.armed_until, regen.end, regen.cause),
        (Some(10.0), 10.0, SpanEnd::NotTriggered)
    );
}

// ─── Damnation ──────────────────────────────────────────────────────────────

#[test]
fn t4_primeval_impulse_starts_on_damage_or_when_damnation_ends() {
    let hit_at_6 = evaluate(
        roster(&[]),
        vec![cast("dam", "war.damnation", 1, 0.0)],
        vec![hit(6.0, 50_000.0)],
    );
    assert_eq!(
        shapes(&hit_at_6, "dam")[1],
        (
            EffectKind::Regen,
            "Primeval Impulse",
            0.0,
            21.0,
            Some(6.0),
            SpanEnd::Natural
        )
    );
    let quiet = evaluate(
        roster(&[]),
        vec![cast("dam", "war.damnation", 1, 0.0)],
        vec![],
    );
    assert_eq!(
        shapes(&quiet, "dam")[1],
        (
            EffectKind::Regen,
            "Primeval Impulse",
            0.0,
            30.0,
            Some(15.0),
            SpanEnd::Natural
        )
    );
}

// ─── Arcane Crest ───────────────────────────────────────────────────────────

#[test]
fn t5_crest_of_time_returned_waits_for_the_barrier_to_be_absorbed() {
    let rpr = roster(&[(5, Job::RPR)]);
    let absorbed = evaluate(
        rpr.clone(),
        vec![cast("crest", "rpr.arcane_crest", 5, 0.0)],
        vec![hit(3.0, 12_000.0)],
    );
    assert_eq!(taken(&absorbed, 0, 5), 2_000.0);
    assert_eq!(
        shapes(&absorbed, "crest")
            .iter()
            .find(|s| s.1 == "Crest of Time Returned")
            .copied(),
        Some((
            EffectKind::Regen,
            "Crest of Time Returned",
            0.0,
            18.0,
            Some(3.0),
            SpanEnd::Natural
        ))
    );
    // 8,000 leaves 2,000 of the 10,000: the pool runs out at 5 without being absorbed.
    let ran_out = evaluate(
        rpr,
        vec![cast("crest", "rpr.arcane_crest", 5, 0.0)],
        vec![hit(3.0, 8_000.0)],
    );
    assert_eq!(taken(&ran_out, 0, 5), 0.0);
    assert_eq!(
        shapes(&ran_out, "crest")
            .iter()
            .find(|s| s.1 == "Crest of Time Returned")
            .copied(),
        Some((
            EffectKind::Regen,
            "Crest of Time Returned",
            0.0,
            5.0,
            Some(5.0),
            SpanEnd::NotTriggered
        ))
    );
}

// ─── Pending heals ──────────────────────────────────────────────────────────

#[test]
fn t6_catharsis_of_corundum_resolves_at_the_hit_that_reaches_half() {
    let gnb = roster(&[(0, Job::GNB)]);
    let buster = |damage: f64| {
        evaluate(
            gnb.clone(),
            vec![on(cast("hoc", "gnb.heart_of_corundum", 0, 0.0), &[0])],
            vec![hit(2.0, damage).on(&["s0"])],
        )
    };
    // 100,000 x 0.85 x 0.85 x 0.8 = 57,800: HP 42,200, at or below half.
    let low = buster(100_000.0);
    assert!((taken(&low, 0, 0) - 57_800.0).abs() < 1e-6);
    let pending = &shapes(&low, "hoc")
        .into_iter()
        .find(|s| s.1 == "Catharsis of Corundum")
        .expect("span");
    assert_eq!(
        (pending.2, pending.3, pending.5),
        (0.0, 2.0, SpanEnd::Triggered)
    );
    // 80,000 -> 46,240: HP 53,760, so it heals when it runs out.
    let high = buster(80_000.0);
    assert!((taken(&high, 0, 0) - 46_240.0).abs() < 1e-6);
    let pending = &shapes(&high, "hoc")
        .into_iter()
        .find(|s| s.1 == "Catharsis of Corundum")
        .expect("span");
    assert_eq!(
        (pending.2, pending.3, pending.5),
        (0.0, 20.0, SpanEnd::Expired)
    );
}

#[test]
fn t7_vigilant_resolves_only_strictly_below_half() {
    let vigil = |damage: f64| {
        evaluate(
            roster(&[]),
            vec![cast("sv", "drk.shadowed_vigil", 0, 0.0)],
            vec![hit(2.0, damage).on(&["s0"])],
        )
    };
    fn vigilant(e: &TimelineEvaluation) -> Shape<'_> {
        named(e, "sv", "Vigilant")
    }
    // 105,000 x 0.6 x 0.8 = 50,400: HP 49,600, strictly below half.
    let low = vigil(105_000.0);
    assert!((taken(&low, 0, 0) - 50_400.0).abs() < 1e-6);
    assert_eq!(
        (vigilant(&low).3, vigilant(&low).5),
        (2.0, SpanEnd::Triggered)
    );
    // 104,000 x 0.48 = 49,920: HP 50,080, it stays until it expires.
    let high = vigil(104_000.0);
    assert!((taken(&high, 0, 0) - 49_920.0).abs() < 1e-6);
    assert_eq!(
        (vigilant(&high).3, vigilant(&high).5),
        (20.0, SpanEnd::Expired)
    );
    // One hit point either side of half: 104,167 x 0.48 leaves 49,999.84, 104,166 leaves 50,000.32.
    let under = vigil(104_167.0);
    assert_eq!(vigilant(&under).5, SpanEnd::Triggered);
    let over = vigil(104_166.0);
    assert_eq!(vigilant(&over).5, SpanEnd::Expired);
}

// ─── Tengentsu ──────────────────────────────────────────────────────────────

fn sam() -> Roster {
    roster(&[(5, Job::SAM)])
}

#[test]
fn t8_tengentsu_covers_the_first_hit_and_its_foresight_the_next_nine_seconds() {
    let e = evaluate(
        sam(),
        vec![cast("te", "sam.third_eye", 5, 0.0)],
        vec![
            hit(2.0, 10_000.0),
            hit(8.0, 10_000.0),
            hit(11.0, 10_000.0),
            hit(12.0, 10_000.0),
        ],
    );
    let all: Vec<f64> = (0..4).map(|i| taken(&e, i, 5)).collect();
    assert_eq!(all, [9_000.0, 9_000.0, 9_000.0, 10_000.0]);
    assert_eq!(
        shapes(&e, "te"),
        [
            (
                EffectKind::Mitigation,
                "Tengentsu",
                0.0,
                2.0,
                None,
                SpanEnd::Triggered
            ),
            (
                EffectKind::Mitigation,
                "Tengentsu's Foresight",
                0.0,
                11.0,
                Some(2.0),
                SpanEnd::Natural
            ),
        ]
    );
}

#[test]
fn t9_a_tengentsu_nothing_hit_inside_ends_and_starts_nothing() {
    let e = evaluate(
        sam(),
        vec![cast("te", "sam.third_eye", 5, 0.0)],
        vec![hit(5.0, 10_000.0)],
    );
    assert_eq!(taken(&e, 0, 5), 10_000.0);
    let spans = shapes(&e, "te");
    assert_eq!(spans[0].3, 4.0);
    assert_eq!(spans[1].5, SpanEnd::NotTriggered);
}

// ─── Divine Caress ──────────────────────────────────────────────────────────

fn temperance_and_caress() -> Vec<MitigationInstance> {
    vec![
        cast("temp", "whm.temperance", 3, 0.0),
        child_of(cast("dc", "whm.divine_caress", 3, 5.0), "temp"),
    ]
}

#[test]
fn t10_divine_aura_starts_when_the_barrier_ends() {
    let quiet = evaluate(roster(&[]), temperance_and_caress(), vec![]);
    fn aura(e: &TimelineEvaluation) -> Shape<'_> {
        named(e, "dc", "Divine Aura")
    }
    // The barrier runs its 10 s from 5 and ends at 15; the aura lasts 15 s more.
    assert_eq!((aura(&quiet).4, aura(&quiet).3), (Some(15.0), 30.0));
    let hit_at_8 = evaluate(
        roster(&[]),
        temperance_and_caress(),
        vec![hit(8.0, 100_000.0)],
    );
    assert_eq!((aura(&hit_at_8).4, aura(&hit_at_8).3), (Some(8.0), 23.0));
}

// ─── Excogitation ───────────────────────────────────────────────────────────

fn excogitation(hits: Vec<Hit>) -> (TimelineEvaluation, EffectSpan) {
    let e = evaluate(
        roster(&[]),
        vec![
            cast("af", "sch.aetherflow_action", 2, 0.0),
            on(cast("ex", "sch.excogitation", 2, 0.0), &[MNK]),
        ],
        hits,
    );
    let span = spans(&e, "ex")[0].clone();
    (e, span)
}

#[test]
fn x1_excogitation_resolves_at_the_hit_that_takes_its_target_to_half() {
    let (_, span) = excogitation(vec![hit(10.0, 40_000.0), hit(20.0, 55_000.0)]);
    assert_eq!(span.name, "Excogitation");
    assert_eq!(
        (span.start, span.end, span.cause),
        (0.0, 20.0, SpanEnd::Triggered)
    );
}

#[test]
fn x2_a_hit_to_exactly_half_resolves_it() {
    let (_, span) = excogitation(vec![hit(10.0, 50_000.0)]);
    assert_eq!((span.end, span.cause), (10.0, SpanEnd::Triggered));
}

#[test]
fn x3_a_hit_marked_not_fully_healed_carries_the_hp_before_it() {
    let (_, carried) = excogitation(vec![
        hit(10.0, 40_000.0),
        hit(20.0, 15_000.0).not_fully_healed(&["s4"]),
    ]);
    assert_eq!((carried.end, carried.cause), (20.0, SpanEnd::Triggered));
    let (_, healed) = excogitation(vec![hit(10.0, 40_000.0), hit(20.0, 15_000.0)]);
    assert_eq!((healed.end, healed.cause), (45.0, SpanEnd::Expired));
}

#[test]
fn x4_without_a_hit_it_heals_when_it_runs_out() {
    let (_, span) = excogitation(vec![]);
    assert_eq!(
        (span.start, span.armed_until, span.end, span.cause),
        (0.0, Some(45.0), 45.0, SpanEnd::Expired)
    );
}

#[test]
fn x5_without_a_target_it_is_blocked_and_spends_no_aetherflow() {
    let e = evaluate(
        roster(&[]),
        vec![
            cast("af", "sch.aetherflow_action", 2, 0.0),
            cast("ex", "sch.excogitation", 2, 1.0),
        ],
        vec![],
    );
    assert!(e.blocked_ids.contains("ex"));
    assert!(e
        .conflicts
        .iter()
        .any(|c| c.kind() == "unset_target" && c.mit_instance_id() == Some("ex")));
    let aetherflow = e.gauges.track(2, "sch.aetherflow").expect("track");
    assert_eq!(aetherflow.value_at(2.0), 3);
}

// ─── Afflatus Misery ────────────────────────────────────────────────────────

#[test]
fn the_blood_lily_is_spent_by_misery_and_refilled_by_the_other_afflatus_casts() {
    let e = evaluate(
        roster(&[]),
        vec![
            cast("m1", "whm.afflatus_misery", 3, 10.0),
            cast("a1", "whm.afflatus_solace", 3, 12.0),
            cast("a2", "whm.afflatus_solace", 3, 14.0),
            cast("a3", "whm.afflatus_solace", 3, 16.0),
            cast("m2", "whm.afflatus_misery", 3, 18.0),
            cast("m3", "whm.afflatus_misery", 3, 20.0),
        ],
        vec![],
    );
    let blood = e.gauges.track(3, "whm.blood_lily").expect("track");
    let at = |t| blood.value_at(t);
    assert_eq!(
        [at(9.0), at(10.0), at(12.0), at(14.0), at(16.0), at(18.0)],
        [3, 0, 1, 2, 3, 0]
    );
    let short: Vec<(&str, &str)> = e
        .conflicts
        .iter()
        .map(|c| (c.kind(), c.message()))
        .collect();
    assert_eq!(
        short,
        [("resource_short", "Not enough Blood Lily: needs 3, has 0")]
    );
    assert_eq!(e.conflicts[0].mit_instance_id(), Some("m3"));
    let lily = e.gauges.track(3, "whm.lily").expect("track");
    assert_eq!(lily.value_at(16.0), 0);
}

// ─── Cards ──────────────────────────────────────────────────────────────────

const AST: usize = 3;

fn astrologian(first: Option<FirstDraw>) -> Roster {
    let mut r = roster(&[(AST, Job::AST)]);
    r[AST].first_draw = first;
    r
}

fn card_conflict(e: &TimelineEvaluation, id: &str) -> Option<String> {
    e.conflicts
        .iter()
        .find(|c| c.kind() == "card_not_in_hand" && c.mit_instance_id() == Some(id))
        .map(|c| c.message().to_string())
}

#[test]
fn c1_a_card_of_the_other_draw_is_blocked_and_the_right_one_counts() {
    let mits = vec![
        cast("draw", "ast.draw", AST, 0.0),
        on(cast("bole", "ast.the_bole", AST, 5.0), &[0]),
        on(cast("spire", "ast.the_spire", AST, 6.0), &[0]),
    ];
    let e = evaluate(astrologian(None), mits.clone(), vec![hit(10.0, 50_000.0)]);
    assert_eq!(
        card_conflict(&e, "bole").as_deref(),
        Some("The Bole is not in hand: the draw at 0:00 was Astral Draw")
    );
    assert!(e.blocked_ids.contains("bole"));
    assert!(card_conflict(&e, "spire").is_none());
    // The Spire is 400 x 6,490 x 0.0081 = 21,028; the Bole's 10% does not count.
    assert!((taken(&e, 0, 0) - (50_000.0 * 0.8 - 21_028.0)).abs() < 1e-6);
    // C8: the surfaces that run no walk leave the Bole out too.
    let tl = timeline(astrologian(None), mits, vec![], None);
    let resolved =
        resolve_timeline_mits(&tl, &|id| get_mit_by_id(id), &|job| resources_for_job(job));
    assert!(resolved.blocked_ids.contains("bole"));
    assert!(resolved.is_blocked("bole") && !resolved.is_blocked("spire"));
    assert!(!resolved.windows.instance.contains_key("bole"));
}

#[test]
fn c2_a_card_cannot_be_played_twice() {
    let e = evaluate(
        astrologian(None),
        vec![
            cast("draw", "ast.draw", AST, 0.0),
            on(cast("s1", "ast.the_spire", AST, 6.0), &[0]),
            on(cast("s2", "ast.the_spire", AST, 8.0), &[0]),
        ],
        vec![],
    );
    assert!(card_conflict(&e, "s1").is_none());
    assert_eq!(
        card_conflict(&e, "s2").as_deref(),
        Some("The Spire is not in hand: already played at 0:06")
    );
    assert!(e.blocked_ids.contains("s2"));
}

#[test]
fn c3_the_second_draw_gives_the_other_pair() {
    let e = evaluate(
        astrologian(None),
        vec![
            cast("d1", "ast.draw", AST, 0.0),
            cast("d2", "ast.draw", AST, 55.0),
            on(cast("bole", "ast.the_bole", AST, 60.0), &[0]),
            on(cast("arrow", "ast.the_arrow", AST, 61.0), &[0]),
        ],
        vec![],
    );
    assert!(card_conflict(&e, "bole").is_none());
    assert_eq!(
        card_conflict(&e, "arrow").as_deref(),
        Some("The Arrow is not in hand: the draw at 0:55 was Umbral Draw")
    );
    // C6: the stretches in which a card is in hand.
    let bole = e.gauges.track(AST, "ast.card_bole").expect("track");
    assert_eq!(in_hand_spans(bole, 600.0), [(55.0, 60.0)]);
    let arrow = e.gauges.track(AST, "ast.card_arrow").expect("track");
    assert_eq!(in_hand_spans(arrow, 600.0), [(0.0, 55.0)]);
}

#[test]
fn c4_umbral_first_pulls_holding_the_astral_pair() {
    let tl = timeline(
        astrologian(Some(FirstDraw::Umbral)),
        vec![
            on(cast("arrow", "ast.the_arrow", AST, -5.0), &[0]),
            cast("draw", "ast.draw", AST, 0.0),
            on(cast("spire", "ast.the_spire", AST, 3.0), &[0]),
        ],
        vec![],
        Some(10.0),
    );
    let e = evaluate_file(&tl);
    assert!(card_conflict(&e, "arrow").is_none());
    assert_eq!(
        card_conflict(&e, "spire").as_deref(),
        Some("The Spire is not in hand: the draw at 0:00 was Umbral Draw")
    );
}

#[test]
fn c4_umbral_first_before_any_draw_names_the_pull_hand() {
    let tl = timeline(
        astrologian(Some(FirstDraw::Umbral)),
        vec![
            on(cast("arrow", "ast.the_arrow", AST, -5.0), &[0]),
            on(cast("bole", "ast.the_bole", AST, 6.0), &[0]),
        ],
        vec![],
        Some(10.0),
    );
    let e = evaluate_file(&tl);
    assert!(card_conflict(&e, "arrow").is_none());
    assert_eq!(
        card_conflict(&e, "bole").as_deref(),
        Some("The Bole is not in hand: you pull holding The Arrow and The Spire (Umbral first)")
    );
}

#[test]
fn c5_a_card_before_any_draw_says_nothing_was_drawn() {
    let e = evaluate(
        astrologian(None),
        vec![on(cast("arrow", "ast.the_arrow", AST, 10.0), &[0])],
        vec![],
    );
    assert_eq!(
        card_conflict(&e, "arrow").as_deref(),
        Some("The Arrow is not in hand: nothing drawn yet")
    );
}

#[test]
fn c9_a_blocked_draw_puts_nothing_in_hand_and_is_not_named() {
    let tl = timeline(
        astrologian(None),
        vec![
            cast("draw", "ast.draw", AST, 0.0),
            on(cast("arrow", "ast.the_arrow", AST, 5.0), &[0]),
        ],
        vec![],
        None,
    );
    let blocked: HashSet<String> = ["draw".to_string()].into();
    let lookup_mit = |id: &str| get_mit_by_id(id);
    let lookup_res = |job: Job| resources_for_job(job);
    let resolution = resolve_casts(&tl.mitigation_instances, &lookup_mit, &tl.roster, &blocked);
    let gauges = evaluate_resources(&tl, &lookup_mit, &lookup_res, &resolution, &blocked);
    let check = HandCheck {
        timeline: &tl,
        lookup_mit_type: &lookup_mit,
        lookup_resources: &lookup_res,
        resolution: &resolution,
        gauges: &gauges,
        blocked: &blocked,
    };
    let why = check.refusal(AST, "ast.card_arrow", 5.0);
    assert_eq!(why, Some(NotInHand::NothingDrawn));
    assert_eq!(
        not_in_hand_message("The Arrow", &why.unwrap()),
        "The Arrow is not in hand: nothing drawn yet"
    );
    // And a card that is in hand has no refusal.
    let no_blocks = HashSet::new();
    let resolution = resolve_casts(
        &tl.mitigation_instances,
        &lookup_mit,
        &tl.roster,
        &no_blocks,
    );
    let gauges = evaluate_resources(&tl, &lookup_mit, &lookup_res, &resolution, &no_blocks);
    let check = HandCheck {
        timeline: &tl,
        lookup_mit_type: &lookup_mit,
        lookup_resources: &lookup_res,
        resolution: &resolution,
        gauges: &gauges,
        blocked: &no_blocks,
    };
    assert_eq!(check.refusal(AST, "ast.card_arrow", 3.0), None);
    assert_eq!(
        check.refusal(AST, "ast.card_bole", 3.0),
        Some(NotInHand::OtherDraw {
            at: 0.0,
            draw_name: "Astral Draw".into()
        })
    );
}

// ─── Gauge data ─────────────────────────────────────────────────────────────

#[test]
fn every_gauge_icon_is_an_asset_that_exists() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../app/assets/mits");
    for job in Job::ALL {
        for def in resources_for_job(*job) {
            let path = format!("{dir}/{}.png", def.icon);
            assert!(
                std::path::Path::new(&path).exists(),
                "{}: {path} is missing",
                def.id
            );
        }
    }
}

#[test]
fn excogitation_and_afflatus_misery_are_hidden_by_default() {
    for id in ["sch.excogitation", "whm.afflatus_misery"] {
        let ty = get_mit_by_id(id).expect(id);
        assert!(ty.default_hidden, "{id} is shown by default");
    }
}
