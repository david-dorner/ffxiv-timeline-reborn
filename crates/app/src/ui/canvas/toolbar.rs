//! The canvas toolbar: zoom, icon size, chip and boss line controls and the
//! Clear Timeline button.
//!
//! The row is a wrapping flex container: each caption stays on one line together with its
//! control, and a pair that no longer fits moves to the next row, left-aligned, so every
//! control stays reachable in a narrow main column. [`SpacedText`] is a measured element (wrap at word
//! boundaries, 0.06em letter spacing on every character).

use gpui::{
    div, point, prelude::*, px, size, App, AvailableSpace, Bounds, Context, Element, ElementId,
    Entity, Font, FontFeatures, FontStyle, FontWeight, GlobalElementId, Hsla, InspectorElementId,
    IntoElement, LayoutId, Pixels, Render, SharedString, Style, Subscription, TextAlign, TextRun,
    Window,
};

use ffxiv_timeline_core::{
    domain::phases::phase_labels,
    logic::{
        canvas::{
            clear_button_title, has_clearable_content, zoom_readout, BOSS_LINE_OPTIONS,
            CHIP_POSITION_OPTIONS, MITIGATION_FILTER_OPTIONS, PIN_BOSS_LANE_OPTIONS,
            TANK_BUSTER_OPTIONS, ZOOM_IN_TITLE, ZOOM_OUT_TITLE, ZOOM_RESET_TITLE,
        },
        view_state::{ICON_SIZE_MAX, ICON_SIZE_MIN},
    },
};

use crate::{
    app::state::{AppState, ModalKind},
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        panels::boss_abilities::select::{SelectChanged, SelectField, SelectLook},
        shared::observe_state,
        slider::{Slider, SliderChanged},
        text::shaped_width,
        theme::{self, rgb_hex},
        toggle::Segmented,
    },
};

// ─── SpacedText ──────────────────────────────────────────────────────────────

/// Uppercase caption with letter spacing, wrapped at spaces to the width it is given.
/// Min-content = widest word, max-content = the whole text on one line.
pub struct SpacedText {
    text: SharedString,
    spacing: f32,
    font_rem: f32,
    weight: FontWeight,
    color: Hsla,
}

impl SpacedText {
    pub fn new(text: &str, em: f32, font_rem: f32, weight: FontWeight, color: Hsla) -> Self {
        Self {
            text: text.to_uppercase().into(),
            spacing: em * font_rem * theme::REM,
            font_rem,
            weight,
            color,
        }
    }

    fn font(weight: FontWeight) -> Font {
        Font {
            family: theme::FONT_FAMILY.into(),
            features: FontFeatures::default(),
            fallbacks: None,
            weight,
            style: FontStyle::Normal,
        }
    }

    fn run(&self, len: usize) -> TextRun {
        TextRun {
            len,
            font: Self::font(self.weight),
            color: self.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }
}

/// Words of a caption with their advance widths (letter-spacing included).
#[derive(Clone)]
pub struct Words {
    words: Vec<(String, f32)>,
    space: f32,
}

fn shape_width(window: &Window, text: &str, font_px: Pixels, weight: FontWeight) -> f32 {
    shaped_width(window, text, theme::FONT_FAMILY, weight, font_px)
}

fn measure_words(
    window: &Window,
    text: &str,
    spacing: f32,
    font_px: Pixels,
    weight: FontWeight,
) -> Words {
    let advance =
        |s: &str| shape_width(window, s, font_px, weight) + spacing * s.chars().count() as f32;
    Words {
        words: text
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(|w| (w.to_string(), advance(w)))
            .collect(),
        space: advance(" "),
    }
}

/// Greedy line breaking: each line holds as many words as fit `width`; a word wider than
/// the width sits alone on its line.
fn wrap(words: &Words, width: f32) -> Vec<Vec<usize>> {
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut line_w = 0.0_f32;
    for (i, (_, w)) in words.words.iter().enumerate() {
        match lines.last_mut() {
            Some(line) if line_w + words.space + w <= width + 0.001 => {
                line.push(i);
                line_w += words.space + w;
            }
            _ => {
                lines.push(vec![i]);
                line_w = *w;
            }
        }
    }
    lines
}

fn natural_width(words: &Words) -> f32 {
    let n = words.words.len();
    words.words.iter().map(|(_, w)| *w).sum::<f32>() + words.space * n.saturating_sub(1) as f32
}

fn min_width(words: &Words) -> f32 {
    words.words.iter().map(|(_, w)| *w).fold(0.0, f32::max)
}

impl Element for SpacedText {
    type RequestLayoutState = Words;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Words) {
        let font_px = theme::rem(self.font_rem);
        let words = measure_words(window, &self.text, self.spacing, font_px, self.weight);
        let line_height = f32::from(theme::line_normal(f32::from(font_px)));
        let measured = words.clone();
        let id = window.request_measured_layout(Style::default(), move |known, available, _, _| {
            let width = known
                .width
                .map(f32::from)
                .unwrap_or_else(|| match available.width {
                    AvailableSpace::MinContent => min_width(&measured),
                    AvailableSpace::Definite(w) => natural_width(&measured).min(f32::from(w)),
                    AvailableSpace::MaxContent => natural_width(&measured),
                });
            let lines = wrap(&measured, width).len().max(1);
            size(px(width), px(line_height * lines as f32))
        });
        let _ = cx;
        (id, words)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _words: &mut Words,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        words: &mut Words,
        _prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let font_px = theme::rem(self.font_rem);
        let line_height = theme::line_normal(f32::from(font_px));
        let lines = wrap(words, f32::from(bounds.size.width));
        for (row, line) in lines.iter().enumerate() {
            let y = bounds.origin.y + line_height * row as f32;
            let mut x = 0.0_f32;
            for (n, &wi) in line.iter().enumerate() {
                if n > 0 {
                    x += words.space;
                }
                let word = &words.words[wi].0;
                // Shape the whole word (kerning), then place each character.
                let shaped = window.text_system().shape_line(
                    SharedString::from(word.clone()),
                    font_px,
                    &[self.run(word.len())],
                    None,
                );
                for (i, (byte, ch)) in word.char_indices().enumerate() {
                    let cx_px = x + f32::from(shaped.x_for_index(byte)) + self.spacing * i as f32;
                    let s = ch.to_string();
                    let glyph = window.text_system().shape_line(
                        SharedString::from(s.clone()),
                        font_px,
                        &[self.run(s.len())],
                        None,
                    );
                    glyph
                        .paint(
                            point(bounds.origin.x + px(cx_px), y),
                            line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .ok();
                }
                x += words.words[wi].1;
            }
        }
    }
}

// ─── The toolbar ─────────────────────────────────────────────────────────────

/// The canvas toolbar.
pub struct ZoomToolbar {
    state: Entity<AppState>,
    slider: Entity<Slider>,
    /// The phase the canvas shows: entry 0 is every phase, entry `i` the `i`th phase.
    phase_select: Entity<SelectField>,
    _subs: Vec<Subscription>,
}

impl ZoomToolbar {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        let phase_select = cx.new(|cx| SelectField::new(&[ALL_PHASES], 0, SelectLook::AddRow, cx));
        let slider = cx.new(|cx| {
            Slider::new(
                "row-size-slider",
                "Icon size",
                (ICON_SIZE_MIN, ICON_SIZE_MAX),
                state.read(cx).view().row_size.icon_size,
                cx,
            )
        });
        let slide = cx.subscribe(&slider, |this, _, ev: &SliderChanged, cx| {
            this.state.update(cx, |s, cx| {
                s.update_view(cx, |v| v.row_size.set_icon_size(ev.0))
            });
        });
        let pick = cx.subscribe(&phase_select, |this, _, ev: &SelectChanged, cx| {
            let id = ev.0.checked_sub(1).and_then(|i| {
                let app = this.state.read(cx);
                Some(app.timeline()?.phases.get(i)?.id.clone())
            });
            this.state.update(cx, |s, cx| {
                s.update_view(cx, |v| v.phase_focus = id);
            });
        });
        Self {
            state,
            slider,
            phase_select,
            _subs: vec![sub, pick, slide],
        }
    }
}

/// The phase select's entry for the whole fight.
const ALL_PHASES: &str = "All phases";

/// The caption of a toolbar control.
pub fn caption(text: &str) -> SpacedText {
    SpacedText::new(
        text,
        0.06,
        0.75,
        FontWeight::SEMIBOLD,
        rgb_hex(theme::TEXT_LABEL),
    )
}

/// A control group: a flex row, gap .25rem.
pub fn group() -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::rem(0.25))
}

/// A caption and its control; the two stay together when the toolbar wraps.
pub fn pair(text: &str, control: gpui::AnyElement) -> gpui::Div {
    group()
        .gap(theme::rem(0.4))
        .child(caption(text))
        .child(control)
}

/// A two-state view flag as a segmented control that shows both options and highlights the
/// current one.
pub fn flag_segmented(
    state: &Entity<AppState>,
    id: &'static str,
    options: [(bool, &'static str); 2],
    value: bool,
    set: fn(&mut crate::app::state::ViewSettings, bool),
) -> Segmented {
    let state = state.clone();
    let selected = options.iter().position(|(o, _)| *o == value).unwrap_or(0);
    Segmented::new(id, options.map(|(_, label)| label), selected).on_select(move |i, _, cx| {
        state.update(cx, |s, cx| {
            s.update_view(cx, |view| set(view, options[i].0))
        });
    })
}

/// The toolbar container shared by the canvas and the Simple grid: a wrapping flex row whose
/// clusters wrap left-aligned with one row gap, `.4rem .75rem` padding, `#1c1c1c` fill and a
/// 1px `#333` bottom border.
pub fn toolbar_row() -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .flex_none()
        .items_center()
        .content_start()
        .w_full()
        .gap_x(theme::rem(0.9))
        .gap_y(theme::rem(0.4))
        .px(theme::rem(0.75))
        .py(theme::rem(0.4))
        .bg(rgb_hex(theme::BG_POPOVER))
        .border_b_1()
        .border_color(rgb_hex(theme::BORDER))
}

impl Render for ZoomToolbar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("ZoomToolbar");
        let app = self.state.read(cx);
        let view = app.view().clone();
        let has_content = has_clearable_content(app.timeline().as_deref());
        // Phase entries read "P1: name" / "I1: name"; a stale focus id counts as All.
        let phases = app.timeline().map(|t| t.phases.clone()).unwrap_or_default();
        let phase_options: Vec<String> = std::iter::once(ALL_PHASES.to_string())
            .chain(
                phase_labels(&phases)
                    .iter()
                    .zip(&phases)
                    .map(|(l, p)| format!("{}: {}", l.prefix(), p.name)),
            )
            .collect();
        let focused = view
            .phase_focus
            .as_deref()
            .and_then(|id| phases.iter().position(|p| p.id == id))
            .map_or(0, |i| i + 1);
        self.phase_select
            .update(cx, |s, cx| s.set_options(&phase_options, focused, cx));
        let px_per_sec = view.zoom.px_per_sec;
        let icon_size = view.row_size.icon_size;
        self.slider.update(cx, |s, cx| s.set_value(icon_size, cx));

        let click = |f: fn(&mut crate::app::state::ViewSettings)| {
            let state = self.state.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                state.update(cx, |s, cx| s.update_view(cx, f));
            }
        };

        let zoom_group = group()
            .child(
                AppButton::new(
                    "zoom-out",
                    ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Regular)),
                )
                .label("\u{2212}")
                .tooltip(ZOOM_OUT_TITLE)
                .on_click(click(|v| v.zoom.zoom_out())),
            )
            .child(
                AppButton::new("zoom-readout", ButtonLook::Kind(ButtonKind::ZoomReadout))
                    .label(zoom_readout(px_per_sec))
                    .tooltip(ZOOM_RESET_TITLE)
                    .on_click(click(|v| v.zoom.reset())),
            )
            .child(
                AppButton::new(
                    "zoom-in",
                    ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Regular)),
                )
                .label("+")
                .tooltip(ZOOM_IN_TITLE)
                .on_click(click(|v| v.zoom.zoom_in())),
            );

        // Icon size readout: 0.72rem #aaa, min-width 3rem, centred.
        let size_group = group().child(self.slider.clone()).child(
            div()
                .flex_none()
                .min_w(theme::rem(2.6))
                .text_center()
                .text_size(theme::fs_xs())
                .line_height(theme::line_height(0.0, 0.72))
                .text_color(rgb_hex(theme::TEXT_CAPTION))
                .child(format!("{}px", icon_size as i64)),
        );

        let chip_group = {
            use ffxiv_timeline_core::logic::view_state::ChipPosition as P;
            let state = self.state.clone();
            let selected = CHIP_POSITION_OPTIONS
                .iter()
                .position(|(value, _)| view.chip_layout.position == *value)
                .unwrap_or(0);
            Segmented::new(
                "chips",
                CHIP_POSITION_OPTIONS.iter().map(|(_, label)| *label),
                selected,
            )
            .on_select(move |i, _, cx| {
                let position = CHIP_POSITION_OPTIONS[i].0;
                state.update(cx, |s, cx| {
                    s.update_view(cx, |v| match position {
                        P::Top => v.chip_layout.set_position(P::Top),
                        P::Interleaved => v.chip_layout.set_position(P::Interleaved),
                        P::Bottom => v.chip_layout.set_position(P::Bottom),
                    })
                });
            })
        };
        let state = self.state.clone();
        let clear = AppButton::new(
            "clear-timeline",
            ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Compact)),
        )
        .label("Clear timeline")
        .disabled(!has_content)
        .tooltip(clear_button_title(has_content))
        .on_click(move |_, _, cx| {
            state.update(cx, |s, cx| s.open_modal(ModalKind::ClearTimeline, cx));
        });

        let flag = |id: &'static str,
                    options: [(bool, &'static str); 2],
                    value: bool,
                    set: fn(&mut crate::app::state::ViewSettings, bool)| {
            flag_segmented(&self.state, id, options, value, set).into_any_element()
        };
        let pin_group = flag(
            "pin-boss-lane",
            PIN_BOSS_LANE_OPTIONS,
            view.pin_boss_lane,
            |v, on| v.pin_boss_lane = on,
        );
        let guide_group = flag(
            "boss-lines",
            BOSS_LINE_OPTIONS,
            view.boss_guides.visible,
            |v, on| v.boss_guides.set_visible(on),
        );
        let mitigation_group = flag(
            "mitigation-filter",
            MITIGATION_FILTER_OPTIONS,
            view.group_mitigation_only,
            |v, on| v.group_mitigation_only = on,
        );
        let buster_group = flag(
            "tank-buster-filter",
            TANK_BUSTER_OPTIONS,
            view.hide_tank_busters,
            |v, on| v.hide_tank_busters = on,
        );

        toolbar_row()
            .child(pair("Zoom", zoom_group.into_any_element()))
            .child(pair("Icons", size_group.into_any_element()))
            .child(pair("Pin boss", pin_group))
            .child(pair("Chips", chip_group.into_any_element()))
            .child(pair("Boss lines", guide_group))
            .when(phases.len() >= 2, |d| {
                d.child(pair("Phase", self.phase_select.clone().into_any_element()))
            })
            .child(pair("Mitigation", mitigation_group))
            .child(pair("Busters", buster_group))
            .child(clear)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(ws: &[(&str, f32)]) -> Words {
        Words {
            words: ws.iter().map(|(w, n)| (w.to_string(), *n)).collect(),
            space: 4.0,
        }
    }

    #[test]
    fn wraps_greedily_and_never_splits_a_word() {
        let w = words(&[("TIMELINE", 60.0), ("ICON", 30.0), ("SIZE:", 32.0)]);
        assert_eq!(wrap(&w, 200.0), vec![vec![0, 1, 2]]);
        assert_eq!(wrap(&w, 95.0), vec![vec![0, 1], vec![2]]);
        assert_eq!(wrap(&w, 10.0), vec![vec![0], vec![1], vec![2]]);
        assert_eq!(natural_width(&w), 60.0 + 30.0 + 32.0 + 8.0);
        assert_eq!(min_width(&w), 60.0);
    }

    #[test]
    fn slider_value_range_is_16_to_50() {
        assert_eq!((ICON_SIZE_MIN, ICON_SIZE_MAX), (16.0, 50.0));
    }
}
