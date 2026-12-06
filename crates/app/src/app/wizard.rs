//! The "New Timeline" dialog shown while no timeline is loaded.
//!
//! Fight name, a job tile grid, the Add tile and the 8-slot roster preview. Create runs
//! `AppState::create_timeline` (new timeline, one `set_slot_job` per slot, stored in the
//! library at once); "Open File..." shows the Open dialog; Back and Escape return to the
//! home screen. The roster rules live in `ffxiv_timeline_core::logic::wizard_roster`.
//!
//! The name field is required: an empty submit focuses it and shows a "Please fill out
//! this field." bubble, which goes away on the next input, on blur and after five
//! seconds.

use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, ElementId, Entity, FocusHandle,
    IntoElement, KeyDownEvent, Render, SharedString, Subscription, Window,
};
use gpui_component::{input::InputEvent, tooltip::Tooltip};

use ffxiv_timeline_core::{
    domain::{
        job_hp::JobHpDefaults,
        types::{Job, JobOrUnset, MAX_NAME_LEN},
    },
    logic::wizard_roster::{
        add_to_roster, empty_roster, filled_count, remove_from_roster, toggle_selected,
        PreviewRoster, ROSTER_SIZE,
    },
    persistence::import_error_message::{storage_error_message, ExpectedKind},
};

use super::{file_ops, state::AppState};
use crate::ui::{
    anim,
    buttons::{ButtonKind, ButtonSize},
    controls::{AppButton, ButtonLook},
    fields::{DraftEvent, FieldLook, TextField},
    icons::{icon, IconName},
    modal::{modal_title, Modal, TitleStyle},
    panels::job_picker::{job_picker_groups, JobTile},
    shared::{job_color, JobIcon},
    text::letter_spaced_upper,
    theme::{self, rgb_hex},
    validation::validation_bubble,
};

/// Width of the roster preview column and of the buttons above and below it.
const ROSTER_W: f32 = 220.0;
const DEFAULT_NAME: &str = "Untitled Timeline";

pub struct SetupWizard {
    state: Entity<AppState>,
    name: Entity<TextField>,
    selected: Vec<Job>,
    roster: PreviewRoster,
    import_error: Option<String>,
    /// The validation bubble under the name field; the counter tells a stale timer apart.
    name_bubble: Option<u64>,
    bubble_epoch: u64,
    _subs: Vec<Subscription>,
}

/// How long the validation bubble stays visible.
const BUBBLE_SECONDS: u64 = 5;

impl SetupWizard {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::get(cx);
        let name = cx.new(|cx| {
            TextField::new_text(DEFAULT_NAME, FieldLook::Wizard, window, cx)
                .ignore_escape()
                .max_length(MAX_NAME_LEN, cx)
        });
        let input = name.read(cx).input().clone();
        let subs =
            vec![
                cx.observe(&state, |_, _, cx| cx.notify()),
                // The wizard keeps whatever was typed after a blur (the draft field reverts
                // until its owner accepts the commit).
                cx.subscribe_in(
                    &name,
                    window,
                    |this, field, event: &DraftEvent<String>, window, cx| {
                        if let DraftEvent::Commit(value) = event {
                            let value = value.clone();
                            field.update(cx, |f, cx| f.set_value(value, window, cx));
                            cx.notify();
                            let _ = this;
                        }
                    },
                ),
                // Enter in the name field submits the form; typing or leaving the field
                // dismisses the validation bubble.
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::PressEnter { .. } => this.submit(window, cx),
                        InputEvent::Change | InputEvent::Blur => this.hide_bubble(cx),
                        _ => {}
                    }
                }),
            ];
        Self {
            state,
            name,
            selected: Vec::new(),
            roster: empty_roster(),
            import_error: None,
            name_bubble: None,
            bubble_epoch: 0,
            _subs: subs,
        }
    }

    fn remaining(&self) -> usize {
        ROSTER_SIZE - filled_count(&self.roster)
    }

    fn add_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_empty() || self.remaining() == 0 {
            return;
        }
        add_to_roster(&mut self.roster, &self.selected);
        self.selected.clear();
        cx.notify();
    }

    /// Creates the timeline from the trimmed name (blank falls back to "Untitled Timeline") and the roster.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.name.read(cx).input().clone();
        let raw = input.read(cx).value().to_string();
        if raw.is_empty() {
            // An empty name refuses the submit: focus the field and show the validation
            // bubble.
            input.update(cx, |s, cx| s.focus(window, cx));
            self.bubble_epoch += 1;
            let epoch = self.bubble_epoch;
            self.name_bubble = Some(epoch);
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(BUBBLE_SECONDS))
                    .await;
                this.update(cx, |this, cx| {
                    if this.name_bubble == Some(epoch) {
                        this.hide_bubble(cx);
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        let trimmed = raw.trim();
        let name = if trimmed.is_empty() {
            DEFAULT_NAME
        } else {
            trimmed
        };
        let roster = self.roster;
        self.state
            .update(cx, |s, cx| s.create_timeline(name, &roster, cx));
    }

    fn hide_bubble(&mut self, cx: &mut Context<Self>) {
        if self.name_bubble.take().is_some() {
            cx.notify();
        }
    }

    /// Shows the Open dialog; errors show in the wizard.
    fn open_timeline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.import_error = None;
        cx.notify();
        let task = file_ops::pick_and_read_timeline(window, JobHpDefaults::new(), cx);
        let state = self.state.clone();
        cx.spawn(async move |this, cx| match task.await {
            Ok(Some((path, timeline))) => {
                state.update(cx, |s, cx| s.open_external_document(path, timeline, cx));
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("Open File failed: {e}");
                let text = storage_error_message(&e, ExpectedKind::Timeline);
                this.update(cx, |this, cx| {
                    this.import_error = Some(text);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn error_box(text: String) -> AnyElement {
        div()
            .flex_none()
            .mb(theme::rem(0.75))
            .px(theme::rem(0.75))
            .py(theme::rem(0.5))
            .rounded(px(theme::RADIUS_MD))
            .border_1()
            .border_color(rgb_hex(theme::DANGER_ERROR_BORDER))
            .bg(rgb_hex(theme::DANGER_BG))
            .text_color(rgb_hex(theme::DANGER_ERROR_TEXT))
            .text_size(theme::rem(0.85))
            .line_height(theme::line_height(0.0, 0.85))
            .child(SharedString::from(text))
            .into_any_element()
    }

    fn job_picker(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let selection_full = self.selected.len() >= self.remaining();
        let selected = self.selected.clone();
        job_picker_groups(window, |job| {
            let is_selected = selected.contains(&job);
            JobTile::new(("wizard-tile", job as usize), job, 32.0)
                .selected(is_selected)
                .disabled(!is_selected && selection_full)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let remaining = this.remaining();
                    toggle_selected(&mut this.selected, job, remaining);
                    cx.notify();
                }))
        })
        .into_any_element()
    }

    fn add_column(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.selected.len();
        let disabled = count == 0 || self.remaining() == 0;
        let label = if count == 0 {
            "Add".to_string()
        } else {
            format!("Add {count}")
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .self_center()
            .items_center()
            .gap(theme::rem(0.7))
            .child(
                AppButton::new("wizard-add", ButtonLook::AddTile)
                    .disabled(disabled)
                    .child(icon(
                        IconName::ArrowRight,
                        px(44.),
                        rgb_hex(theme::ADD_TILE_TEXT),
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.add_selected(cx))),
            )
            .child(
                div()
                    .text_size(theme::rem(0.9))
                    .line_height(theme::line_height(0.0, 0.9))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb_hex(theme::TEXT_WIZARD_ADD))
                    .whitespace_nowrap()
                    .child(label),
            )
            .into_any_element()
    }

    fn empty_slot(i: usize) -> AnyElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::rem(0.5))
            .h(theme::rem(3.5))
            .px(theme::rem(0.4))
            .py(theme::rem(0.3))
            .rounded(px(theme::RADIUS_MD))
            .border_1()
            .border_dashed()
            .border_color(rgb_hex(theme::BORDER))
            .text_color(rgb_hex(theme::TEXT_FAINT))
            .text_size(theme::rem(0.8))
            .line_height(theme::line_height(0.0, 0.8))
            .child(JobIcon::new(("wizard-empty", i), JobOrUnset::Unset).size(px(28.)))
            .child(format!("Slot {}", i + 1))
            .into_any_element()
    }

    fn filled_slot(
        &self,
        i: usize,
        job: Job,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id: ElementId = ("wizard-slot", i).into();
        let hover = window.use_keyed_state((id.clone(), "hover"), cx, |_, _| false);
        let focus: FocusHandle = window
            .use_keyed_state((id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let hovered = *hover.read(cx);
        let focus_visible = focus.is_focused(window) && window.last_input_was_keyboard();
        let hint = anim::remove_hint_opacity(id.clone(), hovered || focus_visible, window, cx);
        let title: SharedString = format!("Remove {} from slot {}", job.as_str(), i + 1).into();
        let jobv = JobOrUnset::Job(job);
        div()
            .id(id.clone())
            .track_focus(&focus.tab_stop(true))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w_full()
            .h(theme::rem(3.5))
            .px(theme::rem(0.4))
            .py(theme::rem(0.3))
            .rounded(px(theme::RADIUS_MD))
            .border_1()
            .border_color(gpui::Hsla::transparent_black())
            .bg(job_color(jobv))
            .text_color(rgb_hex(theme::TEXT_STRONG))
            .text_size(theme::rem(0.8))
            .line_height(theme::line_height(0.0, 0.8))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .cursor_pointer()
            .on_hover(move |h, _, cx| {
                hover.update(cx, |v, cx| {
                    if *v != *h {
                        *v = *h;
                        cx.notify();
                    }
                })
            })
            .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                remove_from_roster(&mut this.roster, i);
                cx.notify();
            }))
            .child(
                // The icon hangs off the left edge of the label so only the text is
                // centred.
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .absolute()
                            .right(relative(1.0))
                            .mr(theme::rem(0.5))
                            .flex()
                            .items_center()
                            .child(JobIcon::new((id.clone(), "icon"), jobv).size(px(28.))),
                    )
                    .child(SharedString::from(job.as_str())),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(theme::rem(0.4))
                    .flex()
                    .items_center()
                    .opacity(hint)
                    .text_size(theme::fs_base())
                    .line_height(theme::line_height(0.0, 1.0))
                    .child("\u{00d7}"),
            )
            .into_any_element()
    }

    fn roster_preview(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let filled = filled_count(&self.roster);
        let mut list = div().flex().flex_col().gap(theme::rem(0.3));
        for (i, slot) in self.roster.iter().enumerate() {
            list = list.child(match slot {
                JobOrUnset::Unset => Self::empty_slot(i),
                JobOrUnset::Job(job) => self.filled_slot(i, *job, window, cx),
            });
        }
        let caps = |window: &Window, text: String| {
            letter_spaced_upper(window, text, 0.05, 0.75, gpui::FontWeight::SEMIBOLD)
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(ROSTER_W))
            .gap(theme::rem(0.4))
            .px(theme::rem(0.7))
            .py(theme::rem(0.6))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb_hex(theme::BORDER))
            .bg(rgb_hex(theme::BG_APP))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .text_size(theme::rem(0.75))
                    .line_height(theme::line_height(0.0, 0.75))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb_hex(theme::TEXT_MUTED))
                    .child(caps(window, "Roster".to_string()))
                    .child(
                        div()
                            .text_color(rgb_hex(theme::TEXT_LABEL))
                            .child(caps(window, format!("{filled}/{ROSTER_SIZE}"))),
                    ),
            )
            .child(list)
            .into_any_element()
    }
}

impl Render for SetupWizard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(theme::rem(1.0))
            .child(modal_title(window, "New Timeline", TitleStyle::Plain(1.5)))
            .child(
                AppButton::new(
                    "wizard-open",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Open File\u{2026}")
                .width(ROSTER_W)
                .on_click(cx.listener(|this, _, window, cx| this.open_timeline(window, cx))),
            );
        let hint = div()
            .flex_none()
            .text_size(theme::rem(0.9))
            .line_height(theme::line_height(0.0, 0.9))
            .text_color(rgb_hex(theme::TEXT_MUTED))
            .child(
                "Add jobs to the roster, or click a roster tile to remove it. \
                 Unfilled slots stay \"unset\" and can be set later.",
            );
        let field = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(theme::rem(0.25))
            .child(
                div()
                    .line_height(theme::line_height(0.0, 1.0))
                    .child("Fight name"),
            )
            .child(
                div()
                    .relative()
                    .child(self.name.clone())
                    .when(self.name_bubble.is_some(), |d| {
                        d.child(validation_bubble("Please fill out this field."))
                    }),
            );
        let columns = div()
            .flex()
            .flex_none()
            .items_start()
            .gap(theme::rem(1.25))
            .child(self.job_picker(window, cx))
            .child(self.add_column(cx))
            .child(self.roster_preview(window, cx));
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .mt(theme::rem(0.2))
            .pt(theme::rem(1.0))
            .border_t_1()
            .border_color(rgb_hex(theme::BORDER_WIZARD_RULE))
            .child(
                AppButton::new("wizard-back", ButtonLook::Kind(ButtonKind::LinkButton))
                    .label("Back")
                    .tooltip("Back to the timelines (Esc)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.update(cx, |s, cx| s.leave_wizard(cx))
                    })),
            )
            .child(
                AppButton::new("wizard-create", ButtonLook::Kind(ButtonKind::WizardCreate))
                    .label("Create timeline")
                    .width(ROSTER_W)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
            );

        // Escape goes back to the home screen; the backdrop ignores presses, so a stray
        // click never drops what was typed.
        div()
            .id("wizard-keys")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.state.update(cx, |s, cx| s.leave_wizard(cx));
                    cx.stop_propagation();
                }
            }))
            .child(
                Modal::new("wizard", 760.0)
                    .closable(false)
                    .padding_rem(2.0, 1.5)
                    .gap_rem(1.0)
                    .child(head)
                    .children(self.import_error.clone().map(Self::error_box))
                    .child(hint)
                    .child(field)
                    .child(columns)
                    .child(actions),
            )
    }
}
