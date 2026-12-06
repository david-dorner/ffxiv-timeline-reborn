//! User-facing text for a failed timeline / boss-timeline load. It only depends
//! on the serialize errors.

use super::serialize::TimelineFileError;
use super::storage::StorageError;

/// Which loader the user was running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpectedKind {
    Timeline,
    BossTimeline,
}

pub fn import_error_message(err: &TimelineFileError, expected: ExpectedKind) -> String {
    match err {
        TimelineFileError::KindMismatch { file_kind, .. } => {
            let kind = file_kind.as_ref().and_then(|v| v.as_str());
            if expected == ExpectedKind::Timeline && kind == Some("boss_timeline") {
                return "This is a boss-ability timeline export, not an overall timeline. Open or create a timeline first, then import it from the Boss Abilities panel.".to_string();
            }
            if expected == ExpectedKind::BossTimeline && kind == Some("timeline") {
                return "This is an overall timeline file, not a boss-ability timeline export. Use Open Timeline from the header instead.".to_string();
            }
            err.to_string()
        }
        TimelineFileError::SchemaVersion { .. } => err.to_string(),
        TimelineFileError::Validation { path, reason } => format!(
            "This file is the right format and version, but a field is invalid: {path} \u{2014} {reason}."
        ),
        TimelineFileError::Syntax(_) => generic(),
    }
}

/// Same mapping for the error type the file-level read functions return: an
/// I/O failure is "anything else" (it falls through to the generic
/// message for non-Schema/Kind/Validation errors).
pub fn storage_error_message(err: &StorageError, expected: ExpectedKind) -> String {
    match err {
        StorageError::File(e) => import_error_message(e, expected),
        StorageError::Io(_) => generic(),
    }
}

fn generic() -> String {
    "Couldn't read this file. It may not be a valid timeline JSON.".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kind_mismatch(file_kind: Option<serde_json::Value>, expected: &str) -> TimelineFileError {
        TimelineFileError::KindMismatch {
            file_kind,
            expected_kind: expected.to_string(),
        }
    }

    // These cover each branch.

    #[test]
    fn boss_file_through_the_timeline_loader_points_at_the_boss_panel() {
        let e = kind_mismatch(Some(json!("boss_timeline")), "timeline");
        assert!(import_error_message(&e, ExpectedKind::Timeline)
            .starts_with("This is a boss-ability timeline export, not an overall timeline."));
    }

    #[test]
    fn timeline_file_through_the_boss_loader_points_at_open_timeline() {
        let e = kind_mismatch(Some(json!("timeline")), "boss_timeline");
        assert!(import_error_message(&e, ExpectedKind::BossTimeline)
            .starts_with("This is an overall timeline file, not a boss-ability timeline export."));
    }

    #[test]
    fn other_kind_mismatches_use_the_error_message() {
        let e = kind_mismatch(None, "timeline");
        assert_eq!(
            import_error_message(&e, ExpectedKind::Timeline),
            "This file is not a timeline."
        );
        let e = kind_mismatch(Some(json!("nonsense")), "boss_timeline");
        assert_eq!(
            import_error_message(&e, ExpectedKind::BossTimeline),
            "This file is not a boss-timeline export."
        );
    }

    #[test]
    fn schema_version_errors_use_the_error_message() {
        let e = TimelineFileError::SchemaVersion {
            file_version: Some(json!(99)),
        };
        assert_eq!(
            import_error_message(&e, ExpectedKind::Timeline),
            "Unsupported timeline schema version: 99. This app reads version 5."
        );
    }

    #[test]
    fn validation_errors_name_the_path_and_reason() {
        let e = TimelineFileError::Validation {
            path: "$.roster".to_string(),
            reason: "expected an array".to_string(),
        };
        assert_eq!(
            import_error_message(&e, ExpectedKind::Timeline),
            "This file is the right format and version, but a field is invalid: $.roster \u{2014} expected an array."
        );
    }

    #[test]
    fn everything_else_is_the_generic_message() {
        let e = TimelineFileError::Syntax("oops".to_string());
        assert_eq!(
            import_error_message(&e, ExpectedKind::Timeline),
            "Couldn't read this file. It may not be a valid timeline JSON."
        );
        let io = StorageError::Io(std::io::Error::other("disk"));
        assert_eq!(
            storage_error_message(&io, ExpectedKind::BossTimeline),
            "Couldn't read this file. It may not be a valid timeline JSON."
        );
    }
}
