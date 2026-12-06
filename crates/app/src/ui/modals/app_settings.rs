//! The Preferences modal: the app-wide settings that live in `app-settings.json`.
//!
//! Entry: `cx.new(|cx| AppSettingsModal::new(window, cx))`. Every control writes straight
//! to the App settings store: the checkbox and the name choice on click, the number fields
//! when they lose focus or Enter is pressed (the store clamps; an unreadable entry reverts
//! to the stored value).

use ffxiv_timeline_core::{
    domain::boss_ability_name::AliasDisplay,
    logic::parse_number::parse_numeric_input,
    prefs::app_settings::{AppSetting, AppSettings},
    util::format_number,
};
use gpui::{
    div, prelude::*, AnyElement, Context, Entity, FocusHandle, FontWeight, IntoElement,
    KeyDownEvent, Render, Subscription, Window,
};
use gpui_component::input::{InputEvent, InputState};

use super::form_input::{input_state, plain_input, JOB_DEFAULTS_INPUT};
use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        checkbox::Checkbox,
        checkbox::Radio,
        controls::{AppButton, ButtonLook},
        modal::{form_actions, modal_header, Modal},
        text::letter_spaced_upper,
        theme::{self, rgb_hex},
    },
};

/// The name choices in display order, with their labels.
const ALIAS_CHOICES: [(AliasDisplay, &str); 4] = [
    (AliasDisplay::Official, "Official name"),
    (AliasDisplay::Alias, "Alias"),
    (AliasDisplay::AliasWithOfficial, "Alias (official name)"),
    (AliasDisplay::OfficialWithAlias, "Official name (alias)"),
];

/// Width of the two number fields.
const NUMBER_INPUT_REM: f32 = 5.0;

#[derive(Clone, Copy)]
enum NumberField {
    LeadOffset,
    LeadThreshold,
}

impl NumberField {
    fn read(self, settings: &AppSettings) -> f64 {
        match self {
            NumberField::LeadOffset => settings.default_lead_offset_sec,
            NumberField::LeadThreshold => settings.lead_time_threshold_sec,
        }
    }

    fn setting(self, value: f64) -> AppSetting {
        match self {
            NumberField::LeadOffset => AppSetting::DefaultLeadOffsetSec(value),
            NumberField::LeadThreshold => AppSetting::LeadTimeThresholdSec(value),
        }
    }
}

pub struct AppSettingsModal {
    lead_offset: Entity<InputState>,
    lead_threshold: Entity<InputState>,
    alias_focus: Vec<FocusHandle>,
    _subs: Vec<Subscription>,
}

impl AppSettingsModal {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = AppState::get(cx).read(cx).app_settings();
        let lead_offset = input_state(
            format_number(settings.default_lead_offset_sec),
            "",
            window,
            cx,
        );
        let lead_threshold = input_state(
            format_number(settings.lead_time_threshold_sec),
            "",
            window,
            cx,
        );
        let subs = [
            (&lead_offset, NumberField::LeadOffset),
            (&lead_threshold, NumberField::LeadThreshold),
        ]
        .into_iter()
        .map(|(state, field)| {
            cx.subscribe_in(state, window, move |this, state, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit(state, field, window, cx);
                }
            })
        })
        .collect();
        Self {
            lead_offset,
            lead_threshold,
            alias_focus: ALIAS_CHOICES.iter().map(|_| cx.focus_handle()).collect(),
            _subs: subs,
        }
    }

    /// Stores the typed number (clamped by the store) and shows the stored value back.
    fn commit(
        &mut self,
        state: &Entity<InputState>,
        field: NumberField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = parse_numeric_input(&state.read(cx).value());
        let app = AppState::get(cx);
        if let Some(value) = typed {
            app.update(cx, |s, cx| {
                s.update_app_settings(cx, |store| store.set_option(field.setting(value)))
            });
        }
        let stored = field.read(&app.read(cx).app_settings());
        let text = format_number(stored);
        if state.read(cx).value() != text.as_str() {
            state.update(cx, |s, cx| s.set_value(text, window, cx));
        }
    }

    fn set_alias_display(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.alias_focus[index], cx);
        let mode = ALIAS_CHOICES[index].0;
        AppState::get(cx).update(cx, |s, cx| {
            s.update_app_settings(cx, |store| store.set_option(AppSetting::AliasDisplay(mode)))
        });
    }

    /// One option of the name chooser: a radio circle and its label.
    fn alias_radio(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let (mode, label) = ALIAS_CHOICES[index];
        let checked = AppState::get(cx).read(cx).app_settings().alias_display == mode;
        let focus = self.alias_focus[index].clone();
        let this = cx.weak_entity();
        div()
            .id(("alias-radio", index))
            .flex()
            .flex_none()
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let last = ALIAS_CHOICES.len() - 1;
                let target = match ev.keystroke.key.as_str() {
                    "left" | "up" => Some(if index == 0 { last } else { index - 1 }),
                    "right" | "down" => Some(if index == last { 0 } else { index + 1 }),
                    "space" => Some(index),
                    _ => None,
                };
                if let Some(target) = target {
                    this.set_alias_display(target, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                Radio::new(("alias-radio-button", index))
                    .selected(checked)
                    .focus_handle(focus)
                    .label(label, rgb_hex(theme::TEXT_LABEL), 0.85, 0.35)
                    .on_select(move |window, cx| {
                        this.update(cx, |this, cx| this.set_alias_display(index, window, cx))
                            .ok();
                    }),
            )
            .into_any_element()
    }

    /// A caption on the left and a number field with its unit on the right.
    fn number_row(
        &self,
        id: &'static str,
        caption: &'static str,
        state: &Entity<InputState>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let invalid = parse_numeric_input(&state.read(cx).value()).is_none();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(theme::rem(0.75))
            .child(
                div()
                    .text_size(theme::rem(0.85))
                    .line_height(theme::line_height(0.0, 0.85))
                    .text_color(rgb_hex(theme::TEXT_LABEL))
                    .child(caption),
            )
            .child(
                plain_input(id, state, JOB_DEFAULTS_INPUT, invalid, window, cx)
                    .flex_none()
                    .w(theme::rem(NUMBER_INPUT_REM)),
            )
            .into_any_element()
    }
}

/// A small caps heading over a group of settings.
fn section(window: &Window, title: &'static str, children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(theme::rem(0.5))
        .child(
            div()
                .text_size(theme::rem(0.7))
                .line_height(theme::line_height(0.0, 0.7))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb_hex(theme::TEXT_CAPTION))
                .child(letter_spaced_upper(
                    window,
                    title,
                    0.05,
                    0.7,
                    FontWeight::SEMIBOLD,
                )),
        )
        .children(children)
        .into_any_element()
}

impl Render for AppSettingsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = AppState::get(cx).read(cx).app_settings();
        let close = |cx: &mut gpui::App| AppState::get(cx).update(cx, |s, cx| s.close_modal(cx));

        let canvas = section(
            window,
            "Canvas",
            vec![Checkbox::new("app-settings-pinned-lane")
                .checked(settings.pinned_boss_lane_full_height)
                .label(
                    "Keep pinned boss lane at full height",
                    rgb_hex(theme::TEXT_LABEL),
                    0.85,
                    0.4,
                )
                .on_change(|value, _, cx| {
                    AppState::get(cx).update(cx, |s, cx| {
                        s.update_app_settings(cx, |store| {
                            store.set_option(AppSetting::PinnedBossLaneFullHeight(value))
                        });
                    });
                })
                .into_any_element()],
        );

        let lead_offset = self.lead_offset.clone();
        let lead_threshold = self.lead_threshold.clone();
        let simple = section(
            window,
            "Simple view",
            vec![
                self.number_row(
                    "app-settings-lead-offset",
                    "Default lead offset (s)",
                    &lead_offset,
                    window,
                    cx,
                ),
                self.number_row(
                    "app-settings-lead-threshold",
                    "Show lead time above (s)",
                    &lead_threshold,
                    window,
                    cx,
                ),
            ],
        );

        let names = section(
            window,
            "Boss abilities",
            vec![
                div()
                    .text_size(theme::rem(0.85))
                    .line_height(theme::line_height(0.0, 0.85))
                    .text_color(rgb_hex(theme::TEXT_LABEL))
                    .child("Ability names")
                    .into_any_element(),
                div()
                    .flex()
                    .flex_col()
                    .gap(theme::rem(0.25))
                    .children((0..ALIAS_CHOICES.len()).map(|i| self.alias_radio(i, cx)))
                    .into_any_element(),
                Checkbox::new("app-settings-alias-in-list")
                    .checked(settings.alias_in_list)
                    .label(
                        "Use these names in the ability list",
                        rgb_hex(theme::TEXT_LABEL),
                        0.85,
                        0.4,
                    )
                    .on_change(|value, _, cx| {
                        AppState::get(cx).update(cx, |s, cx| {
                            s.update_app_settings(cx, |store| {
                                store.set_option(AppSetting::AliasInList(value))
                            });
                        });
                    })
                    .into_any_element(),
            ],
        );

        Modal::new("app-settings", 400.0)
            .max_height_fraction(0.85)
            .on_close(move |_, cx| close(cx))
            .child(modal_header(
                window,
                "app-settings-close",
                "Preferences",
                move |_, cx| close(cx),
            ))
            .child(canvas)
            .child(simple)
            .child(names)
            .child(form_actions([AppButton::new(
                "app-settings-done",
                ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)),
            )
            .label("Done")
            .on_click(move |_, _, cx| close(cx))
            .into_any_element()]))
    }
}
