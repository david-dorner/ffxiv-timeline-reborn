//! Cached survival evaluation.
//!
//! Everything derived from the timeline (damage by time, mit instance states,
//! conflicts, conflicted mit ids) is a pure function of the whole
//! `timeline` reference -- every store mutation produces a new reference, so a
//! change to any field yields a fresh identity. The full evaluation is computed
//! ONCE per timeline reference and cached keyed on that reference, so the many
//! views that read it in one frame share a single run of
//! the damage engine instead of one per view. The key is the
//! `Arc<TimelineFile>` pointer; entries hold only a `Weak` to the timeline, so
//! the cache never keeps a timeline alive and an entry is dropped once its
//! timeline is. Undo/redo
//! snapshots that are still alive in the `History` therefore stay cached.

use std::sync::{Arc, Weak};

use crate::data::mit_library::get_mit_by_id;
use crate::data::resources::resources_for_job;
use crate::domain::evaluate_timeline::{evaluate_timeline, TimelineEvaluation};
use crate::domain::types::TimelineFile;

pub struct EvaluationCache {
    /// What a missing timeline evaluates to.
    empty: Arc<TimelineEvaluation>,
    entries: Vec<(Weak<TimelineFile>, Arc<TimelineEvaluation>)>,
}

impl Default for EvaluationCache {
    fn default() -> Self {
        EvaluationCache::new()
    }
}

impl EvaluationCache {
    pub fn new() -> EvaluationCache {
        EvaluationCache {
            empty: Arc::new(TimelineEvaluation::default()),
            entries: Vec::new(),
        }
    }

    /// The evaluation of `timeline` (bundled mit library and gauges injected). The same
    /// `Arc<TimelineEvaluation>` is returned for every call with the same
    /// `Arc<TimelineFile>` pointer; a different pointer -- even one holding an equal
    /// document -- is evaluated afresh. `None` returns the shared empty evaluation.
    pub fn get(&mut self, timeline: Option<&Arc<TimelineFile>>) -> Arc<TimelineEvaluation> {
        let Some(timeline) = timeline else {
            return self.empty.clone();
        };
        // Forget the entries whose timeline has been dropped.
        self.entries.retain(|(weak, _)| weak.strong_count() > 0);
        let key = Arc::as_ptr(timeline);
        if let Some((_, derived)) = self
            .entries
            .iter()
            .find(|(weak, _)| std::ptr::eq(weak.as_ptr(), key))
        {
            return derived.clone();
        }
        let derived = Arc::new(evaluate_timeline(
            timeline,
            &|id| get_mit_by_id(id),
            &resources_for_job,
        ));
        self.entries
            .push((Arc::downgrade(timeline), derived.clone()));
        derived
    }

    /// Number of live cached evaluations (dropped timelines are pruned on `get`).
    pub fn len(&self) -> usize {
        self.entries
            .iter()
            .filter(|(weak, _)| weak.strong_count() > 0)
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    //! These cover the caching semantics.

    use super::*;
    use crate::domain::job_hp::JobHpDefaults;
    use crate::domain::types::{DamageType, Job, JobOrUnset, TargetPattern};
    use crate::state::timeline_store::{
        BossInstanceInput, BossTypeInput, MitInstanceInput, TimelineStore,
    };

    fn store_with_a_hit() -> TimelineStore {
        let mut s = TimelineStore::new();
        s.new_timeline("t");
        s.set_slot_job(0, JobOrUnset::Job(Job::DRK), &JobHpDefaults::new());
        let type_id = s
            .add_boss_ability_type(BossTypeInput {
                name: "Hit".to_string(),
                base_damage: 80_000.0,
                damage_type: DamageType::Magical,
                target_pattern: TargetPattern::Raidwide,
                boss_targetable: true,
                tank_buster: None,
                description: None,
                alias: None,
                multi_hit: None,
            })
            .unwrap();
        s.add_boss_ability_instance(BossInstanceInput {
            type_id,
            effect_time: 30.0,
            target_slot_ids: Vec::new(),
            ..Default::default()
        })
        .unwrap();
        s
    }

    #[test]
    fn no_timeline_yields_the_shared_empty_evaluation() {
        let mut cache = EvaluationCache::new();
        let a = cache.get(None);
        let b = cache.get(None);
        assert!(Arc::ptr_eq(&a, &b));
        assert!(a.conflicts.is_empty());
        assert!(a.per_hit.is_empty());
        assert!(a.per_instance.is_empty());
        assert!(a.conflicted_ids.is_empty());
        assert!(a.blocked_ids.is_empty());
        assert!(a.resolution.by_instance.is_empty());
        assert!(a.gating_states.is_empty());
        assert_eq!(a.damage_by_time.times().count(), 0);
        assert!(cache.is_empty());
    }

    #[test]
    fn the_same_arc_evaluates_once_and_every_caller_shares_the_result() {
        let store = store_with_a_hit();
        let mut cache = EvaluationCache::new();
        let first = cache.get(store.timeline());
        let second = cache.get(store.timeline());
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(cache.len(), 1);
        // The evaluation reflects the document: one chip at t=30 with a DRK result.
        let chip = first.damage_by_time.get(30.0);
        assert!(chip.is_some_and(|r| r[0].is_some()));
    }

    #[test]
    fn a_new_arc_recomputes_even_for_an_equal_document() {
        let store = store_with_a_hit();
        let mut cache = EvaluationCache::new();
        let first = cache.get(store.timeline());
        let copy = Arc::new(TimelineFile::clone(store.timeline().expect("timeline")));
        let second = cache.get(Some(&copy));
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(first.damage_by_time, second.damage_by_time);
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn store_edits_invalidate_and_an_old_snapshot_stays_cached_while_alive() {
        let mut store = store_with_a_hit();
        let mut cache = EvaluationCache::new();
        let old_arc = store.timeline().cloned().expect("timeline");
        let old_eval = cache.get(Some(&old_arc));

        let slot_id = store.timeline().expect("timeline").roster[0].id.clone();
        store
            .add_mitigation_instance(MitInstanceInput {
                type_id: "drk.rampart".to_string(),
                player_slot_id: slot_id,
                effect_time: 20.0,
                target_slot_ids: Vec::new(),
                ..Default::default()
            })
            .unwrap();
        let new_eval = cache.get(store.timeline());
        assert!(!Arc::ptr_eq(&old_eval, &new_eval));
        assert_ne!(old_eval.damage_by_time, new_eval.damage_by_time);

        // Going back to the (still alive) old snapshot, as undo does, is a cache hit.
        let again = cache.get(Some(&old_arc));
        assert!(Arc::ptr_eq(&old_eval, &again));
    }

    #[test]
    fn dropping_a_timeline_drops_its_cache_entry() {
        let store = store_with_a_hit();
        let mut cache = EvaluationCache::new();
        let doomed = Arc::new(TimelineFile::clone(store.timeline().expect("timeline")));
        cache.get(Some(&doomed));
        cache.get(store.timeline());
        assert_eq!(cache.len(), 2);
        drop(doomed);
        assert_eq!(cache.len(), 1);
        cache.get(store.timeline());
        assert_eq!(cache.entries.len(), 1);
    }
}
