//! One gauge row (a job gauge over time) of a player lane. Called by `player_lane.rs`,
//! above the mit sub-lanes.
//!
//! It is `[sticky label][track]`, one sub-lane high. The label has the look of a mit
//! sub-lane label (icon and name); the Cards row's label also holds the two card
//! icons that choose the first draw, the only part of a gauge row that takes a click.
//! The track is an instrument, not a place for casts: it draws the cells of
//! `logic::gauge_sub_lane`, the value at every change point, from the second it changed
//! (so a cast's change sits under the cast's bar) to the next change. Each cell is
//! tinted with the gauge's colour by how full it is, and the cell in force at the left
//! edge of the screen is drawn at that edge, so the current value is always visible. A
//! timer change has a small tick on the top edge; a cast the gauge could not pay has a
//! mark in the conflict colour.

use std::rc::Rc;

use gpui::{
    div, prelude::*, px, AnyElement, App, FontWeight, Hsla, IntoElement, RenderOnce, SharedString,
    Window,
};
use gpui_component::tooltip::Tooltip;

use ffxiv_timeline_core::{
    domain::types::{DrawKind, FirstDraw, GaugeTone, PlayerSlot},
    logic::{
        damage_chip::DamageMark,
        first_draw::{shows_first_draw, FIRST_DRAW_OPTIONS},
        gauge_sub_lane::{
            GaugeCell, GaugeKind, GaugeLaneContent, GaugeLaneDef, GaugeShape, HandCard,
        },
    },
};

use super::{
    frame::{gridlines, sticky_layer, CanvasFrame, Sticky},
    lane_model::LaneModel,
    mit_sub_lane::{lethal_glow, selected_glow},
    palette::{bar, marker, z, LABEL_WIDTH},
    phase_dividers::PhaseDividers,
    pre_pull_shade::PrePullShade,
    sub_lane_label::plain_name_column,
};
use crate::{
    app::state::AppState,
    ui::{
        icons::mit_icon,
        shared::job_ink,
        theme::{self, rgb_hex, tok, Token},
    },
};

/// The colours of the gauges, `(Dark, Light)`. Every one reads on the lane's backdrop in
/// its appearance (at least 4.3:1, most 5 to 12:1).
mod palette {
    use super::{tok, Token};

    pub const AETHERFLOW: Token = tok(0xe6d34a, 0x7d6a00);
    pub const FAERIE: Token = tok(0x5fd6a4, 0x18775a);
    pub const ADDERSGALL: Token = tok(0x5cc8f5, 0x0b6fa8);
    pub const LILY: Token = tok(0xb9dcff, 0x2f6fb5);
    pub const BLOOD_LILY: Token = tok(0xff5a5f, 0xc62828);
    pub const ASTRAL: Token = tok(0xf2c14e, 0x8a5a00);
    pub const UMBRAL: Token = tok(0x9aa8ff, 0x4a55c8);
    /// The ring of an empty pip, the outline of a meter, a gap in a hand.
    pub const EMPTY_RING: Token = tok(0x8a8a8a, 0x6b7380);
}

/// Pixels past the visible track in which cells are still built.
const CULL_EXTRA: f32 = 80.0;
/// Width of the hit area of a short mark, and of its line; its "!" disc.
const SHORT_HIT_WIDTH: f32 = 12.0;
const SHORT_LINE_WIDTH: f32 = 2.0;
const SHORT_DISC: f32 = 12.0;
/// Padding left of a cell's shape; padding right of it.
const CELL_PAD: f32 = 4.0;
/// Estimated advance of one character of a cell's text, in units of the font size.
const CHAR_EM: f32 = 0.62;
/// The label of a mit sub-lane, so that the two kinds of row read as one list.
const LABEL_ICON: f32 = 23.0;
const LABEL_FONT_REM: f32 = 0.9;
/// Width of the faerie meter.
const METER_WIDTH: f32 = 36.0;
/// Width of the colour tab of a hand.
const TAB_WIDTH: f32 = 4.0;
/// The words next to the pips of a full Blood Lily and next to an empty hand.
const BLOOM_WORD: &str = "Misery ready";
const NO_CARDS: &str = "No cards";

#[derive(IntoElement)]
pub struct GaugeSubLane {
    pub slot: PlayerSlot,
    /// The slot's index in the roster (the gauge tracks are keyed by it).
    pub slot_index: usize,
    pub lane: GaugeLaneDef,
    pub model: Rc<LaneModel>,
    pub damage_marks: Rc<Vec<DamageMark>>,
    /// The last sub-lane of a slot has no bottom border.
    pub last: bool,
}

impl GaugeSubLane {
    pub fn new(
        slot: PlayerSlot,
        slot_index: usize,
        lane: GaugeLaneDef,
        model: Rc<LaneModel>,
        damage_marks: Rc<Vec<DamageMark>>,
        last: bool,
    ) -> Self {
        Self {
            slot,
            slot_index,
            lane,
            model,
            damage_marks,
            last,
        }
    }
}

/// Sizes of one row, from its content height `G`.
#[derive(Clone, Copy)]
struct Metrics {
    /// Content height (the row without its bottom border).
    height: f32,
    /// Diameter of a pip and the gap between two.
    pip: f32,
    pip_gap: f32,
    /// Size of the number's text.
    number_font: f32,
    /// Height of the faerie meter.
    meter_height: f32,
    /// Side of a card icon.
    card: f32,
}

impl Metrics {
    fn of(lane_height: f32, border: f32) -> Self {
        let height = lane_height - border;
        let pip = (height * 0.42).round().clamp(9.0, 16.0);
        Self {
            height,
            pip,
            pip_gap: (pip / 4.0).round().max(2.0),
            number_font: (height * 0.46).clamp(11.0, 14.0),
            meter_height: (height * 0.22).round().clamp(5.0, 8.0),
            card: (height - 8.0).clamp(14.0, 32.0),
        }
    }

    /// Width of `text` at `font` px (an estimate: gpui has no text measure here).
    fn text_width(text: &str, font: f32) -> f32 {
        text.chars().count() as f32 * font * CHAR_EM
    }

    fn word_font(&self) -> f32 {
        f32::from(theme::rem(0.75))
    }

    fn pips_width(&self, n: u32) -> f32 {
        n as f32 * self.pip + n.saturating_sub(1) as f32 * self.pip_gap
    }

    /// Width of what a cell draws, padding included.
    fn shape_width(&self, cell: &GaugeCell) -> f32 {
        CELL_PAD
            + match &cell.shape {
                GaugeShape::Pips { max, bloom, .. } => {
                    if *bloom {
                        self.pip + 4.0 + 6.0 + Self::text_width(BLOOM_WORD, self.number_font)
                    } else {
                        self.pips_width(*max + u32::from(cell.wasted))
                    }
                }
                GaugeShape::Number(n) => {
                    METER_WIDTH + 6.0 + Self::text_width(&n.to_string(), self.number_font)
                }
                GaugeShape::Hand { draw, cards } => match draw.filter(|_| !cards.is_empty()) {
                    None => Self::text_width(NO_CARDS, self.word_font()),
                    Some(draw) => {
                        TAB_WIDTH
                            + 6.0
                            + self.hand_word_width(draw)
                            + self.hand_cards_width(cards.len())
                    }
                },
            }
            + CELL_PAD
    }

    fn hand_cards_width(&self, n: usize) -> f32 {
        n as f32 * self.card + n.saturating_sub(1) as f32 * 2.0
    }

    /// Width of a hand with its word ("Astral"), which is dropped when there is no room.
    fn hand_word_width(&self, draw: DrawKind) -> f32 {
        Self::text_width(kind_word(draw), self.word_font()) + 6.0
    }
}

fn kind_word(draw: DrawKind) -> &'static str {
    match draw {
        DrawKind::Astral => "Astral",
        DrawKind::Umbral => "Umbral",
    }
}

fn kind_colour(draw: DrawKind) -> Hsla {
    rgb_hex(match draw {
        DrawKind::Astral => palette::ASTRAL,
        DrawKind::Umbral => palette::UMBRAL,
    })
}

/// The colour a lane's pips, meter and tint are drawn in: by the gauge, the red of the
/// Blood Lily by its tone, the job's ink for a gauge the table does not know.
fn lane_colour(lane: &GaugeLaneDef, fallback: Hsla) -> Hsla {
    if lane.tone == GaugeTone::Blood {
        return rgb_hex(palette::BLOOD_LILY);
    }
    match lane.resources.first().map(String::as_str) {
        Some("sch.aetherflow") => rgb_hex(palette::AETHERFLOW),
        Some("sch.faerie_gauge") => rgb_hex(palette::FAERIE),
        Some("sge.addersgall") => rgb_hex(palette::ADDERSGALL),
        Some("whm.lily") => rgb_hex(palette::LILY),
        _ => fallback,
    }
}

impl RenderOnce for GaugeSubLane {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("GaugeSubLane");
        let frame = CanvasFrame::get(cx);
        let p = frame.palette;
        let dims = AppState::get(cx).read(cx).view().row_size.dimensions();
        let border = if self.last { 0.0 } else { 1.0 };
        let lane_height = dims.sub_lane_height as f32;
        let m = Metrics::of(lane_height, border);
        let content = self.model.gauge_content(self.slot_index, &self.lane);
        let key = format!("{}-{}", self.slot.id, self.lane.layout_id);

        let label = label(window, &self, &p, dims.icon_size as f32, &key);
        let track = track(&self, &frame, &content, m, &key);
        div()
            .flex()
            .flex_row()
            .flex_none()
            .min_h(px(lane_height))
            .when(!self.last, |d| {
                d.border_b_1().border_color(p.sub_lane_border)
            })
            .child(sticky_layer(z::LABEL, Sticky::X, label))
            .child(track)
            .into_any_element()
    }
}

/// The sticky label: the gauge's icon and name, and on the Cards row of an Astrologian
/// the two card icons that choose the first draw.
fn label(
    window: &Window,
    lane: &GaugeSubLane,
    p: &super::palette::CanvasPalette,
    icon_size: f32,
    key: &str,
) -> gpui::Stateful<gpui::Div> {
    let name = lane.lane.name.clone();
    let icon = div()
        .flex_none()
        .size(px(LABEL_ICON))
        .child(mit_icon(&lane.lane.icon, px(LABEL_ICON)));
    let first_draw = (lane.lane.kind == GaugeKind::Cards && shows_first_draw(&lane.slot))
        .then(|| first_draw_buttons(lane, icon_size, key));
    // A row with the first-draw choice keeps a one-line name beside it.
    let name_box = if first_draw.is_some() {
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_center()
            .line_height(px(16.0))
            .child(name.clone())
    } else {
        plain_name_column(window, &name, icon_size)
    };
    div()
        .id(SharedString::from(format!("gauge-label-{key}")))
        .block_mouse_except_scroll()
        .w(px(LABEL_WIDTH))
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .justify_start()
        .gap(theme::rem(0.4))
        .px(theme::rem(0.5))
        .bg(p.label_bg)
        .border_r_1()
        .border_color(p.label_border)
        .text_size(theme::rem(LABEL_FONT_REM))
        .text_color(p.label_text)
        .child(icon)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .py(px(2.0))
                .gap(px(1.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_baseline()
                        .gap(px(4.0))
                        .child(name_box)
                        .children(first_draw.is_some().then(|| {
                            div()
                                .flex_none()
                                .text_size(px(10.5))
                                .text_color(rgb_hex(theme::TEXT_MUTED))
                                .child("first draw")
                        })),
                )
                .children(first_draw),
        )
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
}

/// The first-draw choice under the name of the Cards row: two text segments, "Astral"
/// and "Umbral". The chosen one is filled in its kind's colour.
fn first_draw_buttons(lane: &GaugeSubLane, _icon_size: f32, key: &str) -> AnyElement {
    let chosen = DrawKind::of(lane.slot.first_draw);
    let slot_index = lane.slot_index;
    let mut pill = div().flex().flex_row().flex_none();
    for (option, draw) in [
        (FIRST_DRAW_OPTIONS[0], DrawKind::Astral),
        (FIRST_DRAW_OPTIONS[1], DrawKind::Umbral),
    ] {
        let active = chosen == draw;
        let colour = kind_colour(draw);
        let value: Option<FirstDraw> = option.value;
        pill = pill.child(
            div()
                .id(SharedString::from(format!(
                    "first-draw-{key}-{}",
                    option.text
                )))
                .flex_none()
                .px(px(4.0))
                .h(px(14.0))
                .flex()
                .items_center()
                .rounded(px(theme::RADIUS_SM))
                .cursor_pointer()
                .border_1()
                .border_color(if active {
                    colour
                } else {
                    rgb_hex(palette::EMPTY_RING)
                })
                .text_size(px(10.5))
                .line_height(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .when(active, |d| d.bg(colour).text_color(rgb_hex(theme::BG_APP)))
                .when(!active, |d| {
                    d.text_color(rgb_hex(theme::TEXT_MUTED))
                        .hover(|s| s.text_color(rgb_hex(theme::TEXT)))
                })
                .child(option.text)
                .tooltip({
                    let hint = SharedString::from(option.hint);
                    move |window, cx| Tooltip::new(hint.clone()).build(window, cx)
                })
                .on_click(move |_, _, cx| {
                    AppState::get(cx).update(cx, |s, cx| {
                        s.edit(cx, |store, _| store.set_slot_first_draw(slot_index, value));
                    });
                }),
        );
    }
    pill.into_any_element()
}

/// The track: the instrument backdrop, the boss-hit guides, the cells and the short marks.
fn track(
    lane: &GaugeSubLane,
    frame: &CanvasFrame,
    content: &GaugeLaneContent,
    m: Metrics,
    key: &str,
) -> AnyElement {
    let p = frame.palette;
    let visible = frame.visible();
    // The left edge of what the sticky label leaves uncovered.
    let pinned_at = frame.scroll_x.max(0.0);
    let mut track = div()
        .relative()
        .flex_1()
        .min_h_0()
        .w(px(frame.width()))
        .bg(p.strip_bg)
        .child(gridlines(frame))
        .child(PrePullShade::new())
        .child(PhaseDividers::new());

    if frame.boss_guides {
        for mark in lane.damage_marks.iter() {
            let x = frame.x_of(mark.effect_time);
            if !frame.is_visible(x, 4.0) {
                continue;
            }
            let selected = frame.is_selected_hit(mark.effect_time);
            let (colour, glow) = if selected {
                (p.marker_selected_ring, Some(selected_glow(&p)))
            } else if mark.lethal {
                (p.damage_guide_lethal, Some(lethal_glow()))
            } else {
                (p.damage_guide, None)
            };
            track = track.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(x - if selected { 0.5 } else { 0.0 }))
                    .w(px(if selected { 2.0 } else { 1.0 }))
                    .bg(colour)
                    .when_some(glow, |d, g| d.shadow(vec![g])),
            );
        }
    }

    let colour = lane_colour(&lane.lane, job_ink(lane.slot.job));
    let ring = rgb_hex(palette::EMPTY_RING);
    for (i, cell) in content.cells.iter().enumerate() {
        let x = frame.x_of(cell.time);
        let next_x = content
            .cells
            .get(i + 1)
            .map_or(frame.width(), |next| frame.x_of(next.time));
        if next_x < visible.start - CULL_EXTRA || x > visible.end + CULL_EXTRA {
            continue;
        }
        // A cell never reaches past the next one; one with no room left is covered.
        let room = next_x - x;
        if room < 1.0 {
            continue;
        }
        if cell.timer {
            track = track.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(x))
                    .w(px(2.0))
                    .h(px((m.height * 0.3).round().max(2.0)))
                    .bg(ring),
            );
        }
        // The value in force at the left edge of the screen is drawn at that edge, and
        // pushed out by the next cell.
        let shift = (pinned_at - x).clamp(0.0, (room - 1.0).max(0.0));
        let wanted = m.shape_width(cell);
        let width = wanted.min(room - shift);
        let tint = colour_of_cell(cell, colour);
        // A short mark standing in a hand's word hides it rather than crossing it.
        let pin_in_word = match &cell.shape {
            GaugeShape::Hand {
                draw: Some(draw), ..
            } => {
                let start = x + shift + CELL_PAD + TAB_WIDTH + 6.0;
                let end = start + Metrics::text_width(kind_word(*draw), m.word_font());
                content.shorts.iter().any(|short| {
                    let at = frame.x_of(short.time);
                    at + SHORT_HIT_WIDTH / 2.0 > start && at - SHORT_HIT_WIDTH / 2.0 < end
                })
            }
            _ => false,
        };
        track = track.child(
            div()
                .id(SharedString::from(format!("gauge-cell-{key}-{i}")))
                .absolute()
                .left(px(x))
                .top_0()
                .bottom_0()
                .w(px(room))
                .when(cell.level > 0.0, |d| {
                    d.bg(tint.opacity((0.20 * cell.level) as f32))
                })
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(1.0))
                        .bg(ring.opacity(0.4)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(shift))
                        .top_0()
                        .bottom_0()
                        .w(px(width))
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .pl(px(CELL_PAD))
                        .text_color(rgb_hex(theme::TEXT))
                        .child(shape(cell, m, colour, width >= wanted && !pin_in_word)),
                )
                .tooltip({
                    let text = cell.tooltip.clone();
                    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
                }),
        );
    }

    for (i, short) in content.shorts.iter().enumerate() {
        let x = frame.x_of(short.time);
        if !frame.is_visible(x, CULL_EXTRA) {
            continue;
        }
        let conflict = rgb_hex(bar::NEEDS_TARGET);
        track = track.child(
            div()
                .id(SharedString::from(format!("gauge-short-{key}-{i}")))
                .absolute()
                .left(px(x - SHORT_HIT_WIDTH / 2.0))
                .top(px(-SHORT_DISC / 2.0))
                .bottom_0()
                .w(px(SHORT_HIT_WIDTH))
                .flex()
                .justify_center()
                .child(
                    div()
                        .w(px(SHORT_LINE_WIDTH))
                        .h_full()
                        .bg(conflict.opacity(0.85)),
                )
                .child(
                    // The disc straddles the row's top edge, clear of the row's content.
                    div()
                        .absolute()
                        .top_0()
                        .size(px(SHORT_DISC))
                        .rounded_full()
                        .bg(conflict)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(9.0))
                        .line_height(px(SHORT_DISC))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb_hex(marker::NEEDS_TARGET_LABEL_TEXT))
                        .child("!"),
                )
                .tooltip({
                    let text = short.tooltip.clone();
                    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
                }),
        );
    }
    track.into_any_element()
}

/// The colour a cell is tinted in: a hand takes the colour of its kind.
fn colour_of_cell(cell: &GaugeCell, lane_colour: Hsla) -> Hsla {
    match &cell.shape {
        GaugeShape::Hand {
            draw: Some(draw), ..
        } => kind_colour(*draw),
        _ => lane_colour,
    }
}

/// What one cell draws, as one child.
/// `fits`: the cell has all the room it wants (a bloom and a hand drop their words when
/// it does not).
fn shape(cell: &GaugeCell, m: Metrics, colour: Hsla, fits: bool) -> AnyElement {
    let ring = rgb_hex(palette::EMPTY_RING);
    let pip = |filled: bool, dashed: bool| {
        let d = div().flex_none().size(px(m.pip)).rounded_full();
        if dashed {
            d.border(px(1.5))
                .border_dashed()
                .border_color(rgb_hex(bar::NEEDS_TARGET))
        } else if filled {
            d.bg(colour)
        } else {
            d.border(px(1.5)).border_color(ring)
        }
    };
    match &cell.shape {
        GaugeShape::Pips { bloom: true, .. } => div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_none()
                    .size(px(m.pip + 4.0))
                    .rounded_full()
                    .bg(colour)
                    .border_1()
                    .border_color(rgb_hex(theme::TEXT_STRONG).opacity(0.6)),
            )
            .when(fits, |d| {
                d.child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(m.number_font))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(BLOOM_WORD),
                )
            })
            .into_any_element(),
        GaugeShape::Pips { filled, max, .. } => {
            let mut row = div().flex().flex_row().items_center().gap(px(m.pip_gap));
            for n in 0..*max {
                row = row.child(pip(n < *filled, false));
            }
            if cell.wasted {
                row = row.child(pip(false, true));
            }
            row.into_any_element()
        }
        GaugeShape::Number(n) => div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_none()
                    .w(px(METER_WIDTH))
                    .h(px(m.meter_height))
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(ring)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(px(METER_WIDTH * cell.level as f32))
                            .bg(colour),
                    ),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(m.number_font))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(n.to_string()),
            )
            .into_any_element(),
        GaugeShape::Hand { draw, cards } => hand(m, *draw, cards, fits),
    }
}

/// A hand: the colour tab and word of its kind, then its cards in two fixed places, the
/// ones in hand at full strength with a ring in the kind's colour, the others faded
/// with a dashed ring.
fn hand(m: Metrics, draw: Option<DrawKind>, cards: &[HandCard], with_word: bool) -> AnyElement {
    let Some(draw) = draw.filter(|_| !cards.is_empty()) else {
        return div()
            .whitespace_nowrap()
            .text_size(px(m.word_font()))
            .text_color(rgb_hex(theme::TEXT_MUTED))
            .child(NO_CARDS)
            .into_any_element();
    };
    let colour = kind_colour(draw);
    let ring = rgb_hex(palette::EMPTY_RING);
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .flex_none()
                .w(px(TAB_WIDTH))
                .h(px((m.height - 6.0).max(6.0)))
                .rounded(px(1.0))
                .bg(colour),
        )
        .when(with_word, |d| {
            d.child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(m.word_font()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colour)
                    .child(kind_word(draw)),
            )
        });
    let mut cards_row = div().flex().flex_row().items_center().gap(px(2.0));
    for card in cards {
        let icon = div()
            .size(px(m.card - 2.0))
            .child(mit_icon(&card.icon, px(m.card - 2.0)));
        cards_row = cards_row.child(
            div()
                .flex_none()
                .size(px(m.card))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::RADIUS_SM))
                .border_1()
                .border_color(if card.in_hand { colour } else { ring })
                .when(!card.in_hand, |d| d.border_dashed().opacity(0.28))
                .child(icon),
        );
    }
    row = row.child(cards_row);
    row.into_any_element()
}
