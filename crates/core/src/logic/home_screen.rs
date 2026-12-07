//! Pure rules of the home screen: the labels of a library row, the name of a
//! duplicate, and the keyboard cursor over the rows.

use std::path::Path;

use chrono::{DateTime, Datelike, FixedOffset};

use crate::domain::types::MAX_NAME_LEN;
use crate::util::{trim_whitespace, truncate_utf16, utf16_len};

use super::timeline_constants::seconds_to_timecode;

/// The fight length of a row: `10:00`.
pub fn fight_length_label(sec: f64) -> String {
    seconds_to_timecode(sec)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// When something happened, as a row shows it: `today`, `yesterday` or `Dec 4, 2026`,
/// counting days in the time zone `offset`. `iso` and `now_iso` are the app's
/// timestamps (`util::now_iso` form); an unparsable `iso` gives `unknown date`.
pub fn date_label(iso: &str, now_iso: &str, offset: FixedOffset) -> String {
    let (Ok(then), Ok(now)) = (
        DateTime::parse_from_rfc3339(iso),
        DateTime::parse_from_rfc3339(now_iso),
    ) else {
        return "unknown date".to_string();
    };
    let then = then.with_timezone(&offset).date_naive();
    let today = now.with_timezone(&offset).date_naive();
    match (today - then).num_days() {
        0 => "today".to_string(),
        1 => "yesterday".to_string(),
        _ => format!(
            "{} {}, {}",
            MONTHS[then.month0() as usize],
            then.day(),
            then.year()
        ),
    }
}

/// [`date_label`] in the computer's time zone, relative to the current time.
pub fn local_date_label(iso: &str) -> String {
    let now = chrono::Local::now();
    date_label(iso, &now.to_rfc3339(), *now.offset())
}

/// The name of the copy of `name`: `Name (copy)`, or `Name (copy 2)`, `Name (copy 3)`, ...
/// when that is taken by one of `existing`. The base is cut so the result fits
/// the name length limit.
pub fn duplicate_name(name: &str, existing: &[&str]) -> String {
    let base = trim_whitespace(name);
    let taken = |candidate: &str| existing.contains(&candidate);
    let mut n = 1;
    loop {
        let suffix = if n == 1 {
            " (copy)".to_string()
        } else {
            format!(" (copy {n})")
        };
        let room = MAX_NAME_LEN.saturating_sub(utf16_len(&suffix));
        let candidate = format!("{}{suffix}", trim_whitespace(truncate_utf16(base, room)));
        if !taken(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// The name shown for an external file: its file name without the extension
/// (`plans/P9S.fftl` -> `P9S`), the whole file name when there is no stem.
pub fn file_display_name(path: &str) -> String {
    let p = Path::new(path);
    p.file_stem()
        .or_else(|| p.file_name())
        .map_or_else(|| path.to_string(), |s| s.to_string_lossy().into_owned())
}

/// The keyboard cursor after Up (`down == false`) or Down over `len` rows: it starts
/// on the first row, stops at both ends and is `None` for an empty list.
pub fn move_cursor(cursor: Option<usize>, len: usize, down: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (cursor, down) {
        (None, _) => 0,
        (Some(c), true) => (c + 1).min(len - 1),
        (Some(c), false) => c.saturating_sub(1).min(len - 1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc() -> FixedOffset {
        FixedOffset::east_opt(0).expect("offset")
    }

    #[test]
    fn fight_length_reads_as_a_timecode() {
        assert_eq!(fight_length_label(600.0), "10:00");
        assert_eq!(fight_length_label(95.0), "1:35");
    }

    #[test]
    fn dates_read_today_yesterday_or_the_day() {
        let now = "2026-12-04T10:00:00.000Z";
        assert_eq!(date_label("2026-12-04T00:00:01.000Z", now, utc()), "today");
        assert_eq!(
            date_label("2026-12-03T23:59:59.000Z", now, utc()),
            "yesterday"
        );
        assert_eq!(
            date_label("2026-12-02T12:00:00.000Z", now, utc()),
            "Dec 2, 2026"
        );
        assert_eq!(
            date_label("2025-01-31T12:00:00.000Z", now, utc()),
            "Jan 31, 2025"
        );
        assert_eq!(date_label("garbage", now, utc()), "unknown date");
        assert_eq!(date_label("", now, utc()), "unknown date");
    }

    #[test]
    fn days_are_counted_in_the_given_zone() {
        // 23:30 UTC is already the next day at +02:00.
        let plus2 = FixedOffset::east_opt(2 * 3600).expect("offset");
        let now = "2026-12-04T23:30:00.000Z";
        assert_eq!(
            date_label("2026-12-04T10:00:00.000Z", now, plus2),
            "yesterday"
        );
        assert_eq!(date_label("2026-12-04T10:00:00.000Z", now, utc()), "today");
    }

    #[test]
    fn duplicate_names_count_up() {
        assert_eq!(duplicate_name("P9S", &[]), "P9S (copy)");
        assert_eq!(duplicate_name("P9S", &["P9S (copy)"]), "P9S (copy 2)");
        assert_eq!(
            duplicate_name("P9S", &["P9S (copy)", "P9S (copy 2)"]),
            "P9S (copy 3)"
        );
        assert_eq!(duplicate_name("  P9S  ", &[]), "P9S (copy)");
    }

    #[test]
    fn duplicate_names_fit_the_limit() {
        let long = "x".repeat(MAX_NAME_LEN);
        let copy = duplicate_name(&long, &[]);
        assert_eq!(utf16_len(&copy), MAX_NAME_LEN);
        assert!(copy.ends_with(" (copy)"));
        let copy2 = duplicate_name(&long, &[&copy]);
        assert!(utf16_len(&copy2) <= MAX_NAME_LEN);
        assert!(copy2.ends_with(" (copy 2)"));
    }

    #[test]
    fn file_names_drop_the_extension() {
        assert_eq!(file_display_name("plans/P9S.fftl"), "P9S");
        #[cfg(windows)]
        assert_eq!(file_display_name(r"C:\plans\P9S.v2.fftl"), "P9S.v2");
        assert_eq!(file_display_name("/plans/P9S.v2.fftl"), "P9S.v2");
        assert_eq!(file_display_name("noext"), "noext");
    }

    #[test]
    fn the_cursor_starts_at_the_top_and_stops_at_the_ends() {
        assert_eq!(move_cursor(None, 0, true), None);
        assert_eq!(move_cursor(None, 3, true), Some(0));
        assert_eq!(move_cursor(None, 3, false), Some(0));
        assert_eq!(move_cursor(Some(0), 3, true), Some(1));
        assert_eq!(move_cursor(Some(2), 3, true), Some(2));
        assert_eq!(move_cursor(Some(2), 3, false), Some(1));
        assert_eq!(move_cursor(Some(0), 3, false), Some(0));
        // A stale cursor beyond a shrunk list is pulled back in.
        assert_eq!(move_cursor(Some(9), 3, false), Some(2));
    }
}
