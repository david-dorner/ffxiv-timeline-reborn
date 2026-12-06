//! App-global preferences: personal authoring settings stored in their own
//! AppData JSON files, never inside a timeline file. Each module holds the
//! preference's type + defaults, the store-action methods (with clamping and
//! validation), and the forgiving
//! `parse_*` / `serialize_*` pair. File I/O is in [`crate::persistence::storage`].

pub mod ability_colors;
pub mod app_settings;
pub mod appearance;
pub mod declined_update;
pub mod job_hp_defaults;
pub mod mit_lane_layout;
pub mod share_options;

use serde_json::{Map, Value};

/// The parsed JSON as an object, or `None` for non-JSON text, arrays, and every
/// non-object value -- the shared prologue of every forgiving parse.
pub(crate) fn parse_object(json: &str) -> Option<Map<String, Value>> {
    match serde_json::from_str::<Value>(json) {
        Ok(Value::Object(o)) => Some(o),
        _ => None,
    }
}

/// `v` if it is a JSON boolean, else `fallback`.
pub(crate) fn bool_or(v: Option<&Value>, fallback: bool) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        _ => fallback,
    }
}
