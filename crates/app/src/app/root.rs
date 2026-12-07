//! The root view of the window, including the editor header.
//!
//! * not loaded: the "Loading timeline…" splash;
//! * loaded, no timeline: menu bar + the home screen, or the setup wizard after New
//!   Timeline;
//! * loaded with a timeline: menu bar + header (fight-name field, saved label, Home /
//!   Open / Save / Export) + the roster strip + the editor layout.
//!
//! The menu bar entity lives for the whole window; its menus are rebuilt only when a
//! [`MenuFlags`] value changes. The home, wizard and editor screens are created and
//! dropped as a timeline closes and opens so their local state resets. Modals are created when
//! `AppState::open_modal` runs and dropped when it closes (see `ui/modals`).

use gpui::{
    div, prelude::*, px, AnyElement, AnyView, App, Context, Entity, IntoElement, Render,
    SharedString, Subscription, Window,
};

use ffxiv_timeline_core::domain::types::MAX_NAME_LEN;

use super::{
    editor::TimelineEditor,
    file_ops,
    home::HomeScreen,
    menus::{build_menus, right_slot, MenuFlags},
    state::{AppState, LeaveAction, ModalKind},
    wizard::SetupWizard,
};
use crate::ui::{
    self,
    controls::{AppButton, ButtonLook},
    export_menu::ExportMenu,
    fields::{is_text_editing, run_after_commit, DraftEvent, FieldLook, TextField},
    icons::IconName,
    menubar::MenuBar,
    modals::{
        ability_colors::AbilityColorsModal,
        add_phase::AddPhaseModal,
        app_settings::AppSettingsModal,
        clear_timeline::ClearTimelineModal,
        delete_boss_type::DeleteBossTypeModal,
        file_dialog::{FileDialogEvent, FileDialogModal},
        help::{HelpModal, HelpPage},
        job_defaults::JobDefaultsModal,
        mit_lane_layout::MitLaneLayoutModal,
        mit_reference::MitReferenceModal,
        share::ShareModal,
        unsaved_changes::UnsavedChangesModal,
        update_notice::UpdateNoticeModal,
    },
    panels::roster::RosterPanel,
    theme::{self, rgb_hex},
};

/// The fight name used when the field is committed blank.
const UNTITLED: &str = "Untitled Timeline";
/// Width of the fight-name field (room for `MAX_NAME_LEN` characters): 861.6px including
/// the `0.3rem` side padding and 1px border; the `-0.3rem` side margins pull the text
/// back to the header's content edge.
const FIGHT_NAME_W: f32 = 861.6;
const FIGHT_NAME_MARGIN_X: f32 = -0.3 * theme::REM;
const FIGHT_NAME_MARGIN_Y: f32 = -0.1 * theme::REM;

/// What exists only while a timeline is open.
struct EditorScreen {
    fight_name: Entity<TextField>,
    export_menu: Entity<ExportMenu>,
    roster: Entity<RosterPanel>,
    editor: Entity<TimelineEditor>,
    _commit_sub: Subscription,
}

pub struct AppRoot {
    state: Entity<AppState>,
    menu_bar: Entity<MenuBar>,
    menu_flags: MenuFlags,
    home: Option<Entity<HomeScreen>>,
    wizard: Option<Entity<SetupWizard>>,
    editor: Option<EditorScreen>,
    modal: Option<(ModalKind, AnyView)>,
    update_notice: Option<AnyView>,
    /// The built-in file dialog, above every other layer.
    file_dialog: Option<(Entity<FileDialogModal>, Subscription)>,
    _subs: Vec<Subscription>,
}

/// Whether the window may close now: an external file with unsaved changes asks first,
/// otherwise the pending saves are flushed.
fn close_allowed(state: &Entity<AppState>, cx: &mut App) -> bool {
    if state.read(cx).has_unsaved_changes() {
        state.update(cx, |s, cx| {
            s.set_pending_leave(Some(LeaveAction::Exit));
            s.open_modal(ModalKind::UnsavedChanges, cx);
        });
        return false;
    }
    state.update(cx, |s, _| s.flush_pending_saves());
    true
}

impl AppRoot {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::get(cx);
        let menu_flags = MenuFlags::read(state.read(cx));
        let menu_bar =
            cx.new(|cx| MenuBar::new(build_menus(menu_flags), cx).right_slot(right_slot));
        // The pending save is flushed when the window closes; an external file with
        // unsaved changes asks first.
        let flush_state = state.clone();
        window.on_window_should_close(cx, move |window, cx| {
            // A focused field commits its draft first; the close request is then
            // judged once the commit has landed.
            if is_text_editing(window) {
                let state = flush_state.clone();
                run_after_commit(window, cx, move |window, cx| {
                    if close_allowed(&state, cx) {
                        window.remove_window();
                    }
                });
                return false;
            }
            close_allowed(&flush_state, cx)
        });
        let sub = cx.observe(&state, |_, _, cx| cx.notify());
        // "System" appearance follows the operating system while the app runs.
        let appearance_sub = cx.observe_window_appearance(window, |this, _, cx| {
            this.state
                .update(cx, |s, cx| s.system_appearance_changed(cx));
        });
        Self {
            state,
            menu_bar,
            menu_flags,
            home: None,
            wizard: None,
            editor: None,
            modal: None,
            update_notice: None,
            file_dialog: None,
            _subs: vec![sub, appearance_sub],
        }
    }

    fn new_editor_screen(&self, window: &mut Window, cx: &mut Context<Self>) -> EditorScreen {
        let name = self
            .state
            .read(cx)
            .timeline()
            .map(|t| t.metadata.name.clone())
            .unwrap_or_default();
        let fight_name = cx.new(|cx| {
            TextField::new_text(name, FieldLook::FightName, window, cx).max_length(MAX_NAME_LEN, cx)
        });
        let state = self.state.clone();
        let commit_sub = cx.subscribe(&fight_name, move |_, _, event: &DraftEvent<String>, cx| {
            if let DraftEvent::Commit(draft) = event {
                // Blank -> "Untitled Timeline"; one undo step per rename.
                let next = if draft.trim().is_empty() {
                    UNTITLED.to_string()
                } else {
                    draft.clone()
                };
                let current = state
                    .read(cx)
                    .timeline()
                    .map(|t| t.metadata.name.clone())
                    .unwrap_or_default();
                if next != current {
                    state.update(cx, |s, cx| s.edit(cx, |store, _| store.set_name(&next)));
                }
            }
        });
        EditorScreen {
            fight_name,
            export_menu: cx.new(|cx| ExportMenu::new(window, cx)),
            roster: cx.new(|cx| RosterPanel::new(window, cx)),
            editor: cx.new(|cx| TimelineEditor::new(window, cx)),
            _commit_sub: commit_sub,
        }
    }

    fn build_modal(kind: ModalKind, window: &mut Window, cx: &mut Context<Self>) -> AnyView {
        match kind {
            ModalKind::AddPhase => cx.new(|cx| AddPhaseModal::new(window, cx)).into(),
            ModalKind::ClearTimeline => cx.new(|cx| ClearTimelineModal::new(window, cx)).into(),
            ModalKind::DeleteBossType => cx.new(|cx| DeleteBossTypeModal::new(window, cx)).into(),
            ModalKind::JobDefaults => cx.new(|cx| JobDefaultsModal::new(window, cx)).into(),
            ModalKind::AbilityColors => cx.new(|cx| AbilityColorsModal::new(window, cx)).into(),
            ModalKind::MitLaneLayout => cx.new(|cx| MitLaneLayoutModal::new(window, cx)).into(),
            ModalKind::MitReference => cx.new(|cx| MitReferenceModal::new(window, cx)).into(),
            ModalKind::Share => cx.new(|cx| ShareModal::new(window, cx)).into(),
            ModalKind::AppSettings => cx.new(|cx| AppSettingsModal::new(window, cx)).into(),
            ModalKind::HelpShortcuts => cx
                .new(|cx| HelpModal::new(HelpPage::Shortcuts, window, cx))
                .into(),
            ModalKind::HelpAbout => cx
                .new(|cx| HelpModal::new(HelpPage::About, window, cx))
                .into(),
            ModalKind::UnsavedChanges => cx.new(|cx| UnsavedChangesModal::new(window, cx)).into(),
        }
    }

    /// The modals that may be open while no timeline is open (the rest need a timeline).
    fn modal_allowed(kind: ModalKind, has_timeline: bool) -> bool {
        has_timeline
            || matches!(
                kind,
                ModalKind::JobDefaults
                    | ModalKind::AbilityColors
                    | ModalKind::MitLaneLayout
                    | ModalKind::AppSettings
                    | ModalKind::MitReference
                    | ModalKind::HelpShortcuts
                    | ModalKind::HelpAbout
            )
    }

    /// The header of the editor.
    fn header(&self, screen: &EditorScreen, saved_label: String) -> AnyElement {
        let toolbar_group = || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(theme::rem(0.35))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(theme::rem(1.0))
            .px(theme::rem(1.25))
            .py(theme::rem(0.75))
            .border_b_1()
            .border_color(rgb_hex(theme::BORDER))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .mx(px(FIGHT_NAME_MARGIN_X))
                            .my(px(FIGHT_NAME_MARGIN_Y))
                            .w(px(FIGHT_NAME_W))
                            .child(screen.fight_name.clone()),
                    )
                    .child(
                        div()
                            .mt(theme::rem(0.1))
                            .text_size(theme::rem(0.8))
                            .line_height(theme::line_height(0.0, 0.8))
                            .text_color(rgb_hex(theme::TEXT_MUTED))
                            .child(SharedString::from(saved_label)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(
                        toolbar_group()
                            .child(
                                AppButton::new("header-open", ButtonLook::Toolbar)
                                    .icon(IconName::Open)
                                    .label("Open")
                                    .tooltip("Open File…")
                                    .on_click(|_, window, cx| file_ops::open_timeline(window, cx)),
                            )
                            .child(
                                AppButton::new("header-save", ButtonLook::Toolbar)
                                    .icon(IconName::Save)
                                    .label("Save")
                                    .tooltip("Save")
                                    .on_click(|_, window, cx| file_ops::save_timeline(window, cx)),
                            ),
                    )
                    // Divider between the toolbar groups.
                    .child(
                        div()
                            .flex_none()
                            .w(px(1.))
                            .h(px(20.))
                            .mx(theme::rem(0.6))
                            .bg(rgb_hex(theme::BORDER_SUBTLE)),
                    )
                    .child(toolbar_group().child(screen.export_menu.clone()))
                    // Gap before the Home button.
                    .child(div().flex_none().w(theme::rem(1.1)))
                    .child(
                        AppButton::new("header-home", ButtonLook::Toolbar)
                            .icon(IconName::Home)
                            .label("Home")
                            .tooltip("Back to the timelines")
                            .on_click(|_, window, cx| file_ops::go_home(window, cx)),
                    ),
            )
            .into_any_element()
    }
}

impl Render for AppRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("AppRoot");
        let (loaded, has_timeline, wizard_open, flags, modal_kind, notice_open, saved_label, name) = {
            let s = self.state.read(cx);
            (
                s.loaded(),
                s.has_timeline(),
                s.wizard_open(),
                MenuFlags::read(s),
                s.modal(),
                s.update_notice().is_open,
                s.saved_label(),
                s.timeline().map(|t| t.metadata.name.clone()),
            )
        };
        let upgrade_notice = self
            .state
            .read(cx)
            .upgrade_notice()
            .filter(|_| has_timeline)
            .map(<[String]>::to_vec);
        if !loaded {
            return ui::app_root()
                .items_center()
                .justify_center()
                .text_size(theme::rem(0.9))
                .text_color(rgb_hex(theme::TEXT_MUTED))
                .child("Loading timeline…")
                .into_any_element();
        }

        if flags != self.menu_flags {
            self.menu_flags = flags;
            self.menu_bar
                .update(cx, |bar, cx| bar.set_menus(build_menus(flags), cx));
        }

        // Create / drop the screens as a timeline opens and closes.
        if has_timeline {
            self.home = None;
            self.wizard = None;
            if self.editor.is_none() {
                self.editor = Some(self.new_editor_screen(window, cx));
            }
        } else {
            self.editor = None;
            if wizard_open {
                self.home = None;
                if self.wizard.is_none() {
                    self.wizard = Some(cx.new(|cx| SetupWizard::new(window, cx)));
                }
            } else {
                self.wizard = None;
                if self.home.is_none() {
                    self.home = Some(cx.new(|cx| HomeScreen::new(window, cx)));
                }
            }
        }

        // Modal host.
        let wanted = modal_kind.filter(|k| Self::modal_allowed(*k, has_timeline));
        match (wanted, &self.modal) {
            (None, _) => self.modal = None,
            (Some(k), Some((current, _))) if *current == k => {}
            (Some(k), _) => self.modal = Some((k, Self::build_modal(k, window, cx))),
        }
        match (notice_open, &self.update_notice) {
            (false, _) => self.update_notice = None,
            (true, Some(_)) => {}
            (true, None) => {
                self.update_notice = Some(cx.new(|cx| UpdateNoticeModal::new(window, cx)).into());
            }
        }

        let file_dialog = self.state.read(cx).file_dialog().cloned();
        match (file_dialog, &self.file_dialog) {
            (None, _) => self.file_dialog = None,
            (Some((spec, reply)), None) => {
                if let Some(reply) = reply.borrow_mut().take() {
                    let modal = cx.new(|cx| FileDialogModal::new(spec, reply, window, cx));
                    let sub = cx.subscribe(&modal, |this, _, _: &FileDialogEvent, cx| {
                        this.file_dialog = None;
                        this.state.update(cx, |s, cx| s.set_file_dialog(None, cx));
                    });
                    self.file_dialog = Some((modal, sub));
                }
            }
            (Some(_), Some(_)) => {}
        }

        let body: AnyElement = match (&self.editor, &self.wizard) {
            (Some(screen), _) => {
                if let Some(name) = name {
                    screen.fight_name.update(cx, |field, cx| {
                        if *field.value() != name {
                            field.set_value(name, window, cx);
                        }
                    });
                }
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(self.header(screen, saved_label))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .child(screen.roster.clone())
                            .child(screen.editor.clone()),
                    )
                    .into_any_element()
            }
            (None, Some(wizard)) => wizard.clone().into_any_element(),
            (None, None) => match &self.home {
                Some(home) => home.clone().into_any_element(),
                None => div().into_any_element(),
            },
        };

        ui::perf::frame_timer(
            ui::app_root()
                .overflow_hidden()
                .child(self.menu_bar.clone())
                .child(body)
                .children(upgrade_notice.map(|lines| {
                    let state = self.state.clone();
                    ui::notice::notice("upgrade-notice", &lines, move |_, cx| {
                        state.update(cx, |s, cx| s.set_upgrade_notice(None, cx));
                    })
                }))
                .children(self.modal.as_ref().map(|(_, view)| view.clone()))
                .children(self.update_notice.clone())
                .children(self.file_dialog.as_ref().map(|(modal, _)| modal.clone())),
        )
        .into_any_element()
    }
}
