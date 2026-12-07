//! App-global settings: the few options that are not tied to one feature's own
//! preference file. A personal preference -- NOT part of any TimelineFile,
//! persisted to its own AppData file (`app-settings.json`).

use serde_json::Value;

use crate::domain::boss_ability_name::AliasDisplay;
use crate::json::Json;
use crate::logic::simple_grid_columns::ColumnLayout;

/// File name in the AppData directory.
pub const APP_SETTINGS_FILE: &str = "app-settings.json";

/// Allowed range of the default lead offset, in seconds.
pub const MAX_DEFAULT_LEAD_OFFSET_SEC: f64 = 30.0;
/// Allowed range of the lead-time display threshold, in seconds.
pub const MAX_LEAD_TIME_THRESHOLD_SEC: f64 = 120.0;
/// Allowed width range of the left and right editor sidebars, in px.
pub const SIDEBAR_MIN_WIDTH: f64 = 220.0;
pub const SIDEBAR_MAX_WIDTH: f64 = 480.0;

/// The view filters one editor view (Canvas or Simple) remembers for itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewFilters {
    /// Show only mitigation that covers someone besides its caster. Default false.
    pub group_mitigation_only: bool,
    /// Hide the tank buster rows and lanes. Default false.
    pub hide_tank_busters: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppSettings {
    /// default false
    pub pinned_boss_lane_full_height: bool,
    /// Seconds a Simple pick is placed before the clicked time, default 2, 0..=30.
    pub default_lead_offset_sec: f64,
    /// Lead times at or below this are not shown, default 5, 0..=120.
    pub lead_time_threshold_sec: f64,
    /// default [`AliasDisplay::Alias`]
    pub alias_display: AliasDisplay,
    /// Whether the boss ability list in the sidebar follows `alias_display`; off, it
    /// shows the official names. Default false.
    pub alias_in_list: bool,
    /// Width of the left editor sidebar in px, default 280, 220..=480.
    pub left_sidebar_width: f64,
    /// Width of the right editor sidebar in px, default 260, 220..=480.
    pub right_sidebar_width: f64,
    /// Filters of the Canvas view.
    pub canvas_filters: ViewFilters,
    /// Filters of the Simple view.
    pub simple_filters: ViewFilters,
    /// Widths and hidden state of the Simple view's columns, including the per-player widths.
    pub simple_columns: ColumnLayout,
    /// The installed app version the update popup was last shown for; `None` before it
    /// ever was. The popup appears at most once per installed version.
    pub update_popup_shown_for_version: Option<String>,
}

pub const DEFAULT_APP_SETTINGS: AppSettings = AppSettings {
    pinned_boss_lane_full_height: false,
    default_lead_offset_sec: 2.0,
    lead_time_threshold_sec: 5.0,
    alias_display: AliasDisplay::Alias,
    alias_in_list: false,
    left_sidebar_width: 280.0,
    right_sidebar_width: 260.0,
    canvas_filters: ViewFilters {
        group_mitigation_only: false,
        hide_tank_busters: false,
    },
    simple_filters: ViewFilters {
        group_mitigation_only: false,
        hide_tank_busters: false,
    },
    simple_columns: ColumnLayout::new(),
    update_popup_shown_for_version: None,
};

impl Default for AppSettings {
    fn default() -> Self {
        DEFAULT_APP_SETTINGS
    }
}

/// One `(key, value)` pair for [`AppSettingsStore::set_option`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AppSetting {
    PinnedBossLaneFullHeight(bool),
    DefaultLeadOffsetSec(f64),
    LeadTimeThresholdSec(f64),
    AliasDisplay(AliasDisplay),
    AliasInList(bool),
    LeftSidebarWidth(f64),
    RightSidebarWidth(f64),
    CanvasFilters(ViewFilters),
    SimpleFilters(ViewFilters),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppSettingsStore {
    pub options: AppSettings,
}

/// `v` clamped to the sidebar width range; a NaN keeps the `current` value.
fn clamp_sidebar_width(v: f64, current: f64) -> f64 {
    if v.is_nan() {
        current
    } else {
        v.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
    }
}

/// `v` clamped to `0..=max`; a NaN keeps the `current` value.
fn clamp_seconds(v: f64, max: f64, current: f64) -> f64 {
    if v.is_nan() {
        current
    } else {
        v.clamp(0.0, max)
    }
}

impl AppSettingsStore {
    /// Set one option, clamping the numeric ones.
    pub fn set_option(&mut self, option: AppSetting) {
        let o = &mut self.options;
        match option {
            AppSetting::PinnedBossLaneFullHeight(v) => o.pinned_boss_lane_full_height = v,
            AppSetting::DefaultLeadOffsetSec(v) => {
                o.default_lead_offset_sec =
                    clamp_seconds(v, MAX_DEFAULT_LEAD_OFFSET_SEC, o.default_lead_offset_sec)
            }
            AppSetting::LeadTimeThresholdSec(v) => {
                o.lead_time_threshold_sec =
                    clamp_seconds(v, MAX_LEAD_TIME_THRESHOLD_SEC, o.lead_time_threshold_sec)
            }
            AppSetting::AliasDisplay(v) => o.alias_display = v,
            AppSetting::AliasInList(v) => o.alias_in_list = v,
            AppSetting::LeftSidebarWidth(v) => {
                o.left_sidebar_width = clamp_sidebar_width(v, o.left_sidebar_width)
            }
            AppSetting::RightSidebarWidth(v) => {
                o.right_sidebar_width = clamp_sidebar_width(v, o.right_sidebar_width)
            }
            AppSetting::CanvasFilters(v) => o.canvas_filters = v,
            AppSetting::SimpleFilters(v) => o.simple_filters = v,
        }
    }

    /// Replace the whole config (the load at launch).
    pub fn set_all(&mut self, options: AppSettings) {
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

fn alias_display_or(v: Option<&Value>, fallback: AliasDisplay) -> AliasDisplay {
    match v.and_then(Value::as_str) {
        Some("official") => AliasDisplay::Official,
        Some("alias") => AliasDisplay::Alias,
        Some("aliasWithOfficial") => AliasDisplay::AliasWithOfficial,
        Some("officialWithAlias") => AliasDisplay::OfficialWithAlias,
        _ => fallback,
    }
}

/// A JSON number clamped to `0..=max`, else `fallback`.
fn seconds_or(v: Option<&Value>, max: f64, fallback: f64) -> f64 {
    match v {
        Some(n) if n.is_number() => n
            .as_f64()
            .filter(|x| x.is_finite())
            .map_or(fallback, |x| x.clamp(0.0, max)),
        _ => fallback,
    }
}

/// A JSON number clamped to the sidebar width range, else `fallback`.
fn width_or(v: Option<&Value>, fallback: f64) -> f64 {
    match v.and_then(Value::as_f64).filter(|x| x.is_finite()) {
        Some(x) => x.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH),
        None => fallback,
    }
}

/// A saved filter object; a missing or malformed one (an older settings file)
/// gives `fallback`, a wrongly typed member its default.
fn filters_or(v: Option<&Value>, fallback: ViewFilters) -> ViewFilters {
    let Some(o) = v.and_then(Value::as_object) else {
        return fallback;
    };
    ViewFilters {
        group_mitigation_only: super::bool_or(
            o.get("groupMitigationOnly"),
            fallback.group_mitigation_only,
        ),
        hide_tank_busters: super::bool_or(o.get("hideTankBusters"), fallback.hide_tank_busters),
    }
}

fn filters_json(f: &ViewFilters) -> Json {
    Json::obj([
        ("groupMitigationOnly", Json::Bool(f.group_mitigation_only)),
        ("hideTankBusters", Json::Bool(f.hide_tank_busters)),
    ])
}

/// The Simple columns from their JSON; anything malformed is the default layout.
fn columns_or(v: Option<&Value>) -> ColumnLayout {
    v.and_then(|v| serde_json::from_value::<ColumnLayout>(v.clone()).ok())
        .map_or_else(ColumnLayout::default, ColumnLayout::sanitized)
}

/// The Simple columns as JSON (the layout's own serde shape).
fn columns_json(columns: &ColumnLayout) -> Json {
    fn convert(v: Value) -> Json {
        match v {
            Value::Null => Json::Null,
            Value::Bool(b) => Json::Bool(b),
            Value::Number(n) => Json::Num(n.as_f64().unwrap_or(0.0)),
            Value::String(s) => Json::Str(s),
            Value::Array(a) => Json::Arr(a.into_iter().map(convert).collect()),
            Value::Object(o) => Json::obj(o.into_iter().map(|(k, v)| (k, convert(v)))),
        }
    }
    serde_json::to_value(columns).map_or(Json::Null, convert)
}

/// Forgiving, shape-only parse: unknown keys dropped, a wrongly typed or
/// non-finite value coerced to its default, numbers clamped. A corrupt or
/// hand-edited file degrades to defaults rather than failing -- settings are a
/// convenience, never load-blocking.
pub fn parse_app_settings(json: &str) -> AppSettings {
    let d = DEFAULT_APP_SETTINGS;
    let Some(o) = super::parse_object(json) else {
        return d;
    };
    AppSettings {
        pinned_boss_lane_full_height: super::bool_or(
            o.get("pinnedBossLaneFullHeight"),
            d.pinned_boss_lane_full_height,
        ),
        default_lead_offset_sec: seconds_or(
            o.get("defaultLeadOffsetSec"),
            MAX_DEFAULT_LEAD_OFFSET_SEC,
            d.default_lead_offset_sec,
        ),
        lead_time_threshold_sec: seconds_or(
            o.get("leadTimeThresholdSec"),
            MAX_LEAD_TIME_THRESHOLD_SEC,
            d.lead_time_threshold_sec,
        ),
        alias_display: alias_display_or(o.get("aliasDisplay"), d.alias_display),
        alias_in_list: super::bool_or(o.get("aliasInList"), d.alias_in_list),
        left_sidebar_width: width_or(o.get("leftSidebarWidth"), d.left_sidebar_width),
        right_sidebar_width: width_or(o.get("rightSidebarWidth"), d.right_sidebar_width),
        canvas_filters: filters_or(o.get("canvasFilters"), d.canvas_filters),
        simple_filters: filters_or(o.get("simpleFilters"), d.simple_filters),
        simple_columns: columns_or(o.get("simpleColumns")),
        update_popup_shown_for_version: o
            .get("updatePopupShownForVersion")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

/// Two-space-indented JSON (camelCase keys).
pub fn serialize_app_settings(settings: &AppSettings) -> String {
    let mut entries = vec![
        (
            "pinnedBossLaneFullHeight",
            Json::Bool(settings.pinned_boss_lane_full_height),
        ),
        (
            "defaultLeadOffsetSec",
            Json::Num(settings.default_lead_offset_sec),
        ),
        (
            "leadTimeThresholdSec",
            Json::Num(settings.lead_time_threshold_sec),
        ),
        (
            "aliasDisplay",
            Json::str(alias_display_str(settings.alias_display)),
        ),
        ("aliasInList", Json::Bool(settings.alias_in_list)),
        ("leftSidebarWidth", Json::Num(settings.left_sidebar_width)),
        ("rightSidebarWidth", Json::Num(settings.right_sidebar_width)),
        ("canvasFilters", filters_json(&settings.canvas_filters)),
        ("simpleFilters", filters_json(&settings.simple_filters)),
        ("simpleColumns", columns_json(&settings.simple_columns)),
    ];
    if let Some(version) = &settings.update_popup_shown_for_version {
        entries.push(("updatePopupShownForVersion", Json::str(version)));
    }
    Json::obj(entries).to_pretty_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::simple_grid_columns::FixedColumn;

    #[test]
    fn returns_defaults_for_non_json() {
        assert_eq!(parse_app_settings("not json {"), DEFAULT_APP_SETTINGS);
    }

    #[test]
    fn returns_defaults_for_a_non_object_json_value() {
        assert_eq!(parse_app_settings("[1,2,3]"), DEFAULT_APP_SETTINGS);
        assert_eq!(parse_app_settings("42"), DEFAULT_APP_SETTINGS);
    }

    #[test]
    fn keeps_valid_values_and_drops_unknown_keys() {
        let parsed = parse_app_settings(
            r#"{"pinnedBossLaneFullHeight": true, "defaultLeadOffsetSec": 3.5,
                "leadTimeThresholdSec": 8, "aliasDisplay": "officialWithAlias", "bogus": 5}"#,
        );
        assert!(parsed.pinned_boss_lane_full_height);
        assert_eq!(parsed.default_lead_offset_sec, 3.5);
        assert_eq!(parsed.lead_time_threshold_sec, 8.0);
        assert_eq!(parsed.alias_display, AliasDisplay::OfficialWithAlias);
        assert!(!serialize_app_settings(&parsed).contains("bogus"));
    }

    #[test]
    fn coerces_wrongly_typed_values_to_their_defaults() {
        let parsed = parse_app_settings(
            r#"{"pinnedBossLaneFullHeight": "yes", "defaultLeadOffsetSec": "3",
                "leadTimeThresholdSec": null, "aliasDisplay": 4}"#,
        );
        assert_eq!(parsed, DEFAULT_APP_SETTINGS);
        assert_eq!(
            parse_app_settings(r#"{"aliasDisplay": "sideways"}"#),
            DEFAULT_APP_SETTINGS
        );
    }

    #[test]
    fn clamps_out_of_range_numbers() {
        let parsed =
            parse_app_settings(r#"{"defaultLeadOffsetSec": -4, "leadTimeThresholdSec": 9999}"#);
        assert_eq!(parsed.default_lead_offset_sec, 0.0);
        assert_eq!(parsed.lead_time_threshold_sec, 120.0);
        let parsed = parse_app_settings(r#"{"defaultLeadOffsetSec": 31}"#);
        assert_eq!(parsed.default_lead_offset_sec, 30.0);
    }

    #[test]
    fn the_ability_list_shows_official_names_by_default() {
        assert!(!AppSettings::default().alias_in_list);
        assert!(parse_app_settings(r#"{"aliasInList": true}"#).alias_in_list);
    }

    #[test]
    fn round_trips_a_fully_specified_config() {
        let cfg = AppSettings {
            pinned_boss_lane_full_height: true,
            default_lead_offset_sec: 4.5,
            lead_time_threshold_sec: 10.0,
            alias_display: AliasDisplay::AliasWithOfficial,
            alias_in_list: true,
            left_sidebar_width: 300.0,
            right_sidebar_width: 240.0,
            canvas_filters: ViewFilters {
                group_mitigation_only: true,
                hide_tank_busters: false,
            },
            simple_filters: ViewFilters {
                group_mitigation_only: false,
                hide_tank_busters: true,
            },
            simple_columns: ColumnLayout::default(),
            update_popup_shown_for_version: Some("2.1.1".to_string()),
        };
        assert_eq!(parse_app_settings(&serialize_app_settings(&cfg)), cfg);
        for mode in [
            AliasDisplay::Official,
            AliasDisplay::Alias,
            AliasDisplay::AliasWithOfficial,
            AliasDisplay::OfficialWithAlias,
        ] {
            let cfg = AppSettings {
                alias_display: mode,
                ..DEFAULT_APP_SETTINGS
            };
            assert_eq!(parse_app_settings(&serialize_app_settings(&cfg)), cfg);
        }
    }

    #[test]
    fn set_option_updates_one_key_and_clamps() {
        let mut s = AppSettingsStore::default();
        s.set_all(DEFAULT_APP_SETTINGS);
        s.set_option(AppSetting::PinnedBossLaneFullHeight(true));
        s.set_option(AppSetting::DefaultLeadOffsetSec(99.0));
        s.set_option(AppSetting::LeadTimeThresholdSec(-1.0));
        s.set_option(AppSetting::AliasDisplay(AliasDisplay::Official));
        assert!(s.options.pinned_boss_lane_full_height);
        assert_eq!(s.options.default_lead_offset_sec, 30.0);
        assert_eq!(s.options.lead_time_threshold_sec, 0.0);
        assert_eq!(s.options.alias_display, AliasDisplay::Official);
        s.set_option(AppSetting::DefaultLeadOffsetSec(f64::NAN));
        assert_eq!(s.options.default_lead_offset_sec, 30.0);
    }

    #[test]
    fn sidebar_widths_are_clamped_and_round_trip() {
        let parsed = parse_app_settings(r#"{"leftSidebarWidth": 50, "rightSidebarWidth": 9999}"#);
        assert_eq!(parsed.left_sidebar_width, SIDEBAR_MIN_WIDTH);
        assert_eq!(parsed.right_sidebar_width, SIDEBAR_MAX_WIDTH);
        let parsed = parse_app_settings(r#"{"leftSidebarWidth": "wide"}"#);
        assert_eq!(parsed.left_sidebar_width, 280.0);
        let cfg = AppSettings {
            left_sidebar_width: 333.0,
            right_sidebar_width: 301.0,
            ..DEFAULT_APP_SETTINGS
        };
        assert_eq!(parse_app_settings(&serialize_app_settings(&cfg)), cfg);
        let mut s = AppSettingsStore::default();
        s.set_option(AppSetting::LeftSidebarWidth(10.0));
        s.set_option(AppSetting::RightSidebarWidth(f64::NAN));
        assert_eq!(s.options.left_sidebar_width, SIDEBAR_MIN_WIDTH);
        assert_eq!(s.options.right_sidebar_width, 260.0);
    }

    #[test]
    fn both_views_show_all_mitigation_until_the_user_chooses() {
        for json in ["", "{}", r#"{"canvasFilters": 3, "simpleFilters": "x"}"#] {
            let parsed = parse_app_settings(json);
            assert!(!parsed.canvas_filters.group_mitigation_only);
            assert!(!parsed.simple_filters.group_mitigation_only);
        }
    }

    #[test]
    fn view_filters_are_kept_per_view_and_old_files_get_defaults() {
        let old = parse_app_settings(r#"{"leftSidebarWidth": 300}"#);
        assert_eq!(old.canvas_filters, ViewFilters::default());
        assert_eq!(old.simple_filters, ViewFilters::default());
        let parsed = parse_app_settings(
            r#"{"canvasFilters": {"groupMitigationOnly": true},
                "simpleFilters": {"hideTankBusters": true, "groupMitigationOnly": "x"}}"#,
        );
        assert!(parsed.canvas_filters.group_mitigation_only);
        assert!(!parsed.canvas_filters.hide_tank_busters);
        assert!(parsed.simple_filters.hide_tank_busters);
        assert!(!parsed.simple_filters.group_mitigation_only);
        assert_eq!(
            parse_app_settings(r#"{"canvasFilters": 3}"#).canvas_filters,
            ViewFilters::default()
        );
        let mut s = AppSettingsStore::default();
        let f = ViewFilters {
            group_mitigation_only: true,
            hide_tank_busters: true,
        };
        s.set_option(AppSetting::SimpleFilters(f));
        assert_eq!(s.options.simple_filters, f);
        assert_eq!(s.options.canvas_filters, ViewFilters::default());
        assert_eq!(
            parse_app_settings(&serialize_app_settings(&s.options)),
            s.options
        );
    }

    #[test]
    fn simple_columns_round_trip_with_per_player_widths() {
        let mut columns = ColumnLayout::default();
        columns.set_width(FixedColumn::Ability, 321.0);
        columns.set_hidden(FixedColumn::Type, true);
        columns.set_slot_width("slot-a", 150.0);
        columns.set_slot_width("slot-b", 64.0);
        let cfg = AppSettings {
            simple_columns: columns.clone(),
            ..DEFAULT_APP_SETTINGS
        };
        let back = parse_app_settings(&serialize_app_settings(&cfg));
        assert_eq!(back.simple_columns, columns);
        assert_eq!(back.simple_columns.slot_width("slot-a", 90.0), 150.0);
        assert_eq!(back.simple_columns.slot_width("slot-b", 90.0), 64.0);
        assert_eq!(back.simple_columns.slot_width("other", 90.0), 90.0);
    }

    #[test]
    fn simple_columns_default_when_missing_malformed_or_out_of_range() {
        assert!(parse_app_settings("{}").simple_columns.is_default());
        assert!(parse_app_settings(r#"{"simpleColumns": 5}"#)
            .simple_columns
            .is_default());
        let parsed = parse_app_settings(
            r#"{"simpleColumns": {"widths": [9999, null, null, null], "slot_widths": {"a": 1}}}"#,
        );
        assert_eq!(
            parsed.simple_columns.resolve(FixedColumn::Time, 50.0),
            Some(crate::logic::simple_grid_columns::FIXED_COLUMN_MAX_PX)
        );
        assert_eq!(
            parsed.simple_columns.slot_width("a", 90.0),
            crate::logic::view_state::COLUMN_WIDTH_MIN as f32
        );
    }

    #[test]
    fn set_all_replaces_the_whole_config() {
        let next = AppSettings {
            pinned_boss_lane_full_height: true,
            ..DEFAULT_APP_SETTINGS
        };
        let mut s = AppSettingsStore::default();
        s.set_all(next.clone());
        assert_eq!(s.options, next);
    }
}
