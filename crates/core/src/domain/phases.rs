//! Pure phase derivations. See CONTEXT.md "Phase" / "Phase ordinal".

use super::types::{Phase, PhaseKind};

/// A phase's user-visible label: its kind plus its running number among phases of
/// the same kind (`P2`, `I1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhaseLabel {
    pub kind: PhaseKind,
    pub number: usize,
}

impl PhaseLabel {
    /// `"P2"` for a phase, `"I1"` for an intermission.
    pub fn prefix(&self) -> String {
        let letter = match self.kind {
            PhaseKind::Phase => 'P',
            PhaseKind::Intermission => 'I',
        };
        format!("{letter}{}", self.number)
    }
}

/// Labels of `phases`, in order. Phases and intermissions are counted independently,
/// so the kinds `[P, P, I, P, I, P]` read P1 P2 I1 P3 I2 P4.
pub fn phase_labels(phases: &[Phase]) -> Vec<PhaseLabel> {
    let (mut phase_count, mut intermission_count) = (0, 0);
    phases
        .iter()
        .map(|p| {
            let counter = match p.kind {
                PhaseKind::Phase => &mut phase_count,
                PhaseKind::Intermission => &mut intermission_count,
            };
            *counter += 1;
            PhaseLabel {
                kind: p.kind,
                number: *counter,
            }
        })
        .collect()
}

/// The label of the phase containing `effect_time`; `None` when there are no phases.
pub fn phase_label_for(effect_time: f64, phases: &[Phase]) -> Option<PhaseLabel> {
    let position = phase_ordinal_for(effect_time, phases)?;
    phase_labels(phases).get(position - 1).copied()
}

/// The name a new phase of `kind` gets: `"Phase 2"`, `"Intermission 1"`.
pub fn default_phase_name(kind: PhaseKind, number: usize) -> String {
    match kind {
        PhaseKind::Phase => format!("Phase {number}"),
        PhaseKind::Intermission => format!("Intermission {number}"),
    }
}

/// Returns the 1-indexed POSITION in `phases` (an index, not a label -- see
/// [`phase_labels`] for what is shown) of the phase whose interval
/// `[phase.start_time, next_phase.start_time)` contains `effect_time`. Returns
/// `None` when the timeline has no user-added phases (UI hides the prefix).
/// Caller guarantees `phases` is sorted ascending by `start_time` per the store
/// invariant; the first phase's `start_time` is structurally 0.
pub fn phase_ordinal_for(effect_time: f64, phases: &[Phase]) -> Option<usize> {
    if phases.is_empty() {
        return None;
    }
    let mut ordinal = 1;
    for (i, phase) in phases.iter().enumerate().skip(1) {
        if effect_time < phase.start_time {
            return Some(ordinal);
        }
        ordinal = i + 1;
    }
    Some(ordinal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phase(id: &str, start_time: f64, name: &str) -> Phase {
        Phase {
            id: id.to_string(),
            start_time,
            name: name.to_string(),
            kind: PhaseKind::Phase,
        }
    }

    fn kinds(kinds: &[PhaseKind]) -> Vec<Phase> {
        kinds
            .iter()
            .enumerate()
            .map(|(i, k)| Phase {
                kind: *k,
                ..phase(&format!("p{i}"), i as f64 * 10.0, "x")
            })
            .collect()
    }

    fn phases() -> Vec<Phase> {
        vec![
            phase("p1", 0.0, "Phase 1"),
            phase("p2", 100.0, "Adds"),
            phase("p3", 250.0, "Enrage"),
        ]
    }

    #[test]
    fn returns_null_when_no_phases_are_defined() {
        assert_eq!(phase_ordinal_for(50.0, &[]), None);
    }

    #[test]
    fn returns_1_for_times_inside_the_first_phase_including_0() {
        assert_eq!(phase_ordinal_for(0.0, &phases()), Some(1));
        assert_eq!(phase_ordinal_for(99.0, &phases()), Some(1));
    }

    #[test]
    fn treats_the_boundary_as_belonging_to_the_next_phase() {
        assert_eq!(phase_ordinal_for(100.0, &phases()), Some(2));
        assert_eq!(phase_ordinal_for(250.0, &phases()), Some(3));
    }

    #[test]
    fn returns_the_last_ordinal_for_times_past_the_final_boundary() {
        assert_eq!(phase_ordinal_for(9_999.0, &phases()), Some(3));
    }

    #[test]
    fn handles_a_2_phase_timeline() {
        let two = vec![phase("a", 0.0, "1"), phase("b", 60.0, "2")];
        assert_eq!(phase_ordinal_for(59.0, &two), Some(1));
        assert_eq!(phase_ordinal_for(60.0, &two), Some(2));
    }

    #[test]
    fn labels_count_each_kind_independently() {
        use PhaseKind::{Intermission as I, Phase as P};
        let list = kinds(&[P, P, I, P, I, P]);
        let prefixes: Vec<String> = phase_labels(&list).iter().map(PhaseLabel::prefix).collect();
        assert_eq!(prefixes, ["P1", "P2", "I1", "P3", "I2", "P4"]);
    }

    #[test]
    fn label_for_a_time_follows_the_containing_phase() {
        use PhaseKind::{Intermission as I, Phase as P};
        let list = kinds(&[P, P, I, P]);
        assert_eq!(phase_label_for(5.0, &list).unwrap().prefix(), "P1");
        assert_eq!(phase_label_for(25.0, &list).unwrap().prefix(), "I1");
        assert_eq!(phase_label_for(99.0, &list).unwrap().prefix(), "P3");
        assert_eq!(phase_label_for(5.0, &[]), None);
    }

    #[test]
    fn default_names_follow_the_kind() {
        assert_eq!(default_phase_name(PhaseKind::Phase, 2), "Phase 2");
        assert_eq!(
            default_phase_name(PhaseKind::Intermission, 1),
            "Intermission 1"
        );
    }
}
