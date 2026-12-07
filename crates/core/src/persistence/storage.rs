//! File wiring for timeline persistence, as plain
//! synchronous functions that take the app-data directory (or a file path)
//! explicitly.
//!
//! Working-file model: a single auto-saved JSON in the app data directory that the
//! editor restores on launch. Export/import use user-chosen paths (the OS dialogs
//! are UI; only their non-UI halves live here, plus the dialog metadata
//! as constants).
//!
//! Pure I/O -- schema validation lives in [`super::serialize`].

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::domain::job_hp::JobHpDefaults;
use crate::domain::types::{BossTimelineFile, TimelineFile};
use crate::prefs::ability_colors::{
    parse_ability_colors, serialize_ability_colors, AbilityColorConfig, ABILITY_COLORS_FILE,
};
use crate::prefs::app_settings::{
    parse_app_settings, serialize_app_settings, AppSettings, APP_SETTINGS_FILE,
    DEFAULT_APP_SETTINGS,
};
use crate::prefs::appearance::{
    parse_appearance, serialize_appearance, AppearancePreference, APPEARANCE_FILE,
};
use crate::prefs::declined_update::{
    parse_declined_update, serialize_declined_update, DeclinedUpdate, DECLINED_UPDATE_FILE,
};
use crate::prefs::job_hp_defaults::{
    parse_job_hp_defaults, serialize_job_hp_defaults, JOB_HP_DEFAULTS_FILE,
};
use crate::prefs::mit_lane_layout::{
    parse_mit_lane_layout, serialize_mit_lane_layout, MitLaneLayout, MIT_LANE_LAYOUT_FILE,
};
use crate::prefs::share_options::{
    parse_share_options, serialize_share_options, ShareOptions, DEFAULT_SHARE_OPTIONS,
    SHARE_OPTIONS_FILE,
};
use crate::util::trim_whitespace;

use super::persisted_preference::PersistedPreference;
use super::serialize::{
    deserialize, deserialize_boss_timeline, deserialize_with_summary, serialize,
    serialize_boss_timeline, TimelineFileError,
};
use super::upgrade::UpgradeSummary;

/// The application bundle identifier; it names the app-data folder.
#[cfg(not(target_os = "linux"))]
pub const BUNDLE_IDENTIFIER: &str = "app.ffxivtimeline";
/// The application bundle identifier; it names the app-data folder. On Linux it is the
/// Flatpak / desktop-file app id.
#[cfg(target_os = "linux")]
pub const BUNDLE_IDENTIFIER: &str = "io.github.david_dorner.FFXIVTimelineReborn";

/// Single working file. The app only edits one timeline at a time.
pub const WORKING_FILE: &str = "working-timeline.json";

/// Failure of a file-level operation: the disk, or the file's contents.
#[derive(Debug)]
pub enum StorageError {
    /// Could not read/write/create/remove (permissions, invalid path, ...).
    Io(io::Error),
    /// The file was read but is not a valid timeline / boss-timeline file.
    File(TimelineFileError),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StorageError::Io(e) => write!(f, "{e}"),
            StorageError::File(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StorageError {}

impl From<io::Error> for StorageError {
    fn from(e: io::Error) -> Self {
        StorageError::Io(e)
    }
}

impl From<TimelineFileError> for StorageError {
    fn from(e: TimelineFileError) -> Self {
        StorageError::File(e)
    }
}

/// The app-data directory: `dirs::data_dir()/<identifier>` with the identifier
/// [`BUNDLE_IDENTIFIER`], kept stable so existing files are found.
///
/// * Windows: `%APPDATA%\app.ffxivtimeline` (Roaming, `FOLDERID_RoamingAppData`)
/// * macOS: `~/Library/Application Support/app.ffxivtimeline`
/// * Linux: `$XDG_DATA_HOME/io.github.david_dorner.FFXIVTimelineReborn` or
///   `~/.local/share/io.github.david_dorner.FFXIVTimelineReborn`
///
/// `None` only when the platform has no data directory.
pub fn default_app_data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(BUNDLE_IDENTIFIER))
}

/// Ensures the app-data folder exists: `create_dir_all` on every save
/// (idempotent and cheap), so a folder deleted mid-session is recreated.
pub fn ensure_app_data_dir(app_data_dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(app_data_dir)
}

/// Reads a text file as lossy UTF-8 (invalid sequences become
/// U+FFFD) with a leading BOM stripped.
pub(crate) fn read_text_file(path: &Path) -> io::Result<String> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_string())
}

// ─── Working timeline ───────────────────────────────────────────────────────

/// `Ok(None)` when there is no working file. `Err` when it exists but cannot be
/// read, is not valid JSON, or fails validation (corrupt, wrong schema version,
/// ...). `defaults` feeds load-time HP normalization of pre-feature files.
pub fn load_working_timeline(
    app_data_dir: &Path,
    defaults: &JobHpDefaults,
) -> Result<Option<TimelineFile>, StorageError> {
    let path = app_data_dir.join(WORKING_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let text = read_text_file(&path)?;
    Ok(Some(deserialize(&text, defaults)?))
}

/// Creates the app-data directory if missing, then (over)writes the working file.
pub fn save_working_timeline(app_data_dir: &Path, timeline: &TimelineFile) -> io::Result<()> {
    ensure_app_data_dir(app_data_dir)?;
    std::fs::write(app_data_dir.join(WORKING_FILE), serialize(timeline))
}

/// Removes the working file; a missing file is not an error.
pub fn delete_working_timeline(app_data_dir: &Path) -> io::Result<()> {
    let path = app_data_dir.join(WORKING_FILE);
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

// ─── Export / import (non-UI halves of the dialog functions) ────────────────

/// Dialog file filter: a display name and extensions (no dots).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFilter {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
}

// Export writes the app-specific extension only (.fftl / .ffbt) so our files are
// identifiable; import also accepts legacy .json so files exported before the
// extensions existed still load. The extension is cosmetic -- deserialize()
// validates by inner schema_version/kind and never inspects it.
pub const TIMELINE_EXTENSION: &str = "fftl";
pub const BOSS_TIMELINE_EXTENSION: &str = "ffbt";
pub const TIMELINE_EXPORT_FILTER: FileFilter = FileFilter {
    name: "FFXIV Timeline",
    extensions: &["fftl"],
};
pub const TIMELINE_IMPORT_FILTER: FileFilter = FileFilter {
    name: "FFXIV Timeline",
    extensions: &["fftl", "json"],
};
pub const BOSS_EXPORT_FILTER: FileFilter = FileFilter {
    name: "FFXIV Boss Timeline",
    extensions: &["ffbt"],
};
pub const BOSS_IMPORT_FILTER: FileFilter = FileFilter {
    name: "FFXIV Boss Timeline",
    extensions: &["ffbt", "json"],
};

/// Dialog titles.
pub const EXPORT_TIMELINE_TITLE: &str = "Export timeline";
pub const IMPORT_TIMELINE_TITLE: &str = "Import timeline";
pub const EXPORT_BOSS_TIMELINE_TITLE: &str = "Export boss timeline";
pub const IMPORT_BOSS_TIMELINE_TITLE: &str = "Import boss timeline";

/// Drops characters outside `[a-zA-Z0-9 _.-]`, then trims.
fn strip_filename_hostile(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '.' | '-'))
        .collect();
    trim_whitespace(&kept).to_string()
}

/// Default export file name: the timeline name stripped of filesystem-hostile
/// characters (kept ASCII-ish so it round-trips through any picker) plus `.fftl`;
/// `timeline.fftl` when nothing is left. Pass `timeline.metadata.name`.
pub fn default_timeline_file_name(timeline_name: &str) -> String {
    let cleaned = strip_filename_hostile(timeline_name);
    let stem = if cleaned.is_empty() {
        "timeline"
    } else {
        &cleaned
    };
    format!("{stem}.{TIMELINE_EXTENSION}")
}

/// Default boss-timeline export file name: `<boss_name>-boss-timeline.ffbt`,
/// falling back to `boss-timeline.ffbt` when the boss name sanitizes to empty.
/// Pass `timeline.metadata.boss_name`.
pub fn default_boss_timeline_file_name(boss_name: &str) -> String {
    let cleaned = strip_filename_hostile(boss_name);
    if cleaned.is_empty() {
        format!("boss-timeline.{BOSS_TIMELINE_EXTENSION}")
    } else {
        format!("{cleaned}-boss-timeline.{BOSS_TIMELINE_EXTENSION}")
    }
}

/// Writes the timeline JSON to a user-chosen path (no directory creation: the
/// picker returns an existing folder). The write is all-or-nothing, so a failure
/// never leaves a half-written file where the previous version was.
pub fn write_timeline_file(path: &Path, timeline: &TimelineFile) -> io::Result<()> {
    super::library::write_atomic(path, serialize(timeline).as_bytes())
}

/// Reads and validates a timeline file from a user-chosen path. `defaults` feeds
/// load-time HP normalization of a pre-feature file. Show failures with
/// [`super::import_error_message::storage_error_message`].
pub fn read_timeline_file(
    path: &Path,
    defaults: &JobHpDefaults,
) -> Result<TimelineFile, StorageError> {
    read_timeline_file_with_summary(path, defaults).map(|(timeline, _)| timeline)
}

/// [`read_timeline_file`] that also reports what the upgrade of an older file changed.
pub fn read_timeline_file_with_summary(
    path: &Path,
    defaults: &JobHpDefaults,
) -> Result<(TimelineFile, UpgradeSummary), StorageError> {
    let text = read_text_file(path)?;
    Ok(deserialize_with_summary(&text, defaults)?)
}

/// Writes the boss-timeline export (per-roster fields stripped) to a path.
pub fn write_boss_timeline_file(path: &Path, timeline: &TimelineFile) -> io::Result<()> {
    std::fs::write(path, serialize_boss_timeline(timeline))
}

/// Reads and validates a boss-timeline file from a user-chosen path.
pub fn read_boss_timeline_file(path: &Path) -> Result<BossTimelineFile, StorageError> {
    let text = read_text_file(path)?;
    Ok(deserialize_boss_timeline(&text)?)
}

// ─── Preference files ───────────────────────────────────────────────────────

const JOB_HP_DEFAULTS: PersistedPreference<JobHpDefaults> = PersistedPreference {
    file: JOB_HP_DEFAULTS_FILE,
    fallback: JobHpDefaults::new,
    parse: parse_job_hp_defaults,
    serialize: serialize_job_hp_defaults,
};

const ABILITY_COLORS: PersistedPreference<AbilityColorConfig> = PersistedPreference {
    file: ABILITY_COLORS_FILE,
    fallback: AbilityColorConfig::default,
    parse: parse_ability_colors,
    serialize: serialize_ability_colors,
};

const MIT_LANE_LAYOUT: PersistedPreference<MitLaneLayout> = PersistedPreference {
    file: MIT_LANE_LAYOUT_FILE,
    fallback: MitLaneLayout::new,
    parse: parse_mit_lane_layout,
    serialize: serialize_mit_lane_layout,
};

const SHARE_OPTIONS: PersistedPreference<ShareOptions> = PersistedPreference {
    file: SHARE_OPTIONS_FILE,
    fallback: || DEFAULT_SHARE_OPTIONS,
    parse: parse_share_options,
    serialize: serialize_share_options,
};

const APP_SETTINGS: PersistedPreference<AppSettings> = PersistedPreference {
    file: APP_SETTINGS_FILE,
    fallback: || DEFAULT_APP_SETTINGS,
    parse: parse_app_settings,
    serialize: serialize_app_settings,
};

const DECLINED_UPDATE: PersistedPreference<DeclinedUpdate> = PersistedPreference {
    file: DECLINED_UPDATE_FILE,
    fallback: DeclinedUpdate::default,
    parse: parse_declined_update,
    serialize: serialize_declined_update,
};

const APPEARANCE: PersistedPreference<AppearancePreference> = PersistedPreference {
    file: APPEARANCE_FILE,
    fallback: AppearancePreference::default,
    parse: parse_appearance,
    serialize: serialize_appearance,
};

/// Absent file -> `{}`; unparseable -> forgiving partial map. `Err` only on an
/// unreadable existing file (same for every `load_*` below).
pub fn load_job_hp_defaults(app_data_dir: &Path) -> io::Result<JobHpDefaults> {
    JOB_HP_DEFAULTS.load(app_data_dir)
}

pub fn save_job_hp_defaults(app_data_dir: &Path, value: &JobHpDefaults) -> io::Result<()> {
    JOB_HP_DEFAULTS.save(app_data_dir, value)
}

pub fn load_ability_colors(app_data_dir: &Path) -> io::Result<AbilityColorConfig> {
    ABILITY_COLORS.load(app_data_dir)
}

pub fn save_ability_colors(app_data_dir: &Path, value: &AbilityColorConfig) -> io::Result<()> {
    ABILITY_COLORS.save(app_data_dir, value)
}

pub fn load_mit_lane_layout(app_data_dir: &Path) -> io::Result<MitLaneLayout> {
    MIT_LANE_LAYOUT.load(app_data_dir)
}

pub fn save_mit_lane_layout(app_data_dir: &Path, value: &MitLaneLayout) -> io::Result<()> {
    MIT_LANE_LAYOUT.save(app_data_dir, value)
}

pub fn load_share_options(app_data_dir: &Path) -> io::Result<ShareOptions> {
    SHARE_OPTIONS.load(app_data_dir)
}

pub fn save_share_options(app_data_dir: &Path, value: &ShareOptions) -> io::Result<()> {
    SHARE_OPTIONS.save(app_data_dir, value)
}

pub fn load_app_settings(app_data_dir: &Path) -> io::Result<AppSettings> {
    APP_SETTINGS.load(app_data_dir)
}

pub fn save_app_settings(app_data_dir: &Path, value: &AppSettings) -> io::Result<()> {
    APP_SETTINGS.save(app_data_dir, value)
}

pub fn load_appearance(app_data_dir: &Path) -> io::Result<AppearancePreference> {
    APPEARANCE.load(app_data_dir)
}

pub fn save_appearance(app_data_dir: &Path, value: &AppearancePreference) -> io::Result<()> {
    APPEARANCE.save(app_data_dir, value)
}

/// The declined Update Notice version, `None` when nothing is declined.
pub fn load_declined_update_version(app_data_dir: &Path) -> io::Result<Option<String>> {
    Ok(DECLINED_UPDATE.load(app_data_dir)?.version)
}

pub fn save_declined_update_version(app_data_dir: &Path, version: &str) -> io::Result<()> {
    DECLINED_UPDATE.save(
        app_data_dir,
        &DeclinedUpdate {
            version: Some(version.to_string()),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::{Job, JobOrUnset};
    use crate::persistence::serialize::new_timeline;
    use crate::prefs::ability_colors::SurfacedScheme;
    use crate::prefs::share_options::ShareAttribution;

    // These exercise the file wiring against a real temp directory.

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    #[test]
    fn default_app_data_dir_ends_with_the_bundle_identifier() {
        if let Some(d) = default_app_data_dir() {
            assert!(d.ends_with(BUNDLE_IDENTIFIER), "{d:?}");
            assert_eq!(d.parent().map(Path::to_path_buf), dirs::data_dir());
        }
    }

    #[test]
    fn the_data_folder_name_is_fixed_per_platform() {
        // Windows and macOS keep the folder existing installs use; Linux uses its app id.
        let expected = if cfg!(target_os = "linux") {
            "io.github.david_dorner.FFXIVTimelineReborn"
        } else {
            "app.ffxivtimeline"
        };
        assert_eq!(BUNDLE_IDENTIFIER, expected);
    }

    #[test]
    fn missing_working_file_loads_as_none() {
        let dir = temp();
        let r = load_working_timeline(dir.path(), &JobHpDefaults::new());
        assert!(matches!(r, Ok(None)));
    }

    #[test]
    fn save_creates_the_missing_directory_and_load_round_trips() {
        let root = temp();
        let dir = root.path().join("fresh").join(BUNDLE_IDENTIFIER);
        let mut tl = new_timeline("saved");
        tl.roster[0].job = JobOrUnset::Job(Job::WAR);
        tl.roster[0].hp = Some(148_000.0);
        tl.roster[0].hp_manual = Some(false);
        save_working_timeline(&dir, &tl).expect("save");
        assert!(dir.join(WORKING_FILE).is_file());
        let back = load_working_timeline(&dir, &JobHpDefaults::new())
            .expect("load")
            .expect("some");
        assert_eq!(back, tl);
    }

    #[test]
    fn corrupt_working_file_is_an_error_not_none() {
        let dir = temp();
        std::fs::write(dir.path().join(WORKING_FILE), "{ not json").expect("write");
        let r = load_working_timeline(dir.path(), &JobHpDefaults::new());
        assert!(matches!(
            r,
            Err(StorageError::File(TimelineFileError::Syntax(_)))
        ));
        std::fs::write(dir.path().join(WORKING_FILE), r#"{"schema_version": 1}"#).expect("write");
        let r = load_working_timeline(dir.path(), &JobHpDefaults::new());
        assert!(matches!(
            r,
            Err(StorageError::File(TimelineFileError::SchemaVersion { .. }))
        ));
    }

    #[test]
    fn working_file_with_a_bom_still_loads() {
        let dir = temp();
        let tl = new_timeline("bom");
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(serialize(&tl).as_bytes());
        std::fs::write(dir.path().join(WORKING_FILE), &bytes).expect("write");
        let back = load_working_timeline(dir.path(), &JobHpDefaults::new())
            .expect("load")
            .expect("some");
        assert_eq!(back, tl);
    }

    #[test]
    fn invalid_utf8_bytes_decode_lossily_like_text_decoder() {
        let dir = temp();
        let mut tl = new_timeline("x");
        tl.metadata.name = "AAA".to_string();
        let json = serialize(&tl).replace("AAA", "A\u{1}A");
        let mut bytes = json.into_bytes();
        // Replace the raw 0x01 stand-in with an invalid UTF-8 byte.
        let pos = bytes.iter().position(|b| *b == 0x01).expect("marker");
        bytes[pos] = 0xFF;
        std::fs::write(dir.path().join(WORKING_FILE), &bytes).expect("write");
        let back = load_working_timeline(dir.path(), &JobHpDefaults::new())
            .expect("load")
            .expect("some");
        assert_eq!(back.metadata.name, "A\u{FFFD}A");
    }

    #[test]
    fn delete_removes_the_file_and_tolerates_absence() {
        let dir = temp();
        delete_working_timeline(dir.path()).expect("absent is fine");
        save_working_timeline(dir.path(), &new_timeline("x")).expect("save");
        delete_working_timeline(dir.path()).expect("delete");
        assert!(!dir.path().join(WORKING_FILE).exists());
    }

    #[test]
    fn load_working_timeline_feeds_defaults_to_legacy_slots() {
        let dir = temp();
        let tl = new_timeline("legacy");
        let mut v: serde_json::Value = serde_json::from_str(&serialize(&tl)).expect("json");
        v["roster"][0]["job"] = "WAR".into();
        std::fs::write(dir.path().join(WORKING_FILE), v.to_string()).expect("write");
        let defaults: JobHpDefaults = [(Job::WAR, 200_000.0)].into_iter().collect();
        let back = load_working_timeline(dir.path(), &defaults)
            .expect("load")
            .expect("some");
        assert_eq!(back.roster[0].hp, Some(200_000.0));
        assert_eq!(back.roster[0].hp_manual, Some(false));
    }

    #[test]
    fn timeline_file_write_and_read_round_trip() {
        let dir = temp();
        let path = dir.path().join("plan.fftl");
        let tl = new_timeline("export me");
        write_timeline_file(&path, &tl).expect("write");
        assert_eq!(
            read_timeline_file(&path, &JobHpDefaults::new()).expect("read"),
            tl
        );
    }

    #[test]
    fn reading_a_missing_file_is_an_io_error() {
        let dir = temp();
        let r = read_timeline_file(&dir.path().join("nope.fftl"), &JobHpDefaults::new());
        assert!(matches!(r, Err(StorageError::Io(_))));
        let r = read_boss_timeline_file(&dir.path().join("nope.ffbt"));
        assert!(matches!(r, Err(StorageError::Io(_))));
    }

    #[test]
    fn boss_timeline_file_write_and_read_round_trip() {
        let dir = temp();
        let path = dir.path().join("boss.ffbt");
        let mut tl = new_timeline("t");
        tl.metadata.boss_name = "Lindwurm".to_string();
        write_boss_timeline_file(&path, &tl).expect("write");
        let back = read_boss_timeline_file(&path).expect("read");
        assert_eq!(back.boss_name, "Lindwurm");
        assert_eq!(back.kind, "boss_timeline");
        // A boss file through the full-timeline reader is a kind mismatch.
        let r = read_timeline_file(&path, &JobHpDefaults::new());
        assert!(matches!(
            r,
            Err(StorageError::File(TimelineFileError::KindMismatch { .. }))
        ));
    }

    #[test]
    fn default_file_names_strip_hostile_characters() {
        assert_eq!(
            default_timeline_file_name("P9S: Kokytos?"),
            "P9S Kokytos.fftl"
        );
        assert_eq!(default_timeline_file_name("  My Fight  "), "My Fight.fftl");
        assert_eq!(default_timeline_file_name("***"), "timeline.fftl");
        assert_eq!(
            default_timeline_file_name("\u{540D}\u{524D}"),
            "timeline.fftl"
        );
        assert_eq!(default_timeline_file_name("a_b-c.d"), "a_b-c.d.fftl");
        assert_eq!(
            default_boss_timeline_file_name("Lindwurm"),
            "Lindwurm-boss-timeline.ffbt"
        );
        assert_eq!(default_boss_timeline_file_name("???"), "boss-timeline.ffbt");
        assert_eq!(default_boss_timeline_file_name(""), "boss-timeline.ffbt");
    }

    #[test]
    fn dialog_metadata_constants() {
        assert_eq!(TIMELINE_EXPORT_FILTER.extensions, &["fftl"]);
        assert_eq!(TIMELINE_IMPORT_FILTER.extensions, &["fftl", "json"]);
        assert_eq!(BOSS_EXPORT_FILTER.name, "FFXIV Boss Timeline");
        assert_eq!(BOSS_IMPORT_FILTER.extensions, &["ffbt", "json"]);
    }

    #[test]
    fn preferences_fall_back_when_absent_and_round_trip_when_saved() {
        let root = temp();
        let dir = root.path().join("nested");
        assert!(load_job_hp_defaults(&dir).expect("load").is_empty());
        assert_eq!(
            load_ability_colors(&dir).expect("load"),
            AbilityColorConfig::default()
        );
        assert!(load_mit_lane_layout(&dir).expect("load").is_empty());
        assert_eq!(
            load_share_options(&dir).expect("load"),
            DEFAULT_SHARE_OPTIONS
        );
        assert_eq!(load_app_settings(&dir).expect("load"), DEFAULT_APP_SETTINGS);
        assert_eq!(load_declined_update_version(&dir).expect("load"), None);

        let hp: JobHpDefaults = [(Job::WAR, 148_000.0)].into_iter().collect();
        save_job_hp_defaults(&dir, &hp).expect("save");
        assert_eq!(load_job_hp_defaults(&dir).expect("load"), hp);

        let colors = AbilityColorConfig {
            surfaced_scheme: SurfacedScheme::TargetPattern,
            ..AbilityColorConfig::default()
        };
        save_ability_colors(&dir, &colors).expect("save");
        assert_eq!(load_ability_colors(&dir).expect("load"), colors);

        save_mit_lane_layout(&dir, &MitLaneLayout::new()).expect("save");
        assert!(load_mit_lane_layout(&dir).expect("load").is_empty());

        let share = ShareOptions {
            attribution: ShareAttribution::Both,
            ..DEFAULT_SHARE_OPTIONS
        };
        save_share_options(&dir, &share).expect("save");
        assert_eq!(load_share_options(&dir).expect("load"), share);

        let app = AppSettings {
            pinned_boss_lane_full_height: true,
            default_lead_offset_sec: 3.0,
            ..DEFAULT_APP_SETTINGS
        };
        save_app_settings(&dir, &app).expect("save");
        assert_eq!(load_app_settings(&dir).expect("load"), app);

        assert_eq!(
            load_appearance(&dir).expect("load"),
            AppearancePreference::System
        );
        save_appearance(&dir, &AppearancePreference::Light).expect("save");
        assert_eq!(
            load_appearance(&dir).expect("load"),
            AppearancePreference::Light
        );

        save_declined_update_version(&dir, "1.2.3").expect("save");
        assert_eq!(
            load_declined_update_version(&dir).expect("load").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("declined-update-version.json")).expect("read"),
            "{\n  \"version\": \"1.2.3\"\n}"
        );
    }

    #[test]
    fn a_corrupt_preference_file_degrades_to_the_fallback() {
        let dir = temp();
        std::fs::write(dir.path().join(SHARE_OPTIONS_FILE), "garbage {").expect("write");
        assert_eq!(
            load_share_options(dir.path()).expect("load"),
            DEFAULT_SHARE_OPTIONS
        );
    }

    #[test]
    fn preference_file_names_are_stable() {
        assert_eq!(WORKING_FILE, "working-timeline.json");
        assert_eq!(JOB_HP_DEFAULTS_FILE, "job-hp-defaults.json");
        assert_eq!(ABILITY_COLORS_FILE, "ability-colors.json");
        assert_eq!(MIT_LANE_LAYOUT_FILE, "mit-lane-layout.json");
        assert_eq!(SHARE_OPTIONS_FILE, "share-options.json");
        assert_eq!(DECLINED_UPDATE_FILE, "declined-update-version.json");
        assert_eq!(APP_SETTINGS_FILE, "app-settings.json");
        assert_eq!(APPEARANCE_FILE, "appearance.json");
    }
}
