//! Pure rules of the phases panel: the row pill, the delete button's title and
//! whether it is enabled. The panel view lives in the app crate.

use crate::domain::phases::{default_phase_name, phase_labels, PhaseLabel};
use crate::domain::types::{Phase, PhaseKind};

/// The row pill: `P2` for a phase, `I1` for an intermission.
pub fn pill_text(label: &PhaseLabel) -> String {
    label.prefix()
}

/// The default name of the next phase of `kind`: one past the number of entries of that
/// kind already on the timeline. The first add seeds an implicit Phase 1, so an empty
/// list counts as one phase.
pub fn default_new_phase_name(phases: &[Phase], kind: PhaseKind) -> String {
    let existing = if phases.is_empty() {
        usize::from(kind == PhaseKind::Phase)
    } else {
        phase_labels(phases)
            .iter()
            .filter(|label| label.kind == kind)
            .count()
    };
    default_phase_name(kind, existing + 1)
}

/// The delete button's tooltip.
pub fn delete_title(is_first: bool) -> &'static str {
    if is_first {
        "Phase 1 cannot be deleted directly"
    } else {
        "Delete this phase"
    }
}

/// The first phase can only go away with the others (deleting
/// the second one collapses the panel to its empty state).
pub fn delete_enabled(is_first: bool) -> bool {
    !is_first
}

/// Name commit: a draft equal to the current name commits nothing.
pub fn name_commit(draft: &str, current: &str) -> Option<String> {
    (draft != current).then(|| draft.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phase(start: f64, kind: PhaseKind) -> Phase {
        Phase {
            id: format!("p{start}"),
            start_time: start,
            name: String::new(),
            kind,
        }
    }

    #[test]
    fn pills_use_the_kind_prefix_and_independent_numbers() {
        let phases = [
            phase(0.0, PhaseKind::Phase),
            phase(60.0, PhaseKind::Phase),
            phase(120.0, PhaseKind::Intermission),
            phase(180.0, PhaseKind::Phase),
        ];
        let pills: Vec<String> = phase_labels(&phases).iter().map(pill_text).collect();
        assert_eq!(pills, ["P1", "P2", "I1", "P3"]);
    }

    #[test]
    fn default_names_count_each_kind_separately() {
        assert_eq!(default_new_phase_name(&[], PhaseKind::Phase), "Phase 2");
        assert_eq!(
            default_new_phase_name(&[], PhaseKind::Intermission),
            "Intermission 1"
        );
        let phases = [
            phase(0.0, PhaseKind::Phase),
            phase(60.0, PhaseKind::Phase),
            phase(120.0, PhaseKind::Intermission),
        ];
        assert_eq!(default_new_phase_name(&phases, PhaseKind::Phase), "Phase 3");
        assert_eq!(
            default_new_phase_name(&phases, PhaseKind::Intermission),
            "Intermission 2"
        );
    }

    #[test]
    fn only_the_first_phase_is_protected() {
        assert!(!delete_enabled(true));
        assert!(delete_enabled(false));
        assert_eq!(delete_title(true), "Phase 1 cannot be deleted directly");
        assert_eq!(delete_title(false), "Delete this phase");
    }

    #[test]
    fn an_unchanged_name_commits_nothing() {
        assert_eq!(name_commit("Adds", "Adds"), None);
        assert_eq!(name_commit("Adds ", "Adds"), Some("Adds ".to_string()));
        assert_eq!(name_commit("", "Adds"), Some(String::new()));
    }
}
