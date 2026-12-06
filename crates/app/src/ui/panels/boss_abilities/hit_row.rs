//! One hit of a multi-hit placement, listed under its row: the hit's offset from the
//! first hit, and its own label and values.

use std::{cell::Cell, rc::Rc};

use gpui::{
    div, prelude::*, px, Context, Entity, FontWeight, IntoElement, MouseButton, Render,
    SharedString, Subscription, Window,
};

use ffxiv_timeline_core::{
    domain::{
        hit_series::{find_hit, hit_offset, hits_of},
        tank_buster::picker_excluded_slot_ids,
        targeting::targeting_for_boss,
        types::{effective_type, BossInstanceOverrides},
    },
    state::timeline_store::SeriesHitPatch,
};

use super::{
    details::{DetailsChange, DetailsEditor},
    instance_row::target_chips,
};
use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        fields::{DraftEvent, FieldLook, NumberField},
        icons::IconName,
        panels::target_picker::{
            track_bounds, PressBounds, TargetPicker, TargetPickerProps, POPOVER_PRIORITY,
        },
        popover_fit::fit_popover,
        shared::observe_state,
        theme::{self, rgb_hex},
    },
};

pub struct HitRow {
    state: Entity<AppState>,
    /// The id of the hit (the placement's own id for the first one).
    hit_id: String,
    /// Position in the series, from 0.
    index: usize,
    /// Seconds after the first hit; the first hit has none.
    offset: Option<Entity<NumberField>>,
    details: Option<(Entity<DetailsEditor>, Subscription)>,
    /// The target popover for this hit, while it is open.
    picker: Option<Entity<TargetPicker>>,
    /// The target chips, which the open popover treats as inside.
    retarget_bounds: PressBounds,
    _subs: Vec<Subscription>,
}

impl HitRow {
    pub fn new(hit_id: String, index: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, state_sub) = observe_state(cx);
        let mut subs = vec![state_sub];
        let offset = (index > 0).then(|| {
            let field = cx.new(|cx| {
                NumberField::new_number(0.0, None, FieldLook::InstanceTimecode, window, cx)
                    .width(40.)
                    .validate(|n| *n > 0.0)
            });
            subs.push(
                cx.subscribe_in(&field, window, |this, _, ev: &DraftEvent<f64>, _, cx| {
                    if let DraftEvent::Commit(n) = ev {
                        this.patch(
                            SeriesHitPatch {
                                offset_sec: Some(Some(*n)),
                                ..Default::default()
                            },
                            cx,
                        );
                    }
                }),
            );
            field
        });
        Self {
            state,
            hit_id,
            index,
            offset,
            details: None,
            picker: None,
            retarget_bounds: Rc::new(Cell::new(Default::default())),
            _subs: subs,
        }
    }

    fn patch(&self, patch: SeriesHitPatch, cx: &mut Context<Self>) {
        let id = self.hit_id.clone();
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| store.update_series_hit(&id, patch));
        });
    }

    /// The target popover's props for the hit's current targets.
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
                    this.update(cx, |row, cx| {
                        row.patch(
                            SeriesHitPatch {
                                target_slot_ids: Some(Some(ids)),
                                ..Default::default()
                            },
                            cx,
                        )
                    })
                    .ok();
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

    /// The hit as the evaluator sees it, with its ability merged with the hit's overrides.
    fn hit_targeting(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<(
        Vec<ffxiv_timeline_core::domain::types::PlayerSlot>,
        ffxiv_timeline_core::domain::targeting::TargetingState,
        Vec<String>,
    )> {
        let timeline = self.state.read(cx).timeline()?;
        let found = find_hit(&timeline.boss_ability_instances, &self.hit_id)?;
        let flat = hits_of(found.instance).into_iter().nth(self.index)?;
        let ty = timeline
            .boss_ability_types
            .iter()
            .find(|t| t.id == found.instance.type_id)?;
        let effective = effective_type(&flat, ty);
        let targeting = targeting_for_boss(&flat, &effective);
        let excluded = picker_excluded_slot_ids(&effective, &timeline.roster);
        Some((timeline.roster.to_vec(), targeting, excluded))
    }

    /// The target chips' click: toggle the popover.
    fn toggle_retarget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.take().is_some() {
            cx.notify();
            return;
        }
        let Some((roster, targeting, excluded)) = self.hit_targeting(cx) else {
            return;
        };
        if targeting.max_count == 0 {
            return;
        }
        let props = self.picker_props(
            roster,
            targeting.selection,
            targeting.min_count,
            targeting.max_count,
            excluded,
            cx,
        );
        let exclude = self.retarget_bounds.clone();
        self.picker =
            Some(cx.new(|cx| TargetPicker::new(props, window, cx).exclude_press(exclude)));
        cx.notify();
    }

    fn toggle_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.details.take().is_some() {
            cx.notify();
            return;
        }
        let Some(timeline) = self.state.read(cx).timeline() else {
            return;
        };
        let Some(found) = find_hit(&timeline.boss_ability_instances, &self.hit_id) else {
            return;
        };
        let Some(hit) = found
            .instance
            .series
            .as_ref()
            .and_then(|s| s.hits.get(self.index))
        else {
            return;
        };
        let Some(ty) = timeline
            .boss_ability_types
            .iter()
            .find(|t| t.id == found.instance.type_id)
        else {
            return;
        };
        let base = effective_type(found.instance, ty).into_owned();
        let editor = cx.new(|cx| {
            DetailsEditor::new(
                &base,
                &hit.overrides,
                hit.label.as_deref(),
                (
                    "Values for this hit only",
                    "Anything left alone follows the placement.",
                ),
                window,
                cx,
            )
        });
        let sub = cx.subscribe(&editor, |this, _, ev: &DetailsChange, cx| match ev {
            DetailsChange::Label(label) => this.patch(
                SeriesHitPatch {
                    label: Some(label.clone()),
                    ..Default::default()
                },
                cx,
            ),
            DetailsChange::Overrides(overrides) => this.patch(
                SeriesHitPatch {
                    overrides: Some(overrides.clone()),
                    ..Default::default()
                },
                cx,
            ),
        });
        self.details = Some((editor, sub));
        cx.notify();
    }
}

impl Render for HitRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(timeline) = self.state.read(cx).timeline() else {
            return div().into_any_element();
        };
        let Some(found) = find_hit(&timeline.boss_ability_instances, &self.hit_id) else {
            return div().into_any_element();
        };
        let Some(series) = found.instance.series.as_ref() else {
            return div().into_any_element();
        };
        let Some(hit) = series.hits.get(self.index) else {
            return div().into_any_element();
        };
        let Some(ty) = timeline
            .boss_ability_types
            .iter()
            .find(|t| t.id == found.instance.type_id)
        else {
            return div().into_any_element();
        };

        let offset = hit_offset(series, self.index);
        if let Some(field) = &self.offset {
            if *field.read(cx).value() != offset {
                field.update(cx, |f, cx| f.set_value(offset, window, cx));
            }
        }
        if let Some((editor, _)) = &self.details {
            let base = effective_type(found.instance, ty).into_owned();
            let overrides: BossInstanceOverrides = hit.overrides.clone();
            let label = hit.label.clone();
            editor.update(cx, |e, cx| {
                e.set_context(&base, &overrides, label.as_deref(), window, cx)
            });
        }

        // The picker keeps following the document while it is open.
        if let Some(picker) = self.picker.clone() {
            match self.hit_targeting(cx) {
                Some((roster, targeting, excluded)) if targeting.max_count > 0 => {
                    let props = self.picker_props(
                        roster,
                        targeting.selection,
                        targeting.min_count,
                        targeting.max_count,
                        excluded,
                        cx,
                    );
                    picker.update(cx, |p, cx| p.set_props(props, cx));
                }
                _ => self.picker = None,
            }
        }

        let this = cx.weak_entity();
        let custom_offset = self.index > 0 && hit.offset_sec.is_some();
        let overridden = !hit.overrides.is_empty() || hit.label.is_some();
        let gear = {
            let this = this.clone();
            div()
                .relative()
                .flex_none()
                .child(
                    AppButton::new(
                        SharedString::from(format!("hit-details-{}", self.hit_id)),
                        ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Compact)),
                    )
                    .icon(IconName::Gear)
                    .tooltip("Label and values for this hit")
                    .on_click(move |_, window, cx| {
                        this.update(cx, |row, cx| row.toggle_details(window, cx))
                            .ok();
                    }),
                )
                .when(overridden, |d| {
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

        let timing = match &self.offset {
            Some(field) => div()
                .flex()
                .items_center()
                .gap(theme::rem(0.25))
                .child(div().text_color(rgb_hex(theme::TEXT_MUTED)).child("+"))
                .child(field.clone())
                .child(div().text_color(rgb_hex(theme::TEXT_MUTED)).child("s"))
                .into_any_element(),
            None => div()
                .text_color(rgb_hex(theme::TEXT_MUTED))
                .child("first hit")
                .into_any_element(),
        };
        let line = div()
            .flex()
            .items_center()
            .gap(theme::rem(0.3))
            .text_size(theme::rem(0.72))
            .line_height(theme::line_height(0.0, 0.72))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb_hex(theme::TEXT_LABEL))
                    .child(format!("Hit {}", self.index + 1)),
            )
            .child(div().flex_none().child(timing))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(rgb_hex(theme::TEXT_MUTED))
                    .children(hit.label.clone().map(SharedString::from)),
            )
            .child(gear);

        // The way back to the regular spacing lives with the other per-hit settings.
        let regular = custom_offset.then(|| {
            let this = this.clone();
            AppButton::new(
                SharedString::from(format!("hit-offset-reset-{}", self.hit_id)),
                ButtonLook::Kind(ButtonKind::Link(ButtonSize::Compact)),
            )
            .label("Use the regular spacing")
            .on_click(move |_, _, cx| {
                this.update(cx, |row, cx| {
                    row.patch(
                        SeriesHitPatch {
                            offset_sec: Some(None),
                            ..Default::default()
                        },
                        cx,
                    )
                })
                .ok();
            })
        });
        // Hits after the first can hit someone else than the placement's targets.
        let own_targets = hit.target_slot_ids.is_some();
        let targets = (self.index > 0)
            .then(|| self.hit_targeting(cx))
            .flatten()
            .filter(|(_, targeting, _)| targeting.max_count > 0)
            .map(|(roster, targeting, _)| {
                let chips = {
                    let this = this.clone();
                    div()
                        .relative()
                        .flex_none()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(track_bounds(self.retarget_bounds.clone()))
                        .child(
                            target_chips(&roster, &targeting.selection, targeting.is_complete)
                                .on_click(move |_, window, cx| {
                                    this.update(cx, |row, cx| row.toggle_retarget(window, cx))
                                        .ok();
                                }),
                        )
                };
                let reset = own_targets.then(|| {
                    let this = this.clone();
                    AppButton::new(
                        SharedString::from(format!("hit-targets-reset-{}", self.hit_id)),
                        ButtonLook::Kind(ButtonKind::Link(ButtonSize::Compact)),
                    )
                    .label("Use the placement's targets")
                    .on_click(move |_, _, cx| {
                        this.update(cx, |row, cx| {
                            row.patch(
                                SeriesHitPatch {
                                    target_slot_ids: Some(None),
                                    ..Default::default()
                                },
                                cx,
                            )
                        })
                        .ok();
                    })
                });
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(theme::rem(0.4))
                    .gap_y(theme::rem(0.2))
                    .mt(theme::rem(0.25))
                    .child(chips)
                    .child(
                        div()
                            .text_size(theme::rem(0.68))
                            .text_color(rgb_hex(if own_targets {
                                theme::SELECTION
                            } else {
                                theme::TEXT_SUBTLE
                            }))
                            .when(own_targets, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(if own_targets {
                                "Own targets"
                            } else {
                                "Placement's targets"
                            }),
                    )
                    .children(reset)
            });
        let popover = self.picker.clone().map(|picker| {
            fit_popover(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top_full()
                    .mt(px(4.))
                    .flex()
                    .justify_start()
                    .child(picker),
                POPOVER_PRIORITY,
            )
        });
        let editor = self.details.as_ref().map(|(editor, _)| {
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.3))
                .mt(theme::rem(0.3))
                .pt(theme::rem(0.3))
                .border_t_1()
                .border_color(rgb_hex(theme::BORDER_SUBTLE))
                .child(editor.clone())
                .children(regular)
        });
        div()
            .relative()
            .flex()
            .flex_col()
            .px(theme::rem(0.4))
            .py(theme::rem(0.25))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgb_hex(theme::BORDER_SUBTLE))
            .child(line)
            .children(targets)
            .children(editor)
            .children(popover)
            .into_any_element()
    }
}
