//! One placement of the expanded type: the phase chip, the timecode field, the delete button
//! and the override gear on the first line, the target chips (which open the target popover)
//! on the second. A multi-hit placement is still one row: its second line carries the hit
//! count and spacing, which unfold the series settings and one [`HitRow`] per hit.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui::{
    div, prelude::*, px, Context, Entity, FontWeight, IntoElement, MouseButton, Render,
    SharedString, Subscription, Window,
};

use ffxiv_timeline_core::{
    domain::{
        hit_series::{find_hit, series_shape, series_summary},
        phases::phase_label_for,
        tank_buster::picker_excluded_slot_ids,
        targeting::targeting_for_boss,
        types::{effective_type, BossInstanceOverrides, PlayerSlot},
    },
    logic::{
        boss_panel::{
            instance_time_for_update, instance_time_valid, tank_hits_valid, tank_spacing_valid,
        },
        target_picker::slot_label,
    },
    state::timeline_store::{BossInstancePatch, BossSeriesPatch},
};

use super::{
    add_placement::series_column,
    details::{DetailsChange, DetailsEditor},
    hit_row::HitRow,
    scroll::SidebarScroll,
};
use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{delete_glyph, AppButton, ButtonLook},
        fields::{DraftEvent, FieldLook, NumberField, TimecodeField},
        icons::{icon_inherit, IconName},
        panels::target_picker::{
            track_bounds, PressBounds, TargetPicker, TargetPickerProps, POPOVER_PRIORITY,
        },
        popover_fit::fit_popover,
        shared::{observe_state, JobIcon},
        text::letter_spaced,
        theme::{self, rgb_hex},
    },
};

/// The hit count and spacing of a listed series.
struct SeriesFields {
    hits: Entity<NumberField>,
    spacing: Entity<NumberField>,
    _subs: Vec<Subscription>,
}

pub struct InstanceRow {
    state: Entity<AppState>,
    instance_id: String,
    /// `Some(n)` inside the phase-grouped list: the row shows its phase pill.
    phase_ordinal: Option<usize>,
    time: Entity<TimecodeField>,
    /// The live fight length for the field's `validate` (the closure outlives renders).
    fight: Rc<Cell<f64>>,
    /// The target popover, while it is open.
    picker: Option<Entity<TargetPicker>>,
    /// The target chips, which the open popover treats as inside.
    retarget_bounds: PressBounds,
    /// The label and "This placement only" editor, while the row is expanded.
    details: Option<(Entity<DetailsEditor>, Subscription)>,
    /// Whether the series settings and hits of a multi-hit placement are listed.
    hits_open: bool,
    /// The hit count and spacing fields, while the series is listed.
    series_fields: Option<SeriesFields>,
    hit_rows: HashMap<String, Entity<HitRow>>,
    scroll: Rc<SidebarScroll>,
    _subs: Vec<Subscription>,
}

impl InstanceRow {
    pub fn new(
        instance_id: String,
        scroll: Rc<SidebarScroll>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (state, state_sub) = observe_state(cx);
        let (effect_time, fight_sec) = state
            .read(cx)
            .timeline()
            .map(|t| {
                let time = t
                    .boss_ability_instances
                    .iter()
                    .find(|i| i.id == instance_id)
                    .map_or(0.0, |i| i.effect_time);
                (time, t.metadata.fight_duration_sec)
            })
            .unwrap_or((0.0, 0.0));
        let fight = Rc::new(Cell::new(fight_sec));
        let time = cx.new(|cx| {
            let fight = fight.clone();
            TimecodeField::new_timecode(effect_time, FieldLook::InstanceTimecode, window, cx)
                .width(56.)
                .validate(move |n| instance_time_valid(*n, fight.get()))
        });
        let time_sub = cx.subscribe_in(&time, window, |this, _, ev: &DraftEvent<f64>, _, cx| {
            if let DraftEvent::Commit(n) = ev {
                this.commit_time(*n, cx);
            }
        });
        Self {
            state,
            instance_id,
            phase_ordinal: None,
            time,
            fight,
            picker: None,
            retarget_bounds: Rc::new(Cell::new(Default::default())),
            details: None,
            hits_open: false,
            series_fields: None,
            hit_rows: HashMap::new(),
            scroll,
            _subs: vec![state_sub, time_sub],
        }
    }

    pub fn set_phase_ordinal(&mut self, ordinal: Option<usize>, cx: &mut Context<Self>) {
        if self.phase_ordinal != ordinal {
            self.phase_ordinal = ordinal;
            cx.notify();
        }
    }

    /// Sets the effect time to `n`, clamped to `0..=fight`.
    fn commit_time(&mut self, n: f64, cx: &mut Context<Self>) {
        let id = self.instance_id.clone();
        let time = instance_time_for_update(n, self.fight.get());
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| {
                store.update_boss_ability_instance(
                    &id,
                    BossInstancePatch {
                        effect_time: Some(time),
                        ..Default::default()
                    },
                )
            });
        });
    }

    fn select(&self, cx: &mut Context<Self>) {
        let id = self.instance_id.clone();
        self.state
            .update(cx, |s, cx| s.select_boss_instance(&id, cx));
    }

    fn remove(&self, cx: &mut Context<Self>) {
        let id = self.instance_id.clone();
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| store.remove_boss_ability_instance(&id));
        });
    }
}

/// The phase pill of a placement row (`P2`, `I1`).
fn phase_pill(window: &Window, label: String) -> impl IntoElement {
    div()
        .flex_none()
        .px(theme::rem(0.3))
        .py(theme::rem(0.05))
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(rgb_hex(theme::SELECTION_BORDER))
        .bg(rgb_hex(theme::BG_SELECTED))
        .text_color(rgb_hex(theme::TEXT_LINK))
        .text_size(theme::rem(0.65))
        .line_height(theme::line_height(0.0, 0.65))
        .font_weight(FontWeight::BOLD)
        .child(letter_spaced(window, label, 0.04, 0.65, FontWeight::BOLD))
}

/// Chips shown for the picked targets before the rest collapse into `+N`.
const MAX_TARGET_CHIPS: usize = 3;

/// The picked slots as roster indices, in roster order: the first `max_shown` of them, and
/// how many more there are.
fn picked_chips(
    roster: &[PlayerSlot],
    selection: &[String],
    max_shown: usize,
) -> (Vec<usize>, usize) {
    let picked: Vec<usize> = roster
        .iter()
        .enumerate()
        .filter(|(_, slot)| selection.contains(&slot.id))
        .map(|(i, _)| i)
        .collect();
    let extra = picked.len().saturating_sub(max_shown);
    (picked.into_iter().take(max_shown).collect(), extra)
}

/// The target chips: the picked slots' job icons, or an amber "Unset" while targets are
/// missing. Clicking opens the target popover.
pub(super) fn target_chips(
    roster: &[PlayerSlot],
    selection: &[String],
    complete: bool,
) -> gpui::Stateful<gpui::Div> {
    let (shown, extra) = picked_chips(roster, selection, MAX_TARGET_CHIPS);
    let missing = selection.is_empty() && !complete;
    let border = if missing {
        rgb_hex(theme::WARNING).opacity(0.7)
    } else {
        rgb_hex(theme::BORDER_FIELD)
    };
    let hidden: Vec<String> = roster
        .iter()
        .filter(|slot| selection.contains(&slot.id))
        .skip(MAX_TARGET_CHIPS)
        .map(slot_label)
        .collect();
    div()
        .id("boss-instance-targets")
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .h(px(22.))
        .px(theme::rem(0.25))
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(border)
        .bg(rgb_hex(theme::BG_FIELD))
        .cursor_pointer()
        .hover(|s| s.border_color(rgb_hex(theme::SELECTION_BORDER_STRONG)))
        .tooltip(|window, cx| {
            gpui_component::tooltip::Tooltip::new("Change targets").build(window, cx)
        })
        .children(shown.into_iter().map(|i| {
            let slot = &roster[i];
            JobIcon::new(SharedString::from(format!("target-chip-{i}")), slot.job)
                .size(px(15.))
                .title(slot_label(slot))
        }))
        .when(extra > 0, |d| {
            let title = SharedString::from(hidden.join(", "));
            d.child(
                div()
                    .id("target-chip-more")
                    .text_size(theme::rem(0.68))
                    .text_color(rgb_hex(theme::TEXT_SUBTLE))
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(title.clone()).build(window, cx)
                    })
                    .child(format!("+{extra}")),
            )
        })
        .when(missing, |d| {
            d.child(icon_inherit(IconName::Caution, px(13.)).text_color(rgb_hex(theme::WARNING)))
                .child(
                    div()
                        .text_size(theme::rem(0.68))
                        .text_color(rgb_hex(theme::WARNING))
                        .child("Unset"),
                )
        })
        .when(!missing && selection.is_empty(), |d| {
            d.child(
                div()
                    .text_size(theme::rem(0.68))
                    .text_color(rgb_hex(theme::TEXT_SUBTLE))
                    .child("Targets"),
            )
        })
        .when(!missing && !complete, |d| {
            d.child(icon_inherit(IconName::Caution, px(13.)).text_color(rgb_hex(theme::WARNING)))
        })
}

impl Render for InstanceRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(timeline) = self.state.read(cx).timeline() else {
            return div().into_any_element();
        };
        let Some(instance) = timeline
            .boss_ability_instances
            .iter()
            .find(|i| i.id == self.instance_id)
        else {
            return div().into_any_element();
        };
        let Some(ty) = timeline
            .boss_ability_types
            .iter()
            .find(|t| t.id == instance.type_id)
        else {
            return div().into_any_element();
        };
        let effective = effective_type(instance, ty);
        let targeting = targeting_for_boss(instance, &effective);
        let shape = series_shape(instance);
        let has_overrides = !instance.overrides.is_empty() || instance.label.is_some();
        let phase_label = self
            .phase_ordinal
            .and_then(|_| phase_label_for(instance.effect_time, &timeline.phases))
            .map(|label| label.prefix());
        if let Some((editor, _)) = &self.details {
            let overrides = instance.overrides.clone();
            let label = instance.label.clone();
            editor.update(cx, |e, cx| {
                e.set_context(ty, &overrides, label.as_deref(), window, cx)
            });
        }
        let selected = self.state.read(cx).selected_instance().is_some_and(|s| {
            find_hit(&timeline.boss_ability_instances, &s.id)
                .is_some_and(|h| h.instance.id == self.instance_id)
        });
        self.fight.set(timeline.metadata.fight_duration_sec);
        if *self.time.read(cx).value() != instance.effect_time {
            let value = instance.effect_time;
            self.time.update(cx, |f, cx| f.set_value(value, window, cx));
        }
        self.sync_series(
            shape.as_ref().map(|s| (s.hits, s.hit_spacing_sec)),
            window,
            cx,
        );

        // The picker keeps following the document while it is open.
        if let Some(picker) = &self.picker {
            if targeting.max_count == 0 {
                self.picker = None;
            } else {
                let props = self.picker_props(
                    timeline.roster.to_vec(),
                    targeting.selection.clone(),
                    targeting.min_count,
                    targeting.max_count,
                    picker_excluded_slot_ids(&effective, &timeline.roster),
                    cx,
                );
                picker.update(cx, |p, cx| p.set_props(props, cx));
            }
        }

        let this = cx.weak_entity();
        let retarget = (targeting.max_count > 0).then(|| {
            let this = this.clone();
            div()
                .relative()
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(track_bounds(self.retarget_bounds.clone()))
                .child(
                    target_chips(
                        &timeline.roster,
                        &targeting.selection,
                        targeting.is_complete,
                    )
                    .on_click(move |_, window, cx| {
                        this.update(cx, |row, cx| row.toggle_retarget(window, cx))
                            .ok();
                    }),
                )
        });
        let overrides_toggle = {
            let this = this.clone();
            div()
                .relative()
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    AppButton::new(
                        "boss-instance-overrides",
                        ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Compact)),
                    )
                    .icon(IconName::Gear)
                    .tooltip("Label and values for this placement")
                    .on_click(move |_, window, cx| {
                        this.update(cx, |row, cx| row.toggle_details(window, cx))
                            .ok();
                    }),
                )
                .when(has_overrides, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(-2.))
                            .right(px(-2.))
                            .size(px(7.))
                            .rounded_full()
                            .bg(rgb_hex(theme::SELECTION)),
                    )
                })
        };
        let delete = {
            let this = this.clone();
            div()
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    delete_glyph("boss-instance-delete")
                        .tooltip(if shape.is_some() {
                            "Delete this placement and all its hits"
                        } else {
                            "Delete this placement"
                        })
                        .on_click(move |_, _, cx| {
                            this.update(cx, |row, cx| row.remove(cx)).ok();
                        }),
                )
        };

        // What follows the target chips: the hit summary that unfolds the series, or the
        // placement's label.
        let hits_open = self.hits_open;
        let summary = shape.map(|shape| {
            let this = this.clone();
            div()
                .id("boss-instance-hits-toggle")
                .flex_grow(1.0)
                .min_w(theme::rem(4.))
                .max_w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(theme::rem(0.72))
                .line_height(theme::line_height(0.0, 0.72))
                .text_color(rgb_hex(theme::TEXT_LINK))
                .cursor_pointer()
                .tooltip(|window, cx| {
                    gpui_component::tooltip::Tooltip::new("Show the hits").build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    this.update(cx, |row, cx| row.toggle_hits(cx)).ok();
                })
                .child(format!(
                    "{} {}",
                    if hits_open { "\u{25be}" } else { "\u{25b8}" },
                    series_summary(&shape)
                ))
        });
        let label_line = instance
            .label
            .clone()
            .filter(|_| summary.is_none())
            .map(|l| {
                div()
                    .flex_grow(1.0)
                    .min_w(theme::rem(4.))
                    .max_w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(theme::rem(0.72))
                    .line_height(theme::line_height(0.0, 0.72))
                    .text_color(rgb_hex(theme::TEXT_MUTED))
                    .child(SharedString::from(l))
            });
        // The phase chip, time and the gear / delete buttons stay on the first line (delete at
        // the top right); the target chips and the summary wrap below when space runs out.
        let body = div()
            .id("boss-instance-row-body")
            .flex()
            .items_start()
            .gap(theme::rem(0.4))
            .px(theme::rem(0.4))
            .py(theme::rem(0.3))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.select(cx)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_x(theme::rem(0.4))
                    .gap_y(theme::rem(0.3))
                    .when_some(phase_label, |d, label| d.child(phase_pill(window, label)))
                    .child(
                        div()
                            .flex_none()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(self.time.clone()),
                    )
                    .children(retarget)
                    .children(summary)
                    .children(label_line),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::rem(0.3))
                    .child(overrides_toggle)
                    .child(delete),
            );

        let ring = gpui::BoxShadow {
            color: rgb_hex(theme::SELECTION).opacity(0.4),
            offset: gpui::point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: false,
        };
        let popover = self.picker.clone().map(|picker| {
            fit_popover(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top_full()
                    .mt(px(4.))
                    .flex()
                    .justify_end()
                    .child(picker),
                POPOVER_PRIORITY,
            )
        });
        let hits_section = (hits_open && shape.is_some())
            .then(|| self.hits_section(instance, window, cx))
            .flatten();
        div()
            .id(SharedString::from(format!(
                "boss-instance-row-{}",
                self.instance_id
            )))
            .relative()
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(gpui::transparent_black())
            .bg(rgb_hex(theme::BG_POPOVER))
            // The selected border wins over the hover border.
            .when(!selected, |d| {
                d.hover(|s| s.border_color(rgb_hex(theme::BORDER_FIELD)))
            })
            .when(selected, |d| {
                d.border_color(rgb_hex(theme::SELECTION)).shadow(vec![ring])
            })
            .child(self.scroll.row_probe(self.instance_id.clone()))
            .child(body)
            .children(hits_section)
            .children(self.details_section())
            .children(popover)
            .into_any_element()
    }
}

impl InstanceRow {
    fn picker_props(
        &self,
        roster: Vec<ffxiv_timeline_core::domain::types::PlayerSlot>,
        selection: Vec<String>,
        min: usize,
        max: usize,
        excluded: Vec<String>,
        cx: &mut Context<Self>,
    ) -> TargetPickerProps {
        let this = cx.weak_entity();
        TargetPickerProps {
            roster,
            selected_ids: selection,
            max_selections: max,
            min_selections: Some(min),
            excluded_slot_ids: excluded,
            on_change: {
                let this = this.clone();
                Rc::new(move |ids, _, cx| {
                    this.update(cx, |row, cx| row.set_targets(ids, cx)).ok();
                })
            },
            on_close: Rc::new(move |_, cx| {
                this.update(cx, |row, cx| {
                    if row.picker.take().is_some() {
                        cx.notify();
                    }
                })
                .ok();
            }),
            dismiss_on_outside_click: true,
        }
    }

    /// Expands or collapses the label and override editor.
    fn toggle_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select(cx);
        if self.details.take().is_some() {
            cx.notify();
            return;
        }
        let Some(timeline) = self.state.read(cx).timeline() else {
            return;
        };
        let Some(instance) = timeline
            .boss_ability_instances
            .iter()
            .find(|i| i.id == self.instance_id)
        else {
            return;
        };
        let Some(ty) = timeline
            .boss_ability_types
            .iter()
            .find(|t| t.id == instance.type_id)
        else {
            return;
        };
        let editor = cx.new(|cx| {
            DetailsEditor::new(
                ty,
                &instance.overrides,
                instance.label.as_deref(),
                (
                    "This placement only",
                    if instance.series.is_some() {
                        "Each hit can override these in its own row."
                    } else {
                        "Overrides apply to this placement only."
                    },
                ),
                window,
                cx,
            )
        });
        let sub = cx.subscribe(&editor, |this, _, ev: &DetailsChange, cx| match ev {
            DetailsChange::Overrides(overrides) => this.set_overrides(overrides.clone(), cx),
            DetailsChange::Label(label) => this.set_label(label.clone(), cx),
        });
        self.details = Some((editor, sub));
        cx.notify();
    }

    /// Replaces the instance's overrides (one undo step).
    fn set_overrides(&mut self, overrides: BossInstanceOverrides, cx: &mut Context<Self>) {
        self.patch(
            BossInstancePatch {
                overrides: Some(overrides),
                ..Default::default()
            },
            cx,
        );
    }

    /// Sets the placement's label; blank clears it.
    fn set_label(&mut self, label: String, cx: &mut Context<Self>) {
        self.patch(
            BossInstancePatch {
                label: Some(label),
                ..Default::default()
            },
            cx,
        );
    }

    fn patch(&mut self, patch: BossInstancePatch, cx: &mut Context<Self>) {
        let id = self.instance_id.clone();
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| {
                store.update_boss_ability_instance(&id, patch)
            });
        });
    }

    /// The expanded label and "This placement only" section under the row.
    fn details_section(&self) -> Option<gpui::Div> {
        let (editor, _) = self.details.as_ref()?;
        Some(
            div()
                .mx(theme::rem(0.4))
                .mb(theme::rem(0.4))
                .pt(theme::rem(0.3))
                .border_t_1()
                .border_color(rgb_hex(theme::BORDER_SUBTLE))
                .child(editor.clone()),
        )
    }

    /// Unfolds or folds the hits of a series.
    fn toggle_hits(&mut self, cx: &mut Context<Self>) {
        self.hits_open = !self.hits_open;
        self.select(cx);
        cx.notify();
    }

    /// Keeps the series fields in step with the placement: they exist while it has a
    /// series, and show its count and spacing (`shape` is those two).
    fn sync_series(
        &mut self,
        shape: Option<(usize, f64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((hits, spacing)) = shape else {
            self.series_fields = None;
            self.hit_rows.clear();
            return;
        };
        if self.series_fields.is_none() {
            let hits_field = cx.new(|cx| {
                NumberField::new_number(hits as f64, None, FieldLook::TypeField, window, cx)
                    .validate(|n| tank_hits_valid(*n))
            });
            let spacing_field = cx.new(|cx| {
                NumberField::new_number(spacing, None, FieldLook::TypeField, window, cx)
                    .validate(|n| tank_spacing_valid(*n))
            });
            let subs = vec![
                cx.subscribe_in(
                    &hits_field,
                    window,
                    |this, _, ev: &DraftEvent<f64>, _, cx| {
                        if let DraftEvent::Commit(n) = ev {
                            this.patch_series(
                                BossSeriesPatch {
                                    hits: Some(*n as u8),
                                    ..Default::default()
                                },
                                cx,
                            );
                        }
                    },
                ),
                cx.subscribe_in(
                    &spacing_field,
                    window,
                    |this, _, ev: &DraftEvent<f64>, _, cx| {
                        if let DraftEvent::Commit(n) = ev {
                            this.patch_series(
                                BossSeriesPatch {
                                    hit_spacing_sec: Some(*n),
                                    ..Default::default()
                                },
                                cx,
                            );
                        }
                    },
                ),
            ];
            self.series_fields = Some(SeriesFields {
                hits: hits_field,
                spacing: spacing_field,
                _subs: subs,
            });
        }
        if let Some(fields) = &self.series_fields {
            if *fields.hits.read(cx).value() != hits as f64 {
                fields
                    .hits
                    .update(cx, |f, cx| f.set_value(hits as f64, window, cx));
            }
            if *fields.spacing.read(cx).value() != spacing {
                fields
                    .spacing
                    .update(cx, |f, cx| f.set_value(spacing, window, cx));
            }
        }
    }

    fn patch_series(&mut self, patch: BossSeriesPatch, cx: &mut Context<Self>) {
        let id = self.instance_id.clone();
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| store.update_boss_series(&id, patch));
        });
    }

    /// The unfolded series: its count and spacing, then one row per hit.
    fn hits_section(
        &mut self,
        instance: &ffxiv_timeline_core::domain::types::BossAbilityInstance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let fields = self.series_fields.as_ref()?;
        let series = instance.series.as_ref()?;
        let (hits, spacing) = (fields.hits.clone(), fields.spacing.clone());
        self.hit_rows
            .retain(|id, _| series.hits.iter().any(|h| &h.id == id));
        let mut rows = Vec::new();
        for (index, hit) in series.hits.iter().enumerate() {
            let id = if index == 0 {
                instance.id.clone()
            } else {
                hit.id.clone()
            };
            let row = self
                .hit_rows
                .entry(id.clone())
                .or_insert_with(|| cx.new(|cx| HitRow::new(id, index, window, cx)))
                .clone();
            rows.push(row);
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.3))
                .mx(theme::rem(0.4))
                .mb(theme::rem(0.4))
                .pt(theme::rem(0.3))
                .border_t_1()
                .border_color(rgb_hex(theme::BORDER_SUBTLE))
                .child(
                    div()
                        .flex()
                        .gap(theme::rem(0.4))
                        .child(series_column("Hits", hits))
                        .child(series_column("Spacing (s)", spacing)),
                )
                .children(rows),
        )
    }

    /// Sets the instance's target slots.
    fn set_targets(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let id = self.instance_id.clone();
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| {
                store.update_boss_ability_instance(
                    &id,
                    BossInstancePatch {
                        target_slot_ids: Some(ids),
                        ..Default::default()
                    },
                )
            });
        });
    }

    /// The target chips' click: select the row and toggle the popover.
    fn toggle_retarget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select(cx);
        if self.picker.take().is_some() {
            cx.notify();
            return;
        }
        let Some(timeline) = self.state.read(cx).timeline() else {
            return;
        };
        let Some(instance) = timeline
            .boss_ability_instances
            .iter()
            .find(|i| i.id == self.instance_id)
        else {
            return;
        };
        let Some(ty) = timeline
            .boss_ability_types
            .iter()
            .find(|t| t.id == instance.type_id)
        else {
            return;
        };
        let effective = effective_type(instance, ty);
        let targeting = targeting_for_boss(instance, &effective);
        if targeting.max_count == 0 {
            return;
        }
        let props = self.picker_props(
            timeline.roster.to_vec(),
            targeting.selection,
            targeting.min_count,
            targeting.max_count,
            picker_excluded_slot_ids(&effective, &timeline.roster),
            cx,
        );
        let exclude = self.retarget_bounds.clone();
        self.picker =
            Some(cx.new(|cx| TargetPicker::new(props, window, cx).exclude_press(exclude)));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffxiv_timeline_core::domain::types::JobOrUnset;

    fn roster(n: usize) -> Vec<PlayerSlot> {
        (0..n)
            .map(|i| PlayerSlot::new(format!("s{i}"), JobOrUnset::Unset))
            .collect()
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn chips_follow_roster_order_not_pick_order() {
        let (shown, extra) = picked_chips(&roster(8), &ids(&["s5", "s1", "s3"]), 4);
        assert_eq!(shown, vec![1, 3, 5]);
        assert_eq!(extra, 0);
    }

    #[test]
    fn chips_collapse_past_the_limit() {
        let all = ids(&["s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7"]);
        let (shown, extra) = picked_chips(&roster(8), &all, 4);
        assert_eq!(shown, vec![0, 1, 2, 3]);
        assert_eq!(extra, 4);
    }

    #[test]
    fn stale_selection_ids_make_no_chip() {
        let (shown, extra) = picked_chips(&roster(2), &ids(&["gone"]), 4);
        assert!(shown.is_empty());
        assert_eq!(extra, 0);
    }
}
