//! The mitigation inspector (right sidebar).
//!
//! Entry: `cx.new(|cx| MitInspectorPanel::new(window, cx))` (the right sidebar, top; shown
//! when a mit is selected).
//!
//! Always renders the mit's reference detail (`MitReferenceDetail`), then the sections the mit
//! has: the Shield size (barrier mits), the read-only Details lines (form, critical heal, what
//! became of each barrier, gauge changes, ...), the embedded target picker (`affects: target`
//! / `target_or_self`), the Hold duration field (held abilities), the controls that edit an
//! instance's overrides (amount to spend, assume critical heal, applies to, ends early at) and
//! the Children list (parent types with gated children).

use std::rc::Rc;

use gpui::{
    canvas, div, point, prelude::*, px, App, Context, Div, ElementId, Entity, FontWeight, Hsla,
    IntoElement, KeyDownEvent, PathBuilder, Render, SharedString, Subscription, Window,
};
use gpui_component::input::{Input, InputEvent, InputState};

use ffxiv_timeline_core::{
    data::{
        mit_library::{get_gated_children_of, get_mit_by_id},
        resources::resources_for_job,
    },
    domain::{
        barrier_size::slot_strength,
        placement::{parent_window_for_child, ParentWindow},
        targeting::targeting_for_mit,
        types::{
            instance_active_duration_seconds, FormRule, MitAffects, MitigationInstance,
            MitigationType, Roster,
        },
    },
    logic::{
        first_draw::{shows_first_draw, FIRST_DRAW_CAPTION, FIRST_DRAW_OPTIONS},
        mit_bar::{child_add_time, ChildAddArgs},
        mit_bar_geometry::PieceLook,
        mit_inspector_lines::{
            amount_from_input, early_end_offset, limit_from_selection, AppliesTo, EffectLine,
            InspectorContext, LineTone, HP_CHECK_NOTE,
        },
        mit_sub_lane::{next_cast_again_sec, resolve_placement},
        number_format::parse_int_prefix,
        target_picker::slot_label,
        timeline_constants::seconds_to_timecode,
    },
    state::timeline_store::{MitInstanceInput, MitInstancePatch},
    util::format_number,
};

use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        canvas::palette::{bar, CanvasPalette, LanePalette},
        checkbox::Checkbox,
        controls::{delete_glyph, AppButton, ButtonLook},
        fields::{DraftEvent, FieldLook, NumberField, TimecodeField},
        focus,
        panels::{
            mit_reference_detail::MitReferenceDetail,
            target_picker::{TargetPicker, TargetPickerProps},
        },
        shared::{job_ink, observe_state, section_heading, JobIcon},
        text::letter_spaced_upper,
        theme::{self, rgb_hex, rgba_hex},
        toggle::{Segmented, ToolbarToggle},
    },
};

// ─── The panel ───────────────────────────────────────────────────────────────

pub struct MitInspectorPanel {
    state: Entity<AppState>,
    picker: Option<Entity<TargetPicker>>,
    held: Option<(String, Entity<HeldDurationField>)>,
    ends_early: Option<(String, Entity<EndsEarlyField>)>,
    amount: Option<(String, Entity<AmountField>)>,
    /// The "Applies to" picker.
    limit_picker: Option<Entity<TargetPicker>>,
    /// The instance whose "Only selected" button was pressed while no slot is
    /// excluded yet: its picker shows with every slot selected.
    limit_open: Option<String>,
    _state_sub: Subscription,
}

impl MitInspectorPanel {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        Self {
            state,
            picker: None,
            held: None,
            ends_early: None,
            amount: None,
            limit_picker: None,
            limit_open: None,
            _state_sub: sub,
        }
    }
}

/// An uppercase letter-spaced caption of the right sidebar: the
/// wrapper carries the text style the shaped glyphs must agree with.
pub(super) fn caption(
    window: &Window,
    text: &str,
    em: f32,
    font_rem: f32,
    weight: FontWeight,
    color: theme::Token,
) -> Div {
    div()
        .text_color(rgb_hex(color))
        .text_size(theme::rem(font_rem))
        .line_height(theme::line_height(0.0, font_rem))
        .font_weight(weight)
        .child(letter_spaced_upper(window, text, em, font_rem, weight))
}

impl Render for MitInspectorPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("MitInspectorPanel");
        let empty = || div().into_any_element();
        let app = self.state.read(cx);
        let Some(timeline) = app.timeline() else {
            return empty();
        };
        let Some(selected) = app
            .selected_instance()
            .filter(|s| s.kind == ffxiv_timeline_core::state::timeline_store::SelectedKind::Mit)
        else {
            return empty();
        };
        let Some(mit) = timeline
            .mitigation_instances
            .iter()
            .find(|m| m.id == selected.id)
        else {
            return empty();
        };
        let Some(ty) = get_mit_by_id(&mit.type_id) else {
            return empty();
        };
        let lane_duration_sec = app.view().zoom.metrics(Some(&timeline)).lane_duration_sec;

        let targeting = targeting_for_mit(mit, ty);
        let child_types = get_gated_children_of(&ty.id);
        let is_held = ty.min_duration_seconds.is_some();
        let slot = timeline.roster.iter().find(|s| s.id == mit.player_slot_id);
        let slot_label_text = slot.map_or_else(|| "—".to_string(), slot_label);

        let state = self.state.clone();
        let close = AppButton::new(
            "mit-inspector-close",
            ButtonLook::Kind(ButtonKind::CloseGlyph),
        )
        .label("×")
        .tooltip("Deselect")
        .on_click(move |_, _, cx| state.update(cx, |s, cx| s.deselect_instance(cx)));

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(theme::rem(0.5))
            .child(caption(
                window,
                "Mit",
                0.04,
                0.85,
                FontWeight::BOLD,
                theme::TEXT_LABEL,
            ))
            .child(close);

        let detail_line = div()
            .flex()
            .flex_col()
            .gap(theme::rem(0.15))
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::rem(0.3))
                    .text_color(rgb_hex(theme::TEXT_SUBTLE))
                    .text_size(theme::rem(0.72))
                    .line_height(theme::line_height(0.0, 0.72))
                    .children(slot.map(|s| {
                        JobIcon::new("mit-inspector-slot-icon", s.job)
                            .size(px(16.))
                            .title(slot_label_text.clone())
                    }))
                    .child(slot_label_text.clone())
                    .child("·")
                    .child(seconds_to_timecode(mit.effect_time)),
            );

        let reference = div().child(
            MitReferenceDetail::new(ty.clone())
                .strength(slot.and_then(slot_strength))
                .block(),
        );

        let evaluation = app.evaluation();
        let lookup = |id: &str| get_mit_by_id(id);
        let lines_cx = InspectorContext {
            mits: &timeline.mitigation_instances,
            roster: &timeline.roster,
            evaluation: &evaluation,
            lookup: &lookup,
            resources: &resources_for_job,
        };

        // Shield size.
        let shield = lines_cx.shield_text(mit).map(|text| {
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.15))
                .border_t_1()
                .border_color(rgb_hex(theme::INSPECTOR_RULE))
                .pt(theme::rem(0.5))
                .child(section_heading(window, "Shield", 0.72))
                .child(
                    div()
                        .text_color(rgb_hex(theme::TEXT))
                        .text_size(theme::rem(0.88))
                        .line_height(theme::line_height(0.0, 0.88))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(text.size),
                )
                .children((!text.breakdown.is_empty()).then(|| {
                    div()
                        .text_color(rgb_hex(theme::TEXT_MUTED))
                        .text_size(theme::rem(0.78))
                        .line_height(theme::line_height(0.0, 0.78))
                        .child(text.breakdown)
                }))
        });

        // Details: what the evaluation says happened to this cast.
        let detail_lines = lines_cx.lines(mit);
        let details = (!detail_lines.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.15))
                .border_t_1()
                .border_color(rgb_hex(theme::INSPECTOR_RULE))
                .pt(theme::rem(0.5))
                .child(section_heading(window, "Details", 0.72))
                .children(detail_lines.into_iter().map(|line| {
                    div()
                        .text_color(rgb_hex(match line.tone {
                            LineTone::Normal => theme::TEXT_MUTED,
                            LineTone::Warn => theme::WARNING,
                        }))
                        .text_size(theme::rem(0.78))
                        .line_height(theme::line_height(1.3, 0.78))
                        .child(line.text)
                }))
        });

        // Effects: what each effect of the cast is and how it ended, swatched like its bar row.
        let effect_lines = lines_cx.effect_lines(mit);
        let effects = (!effect_lines.is_empty()).then(|| {
            let ink = job_ink(ffxiv_timeline_core::domain::types::JobOrUnset::Job(ty.job));
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.3))
                .border_t_1()
                .border_color(rgb_hex(theme::INSPECTOR_RULE))
                .pt(theme::rem(0.5))
                .child(section_heading(window, "Effects", 0.72))
                .children(effect_lines.into_iter().map(|line| effect_row(line, ink)))
        });

        // Embedded target picker.
        let target = (targeting.max_count > 0).then(|| {
            let excluded: Vec<String> = if ty.affects == MitAffects::Target {
                vec![mit.player_slot_id.clone()]
            } else {
                Vec::new()
            };
            let mit_id = mit.id.clone();
            let on_change_state = self.state.clone();
            let on_close_state = self.state.clone();
            let props = TargetPickerProps {
                roster: timeline.roster.to_vec(),
                selected_ids: targeting.selection.clone(),
                max_selections: targeting.max_count,
                min_selections: Some(targeting.min_count),
                excluded_slot_ids: excluded,
                on_change: Rc::new(move |ids, _, cx| {
                    on_change_state.update(cx, |s, cx| {
                        s.edit(cx, |store, _| {
                            store.update_mitigation_instance(
                                &mit_id,
                                MitInstancePatch {
                                    target_slot_ids: Some(ids),
                                    ..Default::default()
                                },
                            )
                        });
                    });
                }),
                // Esc still deselects (via `on_close`); click-outside is owned by the
                // editor's selection model, not the picker.
                on_close: Rc::new(move |_, cx| {
                    on_close_state.update(cx, |s, cx| s.deselect_instance(cx));
                }),
                dismiss_on_outside_click: false,
            };
            let picker = match &self.picker {
                Some(picker) => {
                    picker.update(cx, |p, cx| p.set_props(props, cx));
                    picker.clone()
                }
                None => {
                    let picker = cx.new(|cx| TargetPicker::new(props, window, cx).bare());
                    self.picker = Some(picker.clone());
                    picker
                }
            };
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.3))
                .border_t_1()
                .border_color(rgb_hex(theme::INSPECTOR_RULE))
                .pt(theme::rem(0.5))
                .child(picker)
        });
        if target.is_none() {
            self.picker = None;
        }

        // Hold duration.
        let held = is_held.then(|| {
            if self.held.as_ref().is_none_or(|(id, _)| *id != mit.id) {
                let id = mit.id.clone();
                let field = cx.new(|cx| HeldDurationField::new(id, window, cx));
                self.held = Some((mit.id.clone(), field));
            }
            self.held.as_ref().map(|(_, f)| f.clone())
        });
        if !is_held {
            self.held = None;
        }

        // The controls that edit an instance's overrides.
        if self.limit_open.as_deref() != Some(mit.id.as_str()) {
            self.limit_open = None;
        }
        let amount = lines_cx.amount(mit).map(|_| {
            if self.amount.as_ref().is_none_or(|(id, _)| *id != mit.id) {
                let id = mit.id.clone();
                let field = cx.new(|cx| AmountField::new(id, window, cx));
                self.amount = Some((mit.id.clone(), field));
            }
            self.amount.as_ref().map(|(_, f)| f.clone())
        });
        if amount.is_none() {
            self.amount = None;
        }
        let crit = lines_cx.crit(mit).map(|control| {
            let state = self.state.clone();
            let mit_id = mit.id.clone();
            let forced_by = control.forced_by.clone();
            section()
                .child(
                    Checkbox::new("mit-inspector-crit")
                        .checked(control.checked)
                        .disabled(forced_by.is_some())
                        .label(
                            "Assume critical heal",
                            rgb_hex(theme::TEXT_LABEL),
                            0.78,
                            0.4,
                        )
                        .on_change(move |checked, _, cx| {
                            state.update(cx, |s, cx| {
                                s.edit(cx, |store, _| {
                                    store.update_mitigation_instance(
                                        &mit_id,
                                        MitInstancePatch {
                                            crit: Some(checked),
                                            ..Default::default()
                                        },
                                    )
                                });
                            });
                        }),
                )
                .when_some(forced_by, |d, name| {
                    d.child(hint(format!("Guaranteed by {name}")))
                })
        });
        let applies = lines_cx
            .applies_to(mit)
            .map(|applies| self.applies_section(mit, applies, &timeline.roster, window, cx));
        if applies.is_none() {
            self.limit_picker = None;
        }
        let ends_early = lines_cx.ends_early(mit).map(|_| {
            if self.ends_early.as_ref().is_none_or(|(id, _)| *id != mit.id) {
                let id = mit.id.clone();
                let field = cx.new(|cx| EndsEarlyField::new(id, window, cx));
                self.ends_early = Some((mit.id.clone(), field));
            }
            self.ends_early.as_ref().map(|(_, f)| f.clone())
        });
        if ends_early.is_none() {
            self.ends_early = None;
        }

        // Cast again: a GCD cast can be cast again inside its own duration.
        let cast_again = ty.gcd.then(|| {
            let mits = &timeline.mitigation_instances;
            let lane: Vec<MitigationInstance> = mits
                .iter()
                .filter(|m| m.player_slot_id == mit.player_slot_id && m.type_id == mit.type_id)
                .cloned()
                .collect();
            let placement = resolve_placement(
                ty,
                &mit.player_slot_id,
                &lane,
                mits,
                &evaluation.per_instance,
            );
            let row = placement
                .rows
                .iter()
                .position(|r| r.iter().any(|m| m.id == mit.id))
                .unwrap_or(0);
            let next = next_cast_again_sec(&placement, row, mit.effect_time, lane_duration_sec);
            let button = AppButton::new(
                "mit-inspector-cast-again",
                ButtonLook::Kind(ButtonKind::DashedAdd),
            )
            .label(match next {
                Some(t) => format!("+ Cast again at {}", seconds_to_timecode(t)),
                None => "+ Cast again".to_string(),
            })
            .disabled(next.is_none())
            .tooltip(match next {
                Some(_) => "Adds a cast at the first second after this one where it can be cast",
                None => "No second after this cast is free",
            });
            let input = next.map(|effect_time| MitInstanceInput {
                type_id: mit.type_id.clone(),
                player_slot_id: mit.player_slot_id.clone(),
                effect_time,
                target_slot_ids: Vec::new(),
                charge_row: Some(row as u32),
                parent_instance_id: None,
                held_duration_seconds: None,
            });
            let state = self.state.clone();
            section().child(match input {
                Some(input) => button.on_click(move |_, _, cx| {
                    let input = input.clone();
                    state.update(cx, |s, cx| {
                        let id = s
                            .edit(cx, |store, _| store.add_mitigation_instance(input))
                            .ok();
                        if let Some(id) = id {
                            s.select_mit_instance(&id, cx);
                        }
                    });
                }),
                None => button,
            })
        });

        // First draw: a Draw of an Astrologian carries the choice that decides its cards.
        let slot_index = timeline
            .roster
            .iter()
            .position(|s| s.id == mit.player_slot_id);
        let first_draw = slot
            .zip(slot_index)
            .filter(|(s, _)| {
                shows_first_draw(s) && ty.forms.iter().any(|f| f.when == FormRule::Alternate)
            })
            .map(|(slot, slot_index)| {
                let options = FIRST_DRAW_OPTIONS.map(|option| {
                    let state = self.state.clone();
                    let value = option.value;
                    ToolbarToggle::new(
                        SharedString::from(format!("mit-inspector-first-draw-{}", option.text)),
                        option.text,
                    )
                    .selected(slot.first_draw == value)
                    .on_click(move |_, _, cx| {
                        state.update(cx, |s, cx| {
                            s.edit(cx, |store, _| store.set_slot_first_draw(slot_index, value));
                        });
                    })
                });
                let chosen = FIRST_DRAW_OPTIONS
                    .iter()
                    .find(|o| o.value == slot.first_draw)
                    .map_or("", |o| o.hint);
                section()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(theme::rem(0.4))
                            .child(caption(
                                window,
                                FIRST_DRAW_CAPTION,
                                0.04,
                                0.72,
                                FontWeight::NORMAL,
                                theme::TEXT_CAPTION,
                            ))
                            .children(options),
                    )
                    .child(hint(chosen))
            });

        // Children.
        let children = (!child_types.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.3))
                .border_t_1()
                .border_color(rgb_hex(theme::INSPECTOR_RULE))
                .pt(theme::rem(0.5))
                .child(section_heading(window, "Children", 0.72))
                .children(child_types.iter().map(|ct| {
                    child_slot_list(
                        &self.state,
                        mit,
                        ty,
                        ct,
                        &parent_window_for_child(mit, ty, evaluation.resolution.get(&mit.id)),
                        &timeline.mitigation_instances,
                        lane_duration_sec,
                    )
                }))
        });

        div()
            .id("mit-inspector-panel")
            .flex()
            .flex_col()
            .flex_none()
            .gap(theme::rem(0.55))
            .px(theme::rem(0.9))
            .py(theme::rem(0.75))
            .border_b_1()
            .border_color(rgb_hex(theme::BORDER))
            .child(header)
            .child(detail_line)
            .child(reference)
            .children(cast_again)
            .children(first_draw)
            .children(shield)
            .children(details)
            .children(effects)
            .children(target)
            .children(held.flatten())
            .children(amount.flatten())
            .children(crit)
            .children(applies)
            .children(ends_early.flatten())
            .children(children)
            .into_any_element()
    }
}

impl MitInspectorPanel {
    /// The "Applies to" section: Everyone / Only selected, the count, and the slot
    /// picker while the instance is limited.
    fn applies_section(
        &mut self,
        mit: &MitigationInstance,
        applies: AppliesTo,
        roster: &Roster,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let shown = applies.limited || self.limit_open.as_deref() == Some(mit.id.as_str());
        let panel = cx.entity();
        let limited = applies.limited;

        let segmented = {
            let (state, mit_id) = (self.state.clone(), mit.id.clone());
            let panel = panel.clone();
            Segmented::new(
                "mit-inspector-applies",
                ["Everyone", "Only selected"],
                usize::from(shown),
            )
            .on_select(move |index, _, cx| {
                if index == 0 {
                    panel.update(cx, |p, cx| {
                        p.limit_open = None;
                        cx.notify();
                    });
                    if limited {
                        set_only_slots(&state, &mit_id, None, cx);
                    }
                } else {
                    panel.update(cx, |p, cx| {
                        p.limit_open = Some(mit_id.clone());
                        cx.notify();
                    });
                }
            })
        };

        let picker = shown.then(|| {
            let props = TargetPickerProps {
                roster: roster.to_vec(),
                selected_ids: applies.selected.clone(),
                max_selections: applies.total,
                min_selections: Some(1),
                excluded_slot_ids: applies.kept.iter().cloned().collect(),
                on_change: {
                    let (state, panel, mit_id) =
                        (self.state.clone(), panel.clone(), mit.id.clone());
                    let roster = roster.clone();
                    Rc::new(move |ids, _, cx| {
                        let Some(limit) = limit_from_selection(&roster, &ids) else {
                            return;
                        };
                        if limit.is_none() {
                            panel.update(cx, |p, cx| {
                                p.limit_open = None;
                                cx.notify();
                            });
                        }
                        set_only_slots(&state, &mit_id, limit, cx);
                    })
                },
                on_close: {
                    let state = self.state.clone();
                    Rc::new(move |_, cx| {
                        state.update(cx, |s, cx| s.deselect_instance(cx));
                    })
                },
                dismiss_on_outside_click: false,
            };
            match &self.limit_picker {
                Some(picker) => {
                    picker.update(cx, |p, cx| p.set_props(props, cx));
                    picker.clone()
                }
                None => {
                    let picker =
                        cx.new(|cx| TargetPicker::new(props, window, cx).bare().limit_mode());
                    self.limit_picker = Some(picker.clone());
                    picker
                }
            }
        });
        if picker.is_none() {
            self.limit_picker = None;
        }

        section()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme::rem(0.4))
                    .child(caption(
                        window,
                        "Applies to",
                        0.04,
                        0.72,
                        FontWeight::NORMAL,
                        theme::TEXT_CAPTION,
                    ))
                    .child(segmented)
                    .children((!shown).then(|| {
                        div()
                            .text_color(rgb_hex(theme::TEXT_MUTED))
                            .text_size(theme::rem(0.72))
                            .line_height(theme::line_height(0.0, 0.72))
                            .child(applies.summary())
                    })),
            )
            .children(picker)
    }
}

/// One entry of the Effects list: a 10px swatch drawn like the effect's bar row, then its lines.
fn effect_row(line: EffectLine, ink: Hsla) -> Div {
    let palette = CanvasPalette::of(theme::is_light());
    let lane = LanePalette::of(palette.light);
    let swatch = div().flex_none().mt(px(3.0)).size(px(10.0));
    let swatch = match line.look {
        PieceLook::Mitigation => swatch
            .bg(ink.opacity(palette.mit_fill_active))
            .border_1()
            .border_color(lane.bar_border),
        PieceLook::Extension => swatch
            .bg(ink.opacity(palette.mit_fill_faint))
            .border_1()
            .border_color(lane.bar_border),
        PieceLook::Barrier => swatch
            .bg(rgba_hex(bar::BARRIER_FILL))
            .border_1()
            .border_color(rgb_hex(bar::BARRIER_RIM)),
        PieceLook::Regen => swatch
            .bg(ink.opacity(palette.mit_fill_faint))
            .border_1()
            .border_dashed()
            .border_color(lane.held_dash),
        PieceLook::Armed => swatch
            .bg(ink.opacity(0.5 * palette.mit_fill_faint))
            .border_1()
            .border_color(lane.handle),
    };
    let text = |text: String| {
        div()
            .text_color(rgb_hex(theme::TEXT_MUTED))
            .text_size(theme::rem(0.78))
            .line_height(theme::line_height(1.3, 0.78))
            .child(text)
    };
    div().flex().gap(theme::rem(0.4)).child(swatch).child(
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .children(line.lines.into_iter().map(text))
            .children(line.hp_note.then(|| text(HP_CHECK_NOTE.to_string()))),
    )
}

/// A section of the inspector: a rule above it and the usual padding.
fn section() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::rem(0.3))
        .border_t_1()
        .border_color(rgb_hex(theme::INSPECTOR_RULE))
        .pt(theme::rem(0.5))
}

/// A small muted explanation under a control.
fn hint(text: impl Into<SharedString>) -> Div {
    div()
        .text_color(rgb_hex(theme::TEXT_MUTED))
        .text_size(theme::rem(0.72))
        .line_height(theme::line_height(1.3, 0.72))
        .child(text.into())
}

/// Sets (`Some(ids)`) or clears (`None`) the slots an instance is limited to.
fn set_only_slots(state: &Entity<AppState>, mit_id: &str, only: Option<Vec<String>>, cx: &mut App) {
    state.update(cx, |s, cx| {
        s.edit(cx, |store, _| {
            store.update_mitigation_instance(
                mit_id,
                MitInstancePatch {
                    only_slot_ids: Some(only),
                    ..Default::default()
                },
            )
        });
    });
}

/// Runs `f` on the selected instance's inspector context; `None` when the instance is gone.
fn with_context<R>(
    app: &AppState,
    mit_id: &str,
    f: impl FnOnce(&InspectorContext<'_, '_>, &MitigationInstance) -> R,
) -> Option<R> {
    let timeline = app.timeline()?;
    let mit = timeline
        .mitigation_instances
        .iter()
        .find(|m| m.id == mit_id)?;
    let evaluation = app.evaluation();
    let lookup = |id: &str| get_mit_by_id(id);
    let cx = InspectorContext {
        mits: &timeline.mitigation_instances,
        roster: &timeline.roster,
        evaluation: &evaluation,
        lookup: &lookup,
        resources: &resources_for_job,
    };
    Some(f(&cx, mit))
}

// ─── Children ────────────────────────────────────────────────────────────────

/// One row per charge of one gated child type of the selected parent.
fn child_slot_list(
    state: &Entity<AppState>,
    parent: &MitigationInstance,
    parent_type: &MitigationType,
    child_type: &MitigationType,
    parent_window: &ParentWindow,
    all_mits: &[MitigationInstance],
    lane_duration_sec: f64,
) -> impl IntoElement {
    let instances: Vec<&MitigationInstance> = all_mits
        .iter()
        .filter(|m| {
            m.type_id == child_type.id && m.parent_instance_id.as_deref() == Some(&parent.id)
        })
        .collect();
    // Every child of this parent, of any type: they should not share a second.
    let siblings: Vec<MitigationInstance> = all_mits
        .iter()
        .filter(|m| m.parent_instance_id.as_deref() == Some(&parent.id))
        .cloned()
        .collect();
    let add_time = |row: usize| {
        child_add_time(
            &ChildAddArgs {
                parent,
                parent_type,
                child_type,
                parent_window,
                siblings: &siblings,
                fight_duration_sec: lane_duration_sec,
            },
            row as u32,
            None,
        )
    };

    let mut rows = Vec::new();
    for row in 0..child_type.max_charges as usize {
        let inst = instances
            .iter()
            .find(|m| m.charge_row.unwrap_or(0.0) == row as f64);
        let label = if child_type.max_charges > 1 {
            format!("{} #{}", child_type.name, row + 1)
        } else {
            child_type.name.clone()
        };
        let row_id = ElementId::from(SharedString::from(format!(
            "child-slot-{}-{}-{row}",
            parent.id, child_type.id
        )));
        let li = div()
            .flex()
            .items_center()
            .gap(theme::rem(0.4))
            .text_size(theme::rem(0.78))
            .line_height(theme::line_height(0.0, 0.78));
        let state = state.clone();
        rows.push(match inst {
            Some(inst) => {
                let active_end = inst.effect_time + child_type.duration_seconds;
                let inst_id = inst.id.clone();
                li.text_color(rgb_hex(theme::TEXT_TOGGLE))
                    .child(div().min_w_0().truncate().child(label))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb_hex(theme::TEXT_CAPTION))
                            .text_size(theme::rem(0.72))
                            .line_height(theme::line_height(0.0, 0.72))
                            .child(format!("@ {}", seconds_to_timecode(inst.effect_time))),
                    )
                    .when(child_type.duration_seconds > 0.0, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_color(rgb_hex(theme::TEXT_MUTED))
                                .text_size(theme::rem(0.7))
                                .line_height(theme::line_height(0.0, 0.7))
                                .italic()
                                .child(format!(
                                    "({}–{})",
                                    seconds_to_timecode(inst.effect_time),
                                    seconds_to_timecode(active_end)
                                )),
                        )
                    })
                    .child(div().flex_none().ml_auto().child(
                        delete_glyph(row_id).tooltip("Remove this child").on_click(
                            move |_, _, cx| {
                                state.update(cx, |s, cx| {
                                    s.edit(cx, |store, _| {
                                        store.remove_mitigation_instance(&inst_id)
                                    });
                                });
                            },
                        ),
                    ))
                    .into_any_element()
            }
            None => {
                let time = add_time(row);
                let button = AppButton::new(row_id, ButtonLook::Kind(ButtonKind::DashedAdd))
                    .label(format!("+ Add {label}"))
                    .disabled(time.is_none())
                    .tooltip(match time {
                        Some(t) => format!("Adds it at {}", seconds_to_timecode(t)),
                        None => "No room for it in the cast's window".to_string(),
                    });
                match time {
                    Some(effect_time) => {
                        let input = MitInstanceInput {
                            type_id: child_type.id.clone(),
                            player_slot_id: parent.player_slot_id.clone(),
                            effect_time,
                            target_slot_ids: Vec::new(),
                            parent_instance_id: Some(parent.id.clone()),
                            charge_row: Some(row as u32),
                            held_duration_seconds: None,
                        };
                        button.on_click(move |_, _, cx| {
                            let input = input.clone();
                            state.update(cx, |s, cx| {
                                let _ = s.edit(cx, |store, _| store.add_mitigation_instance(input));
                            });
                        })
                    }
                    None => button,
                }
                .into_any_element()
            }
        });
    }
    div().flex().flex_col().gap(theme::rem(0.2)).children(rows)
}

// ─── Hold duration ───────────────────────────────────────────────────────────

/// What [`HeldDurationField`] derives from the document for one held mit.
struct HeldInfo {
    floor: f64,
    max_hold: f64,
    stored_active: f64,
    /// The truncation-aware hold the bar shows.
    effective_hold: f64,
}

fn held_info(app: &AppState, mit_id: &str) -> Option<HeldInfo> {
    let timeline = app.timeline()?;
    let mit = timeline
        .mitigation_instances
        .iter()
        .find(|m| m.id == mit_id)?;
    let ty = get_mit_by_id(&mit.type_id)?;
    let floor = ty.min_duration_seconds.unwrap_or(0.0);
    let ceiling = ty.duration_seconds;
    let stored_active = instance_active_duration_seconds(ty, Some(mit));
    // When truncated, the visible active window = min(stored,
    // dispelled_at − effect_time). Clamp at the floor so an extreme truncation never
    // reports a negative hold.
    let dispelled_at = app
        .evaluation()
        .per_instance
        .get(mit_id)
        .and_then(|s| s.dispelled_at);
    let effective_active = match dispelled_at {
        Some(d) => floor.max(stored_active.min(d - mit.effect_time)),
        None => stored_active,
    };
    Some(HeldInfo {
        floor,
        max_hold: ceiling - floor,
        stored_active,
        effective_hold: effective_active - floor,
    })
}

/// Numeric editor for held-ability hold time: the seconds the player keeps the ability
/// channeled before releasing. The stored `held_duration_seconds` is the TOTAL active window
/// length; the field translates to/from hold time at the edges (hold = active − min duration).
/// Like a number input, every parseable change commits at once and the
/// shown value re-syncs from the document after each render (a value above the truncation
/// point snaps back; an unparseable draft reverts).
struct HeldDurationField {
    state: Entity<AppState>,
    mit_id: String,
    input: Entity<InputState>,
    /// Guards `set_value` calls made by the field itself.
    syncing: bool,
    /// The pointer is over the field (the spin buttons show then).
    hovered: bool,
    _subs: Vec<Subscription>,
}

impl HeldDurationField {
    fn new(mit_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, state_sub) = observe_state(cx);
        let input = cx.new(|cx| InputState::new(window, cx));
        let input_sub = cx.subscribe_in(&input, window, Self::on_input_event);
        Self {
            state,
            mit_id,
            input,
            syncing: false,
            hovered: false,
            _subs: vec![state_sub, input_sub],
        }
    }

    fn on_input_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.syncing || !matches!(event, InputEvent::Change) {
            return;
        }
        let draft = input.read(cx).value();
        if let Some(parsed) = parse_int_prefix(&draft) {
            self.commit(parsed, cx);
        }
        cx.notify();
    }

    /// Clamps the hold to `0..=max_hold`, translates to the active window and stores it if it
    /// differs from the stored one.
    fn commit(&mut self, parsed: f64, cx: &mut Context<Self>) {
        let Some(info) = held_info(self.state.read(cx), &self.mit_id) else {
            return;
        };
        let clamped_hold = parsed.min(info.max_hold).max(0.0);
        let new_active = clamped_hold + info.floor;
        if new_active != info.stored_active {
            let id = self.mit_id.clone();
            self.state.update(cx, |s, cx| {
                s.edit(cx, |store, _| {
                    store.update_mitigation_instance(
                        &id,
                        MitInstancePatch {
                            held_duration_seconds: Some(new_active),
                            ..Default::default()
                        },
                    )
                });
            });
        }
    }

    /// ArrowUp / ArrowDown change the hold by `delta` (1 per step).
    fn step(&mut self, delta: f64, cx: &mut Context<Self>) {
        let Some(info) = held_info(self.state.read(cx), &self.mit_id) else {
            return;
        };
        let current = parse_int_prefix(&self.input.read(cx).value()).unwrap_or(info.effective_hold);
        self.commit(current + delta, cx);
        cx.notify();
    }
}

/// Spin buttons of the number field: a 15x20 `#2c2c2c` block at the right of the content box
/// with a `#9f9f9f` up and down triangle, shown while the input is hovered or focused. The
/// upper half steps up, the lower half down.
fn spin_buttons(
    id: &'static str,
    on_step: impl Fn(f64, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let half = |suffix: &'static str, delta: f64, top: bool| {
        let on_step = on_step.clone();
        div()
            .id((ElementId::from(id), suffix))
            .absolute()
            .left_0()
            .right_0()
            .h(px(10.))
            .when(top, |d| d.top_0())
            .when(!top, |d| d.bottom_0())
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
            .on_click(move |_, window, cx| on_step(delta, window, cx))
    };
    div()
        .absolute()
        .top(theme::rem(0.1))
        .right(theme::rem(0.3))
        .w(px(15.))
        .h(px(20.))
        .bg(rgb_hex(theme::SPIN_BUTTON_BG))
        .child(
            canvas(
                |_, _, _| (),
                |bounds, _, window, _| {
                    let colour = rgb_hex(theme::SPIN_BUTTON_ARROW);
                    let (left, top) = (bounds.left(), bounds.top());
                    let triangle = |apex_y: f32, base_y: f32| {
                        let mut path = PathBuilder::fill();
                        path.move_to(point(left + px(7.5), top + px(apex_y)));
                        path.line_to(point(left + px(12.0), top + px(base_y)));
                        path.line_to(point(left + px(3.0), top + px(base_y)));
                        path.close();
                        path.build()
                    };
                    for path in [triangle(1.0, 7.0), triangle(19.0, 13.0)]
                        .into_iter()
                        .flatten()
                    {
                        window.paint_path(path, colour);
                    }
                },
            )
            .absolute()
            .size_full(),
        )
        .child(half("up", 1.0, true))
        .child(half("down", -1.0, false))
}

impl Render for HeldDurationField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(info) = held_info(self.state.read(cx), &self.mit_id) else {
            return div().into_any_element();
        };
        // Controlled input: re-sync the text with the document after every change.
        let draft = self.input.read(cx).value();
        if parse_int_prefix(&draft) != Some(info.effective_hold) {
            self.syncing = true;
            let text = format_number(info.effective_hold);
            self.input.update(cx, |s, cx| s.set_value(text, window, cx));
            self.syncing = false;
        }

        let input_handle = gpui::Focusable::focus_handle(self.input.read(cx), cx);
        let focused = input_handle.is_focused(window);
        let spin = {
            let this = cx.weak_entity();
            let handle = input_handle.clone();
            spin_buttons("mit-inspector-held-spin", move |delta, window, cx| {
                window.focus(&handle, cx);
                this.update(cx, |this, cx| this.step(delta, cx)).ok();
            })
        };
        let field = div()
            .id("mit-inspector-held-input")
            .relative()
            .flex()
            .items_center()
            .w(theme::rem(4.0))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgb_hex(theme::BORDER))
            .bg(rgb_hex(theme::BG_FIELD))
            .pl(theme::rem(0.3) + px(1.))
            .pr(theme::rem(0.3))
            .py(theme::rem(0.1))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.hovered != *hovered {
                    this.hovered = *hovered;
                    cx.notify();
                }
            }))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "up" => this.step(1.0, cx),
                    "down" => this.step(-1.0, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                Input::new(&self.input)
                    .appearance(false)
                    .text_color(rgb_hex(theme::TEXT))
                    .text_size(theme::rem(1.0))
                    .line_height(theme::line_height(0.0, 1.0))
                    .p_0()
                    .h_auto(),
            )
            .when(self.hovered || focused, |d| d.child(spin))
            .when(focused, |d| d.child(focus::focus_ring(theme::RADIUS_SM)));

        div()
            .flex()
            .items_center()
            .gap(theme::rem(0.4))
            .border_t_1()
            .border_color(rgb_hex(theme::INSPECTOR_RULE))
            .pt(theme::rem(0.5))
            .child(
                div()
                    .id("mit-inspector-held-label")
                    .child(caption(
                        window,
                        "Hold duration",
                        0.04,
                        0.72,
                        FontWeight::NORMAL,
                        theme::TEXT_CAPTION,
                    ))
                    .on_click(move |_, window, cx| window.focus(&input_handle, cx)),
            )
            .child(field)
            .child(
                div()
                    .text_color(rgb_hex(theme::TEXT_MUTED))
                    .text_size(theme::rem(0.72))
                    .line_height(theme::line_height(0.0, 0.72))
                    .child(format!("0–{}s", format_number(info.max_hold))),
            )
            .into_any_element()
    }
}

// ─── Ends early at ───────────────────────────────────────────────────────────

/// "Ends early at": a fight-clock time field. It shows where the cast ends (muted) until
/// the planner sets an earlier end; an empty field or Reset goes back to the natural end,
/// and a time at or before the cast or at or after its end changes nothing the store keeps.
/// The shown time is re-read from the document after every change.
struct EndsEarlyField {
    state: Entity<AppState>,
    mit_id: String,
    time: Entity<TimecodeField>,
    _subs: Vec<Subscription>,
}

impl EndsEarlyField {
    fn new(mit_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, state_sub) = observe_state(cx);
        let time = cx.new(|cx| {
            TimecodeField::new_timecode(0.0, FieldLook::InstanceTimecode, window, cx).on_clear()
        });
        let time_sub =
            cx.subscribe_in(
                &time,
                window,
                |this, _, ev: &DraftEvent<f64>, _, cx| match ev {
                    DraftEvent::Commit(t) => this.commit(Some(*t), cx),
                    DraftEvent::Clear => this.commit(None, cx),
                },
            );
        Self {
            state,
            mit_id,
            time,
            _subs: vec![state_sub, time_sub],
        }
    }

    /// Stores the early end for the typed fight-clock time, or clears it.
    fn commit(&mut self, typed: Option<f64>, cx: &mut Context<Self>) {
        let Some(offset) = with_context(self.state.read(cx), &self.mit_id, |_, mit| {
            typed.map(|t| early_end_offset(mit, t))
        }) else {
            return;
        };
        let id = self.mit_id.clone();
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| {
                store.update_mitigation_instance(
                    &id,
                    MitInstancePatch {
                        end_after_seconds: Some(offset),
                        ..Default::default()
                    },
                )
            });
        });
    }
}

impl Render for EndsEarlyField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(control) =
            with_context(self.state.read(cx), &self.mit_id, |c, m| c.ends_early(m)).flatten()
        else {
            return div().into_any_element();
        };
        if *self.time.read(cx).value() != control.time {
            self.time
                .update(cx, |f, cx| f.set_value(control.time, window, cx));
        }
        let muted = (!control.is_set).then(|| rgb_hex(theme::TEXT_MUTED));
        self.time.update(cx, |f, cx| f.set_text_color(muted, cx));

        let this = cx.weak_entity();
        section()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme::rem(0.4))
                    .child(caption(
                        window,
                        "Ends early at",
                        0.04,
                        0.72,
                        FontWeight::NORMAL,
                        theme::TEXT_CAPTION,
                    ))
                    .child(self.time.clone())
                    .when(control.is_set, |d| {
                        d.child(
                            AppButton::new(
                                "mit-inspector-ends-early-reset",
                                ButtonLook::Kind(ButtonKind::Link(ButtonSize::Compact)),
                            )
                            .label("Reset")
                            .on_click(move |_, _, cx| {
                                this.update(cx, |this, cx| this.commit(None, cx)).ok();
                            }),
                        )
                    }),
            )
            .children(control.hint.map(hint))
            .into_any_element()
    }
}

// ─── Amount to spend ─────────────────────────────────────────────────────────

/// The number field of a type with an amount rule ("Faerie Gauge to spend"). The shown
/// value is re-read from the document, where the store has rounded it into the rule; an
/// empty or unparseable entry restores the previous value.
struct AmountField {
    state: Entity<AppState>,
    mit_id: String,
    number: Entity<NumberField>,
    _subs: Vec<Subscription>,
}

impl AmountField {
    fn new(mit_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, state_sub) = observe_state(cx);
        let number = cx
            .new(|cx| NumberField::new_number(0.0, None, FieldLook::InstanceTimecode, window, cx));
        let number_sub =
            cx.subscribe_in(&number, window, |this, _, ev: &DraftEvent<f64>, _, cx| {
                if let DraftEvent::Commit(n) = ev {
                    this.commit(*n, cx);
                }
            });
        Self {
            state,
            mit_id,
            number,
            _subs: vec![state_sub, number_sub],
        }
    }

    fn commit(&mut self, typed: f64, cx: &mut Context<Self>) {
        let id = self.mit_id.clone();
        let amount = amount_from_input(typed);
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| {
                store.update_mitigation_instance(
                    &id,
                    MitInstancePatch {
                        amount: Some(Some(amount)),
                        ..Default::default()
                    },
                )
            });
        });
    }
}

impl Render for AmountField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(control) =
            with_context(self.state.read(cx), &self.mit_id, |c, m| c.amount(m)).flatten()
        else {
            return div().into_any_element();
        };
        let value = f64::from(control.value);
        if *self.number.read(cx).value() != value {
            self.number
                .update(cx, |f, cx| f.set_value(value, window, cx));
        }
        section()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme::rem(0.4))
                    .child(caption(
                        window,
                        &control.label,
                        0.04,
                        0.72,
                        FontWeight::NORMAL,
                        theme::TEXT_CAPTION,
                    ))
                    .child(self.number.clone())
                    .child(
                        div()
                            .text_color(rgb_hex(theme::TEXT_MUTED))
                            .text_size(theme::rem(0.72))
                            .line_height(theme::line_height(0.0, 0.72))
                            .child(control.range_text()),
                    ),
            )
            .into_any_element()
    }
}
