//! The pure domain: types, damage math, coverage, conflicts, placement legality.
//! Nothing here touches the UI or the filesystem.

pub mod barrier_size;
pub mod boss_ability_name;
pub mod cast_resolution;
pub mod charges;
pub mod conflicts;
pub mod coverage;
pub mod damage;
pub mod effects;
pub mod evaluate_timeline;
pub mod hit_series;
pub mod job_hp;
pub mod mit_reference;
pub mod mit_windows;
pub mod phases;
pub mod placement;
pub mod resources;
pub mod sanitize_text;
pub mod tank_buster;
pub mod targeting;
#[cfg(test)]
pub(crate) mod test_support;
pub mod types;
