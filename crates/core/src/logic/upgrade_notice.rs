//! The notice shown after opening a timeline that an older version saved: what the
//! upgrade did, in lines the view lists one under the other. Pure text.

use crate::domain::types::{Job, JobOrUnset, PlayerSlot};
use crate::persistence::upgrade::UpgradeSummary;

/// The first line of the notice.
pub const UPGRADE_NOTICE_HEAD: &str =
    "This timeline was saved by an older version and has been updated.";

/// The gauge line, for a roster that has a job with a gauge.
pub const UPGRADE_NOTICE_GAUGES: &str = "Gauges are new: casts that would need Aetherflow, a drawn card, Addersgall or a Lily are listed under Conflicts until you place the matching Aetherflow, Draw or Rhizomata. They still count.";

/// Whether the roster has a Scholar, Astrologian, Sage or White Mage.
fn has_gauge_job(roster: &[PlayerSlot]) -> bool {
    roster.iter().any(|s| {
        matches!(
            s.job,
            JobOrUnset::Job(Job::SCH | Job::AST | Job::SGE | Job::WHM)
        )
    })
}

/// The lines of the notice, `None` when the file was not upgraded from version 2
/// (the step from version 3 only adds optional keys and changes nothing the planner
/// would notice). The head comes first, then only the parts whose count is not
/// zero, then the gauge line when the roster has a job with a gauge.
pub fn upgrade_notice_lines(
    summary: &UpgradeSummary,
    roster: &[PlayerSlot],
) -> Option<Vec<String>> {
    if summary.from_version > 2 {
        return None;
    }
    let mut lines = vec![UPGRADE_NOTICE_HEAD.to_string()];
    let mut part = |n: u32, one: &str, many: &str| {
        match n {
            0 => {}
            1 => lines.push(one.to_string()),
            n => lines.push(many.replace("{n}", &n.to_string())),
        };
    };
    part(
        summary.improvisations_added,
        "1 Improvisation cast was added for Improvised Finish.",
        "{n} Improvisation casts were added for Improvised Finish.",
    );
    part(
        summary.finish_ranks_reduced,
        "1 Improvised Finish barrier is smaller than before (not enough room before it).",
        "{n} Improvised Finish barriers are smaller than before (not enough room before them).",
    );
    part(
        summary.improvisations_skipped,
        "1 Improvised Finish has no Improvisation (too many casts) and is listed under Conflicts.",
        "{n} Improvised Finish casts have no Improvisation (too many casts) and are listed under Conflicts.",
    );
    part(
        summary.targets_guessed,
        "1 Deployment Tactics target was guessed.",
        "{n} Deployment Tactics targets were guessed.",
    );
    part(
        summary.duplicates_dropped,
        "1 duplicate cast was removed.",
        "{n} duplicate casts were removed.",
    );
    part(
        summary.gcd_overlaps,
        "1 healer spell is closer than 2.5 s to the one before; move it when you next edit.",
        "{n} healer spells are closer than 2.5 s to the one before; move them when you next edit.",
    );
    if has_gauge_job(roster) {
        lines.push(UPGRADE_NOTICE_GAUGES.to_string());
    }
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upgraded() -> UpgradeSummary {
        UpgradeSummary {
            from_version: 2,
            ..UpgradeSummary::default()
        }
    }

    fn roster(jobs: &[Job]) -> Vec<PlayerSlot> {
        jobs.iter()
            .enumerate()
            .map(|(i, j)| PlayerSlot::new(format!("s{i}"), *j))
            .collect()
    }

    #[test]
    fn a_file_that_needed_no_upgrade_has_no_notice() {
        assert_eq!(
            upgrade_notice_lines(&UpgradeSummary::default(), &roster(&[Job::SCH])),
            None
        );
    }

    #[test]
    fn a_version_3_file_has_no_notice() {
        let summary = UpgradeSummary {
            from_version: 3,
            ..UpgradeSummary::default()
        };
        assert!(summary.upgraded());
        assert_eq!(upgrade_notice_lines(&summary, &roster(&[Job::SCH])), None);
    }

    #[test]
    fn an_upgraded_file_with_nothing_to_report_says_only_that_it_was_updated() {
        let lines = upgrade_notice_lines(&upgraded(), &roster(&[Job::PLD, Job::DRG])).unwrap();
        assert_eq!(lines, vec![UPGRADE_NOTICE_HEAD.to_string()]);
    }

    #[test]
    fn only_the_parts_with_a_count_are_listed_in_order() {
        let summary = UpgradeSummary {
            improvisations_added: 2,
            finish_ranks_reduced: 3,
            targets_guessed: 4,
            duplicates_dropped: 5,
            gcd_overlaps: 6,
            ..upgraded()
        };
        let lines = upgrade_notice_lines(&summary, &roster(&[Job::WAR])).unwrap();
        assert_eq!(
            lines,
            vec![
                UPGRADE_NOTICE_HEAD,
                "2 Improvisation casts were added for Improvised Finish.",
                "3 Improvised Finish barriers are smaller than before (not enough room before them).",
                "4 Deployment Tactics targets were guessed.",
                "5 duplicate casts were removed.",
                "6 healer spells are closer than 2.5 s to the one before; move them when you next edit.",
            ]
        );
        let one = UpgradeSummary {
            duplicates_dropped: 1,
            gcd_overlaps: 1,
            ..upgraded()
        };
        let lines = upgrade_notice_lines(&one, &roster(&[])).unwrap();
        assert_eq!(lines[1], "1 duplicate cast was removed.");
        assert!(
            lines[2].starts_with("1 healer spell is closer"),
            "{lines:?}"
        );
    }

    #[test]
    fn skipped_finishes_are_named() {
        let summary = UpgradeSummary {
            improvisations_skipped: 2,
            ..upgraded()
        };
        let lines = upgrade_notice_lines(&summary, &roster(&[])).unwrap();
        assert_eq!(lines.len(), 2);
        assert!(lines[1].starts_with("2 Improvised Finish casts have no Improvisation"));
    }

    #[test]
    fn the_gauge_line_is_for_a_roster_with_a_gauge_job() {
        for job in [Job::SCH, Job::AST, Job::SGE, Job::WHM] {
            let lines = upgrade_notice_lines(&upgraded(), &roster(&[Job::PLD, job])).unwrap();
            assert_eq!(
                lines.last().map(String::as_str),
                Some(UPGRADE_NOTICE_GAUGES)
            );
        }
        let lines = upgrade_notice_lines(&upgraded(), &roster(&[Job::PLD, Job::BLM])).unwrap();
        assert_eq!(lines.len(), 1);
    }
}
