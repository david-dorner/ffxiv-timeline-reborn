//! AST mitigation kit, FFXIV 7.x (Dawntrail), level 100 values.
//! Aspected Benefic and Helios Conjunction are ordinary GCD casts that gain a
//! potency barrier while Neutral Sect is active. Of the cards, The Bole carries
//! damage mit, The Spire a potency barrier and The Arrow a received-healing
//! modifier; a card can be played only while the last Draw left it in hand.
//! Horoscope is extended by Helios, and Macrocosmos, Horoscope and Earthly Star
//! can each be ended early by their own follow-up. Plain heals are not modeled.
//! Utility entries (planner anchors, 0% mit): Macrocosmos, Horoscope, Earthly
//! Star, the follow-ups, Draw and the markers.
//!
//! Entry order is the default sub-lane order: Draw first, then the cards, then the
//! rest.

use crate::data::mit_library::statuses;
use crate::domain::types::{
    Barrier, EffectKind, FormBarrier, FormRule, HealDirection, HealModifier, Job, Mechanic,
    MitAffects, MitForm, MitPerType, MitigationType, ResourceEffect, ResourceOp, SecondaryEffect,
    WindowExtension,
};

const NEUTRAL_SECT: &str = "ast.neutral_sect";
const CARD_ARROW: &str = "ast.card_arrow";
const CARD_SPIRE: &str = "ast.card_spire";
const CARD_BOLE: &str = "ast.card_bole";
const CARD_EWER: &str = "ast.card_ewer";

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|id| id.to_string()).collect()
}

fn card_effect(resource: &str, op: ResourceOp) -> ResourceEffect {
    ResourceEffect {
        resource: resource.into(),
        op,
        not_during: Vec::new(),
    }
}

/// Playing a card uses up the one copy the last Draw left in hand.
fn play(card: &str) -> Vec<ResourceEffect> {
    vec![card_effect(card, ResourceOp::Spend(1))]
}

/// A Draw puts its two mitigation cards in hand (`held`) and clears the other
/// pair, whatever was left unplayed.
fn draw_effects(held: [&str; 2], cleared: [&str; 2]) -> Vec<ResourceEffect> {
    held.iter()
        .map(|c| card_effect(c, ResourceOp::Set(1)))
        .chain(cleared.iter().map(|c| card_effect(c, ResourceOp::Set(0))))
        .collect()
}

/// The shape a healing GCD takes under Neutral Sect: a barrier that lasts the
/// type's duration. The base potency is enlarged by Neutral Sect's own +20%
/// healing modifier to the game's 750 and 375.
fn neutral_sect_form(name: &str, barrier: Barrier) -> MitForm {
    MitForm {
        when: FormRule::WhileActive(NEUTRAL_SECT.into()),
        name: name.into(),
        icon: None,
        barrier: FormBarrier::Replace(Box::new(barrier)),
        cooldown_seconds: None,
        resource_effects: None,
        wiki_url: None,
    }
}

/// A one-use follow-up that ends its parent's effect early.
fn follow_up(id: &str, name: &str, wiki: &str, parent: &str, cooldown: f64) -> MitigationType {
    MitigationType {
        id: id.into(),
        name: name.into(),
        job: Job::AST,
        cooldown_seconds: cooldown,
        duration_seconds: 0.0,
        mitigation_per_type: MitPerType::NONE,
        affects: MitAffects::None_,
        max_charges: 1,
        mechanic: Mechanic::Utility,
        gated_by: Some(parent.into()),
        wiki_url: format!("https://ffxiv.consolegameswiki.com/wiki/{wiki}"),
        ends_parent: true,
        manual_child: true,
        ..MitigationType::base()
    }
}

pub fn mits() -> Vec<MitigationType> {
    vec![
        MitigationType {
            id: "ast.draw".into(),
            name: "Draw".into(),
            job: Job::AST,
            cooldown_seconds: 55.0,
            duration_seconds: 0.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::None_,
            max_charges: 1,
            mechanic: Mechanic::Utility,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Astral_Draw".into(),
            // The two draws alternate on one recast: this is Astral Draw, the form
            // is Umbral Draw. A new draw replaces whatever cards were left unplayed.
            resource_effects: draw_effects([CARD_ARROW, CARD_SPIRE], [CARD_BOLE, CARD_EWER]),
            forms: vec![MitForm {
                when: FormRule::Alternate,
                name: "Umbral Draw".into(),
                icon: None,
                barrier: FormBarrier::Keep,
                cooldown_seconds: None,
                resource_effects: Some(draw_effects(
                    [CARD_BOLE, CARD_EWER],
                    [CARD_ARROW, CARD_SPIRE],
                )),
                wiki_url: Some("https://ffxiv.consolegameswiki.com/wiki/Umbral_Draw".into()),
            }],
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.the_spire".into(),
            name: "The Spire".into(),
            job: Job::AST,
            cooldown_seconds: 1.0,
            duration_seconds: 30.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::TargetOrSelf,
            max_charges: 1,
            mechanic: Mechanic::Mit,
            barrier: Some(Barrier::potency(400.0).with_status(statuses::the_spire())),
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/The_Spire".into(),
            resource_effects: play(CARD_SPIRE),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.the_arrow".into(),
            name: "The Arrow".into(),
            job: Job::AST,
            cooldown_seconds: 1.0,
            duration_seconds: 15.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::TargetOrSelf,
            max_charges: 1,
            mechanic: Mechanic::Mit,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/The_Arrow".into(),
            heal_modifier: Some(HealModifier {
                direction: HealDirection::Received,
                pct: 10.0,
                gcd_only: false,
            }),
            resource_effects: play(CARD_ARROW),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.the_bole".into(),
            name: "The Bole".into(),
            job: Job::AST,
            cooldown_seconds: 1.0,
            duration_seconds: 15.0,
            mitigation_per_type: MitPerType::with_all(10.0),
            affects: MitAffects::TargetOrSelf,
            max_charges: 1,
            mechanic: Mechanic::Mit,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/The_Bole".into(),
            resource_effects: play(CARD_BOLE),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.the_ewer".into(),
            name: "The Ewer".into(),
            job: Job::AST,
            cooldown_seconds: 1.0,
            duration_seconds: 15.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::TargetOrSelf,
            max_charges: 1,
            mechanic: Mechanic::Utility,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/The_Ewer".into(),
            reference_notes: Some(vec!["Regen of 200 potency; the healing is not modeled.".into()]),
            resource_effects: play(CARD_EWER),
            secondary: vec![SecondaryEffect::at_cast("The Ewer regen", EffectKind::Regen, 0.0, 15.0)],
            default_hidden: true,
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.helios_conjunction".into(),
            name: "Helios Conjunction".into(),
            job: Job::AST,
            cooldown_seconds: 2.5,
            duration_seconds: 30.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::Party,
            max_charges: 1,
            mechanic: Mechanic::Mit,
            gcd: true,
            forms: vec![neutral_sect_form(
                "Helios Conjunction (Neutral Sect)",
                Barrier::potency(312.5).with_status(statuses::neutral_sect()),
            )],
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Helios_Conjunction".into(),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.aspected_benefic".into(),
            name: "Aspected Benefic".into(),
            job: Job::AST,
            cooldown_seconds: 2.5,
            duration_seconds: 30.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::TargetOrSelf,
            max_charges: 1,
            mechanic: Mechanic::Mit,
            gcd: true,
            forms: vec![neutral_sect_form(
                "Aspected Benefic (Neutral Sect)",
                Barrier::potency(625.0).with_status(statuses::neutral_sect()),
            )],
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Aspected_Benefic".into(),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.celestial_opposition".into(),
            name: "Celestial Opposition".into(),
            job: Job::AST,
            cooldown_seconds: 60.0,
            duration_seconds: 15.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::None_,
            max_charges: 1,
            mechanic: Mechanic::Utility,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Celestial_Opposition".into(),
            reference_notes: Some(vec!["Heal only.".into()]),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.collective_unconscious".into(),
            name: "Collective Unconscious".into(),
            job: Job::AST,
            cooldown_seconds: 60.0,
            duration_seconds: 10.0,
            mitigation_per_type: MitPerType::with_all(10.0),
            affects: MitAffects::Party,
            max_charges: 1,
            mechanic: Mechanic::Mit,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Collective_Unconscious".into(),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.earthly_star".into(),
            name: "Earthly Star".into(),
            job: Job::AST,
            cooldown_seconds: 60.0,
            duration_seconds: 20.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::None_,
            max_charges: 1,
            mechanic: Mechanic::Utility,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Earthly_Star".into(),
            reference_notes: Some(vec![
                "The detonation heals 540 potency before 10 s and 720 after; the healing is not modeled."
                    .into(),
            ]),
            secondary: vec![SecondaryEffect::at_cast("Giant Dominance", EffectKind::Window, 10.0, 10.0)],
            ..MitigationType::base()
        },
        follow_up(
            "ast.stellar_detonation",
            "Stellar Detonation",
            "Stellar_Detonation",
            "ast.earthly_star",
            3.0,
        ),
        MitigationType {
            id: NEUTRAL_SECT.into(),
            name: "Neutral Sect".into(),
            job: Job::AST,
            cooldown_seconds: 120.0,
            duration_seconds: 20.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::Party,
            max_charges: 1,
            mechanic: Mechanic::Mit,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Neutral_Sect".into(),
            heal_modifier: Some(HealModifier {
                direction: HealDirection::Given,
                pct: 20.0,
                gcd_only: true,
            }),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.sun_sign".into(),
            name: "Sun Sign".into(),
            job: Job::AST,
            // vestigial — `gated_by` handles placement; CD mirrors the parent's.
            cooldown_seconds: 120.0,
            duration_seconds: 15.0,
            mitigation_per_type: MitPerType::with_all(10.0),
            affects: MitAffects::Party,
            max_charges: 1,
            mechanic: Mechanic::Mit,
            gated_by: Some(NEUTRAL_SECT.into()),
            // 30s execution zone — exceeds Neutral Sect's 20s active by 10s. The
            // Suntouched buff is what gates the cast and outlives its parent.
            execution_zone_seconds: Some(30.0),
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Sun_Sign".into(),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.macrocosmos".into(),
            name: "Macrocosmos".into(),
            job: Job::AST,
            cooldown_seconds: 180.0,
            duration_seconds: 15.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::Party,
            max_charges: 1,
            mechanic: Mechanic::Utility,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Macrocosmos".into(),
            ..MitigationType::base()
        },
        follow_up(
            "ast.microcosmos",
            "Microcosmos",
            "Microcosmos",
            "ast.macrocosmos",
            1.0,
        ),
        MitigationType {
            id: "ast.horoscope".into(),
            name: "Horoscope".into(),
            job: Job::AST,
            cooldown_seconds: 60.0,
            duration_seconds: 10.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::None_,
            max_charges: 1,
            mechanic: Mechanic::Utility,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Horoscope".into(),
            reference_notes: Some(vec![
                "Heals 200 potency when it ends or is read, 400 as Horoscope Helios; the healing is not modeled."
                    .into(),
            ]),
            extended_by: Some(WindowExtension {
                triggers: ids(&["ast.helios_conjunction", "ast.helios"]),
                seconds: 30.0,
                name: "Horoscope Helios".into(),
            }),
            ..MitigationType::base()
        },
        follow_up(
            "ast.horoscope_activate",
            "Horoscope (activate)",
            "Horoscope_(2)",
            "ast.horoscope",
            1.0,
        ),
        MitigationType {
            id: "ast.exaltation".into(),
            name: "Exaltation".into(),
            job: Job::AST,
            cooldown_seconds: 60.0,
            duration_seconds: 8.0,
            mitigation_per_type: MitPerType::with_all(10.0),
            affects: MitAffects::TargetOrSelf,
            max_charges: 1,
            mechanic: Mechanic::Mit,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Exaltation".into(),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.celestial_intersection".into(),
            name: "Celestial Intersection".into(),
            job: Job::AST,
            cooldown_seconds: 30.0,
            duration_seconds: 30.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::TargetOrSelf,
            max_charges: 2,
            mechanic: Mechanic::Mit,
            barrier: Some(Barrier::potency(400.0).with_status(statuses::intersection())),
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Celestial_Intersection".into(),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.essential_dignity".into(),
            name: "Essential Dignity".into(),
            job: Job::AST,
            cooldown_seconds: 40.0,
            duration_seconds: 0.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::None_,
            max_charges: 3,
            mechanic: Mechanic::Utility,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Essential_Dignity".into(),
            reference_notes: Some(vec!["Heal only.".into()]),
            ..MitigationType::base()
        },
        MitigationType {
            id: "ast.helios".into(),
            name: "Helios".into(),
            job: Job::AST,
            cooldown_seconds: 2.5,
            duration_seconds: 0.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::None_,
            max_charges: 1,
            mechanic: Mechanic::Utility,
            gcd: true,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Helios".into(),
            reference_notes: Some(vec![
                "Heal only. 400 potency. Here it extends a running Horoscope.".into(),
            ]),
            default_hidden: true,
            ..MitigationType::base()
        },
    ]
}
