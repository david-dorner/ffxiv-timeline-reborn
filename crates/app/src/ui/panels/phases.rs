//! The phases list in the left sidebar.
//!
//! Entry: `cx.new(|cx| PhasesPanel::new(window, cx))` (the left sidebar, top).
//!
//! Empty until the user adds a phase (header + "+ Add Phase" only); from two phases on one
//! row per phase: pill, name, start time, delete. Pure rules (pill text, delete title /
//! enablement, name commit) live in `logic::phases_panel`.

use std::collections::HashMap;

use gpui::{
    div, prelude::*, px, Context, Entity, FontWeight, IntoElement, Render, Subscription, Window,
};

use ffxiv_timeline_core::{
    domain::{
        phases::{phase_labels, PhaseLabel},
        types::{Phase, PhaseKind, MAX_NAME_LEN},
    },
    logic::phases_panel::{delete_enabled, delete_title, name_commit, pill_text},
};

use crate::{
    app::state::{AppState, ModalKind},
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{delete_glyph, AppButton, ButtonLook},
        fields::{DraftEvent, FieldLook, TextField, TimecodeField},
        shared::observe_state,
        text::{letter_spaced, letter_spaced_upper},
        theme::{self, rgb_hex},
    },
};

/// The editable fields of one phase row.
struct PhaseFields {
    name: Entity<TextField>,
    start: Entity<TimecodeField>,
    _subs: Vec<Subscription>,
}

pub struct PhasesPanel {
    state: Entity<AppState>,
    /// By phase id: a row keeps its draft across re-renders.
    rows: HashMap<String, PhaseFields>,
    _state_sub: Subscription,
}

impl PhasesPanel {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        Self {
            state,
            rows: HashMap::new(),
            _state_sub: sub,
        }
    }

    /// Renames the phase when the committed draft differs from the current name.
    fn commit_name(&mut self, phase_id: &str, draft: &str, cx: &mut Context<Self>) {
        let current = self.state.read(cx).timeline().and_then(|t| {
            t.phases
                .iter()
                .find(|p| p.id == phase_id)
                .map(|p| p.name.clone())
        });
        let Some(current) = current else {
            return;
        };
        if let Some(name) = name_commit(draft, &current) {
            self.state.update(cx, |s, cx| {
                s.edit(cx, |store, _| store.rename_phase(phase_id, &name));
            });
        }
    }

    /// Sets the phase start time; on a rejected start the field paints red and reverts.
    fn commit_start(
        &mut self,
        phase_id: &str,
        start: f64,
        field: &Entity<TimecodeField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| store.set_phase_start_time(phase_id, start))
        });
        if result.is_err() {
            field.update(cx, |f, cx| f.reject(window, cx));
        }
    }

    fn fields_for(
        &mut self,
        phase: &Phase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<TextField>, Entity<TimecodeField>) {
        if !self.rows.contains_key(&phase.id) {
            let name = cx.new(|cx| {
                TextField::new_text(phase.name.clone(), FieldLook::PhaseName, window, cx)
                    .max_length(MAX_NAME_LEN, cx)
            });
            let start = cx.new(|cx| {
                TimecodeField::new_timecode(phase.start_time, FieldLook::PhaseStart, window, cx)
            });
            let id = phase.id.clone();
            let name_sub = cx.subscribe_in(&name, window, {
                let id = id.clone();
                move |this, _, ev: &DraftEvent<String>, _, cx| {
                    if let DraftEvent::Commit(draft) = ev {
                        this.commit_name(&id, draft, cx);
                    }
                }
            });
            let start_sub = cx.subscribe_in(&start, window, {
                move |this, field, ev: &DraftEvent<f64>, window, cx| {
                    if let DraftEvent::Commit(parsed) = ev {
                        this.commit_start(&id, *parsed, field, window, cx);
                    }
                }
            });
            self.rows.insert(
                phase.id.clone(),
                PhaseFields {
                    name,
                    start,
                    _subs: vec![name_sub, start_sub],
                },
            );
        }
        let fields = &self.rows[&phase.id];
        (fields.name.clone(), fields.start.clone())
    }
}

/// Panel title row.
fn header(window: &Window) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .pb(theme::rem(0.5))
        .border_b_1()
        .border_color(rgb_hex(theme::BORDER_PANEL_RULE))
        .child(
            div()
                .text_size(theme::rem(0.85))
                .line_height(theme::line_height(0.0, 0.85))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb_hex(theme::TEXT_LABEL))
                .child(letter_spaced_upper(
                    window,
                    "Phases",
                    0.04,
                    0.85,
                    FontWeight::BOLD,
                )),
        )
}

/// The `P2` / `I1` pill of a phase row.
fn pill(window: &Window, label: &PhaseLabel) -> impl IntoElement {
    div()
        .flex_none()
        .px(theme::rem(0.35))
        .py(theme::rem(0.15))
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(rgb_hex(theme::SELECTION_BORDER))
        .bg(rgb_hex(theme::BG_SELECTED))
        .text_color(rgb_hex(theme::TEXT_LINK))
        .text_size(theme::rem(0.7))
        .line_height(theme::line_height(0.0, 0.7))
        .font_weight(FontWeight::BOLD)
        .child(letter_spaced(
            window,
            pill_text(label),
            0.04,
            0.7,
            FontWeight::BOLD,
        ))
}

impl Render for PhasesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("PhasesPanel");
        let phases: Vec<Phase> = self
            .state
            .read(cx)
            .timeline()
            .map(|t| t.phases.clone())
            .unwrap_or_default();
        self.rows.retain(|id, _| phases.iter().any(|p| &p.id == id));
        let labels = phase_labels(&phases);

        let state = self.state.clone();
        let add = AppButton::new("add-phase-toggle", ButtonLook::Kind(ButtonKind::DashedAdd))
            .label("+ Add Phase")
            .on_click(move |_, _, cx| {
                state.update(cx, |s, cx| s.open_modal(ModalKind::AddPhase, cx));
            });

        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(theme::rem(0.5))
            .mb(theme::rem(1.0))
            .child(header(window));

        if !phases.is_empty() {
            let mut list = div().flex().flex_col().gap(theme::rem(0.3));
            for (idx, phase) in phases.iter().enumerate() {
                let is_first = idx == 0;
                let (name, start) = self.fields_for(phase, window, cx);
                // Follow the document when the name or start time changed elsewhere.
                if name.read(cx).value() != &phase.name {
                    let value = phase.name.clone();
                    name.update(cx, |f, cx| f.set_value(value, window, cx));
                }
                if *start.read(cx).value() != phase.start_time {
                    let value = phase.start_time;
                    start.update(cx, |f, cx| f.set_value(value, window, cx));
                }
                start.update(cx, |f, cx| f.set_read_only(is_first, cx));

                let state = self.state.clone();
                let phase_id = phase.id.clone();
                let delete = delete_glyph(("phase-row-delete", idx))
                    .tooltip(delete_title(is_first))
                    .disabled(!delete_enabled(is_first))
                    .on_click(move |_, _, cx| {
                        state.update(cx, |s, cx| {
                            s.edit(cx, |store, _| store.delete_phase(&phase_id));
                        });
                    });

                let kind_switch = (!is_first).then(|| {
                    let state = self.state.clone();
                    let phase_id = phase.id.clone();
                    let is_intermission = phase.kind == PhaseKind::Intermission;
                    // The label is the action: "P" switches an intermission back.
                    AppButton::new(
                        ("phase-row-kind", idx),
                        ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Compact)),
                    )
                    .label(if is_intermission { "P" } else { "I" })
                    .tooltip(if is_intermission {
                        "Intermission (click to make it a phase)"
                    } else {
                        "Phase (click to make it an intermission)"
                    })
                    .on_click(move |_, _, cx| {
                        let kind = if is_intermission {
                            PhaseKind::Phase
                        } else {
                            PhaseKind::Intermission
                        };
                        state.update(cx, |s, cx| {
                            // The first row has no switch, so the store cannot refuse.
                            let _ = s.edit(cx, |store, _| store.set_phase_kind(&phase_id, kind));
                        });
                    })
                });

                // [pill] [name] [Starts at time] [I/P] [x]: the toggle and delete stay on the
                // first line at the right; only "Starts at" wraps below the name when narrow.
                list = list.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(theme::rem(0.4))
                        .px(theme::rem(0.4))
                        .py(theme::rem(0.3))
                        .bg(rgb_hex(theme::BG_PHASE_ROW))
                        .border_1()
                        .border_color(rgb_hex(theme::BORDER_PANEL_RULE))
                        .rounded(px(theme::RADIUS_SM))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_x(theme::rem(0.4))
                                .gap_y(theme::rem(0.25))
                                .child(
                                    div()
                                        .flex()
                                        .flex_1()
                                        .min_w(theme::rem(6.0))
                                        .min_h(px(LINE_PX))
                                        .items_center()
                                        .gap(theme::rem(0.4))
                                        .child(pill(window, &labels[idx]))
                                        .child(div().flex_1().min_w_0().child(name)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .min_h(px(LINE_PX))
                                        .items_center()
                                        .gap(theme::rem(0.4))
                                        .child(
                                            div()
                                                .text_size(theme::rem(0.68))
                                                .line_height(theme::line_height(0.0, 0.68))
                                                .text_color(rgb_hex(theme::TEXT_MUTED))
                                                .child("Starts at"),
                                        )
                                        .child(div().flex_none().w(px(52.)).child(start)),
                                ),
                        )
                        // The buttons are centred on the first line, like the time field.
                        .children(kind_switch.map(line_centered))
                        // The first row has no switch; keep its slot so the time fields line up.
                        .when(is_first, |d| d.child(div().flex_none().w(px(20.))))
                        .child(line_centered(delete)),
                );
            }
            panel = panel.child(list);
        }
        panel.child(add)
    }
}

/// Height of a phase row's first line; the fields and buttons on it centre in this.
const LINE_PX: f32 = 28.0;

/// Centres a button on the first line of a phase row.
fn line_centered(button: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(LINE_PX))
        .child(button)
}
