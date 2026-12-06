//! The Add Row controls at the left of the grid toolbar.
//!
//! Creates a Boss ability instance from an EXISTING boss ability type: pick a type, type an
//! effect time (`m:ss`), pick recipients when the type's pattern needs them, then Add (or
//! Enter in the time field). Mirrors the Boss Abilities panel's add-placement form.
//!
//! Entry: `cx.new(|cx| SimpleGridAddRow::new(window, cx))` (`simple_grid/mod.rs`).
//!
//! GPUI has no native select, so the type control is a closed box plus a popup list.

use gpui::{
    div, prelude::*, px, ClickEvent, Context, Entity, Focusable, IntoElement, Render, Subscription,
    Window,
};
use gpui_component::input::{Input, InputEvent, InputState};

use ffxiv_timeline_core::{
    domain::{
        boss_ability_name::display_name,
        tank_buster::{picker_excluded_slot_ids, targeting_counts_for_type},
    },
    logic::{
        simple_grid::{
            add_row_can_add, add_row_effect_time, add_row_targets_text, ADD_ROW_EMPTY_TEXT,
        },
        timeline_constants::parse_timecode,
    },
    state::timeline_store::BossInstanceInput,
};

use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        canvas::toolbar::caption,
        controls::{AppButton, ButtonLook},
        focus,
        panels::target_picker::{TargetPicker, TargetPickerProps, POPOVER_PRIORITY},
        popover_fit::fit_popover,
        shared::{observe_state, SelectChanged, SelectField, SelectLook},
        theme::{self, rem, rgb_hex},
    },
};

/// Height of the type, time and Add controls and the time field's font size in rem.
const CONTROL_H: f32 = theme::CONTROL_HEIGHT_COMPACT;
const CONTROL_REM: f32 = 0.8;

pub struct SimpleGridAddRow {
    state: Entity<AppState>,
    /// Id of the chosen boss ability type; empty means "the first type".
    type_id: String,
    time: Entity<InputState>,
    target_ids: Vec<String>,
    picker: Option<Entity<TargetPicker>>,
    /// The boss ability type select.
    select: Entity<SelectField>,
    _subs: Vec<Subscription>,
}

impl SimpleGridAddRow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, observe) = observe_state(cx);
        let time = crate::ui::modals::form_input::input_state("", "m:ss", window, cx);
        let select = cx.new(|cx| SelectField::new(&[], 0, SelectLook::AddRow, cx));
        let subs = vec![
            observe,
            cx.subscribe(&select, |this, _, SelectChanged(index), cx| {
                let id = this
                    .state
                    .read(cx)
                    .timeline()
                    .and_then(|t| t.boss_ability_types.get(*index).map(|t| t.id.clone()));
                if let Some(id) = id {
                    this.choose_type(id, cx);
                }
            }),
            cx.subscribe_in(
                &time,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } if this.can_add(cx) => this.add(window, cx),
                    _ => {}
                },
            ),
        ];
        Self {
            state,
            type_id: String::new(),
            time,
            target_ids: Vec::new(),
            picker: None,
            select,
            _subs: subs,
        }
    }

    /// Index of the selected type, falling back to the first type when the stored one was
    /// deleted.
    fn selected_type_index(&self, cx: &Context<Self>) -> Option<usize> {
        let timeline = self.state.read(cx).timeline()?;
        let types = &timeline.boss_ability_types;
        if types.is_empty() {
            return None;
        }
        Some(
            types
                .iter()
                .position(|t| !self.type_id.is_empty() && t.id == self.type_id)
                .unwrap_or(0),
        )
    }

    fn can_add(&self, cx: &Context<Self>) -> bool {
        let Some(timeline) = self.state.read(cx).timeline() else {
            return false;
        };
        let Some(index) = self.selected_type_index(cx) else {
            return false;
        };
        let counts = targeting_counts_for_type(&timeline.boss_ability_types[index]);
        let parsed = parse_timecode(&self.time.read(cx).value());
        add_row_can_add(parsed, self.target_ids.len(), counts.min_count)
    }

    /// Adds an instance from the current inputs and resets the form.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(timeline) = self.state.read(cx).timeline() else {
            return;
        };
        let Some(index) = self.selected_type_index(cx) else {
            return;
        };
        let Some(parsed) = parse_timecode(&self.time.read(cx).value()) else {
            return;
        };
        let input = BossInstanceInput {
            type_id: timeline.boss_ability_types[index].id.clone(),
            effect_time: add_row_effect_time(parsed, Some(timeline.metadata.fight_duration_sec)),
            target_slot_ids: self.target_ids.clone(),
            ..Default::default()
        };
        self.state
            .update(cx, |s, cx| {
                s.edit(cx, |store, _| store.add_boss_ability_instance(input))
            })
            .ok();
        self.time
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.target_ids.clear();
        self.picker = None;
        cx.notify();
    }

    fn choose_type(&mut self, id: String, cx: &mut Context<Self>) {
        self.type_id = id;
        self.target_ids.clear();
        self.picker = None;
        cx.notify();
    }

    fn toggle_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() {
            self.picker = None;
        } else if let Some(props) = self.picker_props(cx) {
            self.picker = Some(cx.new(|cx| TargetPicker::new(props, window, cx)));
        }
        cx.notify();
    }

    fn picker_props(&self, cx: &mut Context<Self>) -> Option<TargetPickerProps> {
        let timeline = self.state.read(cx).timeline()?;
        let index = self.selected_type_index(cx)?;
        let counts = targeting_counts_for_type(&timeline.boss_ability_types[index]);
        let excluded =
            picker_excluded_slot_ids(&timeline.boss_ability_types[index], &timeline.roster);
        let this = cx.weak_entity();
        let close = this.clone();
        Some(TargetPickerProps {
            roster: timeline.roster.to_vec(),
            selected_ids: self.target_ids.clone(),
            max_selections: counts.max_count,
            min_selections: Some(counts.min_count),
            excluded_slot_ids: excluded,
            on_change: std::rc::Rc::new(move |ids, _, cx| {
                this.update(cx, |t, cx| {
                    t.target_ids = ids;
                    cx.notify();
                })
                .ok();
            }),
            on_close: std::rc::Rc::new(move |_, cx| {
                close
                    .update(cx, |t, cx| {
                        t.picker = None;
                        cx.notify();
                    })
                    .ok();
            }),
            dismiss_on_outside_click: true,
        })
    }
}

impl Render for SimpleGridAddRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(timeline) = self.state.read(cx).timeline() else {
            return div().into_any_element();
        };
        if timeline.boss_ability_types.is_empty() {
            return div()
                .flex_none()
                .text_size(rem(0.78))
                .line_height(theme::line_height(0.0, 0.78))
                .text_color(rgb_hex(theme::GRID_EMPTY_TEXT))
                .child(ADD_ROW_EMPTY_TEXT)
                .into_any_element();
        }
        let types = &timeline.boss_ability_types;
        let index = self.selected_type_index(cx).unwrap_or(0);
        let selected_type = &types[index];
        let counts = targeting_counts_for_type(selected_type);
        let can_add = self.can_add(cx);

        // Keep an open picker's props in step with the selection.
        if let (Some(picker), Some(props)) = (self.picker.clone(), self.picker_props(cx)) {
            picker.update(cx, |p, cx| p.set_props(props, cx));
        }

        // The options and the value follow the document.
        // A tank buster says so, so a buster and an ability of the same name stay apart.
        let alias_display = self.state.read(cx).app_settings().alias_display;
        let names: Vec<String> = types
            .iter()
            .map(|t| {
                let name = display_name(&t.name, t.alias.as_deref(), alias_display);
                if t.tank_buster.is_some() {
                    format!("{name} (tank buster)")
                } else {
                    name
                }
            })
            .collect();
        self.select
            .update(cx, |select, cx| select.set_options(&names, index, cx));

        // Wraps inside a narrow toolbar instead of running past the edge of the column.
        let mut row = div()
            .flex()
            .flex_wrap()
            .flex_none()
            .max_w_full()
            .items_center()
            .gap(rem(0.5))
            .child(caption("Add row"))
            .child(self.select.clone())
            .child(self.time_input(window, cx));

        if counts.max_count > 0 {
            let text = add_row_targets_text(self.target_ids.len());
            // The wrapper stretches the button to the height of the fields beside it.
            let mut target = div().relative().flex().flex_none().h(px(CONTROL_H)).child(
                AppButton::new(
                    "sg-addrow-targets",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Compact)),
                )
                .label(text)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_picker(window, cx);
                })),
            );
            if let Some(picker) = self.picker.clone() {
                target = target.child(fit_popover(
                    div()
                        .absolute()
                        .top_full()
                        .left_0()
                        .mt(px(4.0))
                        .child(picker),
                    POPOVER_PRIORITY,
                ));
            }
            row = row.child(target);
        }

        let submit = AppButton::new(
            "sg-addrow-submit",
            ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Compact)),
        )
        .label("Add")
        .disabled(!can_add)
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add(window, cx)));
        row.child(submit).into_any_element()
    }
}

impl SimpleGridAddRow {
    /// The effect time input: 4.5rem wide, the compact field height, placeholder `m:ss`.
    fn time_input(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let focused = self.time.focus_handle(cx).is_focused(window);
        div()
            .id("sg-addrow-time")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w(rem(4.5))
            .h(px(CONTROL_H))
            .px(rem(0.4))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgb_hex(theme::BORDER_FIELD))
            .bg(rgb_hex(theme::BG_FIELD))
            .child(
                Input::new(&self.time)
                    .appearance(false)
                    .text_color(rgb_hex(theme::TEXT))
                    .text_size(rem(CONTROL_REM))
                    .line_height(theme::line_height(0.0, CONTROL_REM))
                    .p_0()
                    .h_auto(),
            )
            .when(focused, |d| d.child(focus::focus_ring(theme::RADIUS_SM)))
    }
}
