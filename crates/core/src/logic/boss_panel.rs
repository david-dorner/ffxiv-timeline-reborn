//! Pure rules of the boss ability panel: instance grouping and sorting, the
//! phase-grouped list's header, the name / description / time commit rules and the
//! validation messages of the inline forms. The panel views live in the app crate.

use std::collections::HashMap;

use crate::{
    domain::{
        boss_ability_name::{display_name, AliasDisplay},
        phases::{phase_labels, phase_ordinal_for},
        sanitize_text::normalize_name_for_compare,
        types::{
            round_half_up, BossAbilityInstance, BossAbilityType, DamageType, Phase, TargetPattern,
            MAX_BASE_DAMAGE, MAX_HIT_SPACING_SEC, MAX_TANK_BUSTER_HITS, MIN_HIT_SPACING_SEC,
        },
    },
    logic::timeline_constants::{parse_timecode, seconds_to_timecode},
    util::trim_whitespace,
};

/// The order of the Damage type select's options.
pub const DAMAGE_TYPES: [DamageType; 3] = [
    DamageType::Magical,
    DamageType::Physical,
    DamageType::Unaspected,
];

/// The order of the Pattern select's options.
pub const TARGET_PATTERNS: [TargetPattern; 3] = [
    TargetPattern::Raidwide,
    TargetPattern::Targeted,
    TargetPattern::Stack,
];

/// The Pattern select's options of a tank buster (it is never raidwide).
pub const TANK_BUSTER_PATTERNS: [TargetPattern; 2] =
    [TargetPattern::Targeted, TargetPattern::Stack];

/// The Hits on select's options of a tank buster: `0` hits every tank in the roster,
/// `1` picks the tank(s) per placement.
pub const TANK_BUSTER_TANKS: [&str; 2] = ["both tanks", "chosen per hit"];

/// The Hits field's live validation: a whole number in range.
pub fn tank_hits_valid(n: f64) -> bool {
    n.fract() == 0.0 && (1.0..=f64::from(MAX_TANK_BUSTER_HITS)).contains(&n)
}

/// The Hit spacing field's live validation: whole seconds in range.
pub fn tank_spacing_valid(n: f64) -> bool {
    n.fract() == 0.0 && (MIN_HIT_SPACING_SEC..=MAX_HIT_SPACING_SEC).contains(&n)
}

/// `Name is required.` (the store's `EmptyName` message, also raised by the panel itself).
pub const NAME_REQUIRED: &str = "Name is required.";

/// Boss ability instances grouped by type, each list sorted by
/// `effect_time` (a stable sort).
pub fn instances_by_type(
    instances: &[BossAbilityInstance],
) -> HashMap<String, Vec<BossAbilityInstance>> {
    let mut map: HashMap<String, Vec<BossAbilityInstance>> = HashMap::new();
    for inst in instances {
        map.entry(inst.type_id.clone())
            .or_default()
            .push(inst.clone());
    }
    for list in map.values_mut() {
        list.sort_by(|a, b| {
            a.effect_time
                .partial_cmp(&b.effect_time)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    map
}

/// How the panel lists the ability types. A viewing choice only; the stored order is
/// the `Custom` one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TypeSort {
    /// The order of the timeline's type list (the one the user arranges).
    #[default]
    Custom,
    /// By the earliest placement of each type; types without one come last.
    FirstAppearance,
    /// By official name, ignoring case and accents.
    Alphabetical,
}

/// The options of the Sort select, in order.
pub const TYPE_SORTS: [TypeSort; 3] = [
    TypeSort::Custom,
    TypeSort::FirstAppearance,
    TypeSort::Alphabetical,
];

impl TypeSort {
    /// The select's label.
    pub fn label(self) -> &'static str {
        match self {
            TypeSort::Custom => "Custom order",
            TypeSort::FirstAppearance => "First appearance",
            TypeSort::Alphabetical => "Alphabetical",
        }
    }
}

/// `types` in the order of `sort`; the alphabetical order follows the names shown under
/// `alias_mode`. Ties keep the order of `types`.
pub fn ordered_types<'a>(
    types: &'a [BossAbilityType],
    instances: &[BossAbilityInstance],
    sort: TypeSort,
    alias_mode: AliasDisplay,
) -> Vec<&'a BossAbilityType> {
    let mut list: Vec<&BossAbilityType> = types.iter().collect();
    match sort {
        TypeSort::Custom => {}
        TypeSort::FirstAppearance => {
            let mut first: HashMap<&str, f64> = HashMap::new();
            for inst in instances {
                let slot = first.entry(inst.type_id.as_str()).or_insert(f64::INFINITY);
                *slot = slot.min(inst.effect_time);
            }
            let key =
                |ty: &BossAbilityType| first.get(ty.id.as_str()).copied().unwrap_or(f64::INFINITY);
            list.sort_by(|a, b| key(a).total_cmp(&key(b)));
        }
        TypeSort::Alphabetical => {
            list.sort_by_cached_key(|ty| {
                normalize_name_for_compare(&display_name(&ty.name, ty.alias.as_deref(), alias_mode))
            });
        }
    }
    list
}

/// The types whose name or alias contains `query` (case-insensitive, trimmed); a blank
/// query keeps every type.
pub fn filter_types<'a>(
    types: impl IntoIterator<Item = &'a BossAbilityType>,
    query: &str,
) -> Vec<&'a BossAbilityType> {
    let needle = trim_whitespace(query).to_lowercase();
    types
        .into_iter()
        .filter(|ty| {
            needle.is_empty()
                || ty.name.to_lowercase().contains(&needle)
                || ty
                    .alias
                    .as_deref()
                    .is_some_and(|alias| alias.to_lowercase().contains(&needle))
        })
        .collect()
}

/// Phase-grouped list: shown for an expanded type once the timeline has two or more
/// phases.
pub fn grouped_by_phase(phase_count: usize) -> bool {
    phase_count >= 2
}

/// One section of the phase-grouped instance list.
#[derive(Clone, Debug, PartialEq)]
pub struct PhaseGroup {
    /// 1-based position of the phase in the list.
    pub ordinal: usize,
    /// The phase's label prefix (`P2`, `I1`).
    pub label: String,
    pub phase_name: String,
    pub instances: Vec<BossAbilityInstance>,
}

impl PhaseGroup {
    /// `{name} ({label}) — {count} ability|abilities`.
    pub fn header(&self) -> String {
        phase_group_header(&self.phase_name, &self.label, self.instances.len())
    }
}

/// Sections in phase order; phases without an instance of
/// the type are skipped.
pub fn group_by_phase(instances: &[BossAbilityInstance], phases: &[Phase]) -> Vec<PhaseGroup> {
    let mut by_ordinal: HashMap<usize, Vec<BossAbilityInstance>> = HashMap::new();
    for inst in instances {
        let ordinal = phase_ordinal_for(inst.effect_time, phases).unwrap_or(1);
        by_ordinal.entry(ordinal).or_default().push(inst.clone());
    }
    phases
        .iter()
        .zip(phase_labels(phases))
        .enumerate()
        .filter_map(|(idx, (phase, label))| {
            let ordinal = idx + 1;
            by_ordinal
                .remove(&ordinal)
                .filter(|group| !group.is_empty())
                .map(|group| PhaseGroup {
                    ordinal,
                    label: label.prefix(),
                    phase_name: phase.name.clone(),
                    instances: group,
                })
        })
        .collect()
}

/// The section header text.
pub fn phase_group_header(name: &str, label: &str, count: usize) -> String {
    let noun = if count == 1 { "ability" } else { "abilities" };
    format!("{name} ({label}) — {count} {noun}")
}

/// What committing the type name field does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameEdit {
    /// Same as the stored name: clear the error, store nothing.
    Unchanged,
    /// Blank: show `Name is required.` and restore the stored name.
    Empty,
    /// Hand the trimmed name to the store (it may still reject a duplicate).
    Update(String),
}

/// Commit of the type name field.
pub fn name_edit(draft: &str, current: &str) -> NameEdit {
    let trimmed = trim_whitespace(draft);
    if trimmed == current {
        NameEdit::Unchanged
    } else if trimmed.is_empty() {
        NameEdit::Empty
    } else {
        NameEdit::Update(trimmed.to_string())
    }
}

/// Description field blur: the trimmed text to store, `None` when it equals the stored
/// description (a cleared field is stored as the empty string).
pub fn description_edit(draft: &str, current: Option<&str>) -> Option<String> {
    let trimmed = trim_whitespace(draft);
    (trimmed != current.unwrap_or("")).then(|| trimmed.to_string())
}

/// The Base damage field's live validation.
pub fn base_damage_valid(n: f64) -> bool {
    (0.0..=MAX_BASE_DAMAGE).contains(&n)
}

/// Type fields: rounded half up (the store clamps).
pub fn base_damage_for_update(n: f64) -> f64 {
    round_half_up(n)
}

/// New type form: rounded half up, then clamped to `0..=MAX_BASE_DAMAGE`.
pub fn base_damage_for_form(n: f64) -> f64 {
    MAX_BASE_DAMAGE.min(0.0_f64.max(round_half_up(n)))
}

/// The instance timecode field's live validation: only the upper bound.
pub fn instance_time_valid(n: f64, fight_duration_sec: f64) -> bool {
    n <= fight_duration_sec
}

/// The instance timecode field's commit: clamped to `0..=fight_duration_sec`.
pub fn instance_time_for_update(n: f64, fight_duration_sec: f64) -> f64 {
    fight_duration_sec.min(0.0_f64.max(n))
}

/// Add-placement form save: the time to add, or the message shown under the row.
pub fn check_placement_time(text: &str, fight_duration_sec: f64) -> Result<f64, String> {
    let Some(parsed) = parse_timecode(text) else {
        return Err("Enter a time like 1:30 or 90.".to_string());
    };
    if parsed > fight_duration_sec {
        return Err(format!(
            "Time must be within the fight length ({}).",
            seconds_to_timecode(fight_duration_sec)
        ));
    }
    Ok(parsed)
}

/// The add-placement form's target button: `Targets (2)` / `Pick targets…`.
pub fn targets_button_label(selected: usize) -> String {
    if selected > 0 {
        format!("Targets ({selected})")
    } else {
        "Pick targets…".to_string()
    }
}

/// New type form submit: the trimmed name, or `Name is required.`.
pub fn check_new_name(name: &str) -> Result<String, &'static str> {
    let trimmed = trim_whitespace(name);
    if trimmed.is_empty() {
        Err(NAME_REQUIRED)
    } else {
        Ok(trimmed.to_string())
    }
}

/// New type form submit: the description key is only sent when non-blank.
pub fn new_type_description(description: &str) -> Option<String> {
    let trimmed = trim_whitespace(description);
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::PhaseKind;

    fn inst(id: &str, type_id: &str, time: f64) -> BossAbilityInstance {
        BossAbilityInstance {
            id: id.to_string(),
            type_id: type_id.to_string(),
            effect_time: time,
            target_slot_ids: Vec::new(),
            ..Default::default()
        }
    }

    fn phase(id: &str, start: f64, name: &str) -> Phase {
        Phase {
            id: id.to_string(),
            start_time: start,
            name: name.to_string(),
            kind: Default::default(),
        }
    }

    fn intermission(id: &str, start: f64, name: &str) -> Phase {
        Phase {
            kind: PhaseKind::Intermission,
            ..phase(id, start, name)
        }
    }

    fn named(id: &str, name: &str, alias: Option<&str>) -> BossAbilityType {
        BossAbilityType {
            id: id.to_string(),
            name: name.to_string(),
            base_damage: 0.0,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: alias.map(str::to_string),
            multi_hit: None,
        }
    }

    fn ids(list: &[&BossAbilityType]) -> Vec<String> {
        list.iter().map(|t| t.id.clone()).collect()
    }

    #[test]
    fn instances_group_by_type_and_sort_by_time() {
        let map = instances_by_type(&[
            inst("a", "t1", 30.0),
            inst("b", "t2", 5.0),
            inst("c", "t1", 10.0),
            inst("d", "t1", 10.0),
        ]);
        let ids = |t: &str| -> Vec<&str> { map[t].iter().map(|i| i.id.as_str()).collect() };
        assert_eq!(ids("t1"), ["c", "d", "a"]);
        assert_eq!(ids("t2"), ["b"]);
        assert!(!map.contains_key("t3"));
    }

    #[test]
    fn phase_grouping_needs_two_phases() {
        assert!(!grouped_by_phase(0));
        assert!(!grouped_by_phase(1));
        assert!(grouped_by_phase(2));
    }

    #[test]
    fn groups_follow_phase_order_and_skip_empty_phases() {
        let phases = [
            phase("p1", 0.0, "Adds"),
            phase("p2", 60.0, "Mid-fight"),
            phase("p3", 200.0, "Enrage"),
        ];
        let groups = group_by_phase(
            &[
                inst("late", "t", 250.0),
                inst("early", "t", 5.0),
                inst("late2", "t", 210.0),
            ],
            &phases,
        );
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].ordinal, 1);
        assert_eq!(groups[0].header(), "Adds (P1) — 1 ability");
        assert_eq!(groups[1].ordinal, 3);
        assert_eq!(groups[1].header(), "Enrage (P3) — 2 abilities");
        // Input order inside a group is kept (the caller sorts first).
        assert_eq!(groups[1].instances[0].id, "late");
    }

    #[test]
    fn a_header_uses_the_label_of_its_kind() {
        let phases = [
            phase("p1", 0.0, "Adds"),
            intermission("i1", 60.0, "Interlude"),
            phase("p2", 120.0, "Finale"),
        ];
        let groups = group_by_phase(
            &[
                inst("a", "t", 5.0),
                inst("b", "t", 70.0),
                inst("c", "t", 130.0),
            ],
            &phases,
        );
        let headers: Vec<_> = groups.iter().map(PhaseGroup::header).collect();
        assert_eq!(
            headers,
            [
                "Adds (P1) — 1 ability",
                "Interlude (I1) — 1 ability",
                "Finale (P2) — 1 ability"
            ]
        );
        // Positions stay positional.
        assert_eq!(groups[2].ordinal, 3);
    }

    #[test]
    fn filter_matches_name_or_alias_ignoring_case() {
        let types = [
            named("a", "Void Cleave", None),
            named("b", "Hell's Judgment", Some("Cleave of doom")),
            named("c", "Aquaveil", Some("")),
        ];
        assert_eq!(ids(&filter_types(&types, "  CLEAVE ")), ["a", "b"]);
        assert_eq!(ids(&filter_types(&types, "doom")), ["b"]);
        assert_eq!(ids(&filter_types(&types, "   ")), ["a", "b", "c"]);
        assert!(filter_types(&types, "zzz").is_empty());
    }

    #[test]
    fn custom_order_is_the_array_order() {
        let types = [named("b", "B", None), named("a", "A", None)];
        assert_eq!(
            ids(&ordered_types(
                &types,
                &[],
                TypeSort::Custom,
                AliasDisplay::Official
            )),
            ["b", "a"]
        );
    }

    #[test]
    fn first_appearance_orders_by_earliest_placement() {
        let types = [
            named("none1", "N1", None),
            named("late", "L", None),
            named("early", "E", None),
            named("tie1", "T1", None),
            named("none2", "N2", None),
            named("tie2", "T2", None),
        ];
        let instances = [
            inst("1", "late", 50.0),
            inst("2", "early", 10.0),
            inst("3", "late", 5.0),
            inst("4", "tie2", 20.0),
            inst("5", "tie1", 20.0),
        ];
        assert_eq!(
            ids(&ordered_types(
                &types,
                &instances,
                TypeSort::FirstAppearance,
                AliasDisplay::Official
            )),
            ["late", "early", "tie1", "tie2", "none1", "none2"]
        );
    }

    #[test]
    fn alphabetical_ignores_case_and_keeps_ties_in_array_order() {
        let types = [
            named("z", "zeta", None),
            named("b2", "beta", None),
            named("a", "Alpha", None),
            named("b1", "Beta", None),
        ];
        assert_eq!(
            ids(&ordered_types(
                &types,
                &[],
                TypeSort::Alphabetical,
                AliasDisplay::Official
            )),
            ["a", "b2", "b1", "z"]
        );
    }

    #[test]
    fn alphabetical_follows_the_shown_alias() {
        let types = [
            named("akh", "Akh Morn", Some("Stack")),
            named("zan", "Zantetsuken", Some("Cleave")),
        ];
        let sorted = |mode| ids(&ordered_types(&types, &[], TypeSort::Alphabetical, mode));
        assert_eq!(sorted(AliasDisplay::Official), ["akh", "zan"]);
        assert_eq!(sorted(AliasDisplay::Alias), ["zan", "akh"]);
    }

    #[test]
    fn a_time_before_the_first_phase_belongs_to_it() {
        let phases = [phase("p1", 0.0, "A"), phase("p2", 60.0, "B")];
        let groups = group_by_phase(&[inst("pre", "t", -5.0)], &phases);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].ordinal, 1);
    }

    #[test]
    fn name_commit_rules() {
        assert_eq!(
            name_edit("  Void Cleave ", "Void Cleave"),
            NameEdit::Unchanged
        );
        assert_eq!(name_edit("   ", "Void Cleave"), NameEdit::Empty);
        assert_eq!(
            name_edit(" Crimson Fang ", "Void Cleave"),
            NameEdit::Update("Crimson Fang".into())
        );
    }

    #[test]
    fn description_commit_rules() {
        assert_eq!(description_edit("  hi ", Some("hi")), None);
        assert_eq!(description_edit("", None), None);
        assert_eq!(description_edit("  ", Some("")), None);
        assert_eq!(description_edit("", Some("hi")), Some(String::new()));
        assert_eq!(description_edit(" new ", None), Some("new".into()));
    }

    #[test]
    fn base_damage_rules() {
        assert!(base_damage_valid(0.0));
        assert!(base_damage_valid(MAX_BASE_DAMAGE));
        assert!(!base_damage_valid(-1.0));
        assert!(!base_damage_valid(MAX_BASE_DAMAGE + 1.0));
        assert_eq!(base_damage_for_update(1234.5), 1235.0);
        assert_eq!(base_damage_for_form(-5.0), 0.0);
        assert_eq!(base_damage_for_form(1e12), MAX_BASE_DAMAGE);
    }

    #[test]
    fn instance_time_rules() {
        assert!(instance_time_valid(360.0, 360.0));
        assert!(!instance_time_valid(361.0, 360.0));
        assert!(instance_time_valid(-10.0, 360.0));
        assert_eq!(instance_time_for_update(400.0, 360.0), 360.0);
        assert_eq!(instance_time_for_update(-4.0, 360.0), 0.0);
        assert_eq!(instance_time_for_update(90.0, 360.0), 90.0);
    }

    #[test]
    fn placement_time_messages() {
        assert_eq!(check_placement_time("1:30", 360.0), Ok(90.0));
        assert_eq!(check_placement_time("90", 360.0), Ok(90.0));
        assert_eq!(
            check_placement_time("soon", 360.0),
            Err("Enter a time like 1:30 or 90.".to_string())
        );
        assert_eq!(
            check_placement_time("6:01", 360.0),
            Err("Time must be within the fight length (6:00).".to_string())
        );
        assert_eq!(check_placement_time("6:00", 360.0), Ok(360.0));
    }

    #[test]
    fn target_button_label() {
        assert_eq!(targets_button_label(0), "Pick targets…");
        assert_eq!(targets_button_label(3), "Targets (3)");
    }

    #[test]
    fn new_type_form_validation() {
        assert_eq!(check_new_name("  Aquaveil "), Ok("Aquaveil".to_string()));
        assert_eq!(check_new_name("   "), Err("Name is required."));
        assert_eq!(new_type_description("  "), None);
        assert_eq!(new_type_description(" hi "), Some("hi".into()));
    }
}
