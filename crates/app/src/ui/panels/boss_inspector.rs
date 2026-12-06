//! The boss ability inspector (right sidebar).
//!
//! Entry: `cx.new(|cx| BossInspectorPanel::new(window, cx))` (the right sidebar, shown when a
//! boss ability instance is selected).
//!
//! A live, timeline-dependent read: the selected hit's metadata, the roster slots it lands on,
//! and the flat list of Mitigations *interacting* with it (raw-window temporal presence ∩ reach,
//! no damage-type clause: `mit_interacts_with_hit`). Read-only.

use gpui::{
    div, prelude::*, px, Context, ElementId, Entity, FontWeight, HighlightStyle, IntoElement,
    Render, SharedString, StyledText, Subscription, Window,
};

use ffxiv_timeline_core::{
    data::mit_library::get_mit_by_id,
    domain::{
        boss_ability_name::display_name,
        coverage::{hit_lands_on, mit_interacts_with_hit, resolve_hit},
        hit_series::flat_hits,
        mit_windows::resolved_presence_seconds,
        phases::phase_label_for,
        tank_buster::{hit_series, tank_buster_summary},
        types::{effective_type, format_mit_magnitude, MitigationInstance, MitigationType},
    },
    logic::{
        number_format::to_locale_string, target_picker::slot_label,
        timeline_constants::seconds_to_timecode,
    },
    state::timeline_store::SelectedKind,
};

use crate::{
    app::state::AppState,
    ui::{
        buttons::ButtonKind,
        controls::{AppButton, ButtonLook},
        panels::mit_inspector::caption,
        shared::{capitalize, observe_state, section_heading, JobIcon, MitIcon},
        theme::{self, rgb_hex},
    },
};

pub struct BossInspectorPanel {
    state: Entity<AppState>,
    _state_sub: Subscription,
}

impl BossInspectorPanel {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        Self {
            state,
            _state_sub: sub,
        }
    }
}

fn empty_line(text: &'static str) -> impl IntoElement {
    div()
        .italic()
        .text_color(rgb_hex(theme::TEXT_EMPTY))
        .text_size(theme::rem(0.75))
        .line_height(theme::line_height(0.0, 0.75))
        .child(text)
}

impl Render for BossInspectorPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("BossInspectorPanel");
        let empty = || div().into_any_element();
        let app = self.state.read(cx);
        let Some(timeline) = app.timeline() else {
            return empty();
        };
        let Some(selected) = app
            .selected_instance()
            .filter(|s| s.kind == SelectedKind::Boss)
        else {
            return empty();
        };
        // A selected child hit of a series reads as its own flat hit.
        let hits = flat_hits(&timeline.boss_ability_instances);
        let Some(inst) = hits.iter().find(|b| b.id == selected.id) else {
            return empty();
        };
        let Some(ty) = timeline
            .boss_ability_types
            .iter()
            .find(|t| t.id == inst.type_id)
        else {
            return empty();
        };
        let roster = &timeline.roster;

        // Everything below reads this placement's own values.
        let effective = effective_type(inst, ty);
        let ty = &*effective;
        let hit = resolve_hit(inst, ty, roster);
        let label = phase_label_for(inst.effect_time, &timeline.phases);
        let display_name = format!(
            "{}{}",
            label.map_or(String::new(), |l| format!("{}: ", l.prefix())),
            display_name(
                &ty.name,
                ty.alias.as_deref(),
                app.app_settings().alias_display
            )
        );
        let description = ty
            .description
            .as_deref()
            .filter(|d| !ffxiv_timeline_core::util::trim_whitespace(d).is_empty())
            .unwrap_or("")
            .to_string();

        // Roster slots this instance actually hits, in roster-slot order. Empty for a
        // targeted/stack hit with no pick yet => the "No target picked" cue below.
        let hit_slot_indices: Vec<usize> = (0..roster.len())
            .filter(|&i| hit_lands_on(&hit, i, roster))
            .collect();

        // Interacting mits, sorted by roster-slot order then effect_time.
        let slot_index_of = |id: &str| roster.iter().position(|s| s.id == id);
        let evaluation = app.evaluation();
        let mut interacting: Vec<(&MitigationInstance, &'static MitigationType)> = Vec::new();
        for mit in &timeline.mitigation_instances {
            let Some(mit_type) = get_mit_by_id(&mit.type_id) else {
                continue;
            };
            let active = resolved_presence_seconds(&evaluation.windows, mit, mit_type);
            if mit_interacts_with_hit(mit, mit_type, &hit, ty.boss_targetable, roster, active) {
                interacting.push((mit, mit_type));
            }
        }
        interacting.sort_by(|a, b| {
            let ai = slot_index_of(&a.0.player_slot_id).map_or(-1, |i| i as i64);
            let bi = slot_index_of(&b.0.player_slot_id).map_or(-1, |i| i as i64);
            ai.cmp(&bi).then(
                a.0.effect_time
                    .partial_cmp(&b.0.effect_time)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
        });

        let state = self.state.clone();
        let close = AppButton::new(
            "boss-inspector-close",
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
                "Ability",
                0.04,
                0.85,
                FontWeight::BOLD,
                theme::TEXT_LABEL,
            ))
            .child(close);

        let name_row = div()
            .flex()
            .items_baseline()
            .justify_between()
            .gap(theme::rem(0.5))
            .child(
                div()
                    .min_w_0()
                    .text_color(rgb_hex(theme::TEXT_BRIGHT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(theme::rem(0.9))
                    .line_height(theme::line_height(0.0, 0.9))
                    .child(display_name),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(rgb_hex(theme::TEXT_ICON))
                    .text_size(theme::rem(0.75))
                    .line_height(theme::line_height(0.0, 0.75))
                    .child(seconds_to_timecode(inst.effect_time)),
            );
        let trio = div()
            .text_color(rgb_hex(theme::TEXT_SUBTLE))
            .text_size(theme::rem(0.72))
            .line_height(theme::line_height(0.0, 0.72))
            .child(capitalize(&format!(
                "{} · {} · {}",
                ty.damage_type.as_str(),
                ty.target_pattern.as_str(),
                to_locale_string(ty.base_damage)
            )));
        let tank_line = tank_buster_summary(ty).map(|text| {
            div()
                .text_color(rgb_hex(theme::TANK_BUSTER))
                .text_size(theme::rem(0.72))
                .line_height(theme::line_height(0.0, 0.72))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(text)
        });
        // A regular ability that lands several hits per placement (a buster says so itself).
        let hits_line = hit_series(ty)
            .filter(|_| ty.tank_buster.is_none())
            .map(|(hits, _)| {
                div()
                    .text_color(rgb_hex(theme::TEXT_SUBTLE))
                    .text_size(theme::rem(0.72))
                    .line_height(theme::line_height(0.0, 0.72))
                    .child(format!("{hits} hits"))
            });
        let badge = (!ty.boss_targetable).then(|| {
            div()
                .id("boss-inspector-badge")
                .text_color(rgb_hex(theme::TEXT_UNTARGETABLE))
                .text_size(theme::rem(0.72))
                .line_height(theme::line_height(0.0, 0.72))
                .tooltip(|window, cx| {
                    gpui_component::tooltip::Tooltip::new(
                        "The boss is untargetable during this ability — boss debuffs can't land.",
                    )
                    .build(window, cx)
                })
                .child("⚠ boss untargetable")
        });
        let desc = (!description.is_empty()).then(|| {
            div()
                .mt(theme::rem(0.15))
                .text_color(rgb_hex(theme::TEXT_CAPTION))
                .text_size(theme::rem(0.75))
                .line_height(theme::line_height(0.0, 0.75))
                .child(description)
        });
        let meta = div()
            .flex()
            .flex_col()
            .gap(theme::rem(0.2))
            .min_w_0()
            .child(name_row)
            .child(trio)
            .children(tank_line)
            .children(hits_line)
            .children(badge)
            .children(desc);

        let hits_body = if hit_slot_indices.is_empty() {
            empty_line(if ty.tank_buster.is_some_and(|tb| tb.all_tanks) {
                "No tank in the roster."
            } else {
                "No target picked."
            })
            .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.3))
                .children(hit_slot_indices.chunks(4).enumerate().map(|(r, chunk)| {
                    div()
                        .flex()
                        .gap(theme::rem(0.3))
                        .children(chunk.iter().map(|&i| {
                            let slot = &roster[i];
                            JobIcon::new(("boss-inspector-hit", r * 4 + i), slot.job)
                                .size(px(20.))
                                .title(slot_label(slot))
                        }))
                }))
                .into_any_element()
        };
        let hits = div()
            .flex()
            .flex_col()
            .gap(theme::rem(0.3))
            .border_t_1()
            .border_color(rgb_hex(theme::INSPECTOR_RULE))
            .pt(theme::rem(0.5))
            .child(section_heading(window, "Hits", 0.72))
            .child(hits_body);

        let mits_body = if interacting.is_empty() {
            empty_line("No mitigations interacting with this hit.").into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.15))
                .children(interacting.iter().map(|(mit, mit_type)| {
                    let caster = roster.iter().find(|s| s.id == mit.player_slot_id);
                    let name = mit_type.name.clone();
                    let effect = format!(" — {}", format_mit_magnitude(mit_type));
                    let split = name.len();
                    let text = StyledText::new(format!("{name}{effect}")).with_highlights([
                        (
                            0..split,
                            HighlightStyle {
                                color: Some(rgb_hex(theme::TEXT_BRIGHT)),
                                ..Default::default()
                            },
                        ),
                        (
                            split..split + effect.len(),
                            HighlightStyle {
                                color: Some(rgb_hex(theme::TEXT_SUBTLE)),
                                ..Default::default()
                            },
                        ),
                    ]);
                    let mit_id = mit.id.clone();
                    let state = self.state.clone();
                    div()
                        .id(ElementId::from((
                            ElementId::from("boss-inspector-mit-row"),
                            SharedString::from(mit.id.clone()),
                        )))
                        .flex()
                        .items_center()
                        .gap(theme::rem(0.4))
                        .w_full()
                        .px(theme::rem(0.25))
                        .py(theme::rem(0.2))
                        .rounded(px(theme::RADIUS_SM))
                        .text_color(rgb_hex(theme::TEXT_TOGGLE))
                        .text_size(theme::rem(0.78))
                        .line_height(theme::line_height(0.0, 0.78))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb_hex(theme::BG_ROW_HOVER)))
                        .on_click(move |_, _, cx| {
                            state.update(cx, |s, cx| s.select_mit_instance(&mit_id, cx));
                        })
                        .children(caster.map(|c| {
                            JobIcon::new(
                                (ElementId::from("boss-inspector-mit-caster"), mit.id.clone()),
                                c.job,
                            )
                            .size(px(16.))
                            .title(slot_label(c))
                        }))
                        .child(
                            MitIcon::new(
                                (ElementId::from("boss-inspector-mit-icon"), mit.id.clone()),
                                mit_type.name.clone(),
                            )
                            .size(px(16.))
                            .title(mit_type.name.clone()),
                        )
                        .child(div().flex_1().min_w_0().child(text))
                }))
                .into_any_element()
        };
        let mitigations = div()
            .flex()
            .flex_col()
            .gap(theme::rem(0.3))
            .border_t_1()
            .border_color(rgb_hex(theme::INSPECTOR_RULE))
            .pt(theme::rem(0.5))
            .child(section_heading(window, "Mitigations", 0.72))
            .child(mits_body);

        div()
            .id("boss-inspector-panel")
            .flex()
            .flex_col()
            .flex_none()
            .gap(theme::rem(0.55))
            .px(theme::rem(0.9))
            .py(theme::rem(0.75))
            .border_b_1()
            .border_color(rgb_hex(theme::BORDER))
            .child(header)
            .child(meta)
            .child(hits)
            .child(mitigations)
            .into_any_element()
    }
}
