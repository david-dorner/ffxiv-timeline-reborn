//! The home screen: shown while no timeline is open (and the setup wizard is not).
//!
//! It lists the timelines of the library, newest opened first, and the recent external
//! files below them. A row opens with a click or Enter; the buttons of a library row
//! rename, duplicate, export and delete it, a recent file can be taken off the list.
//! Up and Down move between the rows. The data and the rules live in
//! `AppState` (`state/documents.rs`) and `ffxiv_timeline_core::logic::home_screen`.
//!
//! The open area of a row and its buttons are siblings: a clickable parent would
//! also receive the clicks of its buttons.

use std::path::PathBuf;

use gpui::{
    div, prelude::*, px, AnyElement, Context, ElementId, Entity, FocusHandle, IntoElement,
    KeyDownEvent, Render, ScrollHandle, SharedString, Subscription, Window,
};

use ffxiv_timeline_core::{
    domain::types::JobOrUnset,
    logic::home_screen::{fight_length_label, file_display_name, local_date_label, move_cursor},
    persistence::library::{LibraryEntry, RecentFile},
};

use super::{file_ops, state::AppState, wizard::SetupWizard};
use crate::ui::{
    buttons::{ButtonKind, ButtonSize},
    controls::{AppButton, ButtonLook},
    focus::focus_ring,
    icons::IconName,
    modal::{form_actions, modal_title, Modal, TitleStyle},
    modals::rename_timeline::{RenameEvent, RenameTimelineModal},
    scrollbar::classic_scrollbars,
    shared::JobIcon,
    text::letter_spaced_upper,
    theme::{self, rgb_hex},
};

const PANEL_W: f32 = 860.0;
const ROW_RADIUS: f32 = 6.0;
const JOB_ICON: f32 = 24.0;
const JOB_GAP: f32 = 3.0;
/// Room for the eight roster icons, so the names of all rows line up.
const JOBS_W: f32 = 8.0 * JOB_ICON + 7.0 * JOB_GAP;

type OpenHandler = Box<dyn Fn(&mut Window, &mut gpui::App)>;

/// What the clickable part of a row shows and does.
struct OpenArea {
    index: usize,
    /// `None` for a row that cannot be opened.
    focus: Option<FocusHandle>,
    /// The job icons of a library row.
    lead: Option<AnyElement>,
    name: String,
    detail: String,
    /// The detail line is a warning (a missing file).
    detail_warning: bool,
    on_open: Option<OpenHandler>,
}

enum Dialog {
    Rename {
        modal: Entity<RenameTimelineModal>,
        _closed: Subscription,
    },
    Delete {
        id: String,
        name: String,
    },
}

pub struct HomeScreen {
    state: Entity<AppState>,
    dialog: Option<Dialog>,
    /// The message of the last failed library action.
    error: Option<String>,
    /// The open areas of the rows, top to bottom (rebuilt every render).
    row_focus: Vec<FocusHandle>,
    /// The scroll-area child index of each row.
    row_child: Vec<usize>,
    cursor: Option<usize>,
    /// The row to focus after the next render.
    focus_row: Option<usize>,
    scroll: ScrollHandle,
    _state_sub: Subscription,
}

impl HomeScreen {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::get(cx);
        let sub = cx.observe(&state, |_, _, cx| cx.notify());
        state.update(cx, |s, cx| s.refresh_recent_status(cx));
        Self {
            state,
            dialog: None,
            error: None,
            row_focus: Vec::new(),
            row_child: Vec::new(),
            cursor: None,
            focus_row: Some(0),
            scroll: ScrollHandle::new(),
            _state_sub: sub,
        }
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if self.dialog.take().is_some() {
            self.focus_row = Some(self.cursor.unwrap_or(0));
            cx.notify();
        }
    }

    fn begin_rename(
        &mut self,
        index: usize,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        self.cursor = Some(index);
        let modal = cx.new(|cx| RenameTimelineModal::new(id, name, window, cx));
        let sub = cx.subscribe(&modal, |this, _, _: &RenameEvent, cx| this.close_dialog(cx));
        self.dialog = Some(Dialog::Rename {
            modal,
            _closed: sub,
        });
        cx.notify();
    }

    fn begin_delete(&mut self, index: usize, id: String, name: String, cx: &mut Context<Self>) {
        self.error = None;
        self.cursor = Some(index);
        self.dialog = Some(Dialog::Delete { id, name });
        cx.notify();
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Delete { id, .. }) = &self.dialog else {
            return;
        };
        let id = id.clone();
        match self
            .state
            .update(cx, |s, cx| s.delete_library_timeline(&id, cx))
        {
            Ok(()) => {}
            Err(message) => self.error = Some(message),
        }
        self.close_dialog(cx);
    }

    fn duplicate(&mut self, id: &str, cx: &mut Context<Self>) {
        self.error = self
            .state
            .update(cx, |s, cx| s.duplicate_library_timeline(id, cx))
            .err();
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            return;
        }
        let down = match ev.keystroke.key.as_str() {
            "down" => true,
            "up" => false,
            _ => return,
        };
        let current = self
            .row_focus
            .iter()
            .position(|h| h.is_focused(window))
            .or(self.cursor);
        if let Some(next) = move_cursor(current, self.row_focus.len(), down) {
            self.cursor = Some(next);
            window.focus(&self.row_focus[next], cx);
            if let Some(&child) = self.row_child.get(next) {
                self.scroll.scroll_to_item(child);
            }
            cx.stop_propagation();
        }
    }

    fn focus_of(
        id: impl Into<ElementId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        window
            .use_keyed_state((id.into(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone()
    }

    /// The clickable part of a row: `lead` (job icons) and the name with its detail line.
    /// `on_open` is `None` for a row that cannot be opened.
    fn open_area(row: OpenArea, window: &Window) -> AnyElement {
        let OpenArea {
            index,
            focus,
            lead,
            name,
            detail,
            detail_warning,
            on_open,
        } = row;
        let enabled = on_open.is_some();
        let (name_color, detail_color) = if enabled {
            (theme::TEXT, theme::TEXT_MUTED)
        } else {
            (theme::TEXT_DISABLED_ROW, theme::TEXT_DISABLED_ROW)
        };
        let detail_color = if detail_warning {
            theme::DANGER_TEXT
        } else {
            detail_color
        };
        let focused = focus.as_ref().is_some_and(|f| f.is_focused(window));
        let focus_visible = focused && window.last_input_was_keyboard();
        let body = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(theme::rem(0.9))
            .px(theme::rem(0.75))
            .py(theme::rem(0.6))
            .rounded(px(ROW_RADIUS))
            .when_some(lead, |d, lead| d.child(lead))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(theme::rem(0.15))
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::rem(0.95))
                            .line_height(theme::line_height(0.0, 0.95))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb_hex(name_color))
                            .child(SharedString::from(name)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::rem(0.78))
                            .line_height(theme::line_height(0.0, 0.78))
                            .text_color(rgb_hex(detail_color))
                            .child(SharedString::from(detail)),
                    ),
            )
            .when(focus_visible, |d| d.child(focus_ring(ROW_RADIUS)));
        match (on_open, focus) {
            (Some(on_open), Some(focus)) => body
                .id(("home-open", index))
                .track_focus(&focus.tab_stop(true))
                .cursor_pointer()
                .when(focused, |d| d.bg(rgb_hex(theme::BG_ROW_HOVER)))
                .hover(|s| s.bg(rgb_hex(theme::BG_ROW_HOVER)))
                .on_click(move |_, window, cx| on_open(window, cx))
                .into_any_element(),
            _ => body.into_any_element(),
        }
    }

    fn row_frame(content: impl IntoElement) -> gpui::Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::rem(0.5))
            .pr(theme::rem(0.5))
            .rounded(px(ROW_RADIUS))
            .border_1()
            .border_color(rgb_hex(theme::BORDER))
            .bg(rgb_hex(theme::BG_APP))
            .child(content)
    }

    fn jobs_column(index: usize, entry: &LibraryEntry) -> AnyElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(JOB_GAP))
            .w(px(JOBS_W))
            .children(entry.jobs.iter().enumerate().map(|(j, job)| {
                JobIcon::new(("home-job", index * 8 + j), JobOrUnset::Job(*job)).size(px(JOB_ICON))
            }))
            .into_any_element()
    }

    fn library_row(
        &self,
        index: usize,
        entry: &LibraryEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, FocusHandle) {
        let focus = Self::focus_of(("home-open", index), window, cx);
        let detail = format!(
            "{} \u{00b7} opened {}",
            fight_length_label(entry.fight_duration_sec),
            local_date_label(&entry.last_opened_at)
        );
        let open_id = entry.id.clone();
        let area = Self::open_area(
            OpenArea {
                index,
                focus: Some(focus.clone()),
                lead: Some(Self::jobs_column(index, entry)),
                name: entry.name.clone(),
                detail,
                detail_warning: false,
                on_open: Some(Box::new(move |window, cx| {
                    file_ops::open_library_entry(open_id.clone(), window, cx)
                })),
            },
            window,
        );
        let (rename_id, rename_name) = (entry.id.clone(), entry.name.clone());
        let duplicate_id = entry.id.clone();
        let (export_id, export_name) = (entry.id.clone(), entry.name.clone());
        let (delete_id, delete_name) = (entry.id.clone(), entry.name.clone());
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::rem(0.35))
            .child(
                AppButton::new(("home-rename", index), ButtonLook::Toolbar)
                    .label("Rename")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.begin_rename(index, rename_id.clone(), rename_name.clone(), window, cx)
                    })),
            )
            .child(
                AppButton::new(("home-duplicate", index), ButtonLook::Toolbar)
                    .label("Duplicate")
                    .on_click(cx.listener(move |this, _, _, cx| this.duplicate(&duplicate_id, cx))),
            )
            .child(
                AppButton::new(("home-export", index), ButtonLook::Toolbar)
                    .label("Export")
                    .tooltip("Save a copy as a file")
                    .on_click(move |_, window, cx| {
                        file_ops::export_library_entry(
                            export_id.clone(),
                            export_name.clone(),
                            window,
                            cx,
                        )
                    }),
            )
            .child(
                AppButton::new(("home-delete", index), ButtonLook::ToolbarDanger)
                    .label("Delete")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.begin_delete(index, delete_id.clone(), delete_name.clone(), cx)
                    })),
            );
        (
            Self::row_frame(area).child(actions).into_any_element(),
            focus,
        )
    }

    /// A recent file: opens unless its file is gone; Remove drops it from the list.
    fn recent_row(
        &self,
        index: usize,
        slot: usize,
        recent: &RecentFile,
        missing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<FocusHandle>) {
        let focus = (!missing).then(|| Self::focus_of(("home-open", index), window, cx));
        let when = local_date_label(&recent.last_opened_at);
        let (detail, warning) = if missing {
            (format!("{} \u{00b7} file not found", recent.path), true)
        } else {
            (format!("{} \u{00b7} opened {when}", recent.path), false)
        };
        let path = PathBuf::from(&recent.path);
        let on_open: Option<OpenHandler> = (!missing).then(|| {
            Box::new(move |window: &mut Window, cx: &mut gpui::App| {
                file_ops::open_recent_file(path.clone(), window, cx)
            }) as OpenHandler
        });
        let area = Self::open_area(
            OpenArea {
                index,
                focus: focus.clone(),
                lead: None,
                name: non_empty(&recent.name, &recent.path),
                detail,
                detail_warning: warning,
                on_open,
            },
            window,
        );
        let remove_path = recent.path.clone();
        let remove = AppButton::new(("home-remove-recent", slot), ButtonLook::Toolbar)
            .label("Remove")
            .tooltip("Take this file off the list (the file itself is kept)")
            .on_click(cx.listener(move |this, _, _, cx| {
                let path = remove_path.clone();
                this.state
                    .update(cx, |s, cx| s.remove_recent_file(&path, cx));
            }));
        (
            Self::row_frame(area).child(remove).into_any_element(),
            focus,
        )
    }

    fn section_label(window: &Window, text: &str) -> AnyElement {
        div()
            .flex_none()
            .mt(theme::rem(0.5))
            .text_size(theme::rem(0.75))
            .line_height(theme::line_height(0.0, 0.75))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb_hex(theme::TEXT_MUTED))
            .child(letter_spaced_upper(
                window,
                text,
                0.05,
                0.75,
                gpui::FontWeight::SEMIBOLD,
            ))
            .into_any_element()
    }

    fn empty_state() -> AnyElement {
        let text = |size: f32| {
            div()
                .text_size(theme::rem(size))
                .line_height(theme::line_height(0.0, size))
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(theme::rem(0.4))
            .py(theme::rem(2.5))
            .rounded(px(ROW_RADIUS))
            .border_1()
            .border_dashed()
            .border_color(rgb_hex(theme::BORDER))
            .child(
                text(1.0)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb_hex(theme::TEXT_LABEL))
                    .child("No timelines yet"),
            )
            .child(text(0.85).text_color(rgb_hex(theme::TEXT_MUTED)).child(
                "Create one with New Timeline, or open a timeline file with Open File\u{2026}",
            ))
            .into_any_element()
    }

    fn delete_dialog(&self, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let home = cx.entity();
        let close = {
            let home = home.clone();
            move |_: &mut Window, cx: &mut gpui::App| {
                home.update(cx, |this, cx| this.close_dialog(cx))
            }
        };
        let text = |size: f32| {
            div()
                .flex_none()
                .text_size(theme::rem(size))
                .line_height(theme::line_height(0.0, size))
                .text_color(rgb_hex(theme::TEXT_TOGGLE))
        };
        Modal::new("home-delete-dialog", 420.0)
            .title("Delete Timeline")
            .gap_rem(0.6)
            .on_close(close.clone())
            .child(text(0.85).child(SharedString::from(format!("Delete \"{name}\"?"))))
            .child(
                text(0.85)
                    .italic()
                    .child("It is removed from the library for good. This can't be undone."),
            )
            .child(form_actions([
                AppButton::new(
                    "home-delete-cancel",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Cancel")
                .on_click(move |_, window, cx| close(window, cx))
                .into_any_element(),
                AppButton::new(
                    "home-delete-confirm",
                    ButtonLook::Kind(ButtonKind::DangerConfirm),
                )
                .label("Delete")
                .on_click(cx.listener(|this, _, _, cx| this.confirm_delete(cx)))
                .into_any_element(),
            ]))
            .into_any_element()
    }
}

/// `text`, or `fallback` when it is blank.
fn non_empty(text: &str, fallback: &str) -> String {
    if text.trim().is_empty() {
        file_display_name(fallback)
    } else {
        text.to_string()
    }
}

impl Render for HomeScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (entries, recents, notices) = {
            let s = self.state.read(cx);
            let library = s.library();
            let entries: Vec<LibraryEntry> = library.by_recency().into_iter().cloned().collect();
            let recents: Vec<(RecentFile, bool)> = library
                .recent_files
                .iter()
                .map(|r| (r.clone(), s.recent_missing(&r.path)))
                .collect();
            (entries, recents, s.library_notices().to_vec())
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        let mut handles: Vec<FocusHandle> = Vec::new();
        let mut row_child: Vec<usize> = Vec::new();
        if entries.is_empty() {
            rows.push(Self::empty_state());
        }
        for (i, entry) in entries.iter().enumerate() {
            let (row, focus) = self.library_row(i, entry, window, cx);
            row_child.push(rows.len());
            handles.push(focus);
            rows.push(row);
        }
        if !recents.is_empty() {
            rows.push(Self::section_label(window, "Recent files"));
            for (slot, (recent, missing)) in recents.iter().enumerate() {
                let index = entries.len() + slot;
                let (row, focus) = self.recent_row(index, slot, recent, *missing, window, cx);
                if let Some(focus) = focus {
                    row_child.push(rows.len());
                    handles.push(focus);
                }
                rows.push(row);
            }
        }
        self.row_focus = handles;
        self.row_child = row_child;

        if let Some(i) = self.focus_row.take() {
            if let Some(handle) = self
                .row_focus
                .get(i.min(self.row_focus.len().saturating_sub(1)))
            {
                let handle = handle.clone();
                window.defer(cx, move |window, cx| window.focus(&handle, cx));
            }
        }

        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(theme::rem(1.0))
            .child(modal_title(window, "Timelines", TitleStyle::Plain(1.5)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::rem(1.0))
                    .child(
                        AppButton::new("home-open-file", ButtonLook::Toolbar)
                            .icon(IconName::Open)
                            .label("Open")
                            .tooltip("Open File\u{2026}")
                            .on_click(|_, window, cx| file_ops::open_timeline(window, cx)),
                    )
                    .child(
                        AppButton::new("home-new", ButtonLook::Kind(ButtonKind::WizardCreate))
                            .label("New Timeline")
                            .width(220.0)
                            .on_click(|_, window, cx| file_ops::new_timeline(window, cx)),
                    ),
            );

        let overflowing = f32::from(self.scroll.max_offset().y).abs() > 0.5;
        let list = div()
            .relative()
            .flex()
            .flex_col()
            .flex_shrink(1.0)
            .min_h_0()
            .child(
                div()
                    .id("home-list")
                    .flex()
                    .flex_col()
                    .flex_shrink(1.0)
                    .min_h_0()
                    .gap(theme::rem(0.4))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(overflowing, |d| d.pr(px(theme::SCROLLBAR_WIDTH)))
                    .children(rows),
            )
            .when(overflowing, |d| {
                d.child(classic_scrollbars("home-list", &self.scroll, true, false))
            });

        let dialog = match &self.dialog {
            Some(Dialog::Rename { modal, .. }) => Some(modal.clone().into_any_element()),
            Some(Dialog::Delete { name, .. }) => Some(self.delete_dialog(name, cx)),
            None => None,
        };

        div()
            .id("home")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_key_down(cx.listener(|this, ev, window, cx| this.on_key(ev, window, cx)))
            .child(
                Modal::new("home-panel", PANEL_W)
                    .closable(false)
                    .padding_rem(2.0, 1.5)
                    .gap_rem(1.0)
                    .max_height_fraction_clipped(0.9)
                    .child(head)
                    .children(
                        notices
                            .into_iter()
                            .chain(self.error.clone())
                            .map(SetupWizard::error_box),
                    )
                    .child(list),
            )
            .children(dialog)
    }
}
