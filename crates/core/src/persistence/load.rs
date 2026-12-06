//! On-launch load of the preferences and the timeline library.
//!
//! The UI withholds the home screen (and arms auto-save, see [`super::auto_save`])
//! until [`load_app_data`] returns -- that order is what prevents auto-save from echoing
//! the load back to disk. The load is complete once this returns, so the result carries no
//! "loaded" flag.

use std::path::Path;

use crate::domain::job_hp::JobHpDefaults;
use crate::prefs::ability_colors::AbilityColorsStore;
use crate::prefs::app_settings::AppSettingsStore;
use crate::prefs::job_hp_defaults::JobHpDefaultsStore;
use crate::prefs::mit_lane_layout::MitLaneLayoutStore;
use crate::prefs::share_options::ShareOptionsStore;

use super::library::{
    adopt_working_timeline, load_library, save_library_index, Adoption, Library,
    UNREADABLE_WORKING_FILE,
};
use super::storage::{
    load_ability_colors, load_app_settings, load_job_hp_defaults, load_mit_lane_layout,
    load_share_options, StorageError,
};

/// Everything loaded at launch. The preference steps run in this order (Job HP
/// defaults, Ability colors, Mit lane layout, Share options,
/// App settings)
/// and the first failure stops them: stores for steps that already ran are
/// populated, the rest are left at their defaults, and `error` is set. The library
/// is loaded either way.
#[derive(Debug)]
pub struct LoadResult {
    pub job_hp_defaults: JobHpDefaultsStore,
    pub ability_colors: AbilityColorsStore,
    pub mit_lane_layout: MitLaneLayoutStore,
    pub share_options: ShareOptionsStore,
    pub app_settings: AppSettingsStore,
    /// The timeline library (the working file of earlier versions is already in it).
    pub library: Library,
    /// Problems with the library the home screen should tell the user about: an
    /// unreadable earlier auto-save, timeline files that could not be read.
    pub library_notices: Vec<String>,
    /// `None` on a clean preference load. Show with
    /// [`super::import_error_message::storage_error_message`] or `Display`.
    pub error: Option<StorageError>,
}

/// Loads the preferences and the library from `app_data_dir`. Writes only to bring
/// the library up to date: adopting the working file of earlier versions and saving a
/// rebuilt or reconciled index.
pub fn load_app_data(app_data_dir: &Path) -> LoadResult {
    let mut r = LoadResult {
        job_hp_defaults: JobHpDefaultsStore::default(),
        ability_colors: AbilityColorsStore::default(),
        mit_lane_layout: MitLaneLayoutStore::default(),
        share_options: ShareOptionsStore::default(),
        app_settings: AppSettingsStore::default(),
        library: Library::default(),
        library_notices: Vec::new(),
        error: None,
    };
    if let Err(e) = load_preferences(app_data_dir, &mut r) {
        r.error = Some(e);
    }
    load_library_into(app_data_dir, &mut r);
    r
}

fn load_preferences(dir: &Path, r: &mut LoadResult) -> Result<(), StorageError> {
    // Load Job HP defaults first so the library's load-time HP normalization
    // (pre-feature files) sees the user's current config.
    let defaults: JobHpDefaults = load_job_hp_defaults(dir)?;
    r.job_hp_defaults.set_all(&defaults);
    // App-global ability colors load alongside Job HP defaults (independent of the
    // library -- derived at render time, never serialized).
    r.ability_colors.set_config(load_ability_colors(dir)?);
    // App-global Mit lane layout loads alongside the other Canvas-only config
    // (reconciled against the live library at the render seam, never serialized).
    r.mit_lane_layout.set_all(load_mit_lane_layout(dir)?);
    // App-global Share options (content toggles for the Discord digest).
    r.share_options.set_all(load_share_options(dir)?);
    // App-global settings (lead time, alias display, pinned lane height).
    r.app_settings.set_all(load_app_settings(dir)?);
    Ok(())
}

fn load_library_into(dir: &Path, r: &mut LoadResult) {
    let defaults = r.job_hp_defaults.defaults.clone();
    let loaded = load_library(dir, &defaults);
    r.library = loaded.library;
    let mut changed = loaded.changed;
    if !loaded.unreadable.is_empty() {
        r.library_notices.push(format!(
            "These files in the timeline library could not be read and were left untouched: {}.",
            loaded.unreadable.join(", ")
        ));
    }
    match adopt_working_timeline(dir, &mut r.library, &defaults) {
        // The index was saved by the adoption itself.
        Ok(Adoption::Adopted { .. }) => changed = false,
        Ok(Adoption::NoWorkingFile) => {}
        Ok(Adoption::Unreadable { message }) => r.library_notices.push(format!(
            "Couldn't load the previous auto-save ({message}). It was kept as {UNREADABLE_WORKING_FILE}."
        )),
        Err(e) => r.library_notices.push(format!(
            "Couldn't move the previous auto-save into the library ({e}). It stays where it is and is tried again on the next start."
        )),
    }
    if changed {
        if let Err(e) = save_library_index(dir, &r.library) {
            eprintln!("Library index save failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::Job;
    use crate::persistence::library::{
        library_dir, library_timeline_path, read_library_timeline, LIBRARY_INDEX_FILE,
    };
    use crate::persistence::serialize::{new_timeline, serialize};
    use crate::persistence::storage::{
        save_ability_colors, save_job_hp_defaults, save_share_options, save_working_timeline,
        WORKING_FILE,
    };
    use crate::prefs::ability_colors::{AbilityColorConfig, SurfacedScheme};
    use crate::prefs::job_hp_defaults::JOB_HP_DEFAULTS_FILE;
    use crate::prefs::share_options::{ShareAttribution, ShareOptions, DEFAULT_SHARE_OPTIONS};

    // These cover the load decisions.

    #[test]
    fn a_fresh_install_loads_defaults_with_an_empty_library_and_no_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let r = load_app_data(dir.path());
        assert!(r.error.is_none());
        assert!(r.library.timelines.is_empty() && r.library.recent_files.is_empty());
        assert!(r.library_notices.is_empty());
        assert!(r.job_hp_defaults.defaults.is_empty());
        assert_eq!(r.share_options.options, DEFAULT_SHARE_OPTIONS);
        // Nothing to adopt or reconcile: loading never writes.
        assert_eq!(std::fs::read_dir(dir.path()).expect("ls").count(), 0);
    }

    #[test]
    fn loads_every_preference_and_adopts_the_working_timeline() {
        let dir = tempfile::tempdir().expect("tempdir");
        let hp: JobHpDefaults = [(Job::WAR, 148_000.0)].into_iter().collect();
        save_job_hp_defaults(dir.path(), &hp).expect("save");
        save_ability_colors(
            dir.path(),
            &AbilityColorConfig {
                surfaced_scheme: SurfacedScheme::TargetPattern,
                ..AbilityColorConfig::default()
            },
        )
        .expect("save");
        save_share_options(
            dir.path(),
            &ShareOptions {
                attribution: ShareAttribution::Name,
                ..DEFAULT_SHARE_OPTIONS
            },
        )
        .expect("save");
        let tl = new_timeline("restored");
        save_working_timeline(dir.path(), &tl).expect("save");

        let r = load_app_data(dir.path());
        assert!(r.error.is_none() && r.library_notices.is_empty());
        assert_eq!(r.job_hp_defaults.defaults, hp);
        assert_eq!(
            r.ability_colors.config.surfaced_scheme,
            SurfacedScheme::TargetPattern
        );
        assert_eq!(r.share_options.options.attribution, ShareAttribution::Name);
        assert_eq!(r.library.timelines.len(), 1);
        let id = &r.library.timelines[0].id;
        assert_eq!(
            read_library_timeline(dir.path(), id, &hp).expect("read"),
            tl
        );
        assert!(!dir.path().join(WORKING_FILE).exists());
        // The index on disk has the adopted entry, so a second start is a plain load.
        assert!(dir.path().join(LIBRARY_INDEX_FILE).is_file());
        let again = load_app_data(dir.path());
        assert_eq!(again.library, r.library);
    }

    #[test]
    fn a_corrupt_working_file_keeps_the_preferences_and_reports_a_notice() {
        let dir = tempfile::tempdir().expect("tempdir");
        let hp: JobHpDefaults = [(Job::PLD, 145_000.0)].into_iter().collect();
        save_job_hp_defaults(dir.path(), &hp).expect("save");
        std::fs::write(dir.path().join(WORKING_FILE), "{ broken").expect("write");

        let r = load_app_data(dir.path());
        assert!(r.library.timelines.is_empty());
        assert!(r.error.is_none());
        assert_eq!(r.library_notices.len(), 1);
        assert!(r.library_notices[0].contains(UNREADABLE_WORKING_FILE));
        assert_eq!(r.job_hp_defaults.defaults, hp);
        // The notice is shown once: the broken file was moved aside, not deleted.
        assert!(dir.path().join(UNREADABLE_WORKING_FILE).is_file());
        assert!(load_app_data(dir.path()).library_notices.is_empty());
    }

    #[test]
    fn unreadable_library_files_are_reported_and_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(library_dir(dir.path())).expect("mkdir");
        let bad = library_dir(dir.path()).join("bad.fftl");
        std::fs::write(&bad, "nope").expect("write");
        let r = load_app_data(dir.path());
        assert_eq!(r.library_notices.len(), 1);
        assert!(r.library_notices[0].contains("bad.fftl"));
        assert!(bad.is_file());
    }

    #[test]
    fn a_rebuilt_index_is_saved() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut lib = Library::default();
        let id = crate::persistence::library::create_library_timeline(
            dir.path(),
            &mut lib,
            &new_timeline("Lonely"),
            "t",
        )
        .expect("create");
        // No index on disk yet.
        let r = load_app_data(dir.path());
        assert!(r.library.entry(&id).is_some());
        assert!(dir.path().join(LIBRARY_INDEX_FILE).is_file());
        assert!(library_timeline_path(dir.path(), &id).is_file());
    }

    #[test]
    fn the_first_failing_preference_step_stops_the_preferences_not_the_library() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A directory where the Job HP file should be: exists() is true, the read
        // fails, so no later preference loads.
        std::fs::create_dir(dir.path().join(JOB_HP_DEFAULTS_FILE)).expect("mkdir");
        save_ability_colors(
            dir.path(),
            &AbilityColorConfig {
                surfaced_scheme: SurfacedScheme::TargetPattern,
                ..AbilityColorConfig::default()
            },
        )
        .expect("save");
        save_working_timeline(dir.path(), &new_timeline("still adopted")).expect("save");

        let r = load_app_data(dir.path());
        assert!(matches!(r.error, Some(StorageError::Io(_))));
        assert_ne!(
            r.ability_colors.config.surfaced_scheme,
            SurfacedScheme::TargetPattern
        );
        assert_eq!(r.library.timelines.len(), 1);
    }

    #[test]
    fn job_hp_defaults_reach_legacy_slots_of_the_adopted_timeline() {
        let dir = tempfile::tempdir().expect("tempdir");
        let hp: JobHpDefaults = [(Job::WAR, 200_000.0)].into_iter().collect();
        save_job_hp_defaults(dir.path(), &hp).expect("save");
        let tl = new_timeline("legacy");
        let mut v: serde_json::Value = serde_json::from_str(&serialize(&tl)).expect("json");
        v["roster"][0]["job"] = "WAR".into();
        std::fs::write(dir.path().join(WORKING_FILE), v.to_string()).expect("write");

        let r = load_app_data(dir.path());
        let id = &r.library.timelines[0].id;
        let loaded = read_library_timeline(dir.path(), id, &hp).expect("read");
        assert_eq!(loaded.roster[0].hp, Some(200_000.0));
        assert_eq!(loaded.roster[0].hp_manual, Some(false));
        assert_eq!(r.library.timelines[0].jobs, vec![Job::WAR]);
    }
}
