//! The one shared application state (`Entity<AppState>`): the timeline, its history, the
//! preferences, the ephemeral view state and the modal state, plus the initial load and
//! auto-save that glue them to disk.
//!
//! Rules:
//! * every document mutation goes through [`AppState::edit`] (or undo/redo/load/close),
//!   which records history, arms the working-file auto-save and notifies;
//! * every preference mutation goes through an `update_*` method (notifies and arms that
//!   preference's debounced save);
//! * view state, modal state and selection have their own small notifying methods.
//!
//! Fields are private on purpose: screens read through the getters and write through
//! the methods, so the gateway cannot be bypassed.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use futures::channel::oneshot;
use gpui::{App, AppContext as _, Context, Entity, EntityId, Global, Task};

use ffxiv_timeline_core::{
    domain::{
        evaluate_timeline::TimelineEvaluation, hit_series::find_hit, job_hp::JobHpDefaults,
        types::TimelineFile,
    },
    logic::{
        canvas::slot_of_mit,
        modal_state::{update_popup_due, PendingUpdate, UpdateNoticeState},
        simple_grid::SeriesExpansion,
        simple_grid_columns::ColumnLayout,
        update_install::DownloadProgress,
        view_state::{
            AppearanceTheme, BossGuidesState, ChipLayoutState, ColumnWidthState,
            CoverageMarkersState, EditorView, EditorViewState, RowSizeState, SimpleIconSizeState,
            ViewState, ZoomState,
        },
    },
    persistence::{
        auto_save::{
            AutoSaveStatus, AUTO_SAVE_DEBOUNCE_MS, PREFERENCE_AUTO_SAVE_DEBOUNCE_MS,
            PREFERENCE_LABELS,
        },
        library::write_library_timeline,
        load::{load_app_data, LoadResult},
        storage::{
            default_app_data_dir, load_appearance, read_timeline_file, save_ability_colors,
            save_app_settings, save_appearance, save_declined_update_version, save_job_hp_defaults,
            save_mit_lane_layout, save_share_options,
        },
    },
    prefs::{
        ability_colors::{AbilityColorConfig, AbilityColorsStore},
        app_settings::{AppSetting, AppSettings, AppSettingsStore, ViewFilters},
        appearance::AppearancePreference,
        declined_update::DeclinedUpdate,
        job_hp_defaults::JobHpDefaultsStore,
        mit_lane_layout::{MitLaneLayout, MitLaneLayoutStore},
        share_options::{ShareOptions, ShareOptionsStore},
    },
    state::{
        clipboard::{Clipboard, ClipboardItem, PASTE_STEP_SEC},
        evaluation::EvaluationCache,
        history::History,
        timeline_store::{SelectedInstance, SelectedKind, TimelineStore},
    },
};

/// How long an unfolded lane gets to lay out before a mit jump into it.
const UNFOLD_BEFORE_JUMP: Duration = Duration::from_millis(60);

mod documents;

use crate::app::update_check::CURRENT_VERSION;
use crate::ui::modals::file_dialog::FileSpec;
use documents::DocumentState;
pub use documents::{DocSource, LeaveAction};

/// Which modal is open. The Update Notice is NOT here: it keeps its own
/// [`UpdateNoticeState`] and its own layer (it can be open on top of another modal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalKind {
    AddPhase,
    ClearTimeline,
    /// The question shown before an ability type with placements is deleted.
    DeleteBossType,
    JobDefaults,
    AbilityColors,
    MitLaneLayout,
    MitReference,
    Share,
    /// The Preferences page (app settings).
    AppSettings,
    /// The Keyboard Shortcuts help page.
    HelpShortcuts,
    /// The About help page.
    HelpAbout,
    /// The question shown before leaving an external file with unsaved changes.
    UnsavedChanges,
}

/// What the built-in file dialog shows and the channel its answer is sent through.
pub type FileDialogRequest = (
    FileSpec,
    Rc<RefCell<Option<oneshot::Sender<Option<PathBuf>>>>>,
);

/// What store actions need besides the store itself (the Job HP defaults are passed in).
pub struct EditContext<'a> {
    /// Pass to `set_slot_job`, `set_slot_hp`, `apply_job_defaults_to_roster`.
    pub job_hp_defaults: &'a JobHpDefaults,
}

/// Ephemeral per-viewer view state (`logic::view_state`); never persisted.
#[derive(Clone, Debug)]
pub struct ViewSettings {
    /// Canvas or Simple Timeline View.
    pub editor_view: EditorViewState,
    /// Zoom level.
    pub zoom: ZoomState,
    /// Hidden roster slots (lane visibility).
    pub lanes: ViewState,
    /// Canvas icon size.
    pub row_size: RowSizeState,
    /// Simple grid column width.
    pub column_width: ColumnWidthState,
    /// Simple grid icon size.
    pub simple_icon_size: SimpleIconSizeState,
    /// Coverage markers.
    pub coverage_markers: CoverageMarkersState,
    /// Chip layout.
    pub chip_layout: ChipLayoutState,
    /// Boss guides.
    pub boss_guides: BossGuidesState,
    /// The focused phase (id) of the canvas and the Simple grid; `None` shows every phase.
    pub phase_focus: Option<String>,
    /// The phase focus of the editor view that is not showing; swapped with
    /// `phase_focus` on every view switch, so each view keeps its own.
    pub other_phase_focus: Option<String>,
    /// Show only mitigation that covers someone besides its caster.
    pub group_mitigation_only: bool,
    /// Hide the tank buster rows and lanes.
    pub hide_tank_busters: bool,
    /// Show the lead-time badge on Simple chips.
    pub show_lead_time: bool,
    /// Simple grid: list every hit of a multi-hit ability as its own row (otherwise only
    /// the first hit, with its count and interval).
    pub simple_all_hits: bool,
    /// Simple grid: multi-hit placements the user opened or closed by hand against
    /// `simple_all_hits`.
    pub series_expansion: SeriesExpansion,
    /// Simple grid: dragged widths and hidden state of the Time, Ability, Type and
    /// Damage columns.
    pub simple_columns: ColumnLayout,
    /// Keep the boss lane pinned under the ruler while the canvas scrolls.
    pub pin_boss_lane: bool,
}

impl Default for ViewSettings {
    fn default() -> Self {
        Self {
            editor_view: EditorViewState::default(),
            zoom: ZoomState::default(),
            lanes: ViewState::default(),
            row_size: RowSizeState::default(),
            column_width: ColumnWidthState::default(),
            simple_icon_size: SimpleIconSizeState::default(),
            coverage_markers: CoverageMarkersState::default(),
            chip_layout: ChipLayoutState::default(),
            boss_guides: BossGuidesState::default(),
            phase_focus: None,
            other_phase_focus: None,
            group_mitigation_only: false,
            hide_tank_busters: false,
            show_lead_time: true,
            simple_all_hits: false,
            series_expansion: SeriesExpansion::default(),
            simple_columns: ColumnLayout::default(),
            pin_boss_lane: true,
        }
    }
}

/// The six auto-saved preference files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pref {
    JobHpDefaults,
    AbilityColors,
    MitLaneLayout,
    ShareOptions,
    AppSettings,
}

/// Themes the app for `preference`, resolving "System" against the operating system's
/// current setting.
fn apply_appearance(preference: AppearancePreference, cx: &mut App) {
    let system = match cx.window_appearance() {
        gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => {
            AppearanceTheme::Light
        }
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => AppearanceTheme::Dark,
    };
    crate::ui::theme::set_light(preference.resolve(system) == AppearanceTheme::Light, cx);
}

/// Registered with `cx.set_global`; read it back with [`AppState::get`].
struct GlobalAppState(Entity<AppState>);
impl Global for GlobalAppState {}

/// "Scroll to this mit" of the conflicts panel: the canvas / Simple grid scroll
/// the mit's bar / chip into view and flash it. `generation` grows with every request, so the
/// target plays `anim::flash(.., generation, ..)` once per request (see `request_mit_jump`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MitJump {
    pub mit_id: String,
    pub generation: u64,
}

pub struct AppState {
    // ── document ────────────────────────────────────────────────────────────
    store: TimelineStore,
    history: History,
    evaluations: RefCell<EvaluationCache>,
    // ── preferences (auto-saved) ────────────────────────────────────────────
    job_hp_defaults: JobHpDefaultsStore,
    ability_colors: AbilityColorsStore,
    mit_lane_layout: MitLaneLayoutStore,
    share_options: ShareOptionsStore,
    app_settings: AppSettingsStore,
    appearance: AppearancePreference,
    declined_update: DeclinedUpdate,
    // ── ephemeral ───────────────────────────────────────────────────────────
    view: ViewSettings,
    modal: Option<ModalKind>,
    update_notice: UpdateNoticeState,
    /// The built-in file dialog and where its answer goes, while it is open.
    file_dialog: Option<FileDialogRequest>,
    popover_pickers: HashSet<EntityId>,
    mit_jump: Option<MitJump>,
    /// Grows with every `select_boss_instance` (re-selecting the same boss still counts),
    /// so the Simple grid re-fires its scroll + flash.
    boss_selection_serial: u64,
    /// The copied placement (in memory only, not the OS clipboard).
    clipboard: Option<Clipboard>,
    // ── load_app_data / auto-save ─────────────────────────────────────────────────
    app_data_dir: Option<PathBuf>,
    loaded: bool,
    save_status: AutoSaveStatus,
    /// Auto-save is active: loaded and a timeline exists.
    autosave_active: bool,
    autosave_baseline: Option<Arc<TimelineFile>>,
    timeline_save: Option<Task<()>>,
    pending_timeline: Option<Arc<TimelineFile>>,
    pref_saves: HashMap<Pref, Task<()>>,
    // ── where the document lives (state/documents.rs) ───────────────────────
    docs: DocumentState,
}

impl AppState {
    /// Creates the state, registers it as a global and starts the initial load. Call once from
    /// `main` before opening the window.
    pub fn init(cx: &mut App) -> Entity<AppState> {
        let data_dir = std::env::var_os("FFXIV_TIMELINE_DATA_DIR")
            .map(PathBuf::from)
            .or_else(default_app_data_dir);
        // Read before the first frame so the window never opens in the wrong colours.
        let appearance = data_dir
            .as_deref()
            .and_then(|dir| load_appearance(dir).ok())
            .unwrap_or_default();
        apply_appearance(appearance, cx);
        let state = cx.new(|_| AppState {
            store: TimelineStore::new(),
            history: History::new(),
            evaluations: RefCell::new(EvaluationCache::new()),
            job_hp_defaults: JobHpDefaultsStore::default(),
            ability_colors: AbilityColorsStore::default(),
            mit_lane_layout: MitLaneLayoutStore::default(),
            share_options: ShareOptionsStore::default(),
            app_settings: AppSettingsStore::default(),
            appearance,
            declined_update: DeclinedUpdate::default(),
            view: ViewSettings::default(),
            modal: None,
            update_notice: UpdateNoticeState::default(),
            file_dialog: None,
            popover_pickers: HashSet::new(),
            mit_jump: None,
            boss_selection_serial: 0,
            clipboard: None,
            app_data_dir: data_dir,
            loaded: false,
            save_status: AutoSaveStatus::default(),
            autosave_active: false,
            autosave_baseline: None,
            timeline_save: None,
            pending_timeline: None,
            pref_saves: HashMap::new(),
            docs: DocumentState::default(),
        });
        cx.set_global(GlobalAppState(state.clone()));
        state.update(cx, |s, cx| s.start_load(cx));
        state
    }

    /// The registered state handle. Panics only if [`AppState::init`] was never called
    /// (a programmer error, not a user-input path).
    pub fn get(cx: &App) -> Entity<AppState> {
        cx.global::<GlobalAppState>().0.clone()
    }

    // ── load_app_data ───────────────────────────────────────────────────────────

    fn start_load(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.app_data_dir.clone() else {
            // No app-data directory: run without persistence.
            self.finish_load(None, cx);
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load_app_data(&dir) })
                .await;
            this.update(cx, |s, cx| s.finish_load(Some(result), cx))
                .ok();
        })
        .detach();
    }

    fn finish_load(&mut self, result: Option<LoadResult>, cx: &mut Context<Self>) {
        if let Some(r) = result {
            self.job_hp_defaults = r.job_hp_defaults;
            self.ability_colors = r.ability_colors;
            self.mit_lane_layout = r.mit_lane_layout;
            self.share_options = r.share_options;
            self.app_settings = r.app_settings;
            self.view.simple_columns = self.app_settings.options.simple_columns.clone();
            self.load_view_filters();
            let mut notices = r.library_notices;
            if let Some(e) = &r.error {
                notices.push(format!(
                    "Couldn't read the saved data ({e}). Starting fresh."
                ));
            }
            self.load_library_state(r.library, notices);
        }
        // Development aid: open a timeline file as if the user had opened it.
        if let Some(path) = std::env::var_os("FFXIV_TIMELINE_OPEN") {
            match read_timeline_file(Path::new(&path), &self.job_hp_defaults.defaults) {
                Ok(tl) => self.open_dev_timeline(tl, cx),
                Err(e) => eprintln!("FFXIV_TIMELINE_OPEN failed: {e}"),
            }
        }
        // The first history sync is a boundary and remembers the loaded document.
        self.history.sync(self.store.timeline());
        self.loaded = true;
        crate::ui::perf::stage("loaded");
        // Auto-save starts here: the loaded document becomes the baseline and is not
        // echoed back to disk.
        self.sync_autosave(cx);
        cx.notify();
        self.refresh_recent_status(cx);
        // The declined update version is read for the update flow (never auto-saved).
        if let Some(dir) = self.app_data_dir.clone() {
            if let Ok(Some(version)) =
                ffxiv_timeline_core::persistence::storage::load_declined_update_version(&dir)
            {
                self.declined_update.version = Some(version);
            }
        }
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    // ── document: reads ───────────────────────────────────────────────────

    /// The current timeline. The `Arc` is never mutated: compare with `Arc::ptr_eq` to
    /// detect a change.
    pub fn timeline(&self) -> Option<Arc<TimelineFile>> {
        self.store.timeline().cloned()
    }

    pub fn has_timeline(&self) -> bool {
        self.store.timeline().is_some()
    }

    pub fn selected_instance(&self) -> Option<&SelectedInstance> {
        self.store.selected_instance()
    }

    /// The cached survival evaluation of the current timeline (one run per document
    /// `Arc`, shared by every view).
    pub fn evaluation(&self) -> Arc<TimelineEvaluation> {
        self.evaluations.borrow_mut().get(self.store.timeline())
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// True right after an undo/redo until the next recorded edit (the target picker's
    /// auto-open on creation must not fire while it is true).
    pub fn is_restored_view(&self) -> bool {
        self.history.is_restored_view()
    }

    /// True for a mitigation instance the open document came with (a bar that opens
    /// no target picker when it first appears).
    pub fn came_with_document(&self, id: &str) -> bool {
        self.history.came_with_document(id)
    }

    // ── document: the gateway ─────────────────────────────────────────────

    /// THE way to mutate the document. Runs `f` on the store, then records the previous
    /// snapshot in the history when the document `Arc` changed (a document boundary
    /// resets the history), arms the working-file auto-save and notifies. Call once per gesture (pointer-up / commit),
    /// never per mouse-move: every call that changes the document is one undo step.
    pub fn edit<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TimelineStore, &EditContext<'_>) -> R,
    ) -> R {
        let ctx = EditContext {
            job_hp_defaults: &self.job_hp_defaults.defaults,
        };
        let result = f(&mut self.store, &ctx);
        self.after_document_change(cx);
        result
    }

    /// Selects a boss ability instance. Selection never touches the document, never records history.
    pub fn select_boss_instance(&mut self, id: &str, cx: &mut Context<Self>) {
        self.store.select_boss_instance(id);
        self.boss_selection_serial += 1;
        cx.notify();
    }

    /// Counts `select_boss_instance` calls (see the field).
    pub fn boss_selection_serial(&self) -> u64 {
        self.boss_selection_serial
    }

    /// Selects a mitigation instance.
    pub fn select_mit_instance(&mut self, id: &str, cx: &mut Context<Self>) {
        self.store.select_mit_instance(id);
        cx.notify();
    }

    /// Asks the visible view to scroll the mit into view and flash it. Consumers read [`AppState::mit_jump`]; a bar / chip with `mit_id` plays
    /// `anim::flash(id, jump.generation, ..)`. Never touches the document or the selection.
    pub fn request_mit_jump(&mut self, mit_id: &str, cx: &mut Context<Self>) {
        // A collapsed lane has no bars to scroll to: unfold it first and give it a few frames
        // to lay out, so its rows have measured themselves when the jump arrives.
        let collapsed_slot = self
            .store
            .timeline()
            .and_then(|t| slot_of_mit(t, mit_id))
            .map(|s| s.id.clone())
            .filter(|id| {
                self.view.editor_view.view == EditorView::Canvas && self.view.lanes.is_collapsed(id)
            });
        if let Some(slot_id) = collapsed_slot {
            self.view.lanes.expand(&slot_id);
            cx.notify();
            let mit_id = mit_id.to_string();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(UNFOLD_BEFORE_JUMP).await;
                this.update(cx, |s, cx| s.publish_mit_jump(&mit_id, cx))
                    .ok();
            })
            .detach();
            return;
        }
        self.publish_mit_jump(mit_id, cx);
    }

    fn publish_mit_jump(&mut self, mit_id: &str, cx: &mut Context<Self>) {
        let generation = self.mit_jump.as_ref().map_or(1, |j| j.generation + 1);
        self.mit_jump = Some(MitJump {
            mit_id: mit_id.to_string(),
            generation,
        });
        cx.notify();
    }

    /// The latest [`AppState::request_mit_jump`], if any.
    pub fn mit_jump(&self) -> Option<&MitJump> {
        self.mit_jump.as_ref()
    }

    /// True when Paste has something to paste.
    pub fn has_clipboard(&self) -> bool {
        self.clipboard.is_some()
    }

    /// Edit > Copy / Ctrl+C: remembers the selected placement. Returns whether there was one.
    pub fn copy_selected(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(sel) = self.store.selected_instance().cloned() else {
            return false;
        };
        let Some(tl) = self.store.timeline() else {
            return false;
        };
        let item = match sel.kind {
            SelectedKind::Boss => find_hit(&tl.boss_ability_instances, &sel.id)
                .map(|hit| ClipboardItem::Boss(hit.instance.clone())),
            SelectedKind::Mit => tl
                .mitigation_instances
                .iter()
                .find(|m| m.id == sel.id)
                .cloned()
                .map(ClipboardItem::Mit),
        };
        let Some(item) = item else {
            return false;
        };
        self.clipboard = Some(Clipboard::new(item));
        cx.notify();
        true
    }

    /// Edit > Cut / Ctrl+X: copy, then remove the selected placement as one undo step.
    pub fn cut_selected(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = self.store.selected_instance().cloned() else {
            return;
        };
        if !self.copy_selected(cx) {
            return;
        }
        match sel.kind {
            SelectedKind::Boss => {
                self.edit(cx, |store, _| store.remove_boss_ability_instance(&sel.id))
            }
            SelectedKind::Mit => {
                self.edit(cx, |store, _| store.remove_mitigation_instance(&sel.id))
            }
        }
    }

    /// Edit > Paste / Ctrl+V: adds the copied placement one step after the source, or
    /// after the previous paste, and selects it. A refused paste (instance cap) does nothing.
    pub fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(clip) = self.clipboard.clone() else {
            return;
        };
        let Some(tl) = self.store.timeline() else {
            return;
        };
        // A cast pasted inside its own cooldown moves to the first legal time.
        let Some(time) = clip.paste_time(tl, &self.evaluation().per_instance) else {
            return;
        };
        let pasted = self
            .edit(cx, |store, _| store.paste_clipboard_item(&clip.item, time))
            .ok()
            .flatten();
        if let Some(p) = pasted {
            if let Some(c) = &mut self.clipboard {
                c.next_time = p.effect_time + PASTE_STEP_SEC;
            }
            if p.kind == SelectedKind::Boss {
                self.boss_selection_serial += 1;
            }
            cx.notify();
        }
    }

    /// Clears the selection.
    pub fn deselect_instance(&mut self, cx: &mut Context<Self>) {
        self.store.deselect_instance();
        cx.notify();
    }

    /// Ctrl+Z / Edit > Undo. Returns whether anything changed.
    pub fn undo(&mut self, cx: &mut Context<Self>) -> bool {
        let changed = self.history.undo(&mut self.store);
        if changed {
            self.after_document_change(cx);
        }
        changed
    }

    /// Ctrl+Y / Ctrl+Shift+Z / Edit > Redo.
    pub fn redo(&mut self, cx: &mut Context<Self>) -> bool {
        let changed = self.history.redo(&mut self.store);
        if changed {
            self.after_document_change(cx);
        }
        changed
    }

    fn after_document_change(&mut self, cx: &mut Context<Self>) {
        self.history.sync(self.store.timeline());
        self.sync_autosave(cx);
        cx.notify();
    }

    // ── auto-save of the working file ─────────────────────────────────────

    /// Starts, stops or re-arms the auto-save as needed. Called after every document
    /// change.
    fn sync_autosave(&mut self, cx: &mut Context<Self>) {
        let current = self.store.timeline().cloned();
        let enabled = self.loaded && current.is_some();
        match (enabled, self.autosave_active) {
            (true, false) => {
                // Auto-save starts: the current document is the baseline.
                self.autosave_active = true;
                self.autosave_baseline = current;
            }
            (false, true) => {
                // Auto-save stops with no timeline: a pending timer is cancelled and
                // nothing is saved.
                self.autosave_active = false;
                self.timeline_save = None;
                self.pending_timeline = None;
            }
            (true, true) => {
                // Only a library timeline is auto-saved; an external file is written
                // by Save.
                if !matches!(self.docs.source, Some(DocSource::Library(_))) {
                    return;
                }
                let Some(tl) = current else { return };
                let same = self
                    .autosave_baseline
                    .as_ref()
                    .is_some_and(|b| Arc::ptr_eq(b, &tl));
                if same {
                    return;
                }
                self.autosave_baseline = Some(tl.clone());
                self.pending_timeline = Some(tl);
                self.arm_timeline_save(cx);
            }
            (false, false) => {}
        }
    }

    fn arm_timeline_save(&mut self, cx: &mut Context<Self>) {
        // Replacing the task drops (cancels) the previous timer: trailing debounce.
        self.timeline_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(AUTO_SAVE_DEBOUNCE_MS))
                .await;
            this.update(cx, |s, cx| s.flush_timeline_save(cx)).ok();
        }));
    }

    fn flush_timeline_save(&mut self, cx: &mut Context<Self>) {
        if let Some(task) = self.timeline_save.take() {
            task.detach();
        }
        let (Some(snapshot), Some(dir), Some(DocSource::Library(id))) = (
            self.pending_timeline.take(),
            self.app_data_dir.clone(),
            self.docs.source.clone(),
        ) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let (write_id, write_snapshot) = (id.clone(), snapshot.clone());
            let result = cx
                .background_executor()
                .spawn(async move { write_library_timeline(&dir, &write_id, &write_snapshot) })
                .await;
            if let Err(e) = &result {
                eprintln!("Auto-save failed: {e}");
            }
            this.update(cx, |s, cx| {
                s.save_status.record_save_result(&result);
                if result.is_ok() {
                    s.sync_library_entry(&id, &snapshot);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The header subtitle: `saved <time>` / `updated <time>` / `save failed — see
    /// console`.
    pub fn saved_label(&self) -> String {
        self.document_label()
    }

    /// Writes every pending save synchronously. Call before the
    /// process exits (`file_ops::exit_app` and the window close hook do).
    pub fn flush_pending_saves(&mut self) {
        let Some(dir) = self.app_data_dir.clone() else {
            return;
        };
        self.flush_document_save();
        let pending: Vec<Pref> = self.pref_saves.keys().copied().collect();
        for pref in pending {
            self.pref_saves.remove(&pref);
            self.write_pref(pref, &dir);
        }
    }

    // ── preferences (auto-saved, 1500 ms trailing debounce each) ──────────

    pub fn job_hp_defaults(&self) -> &JobHpDefaults {
        &self.job_hp_defaults.defaults
    }

    pub fn ability_colors(&self) -> &AbilityColorConfig {
        &self.ability_colors.config
    }

    pub fn mit_lane_layout(&self) -> &MitLaneLayout {
        &self.mit_lane_layout.layout
    }

    pub fn share_options(&self) -> ShareOptions {
        self.share_options.options
    }

    pub fn app_settings(&self) -> AppSettings {
        self.app_settings.options.clone()
    }

    /// Mutates the Job HP defaults (`set_job_hp`, `set_all`). Every call counts as a
    /// change, notifies and arms the save.
    pub fn update_job_hp_defaults<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut JobHpDefaultsStore) -> R,
    ) -> R {
        let r = f(&mut self.job_hp_defaults);
        self.arm_pref_save(Pref::JobHpDefaults, cx);
        cx.notify();
        r
    }

    /// Mutates the Ability colours (`set_damage_type_color`, `set_config`, ...).
    pub fn update_ability_colors<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut AbilityColorsStore) -> R,
    ) -> R {
        let r = f(&mut self.ability_colors);
        self.arm_pref_save(Pref::AbilityColors, cx);
        cx.notify();
        r
    }

    /// Mutates the Mit lane layout (`set_job_layout`, `reset_job`, `set_all`).
    pub fn update_mit_lane_layout<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut MitLaneLayoutStore) -> R,
    ) -> R {
        let r = f(&mut self.mit_lane_layout);
        self.arm_pref_save(Pref::MitLaneLayout, cx);
        cx.notify();
        r
    }

    /// Mutates the Share options (`set_option`, `set_all`).
    pub fn update_share_options<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ShareOptionsStore) -> R,
    ) -> R {
        let r = f(&mut self.share_options);
        self.arm_pref_save(Pref::ShareOptions, cx);
        cx.notify();
        r
    }

    /// Mutates the App settings (`set_option`, `set_all`).
    pub fn update_app_settings<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut AppSettingsStore) -> R,
    ) -> R {
        let r = f(&mut self.app_settings);
        self.arm_pref_save(Pref::AppSettings, cx);
        cx.notify();
        r
    }

    /// The Settings > Appearance choice.
    pub fn appearance(&self) -> AppearancePreference {
        self.appearance
    }

    /// Sets the appearance, re-themes the app and saves the choice right away.
    pub fn set_appearance(&mut self, next: AppearancePreference, cx: &mut Context<Self>) {
        if self.appearance == next {
            return;
        }
        self.appearance = next;
        apply_appearance(next, cx);
        if let Some(dir) = self.app_data_dir.as_deref() {
            if let Err(e) = save_appearance(dir, &next) {
                eprintln!("appearance save failed: {e}");
            }
        }
        cx.notify();
    }

    /// The operating system switched between light and dark: follow it when the
    /// preference says so.
    pub fn system_appearance_changed(&mut self, cx: &mut Context<Self>) {
        apply_appearance(self.appearance, cx);
    }

    fn arm_pref_save(&mut self, pref: Pref, cx: &mut Context<Self>) {
        if !self.loaded {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(PREFERENCE_AUTO_SAVE_DEBOUNCE_MS))
                .await;
            this.update(cx, |s, _| {
                if let Some(task) = s.pref_saves.remove(&pref) {
                    task.detach();
                }
                if let Some(dir) = s.app_data_dir.clone() {
                    s.write_pref(pref, &dir);
                }
            })
            .ok();
        });
        self.pref_saves.insert(pref, task);
    }

    fn write_pref(&self, pref: Pref, dir: &Path) {
        let (label, result) = match pref {
            Pref::JobHpDefaults => (
                PREFERENCE_LABELS.job_hp_defaults,
                save_job_hp_defaults(dir, &self.job_hp_defaults.defaults),
            ),
            Pref::AbilityColors => (
                PREFERENCE_LABELS.ability_colors,
                save_ability_colors(dir, &self.ability_colors.config),
            ),
            Pref::MitLaneLayout => (
                PREFERENCE_LABELS.mit_lane_layout,
                save_mit_lane_layout(dir, &self.mit_lane_layout.layout),
            ),
            Pref::ShareOptions => (
                PREFERENCE_LABELS.share_options,
                save_share_options(dir, &self.share_options.options),
            ),
            Pref::AppSettings => (
                PREFERENCE_LABELS.app_settings,
                save_app_settings(dir, &self.app_settings.options),
            ),
        };
        if let Err(e) = result {
            eprintln!("{label} save failed: {e}");
        }
    }

    // ── ephemeral view state ──────────────────────────────────────────────

    pub fn view(&self) -> &ViewSettings {
        &self.view
    }

    /// Mutates the view state (zoom, lanes, sizes, chip layout, ...) and notifies.
    /// Only the per-view filters and the Simple column widths are persisted.
    pub fn update_view<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ViewSettings) -> R,
    ) -> R {
        let prev = self.view.editor_view.view;
        let r = f(&mut self.view);
        self.sync_view_filters(prev, cx);
        if let Some(t) = self.store.timeline() {
            let roster = &t.roster;
            self.view
                .simple_columns
                .retain_slots(|id| roster.iter().any(|s| s.id == id));
        }
        // The Simple column widths outlive the session.
        if self.view.simple_columns != self.app_settings.options.simple_columns {
            self.app_settings.options.simple_columns = self.view.simple_columns.clone();
            self.arm_pref_save(Pref::AppSettings, cx);
        }
        cx.notify();
        r
    }

    /// Puts the saved filters of the showing editor view into the live view settings.
    fn load_view_filters(&mut self) {
        let o = &self.app_settings.options;
        let f = match self.view.editor_view.view {
            EditorView::Canvas => o.canvas_filters,
            EditorView::Simple => o.simple_filters,
        };
        self.view.group_mitigation_only = f.group_mitigation_only;
        self.view.hide_tank_busters = f.hide_tank_busters;
    }

    /// Canvas and Simple each keep their own filters. After a switch of the editor
    /// view the incoming view's filters and phase focus replace the live ones;
    /// otherwise a change of the live filters is saved to the showing view's slot.
    fn sync_view_filters(&mut self, prev: EditorView, cx: &mut Context<Self>) {
        let now = self.view.editor_view.view;
        if now != prev {
            std::mem::swap(&mut self.view.phase_focus, &mut self.view.other_phase_focus);
            self.load_view_filters();
            return;
        }
        let live = ViewFilters {
            group_mitigation_only: self.view.group_mitigation_only,
            hide_tank_busters: self.view.hide_tank_busters,
        };
        let o = &self.app_settings.options;
        let saved = match now {
            EditorView::Canvas => o.canvas_filters,
            EditorView::Simple => o.simple_filters,
        };
        if live != saved {
            let setting = match now {
                EditorView::Canvas => AppSetting::CanvasFilters(live),
                EditorView::Simple => AppSetting::SimpleFilters(live),
            };
            self.update_app_settings(cx, |s| s.set_option(setting));
        }
    }

    // ── modals ────────────────────────────────────────────────────────────

    pub fn modal(&self) -> Option<ModalKind> {
        self.modal
    }

    /// True while a modal or the Update Notice covers the window: pointer and wheel input
    /// belongs to its backdrop, not to the screens underneath.
    pub fn modal_layer_open(&self) -> bool {
        self.modal.is_some() || self.update_notice.is_open || self.file_dialog.is_some()
    }

    /// Shows the built-in file dialog (or closes it with `None`).
    pub fn set_file_dialog(&mut self, request: Option<FileDialogRequest>, cx: &mut Context<Self>) {
        self.file_dialog = request;
        cx.notify();
    }

    pub fn file_dialog(&self) -> Option<&FileDialogRequest> {
        self.file_dialog.as_ref()
    }

    /// Opens a modal. Opening a modal while another is open replaces it.
    pub fn open_modal(&mut self, kind: ModalKind, cx: &mut Context<Self>) {
        self.modal = Some(kind);
        cx.notify();
    }

    /// Closes whichever modal is open (no-op when none).
    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        if self.modal.take().is_some() {
            cx.notify();
        }
    }

    /// The image export rasters the live Simple grid and its buttons are in the Simple
    /// toolbar, so switch to that view.
    pub fn open_image_export(&mut self, cx: &mut Context<Self>) {
        self.update_view(cx, |v| v.editor_view.set_view(EditorView::Simple));
    }

    // ── popover-mode TargetPicker flag ────────────────────────────────────

    /// A popover-mode `TargetPicker` registers itself while it exists (its entity id as
    /// key) so the global Delete/Escape/undo shortcuts defer to it. Does not notify.
    pub fn set_popover_picker_open(&mut self, picker: EntityId, open: bool) {
        if open {
            self.popover_pickers.insert(picker);
        } else {
            self.popover_pickers.remove(&picker);
        }
    }

    /// True while any popover-mode TargetPicker is open.
    pub fn popover_picker_open(&self) -> bool {
        !self.popover_pickers.is_empty()
    }

    // ── update notice ─────────────────────────────────────────────────────

    pub fn update_notice(&self) -> &UpdateNoticeState {
        &self.update_notice
    }

    /// A pending update whose Notice is closed shows as the menu-bar "Update available"
    /// button.
    pub fn update_deferred(&self) -> bool {
        self.update_notice.pending.is_some() && !self.update_notice.is_open
    }

    /// The tail of the update check: store the pending update and open the Notice unless
    /// this version was declined.
    pub fn found_update(&mut self, pending: PendingUpdate, cx: &mut Context<Self>) {
        let declined = self.declined_update.version.clone();
        let popup_due = update_popup_due(
            self.app_settings
                .options
                .update_popup_shown_for_version
                .as_deref(),
            CURRENT_VERSION,
        );
        self.update_notice
            .found_update(pending, declined.as_deref(), popup_due);
        if self.update_notice.is_open && popup_due {
            self.update_app_settings(cx, |s| {
                s.options.update_popup_shown_for_version = Some(CURRENT_VERSION.to_string());
            });
        }
        cx.notify();
    }

    /// Opens the Update Notice (the menu-bar button).
    pub fn open_update_notice(&mut self, cx: &mut Context<Self>) {
        self.update_notice.open();
        cx.notify();
    }

    /// Closes the Update Notice.
    pub fn close_update_notice(&mut self, cx: &mut Context<Self>) {
        self.update_notice.close();
        cx.notify();
    }

    /// Start of "Install and restart": the pending update to install, `None` when there is
    /// none or an install is already running.
    pub fn begin_update_install(&mut self, cx: &mut Context<Self>) -> Option<PendingUpdate> {
        if !self.update_notice.begin_install() {
            return None;
        }
        cx.notify();
        self.update_notice.pending.clone()
    }

    /// The installer download has reached `progress`.
    pub fn set_update_progress(&mut self, progress: DownloadProgress, cx: &mut Context<Self>) {
        self.update_notice.set_progress(progress);
        cx.notify();
    }

    /// The install failed before the installer started: the Notice shows `message`.
    pub fn update_install_failed(&mut self, message: &str, cx: &mut Context<Self>) {
        self.update_notice.install_failed(message);
        cx.notify();
    }

    /// The install finished without a restart (the dry run): the update is no longer pending.
    pub fn update_install_succeeded(&mut self, cx: &mut Context<Self>) {
        self.update_notice.install_succeeded();
        cx.notify();
    }

    /// Remember a declined version; not auto-saved, written
    /// right away.
    pub fn decline_update_version(&mut self, version: &str, cx: &mut Context<Self>) {
        self.declined_update.version = Some(version.to_string());
        if let Some(dir) = self.app_data_dir.clone() {
            let version = version.to_string();
            cx.background_executor()
                .spawn(async move {
                    if let Err(e) = save_declined_update_version(&dir, &version) {
                        eprintln!("Declined update save failed: {e}");
                    }
                })
                .detach();
        }
        cx.notify();
    }
}
