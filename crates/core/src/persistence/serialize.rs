//! JSON serialization for timeline files (`.fftl`) and boss-timeline files
//! (`.ffbt`). Pure functions -- no I/O. File access lives in
//! [`super::storage`] and calls these.
//!
//! Deserialization is a strict, hand-written validator over `serde_json::Value`
//! (never `serde(Deserialize)` on the domain structs), so every error carries the
//! path of the offending field and every clamp / fallback / sanitising rule is
//! applied in a fixed order, including the ORDER in which fields
//! are checked (which decides which error a malformed file reports first).

use std::collections::{HashMap, HashSet};
use std::fmt;

use serde_json::{Map, Value};

use crate::domain::hit_series::trim_series_to;
use crate::domain::job_hp::{resolve_default_hp, JobHpDefaults};
use crate::domain::phases::{default_phase_name, phase_labels};
use crate::domain::sanitize_text::{
    normalize_name_for_compare, sanitize_description, sanitize_single_line_name,
};
use crate::domain::types::{
    BossAbilityInstance, BossAbilityType, BossInstanceOverrides, BossTimelineFile,
    CoverageOverride, CoverageOverrideMode, DamageType, FirstDraw, FreeformNote, HitSeries,
    JobOrUnset, MitigationInstance, MultiHit, ObservedDamageEntry, Phase, PhaseKind, PlayerSlot,
    Role, SeriesHit, TankBuster, TargetPattern, TimelineFile, TimelineMetadata,
    DEFAULT_FIGHT_DURATION_SEC, DEFAULT_HIT_SPACING_SEC, MAX_BASE_DAMAGE,
    MAX_BOSS_ABILITY_INSTANCES, MAX_BOSS_ABILITY_TYPES, MAX_DESC_LEN, MAX_FIGHT_DURATION_SEC,
    MAX_HIT_SPACING_SEC, MAX_IMPORT_CHARS, MAX_MITIGATION_INSTANCES, MAX_NAME_LEN, MAX_PHASES,
    MAX_PRE_PULL_SEC, MAX_TANK_BUSTER_HITS, MIN_HIT_SPACING_SEC, TIMELINE_SCHEMA_VERSION,
};
use crate::json::Json;
use crate::persistence::upgrade::{
    upgrade_v2_to_v3, upgrade_v3_to_v4, upgrade_v4_to_v5, UpgradeSummary,
};
use crate::util::{format_number, new_id, now_iso, trim_whitespace, truncate_utf16, utf16_len};

// ─── Errors ─────────────────────────────────────────────────────────────────

/// Everything `deserialize*` can fail with. The first three variants are
/// unsupported-schema, field-validation and wrong-kind failures; `Syntax` is
/// invalid JSON text (which the error-message mapping treats as "anything
/// else").
#[derive(Clone, Debug, PartialEq)]
pub enum TimelineFileError {
    /// Unsupported schema version. `file_version` is the file's `schema_version`
    /// value, or `None` when the file had none or was not an object.
    SchemaVersion { file_version: Option<Value> },
    /// Field-level failure. `path` locates the
    /// offending field (e.g. `$.boss_ability_instances[3].effect_time`).
    Validation { path: String, reason: String },
    /// The `kind` discriminator is not the loader's
    /// `expected_kind` (`"timeline"` or `"boss_timeline"`). `file_kind` is `None`
    /// when the file had no `kind`.
    KindMismatch {
        file_kind: Option<Value>,
        expected_kind: String,
    },
    /// The text was not valid JSON. Carries the
    /// parser's message.
    Syntax(String),
}

impl fmt::Display for TimelineFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TimelineFileError::SchemaVersion { file_version } => write!(
                f,
                "Unsupported timeline schema version: {}. This app reads version {}.",
                display_json_value(file_version.as_ref()),
                TIMELINE_SCHEMA_VERSION
            ),
            TimelineFileError::Validation { path, reason } => {
                write!(f, "Invalid timeline at {path}: {reason}")
            }
            TimelineFileError::KindMismatch { expected_kind, .. } => {
                if expected_kind == "boss_timeline" {
                    write!(f, "This file is not a boss-timeline export.")
                } else {
                    write!(f, "This file is not a timeline.")
                }
            }
            TimelineFileError::Syntax(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for TimelineFileError {}

/// Text of a parsed JSON value as shown in the unsupported-version message (`None`
/// = field absent, shown as `undefined`).
fn display_json_value(v: Option<&Value>) -> String {
    match v {
        None => "undefined".to_string(),
        Some(Value::Null) => "null".to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => format_number(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => s.clone(),
        // Arrays: elements joined with `,`, null as empty.
        Some(Value::Array(a)) => a
            .iter()
            .map(|el| match el {
                Value::Null => String::new(),
                other => display_json_value(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_string(),
    }
}

type R<T> = Result<T, TimelineFileError>;

fn verr(path: impl Into<String>, reason: impl Into<String>) -> TimelineFileError {
    TimelineFileError::Validation {
        path: path.into(),
        reason: reason.into(),
    }
}

// ─── Serialize ──────────────────────────────────────────────────────────────

/// Serializes the timeline (two-space indent). Optional keys (`name_label`, `hp`,
/// `hp_manual`, `description`, `charge_row`, `parent_instance_id`,
/// `held_duration_seconds`, `end_after_seconds`, `only_slot_ids`, `crit`, `amount`, `mind`,
/// `mind_manual`, `first_draw`, `lane_id`, `pre_pull_duration_sec`) are omitted when `None`
/// (`crit` when false); whole numbers are written without a fractional part.
pub fn serialize(timeline: &TimelineFile) -> String {
    timeline_json(timeline).to_pretty_string()
}

/// Build a boss-timeline file from a live [`TimelineFile`]. Strips per-roster
/// fields (`target_slot_ids`, `no_full_heal_slot_ids`, `observed_damage`, and a
/// hit's own `target_slot_ids`) --
/// they have no meaning outside the source Timeline's roster.
pub fn serialize_boss_timeline(timeline: &TimelineFile) -> String {
    let file = BossTimelineFile {
        schema_version: TIMELINE_SCHEMA_VERSION,
        kind: "boss_timeline".to_string(),
        boss_name: timeline.metadata.boss_name.clone(),
        fight_duration_sec: timeline.metadata.fight_duration_sec,
        boss_ability_types: timeline.boss_ability_types.clone(),
        boss_ability_instances: timeline
            .boss_ability_instances
            .iter()
            .map(|i| BossAbilityInstance {
                target_slot_ids: Vec::new(),
                // no_full_heal_slot_ids references roster slot ids -- meaningless
                // outside the source roster, so strip it like target_slot_ids.
                no_full_heal_slot_ids: Vec::new(),
                observed_damage: Vec::new(),
                series: i.series.clone().map(|mut s| {
                    for h in &mut s.hits {
                        h.no_full_heal_slot_ids = Vec::new();
                        h.target_slot_ids = None;
                    }
                    s
                }),
                ..i.clone()
            })
            .collect(),
        phases: timeline.phases.clone(),
    };
    boss_timeline_json(&file).to_pretty_string()
}

fn num(n: f64) -> Json {
    Json::Num(n)
}

fn str_array(items: &[String]) -> Json {
    Json::Arr(items.iter().map(Json::str).collect())
}

fn slot_json(s: &PlayerSlot) -> Json {
    let mut o = vec![
        ("id".to_string(), Json::str(&s.id)),
        ("job".to_string(), Json::str(s.job.as_str())),
    ];
    if let Some(v) = &s.name_label {
        o.push(("name_label".to_string(), Json::str(v)));
    }
    if let Some(v) = s.hp {
        o.push(("hp".to_string(), num(v)));
    }
    if let Some(v) = s.hp_manual {
        o.push(("hp_manual".to_string(), Json::Bool(v)));
    }
    if let Some(v) = s.mind {
        o.push(("mind".to_string(), num(v)));
    }
    if let Some(v) = s.mind_manual {
        o.push(("mind_manual".to_string(), Json::Bool(v)));
    }
    if let Some(v) = s.strength {
        o.push(("strength".to_string(), num(v)));
    }
    if let Some(v) = s.strength_manual {
        o.push(("strength_manual".to_string(), Json::Bool(v)));
    }
    if let Some(v) = s.first_draw {
        o.push(("first_draw".to_string(), Json::str(v.as_str())));
    }
    Json::Obj(o)
}

fn boss_type_json(t: &BossAbilityType) -> Json {
    let mut o = vec![
        ("id".to_string(), Json::str(&t.id)),
        ("name".to_string(), Json::str(&t.name)),
        ("base_damage".to_string(), num(t.base_damage)),
        ("damage_type".to_string(), Json::str(t.damage_type.as_str())),
        (
            "target_pattern".to_string(),
            Json::str(t.target_pattern.as_str()),
        ),
        ("boss_targetable".to_string(), Json::Bool(t.boss_targetable)),
    ];
    if let Some(d) = &t.description {
        o.push(("description".to_string(), Json::str(d)));
    }
    if let Some(tb) = &t.tank_buster {
        o.push((
            "tank_buster".to_string(),
            Json::obj([
                ("all_tanks", Json::Bool(tb.all_tanks)),
                ("hits", num(f64::from(tb.hits))),
                ("hit_spacing_sec", num(tb.hit_spacing_sec)),
            ]),
        ));
    }
    if let Some(alias) = &t.alias {
        o.push(("alias".to_string(), Json::str(alias)));
    }
    if let Some(mh) = t.multi_hit.filter(|mh| mh.hits > 1) {
        o.push((
            "multi_hit".to_string(),
            Json::obj([
                ("hits", num(f64::from(mh.hits))),
                ("hit_spacing_sec", num(mh.hit_spacing_sec)),
            ]),
        ));
    }
    Json::Obj(o)
}

fn observed_json(e: &ObservedDamageEntry) -> Json {
    Json::obj([
        ("source_label", Json::str(&e.source_label)),
        ("imported_at", Json::str(&e.imported_at)),
        (
            "damage_per_player",
            Json::Arr(e.damage_per_player.iter().map(|n| num(*n)).collect()),
        ),
    ])
}

fn overrides_json(o: &BossInstanceOverrides) -> Json {
    let mut out = Vec::new();
    if let Some(v) = o.base_damage {
        out.push(("base_damage".to_string(), num(v)));
    }
    if let Some(v) = o.damage_type {
        out.push(("damage_type".to_string(), Json::str(v.as_str())));
    }
    if let Some(v) = o.target_pattern {
        out.push(("target_pattern".to_string(), Json::str(v.as_str())));
    }
    if let Some(v) = o.boss_targetable {
        out.push(("boss_targetable".to_string(), Json::Bool(v)));
    }
    if let Some(v) = o.all_tanks {
        out.push(("all_tanks".to_string(), Json::Bool(v)));
    }
    Json::Obj(out)
}

fn boss_instance_json(i: &BossAbilityInstance) -> Json {
    let mut o = vec![
        ("id".to_string(), Json::str(&i.id)),
        ("type_id".to_string(), Json::str(&i.type_id)),
        ("effect_time".to_string(), num(i.effect_time)),
        ("target_slot_ids".to_string(), str_array(&i.target_slot_ids)),
        (
            "no_full_heal_slot_ids".to_string(),
            str_array(&i.no_full_heal_slot_ids),
        ),
        (
            "observed_damage".to_string(),
            Json::Arr(i.observed_damage.iter().map(observed_json).collect()),
        ),
    ];
    if !i.overrides.is_empty() {
        o.push(("overrides".to_string(), overrides_json(&i.overrides)));
    }
    if let Some(label) = &i.label {
        o.push(("label".to_string(), Json::str(label)));
    }
    if let Some(series) = &i.series {
        o.push(("series".to_string(), series_json(series)));
    }
    Json::Obj(o)
}

fn series_json(series: &HitSeries) -> Json {
    let hits = series
        .hits
        .iter()
        .map(|h| {
            let mut o = vec![("id".to_string(), Json::str(&h.id))];
            if let Some(v) = h.offset_sec {
                o.push(("offset_sec".to_string(), num(v)));
            }
            if let Some(v) = &h.label {
                o.push(("label".to_string(), Json::str(v)));
            }
            if !h.overrides.is_empty() {
                o.push(("overrides".to_string(), overrides_json(&h.overrides)));
            }
            o.push((
                "no_full_heal_slot_ids".to_string(),
                str_array(&h.no_full_heal_slot_ids),
            ));
            if let Some(targets) = &h.target_slot_ids {
                o.push(("target_slot_ids".to_string(), str_array(targets)));
            }
            Json::Obj(o)
        })
        .collect();
    Json::obj([
        ("hit_spacing_sec", num(series.hit_spacing_sec)),
        ("hits", Json::Arr(hits)),
    ])
}

fn mit_instance_json(m: &MitigationInstance) -> Json {
    let mut o = vec![
        ("id".to_string(), Json::str(&m.id)),
        ("type_id".to_string(), Json::str(&m.type_id)),
        ("player_slot_id".to_string(), Json::str(&m.player_slot_id)),
        ("effect_time".to_string(), num(m.effect_time)),
        ("target_slot_ids".to_string(), str_array(&m.target_slot_ids)),
    ];
    if let Some(v) = m.charge_row {
        o.push(("charge_row".to_string(), num(v)));
    }
    o.push((
        "coverage_overrides".to_string(),
        Json::Arr(
            m.coverage_overrides
                .iter()
                .map(|c| {
                    Json::obj([
                        ("ability_instance_id", Json::str(&c.ability_instance_id)),
                        ("mode", Json::str(c.mode.as_str())),
                    ])
                })
                .collect(),
        ),
    ));
    if let Some(v) = &m.parent_instance_id {
        o.push(("parent_instance_id".to_string(), Json::str(v)));
    }
    if let Some(v) = m.held_duration_seconds {
        o.push(("held_duration_seconds".to_string(), num(v)));
    }
    if let Some(v) = m.end_after_seconds {
        o.push(("end_after_seconds".to_string(), num(v)));
    }
    if let Some(v) = &m.only_slot_ids {
        o.push(("only_slot_ids".to_string(), str_array(v)));
    }
    if m.crit {
        o.push(("crit".to_string(), Json::Bool(true)));
    }
    if let Some(v) = m.amount {
        o.push(("amount".to_string(), num(f64::from(v))));
    }
    Json::Obj(o)
}

fn phase_json(p: &Phase) -> Json {
    let mut o = vec![
        ("id".to_string(), Json::str(&p.id)),
        ("start_time".to_string(), num(p.start_time)),
        ("name".to_string(), Json::str(&p.name)),
    ];
    if p.kind == PhaseKind::Intermission {
        o.push(("kind".to_string(), Json::str("intermission")));
    }
    Json::Obj(o)
}

fn note_json(n: &FreeformNote) -> Json {
    let mut o = vec![
        ("id".to_string(), Json::str(&n.id)),
        ("timestamp".to_string(), num(n.timestamp)),
    ];
    if let Some(v) = &n.lane_id {
        o.push(("lane_id".to_string(), Json::str(v)));
    }
    o.push(("text".to_string(), Json::str(&n.text)));
    Json::Obj(o)
}

fn timeline_json(t: &TimelineFile) -> Json {
    let m = &t.metadata;
    let mut meta = vec![
        ("name".to_string(), Json::str(&m.name)),
        ("boss_name".to_string(), Json::str(&m.boss_name)),
        ("fight_duration_sec".to_string(), num(m.fight_duration_sec)),
    ];
    if let Some(v) = m.pre_pull_duration_sec {
        meta.push(("pre_pull_duration_sec".to_string(), num(v)));
    }
    meta.push(("created_at".to_string(), Json::str(&m.created_at)));
    meta.push(("updated_at".to_string(), Json::str(&m.updated_at)));
    Json::obj([
        ("schema_version", num(f64::from(t.schema_version))),
        ("kind", Json::str(&t.kind)),
        ("metadata", Json::Obj(meta)),
        (
            "roster",
            Json::Arr(t.roster.iter().map(slot_json).collect()),
        ),
        (
            "boss_ability_types",
            Json::Arr(t.boss_ability_types.iter().map(boss_type_json).collect()),
        ),
        (
            "boss_ability_instances",
            Json::Arr(
                t.boss_ability_instances
                    .iter()
                    .map(boss_instance_json)
                    .collect(),
            ),
        ),
        (
            "mitigation_instances",
            Json::Arr(
                t.mitigation_instances
                    .iter()
                    .map(mit_instance_json)
                    .collect(),
            ),
        ),
        (
            "phases",
            Json::Arr(t.phases.iter().map(phase_json).collect()),
        ),
        (
            "freeform_notes",
            Json::Arr(t.freeform_notes.iter().map(note_json).collect()),
        ),
    ])
}

fn boss_timeline_json(f: &BossTimelineFile) -> Json {
    Json::obj([
        ("schema_version", num(f64::from(f.schema_version))),
        ("kind", Json::str(&f.kind)),
        ("boss_name", Json::str(&f.boss_name)),
        ("fight_duration_sec", num(f.fight_duration_sec)),
        (
            "boss_ability_types",
            Json::Arr(f.boss_ability_types.iter().map(boss_type_json).collect()),
        ),
        (
            "boss_ability_instances",
            Json::Arr(
                f.boss_ability_instances
                    .iter()
                    .map(boss_instance_json)
                    .collect(),
            ),
        ),
        (
            "phases",
            Json::Arr(f.phases.iter().map(phase_json).collect()),
        ),
    ])
}

// ─── Deserialize gates ──────────────────────────────────────────────────────

/// Rejects oversize input (UTF-16 code units), then
/// strips a leading UTF-8 BOM (U+FEFF) so files hand-edited in tools that re-add
/// a BOM (Notepad, Windows PowerShell `Out-File`) still parse. Without this,
/// the parser rejects the BOM with a generic syntax error that surfaces as
/// "Couldn't read this file" -- the user can't tell what's wrong.
fn preparse_gate(json: &str) -> R<&str> {
    // UTF-16 units never exceed UTF-8 bytes, so a short string needs no count.
    if json.len() > MAX_IMPORT_CHARS {
        let len = utf16_len(json);
        if len > MAX_IMPORT_CHARS {
            return Err(verr(
                "$",
                format!("file is too large ({len} chars; max {MAX_IMPORT_CHARS})"),
            ));
        }
    }
    Ok(json.strip_prefix('\u{FEFF}').unwrap_or(json))
}

fn parse_gated(json: &str) -> R<Value> {
    serde_json::from_str(preparse_gate(json)?).map_err(|e| TimelineFileError::Syntax(e.to_string()))
}

/// The oldest schema version the loaders still read (and upgrade).
const OLDEST_READABLE_SCHEMA_VERSION: u32 = 2;

/// The schema_version + kind gates shared by both loaders; returns the file's
/// version (from [`OLDEST_READABLE_SCHEMA_VERSION`] up to the current one). `parsed`
/// is a non-null JSON value; anything that is not an object has no `schema_version`.
fn gate(parsed: &Value, expected_kind: &str) -> R<u32> {
    let file_version = parsed.as_object().and_then(|o| o.get("schema_version"));
    let Some(version) = (OLDEST_READABLE_SCHEMA_VERSION..=TIMELINE_SCHEMA_VERSION)
        .find(|v| file_version.and_then(Value::as_f64) == Some(f64::from(*v)))
    else {
        return Err(TimelineFileError::SchemaVersion {
            file_version: file_version.cloned(),
        });
    };
    let file_kind = parsed.as_object().and_then(|o| o.get("kind"));
    if file_kind.and_then(Value::as_str) != Some(expected_kind) {
        return Err(TimelineFileError::KindMismatch {
            file_kind: file_kind.cloned(),
            expected_kind: expected_kind.to_string(),
        });
    }
    Ok(version)
}

/// `defaults` seeds load-time normalization of pre-feature roster slots (a
/// job-holding slot with no `hp` materializes to the current Job HP default).
/// Files saved post-feature already carry concrete `hp` + `hp_manual`,
/// so the defaults only ever reach legacy files. Pass an empty map when the
/// caller doesn't care.
pub fn deserialize(json: &str, defaults: &JobHpDefaults) -> R<TimelineFile> {
    deserialize_with_summary(json, defaults).map(|(timeline, _)| timeline)
}

/// [`deserialize`], also reporting what upgrading an older file changed. A file of
/// the current version comes back with `UpgradeSummary::default()`.
pub fn deserialize_with_summary(
    json: &str,
    defaults: &JobHpDefaults,
) -> R<(TimelineFile, UpgradeSummary)> {
    let mut parsed = parse_gated(json)?;
    let version = gate(&parsed, "timeline")?;
    let summary = if version == 2 {
        upgrade_v2_to_v3(&mut parsed)
    } else {
        UpgradeSummary {
            from_version: version,
            ..UpgradeSummary::default()
        }
    };
    if version <= 3 {
        upgrade_v3_to_v4(&mut parsed);
    }
    if version <= 4 {
        upgrade_v4_to_v5(&mut parsed);
    }
    Ok((validate_timeline_file(&parsed, defaults)?, summary))
}

/// A boss-timeline file holds no mitigation instances and no roster, so an older
/// file needs no upgrade beyond its version number.
pub fn deserialize_boss_timeline(json: &str) -> R<BossTimelineFile> {
    let mut parsed = parse_gated(json)?;
    let version = gate(&parsed, "boss_timeline")?;
    if version <= 3 {
        upgrade_v3_to_v4(&mut parsed);
    }
    if version <= 4 {
        upgrade_v4_to_v5(&mut parsed);
    }
    validate_boss_timeline_file(&parsed)
}

// ─── Factory ────────────────────────────────────────────────────────────────

fn empty_slot() -> PlayerSlot {
    PlayerSlot::new(new_id(), JobOrUnset::Unset)
}

pub fn new_timeline(name: &str) -> TimelineFile {
    let now = now_iso();
    TimelineFile {
        schema_version: TIMELINE_SCHEMA_VERSION,
        kind: "timeline".to_string(),
        metadata: TimelineMetadata {
            name: name.to_string(),
            boss_name: "Boss Name".to_string(),
            fight_duration_sec: DEFAULT_FIGHT_DURATION_SEC,
            pre_pull_duration_sec: Some(0.0),
            created_at: now.clone(),
            updated_at: now,
        },
        roster: [
            empty_slot(),
            empty_slot(),
            empty_slot(),
            empty_slot(),
            empty_slot(),
            empty_slot(),
            empty_slot(),
            empty_slot(),
        ],
        boss_ability_types: Vec::new(),
        boss_ability_instances: Vec::new(),
        mitigation_instances: Vec::new(),
        phases: Vec::new(),
        freeform_notes: Vec::new(),
    }
}

// ─── Field-level validation ─────────────────────────────────────────────────
//
// Defends against hand-edited or otherwise corrupted files reaching the store
// with the wrong shape. Returns TimelineFileError::Validation on the first
// violation; import_error_message surfaces the path so the user knows what to
// look at. schema_version + kind are already gated by deserialize() before we get
// here.
//
// Field helpers take `(object, object_path, key)`; the error path is
// `object_path.key`, built only on failure. A key that is absent is not the
// same as an explicit JSON `null` (so `"hp": null` is
// "expected a finite number", not "absent").

fn child_path(path: &str, key: &str) -> String {
    format!("{path}.{key}")
}

fn as_object<'a>(v: Option<&'a Value>, path: &str) -> R<&'a Map<String, Value>> {
    match v {
        Some(Value::Object(o)) => Ok(o),
        _ => Err(verr(path, "expected an object")),
    }
}

fn obj_field<'a>(o: &'a Map<String, Value>, path: &str, key: &str) -> R<&'a Map<String, Value>> {
    as_object(o.get(key), &child_path(path, key))
}

fn arr_field<'a>(o: &'a Map<String, Value>, path: &str, key: &str) -> R<&'a Vec<Value>> {
    match o.get(key) {
        Some(Value::Array(a)) => Ok(a),
        _ => Err(verr(child_path(path, key), "expected an array")),
    }
}

// Hard cap on one of the four unbounded collections, roughly 5-10x a
// realistic L100 savage fight so a planner never bumps them. Matches the limit
// the store enforces; surfaces import-side as a validation error so
// import_error_message shows the offending path.
fn assert_cap(arr: &[Value], cap: usize, path: &str) -> R<()> {
    if arr.len() > cap {
        return Err(verr(
            path,
            format!("must have at most {cap} entries (got {})", arr.len()),
        ));
    }
    Ok(())
}

fn str_field(o: &Map<String, Value>, path: &str, key: &str) -> R<String> {
    match o.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(verr(child_path(path, key), "expected a string")),
    }
}

fn num_field(o: &Map<String, Value>, path: &str, key: &str) -> R<f64> {
    match o.get(key) {
        Some(Value::Number(n)) => match n.as_f64() {
            Some(f) if f.is_finite() => Ok(f),
            _ => Err(verr(child_path(path, key), "expected a finite number")),
        },
        _ => Err(verr(child_path(path, key), "expected a finite number")),
    }
}

fn non_negative_field(o: &Map<String, Value>, path: &str, key: &str) -> R<f64> {
    let n = num_field(o, path, key)?;
    if n < 0.0 {
        return Err(verr(child_path(path, key), "must be >= 0"));
    }
    Ok(n)
}

fn bool_field(o: &Map<String, Value>, path: &str, key: &str) -> R<bool> {
    match o.get(key) {
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(verr(child_path(path, key), "expected a boolean")),
    }
}

fn opt_str_field(o: &Map<String, Value>, path: &str, key: &str) -> R<Option<String>> {
    if o.get(key).is_none() {
        return Ok(None);
    }
    str_field(o, path, key).map(Some)
}

fn opt_bool_field(o: &Map<String, Value>, path: &str, key: &str) -> R<Option<bool>> {
    if o.get(key).is_none() {
        return Ok(None);
    }
    bool_field(o, path, key).map(Some)
}

fn opt_num_field(o: &Map<String, Value>, path: &str, key: &str) -> R<Option<f64>> {
    if o.get(key).is_none() {
        return Ok(None);
    }
    num_field(o, path, key).map(Some)
}

fn enum_field<T>(
    o: &Map<String, Value>,
    path: &str,
    key: &str,
    parse: fn(&str) -> Option<T>,
    allowed: &[&str],
) -> R<T> {
    let s = str_field(o, path, key)?;
    parse(&s).ok_or_else(|| {
        verr(
            child_path(path, key),
            format!("must be one of {}", allowed.join(", ")),
        )
    })
}

fn job_or_unset_field(o: &Map<String, Value>, path: &str, key: &str) -> R<JobOrUnset> {
    let s = str_field(o, path, key)?;
    JobOrUnset::parse(&s)
        .ok_or_else(|| verr(child_path(path, key), "must be a known job or 'unset'"))
}

fn string_array_field(o: &Map<String, Value>, path: &str, key: &str) -> R<Vec<String>> {
    let arr = arr_field(o, path, key)?;
    arr.iter()
        .enumerate()
        .map(|(i, el)| match el {
            Value::String(s) => Ok(s.clone()),
            _ => Err(verr(
                format!("{}[{i}]", child_path(path, key)),
                "expected a string",
            )),
        })
        .collect()
}

/// Sanitizes to a single line, truncates to `MAX_NAME_LEN` UTF-16 units, then trims.
fn clean_name(raw: &str) -> String {
    let sanitized = sanitize_single_line_name(raw);
    trim_whitespace(truncate_utf16(&sanitized, MAX_NAME_LEN)).to_string()
}

// Load-time HP normalization. Materializes a concrete `hp` and an
// `hp_manual` flag for every job-holding slot:
//   - `unset` -> no HP, no flag (data-model invariant).
//   - `hp_manual` present (post-feature file) -> preserve the flag; the stored
//     `hp` is authoritative (resolve a default only if it's somehow missing).
//   - `hp_manual` absent (pre-feature file) -> a set `hp` was always a hand-edit
//     (hp_manual = true); a blank slot materializes to the current default
//     (hp_manual = false). This is the one place a current Job HP default
//     reaches an old file.
fn validate_player_slot(v: &Value, path: &str, defaults: &JobHpDefaults) -> R<PlayerSlot> {
    let o = as_object(Some(v), path)?;
    let mut slot = PlayerSlot {
        id: str_field(o, path, "id")?,
        job: job_or_unset_field(o, path, "job")?,
        name_label: None,
        hp: None,
        hp_manual: None,
        mind: None,
        mind_manual: None,
        strength: None,
        strength_manual: None,
        first_draw: None,
    };
    if let Some(name_label) = opt_str_field(o, path, "name_label")? {
        let cleaned = clean_name(&name_label);
        if !cleaned.is_empty() {
            slot.name_label = Some(cleaned);
        }
    }
    let hp = opt_num_field(o, path, "hp")?;
    if let Some(hp) = hp {
        if hp < 0.0 {
            return Err(verr(child_path(path, "hp"), "must be >= 0"));
        }
    }
    let hp_manual = opt_bool_field(o, path, "hp_manual")?;
    let mind = opt_num_field(o, path, "mind")?;
    let mind_manual = opt_bool_field(o, path, "mind_manual")?;
    if mind.is_some_and(|m| m < 0.0) {
        return Err(verr(child_path(path, "mind"), "must be >= 0"));
    }
    let strength = opt_num_field(o, path, "strength")?;
    let strength_manual = opt_bool_field(o, path, "strength_manual")?;
    if strength.is_some_and(|s| s < 0.0) {
        return Err(verr(child_path(path, "strength"), "must be >= 0"));
    }
    // Shape only: the engine ignores it on a slot that is not an Astrologian.
    slot.first_draw = match opt_str_field(o, path, "first_draw")? {
        None => None,
        Some(s) => Some(
            FirstDraw::parse(&s)
                .ok_or_else(|| verr(child_path(path, "first_draw"), "must be 'umbral'"))?,
        ),
    };

    let JobOrUnset::Job(job) = slot.job else {
        return Ok(slot); // no HP / no flag on an unset slot
    };
    // Mind belongs to healer slots only; on any other job it is dropped.
    if job.role() == Role::Healer {
        slot.mind = mind;
        slot.mind_manual = mind_manual;
    }
    // Strength belongs to tank slots only, likewise.
    if job.role() == Role::Tank {
        slot.strength = strength;
        slot.strength_manual = strength_manual;
    }
    if let Some(manual) = hp_manual {
        // Post-feature file: trust the stored flag and value.
        slot.hp = Some(hp.unwrap_or_else(|| resolve_default_hp(job, defaults)));
        slot.hp_manual = Some(manual);
    } else if let Some(hp) = hp {
        slot.hp = Some(hp);
        slot.hp_manual = Some(true);
    } else {
        slot.hp = Some(resolve_default_hp(job, defaults));
        slot.hp_manual = Some(false);
    }
    Ok(slot)
}

fn validate_roster(v: Option<&Value>, path: &str, defaults: &JobHpDefaults) -> R<[PlayerSlot; 8]> {
    let arr = match v {
        Some(Value::Array(a)) => a,
        _ => return Err(verr(path, "expected an array")),
    };
    if arr.len() != 8 {
        return Err(verr(
            path,
            format!("must have exactly 8 slots (got {})", arr.len()),
        ));
    }
    let slots = arr
        .iter()
        .enumerate()
        .map(|(i, el)| validate_player_slot(el, &format!("{path}[{i}]"), defaults))
        .collect::<R<Vec<_>>>()?;
    <[PlayerSlot; 8]>::try_from(slots).map_err(|_| verr(path, "must have exactly 8 slots"))
}

fn validate_boss_ability_type(v: &Value, path: &str) -> R<BossAbilityType> {
    let o = as_object(Some(v), path)?;
    let raw_name = clean_name(&str_field(o, path, "name")?);
    if raw_name.is_empty() {
        return Err(verr(child_path(path, "name"), "must not be empty"));
    }
    let id = str_field(o, path, "id")?;
    // Silent clamp matches the store's clamp_base_damage: typos in the JSON
    // (a trailing zero) are forgiven rather than blocking the import.
    let base_damage = MAX_BASE_DAMAGE.min(non_negative_field(o, path, "base_damage")?);
    let damage_type = enum_field(
        o,
        path,
        "damage_type",
        DamageType::parse,
        &damage_type_names(),
    )?;
    let target_pattern = enum_field(
        o,
        path,
        "target_pattern",
        TargetPattern::parse,
        &target_pattern_names(),
    )?;
    let boss_targetable = bool_field(o, path, "boss_targetable")?;
    let description = opt_str_field(o, path, "description")?
        .map(|d| truncate_utf16(&sanitize_description(&d), MAX_DESC_LEN).to_string());
    let tank_buster = validate_tank_buster(o, path, target_pattern)?;
    let alias = opt_str_field(o, path, "alias")?
        .map(|a| clean_name(&a))
        .filter(|a| !a.is_empty());
    let multi_hit = validate_multi_hit(o, path, tank_buster.is_some())?;
    Ok(BossAbilityType {
        id,
        name: raw_name,
        base_damage,
        damage_type,
        target_pattern,
        boss_targetable,
        description,
        tank_buster,
        alias,
        multi_hit,
    })
}

/// A whole number of hits in `1..=MAX_TANK_BUSTER_HITS`; absent = 1.
fn validate_hits(o: &Map<String, Value>, path: &str) -> R<u8> {
    match opt_num_field(o, path, "hits")? {
        None => Ok(1),
        Some(n) if n.fract() == 0.0 && (1.0..=f64::from(MAX_TANK_BUSTER_HITS)).contains(&n) => {
            Ok(n as u8)
        }
        Some(_) => Err(verr(
            child_path(path, "hits"),
            format!("must be a whole number from 1 to {MAX_TANK_BUSTER_HITS}"),
        )),
    }
}

/// A whole number of seconds in the allowed range; absent = the default.
fn validate_hit_spacing(o: &Map<String, Value>, path: &str) -> R<f64> {
    match opt_num_field(o, path, "hit_spacing_sec")? {
        None => Ok(DEFAULT_HIT_SPACING_SEC),
        Some(n)
            if n.fract() == 0.0 && (MIN_HIT_SPACING_SEC..=MAX_HIT_SPACING_SEC).contains(&n) =>
        {
            Ok(n)
        }
        Some(_) => Err(verr(
            child_path(path, "hit_spacing_sec"),
            format!(
                "must be a whole number of seconds from {MIN_HIT_SPACING_SEC} to {MAX_HIT_SPACING_SEC}"
            ),
        )),
    }
}

/// The optional `multi_hit` object of a regular boss ability type; a tank buster keeps
/// its series in `tank_buster`, so the two together are rejected. One hit reads as none.
fn validate_multi_hit(
    o: &Map<String, Value>,
    path: &str,
    is_tank_buster: bool,
) -> R<Option<MultiHit>> {
    if o.get("multi_hit").is_none() {
        return Ok(None);
    }
    if is_tank_buster {
        return Err(verr(
            child_path(path, "multi_hit"),
            "a tank buster keeps its hits in tank_buster",
        ));
    }
    let mh_path = child_path(path, "multi_hit");
    let mh = obj_field(o, path, "multi_hit")?;
    let hits = validate_hits(mh, &mh_path)?;
    let hit_spacing_sec = validate_hit_spacing(mh, &mh_path)?;
    Ok((hits > 1).then_some(MultiHit {
        hits,
        hit_spacing_sec,
    }))
}

/// The optional `tank_buster` object of a boss ability type. A tank buster is never
/// `raidwide`; `hits` is a whole number in `1..=MAX_TANK_BUSTER_HITS` (absent = 1) and
/// `hit_spacing_sec` a whole number of seconds in the allowed range (absent = the
/// default); `all_tanks` is absent = `true`.
fn validate_tank_buster(
    o: &Map<String, Value>,
    path: &str,
    target_pattern: TargetPattern,
) -> R<Option<TankBuster>> {
    if o.get("tank_buster").is_none() {
        return Ok(None);
    }
    let tb_path = child_path(path, "tank_buster");
    let tb = obj_field(o, path, "tank_buster")?;
    if target_pattern == TargetPattern::Raidwide {
        return Err(verr(
            child_path(path, "target_pattern"),
            "a tank buster must be targeted or stack",
        ));
    }
    let all_tanks = opt_bool_field(tb, &tb_path, "all_tanks")?.unwrap_or(true);
    let hits = validate_hits(tb, &tb_path)?;
    let hit_spacing_sec = validate_hit_spacing(tb, &tb_path)?;
    Ok(Some(TankBuster {
        all_tanks,
        hits,
        hit_spacing_sec,
    }))
}

fn damage_type_names() -> Vec<&'static str> {
    DamageType::ALL.iter().map(|d| d.as_str()).collect()
}

fn target_pattern_names() -> Vec<&'static str> {
    TargetPattern::ALL.iter().map(|d| d.as_str()).collect()
}

fn validate_observed_damage_entry(v: &Value, path: &str) -> R<ObservedDamageEntry> {
    let o = as_object(Some(v), path)?;
    let dpp_path = child_path(path, "damage_per_player");
    let damage_per_player = arr_field(o, path, "damage_per_player")?
        .iter()
        .enumerate()
        .map(|(i, el)| match el.as_f64() {
            Some(f) if el.is_number() && f.is_finite() => Ok(f),
            _ => Err(verr(format!("{dpp_path}[{i}]"), "expected a finite number")),
        })
        .collect::<R<Vec<_>>>()?;
    Ok(ObservedDamageEntry {
        source_label: str_field(o, path, "source_label")?,
        imported_at: str_field(o, path, "imported_at")?,
        damage_per_player,
    })
}

fn validate_boss_ability_instance(v: &Value, path: &str) -> R<BossAbilityInstance> {
    let o = as_object(Some(v), path)?;
    let id = str_field(o, path, "id")?;
    let type_id = str_field(o, path, "type_id")?;
    let effect_time = non_negative_field(o, path, "effect_time")?;
    let target_slot_ids = string_array_field(o, path, "target_slot_ids")?;
    // Missing/legacy (pre-schema-2 or boss-timeline) -> [] = full heal = today.
    // Older files carry no such field; the empty default preserves their meaning.
    let no_full_heal_slot_ids = if o.get("no_full_heal_slot_ids").is_none() {
        Vec::new()
    } else {
        string_array_field(o, path, "no_full_heal_slot_ids")?
    };
    let od_path = child_path(path, "observed_damage");
    let observed_damage = arr_field(o, path, "observed_damage")?
        .iter()
        .enumerate()
        .map(|(i, el)| validate_observed_damage_entry(el, &format!("{od_path}[{i}]")))
        .collect::<R<Vec<_>>>()?;
    let overrides = validate_instance_overrides(o, path)?;
    let label = validate_label(o, path)?;
    let mut no_full_heal_slot_ids = no_full_heal_slot_ids;
    let series = validate_series(o, path, &id)?.map(|mut series| {
        // Each hit keeps its own no-full-heal slots; a list on the placement
        // belongs to its first hit.
        let first = &mut series.hits[0].no_full_heal_slot_ids;
        for slot in std::mem::take(&mut no_full_heal_slot_ids) {
            if !first.contains(&slot) {
                first.push(slot);
            }
        }
        series
    });
    Ok(BossAbilityInstance {
        id,
        type_id,
        effect_time,
        target_slot_ids,
        no_full_heal_slot_ids,
        observed_damage,
        overrides,
        label,
        series,
    })
}

/// The optional `label` of a placement or hit: cleaned like a name; blank = none.
fn validate_label(o: &Map<String, Value>, path: &str) -> R<Option<String>> {
    Ok(opt_str_field(o, path, "label")?
        .map(|l| clean_name(&l))
        .filter(|l| !l.is_empty()))
}

/// The optional `series` object of a multi-hit placement: `hit_spacing_sec` as on
/// a type, and 2 to `MAX_TANK_BUSTER_HITS` hits with distinct ids, the first one
/// carrying the placement's id and no offset.
fn validate_series(o: &Map<String, Value>, path: &str, id: &str) -> R<Option<HitSeries>> {
    if o.get("series").is_none() {
        return Ok(None);
    }
    let s_path = child_path(path, "series");
    let so = obj_field(o, path, "series")?;
    let hit_spacing_sec = validate_hit_spacing(so, &s_path)?;
    let hits_path = child_path(&s_path, "hits");
    let arr = arr_field(so, &s_path, "hits")?;
    if !(2..=usize::from(MAX_TANK_BUSTER_HITS)).contains(&arr.len()) {
        return Err(verr(
            hits_path,
            format!("must have 2 to {MAX_TANK_BUSTER_HITS} entries"),
        ));
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut hits = Vec::with_capacity(arr.len());
    for (i, el) in arr.iter().enumerate() {
        let h_path = format!("{hits_path}[{i}]");
        let ho = as_object(Some(el), &h_path)?;
        let hit_id = str_field(ho, &h_path, "id")?;
        if i == 0 && hit_id != id {
            return Err(verr(
                child_path(&h_path, "id"),
                "the first hit must carry the placement's id",
            ));
        }
        if !seen.insert(hit_id.clone()) {
            return Err(verr(
                child_path(&h_path, "id"),
                "duplicates another hit's id",
            ));
        }
        let offset_sec = match opt_num_field(ho, &h_path, "offset_sec")? {
            Some(_) if i == 0 => {
                return Err(verr(
                    child_path(&h_path, "offset_sec"),
                    "the first hit has no offset",
                ))
            }
            Some(n) if !(0.0..=MAX_FIGHT_DURATION_SEC).contains(&n) => {
                return Err(verr(
                    child_path(&h_path, "offset_sec"),
                    format!("must be from 0 to {MAX_FIGHT_DURATION_SEC}"),
                ))
            }
            other => other,
        };
        let no_full_heal_slot_ids = if ho.get("no_full_heal_slot_ids").is_none() {
            Vec::new()
        } else {
            string_array_field(ho, &h_path, "no_full_heal_slot_ids")?
        };
        // Absent = the hit lands on the placement's targets.
        let target_slot_ids = if ho.get("target_slot_ids").is_none() {
            None
        } else {
            Some(string_array_field(ho, &h_path, "target_slot_ids")?)
        };
        hits.push(SeriesHit {
            id: hit_id,
            offset_sec,
            label: validate_label(ho, &h_path)?,
            overrides: validate_instance_overrides(ho, &h_path)?,
            no_full_heal_slot_ids,
            target_slot_ids,
        });
    }
    Ok(Some(HitSeries {
        hit_spacing_sec,
        hits,
    }))
}

/// The optional `overrides` object of a boss ability instance; absent = none. Whether
/// an override fits the instance's type is checked by [`assert_override_rules`].
fn validate_instance_overrides(o: &Map<String, Value>, path: &str) -> R<BossInstanceOverrides> {
    if o.get("overrides").is_none() {
        return Ok(BossInstanceOverrides::default());
    }
    let ov_path = child_path(path, "overrides");
    let ov = obj_field(o, path, "overrides")?;
    let base_damage = if ov.get("base_damage").is_none() {
        None
    } else {
        Some(MAX_BASE_DAMAGE.min(non_negative_field(ov, &ov_path, "base_damage")?))
    };
    let damage_type = if ov.get("damage_type").is_none() {
        None
    } else {
        Some(enum_field(
            ov,
            &ov_path,
            "damage_type",
            DamageType::parse,
            &damage_type_names(),
        )?)
    };
    let target_pattern = if ov.get("target_pattern").is_none() {
        None
    } else {
        Some(enum_field(
            ov,
            &ov_path,
            "target_pattern",
            TargetPattern::parse,
            &target_pattern_names(),
        )?)
    };
    Ok(BossInstanceOverrides {
        base_damage,
        damage_type,
        target_pattern,
        boss_targetable: opt_bool_field(ov, &ov_path, "boss_targetable")?,
        all_tanks: opt_bool_field(ov, &ov_path, "all_tanks")?,
    })
}

fn validate_coverage_override(v: &Value, path: &str) -> R<CoverageOverride> {
    let o = as_object(Some(v), path)?;
    Ok(CoverageOverride {
        ability_instance_id: str_field(o, path, "ability_instance_id")?,
        mode: enum_field(
            o,
            path,
            "mode",
            CoverageOverrideMode::parse,
            &["force_include", "force_exclude"],
        )?,
    })
}

// Mit effect times alone may be negative -- down to the timeline's Start
// (-pre_pull_sec) per the Pre-pull section rules. Boss instances and
// phases keep the non-negative gate.
fn validate_mitigation_instance(v: &Value, path: &str, pre_pull_sec: f64) -> R<MitigationInstance> {
    let o = as_object(Some(v), path)?;
    let effect_time = num_field(o, path, "effect_time")?;
    if effect_time < -pre_pull_sec {
        return Err(verr(
            child_path(path, "effect_time"),
            format!("must be >= {}", format_number(-pre_pull_sec)),
        ));
    }
    let id = str_field(o, path, "id")?;
    let type_id = str_field(o, path, "type_id")?;
    let player_slot_id = str_field(o, path, "player_slot_id")?;
    let target_slot_ids = string_array_field(o, path, "target_slot_ids")?;
    let co_path = child_path(path, "coverage_overrides");
    let coverage_overrides = arr_field(o, path, "coverage_overrides")?
        .iter()
        .enumerate()
        .map(|(i, el)| validate_coverage_override(el, &format!("{co_path}[{i}]")))
        .collect::<R<Vec<_>>>()?;
    let mut out = MitigationInstance {
        id,
        type_id,
        player_slot_id,
        effect_time,
        target_slot_ids,
        charge_row: None,
        coverage_overrides,
        parent_instance_id: None,
        held_duration_seconds: None,
        end_after_seconds: None,
        only_slot_ids: None,
        crit: false,
        amount: None,
    };
    if let Some(charge_row) = opt_num_field(o, path, "charge_row")? {
        if charge_row < 0.0 {
            return Err(verr(child_path(path, "charge_row"), "must be >= 0"));
        }
        out.charge_row = Some(charge_row);
    }
    out.parent_instance_id = opt_str_field(o, path, "parent_instance_id")?;
    if let Some(held) = opt_num_field(o, path, "held_duration_seconds")? {
        if held < 0.0 {
            return Err(verr(
                child_path(path, "held_duration_seconds"),
                "must be >= 0",
            ));
        }
        out.held_duration_seconds = Some(held);
    }
    if let Some(end) = opt_num_field(o, path, "end_after_seconds")? {
        if end <= 0.0 {
            return Err(verr(child_path(path, "end_after_seconds"), "must be > 0"));
        }
        out.end_after_seconds = Some(end);
    }
    if o.get("only_slot_ids").is_some() {
        out.only_slot_ids = Some(validate_only_slot_ids(o, path)?);
    }
    out.crit = opt_bool_field(o, path, "crit")?.unwrap_or(false);
    if let Some(amount) = opt_num_field(o, path, "amount")? {
        if amount < 0.0 || amount.fract() != 0.0 || amount > f64::from(u32::MAX) {
            return Err(verr(
                child_path(path, "amount"),
                "must be a non-negative integer",
            ));
        }
        out.amount = Some(amount as u32);
    }
    Ok(out)
}

// Non-empty, no empty entry, no repeated entry. Whether the ids are roster slots
// is not checked here: the engine ignores an id that is not one.
fn validate_only_slot_ids(o: &Map<String, Value>, path: &str) -> R<Vec<String>> {
    let ids = string_array_field(o, path, "only_slot_ids")?;
    let ids_path = child_path(path, "only_slot_ids");
    if ids.is_empty() {
        return Err(verr(ids_path, "must not be empty"));
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for (i, id) in ids.iter().enumerate() {
        if id.is_empty() {
            return Err(verr(format!("{ids_path}[{i}]"), "must not be empty"));
        }
        if !seen.insert(id) {
            return Err(verr(
                format!("{ids_path}[{i}]"),
                "duplicates an earlier entry",
            ));
        }
    }
    Ok(ids)
}

/// Validates the `phases` array. An empty name falls back to the default name of the
/// phase's kind and its number among phases of that kind.
fn validate_phases(arr: &[Value], path: &str) -> R<Vec<Phase>> {
    let mut phases = arr
        .iter()
        .enumerate()
        .map(|(i, el)| validate_phase(el, &format!("{path}[{i}]"), i))
        .collect::<R<Vec<_>>>()?;
    let labels = phase_labels(&phases);
    for (p, label) in phases.iter_mut().zip(labels) {
        if p.name.is_empty() {
            p.name = default_phase_name(p.kind, label.number);
        }
    }
    Ok(phases)
}

/// One phase; a blank name stays empty for [`validate_phases`] to fill in.
fn validate_phase(v: &Value, path: &str, index: usize) -> R<Phase> {
    let o = as_object(Some(v), path)?;
    let name = clean_name(&str_field(o, path, "name")?);
    let kind = match opt_str_field(o, path, "kind")?.as_deref() {
        None | Some("phase") => PhaseKind::Phase,
        Some("intermission") if index > 0 => PhaseKind::Intermission,
        Some("intermission") => {
            return Err(verr(
                child_path(path, "kind"),
                "the first phase cannot be an intermission",
            ))
        }
        Some(_) => {
            return Err(verr(
                child_path(path, "kind"),
                "must be one of phase, intermission",
            ))
        }
    };
    Ok(Phase {
        id: str_field(o, path, "id")?,
        start_time: non_negative_field(o, path, "start_time")?,
        name,
        kind,
    })
}

fn validate_freeform_note(v: &Value, path: &str) -> R<FreeformNote> {
    let o = as_object(Some(v), path)?;
    let id = str_field(o, path, "id")?;
    let timestamp = num_field(o, path, "timestamp")?;
    let text = str_field(o, path, "text")?;
    let lane_id = opt_str_field(o, path, "lane_id")?;
    Ok(FreeformNote {
        id,
        timestamp,
        lane_id,
        text,
    })
}

fn validate_metadata(o: &Map<String, Value>, path: &str) -> R<TimelineMetadata> {
    let raw_duration = num_field(o, path, "fight_duration_sec")?;
    if raw_duration < 1.0 {
        return Err(verr(child_path(path, "fight_duration_sec"), "must be >= 1"));
    }
    // Silent clamp matches set_fight_duration. The store's load_timeline path does
    // not re-clamp, so this is the last line of defense for the full-Timeline
    // import. Instances/phases past the cap stay in the file; set_fight_duration
    // (or the next edit) will cull them via the same code path the user hits.
    let fight_duration_sec = MAX_FIGHT_DURATION_SEC.min(raw_duration);
    // Absent => 0 (no Pre-pull section) so every pre-feature file keeps loading
    // unchanged. Silent clamp matches set_pre_pull_duration.
    let raw_pre_pull = opt_num_field(o, path, "pre_pull_duration_sec")?;
    if let Some(p) = raw_pre_pull {
        if p < 0.0 {
            return Err(verr(
                child_path(path, "pre_pull_duration_sec"),
                "must be >= 0",
            ));
        }
    }
    let pre_pull_duration_sec = MAX_PRE_PULL_SEC.min(raw_pre_pull.unwrap_or(0.0));
    let name_trimmed = clean_name(&str_field(o, path, "name")?);
    let boss_trimmed = clean_name(&str_field(o, path, "boss_name")?);
    Ok(TimelineMetadata {
        name: if name_trimmed.is_empty() {
            "Untitled Timeline".to_string()
        } else {
            name_trimmed
        },
        boss_name: if boss_trimmed.is_empty() {
            "Boss Name".to_string()
        } else {
            boss_trimmed
        },
        fight_duration_sec,
        pre_pull_duration_sec: Some(pre_pull_duration_sec),
        created_at: str_field(o, path, "created_at")?,
        updated_at: str_field(o, path, "updated_at")?,
    })
}

fn map_validated<T>(arr: &[Value], path: &str, f: impl Fn(&Value, &str) -> R<T>) -> R<Vec<T>> {
    arr.iter()
        .enumerate()
        .map(|(i, el)| f(el, &format!("{path}[{i}]")))
        .collect()
}

pub fn validate_timeline_file(parsed: &Value, defaults: &JobHpDefaults) -> R<TimelineFile> {
    let o = as_object(Some(parsed), "$")?;
    let types_arr = arr_field(o, "$", "boss_ability_types")?;
    assert_cap(types_arr, MAX_BOSS_ABILITY_TYPES, "$.boss_ability_types")?;
    let boss_instances_arr = arr_field(o, "$", "boss_ability_instances")?;
    assert_cap(
        boss_instances_arr,
        MAX_BOSS_ABILITY_INSTANCES,
        "$.boss_ability_instances",
    )?;
    let mit_instances_arr = arr_field(o, "$", "mitigation_instances")?;
    assert_cap(
        mit_instances_arr,
        MAX_MITIGATION_INSTANCES,
        "$.mitigation_instances",
    )?;
    let phases_arr = arr_field(o, "$", "phases")?;
    assert_cap(phases_arr, MAX_PHASES, "$.phases")?;
    let metadata = validate_metadata(obj_field(o, "$", "metadata")?, "$.metadata")?;
    let boss_ability_types = map_validated(
        types_arr,
        "$.boss_ability_types",
        validate_boss_ability_type,
    )?;
    assert_unique_type_names(&boss_ability_types, "$.boss_ability_types")?;
    let boss_ability_instances = map_validated(
        boss_instances_arr,
        "$.boss_ability_instances",
        validate_boss_ability_instance,
    )?;
    assert_type_references(
        &boss_ability_instances,
        &boss_ability_types,
        "$.boss_ability_instances",
    )?;
    assert_override_rules(
        &boss_ability_instances,
        &boss_ability_types,
        "$.boss_ability_instances",
    )?;
    assert_series_ids_unique(&boss_ability_instances, "$.boss_ability_instances")?;
    let pre_pull = metadata.pre_pull_duration_sec.unwrap_or(0.0);
    let mitigation_instances =
        map_validated(mit_instances_arr, "$.mitigation_instances", |el, path| {
            validate_mitigation_instance(el, path, pre_pull)
        })?;
    assert_no_duplicate_mit_placements(&mitigation_instances, "$.mitigation_instances")?;
    let phases = validate_phases(phases_arr, "$.phases")?;
    // Cull instances and phases that lie past the clamped fight_duration_sec.
    // Same rule as set_fight_duration: instance.effect_time <= clamped, phase.start_time
    // < clamped. The store's load_timeline does not re-clamp, so this is the last
    // line of defense.
    let (boss_ability_instances, mitigation_instances, phases) = cull_past_duration(
        metadata.fight_duration_sec,
        boss_ability_instances,
        mitigation_instances,
        phases,
    );
    // Evaluation order: roster is validated AFTER the
    // culling above, freeform_notes last.
    let roster = validate_roster(o.get("roster"), "$.roster", defaults)?;
    let notes_arr = arr_field(o, "$", "freeform_notes")?;
    let freeform_notes = map_validated(notes_arr, "$.freeform_notes", validate_freeform_note)?;
    Ok(TimelineFile {
        schema_version: TIMELINE_SCHEMA_VERSION,
        kind: "timeline".to_string(),
        metadata,
        roster,
        boss_ability_types,
        boss_ability_instances,
        mitigation_instances,
        phases,
        freeform_notes,
    })
}

pub fn validate_boss_timeline_file(parsed: &Value) -> R<BossTimelineFile> {
    let o = as_object(Some(parsed), "$")?;
    let raw_duration = num_field(o, "$", "fight_duration_sec")?;
    if raw_duration < 1.0 {
        return Err(verr("$.fight_duration_sec", "must be >= 1"));
    }
    // Silent clamp matches the full-Timeline path and the store's
    // replace_boss_timeline. Instances/phases past the cap are culled below.
    let fight_duration_sec = MAX_FIGHT_DURATION_SEC.min(raw_duration);
    let types_arr = arr_field(o, "$", "boss_ability_types")?;
    assert_cap(types_arr, MAX_BOSS_ABILITY_TYPES, "$.boss_ability_types")?;
    let boss_instances_arr = arr_field(o, "$", "boss_ability_instances")?;
    assert_cap(
        boss_instances_arr,
        MAX_BOSS_ABILITY_INSTANCES,
        "$.boss_ability_instances",
    )?;
    let phases_arr = arr_field(o, "$", "phases")?;
    assert_cap(phases_arr, MAX_PHASES, "$.phases")?;
    let boss_ability_types = map_validated(
        types_arr,
        "$.boss_ability_types",
        validate_boss_ability_type,
    )?;
    assert_unique_type_names(&boss_ability_types, "$.boss_ability_types")?;
    let boss_ability_instances = map_validated(
        boss_instances_arr,
        "$.boss_ability_instances",
        validate_boss_ability_instance,
    )?;
    assert_type_references(
        &boss_ability_instances,
        &boss_ability_types,
        "$.boss_ability_instances",
    )?;
    assert_override_rules(
        &boss_ability_instances,
        &boss_ability_types,
        "$.boss_ability_instances",
    )?;
    assert_series_ids_unique(&boss_ability_instances, "$.boss_ability_instances")?;
    let phases = validate_phases(phases_arr, "$.phases")?;
    let (boss_ability_instances, _, phases) = cull_past_duration(
        fight_duration_sec,
        boss_ability_instances,
        Vec::new(),
        phases,
    );
    let boss_name = {
        let t = clean_name(&str_field(o, "$", "boss_name")?);
        if t.is_empty() {
            "Boss Name".to_string()
        } else {
            t
        }
    };
    Ok(BossTimelineFile {
        schema_version: TIMELINE_SCHEMA_VERSION,
        kind: "boss_timeline".to_string(),
        boss_name,
        fight_duration_sec,
        boss_ability_types,
        boss_ability_instances,
        phases,
    })
}

// Filters out instances/phases past the clamped fight_duration_sec. Follows
// set_fight_duration's instance rules (effect_time <= clamped) and phase rule
// (start_time < clamped). Unlike the store, we do not collapse single-phase
// survivors to [] -- the file is authoritative; if it carries one phase, we
// respect that (tile-the-fight is a UI-edit invariant, not an import one).
fn cull_past_duration(
    clamped: f64,
    boss_instances: Vec<BossAbilityInstance>,
    mit_instances: Vec<MitigationInstance>,
    phases: Vec<Phase>,
) -> (
    Vec<BossAbilityInstance>,
    Vec<MitigationInstance>,
    Vec<Phase>,
) {
    (
        boss_instances
            .into_iter()
            .filter(|i| i.effect_time <= clamped)
            .map(|mut i| {
                trim_series_to(&mut i, clamped);
                i
            })
            .collect(),
        mit_instances
            .into_iter()
            .filter(|m| m.effect_time <= clamped)
            .collect(),
        phases
            .into_iter()
            .filter(|p| p.start_time < clamped)
            .collect(),
    )
}

// Boss ability type names must be unique within a timeline among tank busters and
// among regular abilities (a buster and a regular ability may share a name). Matches
// the store's DuplicateName check (normalize_name_for_compare collapses NBSP,
// ZWJ/ZWNJ, whitespace runs, and case). Rejecting on import keeps the
// picker UI single-valued and stops dupes from sneaking in via hand-edit.
fn assert_unique_type_names(types: &[BossAbilityType], path: &str) -> R<()> {
    let mut seen: HashMap<(bool, String), usize> = HashMap::new();
    for (i, t) in types.iter().enumerate() {
        let key = (t.tank_buster.is_some(), normalize_name_for_compare(&t.name));
        if let Some(prev) = seen.get(&key) {
            return Err(verr(
                format!("{path}[{i}].name"),
                format!("duplicates {path}[{prev}].name (case-insensitive)"),
            ));
        }
        seen.insert(key, i);
    }
    Ok(())
}

// Every boss_ability_instance.type_id must resolve to a known
// boss_ability_types[].id. The damage engine survives a dangling reference
// (every slot result is `None`), but the user would see an instance on the
// canvas with no damage chip -- better to reject so they fix the file.
fn assert_type_references(
    instances: &[BossAbilityInstance],
    types: &[BossAbilityType],
    path: &str,
) -> R<()> {
    let known: HashSet<&str> = types.iter().map(|t| t.id.as_str()).collect();
    for (i, inst) in instances.iter().enumerate() {
        if !known.contains(inst.type_id.as_str()) {
            return Err(verr(
                format!("{path}[{i}].type_id"),
                "does not reference any boss_ability_types[].id",
            ));
        }
    }
    Ok(())
}

// A series hit's id keys damage results, coverage overrides and conflicts, so it must
// not repeat a placement's id or another series' hit id. (The first hit carries its
// placement's id by rule and is skipped.)
fn assert_series_ids_unique(instances: &[BossAbilityInstance], path: &str) -> R<()> {
    let mut seen: HashSet<&str> = instances.iter().map(|i| i.id.as_str()).collect();
    for (i, inst) in instances.iter().enumerate() {
        for (h, hit) in inst
            .series
            .iter()
            .flat_map(|s| s.hits.iter())
            .enumerate()
            .skip(1)
        {
            if !seen.insert(hit.id.as_str()) {
                return Err(verr(
                    format!("{path}[{i}].series.hits[{h}].id"),
                    "duplicates another placement or hit id",
                ));
            }
        }
    }
    Ok(())
}

// A tank buster is never raidwide, and only a tank buster has `all_tanks`: reject an
// instance override that says otherwise. Dangling type ids are caught beforehand.
fn assert_override_rules(
    instances: &[BossAbilityInstance],
    types: &[BossAbilityType],
    path: &str,
) -> R<()> {
    let is_buster: HashMap<&str, bool> = types
        .iter()
        .map(|t| (t.id.as_str(), t.tank_buster.is_some()))
        .collect();
    for (i, inst) in instances.iter().enumerate() {
        let buster = is_buster
            .get(inst.type_id.as_str())
            .copied()
            .unwrap_or(false);
        let hit_overrides = inst.series.iter().flat_map(|s| {
            s.hits
                .iter()
                .enumerate()
                .map(move |(h, hit)| (format!("{path}[{i}].series.hits[{h}]"), &hit.overrides))
        });
        for (at, o) in
            std::iter::once((format!("{path}[{i}]"), &inst.overrides)).chain(hit_overrides)
        {
            if buster && o.target_pattern == Some(TargetPattern::Raidwide) {
                return Err(verr(
                    format!("{at}.overrides.target_pattern"),
                    "a tank buster must be targeted or stack",
                ));
            }
            if !buster && o.all_tanks.is_some() {
                return Err(verr(
                    format!("{at}.overrides.all_tanks"),
                    "only a tank buster can hit every tank",
                ));
            }
        }
    }
    Ok(())
}

// Per CONTEXT.md "Bar": two mit instances on the same sub-lane (same slot +
// same type) can never share `[effect_time, effect_time + cooldown_seconds]`.
// UI placement and drag enforce this; this catches the hand-edited case where
// a JSON file slips two instances onto the same (slot, type) at the same
// effect_time -- the strictly-data-only collision the validator can detect
// without consulting the mit library for cooldown spans. Real cooldown-window
// overlap goes uncaught; set_fight_duration and the first user drag will
// reconcile it via the snap-to-earliest-legal placement rule.
fn assert_no_duplicate_mit_placements(instances: &[MitigationInstance], path: &str) -> R<()> {
    // NUL-joined key `{slot}\0{type}\0{effect_time}`.
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (i, m) in instances.iter().enumerate() {
        let key = format!(
            "{}\u{0}{}\u{0}{}",
            m.player_slot_id,
            m.type_id,
            format_number(m.effect_time)
        );
        if let Some(prev) = seen.get(&key) {
            return Err(verr(
                format!("{path}[{i}]"),
                format!(
                    "duplicates {path}[{prev}]: another mitigation instance on the same slot, type, and effect_time"
                ),
            ));
        }
        seen.insert(key, i);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
