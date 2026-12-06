//! The inspector's lines and controls, read from real evaluations of the bundled
//! library. Roster: s0 SCH, s1 SGE, s2 AST, s3 WHM, s4 WAR, s5 DNC, s6 DRK, s7 BLM, every
//! slot with 200,000 HP and no Mind set (6,490), so one potency is 52.569 HP.

use super::*;
use crate::data::mit_library::get_mit_by_id;
use crate::data::resources::resources_for_job;
use crate::domain::evaluate_timeline::evaluate_timeline;
use crate::domain::types::{
    BossAbilityInstance, BossAbilityType, DamageType, Job, PlayerSlot, TargetPattern, TimelineFile,
    TimelineMetadata, TIMELINE_SCHEMA_VERSION,
};

const SCH: usize = 0;
const SGE: usize = 1;
const AST: usize = 2;
const WHM: usize = 3;
const WAR: usize = 4;
const DNC: usize = 5;
const DRK: usize = 6;

fn roster() -> Roster {
    let jobs = [
        Job::SCH,
        Job::SGE,
        Job::AST,
        Job::WHM,
        Job::WAR,
        Job::DNC,
        Job::DRK,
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

fn m(id: &str, caster: usize, type_id: &str, t: f64, targets: &[usize]) -> MitigationInstance {
    assert!(
        get_mit_by_id(type_id).is_some(),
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

/// A boss hit: (id, second, damage, slots it lands on; none = a raidwide).
type Hit = (&'static str, f64, f64, Vec<usize>);

fn hit(id: &'static str, t: f64, damage: f64, targets: &[usize]) -> Hit {
    (id, t, damage, targets.to_vec())
}

struct Out {
    mits: Vec<MitigationInstance>,
    roster: Roster,
    eval: TimelineEvaluation,
}

fn run(mits: Vec<MitigationInstance>, hits: &[Hit]) -> Out {
    run_with_roster(mits, hits, roster())
}

fn run_with_roster(mits: Vec<MitigationInstance>, hits: &[Hit], roster: Roster) -> Out {
    let (types, instances): (Vec<BossAbilityType>, Vec<BossAbilityInstance>) = hits
        .iter()
        .map(|(id, t, damage, targets)| {
            let ty = BossAbilityType {
                id: format!("type-{id}"),
                name: (*id).into(),
                base_damage: *damage,
                damage_type: DamageType::Magical,
                target_pattern: if targets.is_empty() {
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
                id: (*id).into(),
                type_id: ty.id.clone(),
                effect_time: *t,
                target_slot_ids: targets.iter().map(|s| format!("s{s}")).collect(),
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
            pre_pull_duration_sec: None,
            created_at: String::new(),
            updated_at: String::new(),
        },
        roster: roster.clone(),
        boss_ability_types: types,
        boss_ability_instances: instances,
        mitigation_instances: mits.clone(),
        phases: vec![],
        freeform_notes: vec![],
    };
    let eval = evaluate_timeline(&timeline, &|id| get_mit_by_id(id), &resources_for_job);
    Out { mits, roster, eval }
}

impl Out {
    fn cx(&self) -> InspectorContext<'_, 'static> {
        InspectorContext {
            mits: &self.mits,
            roster: &self.roster,
            evaluation: &self.eval,
            lookup: &|id| get_mit_by_id(id),
            resources: &resources_for_job,
        }
    }

    fn inst(&self, id: &str) -> &MitigationInstance {
        self.mits.iter().find(|m| m.id == id).expect("instance")
    }

    fn lines(&self, id: &str) -> Vec<String> {
        self.cx()
            .lines(self.inst(id))
            .into_iter()
            .map(|l| l.text)
            .collect()
    }

    fn tones(&self, id: &str) -> Vec<LineTone> {
        self.cx()
            .lines(self.inst(id))
            .into_iter()
            .map(|l| l.tone)
            .collect()
    }

    fn shield(&self, id: &str) -> Option<(String, String)> {
        self.cx()
            .shield_text(self.inst(id))
            .map(|s| (s.size, s.breakdown))
    }
}

fn crit(mut m: MitigationInstance) -> MitigationInstance {
    m.crit = true;
    m
}

// ─── Critical heals and primes ──────────────────────────────────────────────

#[test]
fn a_strength_sized_tank_shield_names_its_strength_not_a_percent_of_max_hp() {
    // 400 potency x 6,127 Strength x 0.0085 = 20,832.
    let mut with = roster();
    with[WAR].strength = Some(6_127.0);
    let out = run_with_roster(
        vec![m("bw", WAR, "war.bloodwhetting", 5.0, &[WAR])],
        &[],
        with,
    );
    assert_eq!(
        out.shield("bw"),
        Some((
            "20,832 HP".to_string(),
            "400 potency · Strength 6,127 · ×0.0085".to_string()
        ))
    );
    // Without a Strength the percent stand-in stays, and says so.
    let out = run(vec![m("bw", WAR, "war.bloodwhetting", 5.0, &[WAR])], &[]);
    let (_, breakdown) = out.shield("bw").expect("shield");
    assert_eq!(breakdown, "6% of the caster's max HP");
}

#[test]
fn an_assumed_critical_adloquium_lists_its_catalyze() {
    let out = run(
        vec![crit(m("adlo", SCH, "sch.adloquium", 5.0, &[WAR]))],
        &[],
    );
    assert_eq!(
        out.lines("adlo"),
        ["Critical (assumed)", "Catalyze 45,420 on WAR"]
    );
    // 540 potency x 52.569 x 1.6 = 45,420 on both pools.
    assert_eq!(
        out.shield("adlo"),
        Some((
            "45,420 HP".to_string(),
            "540 potency · Mind 6,490 · ×1.6 critical".to_string()
        ))
    );
}

#[test]
fn recitation_names_itself_as_the_source_and_is_used_up_by_the_cast() {
    let out = run(
        vec![
            m("recitation", SCH, "sch.recitation", 0.0, &[]),
            m("adlo", SCH, "sch.adloquium", 3.0, &[WAR]),
        ],
        &[],
    );
    assert_eq!(
        out.lines("adlo"),
        ["Critical (Recitation)", "Catalyze 45,420 on WAR"]
    );
    assert_eq!(out.lines("recitation"), ["Used by Adloquium at 0:03"]);
    assert_eq!(
        out.cx().crit(out.inst("adlo")),
        Some(CritControl {
            checked: true,
            forced_by: Some("Recitation".to_string())
        })
    );
}

#[test]
fn an_unused_prime_says_so() {
    let out = run(vec![m("recitation", SCH, "sch.recitation", 0.0, &[])], &[]);
    assert_eq!(out.lines("recitation"), ["Not used"]);
}

#[test]
fn a_waived_cost_and_a_gain_show_on_the_gauge_line() {
    let out = run(
        vec![
            m("recitation", SCH, "sch.recitation", 0.0, &[]),
            m("indom", SCH, "sch.indomitability", 3.0, &[]),
        ],
        &[],
    );
    // No Aetherflow is spent, the Faerie Gauge still gains 10.
    assert_eq!(
        out.lines("indom"),
        [
            "Recitation: no Aetherflow cost",
            "Gauge: Faerie Gauge 0 -> 10"
        ]
    );
}

#[test]
fn a_cast_short_on_a_gauge_says_what_it_needs_and_stays_counted() {
    let out = run(vec![m("indom", SCH, "sch.indomitability", 3.0, &[])], &[]);
    assert_eq!(
        out.lines("indom"),
        ["Gauge: needs 1 Aetherflow, has 0 - still counted"]
    );
    assert_eq!(out.tones("indom"), [LineTone::Warn]);
}

#[test]
fn aetherflow_then_a_spender_shows_both_changes() {
    let out = run(
        vec![
            m("af", SCH, "sch.aetherflow_action", 0.0, &[]),
            m("indom", SCH, "sch.indomitability", 3.0, &[]),
        ],
        &[],
    );
    assert_eq!(out.lines("af"), ["Gauge: Aetherflow 0 -> 3"]);
    assert_eq!(
        out.lines("indom"),
        ["Gauge: Aetherflow 3 -> 2, Faerie Gauge 0 -> 10"]
    );
}

#[test]
fn zoe_shows_its_healing_bonus() {
    let out = run(
        vec![
            m("zoe", SGE, "sge.zoe", 0.0, &[]),
            m("diag", SGE, "sge.eukrasian_diagnosis", 3.0, &[WAR]),
        ],
        &[],
    );
    assert_eq!(out.lines("diag"), ["Zoe: +50 %"]);
    assert_eq!(out.lines("zoe"), ["Used by Eukrasian Diagnosis at 0:03"]);
    assert_eq!(
        out.shield("diag").map(|s| s.1).as_deref(),
        Some("540 potency · Mind 6,490 · ×1.5 healing")
    );
}

#[test]
fn emergency_tactics_turns_the_barrier_into_healing() {
    let out = run(
        vec![
            m("et", SCH, "sch.emergency_tactics", 0.0, &[]),
            m("adlo", SCH, "sch.adloquium", 3.0, &[WAR]),
        ],
        &[],
    );
    assert_eq!(
        out.lines("adlo"),
        ["Emergency Tactics: healing instead of a barrier"]
    );
    assert_eq!(out.shield("adlo"), None);
}

// ─── Forms ──────────────────────────────────────────────────────────────────

#[test]
fn a_form_is_named_and_sizes_its_own_barrier() {
    let out = run(
        vec![
            m("seraphism", SCH, "sch.seraphism", 0.0, &[]),
            m("adlo", SCH, "sch.adloquium", 3.0, &[WAR]),
        ],
        &[],
    );
    assert_eq!(out.lines("adlo"), ["Form: Manifestation"]);
    // 648 potency x 52.569 = 34,065.
    assert_eq!(
        out.shield("adlo"),
        Some((
            "34,065 HP".to_string(),
            "648 potency · Mind 6,490".to_string()
        ))
    );
}

// ─── Pools: precedence, replacement, removal, use ───────────────────────────

#[test]
fn a_barrier_a_standing_one_kept_out_says_which_and_why() {
    // A Sage barrier outranks Galvanize whatever the sizes.
    let out = run(
        vec![
            m("diag", SGE, "sge.eukrasian_diagnosis", 0.0, &[WAR]),
            m("adlo", SCH, "sch.adloquium", 3.0, &[WAR]),
        ],
        &[],
    );
    assert_eq!(
        out.lines("adlo"),
        ["No barrier on WAR: Eukrasian Diagnosis takes precedence"]
    );
    assert_eq!(out.shield("adlo"), None);

    // A larger Galvanize of the same Scholar keeps the smaller one out.
    let out = run(
        vec![
            m("adlo", SCH, "sch.adloquium", 0.0, &[WAR]),
            m("conc", SCH, "sch.concitation", 3.0, &[]),
        ],
        &[],
    );
    let conc = out.lines("conc");
    assert_eq!(conc, ["No barrier on WAR: Galvanize is larger"]);
}

#[test]
fn a_replaced_pool_names_the_cast_that_replaced_it() {
    // Concitation's 360 potency on the Warrior is replaced by Adloquium's 540.
    let out = run(
        vec![
            m("conc", SCH, "sch.concitation", 0.0, &[]),
            m("adlo", SCH, "sch.adloquium", 3.0, &[WAR]),
        ],
        &[],
    );
    let lines = out.lines("conc");
    assert_eq!(lines, ["Replaced at 0:03 by Adloquium (WAR)"]);
}

#[test]
fn pepsis_removes_the_eukrasian_barrier_it_names() {
    let out = run(
        vec![
            m("diag", SGE, "sge.eukrasian_diagnosis", 0.0, &[WAR]),
            m("pepsis", SGE, "sge.pepsis", 5.0, &[]),
        ],
        &[],
    );
    assert_eq!(out.lines("diag"), ["Removed at 0:05 by Pepsis"]);
}

#[test]
fn a_used_up_barrier_gives_the_second() {
    let out = run(
        vec![m("diag", SGE, "sge.eukrasian_diagnosis", 0.0, &[WAR])],
        &[hit("h", 4.0, 100_000.0, &[WAR])],
    );
    assert_eq!(out.lines("diag"), ["Used up at 0:04"]);
}

#[test]
fn an_area_barrier_that_ran_out_at_different_times_lists_each() {
    // The Warrior takes a hit that drains his Galvanize at 6; the others keep theirs.
    let out = run(
        vec![m("conc", SCH, "sch.concitation", 0.0, &[])],
        &[hit("h", 6.0, 100_000.0, &[WAR])],
    );
    assert_eq!(out.lines("conc"), ["Used up: WAR 0:06"]);
}

#[test]
fn a_renewing_barrier_counts_its_broken_shields() {
    let hits: Vec<Hit> = [2.0, 4.0, 6.0]
        .into_iter()
        .map(|t| {
            hit(
                ["h2", "h4", "h6"][(t / 2.0) as usize - 1],
                t,
                20_000.0,
                &[WAR],
            )
        })
        .collect();
    let out = run(vec![m("haima", SGE, "sge.haima", 0.0, &[WAR])], &hits);
    assert_eq!(
        out.lines("haima"),
        ["Shields broken: 3 of 6 (0:02, 0:04, 0:06) - 2 stacks left"]
    );
    // Nothing breaks: the whole count is left.
    let out = run(vec![m("haima", SGE, "sge.haima", 0.0, &[WAR])], &[]);
    assert_eq!(
        out.lines("haima"),
        ["Shields broken: 0 of 6 - 5 stacks left"]
    );
}

#[test]
fn deployment_tactics_lists_what_it_spread() {
    // The Dancer takes the hit at full: 45,420 - 20,000 = 25,420 of Galvanize is left to
    // put on all eight slots.
    let out = run(
        vec![
            m("recitation", SCH, "sch.recitation", 0.0, &[]),
            m("adlo", SCH, "sch.adloquium", 1.0, &[DNC]),
            m("deploy", SCH, "sch.deployment_tactics", 5.0, &[DNC]),
        ],
        &[hit("h", 3.0, 20_000.0, &[DNC])],
    );
    assert_eq!(
        out.lines("deploy"),
        ["Spread from DNC: 25,420 HP on 8 slots, until 0:31"]
    );
}

// ─── Windows, counters, markers ─────────────────────────────────────────────

#[test]
fn an_extended_window_names_the_extension_and_its_end() {
    let out = run(
        vec![
            m("horoscope", AST, "ast.horoscope", 50.0, &[]),
            m("helios", AST, "ast.helios_conjunction", 55.0, &[]),
        ],
        &[],
    );
    assert!(out
        .lines("horoscope")
        .contains(&"Horoscope Helios until 1:25".to_string()));
}

#[test]
fn a_follow_up_names_the_cast_that_ended_the_window() {
    let out = run(
        vec![
            m("macro", AST, "ast.macrocosmos", 10.0, &[]),
            child("micro", "macro", AST, "ast.microcosmos", 16.0, &[]),
        ],
        &[],
    );
    assert!(out
        .lines("macro")
        .contains(&"Ended at 0:16 by Microcosmos".to_string()));
}

#[test]
fn a_hit_counter_reports_its_stacks() {
    let hits = [
        hit("h10", 10.0, 50_000.0, &[WHM]),
        hit("h12", 12.0, 50_000.0, &[WHM]),
    ];
    let out = run(
        vec![m("bell", WHM, "whm.liturgy_of_the_bell", 8.0, &[])],
        &hits,
    );
    assert_eq!(out.lines("bell"), ["Stacks used: 2 of 5 - 3 stacks left"]);

    let hits: Vec<Hit> = [10.0, 12.0, 14.0, 16.0, 18.0]
        .into_iter()
        .map(|t| {
            hit(
                ["a", "b", "c", "d", "e"][((t - 10.0) / 2.0) as usize],
                t,
                50_000.0,
                &[WHM],
            )
        })
        .collect();
    let out = run(
        vec![m("bell", WHM, "whm.liturgy_of_the_bell", 8.0, &[])],
        &hits,
    );
    assert_eq!(out.lines("bell"), ["Stacks used: 5 of 5 - ended at 0:18"]);
}

#[test]
fn rising_rhythm_names_the_stacks_and_the_seconds_danced() {
    let out = run(
        vec![
            m("imp", DNC, "dnc.improvisation", 100.0, &[]),
            child("fin", "imp", DNC, "dnc.improvised_finish", 109.0, &[]),
        ],
        &[],
    );
    assert!(out
        .lines("fin")
        .contains(&"Rising Rhythm: 3 stacks (9 s of Improvisation)".to_string()));
    // 8 % of every slot's 200,000 HP at three stacks.
    assert_eq!(
        out.shield("fin"),
        Some((
            "16,000 HP".to_string(),
            "8% of the recipient's max HP".to_string()
        ))
    );
    let out = run(
        vec![
            m("imp", DNC, "dnc.improvisation", 100.0, &[]),
            child("fin", "imp", DNC, "dnc.improvised_finish", 103.0, &[]),
        ],
        &[],
    );
    assert!(out
        .lines("fin")
        .contains(&"Rising Rhythm: 1 stack (3 s of Improvisation)".to_string()));
}

impl Out {
    fn effects(&self, id: &str) -> Vec<Vec<String>> {
        self.cx()
            .effect_lines(self.inst(id))
            .into_iter()
            .map(|e| e.lines)
            .collect()
    }
}

#[test]
fn effects_list_the_windows_and_stop_where_the_cast_does() {
    // Vigilant lasts 20 s although Shadowed Vigil's mitigation lasts 15; it waits for the
    // HP threshold the whole time and, with no hit, heals when it expires.
    let out = run(vec![m("vigil", DRK, "drk.shadowed_vigil", 10.0, &[])], &[]);
    assert_eq!(
        out.effects("vigil"),
        [
            vec!["Shadowed Vigil: 0:10 - 0:25".to_string()],
            vec!["Vigilant: no HP threshold hit, heals when it expires at 0:30".to_string()]
        ]
    );
    // An early end at 16 stops the effects there too.
    let mut vigil = m("vigil", DRK, "drk.shadowed_vigil", 10.0, &[]);
    vigil.end_after_seconds = Some(6.0);
    let out = run(vec![vigil], &[]);
    assert_eq!(
        out.effects("vigil"),
        [
            vec!["Shadowed Vigil: cut short at 0:16".to_string()],
            vec!["Vigilant: cut short at 0:16".to_string()]
        ]
    );
}

#[test]
fn an_hp_threshold_effect_carries_the_note_about_how_hp_is_checked() {
    let out = run(vec![m("vigil", DRK, "drk.shadowed_vigil", 10.0, &[])], &[]);
    let lines = out.cx().effect_lines(out.inst("vigil"));
    assert_eq!(
        lines.iter().map(|l| l.hp_note).collect::<Vec<_>>(),
        [false, true]
    );
    assert_eq!(lines[1].look, PieceLook::Armed);
    assert_eq!(lines[0].look, PieceLook::Mitigation);
    assert!(HP_CHECK_NOTE.contains("boss hits"));
}

#[test]
fn a_barrier_that_hits_used_up_says_so_in_the_effects() {
    let out = run(
        vec![m("adlo", SCH, "sch.adloquium", 1.0, &[DNC])],
        &[hit("h", 6.0, 200_000.0, &[DNC])],
    );
    assert_eq!(
        out.effects("adlo")[0][0],
        "Galvanize: absorbed at 0:06 (5s of 30s)"
    );
}

// ─── Controls ───────────────────────────────────────────────────────────────

#[test]
fn ends_early_shows_the_end_the_cast_reaches_until_one_is_set() {
    let out = run(vec![m("soil", SCH, "sch.sacred_soil", 10.0, &[])], &[]);
    let control = out.cx().ends_early(out.inst("soil")).expect("allowed");
    assert_eq!(
        (control.time, control.is_set, control.hint),
        (25.0, false, None)
    );
}

#[test]
fn a_set_early_end_shows_its_time_and_what_it_does() {
    let mut soil = m("soil", SCH, "sch.sacred_soil", 10.0, &[]);
    soil.end_after_seconds = Some(6.0);
    let out = run(vec![soil], &[]);
    let control = out.cx().ends_early(out.inst("soil")).expect("allowed");
    assert_eq!((control.time, control.is_set), (16.0, true));
    assert_eq!(
        control.hint.as_deref(),
        Some("Everything this cast applied stops at 0:16. The cooldown is not affected.")
    );
}

#[test]
fn an_early_end_before_a_child_says_the_child_is_now_outside() {
    // Neutral Sect lasts 20 s; ending it at 5 s leaves a Sun Sign at 10 s outside.
    let mut sect = m("sect", AST, "ast.neutral_sect", 0.0, &[]);
    sect.end_after_seconds = Some(5.0);
    let out = run(
        vec![sect, child("sun", "sect", AST, "ast.sun_sign", 10.0, &[])],
        &[],
    );
    let control = out.cx().ends_early(out.inst("sect")).expect("allowed");
    assert_eq!(
        control.hint.as_deref(),
        Some(
            "Everything this cast applied stops at 0:05. The cooldown is not affected. \
             Sun Sign at 0:10 is now outside and does nothing."
        )
    );
}

#[test]
fn ends_early_is_not_offered_for_a_held_ability_or_an_effect_with_no_length() {
    let held = run(vec![m("passage", 4, "pld.passage_of_arms", 10.0, &[])], &[]);
    if get_mit_by_id("pld.passage_of_arms").is_some() {
        assert!(held.cx().ends_early(held.inst("passage")).is_none());
    }
    let none = run(
        vec![m("aetherflow", SCH, "sch.aetherflow_action", 10.0, &[])],
        &[],
    );
    assert!(none.cx().ends_early(none.inst("aetherflow")).is_none());
}

#[test]
fn the_typed_time_is_stored_as_seconds_after_the_cast() {
    let out = run(vec![m("soil", SCH, "sch.sacred_soil", 10.0, &[])], &[]);
    assert_eq!(early_end_offset(out.inst("soil"), 16.0), 6.0);
    assert_eq!(early_end_offset(out.inst("soil"), 8.0), -2.0);
}

#[test]
fn applies_to_is_offered_to_party_types_and_to_a_spread() {
    let out = run(
        vec![
            m("soil", SCH, "sch.sacred_soil", 10.0, &[]),
            m("adlo", SCH, "sch.adloquium", 20.0, &[WAR]),
            m("recitation", SCH, "sch.recitation", 30.0, &[]),
            m("deploy", SCH, "sch.deployment_tactics", 40.0, &[WAR]),
        ],
        &[],
    );
    let soil = out.cx().applies_to(out.inst("soil")).expect("party");
    assert!(!soil.limited);
    assert_eq!(
        (soil.selected.len(), soil.summary().as_str()),
        (8, "8 of 8")
    );
    assert!(out.cx().applies_to(out.inst("adlo")).is_none());
    assert!(out.cx().applies_to(out.inst("recitation")).is_none());
    let deploy = out.cx().applies_to(out.inst("deploy")).expect("spread");
    assert_eq!(deploy.kept.as_deref(), Some("s4"));
}

#[test]
fn a_slot_limit_shows_its_slots_in_roster_order() {
    let mut soil = m("soil", SCH, "sch.sacred_soil", 10.0, &[]);
    soil.only_slot_ids = Some(vec!["s6".into(), "s4".into(), "s2".into()]);
    let out = run(vec![soil], &[]);
    let applies = out.cx().applies_to(out.inst("soil")).expect("party");
    assert!(applies.limited);
    assert_eq!(applies.selected, ["s2", "s4", "s6"]);
    assert_eq!(applies.summary(), "3 of 8");
}

#[test]
fn a_spreads_source_slot_stays_selected() {
    let mut deploy = m("deploy", SCH, "sch.deployment_tactics", 40.0, &[WAR]);
    deploy.only_slot_ids = Some(vec!["s5".into()]);
    let out = run(vec![deploy], &[]);
    let applies = out.cx().applies_to(out.inst("deploy")).expect("spread");
    assert_eq!(applies.selected, ["s4", "s5"]);
}

#[test]
fn the_picker_selection_becomes_the_limit() {
    let roster = roster();
    let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(limit_from_selection(&roster, &[]), None);
    assert_eq!(
        limit_from_selection(&roster, &ids(&["s5", "s1"])),
        Some(Some(ids(&["s1", "s5"])))
    );
    let all: Vec<String> = roster.iter().map(|s| s.id.clone()).collect();
    assert_eq!(limit_from_selection(&roster, &all), Some(None));
    // An id that is not a slot does not count.
    assert_eq!(limit_from_selection(&roster, &ids(&["nope"])), None);
}

#[test]
fn the_critical_checkbox_is_offered_only_with_a_crit_rule() {
    let out = run(
        vec![
            crit(m("adlo", SCH, "sch.adloquium", 5.0, &[WAR])),
            m("conc", SCH, "sch.concitation", 10.0, &[]),
            m("soil", SCH, "sch.sacred_soil", 20.0, &[]),
        ],
        &[],
    );
    assert_eq!(
        out.cx().crit(out.inst("adlo")),
        Some(CritControl {
            checked: true,
            forced_by: None
        })
    );
    assert_eq!(
        out.cx().crit(out.inst("conc")),
        Some(CritControl {
            checked: false,
            forced_by: None
        })
    );
    assert_eq!(out.cx().crit(out.inst("soil")), None);
}

#[test]
fn fey_union_offers_the_amount_field_with_the_gauge_it_spends() {
    let mut union = m("union", SCH, "sch.fey_union", 10.0, &[WAR]);
    let out = run(vec![union.clone()], &[]);
    let control = out.cx().amount(out.inst("union")).expect("amount rule");
    assert_eq!(control.label, "Faerie Gauge to spend");
    assert_eq!(control.value, 10);
    assert_eq!(control.range_text(), "10\u{2013}100, steps of 10");
    union.amount = Some(40);
    let out = run(vec![union], &[]);
    assert_eq!(
        out.cx().amount(out.inst("union")).map(|c| c.value),
        Some(40)
    );
    let soil = run(vec![m("soil", SCH, "sch.sacred_soil", 10.0, &[])], &[]);
    assert!(soil.cx().amount(soil.inst("soil")).is_none());
}

#[test]
fn typed_amounts_become_whole_non_negative_numbers() {
    assert_eq!(amount_from_input(40.0), 40);
    assert_eq!(amount_from_input(24.6), 25);
    assert_eq!(amount_from_input(-5.0), 0);
    assert_eq!(amount_from_input(f64::NAN), 0);
    assert_eq!(amount_from_input(1e30), u32::MAX);
}

#[test]
fn a_cast_with_nothing_to_say_has_no_lines() {
    let out = run(vec![m("rampart", WAR, "war.rampart", 10.0, &[])], &[]);
    assert!(out.lines("rampart").is_empty());
    assert!(out.shield("rampart").is_none());
    assert!(out.cx().crit(out.inst("rampart")).is_none());
    assert!(out.cx().amount(out.inst("rampart")).is_none());
    assert!(out.cx().applies_to(out.inst("rampart")).is_none());
    assert!(out.cx().ends_early(out.inst("rampart")).is_some());
}
