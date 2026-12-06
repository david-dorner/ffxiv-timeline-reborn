//! App-global Share options. The content toggles for the Share -> Discord digest
//! (attribution, which ability fields, show-uncovered, etc.). A personal
//! authoring preference -- NOT part of any TimelineFile, persisted to its own
//! AppData file (`share-options.json`). The Slice/range is fight-specific and
//! stays modal-local, never here. The `ShareOptions` shape lives with the
//! preference (the options are exactly the digest renderer's parameters) and
//! the renderer imports it.
//! See CONTEXT.md -> "Share".

use crate::domain::boss_ability_name::AliasDisplay;
use crate::json::Json;

/// File name in the AppData directory.
pub const SHARE_OPTIONS_FILE: &str = "share-options.json";

/// How a mit's caster is labelled in the digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareAttribution {
    Job,
    Name,
    Both,
    None_,
}

impl ShareAttribution {
    pub const ALL: &'static [ShareAttribution] = &[
        ShareAttribution::Job,
        ShareAttribution::Name,
        ShareAttribution::Both,
        ShareAttribution::None_,
    ];

    /// The string used in the JSON file.
    pub const fn as_str(self) -> &'static str {
        match self {
            ShareAttribution::Job => "job",
            ShareAttribution::Name => "name",
            ShareAttribution::Both => "both",
            ShareAttribution::None_ => "none",
        }
    }

    pub fn parse(s: &str) -> Option<ShareAttribution> {
        Self::ALL.iter().copied().find(|a| a.as_str() == s)
    }
}

/// Persisted, app-global content options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShareOptions {
    pub attribution: ShareAttribution,
    pub show_damage_type: bool,
    pub show_target_pattern: bool,
    pub show_damage: bool,
    pub show_uncovered: bool,
    pub include_hidden_slots: bool,
    pub list_each_mit_once: bool,
    pub header_title: bool,
    pub header_range: bool,
    pub header_roster: bool,
    pub group_by_phase: bool,
    /// List only the mitigation that covers someone besides its caster.
    pub group_mitigation_only: bool,
    /// Leave the tank busters out.
    pub hide_tank_busters: bool,
    /// List every hit of a multi-hit ability (otherwise only the first, with its count).
    pub all_hits: bool,
    /// Name a cast's lead time when it is made long before the hit.
    pub show_lead_time: bool,
    /// Which of an ability's names the digest shows.
    pub alias_display: AliasDisplay,
}

/// Defaults reproduce the exact standard digest, so a never-touched
/// config produces today's output.
pub const DEFAULT_SHARE_OPTIONS: ShareOptions = ShareOptions {
    attribution: ShareAttribution::Job,
    show_damage_type: true,
    show_target_pattern: false,
    show_damage: false,
    show_uncovered: false,
    include_hidden_slots: false,
    list_each_mit_once: false,
    header_title: true,
    header_range: true,
    header_roster: false,
    group_by_phase: true,
    group_mitigation_only: false,
    hide_tank_busters: false,
    all_hits: false,
    show_lead_time: true,
    alias_display: AliasDisplay::Alias,
};

impl Default for ShareOptions {
    fn default() -> Self {
        DEFAULT_SHARE_OPTIONS
    }
}

/// One `(key, value)` pair for [`ShareOptionsStore::set_option`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareOption {
    Attribution(ShareAttribution),
    ShowDamageType(bool),
    ShowTargetPattern(bool),
    ShowDamage(bool),
    ShowUncovered(bool),
    IncludeHiddenSlots(bool),
    ListEachMitOnce(bool),
    HeaderTitle(bool),
    HeaderRange(bool),
    HeaderRoster(bool),
    GroupByPhase(bool),
    GroupMitigationOnly(bool),
    HideTankBusters(bool),
    AllHits(bool),
    ShowLeadTime(bool),
    AliasDisplay(AliasDisplay),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShareOptionsStore {
    pub options: ShareOptions,
}

impl ShareOptionsStore {
    /// Set one option.
    pub fn set_option(&mut self, option: ShareOption) {
        let o = &mut self.options;
        match option {
            ShareOption::Attribution(v) => o.attribution = v,
            ShareOption::ShowDamageType(v) => o.show_damage_type = v,
            ShareOption::ShowTargetPattern(v) => o.show_target_pattern = v,
            ShareOption::ShowDamage(v) => o.show_damage = v,
            ShareOption::ShowUncovered(v) => o.show_uncovered = v,
            ShareOption::IncludeHiddenSlots(v) => o.include_hidden_slots = v,
            ShareOption::ListEachMitOnce(v) => o.list_each_mit_once = v,
            ShareOption::HeaderTitle(v) => o.header_title = v,
            ShareOption::HeaderRange(v) => o.header_range = v,
            ShareOption::HeaderRoster(v) => o.header_roster = v,
            ShareOption::GroupByPhase(v) => o.group_by_phase = v,
            ShareOption::GroupMitigationOnly(v) => o.group_mitigation_only = v,
            ShareOption::HideTankBusters(v) => o.hide_tank_busters = v,
            ShareOption::AllHits(v) => o.all_hits = v,
            ShareOption::ShowLeadTime(v) => o.show_lead_time = v,
            ShareOption::AliasDisplay(v) => o.alias_display = v,
        }
    }

    /// Replace the whole config (the load at launch).
    pub fn set_all(&mut self, options: ShareOptions) {
        self.options = options;
    }
}

fn alias_display_str(mode: AliasDisplay) -> &'static str {
    match mode {
        AliasDisplay::Official => "official",
        AliasDisplay::Alias => "alias",
        AliasDisplay::AliasWithOfficial => "aliasWithOfficial",
        AliasDisplay::OfficialWithAlias => "officialWithAlias",
    }
}

fn alias_display_parse(s: &str) -> Option<AliasDisplay> {
    [
        AliasDisplay::Official,
        AliasDisplay::Alias,
        AliasDisplay::AliasWithOfficial,
        AliasDisplay::OfficialWithAlias,
    ]
    .into_iter()
    .find(|m| alias_display_str(*m) == s)
}

/// Forgiving, shape-only parse: unknown keys dropped, wrong-typed booleans coerced
/// to their default, an out-of-enum `attribution` -> "job". A corrupt or
/// hand-edited file degrades to all-defaults rather than failing -- Share options
/// are a convenience, never load-blocking.
pub fn parse_share_options(json: &str) -> ShareOptions {
    let d = DEFAULT_SHARE_OPTIONS;
    let Some(o) = super::parse_object(json) else {
        return d;
    };
    let b = |key: &str, fallback: bool| super::bool_or(o.get(key), fallback);
    ShareOptions {
        attribution: o
            .get("attribution")
            .and_then(|v| v.as_str())
            .and_then(ShareAttribution::parse)
            .unwrap_or(d.attribution),
        show_damage_type: b("showDamageType", d.show_damage_type),
        show_target_pattern: b("showTargetPattern", d.show_target_pattern),
        show_damage: b("showDamage", d.show_damage),
        show_uncovered: b("showUncovered", d.show_uncovered),
        include_hidden_slots: b("includeHiddenSlots", d.include_hidden_slots),
        list_each_mit_once: b("listEachMitOnce", d.list_each_mit_once),
        header_title: b("headerTitle", d.header_title),
        header_range: b("headerRange", d.header_range),
        header_roster: b("headerRoster", d.header_roster),
        group_by_phase: b("groupByPhase", d.group_by_phase),
        group_mitigation_only: b("groupMitigationOnly", d.group_mitigation_only),
        hide_tank_busters: b("hideTankBusters", d.hide_tank_busters),
        all_hits: b("allHits", d.all_hits),
        show_lead_time: b("showLeadTime", d.show_lead_time),
        alias_display: o
            .get("aliasDisplay")
            .and_then(|v| v.as_str())
            .and_then(alias_display_parse)
            .unwrap_or(d.alias_display),
    }
}

/// Two-space-indented JSON (camelCase keys in declaration order).
pub fn serialize_share_options(o: &ShareOptions) -> String {
    Json::obj([
        ("attribution", Json::str(o.attribution.as_str())),
        ("showDamageType", Json::Bool(o.show_damage_type)),
        ("showTargetPattern", Json::Bool(o.show_target_pattern)),
        ("showDamage", Json::Bool(o.show_damage)),
        ("showUncovered", Json::Bool(o.show_uncovered)),
        ("includeHiddenSlots", Json::Bool(o.include_hidden_slots)),
        ("listEachMitOnce", Json::Bool(o.list_each_mit_once)),
        ("headerTitle", Json::Bool(o.header_title)),
        ("headerRange", Json::Bool(o.header_range)),
        ("headerRoster", Json::Bool(o.header_roster)),
        ("groupByPhase", Json::Bool(o.group_by_phase)),
        ("groupMitigationOnly", Json::Bool(o.group_mitigation_only)),
        ("hideTankBusters", Json::Bool(o.hide_tank_busters)),
        ("allHits", Json::Bool(o.all_hits)),
        ("showLeadTime", Json::Bool(o.show_lead_time)),
        (
            "aliasDisplay",
            Json::str(alias_display_str(o.alias_display)),
        ),
    ])
    .to_pretty_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // ─── Storage ────────────────────────────────────────────────────────────

    #[test]
    fn returns_all_defaults_for_non_json() {
        assert_eq!(parse_share_options("not json {"), DEFAULT_SHARE_OPTIONS);
    }

    #[test]
    fn returns_all_defaults_for_a_non_object_json_value() {
        assert_eq!(parse_share_options("[1,2,3]"), DEFAULT_SHARE_OPTIONS);
        assert_eq!(parse_share_options("42"), DEFAULT_SHARE_OPTIONS);
    }

    #[test]
    fn keeps_valid_fields_and_drops_unknown_keys() {
        let parsed =
            parse_share_options(r#"{"attribution": "both", "showDamage": true, "bogus": 5}"#);
        assert_eq!(parsed.attribution, ShareAttribution::Both);
        assert!(parsed.show_damage);
        assert!(!serialize_share_options(&parsed).contains("bogus"));
    }

    #[test]
    fn coerces_a_wrong_typed_boolean_to_its_default() {
        let parsed = parse_share_options(r#"{"showDamageType": "yes", "headerTitle": 0}"#);
        assert_eq!(
            parsed.show_damage_type,
            DEFAULT_SHARE_OPTIONS.show_damage_type
        );
        assert_eq!(parsed.header_title, DEFAULT_SHARE_OPTIONS.header_title);
    }

    #[test]
    fn falls_back_to_job_for_an_out_of_enum_attribution() {
        assert_eq!(
            parse_share_options(r#"{"attribution": "rainbow"}"#).attribution,
            ShareAttribution::Job
        );
    }

    #[test]
    fn preserves_the_none_attribution() {
        assert_eq!(
            parse_share_options(r#"{"attribution": "none"}"#).attribution,
            ShareAttribution::None_
        );
    }

    #[test]
    fn round_trips_a_fully_specified_config() {
        let cfg = ShareOptions {
            attribution: ShareAttribution::Name,
            show_damage: true,
            header_roster: true,
            group_by_phase: false,
            ..DEFAULT_SHARE_OPTIONS
        };
        assert_eq!(parse_share_options(&serialize_share_options(&cfg)), cfg);
    }

    #[test]
    fn serialize_matches_the_expected_shape_and_key_order() {
        assert_eq!(
            serialize_share_options(&DEFAULT_SHARE_OPTIONS),
            "{\n  \"attribution\": \"job\",\n  \"showDamageType\": true,\n  \"showTargetPattern\": false,\n  \"showDamage\": false,\n  \"showUncovered\": false,\n  \"includeHiddenSlots\": false,\n  \"listEachMitOnce\": false,\n  \"headerTitle\": true,\n  \"headerRange\": true,\n  \"headerRoster\": false,\n  \"groupByPhase\": true,\n  \"groupMitigationOnly\": false,\n  \"hideTankBusters\": false,\n  \"allHits\": false,\n  \"showLeadTime\": true,\n  \"aliasDisplay\": \"alias\"\n}"
        );
    }

    // ─── Store actions ──────────────────────────────────────────────────────

    #[test]
    fn starts_at_the_agreed_defaults() {
        let mut s = ShareOptionsStore::default();
        s.set_all(DEFAULT_SHARE_OPTIONS);
        assert_eq!(s.options, DEFAULT_SHARE_OPTIONS);
    }

    #[test]
    fn set_option_updates_one_key_and_leaves_the_rest() {
        // A Rust value has no identity (every mutating call counts as a change).
        let mut s = ShareOptionsStore::default();
        s.set_all(DEFAULT_SHARE_OPTIONS);
        let before = s.options;
        s.set_option(ShareOption::ShowDamage(true));
        assert!(s.options.show_damage);
        assert_eq!(s.options.attribution, before.attribution);
    }

    #[test]
    fn set_all_replaces_the_whole_config() {
        let next = ShareOptions {
            attribution: ShareAttribution::Both,
            group_by_phase: false,
            ..DEFAULT_SHARE_OPTIONS
        };
        let mut s = ShareOptionsStore::default();
        s.set_all(next);
        assert_eq!(s.options, next);
    }
}
