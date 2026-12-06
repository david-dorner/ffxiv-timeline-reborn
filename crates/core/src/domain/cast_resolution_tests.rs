//! Tests of the cast resolution, on fixture types. Every cast is made by slot
//! `s2` unless a test says otherwise; the resolution does not look at jobs.

use super::*;
use crate::domain::test_support::{lookup_in, standard_roster};
use crate::domain::types::{FormBarrier, MitForm, Prime, WindowExtension};

fn ty(id: &str, cooldown: f64, duration: f64) -> MitigationType {
    MitigationType {
        id: id.into(),
        name: id.trim_start_matches("t.").into(),
        cooldown_seconds: cooldown,
        duration_seconds: duration,
        ..MitigationType::base()
    }
}

fn form(when: FormRule, name: &str) -> MitForm {
    MitForm {
        when,
        name: name.into(),
        icon: None,
        barrier: FormBarrier::Keep,
        cooldown_seconds: None,
        resource_effects: None,
        wiki_url: None,
    }
}

fn while_active(type_id: &str, name: &str) -> MitForm {
    form(FormRule::WhileActive(type_id.into()), name)
}

fn prime(targets: &[&str], effect: PrimeEffect, base_form_only: bool) -> Prime {
    Prime {
        targets: ids(targets),
        effect,
        base_form_only,
    }
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn gcd(id: &str) -> MitigationType {
    MitigationType {
        gcd: true,
        ..ty(id, 2.5, 30.0)
    }
}

fn follow_up(id: &str, parent: &str) -> MitigationType {
    MitigationType {
        gated_by: Some(parent.into()),
        ends_parent: true,
        ..ty(id, 1.0, 1.0)
    }
}

fn types() -> Vec<MitigationType> {
    vec![
        // Scholar shapes.
        MitigationType {
            locked_out_by: ids(&["t.dissipation"]),
            ..ty("t.seraphism", 180.0, 20.0)
        },
        MitigationType {
            forms: vec![while_active("t.seraphism", "Manifestation")],
            ..gcd("t.adloquium")
        },
        MitigationType {
            forms: vec![while_active("t.seraphism", "Accession")],
            ..gcd("t.concitation")
        },
        MitigationType {
            primes: vec![
                prime(
                    &["t.adloquium", "t.concitation"],
                    PrimeEffect::ForceCrit,
                    true,
                ),
                prime(&["t.indomitability"], PrimeEffect::FreeCost, false),
            ],
            ..ty("t.recitation", 60.0, 15.0)
        },
        ty("t.indomitability", 30.0, 0.0),
        MitigationType {
            primes: vec![prime(
                &["t.adloquium", "t.concitation"],
                PrimeEffect::NoBarrier,
                false,
            )],
            forms: vec![MitForm {
                cooldown_seconds: Some(1.0),
                ..while_active("t.seraphism", "Emergency Tactics")
            }],
            ..ty("t.emergency_tactics", 15.0, 15.0)
        },
        MitigationType {
            locked_out_by: ids(&["t.seraphism", "t.summon_seraph"]),
            ..ty("t.dissipation", 180.0, 30.0)
        },
        MitigationType {
            locked_out_by: ids(&["t.dissipation"]),
            ..ty("t.summon_seraph", 120.0, 22.0)
        },
        MitigationType {
            locked_out_by: ids(&["t.dissipation"]),
            ..ty("t.fey_illumination", 120.0, 20.0)
        },
        MitigationType {
            locked_out_by: ids(&["t.dissipation", "t.summon_seraph"]),
            ..ty("t.fey_blessing", 60.0, 0.0)
        },
        MitigationType {
            locked_out_by: ids(&["t.dissipation", "t.summon_seraph"]),
            ..ty("t.fey_union", 15.0, 0.0)
        },
        // An ordinary gated child: its zone is the parent's 22s.
        MitigationType {
            gated_by: Some("t.summon_seraph".into()),
            ..ty("t.consolation", 30.0, 30.0)
        },
        // Sage shapes.
        MitigationType {
            primes: vec![prime(
                &["t.eukrasian_diagnosis", "t.eukrasian_prognosis"],
                PrimeEffect::HealPct(50.0),
                false,
            )],
            ..ty("t.zoe", 90.0, 30.0)
        },
        gcd("t.eukrasian_diagnosis"),
        gcd("t.eukrasian_prognosis"),
        // Astrologian shapes.
        ty("t.neutral_sect", 120.0, 20.0),
        MitigationType {
            forms: vec![while_active(
                "t.neutral_sect",
                "Aspected Benefic (Neutral Sect)",
            )],
            ..gcd("t.aspected_benefic")
        },
        // An ordinary gated child with its own zone, longer than the parent's window.
        MitigationType {
            gated_by: Some("t.neutral_sect".into()),
            execution_zone_seconds: Some(30.0),
            ..ty("t.sun_sign", 1.0, 15.0)
        },
        MitigationType {
            forms: vec![form(FormRule::Alternate, "Umbral Draw")],
            locked_out_by: ids(&["t.dissipation"]),
            ..ty("t.draw", 55.0, 0.0)
        },
        MitigationType {
            extended_by: Some(WindowExtension {
                triggers: ids(&["t.helios_conjunction", "t.helios"]),
                seconds: 30.0,
                name: "Horoscope Helios".into(),
            }),
            ..ty("t.horoscope", 60.0, 10.0)
        },
        gcd("t.helios_conjunction"),
        follow_up("t.horoscope_activate", "t.horoscope"),
        ty("t.macrocosmos", 180.0, 15.0),
        follow_up("t.microcosmos", "t.macrocosmos"),
        ty("t.earthly_star", 60.0, 20.0),
        follow_up("t.stellar_detonation", "t.earthly_star"),
        // A held ability: 5s floor, 23s maximum.
        MitigationType {
            min_duration_seconds: Some(5.0),
            ..ty("t.held", 120.0, 23.0)
        },
    ]
}

/// A cast of `t.{name}` by s2; the instance id is the name unless given as `id=name`.
fn cast(spec: &str, t: f64) -> MitigationInstance {
    let (id, name) = spec.split_once('=').unwrap_or((spec, spec));
    MitigationInstance {
        id: id.into(),
        type_id: format!("t.{name}"),
        player_slot_id: "s2".into(),
        effect_time: t,
        ..Default::default()
    }
}

fn child(spec: &str, t: f64, parent: &str) -> MitigationInstance {
    MitigationInstance {
        parent_instance_id: Some(parent.into()),
        ..cast(spec, t)
    }
}

fn ending_early(inst: MitigationInstance, after: f64) -> MitigationInstance {
    MitigationInstance {
        end_after_seconds: Some(after),
        ..inst
    }
}

fn resolve(mits: &[MitigationInstance]) -> CastResolution {
    let types = types();
    resolve_casts(
        mits,
        &lookup_in!(&types),
        &standard_roster(),
        &HashSet::new(),
    )
}

fn get<'r>(resolution: &'r CastResolution, id: &str) -> &'r ResolvedCast {
    resolution
        .get(id)
        .unwrap_or_else(|| panic!("{id} not resolved"))
}

/// (end, inclusive, cause) of an instance's window.
fn window(resolution: &CastResolution, id: &str) -> (f64, bool, WindowEndCause) {
    let r = get(resolution, id);
    (r.window_end, r.window_end_inclusive, r.window_end_cause)
}

fn blocked<'r>(resolution: &'r CastResolution, id: &str) -> Option<&'r CastBlock> {
    get(resolution, id).blocked.as_ref()
}

// ─── windows ────────────────────────────────────────────────────────────────

#[test]
fn a_cast_alone_keeps_its_natural_window_and_recast() {
    let r = resolve(&[cast("seraphism", 10.0)]);
    let s = get(&r, "seraphism");
    assert_eq!(
        window(&r, "seraphism"),
        (30.0, true, WindowEndCause::Natural)
    );
    assert_eq!(s.form, 0);
    assert_eq!(s.recast_seconds, 180.0);
    assert!(!s.crit && !s.no_barrier && !s.free_cost);
    assert_eq!(s.heal_factor_from_prime, 1.0);
    assert_eq!(s.blocked, None);
    assert_eq!(
        (s.end_without_follow_up, s.end_without_follow_up_inclusive),
        (30.0, true)
    );
}

#[test]
fn a_held_ability_runs_for_its_held_length() {
    let held = MitigationInstance {
        held_duration_seconds: Some(12.0),
        ..cast("held", 10.0)
    };
    let r = resolve(&[held, cast("floor=held", 200.0)]);
    assert_eq!(window(&r, "held").0, 22.0);
    assert_eq!(window(&r, "floor").0, 205.0);
}

#[test]
fn an_early_end_cuts_the_window_and_one_past_the_natural_end_does_nothing() {
    let r = resolve(&[
        ending_early(cast("a=seraphism", 0.0), 6.0),
        ending_early(cast("b=seraphism", 200.0), 30.0),
        ending_early(cast("c=seraphism", 400.0), 20.0),
        ending_early(cast("d=seraphism", 600.0), 0.0),
        ending_early(cast("e=seraphism", 800.0), -3.0),
    ]);
    assert_eq!(window(&r, "a"), (6.0, false, WindowEndCause::Override));
    assert_eq!(window(&r, "b"), (220.0, true, WindowEndCause::Natural));
    assert_eq!(window(&r, "c"), (420.0, true, WindowEndCause::Natural));
    assert_eq!(window(&r, "d"), (620.0, true, WindowEndCause::Natural));
    assert_eq!(window(&r, "e"), (820.0, true, WindowEndCause::Natural));
}

#[test]
fn excluded_and_unknown_casts_are_absent_and_open_no_window() {
    let types = types();
    let excluded: HashSet<String> = ["dissipation".to_string()].into();
    let mits = [
        cast("dissipation", 0.0),
        cast("fey_illumination", 10.0),
        MitigationInstance {
            type_id: "t.unknown".into(),
            ..cast("stray=seraphism", 5.0)
        },
    ];
    let r = resolve_casts(&mits, &lookup_in!(&types), &standard_roster(), &excluded);
    assert!(r.get("dissipation").is_none());
    assert!(r.get("stray").is_none());
    assert!(!r.is_blocked("dissipation"));
    assert_eq!(blocked(&r, "fey_illumination"), None);
}

// ─── forms ──────────────────────────────────────────────────────────────────

#[test]
fn a_cast_takes_the_form_of_the_window_it_is_made_in() {
    let mits = [
        cast("seraphism", 0.0),
        cast("a=adloquium", 3.0),
        cast("c=concitation", 6.0),
        cast("edge=adloquium", 20.0),
        cast("late=adloquium", 21.0),
    ];
    let r = resolve(&mits);
    assert_eq!(get(&r, "a").form, 1);
    assert_eq!(get(&r, "c").form, 1);
    // The window's natural end still belongs to it.
    assert_eq!(get(&r, "edge").form, 1);
    assert_eq!(get(&r, "late").form, 0);
    let types = types();
    let adloquium = types.iter().find(|t| t.id == "t.adloquium").unwrap();
    assert_eq!(
        resolved_form(adloquium, r.get("a")).map(|f| f.name.as_str()),
        Some("Manifestation")
    );
    assert!(resolved_form(adloquium, r.get("late")).is_none());
    assert!(resolved_form(adloquium, None).is_none());

    // Moving Seraphism away re-forms the casts.
    let mut moved = mits.to_vec();
    moved[0].effect_time = 30.0;
    let r = resolve(&moved);
    for id in ["a", "c", "edge", "late"] {
        assert_eq!(get(&r, id).form, 0, "{id}");
    }
}

#[test]
fn a_form_giving_window_that_ended_early_gives_no_form() {
    let r = resolve(&[
        ending_early(cast("seraphism", 0.0), 4.0),
        cast("in=adloquium", 3.0),
        cast("at=adloquium", 4.0),
        cast("after=concitation", 5.0),
    ]);
    assert_eq!(get(&r, "in").form, 1);
    // A cut end no longer belongs to the window.
    assert_eq!(get(&r, "at").form, 0);
    assert_eq!(get(&r, "after").form, 0);
}

#[test]
fn another_slot_s_window_gives_no_form() {
    let other = MitigationInstance {
        player_slot_id: "s3".into(),
        ..cast("seraphism", 0.0)
    };
    let r = resolve(&[other, cast("adloquium", 3.0)]);
    assert_eq!(get(&r, "adloquium").form, 0);
}

#[test]
fn every_second_cast_alternates_and_the_first_draw_choice_shifts_it() {
    let mits = [
        cast("d1=draw", 5.0),
        cast("d3=draw", 120.0),
        cast("d2=draw", 60.0),
    ];
    let r = resolve(&mits);
    // Time order, not file order.
    assert_eq!(["d1", "d2", "d3"].map(|id| get(&r, id).form), [0, 1, 0]);

    let types = types();
    let mut roster = standard_roster();
    roster[2].first_draw = Some(FirstDraw::Umbral);
    let r = resolve_casts(&mits, &lookup_in!(&types), &roster, &HashSet::new());
    assert_eq!(["d1", "d2", "d3"].map(|id| get(&r, id).form), [1, 0, 1]);
}

#[test]
fn a_blocked_cast_is_not_counted_in_the_alternation() {
    let r = resolve(&[
        cast("d1=draw", 5.0),
        cast("dissipation", 50.0),
        cast("d2=draw", 60.0),
        cast("d3=draw", 120.0),
    ]);
    assert!(matches!(blocked(&r, "d2"), Some(CastBlock::LockedOut(_))));
    assert_eq!(get(&r, "d1").form, 0);
    assert_eq!(get(&r, "d3").form, 1);
}

#[test]
fn a_form_carries_its_own_recast() {
    let r = resolve(&[
        cast("before=emergency_tactics", 0.0),
        cast("seraphism", 20.0),
        cast("during=emergency_tactics", 25.0),
        cast("again=emergency_tactics", 26.0),
        cast("after=emergency_tactics", 50.0),
    ]);
    assert_eq!(get(&r, "before").recast_seconds, 15.0);
    assert_eq!(
        (get(&r, "during").form, get(&r, "during").recast_seconds),
        (1, 1.0)
    );
    assert_eq!(get(&r, "again").recast_seconds, 1.0);
    assert_eq!(
        (get(&r, "after").form, get(&r, "after").recast_seconds),
        (0, 15.0)
    );
    // A form without a recast of its own keeps the type's.
    let r = resolve(&[cast("seraphism", 0.0), cast("adloquium", 3.0)]);
    assert_eq!(
        (
            get(&r, "adloquium").form,
            get(&r, "adloquium").recast_seconds
        ),
        (1, 2.5)
    );
}

#[test]
fn the_first_matching_form_wins() {
    let mut types = types();
    types.push(MitigationType {
        forms: vec![
            while_active("t.neutral_sect", "first"),
            while_active("t.seraphism", "second"),
        ],
        ..gcd("t.two_forms")
    });
    let resolve = |mits: &[MitigationInstance]| {
        resolve_casts(
            mits,
            &lookup_in!(&types),
            &standard_roster(),
            &HashSet::new(),
        )
    };
    let r = resolve(&[cast("seraphism", 0.0), cast("two_forms", 2.0)]);
    assert_eq!(get(&r, "two_forms").form, 2);
    let r = resolve(&[
        cast("seraphism", 0.0),
        cast("neutral_sect", 1.0),
        cast("two_forms", 2.0),
    ]);
    assert_eq!(get(&r, "two_forms").form, 1);
}

// ─── primes ─────────────────────────────────────────────────────────────────

#[test]
fn a_prime_is_used_up_by_the_next_cast_it_lists() {
    let r = resolve(&[
        cast("recitation", 0.0),
        cast("concitation", 2.0),
        cast("adloquium", 5.0),
    ]);
    let c = get(&r, "concitation");
    assert!(c.crit);
    assert_eq!(c.primed_by, ["recitation"]);
    assert_eq!(
        window(&r, "recitation"),
        (2.0, false, WindowEndCause::Consumed)
    );
    assert_eq!(
        get(&r, "recitation").consumed_by,
        Some(("concitation".to_string(), 2.0))
    );
    // Used up: the next cast gets nothing.
    assert!(!get(&r, "adloquium").crit);
    assert!(get(&r, "adloquium").primed_by.is_empty());
}

#[test]
fn a_prime_still_pairs_when_added_after_its_consumer_in_the_same_second() {
    let r = resolve(&[cast("eukrasian_diagnosis", 10.0), cast("zoe", 10.0)]);
    assert_eq!(get(&r, "eukrasian_diagnosis").primed_by, ["zoe"]);
    assert_eq!(
        get(&r, "zoe").consumed_by,
        Some(("eukrasian_diagnosis".to_string(), 10.0))
    );
}

#[test]
fn a_prime_that_ran_out_is_not_used() {
    let r = resolve(&[cast("recitation", 0.0), cast("adloquium", 16.0)]);
    assert!(!get(&r, "adloquium").crit);
    assert_eq!(get(&r, "recitation").consumed_by, None);
    assert_eq!(
        window(&r, "recitation"),
        (15.0, true, WindowEndCause::Natural)
    );
    // The last second of the window still counts.
    let r = resolve(&[cast("recitation", 0.0), cast("adloquium", 15.0)]);
    assert!(get(&r, "adloquium").crit);
}

#[test]
fn a_base_form_only_prime_ignores_a_formed_cast_and_stays_pending() {
    let r = resolve(&[
        cast("seraphism", 0.0),
        cast("recitation", 1.0),
        cast("adloquium", 3.0),
        cast("indomitability", 5.0),
    ]);
    let a = get(&r, "adloquium");
    assert_eq!(a.form, 1);
    assert!(!a.crit);
    assert!(a.primed_by.is_empty());
    let i = get(&r, "indomitability");
    assert!(i.free_cost);
    assert!(!i.crit);
    assert_eq!(
        get(&r, "recitation").consumed_by,
        Some(("indomitability".to_string(), 5.0))
    );
    assert_eq!(
        window(&r, "recitation"),
        (5.0, false, WindowEndCause::Consumed)
    );
}

#[test]
fn a_cast_receives_only_the_effects_of_the_primes_that_list_it() {
    let r = resolve(&[cast("recitation", 0.0), cast("indomitability", 2.0)]);
    let i = get(&r, "indomitability");
    assert!(i.free_cost && !i.crit && !i.no_barrier);
    let r = resolve(&[cast("recitation", 0.0), cast("adloquium", 2.0)]);
    let a = get(&r, "adloquium");
    assert!(a.crit && !a.free_cost);
}

#[test]
fn emergency_tactics_turns_the_next_barrier_spell_into_healing_in_any_form() {
    let r = resolve(&[cast("emergency_tactics", 0.0), cast("adloquium", 2.0)]);
    assert!(get(&r, "adloquium").no_barrier);
    assert_eq!(
        window(&r, "emergency_tactics"),
        (2.0, false, WindowEndCause::Consumed)
    );

    // With Recitation as well: both are used up by the one cast.
    let r = resolve(&[
        cast("recitation", 0.0),
        cast("emergency_tactics", 0.0),
        cast("adloquium", 2.0),
    ]);
    let a = get(&r, "adloquium");
    assert!(a.no_barrier && a.crit);
    assert_eq!(a.primed_by, ["recitation", "emergency_tactics"]);
    assert_eq!(window(&r, "recitation").0, 2.0);
    assert_eq!(window(&r, "emergency_tactics").0, 2.0);

    // Under Seraphism the spell is Manifestation and is still turned.
    let r = resolve(&[
        cast("seraphism", 0.0),
        cast("emergency_tactics", 0.0),
        cast("adloquium", 2.0),
    ]);
    let a = get(&r, "adloquium");
    assert_eq!(a.form, 1);
    assert!(a.no_barrier);
}

#[test]
fn a_healing_prime_multiplies_only_the_cast_that_uses_it() {
    let r = resolve(&[
        cast("zoe", 0.0),
        cast("eukrasian_diagnosis", 2.0),
        cast("eukrasian_prognosis", 5.0),
    ]);
    assert_eq!(get(&r, "eukrasian_diagnosis").heal_factor_from_prime, 1.5);
    assert_eq!(get(&r, "eukrasian_prognosis").heal_factor_from_prime, 1.0);
    assert_eq!(window(&r, "zoe"), (2.0, false, WindowEndCause::Consumed));
}

#[test]
fn at_the_same_second_a_prime_is_used_whatever_the_file_order() {
    let r = resolve(&[cast("recitation", 4.0), cast("adloquium", 4.0)]);
    assert!(get(&r, "adloquium").crit);
    let r = resolve(&[cast("adloquium", 4.0), cast("recitation", 4.0)]);
    assert!(get(&r, "adloquium").crit);
    assert!(get(&r, "recitation").consumed_by.is_some());
}

#[test]
fn a_prime_that_ended_early_is_not_used() {
    let r = resolve(&[
        ending_early(cast("recitation", 0.0), 3.0),
        cast("adloquium", 3.0),
    ]);
    assert!(!get(&r, "adloquium").crit);
    assert_eq!(
        window(&r, "recitation"),
        (3.0, false, WindowEndCause::Override)
    );
}

#[test]
fn a_declared_critical_needs_no_prime() {
    let declared = MitigationInstance {
        crit: true,
        ..cast("adloquium", 3.0)
    };
    let r = resolve(&[declared]);
    assert!(get(&r, "adloquium").crit);
    assert!(get(&r, "adloquium").primed_by.is_empty());
}

// ─── lockouts ───────────────────────────────────────────────────────────────

fn locked_by<'r>(resolution: &'r CastResolution, id: &str) -> Option<&'r str> {
    match blocked(resolution, id) {
        Some(CastBlock::LockedOut(by)) => Some(by),
        other => {
            assert_eq!(other, None, "{id}");
            None
        }
    }
}

#[test]
fn a_cast_inside_a_listed_window_is_locked_out() {
    // Dissipation runs 0 to 30.
    let r = resolve(&[cast("dissipation", 0.0), cast("fey_illumination", 10.0)]);
    assert_eq!(locked_by(&r, "fey_illumination"), Some("dissipation"));
    let r = resolve(&[cast("dissipation", 0.0), cast("fey_illumination", 30.0)]);
    assert_eq!(locked_by(&r, "fey_illumination"), Some("dissipation"));
    let r = resolve(&[cast("dissipation", 0.0), cast("fey_illumination", 31.0)]);
    assert_eq!(locked_by(&r, "fey_illumination"), None);
    let r = resolve(&[cast("dissipation", 0.0), cast("seraphism", 20.0)]);
    assert_eq!(locked_by(&r, "seraphism"), Some("dissipation"));
}

#[test]
fn a_locked_out_cast_locks_nothing_itself() {
    // Summon Seraph runs 100 to 122 and keeps Dissipation out; the blocked
    // Dissipation then does not keep Fey Illumination out.
    let r = resolve(&[
        cast("summon_seraph", 100.0),
        cast("dissipation", 110.0),
        cast("fey_illumination", 115.0),
    ]);
    assert_eq!(locked_by(&r, "dissipation"), Some("summon_seraph"));
    assert_eq!(locked_by(&r, "fey_illumination"), None);
    // The blocked cast keeps the window it would have had, for drawing.
    assert_eq!(
        window(&r, "dissipation"),
        (140.0, true, WindowEndCause::Natural)
    );
    assert!(!get(&r, "dissipation").is_open_at(110.0, 115.0));
}

#[test]
fn the_summon_seraph_window_locks_the_faerie_actions() {
    let r = resolve(&[cast("summon_seraph", 100.0), cast("fey_blessing", 115.0)]);
    assert_eq!(locked_by(&r, "fey_blessing"), Some("summon_seraph"));
    let r = resolve(&[cast("summon_seraph", 100.0), cast("fey_blessing", 123.0)]);
    assert_eq!(locked_by(&r, "fey_blessing"), None);
    let r = resolve(&[cast("summon_seraph", 100.0), cast("fey_union", 105.0)]);
    assert_eq!(locked_by(&r, "fey_union"), Some("summon_seraph"));
    let r = resolve(&[cast("seraphism", 0.0), cast("fey_union", 5.0)]);
    assert_eq!(locked_by(&r, "fey_union"), None);
}

#[test]
fn a_lock_follows_the_shortened_window_and_stays_on_its_slot() {
    let early = ending_early(cast("dissipation", 0.0), 4.0);
    let r = resolve(&[early.clone(), cast("fey_illumination", 3.0)]);
    assert_eq!(locked_by(&r, "fey_illumination"), Some("dissipation"));
    let r = resolve(&[early.clone(), cast("fey_illumination", 4.0)]);
    assert_eq!(locked_by(&r, "fey_illumination"), None);
    let r = resolve(&[early, cast("fey_illumination", 5.0)]);
    assert_eq!(locked_by(&r, "fey_illumination"), None);

    let other = MitigationInstance {
        player_slot_id: "s3".into(),
        ..cast("dissipation", 0.0)
    };
    let r = resolve(&[other, cast("fey_illumination", 10.0)]);
    assert_eq!(locked_by(&r, "fey_illumination"), None);
}

#[test]
fn a_locked_out_cast_uses_no_prime_and_extends_nothing() {
    let mut types = types();
    for t in &mut types {
        if t.id == "t.adloquium" || t.id == "t.helios_conjunction" {
            t.locked_out_by = ids(&["t.dissipation"]);
        }
    }
    let r = resolve_casts(
        &[
            cast("dissipation", 0.0),
            cast("recitation", 1.0),
            cast("horoscope", 1.0),
            cast("adloquium", 3.0),
            cast("helios_conjunction", 5.0),
        ],
        &lookup_in!(&types),
        &standard_roster(),
        &HashSet::new(),
    );
    assert!(r.is_blocked("adloquium") && r.is_blocked("helios_conjunction"));
    assert_eq!(get(&r, "recitation").consumed_by, None);
    assert_eq!(
        window(&r, "horoscope"),
        (11.0, true, WindowEndCause::Natural)
    );
}

// ─── extension ──────────────────────────────────────────────────────────────

#[test]
fn a_trigger_inside_the_window_moves_its_end() {
    let r = resolve(&[cast("horoscope", 50.0)]);
    assert_eq!(
        window(&r, "horoscope"),
        (60.0, true, WindowEndCause::Natural)
    );

    // 55 + 30 = 85.
    let r = resolve(&[cast("horoscope", 50.0), cast("helios_conjunction", 55.0)]);
    assert_eq!(
        window(&r, "horoscope"),
        (85.0, true, WindowEndCause::Extended)
    );
    assert_eq!(get(&r, "horoscope").extended_at, Some(55.0));

    let r = resolve(&[cast("horoscope", 50.0), cast("helios_conjunction", 61.0)]);
    assert_eq!(
        window(&r, "horoscope"),
        (60.0, true, WindowEndCause::Natural)
    );
    assert_eq!(get(&r, "horoscope").extended_at, None);
}

#[test]
fn only_the_first_trigger_extends() {
    let r = resolve(&[
        cast("horoscope", 50.0),
        cast("h1=helios_conjunction", 55.0),
        cast("h2=helios_conjunction", 70.0),
    ]);
    assert_eq!(
        window(&r, "horoscope"),
        (85.0, true, WindowEndCause::Extended)
    );
    assert_eq!(get(&r, "horoscope").extended_at, Some(55.0));
}

#[test]
fn an_early_end_caps_an_extension() {
    // The early end at 8 lies inside the natural 10s.
    let r = resolve(&[
        ending_early(cast("horoscope", 0.0), 8.0),
        cast("helios_conjunction", 5.0),
    ]);
    assert_eq!(
        window(&r, "horoscope"),
        (8.0, false, WindowEndCause::Override)
    );
    // An early end at 20 does nothing to the natural 10s but caps the extended 35.
    let capped = ending_early(cast("horoscope", 0.0), 20.0);
    let r = resolve(std::slice::from_ref(&capped));
    assert_eq!(
        window(&r, "horoscope"),
        (10.0, true, WindowEndCause::Natural)
    );
    let r = resolve(&[capped, cast("helios_conjunction", 5.0)]);
    assert_eq!(
        window(&r, "horoscope"),
        (20.0, false, WindowEndCause::Override)
    );
    assert_eq!(get(&r, "horoscope").extended_at, Some(5.0));
    // A trigger after the early end finds the window closed.
    let r = resolve(&[
        ending_early(cast("horoscope", 0.0), 4.0),
        cast("helios_conjunction", 5.0),
    ]);
    assert_eq!(
        window(&r, "horoscope"),
        (4.0, false, WindowEndCause::Override)
    );
    assert_eq!(get(&r, "horoscope").extended_at, None);
}

// ─── follow-ups and child zones ─────────────────────────────────────────────

#[test]
fn a_follow_up_ends_its_parent_s_window() {
    let r = resolve(&[
        cast("macrocosmos", 100.0),
        child("microcosmos", 106.0, "macrocosmos"),
    ]);
    assert_eq!(blocked(&r, "microcosmos"), None);
    assert_eq!(
        window(&r, "macrocosmos"),
        (106.0, false, WindowEndCause::FollowUp)
    );
    let m = get(&r, "macrocosmos");
    assert_eq!(m.ended_by_follow_up.as_deref(), Some("microcosmos"));
    // Where a follow-up may sit is not moved by the follow-up itself.
    assert_eq!(
        (m.end_without_follow_up, m.end_without_follow_up_inclusive),
        (115.0, true)
    );

    let r = resolve(&[
        cast("earthly_star", 0.0),
        child("stellar_detonation", 12.0, "earthly_star"),
    ]);
    assert_eq!(window(&r, "earthly_star").0, 12.0);
}

#[test]
fn a_follow_up_may_sit_on_the_natural_end_but_not_before_one_second() {
    let outside = |t: f64| {
        let r = resolve(&[
            cast("macrocosmos", 100.0),
            child("microcosmos", t, "macrocosmos"),
        ]);
        (
            blocked(&r, "microcosmos").cloned(),
            window(&r, "macrocosmos").0,
        )
    };
    let gone = Some(CastBlock::OutsideParentWindow("macrocosmos".into()));
    assert_eq!(outside(115.0), (None, 115.0));
    assert_eq!(outside(101.0), (None, 101.0));
    // Outside: the parent keeps its 15s.
    assert_eq!(outside(120.0), (gone.clone(), 115.0));
    assert_eq!(outside(100.5), (gone.clone(), 115.0));
    assert_eq!(outside(90.0), (gone, 115.0));
}

#[test]
fn the_earliest_of_two_follow_ups_wins() {
    let r = resolve(&[
        cast("earthly_star", 0.0),
        child("late=stellar_detonation", 12.0, "earthly_star"),
        child("early=stellar_detonation", 8.0, "earthly_star"),
    ]);
    assert_eq!(blocked(&r, "early"), None);
    assert_eq!(
        blocked(&r, "late"),
        Some(&CastBlock::OutsideParentWindow("earthly_star".into()))
    );
    assert_eq!(
        window(&r, "earthly_star"),
        (8.0, false, WindowEndCause::FollowUp)
    );
    assert_eq!(
        get(&r, "earthly_star").ended_by_follow_up.as_deref(),
        Some("early")
    );
}

#[test]
fn a_follow_up_inside_an_extended_window_ends_it() {
    // Open until 35 when the follow-up arrives at 20.
    let r = resolve(&[
        cast("horoscope", 0.0),
        cast("helios_conjunction", 5.0),
        child("horoscope_activate", 20.0, "horoscope"),
    ]);
    assert_eq!(blocked(&r, "horoscope_activate"), None);
    assert_eq!(
        window(&r, "horoscope"),
        (20.0, false, WindowEndCause::FollowUp)
    );
    let h = get(&r, "horoscope");
    assert_eq!(h.extended_at, Some(5.0));
    assert_eq!(
        (h.end_without_follow_up, h.end_without_follow_up_inclusive),
        (35.0, true)
    );
}

#[test]
fn a_trigger_after_the_follow_up_finds_the_window_closed() {
    let r = resolve(&[
        cast("horoscope", 0.0),
        child("horoscope_activate", 3.0, "horoscope"),
        cast("helios_conjunction", 5.0),
    ]);
    assert_eq!(
        window(&r, "horoscope"),
        (3.0, false, WindowEndCause::FollowUp)
    );
    assert_eq!(get(&r, "horoscope").extended_at, None);
}

#[test]
fn a_follow_up_after_the_parent_s_early_end_is_outside() {
    let r = resolve(&[
        ending_early(cast("horoscope", 0.0), 8.0),
        cast("helios_conjunction", 5.0),
        child("horoscope_activate", 20.0, "horoscope"),
    ]);
    assert_eq!(
        window(&r, "horoscope"),
        (8.0, false, WindowEndCause::Override)
    );
    assert_eq!(
        blocked(&r, "horoscope_activate"),
        Some(&CastBlock::OutsideParentWindow("horoscope".into()))
    );
    // A follow-up before the early end ends the parent sooner.
    let r = resolve(&[
        ending_early(cast("horoscope", 0.0), 8.0),
        child("horoscope_activate", 6.0, "horoscope"),
    ]);
    assert_eq!(
        window(&r, "horoscope"),
        (6.0, false, WindowEndCause::FollowUp)
    );
    let h = get(&r, "horoscope");
    assert_eq!(
        (h.end_without_follow_up, h.end_without_follow_up_inclusive),
        (8.0, false)
    );
}

#[test]
fn a_child_needs_its_own_parent_on_its_own_slot() {
    // No link at all.
    let r = resolve(&[cast("macrocosmos", 100.0), cast("microcosmos", 106.0)]);
    assert_eq!(blocked(&r, "microcosmos"), Some(&CastBlock::NoParent));
    assert_eq!(window(&r, "macrocosmos").0, 115.0);
    // A link to an instance that is gone.
    let r = resolve(&[child("microcosmos", 106.0, "macrocosmos")]);
    assert_eq!(blocked(&r, "microcosmos"), Some(&CastBlock::NoParent));
    // A link to an instance of another type.
    let r = resolve(&[
        cast("earthly_star", 100.0),
        child("microcosmos", 106.0, "earthly_star"),
    ]);
    assert_eq!(blocked(&r, "microcosmos"), Some(&CastBlock::NoParent));
    assert_eq!(window(&r, "earthly_star").0, 120.0);
    // A parent on another slot.
    let elsewhere = MitigationInstance {
        player_slot_id: "s3".into(),
        ..cast("macrocosmos", 100.0)
    };
    let r = resolve(&[elsewhere, child("microcosmos", 106.0, "macrocosmos")]);
    assert_eq!(blocked(&r, "microcosmos"), Some(&CastBlock::NoParent));
}

#[test]
fn a_child_of_a_blocked_parent_is_blocked() {
    let r = resolve(&[
        cast("dissipation", 90.0),
        cast("summon_seraph", 100.0),
        child("consolation", 105.0, "summon_seraph"),
    ]);
    assert_eq!(locked_by(&r, "summon_seraph"), Some("dissipation"));
    assert_eq!(
        blocked(&r, "consolation"),
        Some(&CastBlock::ParentBlocked("summon_seraph".into()))
    );
}

#[test]
fn an_ordinary_child_keeps_its_execution_zone_and_leaves_the_parent_alone() {
    let at = |t: f64| {
        let r = resolve(&[
            cast("neutral_sect", 100.0),
            child("sun_sign", t, "neutral_sect"),
        ]);
        assert_eq!(
            window(&r, "neutral_sect"),
            (120.0, true, WindowEndCause::Natural)
        );
        blocked(&r, "sun_sign").cloned()
    };
    let gone = Some(CastBlock::OutsideParentWindow("neutral_sect".into()));
    // The zone is 30s: from 101 to 129, past the parent's own 20s.
    assert_eq!(at(101.0), None);
    assert_eq!(at(125.0), None);
    assert_eq!(at(129.0), None);
    assert_eq!(at(129.5), gone);
    assert_eq!(at(100.0), gone);

    // Without a zone of its own the parent's length is the zone: 101 to 121.
    let r = resolve(&[
        cast("summon_seraph", 100.0),
        child("in=consolation", 121.0, "summon_seraph"),
        child("out=consolation", 121.5, "summon_seraph"),
    ]);
    assert_eq!(blocked(&r, "in"), None);
    assert_eq!(
        blocked(&r, "out"),
        Some(&CastBlock::OutsideParentWindow("summon_seraph".into()))
    );
}

#[test]
fn an_ordinary_child_at_or_after_the_parent_s_early_end_is_outside() {
    let at = |t: f64, end_after: f64| {
        let r = resolve(&[
            ending_early(cast("neutral_sect", 100.0), end_after),
            child("sun_sign", t, "neutral_sect"),
        ]);
        blocked(&r, "sun_sign").is_some()
    };
    assert!(!at(109.0, 10.0));
    assert!(at(110.0, 10.0));
    assert!(at(112.0, 10.0));
    // An early end past the natural end is none: the zone is untouched.
    assert!(!at(127.0, 25.0));
}
