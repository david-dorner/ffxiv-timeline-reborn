//! The Add Phase modal (kind + start time + name).
//!
//! Entry: `cx.new(|cx| AddPhaseModal::new(window, cx))`. The modal host (`app/root.rs`)
//! creates the view when the modal opens and drops it when `AppState::close_modal` runs,
//! so the drafts start fresh on every open.
//!
//! Escape closes only while one of the two inputs has focus, so the shell's own Escape
//! handling is switched off.

use ffxiv_timeline_core::{
    domain::types::{PhaseKind, MAX_NAME_LEN},
    logic::{
        phases_panel::default_new_phase_name,
        timeline_constants::{parse_timecode, seconds_to_timecode},
    },
    state::timeline_store::PhaseInput,
    util::trim_whitespace,
};
use gpui::{
    div, prelude::*, AnyElement, Context, Entity, Focusable as _, IntoElement, KeyDownEvent,
    Render, Subscription, Window,
};
use gpui_component::input::{InputEvent, InputState};

use super::form_input::{input_state, plain_input, ADD_PHASE_INPUT};
use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        fields::limit_length,
        modal::{form_actions, modal_field, Modal},
        theme::{self, rgb_hex},
        toggle::Segmented,
    },
};

pub struct AddPhaseModal {
    start: Entity<InputState>,
    name: Entity<InputState>,
    kind: PhaseKind,
    default_name: String,
    error: Option<String>,
    focused_start: bool,
    _subs: Vec<Subscription>,
}

/// Validates the start draft: the start time in seconds, or the message the modal shows.
fn check_start(draft: &str, fight_duration_sec: f64) -> Result<f64, String> {
    let Some(start) = parse_timecode(draft) else {
        return Err("Enter a time like 1:30 or 90.".to_string());
    };
    if start <= 0.0 || start >= fight_duration_sec {
        return Err(format!(
            "Start time must be between 0:01 and {}.",
            seconds_to_timecode(fight_duration_sec - 1.0)
        ));
    }
    Ok(start)
}

fn close(cx: &mut gpui::App) {
    AppState::get(cx).update(cx, |s, cx| s.close_modal(cx));
}

impl AddPhaseModal {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kind = PhaseKind::Phase;
        let default_name = Self::default_name_for(kind, cx);
        let start = input_state("", "1:30", window, cx);
        let name = input_state(default_name.clone(), "", window, cx);
        limit_length(&name, MAX_NAME_LEN, cx);
        let subs = vec![
            cx.subscribe_in(&start, window, |this, _, event, window, cx| match event {
                InputEvent::Change => {
                    if this.error.take().is_some() {
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => this.confirm_if_valid(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&name, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.confirm_if_valid(window, cx);
                }
            }),
        ];
        Self {
            start,
            name,
            kind,
            default_name,
            error: None,
            focused_start: false,
            _subs: subs,
        }
    }

    /// The default name of the next entry of `kind` on the open timeline.
    fn default_name_for(kind: PhaseKind, cx: &gpui::App) -> String {
        let phases = AppState::get(cx)
            .read(cx)
            .timeline()
            .map(|t| t.phases.clone())
            .unwrap_or_default();
        default_new_phase_name(&phases, kind)
    }

    /// Switches the kind; a name still equal to the old default follows the new default.
    fn set_kind(&mut self, kind: PhaseKind, window: &mut Window, cx: &mut Context<Self>) {
        if kind == self.kind {
            return;
        }
        self.kind = kind;
        let new_default = Self::default_name_for(kind, cx);
        if *self.name.read(cx).value() == self.default_name {
            let value = new_default.clone();
            self.name
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.default_name = new_default;
        cx.notify();
    }

    fn kind_toggles(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        Segmented::new(
            "add-phase-kind",
            ["Phase", "Intermission"],
            usize::from(self.kind == PhaseKind::Intermission),
        )
        .size(ButtonSize::Regular)
        .on_select(move |index, window, cx| {
            let kind = if index == 0 {
                PhaseKind::Phase
            } else {
                PhaseKind::Intermission
            };
            this.update(cx, |this, cx| this.set_kind(kind, window, cx))
                .ok();
        })
        .into_any_element()
    }

    fn fight_duration(cx: &gpui::App) -> f64 {
        AppState::get(cx)
            .read(cx)
            .timeline()
            .map_or(0.0, |t| t.metadata.fight_duration_sec)
    }

    fn is_valid_start(&self, cx: &gpui::App) -> bool {
        check_start(&self.start.read(cx).value(), Self::fight_duration(cx)).is_ok()
    }

    fn confirm_if_valid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_valid_start(cx) {
            self.confirm(window, cx);
        }
    }

    fn confirm(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let start = match check_start(&self.start.read(cx).value(), Self::fight_duration(cx)) {
            Ok(start) => start,
            Err(message) => {
                self.error = Some(message);
                cx.notify();
                return;
            }
        };
        let name_draft = self.name.read(cx).value();
        let trimmed = trim_whitespace(&name_draft);
        let name = if trimmed.is_empty() {
            self.default_name.clone()
        } else {
            trimmed.to_string()
        };
        let result = AppState::get(cx).update(cx, |s, cx| {
            s.edit(cx, |store, _| {
                store.add_phase(PhaseInput {
                    start_time: start,
                    name,
                    kind: self.kind,
                })
            })
        });
        match result {
            Ok(()) => close(cx),
            Err(err) => {
                self.error = Some(err.to_string());
                cx.notify();
            }
        }
    }
}

impl Render for AddPhaseModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused_start {
            self.focused_start = true;
            let handle = self.start.focus_handle(cx);
            window.defer(cx, move |window, cx| window.focus(&handle, cx));
        }

        let valid = self.is_valid_start(cx);
        let start_draft = self.start.read(cx).value();
        let start_invalid = !start_draft.is_empty() && !valid;

        let escape = |_: &mut Self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>| {
            if ev.keystroke.key == "escape" {
                close(cx);
                cx.stop_propagation();
            }
        };

        let start_input = plain_input(
            "add-phase-start",
            &self.start,
            ADD_PHASE_INPUT,
            start_invalid,
            window,
            cx,
        )
        .on_key_down(cx.listener(escape));
        let name_input = plain_input(
            "add-phase-name",
            &self.name,
            ADD_PHASE_INPUT,
            false,
            window,
            cx,
        )
        .on_key_down(cx.listener(escape));

        Modal::new("add-phase", 400.0)
            .title("Add Phase / Intermission")
            .on_close(|_, cx| close(cx))
            .child(modal_field("Type", self.kind_toggles(cx)))
            .child(modal_field("Start time", start_input))
            .child(modal_field("Name", name_input))
            .children(self.error.clone().map(|message| {
                div()
                    .flex_none()
                    .text_size(theme::rem(0.75))
                    .line_height(theme::line_height(0.0, 0.75))
                    .text_color(rgb_hex(theme::DANGER_TEXT))
                    .child(message)
            }))
            .child(form_actions([
                AppButton::new(
                    "add-phase-cancel",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Cancel")
                .on_click(|_, _, cx| close(cx))
                .into_any_element(),
                AppButton::new(
                    "add-phase-confirm",
                    ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)),
                )
                .label("Add")
                .disabled(!valid)
                .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx)))
                .into_any_element(),
            ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_must_parse_and_sit_strictly_inside_the_fight() {
        assert_eq!(check_start("1:30", 600.0), Ok(90.0));
        assert_eq!(check_start("90", 600.0), Ok(90.0));
        assert_eq!(
            check_start("abc", 600.0),
            Err("Enter a time like 1:30 or 90.".to_string())
        );
        let range = Err("Start time must be between 0:01 and 9:59.".to_string());
        assert_eq!(check_start("0", 600.0), range);
        assert_eq!(check_start("10:00", 600.0), range);
        assert!(check_start("", 600.0).is_err());
    }
}
