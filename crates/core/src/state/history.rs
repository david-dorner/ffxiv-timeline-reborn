//! In-memory undo/redo for the working timeline.
//!
//! The entire undoable document is the store's `Arc<TimelineFile>` -- one
//! immutable value replaced wholesale on every mutation (see `timeline_store`),
//! so a snapshot is just an `Arc` clone and past snapshots share their data with
//! the current one (no deep copies). Nothing here is persisted: history is
//! per-session and resets on a document boundary (New / Open / Discard).
//!
//! There are no timers, clocks or time-based grouping in the history -- every
//! store change that produces a new document is exactly one undo step -- so
//! nothing here takes a time parameter. Gestures that mutate continuously (a
//! drag) must therefore commit to the store once, at their end (a mit bar
//! commits on pointer-up).
//!
//! # How the UI drives it
//!
//! The store has no subscriptions, so the caller calls [`History::sync`] with the
//! store's current timeline after EVERY store change (it is cheap and idempotent:
//! call it after
//! each event, selection-only changes included):
//!
//! ```text
//! store.add_boss_ability_type(input)?;
//! history.sync(store.timeline());           // records the pre-edit snapshot
//! history.undo(&mut store);                 // Ctrl+Z
//! history.sync(store.timeline());           // sees the restored snapshot: no-op
//! ```
//!
//! `sync` also acts as a re-entrancy guard:
//! `undo`/`redo` remember the snapshot they restored, so the `sync` that follows
//! them sees no change and does not re-record the restore as an edit. Call `sync`
//! once right after the first load (the first sync is a boundary and
//! resets the stacks).
//!
//! [`History::observe`] is the stateless equivalent (`prev`, `next` supplied by
//! the caller) for callers that already track the previous timeline themselves;
//! such a caller must NOT call it for the change made by `undo`/`redo`.

use std::collections::HashSet;
use std::sync::Arc;

use crate::domain::types::TimelineFile;
use crate::state::timeline_store::TimelineStore;

/// Cap the stacks so a long session can't grow memory without bound. Structural
/// sharing keeps each entry cheap, so 100 deep is comfortably small.
pub const MAX_HISTORY: usize = 100;

#[derive(Clone, Debug, Default)]
pub struct History {
    past: Vec<Arc<TimelineFile>>,
    future: Vec<Arc<TimelineFile>>,
    /// True immediately after an undo/redo restore and until the next recorded edit
    /// (or document boundary). Placement-time UI reads it via
    /// [`Self::is_restored_view`] to tell a genuine fresh placement from an instance
    /// re-created by undo/redo -- the target picker auto-opens on the former but
    /// must not re-prompt on the latter.
    restored_view: bool,
    /// The timeline last seen by [`Self::sync`] (or restored by undo/redo).
    observed: Option<Arc<TimelineFile>>,
    /// The mitigation instances the current document came with when it was opened.
    /// Their bars do not ask for a target when they first appear.
    loaded_mit_ids: HashSet<String>,
}

impl History {
    pub fn new() -> History {
        History::default()
    }

    /// Oldest first; the last entry is what `undo` restores.
    pub fn past(&self) -> &[Arc<TimelineFile>] {
        &self.past
    }

    /// The redo stack; the last entry is what `redo` restores.
    pub fn future(&self) -> &[Arc<TimelineFile>] {
        &self.future
    }

    /// Whether the past stack is non-empty. (`undo` additionally needs a loaded
    /// timeline.)
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Push the pre-edit snapshot and drop the redo stack. Called by the recorder
    /// ([`Self::observe`] / [`Self::sync`]) for every real edit.
    pub fn record(&mut self, prev: Arc<TimelineFile>) {
        // A genuine edit ends the "just restored" view, so the next view created is
        // treated as a fresh placement (target picker may auto-open).
        self.restored_view = false;
        self.past.push(prev);
        // Keep only the most recent MAX_HISTORY snapshots; drop the oldest.
        if self.past.len() > MAX_HISTORY {
            let excess = self.past.len() - MAX_HISTORY;
            self.past.drain(..excess);
        }
        self.future.clear();
    }

    /// Restore the most recent past snapshot into `store`. Returns whether anything
    /// was restored (`false` with an empty past or no loaded timeline). Selection is
    /// transient and left cleared -- a restored instance comes back deselected,
    /// mirroring how deletes clear a stale selection.
    pub fn undo(&mut self, store: &mut TimelineStore) -> bool {
        let Some(current) = store.timeline().cloned() else {
            return false;
        };
        let Some(previous) = self.past.pop() else {
            return false;
        };
        store.load_timeline(previous.clone());
        // A re-created instance must not re-open its target picker -- only fresh
        // placement should. Cleared by the next recorded edit.
        self.restored_view = true;
        self.future.push(current);
        self.observed = Some(previous);
        true
    }

    /// Re-apply the most recently undone snapshot. Same contract as [`Self::undo`].
    pub fn redo(&mut self, store: &mut TimelineStore) -> bool {
        let Some(current) = store.timeline().cloned() else {
            return false;
        };
        let Some(next) = self.future.pop() else {
            return false;
        };
        store.load_timeline(next.clone());
        self.restored_view = true;
        self.past.push(current);
        self.observed = Some(next);
        true
    }

    /// Clear both stacks -- invoked on a document boundary (New / Open / Discard).
    pub fn reset(&mut self) {
        self.restored_view = false;
        self.past.clear();
        self.future.clear();
    }

    /// True immediately after an undo/redo restore and until the next recorded edit.
    /// The target picker's auto-open on creation reads this to suppress re-prompting on
    /// an instance re-created by undo/redo (only a fresh placement should auto-open).
    pub fn is_restored_view(&self) -> bool {
        self.restored_view
    }

    /// True for a mitigation instance that was already in the document when it was
    /// opened (as opposed to one placed during this session).
    pub fn came_with_document(&self, id: &str) -> bool {
        self.loaded_mit_ids.contains(id)
    }

    /// The recorder: handle the
    /// timeline-store transition `prev` -> `next`. An unchanged reference
    /// (`Arc::ptr_eq`, or both `None`) is ignored, so selection-only changes never
    /// create an undo step; a document boundary resets the history; any other
    /// change records `prev`.
    pub fn observe(&mut self, prev: Option<&Arc<TimelineFile>>, next: Option<&Arc<TimelineFile>>) {
        if same_ref(prev, next) {
            return;
        }
        if is_document_boundary(prev.map(|a| &**a), next.map(|a| &**a)) {
            self.reset();
            self.loaded_mit_ids = next
                .map(|t| {
                    t.mitigation_instances
                        .iter()
                        .map(|m| m.id.clone())
                        .collect()
                })
                .unwrap_or_default();
        } else if let Some(prev) = prev {
            self.record(prev.clone());
        }
    }

    /// Stateful recorder: [`Self::observe`] with `prev` = the timeline given to the
    /// previous `sync` (or restored by `undo`/`redo`). Call it with
    /// `store.timeline()` after every store change.
    pub fn sync(&mut self, current: Option<&Arc<TimelineFile>>) {
        let prev = self.observed.take();
        self.observed = current.cloned();
        self.observe(prev.as_ref(), current);
    }
}

fn same_ref(a: Option<&Arc<TimelineFile>>, b: Option<&Arc<TimelineFile>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

/// True when the timeline-store transition from `prev` to `next` is a document
/// boundary (New / Open / Discard) rather than an in-document edit. Edits keep the
/// same immutable `created_at` (the store's stamp only bumps `updated_at`); a new or
/// loaded document carries a different `created_at`, and `None` on either side is a
/// close / first-load. The recorder resets history on a boundary and records on an
/// edit.
pub fn is_document_boundary(prev: Option<&TimelineFile>, next: Option<&TimelineFile>) -> bool {
    match (prev, next) {
        (Some(prev), Some(next)) => prev.metadata.created_at != next.metadata.created_at,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    //! Undo/redo cases plus checks of `sync` / `observe`.
    //!
    //! Each store change is followed by a `sync` call, exactly how the UI drives it.

    use super::*;
    use crate::domain::types::{DamageType, TargetPattern};
    use crate::persistence::serialize::new_timeline;
    use crate::state::timeline_store::{BossTypeInput, SelectedInstance, SelectedKind};

    const MAX: usize = 100; // must mirror MAX_HISTORY

    fn doc_with_created_at(created_at: &str) -> TimelineFile {
        let mut tl = new_timeline("x");
        tl.metadata.created_at = created_at.to_string();
        tl
    }

    fn doc(name: &str) -> Arc<TimelineFile> {
        Arc::new(new_timeline(name))
    }

    fn store_with(timeline: &Arc<TimelineFile>) -> TimelineStore {
        let mut store = TimelineStore::new();
        store.load_timeline(timeline.clone());
        store
    }

    fn is(store: &TimelineStore, expected: &Arc<TimelineFile>) -> bool {
        store.timeline().is_some_and(|t| Arc::ptr_eq(t, expected))
    }

    fn cleave() -> BossTypeInput {
        BossTypeInput {
            name: "Cleave".to_string(),
            base_damage: 1000.0,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        }
    }

    mod is_document_boundary_tests {
        use super::*;

        #[test]
        fn treats_a_null_on_either_side_as_a_boundary() {
            let d = doc_with_created_at("2020-01-01T00:00:00.000Z");
            assert!(is_document_boundary(None, Some(&d)));
            assert!(is_document_boundary(Some(&d), None));
            assert!(is_document_boundary(None, None));
        }

        #[test]
        fn treats_a_changed_created_at_as_a_boundary_new_open() {
            let a = doc_with_created_at("2020-01-01T00:00:00.000Z");
            let b = doc_with_created_at("2021-06-06T12:00:00.000Z");
            assert!(is_document_boundary(Some(&a), Some(&b)));
        }

        #[test]
        fn treats_the_same_created_at_as_an_edit_not_a_boundary() {
            let a = doc_with_created_at("2020-01-01T00:00:00.000Z");
            // Different value, same document identity -- what the store's stamp produces on an edit.
            let mut edited = a.clone();
            edited.metadata.updated_at = "2020-01-01T00:05:00.000Z".to_string();
            assert!(!is_document_boundary(Some(&a), Some(&edited)));
        }
    }

    mod history_store_actions {
        use super::*;

        #[test]
        fn records_undoes_and_redoes_a_snapshot_round_trip() {
            let (a, b) = (doc("a"), doc("b"));
            let mut store = TimelineStore::new();
            let mut h = History::new();
            // Simulate an edit a -> b: timeline now holds b, recorder pushed the prior a.
            store.load_timeline(b.clone());
            h.record(a.clone());
            assert_eq!(h.past().to_vec(), vec![a.clone()]);

            h.undo(&mut store);
            assert!(is(&store, &a));
            assert_eq!(h.past().to_vec(), Vec::<Arc<TimelineFile>>::new());
            assert_eq!(h.future().to_vec(), vec![b.clone()]);

            h.redo(&mut store);
            assert!(is(&store, &b));
            assert_eq!(h.past().to_vec(), vec![a.clone()]);
            assert_eq!(h.future().to_vec(), Vec::<Arc<TimelineFile>>::new());
        }

        #[test]
        fn clears_the_redo_stack_when_a_new_edit_is_recorded_after_an_undo() {
            let (a, b, c) = (doc("a"), doc("b"), doc("c"));
            let mut store = store_with(&b);
            let mut h = History::new();
            h.record(a.clone());
            h.undo(&mut store); // timeline=a, future=[b]
            assert_eq!(h.future().to_vec(), vec![b.clone()]);

            // A fresh edit a -> c discards the redo branch.
            store.load_timeline(c.clone());
            h.record(a.clone());
            assert_eq!(h.past().to_vec(), vec![a.clone()]);
            assert_eq!(h.future().to_vec(), Vec::<Arc<TimelineFile>>::new());
        }

        #[test]
        fn caps_the_past_stack_at_max_history_dropping_the_oldest() {
            let docs: Vec<Arc<TimelineFile>> =
                (0..MAX + 5).map(|i| doc(&format!("d{i}"))).collect();
            let _store = store_with(&doc("current"));
            let mut h = History::new();
            for d in &docs {
                h.record(d.clone());
            }
            let past = h.past();
            assert_eq!(past.len(), MAX);
            assert!(Arc::ptr_eq(&past[MAX - 1], &docs[docs.len() - 1])); // newest kept
            assert!(Arc::ptr_eq(&past[0], &docs[5])); // oldest 5 dropped
        }

        #[test]
        fn clears_selection_on_undo_and_redo_decision_c() {
            let (a, b) = (doc("a"), doc("b"));
            let mut store = store_with(&b);
            store.select_boss_instance("x");
            let mut h = History::new();
            h.record(a.clone());

            h.undo(&mut store);
            assert_eq!(store.selected_instance(), None);

            store.select_mit_instance("y");
            assert_eq!(
                store.selected_instance(),
                Some(&SelectedInstance {
                    kind: SelectedKind::Mit,
                    id: "y".to_string()
                })
            );
            h.redo(&mut store);
            assert_eq!(store.selected_instance(), None);
        }

        #[test]
        fn no_ops_undo_with_an_empty_past_and_redo_with_an_empty_future() {
            let a = doc("a");
            let mut store = store_with(&a);
            let mut h = History::new();
            assert!(!h.undo(&mut store));
            assert!(is(&store, &a));
            assert!(!h.redo(&mut store));
            assert!(is(&store, &a));
        }

        #[test]
        fn no_ops_undo_when_no_timeline_is_loaded() {
            let a = doc("a");
            let mut store = TimelineStore::new();
            let mut h = History::new();
            h.record(a.clone());
            assert!(!h.undo(&mut store));
            assert!(store.timeline().is_none());
            assert_eq!(h.past().to_vec(), vec![a.clone()]);
        }
    }

    mod instances_the_document_came_with {
        use super::*;
        use crate::domain::types::MitigationInstance;

        fn with_cast(created_at: &str, id: &str) -> Arc<TimelineFile> {
            let mut tl = doc_with_created_at(created_at);
            tl.mitigation_instances.push(MitigationInstance {
                id: id.to_string(),
                ..Default::default()
            });
            Arc::new(tl)
        }

        #[test]
        fn a_document_boundary_remembers_the_casts_it_came_with() {
            let opened = with_cast("2020-01-01T00:00:00.000Z", "old");
            let mut h = History::new();
            h.sync(Some(&opened));
            assert!(h.came_with_document("old"));
            assert!(!h.came_with_document("new"));

            // A cast placed in this session is not one the document came with.
            let mut edited = (*opened).clone();
            edited.mitigation_instances.push(MitigationInstance {
                id: "new".to_string(),
                ..Default::default()
            });
            h.sync(Some(&Arc::new(edited)));
            assert!(!h.came_with_document("new"));
            assert!(h.came_with_document("old"));

            // The next document replaces the set.
            let other = with_cast("2021-01-01T00:00:00.000Z", "other");
            h.sync(Some(&other));
            assert!(!h.came_with_document("old"));
            assert!(h.came_with_document("other"));
        }
    }

    mod is_restored_view_target_picker_auto_open_suppression {
        use super::*;

        #[test]
        fn is_false_after_a_recorded_edit_and_true_after_undo_redo() {
            let (a, b) = (doc("a"), doc("b"));
            let mut store = store_with(&b);
            let mut h = History::new();
            h.record(a.clone());
            assert!(!h.is_restored_view());

            h.undo(&mut store);
            assert!(h.is_restored_view());

            h.redo(&mut store);
            assert!(h.is_restored_view());
        }

        #[test]
        fn clears_on_the_next_recorded_edit_after_a_restore() {
            let (a, b, c) = (doc("a"), doc("b"), doc("c"));
            let mut store = store_with(&b);
            let mut h = History::new();
            h.record(a.clone());
            h.undo(&mut store);
            assert!(h.is_restored_view());

            store.load_timeline(c.clone());
            h.record(a.clone());
            assert!(!h.is_restored_view());
        }

        #[test]
        fn clears_on_reset_document_boundary() {
            let (a, b) = (doc("a"), doc("b"));
            let mut store = store_with(&b);
            let mut h = History::new();
            h.record(a.clone());
            h.undo(&mut store);
            assert!(h.is_restored_view());

            h.reset();
            assert!(!h.is_restored_view());
        }
    }

    mod recorder_integration {
        use super::*;

        #[test]
        fn records_a_real_edit_and_does_not_re_record_the_undo_restore_guard() {
            let mut store = TimelineStore::new();
            let mut h = History::new();
            store.new_timeline("t"); // prev None -> boundary -> reset
            h.sync(store.timeline());
            let before = store.timeline().cloned().expect("timeline");

            store.add_boss_ability_type(cleave()).unwrap();
            h.sync(store.timeline());
            assert_eq!(h.past().to_vec(), vec![before.clone()]);
            assert!(!is(&store, &before));

            h.undo(&mut store);
            h.sync(store.timeline());
            assert!(is(&store, &before));
            // The restore wrote timeline back, but the guard kept the recorder from
            // pushing a spurious entry.
            assert_eq!(h.past().to_vec(), Vec::<Arc<TimelineFile>>::new());
            assert_eq!(h.future().len(), 1);
        }

        #[test]
        fn resets_history_when_the_document_changes_open_new() {
            let mut store = TimelineStore::new();
            let mut h = History::new();
            store.new_timeline("first");
            h.sync(store.timeline());
            store.add_boss_ability_type(cleave()).unwrap();
            h.sync(store.timeline());
            assert_eq!(h.past().len(), 1);

            // Opening another document is a boundary -- history must not survive it.
            store.load_timeline(doc_with_created_at("2099-01-01T00:00:00.000Z"));
            h.sync(store.timeline());
            assert_eq!(h.past().to_vec(), Vec::<Arc<TimelineFile>>::new());
            assert_eq!(h.future().to_vec(), Vec::<Arc<TimelineFile>>::new());
        }
    }

    // ─── sync / observe ─────────────────────────────────────────────────────

    mod rust_only {
        use super::*;

        #[test]
        fn selection_only_changes_never_create_an_undo_step() {
            let mut store = TimelineStore::new();
            let mut h = History::new();
            store.new_timeline("t");
            h.sync(store.timeline());
            store.select_boss_instance("x");
            h.sync(store.timeline());
            store.deselect_instance();
            h.sync(store.timeline());
            h.sync(store.timeline());
            assert!(!h.can_undo());
        }

        #[test]
        fn undo_and_redo_walk_several_edits_and_a_new_edit_drops_the_redo_branch() {
            let mut store = TimelineStore::new();
            let mut h = History::new();
            store.new_timeline("t");
            h.sync(store.timeline());
            store.set_name("one");
            h.sync(store.timeline());
            store.set_name("two");
            h.sync(store.timeline());
            store.set_name("three");
            h.sync(store.timeline());
            assert_eq!(h.past().len(), 3);

            let name = |s: &TimelineStore| s.timeline().map(|t| t.metadata.name.clone());
            h.undo(&mut store);
            h.sync(store.timeline());
            h.undo(&mut store);
            h.sync(store.timeline());
            assert_eq!(name(&store).as_deref(), Some("one"));
            assert!(h.can_redo());
            h.redo(&mut store);
            h.sync(store.timeline());
            assert_eq!(name(&store).as_deref(), Some("two"));

            store.set_name("branch");
            h.sync(store.timeline());
            assert!(!h.can_redo());
            assert_eq!(h.past().len(), 3);
            assert!(!h.is_restored_view());
        }

        #[test]
        fn without_sync_after_undo_the_stateless_observe_would_record_the_restore() {
            // Documents why callers of `observe` must skip undo/redo changes.
            let mut store = TimelineStore::new();
            let mut h = History::new();
            store.new_timeline("t");
            h.sync(store.timeline());
            let before = store.timeline().cloned();
            store.set_name("edited");
            let edited = store.timeline().cloned();
            h.observe(before.as_ref(), edited.as_ref());
            assert_eq!(h.past().len(), 1);
            h.undo(&mut store);
            let restored = store.timeline().cloned();
            h.observe(edited.as_ref(), restored.as_ref()); // the mistake
            assert_eq!(h.past().len(), 1);
            assert!(h.future().is_empty()); // the redo branch was wrongly dropped
        }

        #[test]
        fn observe_resets_on_close_and_ignores_an_unchanged_reference() {
            let a = doc("a");
            let mut h = History::new();
            h.record(a.clone());
            h.observe(Some(&a), Some(&a));
            assert_eq!(h.past().len(), 1);
            h.observe(None, None);
            assert_eq!(h.past().len(), 1);
            h.observe(Some(&a), None); // close -> boundary
            assert!(h.past().is_empty());
        }

        #[test]
        fn closing_and_reopening_the_same_document_resets_history() {
            let mut store = TimelineStore::new();
            let mut h = History::new();
            store.new_timeline("t");
            h.sync(store.timeline());
            store.set_name("edited");
            h.sync(store.timeline());
            assert!(h.can_undo());
            store.close_timeline();
            h.sync(store.timeline());
            assert!(!h.can_undo());
        }
    }
}
