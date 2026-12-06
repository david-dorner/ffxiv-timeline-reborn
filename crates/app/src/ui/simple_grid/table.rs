//! The grid table: header row, phase rows, hit rows and cells.
//!
//! GPUI has no table layout, so [`GridMetrics`] computes the column widths (the four fixed
//! columns sit at their min-content width because the filler column takes the remaining width,
//! the Slot columns are the column width plus padding and rule) and every row is a flex row of
//! fixed-width cells.
//!
//! The same builders draw the live grid ([`Live`] = `Some`, interactive) and the static grid
//! of the Image Share (`live = None`: no inputs, buttons, add overlays or placement slots).

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui::{
    div, prelude::*, px, radians, svg, AnyElement, AnyView, App, Context, CursorStyle, Div,
    ElementId, Entity, FocusHandle, FontWeight, Hsla, Render, SharedString, Transformation, Window,
};

use ffxiv_timeline_core::{
    domain::types::JobOrUnset,
    logic::{
        mit_bar::icon_key,
        simple_grid::{CellNode, ChipInfo, PLACEMENT_SLOT_TITLE, REMOVE_CHILD_TITLE},
        simple_grid_columns::FixedColumn,
    },
    util::format_number,
};

use super::model::{DisplayOptions, GridItem, GridModel, GridRow, SlotHead};
use crate::ui::{
    anim,
    canvas::palette::bar,
    fields::TimecodeField,
    focus,
    popover_fit::fit_popover_in,
    shared::{job_color, JobIcon, MitIcon, ValueCallback},
    text::{letter_spaced_upper, shaped_width},
    theme::{self, rem, rgb_hex},
};

// ─── Geometry ──────────────────────────────────────────────────

/// Horizontal padding of body cells: 0.6rem.
pub const PAD_X: f32 = 9.6;
/// Vertical padding of body cells: 0.3rem.
const PAD_Y: f32 = 4.8;
/// Half of the collapsed 1px border (0.99375 per row) above and below a cell's padding box.
const HALF_RULE: f32 = 0.496875;
/// Vertical padding of the header cells: 0.4rem.
const HEAD_PAD_Y: f32 = 6.4;
/// Measured: 6.4 + 15 + 6.4 + half the collapsed bottom rule.
pub const HEADER_H: f32 = 28.28;
/// Measured width of the filler column: its padding and rule.
pub const FILLER_MIN: f32 = 19.69;
/// Measured height of a one-line row (Time input plus padding and the collapsed border).
const HIT_ROW_MIN_H: f32 = 32.78125;
/// Measured heights of a phase row and of the empty-state row.
const PHASE_ROW_H: f32 = 25.59375;
const EMPTY_ROW_H: f32 = 27.59375;
/// Width of the Time field: 4.5rem.
const TIME_INPUT_W: f32 = 72.0;
/// Edge of the damage type icon in the Type column.
const TYPE_ICON: f32 = 18.0;
/// Width of the expand / collapse control before a multi-hit placement's name.
const TOGGLE_W: f32 = 16.0;
/// Width of the grab strip on a header cell's right edge.
const GRAB_W: f32 = 6.0;
/// Gap after the phase prefix: 0.25rem.
const PREFIX_GAP: f32 = 4.0;
/// Font sizes: body 0.8rem, header and phase rows 0.72rem.
const BODY_REM: f32 = 0.8;
const HEAD_REM: f32 = 0.72;

/// A text line's width in the page font.
pub(super) fn text_width(window: &Window, text: &str, rem_size: f32, weight: FontWeight) -> f32 {
    shaped_width(window, text, theme::FONT_FAMILY, weight, rem(rem_size))
}

/// Natural line height of text at `rem_size` rem, in px.
fn line_normal_px(rem_size: f32) -> f32 {
    f32::from(theme::line_normal(rem_size * theme::REM))
}

/// How many lines `text` takes when it wraps at word boundaries within `width`.
fn wrap_lines(window: &Window, text: &str, width: f32) -> usize {
    let space = text_width(window, " ", BODY_REM, FontWeight::NORMAL);
    let (mut lines, mut used) = (1, 0.0_f32);
    for word in text.split_whitespace() {
        let w = text_width(window, word, BODY_REM, FontWeight::NORMAL);
        if used > 0.0 && used + space + w > width + 0.01 {
            lines += 1;
            used = w;
        } else {
            used += if used > 0.0 { space + w } else { w };
        }
    }
    lines
}

/// Width of a header caption: uppercase, bold, letter spacing of 0.04em after every letter.
fn head_text_width(window: &Window, text: &str) -> f32 {
    let upper = text.to_uppercase();
    text_width(window, &upper, HEAD_REM, FontWeight::BOLD)
        + 0.04 * HEAD_REM * theme::REM * upper.chars().count() as f32
}

/// Column widths (px, padding and rules included).
#[derive(Clone, Debug, PartialEq)]
pub struct GridMetrics {
    pub time: f32,
    pub name: f32,
    /// Width of the ability name's text box (the longest word of any row).
    pub name_text: f32,
    pub kind: f32,
    pub damage: f32,
    /// Each Slot column, in roster order.
    pub slots: Vec<f32>,
    /// Width reserved before the ability name for the expand / collapse control.
    pub name_lead: f32,
}

impl GridMetrics {
    /// Measures the column widths of `model`, see the module docs.
    pub fn measure(window: &Window, model: &GridModel, display: &DisplayOptions) -> Self {
        let (mut time, mut name, mut damage) = (0.0_f32, 0.0_f32, 0.0_f32);
        let mut toggles = false;
        for item in &model.items {
            let GridItem::Hit(row) = item else { continue };
            let prefix = if row.phase_prefix.is_empty() {
                TIME_INPUT_W
            } else {
                text_width(window, &row.phase_prefix, BODY_REM, FontWeight::NORMAL)
                    + PREFIX_GAP
                    + TIME_INPUT_W
            };
            time = time.max(prefix);
            let (name_text, damage_text) = row_texts(row);
            toggles |= row
                .ability
                .as_ref()
                .is_some_and(|a| a.series_toggle.is_some());
            for word in name_text.split_whitespace() {
                name = name.max(text_width(window, word, BODY_REM, FontWeight::NORMAL));
            }
            damage = damage.max(text_width(
                window,
                &damage_text,
                BODY_REM,
                FontWeight::NORMAL,
            ));
        }
        let name_lead = if display.row_toggles && toggles {
            TOGGLE_W
        } else {
            0.0
        };
        // A column the user hid has no width; a dragged one keeps the width it was given.
        let width = |col: FixedColumn, auto: f32| display.columns.resolve(col, auto).unwrap_or(0.0);
        let name_auto = name.max(head_text_width(window, "Ability")) + name_lead + 2.0 * PAD_X;
        let name_total = width(FixedColumn::Ability, name_auto);
        Self {
            time: width(
                FixedColumn::Time,
                time.max(head_text_width(window, "Time")) + 2.0 * PAD_X,
            ),
            name: name_total,
            name_text: (name_total - name_lead - 2.0 * PAD_X).max(1.0),
            kind: width(
                FixedColumn::Type,
                TYPE_ICON.max(head_text_width(window, "Type")) + 2.0 * PAD_X,
            ),
            damage: width(
                FixedColumn::Damage,
                damage.max(head_text_width(window, "Damage")) + 2.0 * PAD_X,
            ),
            slots: model
                .slots
                .iter()
                .map(|s| {
                    display.columns.slot_width(&s.id, display.column_width) + 2.0 * PAD_X + 1.0
                })
                .collect(),
            name_lead,
        }
    }

    /// The snapped columns: Time, Ability, Type, Damage, the Slots, then the filler.
    fn cols(&self, table_w: f32) -> Cols {
        let mut real = vec![self.time, self.name, self.kind, self.damage];
        real.extend(self.slots.iter().copied());
        let used: f32 = real.iter().sum();
        real.push((table_w - used).max(FILLER_MIN));
        snap_edges(&real)
    }

    fn fixed(&self) -> f32 {
        self.time + self.name + self.kind + self.damage
    }

    /// The table's narrowest width: the columns and the filler's minimum.
    pub fn min_table_width(&self, filler: bool) -> f32 {
        self.fixed() + self.slots.iter().sum::<f32>() + if filler { FILLER_MIN } else { 0.0 }
    }
}

/// `(name, damage)` texts of a row.
fn row_texts(row: &GridRow) -> (String, String) {
    match &row.ability {
        Some(a) => (
            match &a.series_note {
                Some(note) => format!("{} {note}", a.name),
                None => a.name.clone(),
            },
            a.base_damage.clone(),
        ),
        None => ("\u{2014}".into(), "0".into()),
    }
}

// ─── Interaction ─────────────────────────────────────────────────────────────

/// Everything the live grid wires into the rows.
#[derive(Clone)]
pub struct Live {
    pub on_select_boss: ValueCallback<String>,
    pub on_select_mit: ValueCallback<String>,
    pub on_remove_child: ValueCallback<String>,
    pub on_reanchor: ValueCallback<f64>,
    /// `(slot id, row index)`.
    pub on_open_picker: ValueCallback<(String, usize)>,
    pub selected_mit: Option<String>,
    pub selected_boss: Option<String>,
    /// The Time fields that exist: the one being edited (and one that rejected its value),
    /// by boss instance id. Every other row draws its time as plain text.
    pub time_fields: HashMap<String, Entity<TimecodeField>>,
    /// Starts editing the Time cell of a boss instance id.
    pub on_edit_time: ValueCallback<(String, f64)>,
    /// Opens or closes a multi-hit placement (its first hit's id).
    pub on_toggle_series: ValueCallback<String>,
    /// The row flash: `(row id, strength)`.
    pub row_flash: Option<(String, f32)>,
    /// The flash of a Home chip: `(instance id, strength)`.
    pub chip_flash: Option<(String, f32)>,
    /// The open mit picker: `(slot id, row index, view)`.
    pub picker: Option<(String, usize, AnyView)>,
    /// Set while the mit picker is open: the cells' tooltips hide.
    pub tips_hidden: Rc<Cell<bool>>,
    /// An invisible bounds probe for scroll-into-view, when `(kind, id)` is the scroll target.
    pub probe: ProbeFn,
}

/// Builds the scroll-into-view probe element of `(kind, id)` when it is the scroll target.
pub type ProbeFn = Rc<dyn Fn(ProbeKind, &str) -> Option<AnyElement>>;

/// What a scroll-into-view probe is attached to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeKind {
    Row,
    Chip,
}

// ─── Cells ───────────────────────────────────────────────────────────────────

/// A 1px vertical rule over a cell's left edge, `dx` pixels from it (see [`Cols`]).
///
/// A collapsed border is centred on the edge and snapped to whole pixels, so the rule can sit
/// on the pixel left of the (rounded) cell edge; `dx` is that 0 or -1.
/// The first icon name of the chip that has an image: the form's icon, the form's
/// name, then the entry's own name (which is also the fallback when nothing is found).
fn chip_icon_name(chip: &ChipInfo) -> &str {
    chip.icon_candidates
        .iter()
        .find(|name| crate::assets::exists(&format!("mits/{}.png", icon_key(name))))
        .or(chip.icon_candidates.last())
        .map_or(chip.name.as_str(), String::as_str)
}

/// What a Home chip carries on its bottom-left corner: the lead time (`-10`).
fn chip_lead_badge(chip: &ChipInfo, size: gpui::Pixels) -> Option<AnyElement> {
    let edge: f32 = f32::from(size);
    let lead = chip.lead_sec?;
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(
                div()
                    .absolute()
                    .left(px(-1.0))
                    .bottom(px(-1.0))
                    .px(px(1.0))
                    .rounded(px(2.0))
                    .bg(rgb_hex(theme::BG_APP))
                    .text_color(rgb_hex(theme::TEXT_STRONG))
                    .text_size(px((edge * 0.4).clamp(8.0, 11.0)))
                    .line_height(gpui::relative(1.0))
                    .font_weight(FontWeight::BOLD)
                    .child(format!("-{}", format_number(lead.round()))),
            )
            .into_any_element(),
    )
}

/// What a Home chip with Rising Rhythm stacks carries on its bottom-right corner
/// (Improvised Finish): the stack count.
fn chip_stacks_badge(chip: &ChipInfo, size: gpui::Pixels) -> Option<AnyElement> {
    let edge: f32 = f32::from(size);
    let stacks = chip.stacks?;
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(
                div()
                    .absolute()
                    .right(px(-1.0))
                    .bottom(px(-1.0))
                    .px(px(2.0))
                    .rounded(px(2.0))
                    .bg(rgb_hex(theme::BG_APP))
                    .text_color(rgb_hex(theme::TEXT_STRONG))
                    .text_size(px((edge * 0.4).clamp(8.0, 11.0)))
                    .line_height(gpui::relative(1.0))
                    .font_weight(FontWeight::BOLD)
                    .child(stacks.to_string()),
            )
            .into_any_element(),
    )
}

/// Smallest icon size that still gets modifier badges: the toolbar's minimum, so every
/// icon size shows them.
const MODIFIER_BADGE_MIN_ICON: f32 = 16.0;
/// Space between a chip's icon and the badges beside it.
const BADGE_GAP: f32 = 2.0;
/// Width of the ring around a modifier badge.
const BADGE_RING: f32 = 1.5;

/// Diameter of a modifier badge (Zoe, Recitation, ...) beside a chip's icon of `edge` px.
fn modifier_badge_d(edge: f32) -> f32 {
    (edge * 0.85).max(14.0)
}

/// Edge of the receiver's job icon beside a chip's icon of `edge` px.
fn receiver_badge_d(edge: f32) -> f32 {
    edge.max(16.0)
}

/// Whether a chip shows modifier badges.
fn shows_modifiers(chip: &ChipInfo, edge: f32) -> bool {
    chip.is_home && !chip.modifiers.is_empty() && edge >= MODIFIER_BADGE_MIN_ICON
}

/// Whether a chip shows its receiver (or the `?` of a missing one).
fn shows_receiver(chip: &ChipInfo) -> bool {
    chip.receiver.is_some() || (chip.is_home && chip.receiver_unset)
}

/// The width of a chip of icon size `edge`: its icon and the badges beside it.
pub(super) fn chip_width(chip: &ChipInfo, edge: f32) -> f32 {
    let mut width = edge;
    if shows_modifiers(chip, edge) {
        width += chip.modifiers.len() as f32 * (BADGE_GAP + modifier_badge_d(edge));
    }
    if shows_receiver(chip) {
        width += BADGE_GAP + receiver_badge_d(edge);
    }
    width
}

/// The badges beside a Home chip's icon, in order: the modifier casts it used (Zoe,
/// Recitation, Emergency Tactics) as ringed round badges at the top, then the receiver of
/// a tank's cooldown (its job icon, or a dashed `?` while no target is picked) at the
/// bottom. With `on_select`, clicking a modifier selects that cast.
fn chip_side_badges(
    chip: &ChipInfo,
    size: gpui::Pixels,
    key_id: &str,
    on_select: Option<&ValueCallback<String>>,
) -> Vec<AnyElement> {
    let edge: f32 = f32::from(size);
    let mut out = Vec::new();
    if shows_modifiers(chip, edge) {
        let d = modifier_badge_d(edge);
        for m in &chip.modifiers {
            let icon_name = m
                .icon_candidates
                .iter()
                .find(|name| crate::assets::exists(&format!("mits/{}.png", icon_key(name))))
                .or(m.icon_candidates.last())
                .map_or(m.name.as_str(), String::as_str);
            // The art is pre-cropped to a circle, so no square corners show inside the ring.
            let el = div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(d))
                .rounded_full()
                .border(px(BADGE_RING))
                .border_color(rgb_hex(theme::TEXT_STRONG))
                .bg(rgb_hex(theme::BG_APP))
                .child(crate::ui::icons::round_mit_icon(
                    icon_name,
                    px(d - 2.0 * BADGE_RING),
                ));
            let Some(on_select) = on_select else {
                out.push(el.into_any_element());
                continue;
            };
            let (on_select, id, name) = (on_select.clone(), m.instance_id.clone(), m.name.clone());
            out.push(
                el.id(ElementId::from(SharedString::from(format!(
                    "{key_id}-mod-{}",
                    m.instance_id
                ))))
                .cursor_pointer()
                .tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(name.clone()).build(window, cx)
                })
                .on_mouse_down(gpui::MouseButton::Left, stop_mouse_down)
                .on_click(move |_, w, cx| {
                    cx.stop_propagation();
                    on_select(id.clone(), w, cx);
                })
                .into_any_element(),
            );
        }
    }
    if shows_receiver(chip) {
        let d = receiver_badge_d(edge);
        let el = div()
            .flex_none()
            .self_end()
            .flex()
            .items_center()
            .justify_center()
            .size(px(d));
        out.push(match &chip.receiver {
            Some(receiver) => el
                .child(crate::ui::icons::job_icon(receiver.job.as_str(), px(d)))
                .into_any_element(),
            None => el
                .rounded_full()
                .border_1()
                .border_dashed()
                .border_color(rgb_hex(bar::NEEDS_TARGET))
                .bg(rgb_hex(theme::BG_APP))
                .text_color(rgb_hex(bar::BADGE_UNSET_TEXT))
                .text_size(px((d * 0.8).max(8.0)))
                .line_height(gpui::relative(1.0))
                .font_weight(FontWeight::BOLD)
                .child("?")
                .into_any_element(),
        });
    }
    out
}

fn rule_v(dx: f32, color: Hsla) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(dx))
        .w(px(1.0))
        .bg(color)
}

/// A 1px horizontal rule `dy` pixels from the cell's top edge (see [`RowEdge`]).
fn rule_h(dy: f32, color: Hsla) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(px(dy))
        .h(px(1.0))
        .bg(color)
}

/// Pixel row of the header's bottom rule below the header's top.
const HEADER_RULE_Y: f32 = 28.0;

/// Pixel snapping of the table's columns.
///
/// Columns are laid out in fractions of a pixel and painted on whole pixels, while the GPUI
/// layout rounds every box by itself. So the widths are rounded here from their cumulative sum
/// and the rules get their 0 / -1 offset.
#[derive(Clone, Debug, Default)]
pub struct Cols {
    widths: Vec<f32>,
    dx: Vec<f32>,
}

/// Column index of the first Slot column.
const FIRST_SLOT: usize = 4;

impl Cols {
    fn w(&self, i: usize) -> f32 {
        self.widths[i]
    }
    fn dx(&self, i: usize) -> f32 {
        self.dx[i]
    }
}

/// Rounded cumulative edges: `(width, rule dx)` per real width.
fn snap_edges(real: &[f32]) -> Cols {
    let mut edge = 0.0_f32;
    let mut cols = Cols::default();
    for w in real {
        let next = edge + w;
        cols.widths.push(next.round() - edge.round());
        cols.dx.push((edge - 0.5).round() - edge.round());
        edge = next;
    }
    cols
}

/// Vertical counterpart of [`Cols`] for one row.
#[derive(Clone, Copy, Debug)]
pub struct RowEdge {
    /// The row's height in whole pixels.
    pub h: f32,
    /// Offset of the rule on the row's top edge: 0 or -1.
    pub dy: f32,
    /// The height the built row occupies in the layout. A hit row's content is never shorter
    /// than `HIT_ROW_MIN_H` rounded up, so it can be taller than `h`.
    pub span: f32,
}

/// The outer box of one table cell.
fn cell_box(width: f32, pad_y: f32) -> Div {
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .w(px(width))
        .px(px(PAD_X))
        .py(px(pad_y + HALF_RULE))
}

fn body_text(color: Hsla) -> Div {
    div()
        .text_size(rem(BODY_REM))
        .line_height(theme::line_height(0.0, BODY_REM))
        .text_color(color)
}

/// Mixes `pct` (0-1) of `tint` into the opaque `base`, per sRGB channel.
fn mix(tint: Hsla, pct: f32, base: Hsla) -> Hsla {
    let (t, b) = (tint.to_rgb(), base.to_rgb());
    gpui::Rgba {
        r: t.r * pct + b.r * (1.0 - pct),
        g: t.g * pct + b.g * (1.0 - pct),
        b: t.b * pct + b.b * (1.0 - pct),
        a: 1.0,
    }
    .into()
}

fn flash_overlay(strength: Option<f32>) -> Option<Div> {
    strength.map(|a| div().absolute().inset_0().bg(anim::grid_row_flash_color(a)))
}

// ─── Header ──────────────────────────────────────────────────────────────────

fn head_caption(window: &Window, text: &str) -> Div {
    div()
        .flex_none()
        .text_size(rem(HEAD_REM))
        .line_height(theme::line_height(0.0, HEAD_REM))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb_hex(theme::TEXT_CAPTION))
        .child(letter_spaced_upper(
            window,
            text,
            0.04,
            HEAD_REM,
            FontWeight::BOLD,
        ))
}

/// What a header edge drag resizes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResizeTarget {
    Fixed(FixedColumn),
    /// One Slot column, by roster slot id.
    Slot(String),
}

/// Starts a column drag: the target, the pointer's window x and the column's width.
pub type GrabFn = Rc<dyn Fn(ResizeTarget, f32, f32, &mut Window, &mut App)>;

/// The grab strip on a header cell's right edge; `None` without a handler.
fn grab_strip(
    target: ResizeTarget,
    width: f32,
    on_grab: Option<&GrabFn>,
) -> Option<gpui::Stateful<Div>> {
    let on_grab = on_grab?.clone();
    let id: SharedString = match &target {
        ResizeTarget::Fixed(col) => format!("sg-grab-{}", col.label()).into(),
        ResizeTarget::Slot(slot_id) => format!("sg-grab-slot-{slot_id}").into(),
    };
    Some(
        div()
            .id(ElementId::from(id))
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(px(GRAB_W))
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(|s| s.bg(rgb_hex(theme::ACCENT).opacity(0.45)))
            .on_mouse_down(gpui::MouseButton::Left, move |ev, window, cx| {
                cx.stop_propagation();
                on_grab(target.clone(), f32::from(ev.position.x), width, window, cx);
            }),
    )
}

/// The header row: `Time | Ability | Type | Damage | <slots> | filler`; hidden columns are
/// left out. With `on_grab` the cells' right edges can be dragged.
pub fn header_row(
    window: &Window,
    model: &GridModel,
    metrics: &GridMetrics,
    table_w: f32,
    filler: bool,
    on_grab: Option<&GrabFn>,
) -> Div {
    let bottom = rgb_hex(theme::GRID_RULE);
    let cols = metrics.cols(table_w);
    let fixed = |col: FixedColumn, i: usize| {
        (cols.w(i) > 0.0).then(|| {
            cell_box(cols.w(i), HEAD_PAD_Y)
                .pt(px(HEAD_PAD_Y + 0.5))
                .pb(px(HEAD_PAD_Y - 0.5))
                .h(px(HEADER_H))
                .bg(rgb_hex(theme::BG_POPOVER))
                .child(head_caption(window, col.label()))
                .child(rule_h(HEADER_RULE_Y, bottom))
                .children(grab_strip(ResizeTarget::Fixed(col), cols.w(i), on_grab))
        })
    };
    let mut row = div()
        .flex()
        .flex_none()
        .w(px(table_w))
        .children(fixed(FixedColumn::Time, 0))
        .children(fixed(FixedColumn::Ability, 1))
        .children(fixed(FixedColumn::Type, 2))
        .children(fixed(FixedColumn::Damage, 3));
    for (i, slot) in model.slots.iter().enumerate() {
        let col = FIRST_SLOT + i;
        row = row.child(
            slot_head(i, slot, cols.w(col), cols.dx(col), bottom).children(grab_strip(
                ResizeTarget::Slot(slot.id.clone()),
                cols.w(col),
                on_grab,
            )),
        );
    }
    if filler {
        let col = FIRST_SLOT + model.slots.len();
        row = row.child(
            div()
                .relative()
                .flex_none()
                .w(px(cols.w(col)))
                .h(px(HEADER_H))
                .bg(rgb_hex(theme::BG_POPOVER))
                .child(rule_v(cols.dx(col), theme::grid_lane_rule()))
                .child(rule_h(HEADER_RULE_Y, bottom)),
        );
    }
    row
}

/// A Slot column head: role colour, the job icon and the label centred together as one group.
fn slot_head(index: usize, slot: &SlotHead, width: f32, dx: f32, bottom: Hsla) -> Div {
    let icon = JobIcon::new(("sg-head-icon", index), slot.job)
        .size(px(20.0))
        .title(slot.label.clone());
    let label = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(rem(0.35))
        .min_w_0()
        .max_w_full()
        .child(div().flex_none().child(icon))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(rem(HEAD_REM))
                .line_height(theme::line_height(0.0, HEAD_REM))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb_hex(theme::GRID_SLOT_TEXT))
                .child(SharedString::from(slot.label.clone())),
        );
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(width))
        .h(px(HEADER_H))
        .px(px(PAD_X))
        .bg(job_color(slot.job))
        .child(label)
        .child(rule_v(
            dx,
            if index == 0 {
                theme::grid_data_rule()
            } else {
                theme::grid_head_lane_rule()
            },
        ))
        .child(rule_h(HEADER_RULE_Y, bottom))
}

// ─── Body ────────────────────────────────────────────────────────────────────

/// Shared inputs of the body builders.
pub struct Body<'a> {
    pub model: &'a GridModel,
    pub display: DisplayOptions,
    pub metrics: GridMetrics,
    pub table_w: f32,
    pub filler: bool,
    pub live: Option<&'a Live>,
}

/// A keyboard-focusable, mouse-activated element: returns the focus handle and whether the
/// keyboard ring shows.
fn focus_state(id: &SharedString, window: &mut Window, cx: &mut App) -> (FocusHandle, bool) {
    let handle = window
        .use_keyed_state(ElementId::from(id.clone()), cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let ring = handle.is_focused(window) && window.last_input_was_keyboard();
    (handle, ring)
}

/// Enter / Space on a focused button.
fn activate_on_key(
    on_activate: impl Fn(&mut Window, &mut App) + 'static,
) -> impl Fn(&gpui::KeyDownEvent, &mut Window, &mut App) {
    move |ev, window, cx| {
        if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
            on_activate(window, cx);
            cx.stop_propagation();
        }
    }
}

fn tooltip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| gpui_component::tooltip::Tooltip::new(text).build(window, cx)
}

/// A tooltip that goes away while `hidden` is set: the tooltip is built once per hover, so it
/// has to hide itself when a click opens the picker.
struct HidingTip {
    tip: AnyView,
    hidden: Rc<Cell<bool>>,
}

impl Render for HidingTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.hidden.get() {
            div().into_any_element()
        } else {
            self.tip.clone().into_any_element()
        }
    }
}

fn hiding_tooltip(
    text: &'static str,
    hidden: Rc<Cell<bool>>,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| {
        let tip = gpui_component::tooltip::Tooltip::new(text).build(window, cx);
        let hidden = hidden.clone();
        cx.new(|_| HidingTip { tip, hidden }).into()
    }
}

fn stop_mouse_down(_: &gpui::MouseDownEvent, _: &mut Window, cx: &mut App) {
    cx.stop_propagation();
}

impl Body<'_> {
    /// The vertical edge of every body row (one per model item; the single empty-state row when
    /// there are none).
    ///
    /// Heights are fractional; each row gets the whole-pixel height between its rounded top
    /// and bottom edges so the rows do not drift.
    pub fn edges(&self, window: &Window) -> Vec<RowEdge> {
        let mut top = HEADER_H;
        let mut edge = |real: f32, min_span: f32| {
            let h = (top + real).round() - top.round();
            let e = RowEdge {
                h,
                dy: (top - 0.5).round() - top.round(),
                span: h.max(min_span),
            };
            top += real;
            e
        };
        if self.model.items.is_empty() {
            return vec![edge(EMPTY_ROW_H, 0.0)];
        }
        self.model
            .items
            .iter()
            .map(|item| match item {
                GridItem::Phase { .. } => edge(PHASE_ROW_H, 0.0),
                GridItem::Hit(row) => edge(self.hit_height(window, row), HIT_ROW_MIN_H.round()),
            })
            .collect()
    }

    /// The rows: phase headers and hits, or the empty-state row.
    pub fn rows(&self, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let edges = self.edges(window);
        self.rows_where(window, cx, &edges, |_| true)
    }

    /// Like [`Body::rows`], but only the items `build` accepts become elements; a run of skipped
    /// rows is one spacer of the same height, so everything after it stays where it was.
    pub fn rows_where(
        &self,
        window: &mut Window,
        cx: &mut App,
        edges: &[RowEdge],
        build: impl Fn(usize) -> bool,
    ) -> Vec<AnyElement> {
        if self.model.items.is_empty() {
            return vec![self.empty_row(edges[0]).into_any_element()];
        }
        let mut out = Vec::new();
        let mut skipped = 0.0_f32;
        let spacer = |height: f32| {
            div()
                .flex_none()
                .w(px(self.table_w))
                .h(px(height))
                .into_any_element()
        };
        for (i, item) in self.model.items.iter().enumerate() {
            if !build(i) {
                skipped += edges[i].span;
                continue;
            }
            if skipped > 0.0 {
                out.push(spacer(skipped));
                skipped = 0.0;
            }
            out.push(match item {
                GridItem::Phase { text } => {
                    self.phase_row(window, text, edges[i]).into_any_element()
                }
                GridItem::Hit(row) => self.hit_row(window, cx, row, edges[i]).into_any_element(),
            });
        }
        if skipped > 0.0 {
            out.push(spacer(skipped));
        }
        out
    }

    /// The row height: the tallest of the Time cell's input row, the wrapped name
    /// (17px lines) and the wrapped chips of the Slot cells, plus padding and the collapsed
    /// border (see `HIT_ROW_MIN_H`).
    fn hit_height(&self, window: &Window, row: &GridRow) -> f32 {
        let pad = 2.0 * (PAD_Y + HALF_RULE);
        let lines = wrap_lines(window, &row_texts(row).0, self.metrics.name_text) as f32;
        let name = lines * line_normal_px(BODY_REM) + pad;
        let chips = row
            .cells
            .iter()
            .enumerate()
            .map(|(i, nodes)| self.chips_height(nodes, self.slot_content_w(i)))
            .fold(0.0_f32, f32::max);
        HIT_ROW_MIN_H.max(name).max(chips + pad)
    }

    /// The width the chips of Slot column `index` wrap in: its own (possibly dragged) width.
    fn slot_content_w(&self, index: usize) -> f32 {
        self.metrics
            .slots
            .get(index)
            .map_or(self.display.column_width, |w| w - 2.0 * PAD_X - 1.0)
    }

    /// Height of `nodes` wrapping in `width` (with a `0.2rem` gap). Empty sub-columns
    /// (`CellNode::Gap`) take no room: the icons always start at the left edge.
    fn chips_height(&self, nodes: &[CellNode], width: f32) -> f32 {
        if nodes.is_empty() {
            return 0.0;
        }
        let (icon, gap) = (self.display.icon_size, 0.2 * theme::REM);
        let (mut lines, mut used) = (1.0_f32, 0.0_f32);
        for node in nodes {
            let w = match node {
                CellNode::Chip(chip) => chip_width(chip, icon),
                CellNode::Gap => continue,
                CellNode::PlacementSlot { .. } => icon,
            };
            if used > 0.0 && used + gap + w > width + 0.01 {
                lines += 1.0;
                used = w;
            } else {
                used += if used > 0.0 { gap + w } else { w };
            }
        }
        lines * icon + (lines - 1.0) * gap
    }

    /// The empty-state row.
    fn empty_row(&self, edge: RowEdge) -> Div {
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w(px(self.table_w))
            .h(px(edge.h))
            .px(px(PAD_X))
            .child(
                body_text(rgb_hex(theme::GRID_EMPTY_TEXT))
                    .child(ffxiv_timeline_core::logic::simple_grid::NO_BOSS_ABILITIES_TEXT),
            )
            .child(rule_h(edge.dy, theme::grid_cell_rule()))
    }

    /// A phase header row.
    fn phase_row(&self, window: &Window, text: &str, edge: RowEdge) -> Div {
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w(px(self.table_w))
            .px(px(PAD_X))
            .h(px(edge.h))
            .bg(rgb_hex(theme::GRID_PHASE_HEAD_BG))
            .text_size(rem(HEAD_REM))
            .line_height(theme::line_height(0.0, HEAD_REM))
            .text_color(rgb_hex(theme::TEXT_TOGGLE))
            .child(letter_spaced_upper(
                window,
                text,
                0.05,
                HEAD_REM,
                FontWeight::NORMAL,
            ))
            .child(rule_h(edge.dy, theme::grid_cell_rule()))
    }

    fn hit_row(&self, window: &mut Window, cx: &mut App, row: &GridRow, edge: RowEdge) -> Div {
        let live = self.live;
        let selected = live.is_some_and(|l| l.selected_boss.as_deref() == Some(&row.instance_id));
        let alt = row.stripe % 2 == 1;
        let flash = live
            .and_then(|l| l.row_flash.as_ref())
            .filter(|(id, _)| *id == row.instance_id)
            .map(|(_, a)| *a);
        let group: SharedString = format!("sg-row-{}", row.instance_id).into();
        let m = self.metrics.clone();
        let cols = m.cols(self.table_w);

        // Fixed columns: zebra, hover, selected accent (selected beats hover, hover beats zebra).
        let fixed = |col: usize| {
            let c = cell_box(cols.w(col), PAD_Y);
            let c = if selected {
                c.bg(theme::grid_row_selected_bg())
            } else {
                let c = if alt {
                    c.bg(theme::grid_row_alt_bg())
                } else {
                    c
                };
                c.group_hover(group.clone(), |s| s.bg(rgb_hex(theme::GRID_ROW_HOVER_BG)))
            };
            c.children(flash_overlay(flash))
        };
        let rule = |d: Div| d.child(rule_h(edge.dy, theme::grid_cell_rule()));

        // Time. A column dragged narrower than its content clips it.
        let mut time = fixed(0);
        let mut time_inner = div()
            .flex()
            .flex_none()
            .items_center()
            .w(px((cols.w(0) - 2.0 * PAD_X).max(0.0)))
            .overflow_hidden();
        if !row.phase_prefix.is_empty() {
            time_inner = time_inner.child(
                body_text(rgb_hex(theme::TEXT_MUTED))
                    .flex_none()
                    .mr(px(PREFIX_GAP))
                    .whitespace_nowrap()
                    .child(SharedString::from(row.phase_prefix.clone())),
            );
        }
        time_inner = match live.and_then(|l| l.time_fields.get(&row.instance_id)) {
            Some(field) => time_inner.child(field.clone()),
            // The live grid draws the cell as the Ghost field looks at rest; a press swaps in
            // the real input (one per edited cell instead of one per built row).
            None if live.is_some() => {
                let on_edit = live.map(|l| l.on_edit_time.clone());
                let id = row.instance_id.clone();
                let effect_time = row.effect_time;
                time_inner.child(
                    div()
                        .id(SharedString::from(format!("time-cell-{id}")))
                        .flex()
                        .flex_none()
                        .items_center()
                        .w(px(TIME_INPUT_W))
                        .px(rem(0.25))
                        .py(rem(0.1))
                        .rounded(px(theme::RADIUS_SM))
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .cursor_text()
                        .hover(|s| {
                            s.border_color(rgb_hex(theme::BORDER_FIELD))
                                .bg(rgb_hex(theme::BG_FIELD))
                        })
                        .text_color(rgb_hex(theme::TEXT_ICON))
                        .text_size(rem(BODY_REM))
                        .line_height(theme::line_height(0.0, BODY_REM))
                        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                            if let Some(on_edit) = &on_edit {
                                on_edit((id.clone(), effect_time), window, cx);
                            }
                            cx.stop_propagation();
                        })
                        .child(SharedString::from(
                            ffxiv_timeline_core::logic::timeline_constants::seconds_to_timecode(
                                row.effect_time,
                            ),
                        )),
                )
            }
            None => time_inner.child(
                body_text(rgb_hex(theme::TEXT_ICON))
                    .flex_none()
                    .w(px(TIME_INPUT_W))
                    .px(rem(0.25))
                    .child(SharedString::from(
                        ffxiv_timeline_core::logic::timeline_constants::seconds_to_timecode(
                            row.effect_time,
                        ),
                    )),
            ),
        };
        time = time.child(time_inner);
        if selected && flash.is_none() {
            // Selection accent: a 3px bar on the left edge; the flash replaces it while it runs.
            time = time.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.0))
                    .bg(rgb_hex(theme::SELECTION_ALT)),
            );
        }
        let time = rule(time);

        // Ability.
        let (name_text, damage_text) = row_texts(row);
        let name_color = row
            .ability
            .as_ref()
            .and_then(|a| a.name_color)
            .map(theme::readable_text)
            .unwrap_or_else(|| rgb_hex(theme::GRID_NAME_TEXT));
        let name_box = div()
            .flex_none()
            .overflow_hidden()
            .w(px(m.name_text + 1.0))
            .child(SharedString::from(name_text));
        let name_inner: AnyElement = match (live, &row.ability) {
            (Some(l), Some(_)) => {
                let id: SharedString = format!("sg-name-{}", row.instance_id).into();
                let (handle, ring) = focus_state(&id, window, cx);
                let on_select = l.on_select_boss.clone();
                let boss_id = row.instance_id.clone();
                let key = {
                    let (on_select, boss_id) = (on_select.clone(), boss_id.clone());
                    activate_on_key(move |w, cx| on_select(boss_id.clone(), w, cx))
                };
                div()
                    .id(ElementId::from(id))
                    .relative()
                    .flex_none()
                    .track_focus(&handle.tab_stop(true))
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .on_mouse_down(gpui::MouseButton::Left, stop_mouse_down)
                    .on_click(move |_, w, cx| on_select(boss_id.clone(), w, cx))
                    .on_key_down(key)
                    .child(name_box)
                    .when(ring, |d| d.child(focus::focus_ring(2.0)))
                    .into_any_element()
            }
            _ => name_box.into_any_element(),
        };
        // A tank buster's name cell carries a tank-coloured tint and a stripe on its left.
        let tank_buster = row.ability.as_ref().is_some_and(|a| a.tank_buster);
        let name = rule(
            fixed(1)
                .when(tank_buster, |d| {
                    d.bg(rgb_hex(theme::TANK_BUSTER).opacity(0.14)).child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.0))
                            .bg(rgb_hex(theme::TANK_BUSTER)),
                    )
                })
                .child(
                    body_text(name_color)
                        .flex()
                        .items_start()
                        .children(self.series_toggle(row))
                        .child(name_inner),
                ),
        );

        let kind_el: AnyElement = match &row.ability {
            Some(a) => crate::ui::icons::damage_type_icon(
                ElementId::from(SharedString::from(format!("sg-type-{}", row.instance_id))),
                a.damage_type,
                px(TYPE_ICON),
            )
            .into_any_element(),
            None => body_text(rgb_hex(theme::TEXT_CAPTION))
                .child("\u{2014}")
                .into_any_element(),
        };
        let kind = rule(fixed(2).child(kind_el));
        let damage = rule(
            fixed(3).child(
                body_text(rgb_hex(theme::TEXT_TOGGLE))
                    .w(px((cols.w(3) - 2.0 * PAD_X).max(0.0)))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(SharedString::from(damage_text)),
            ),
        );

        let mut line = div()
            .group(group.clone())
            .relative()
            .flex()
            .flex_none()
            .min_h(px(edge.h))
            .w(px(self.table_w))
            .children((cols.w(0) > 0.0).then_some(time))
            .child(name)
            .children((cols.w(2) > 0.0).then_some(kind))
            .children((cols.w(3) > 0.0).then_some(damage));
        for (i, slot) in self.model.slots.iter().enumerate() {
            line = line
                .child(self.slot_cell(window, cx, row, i, slot, &cols, edge, &group, alt, flash));
        }
        if self.filler {
            let col = FIRST_SLOT + self.model.slots.len();
            line = line.child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(cols.w(col)))
                    .group_hover(group.clone(), |s| s.bg(rgb_hex(theme::GRID_ROW_HOVER_BG)))
                    .children(flash_overlay(flash))
                    .child(rule_v(cols.dx(col), theme::grid_lane_rule()))
                    .child(rule_h(edge.dy, theme::grid_cell_rule())),
            );
        }
        line.children(live.and_then(|l| (l.probe)(ProbeKind::Row, &row.instance_id)))
    }

    /// The expand / collapse control before a multi-hit placement's name (a blank of the
    /// same width on the other rows, so the names line up); `None` when no row has one.
    fn series_toggle(&self, row: &GridRow) -> Option<AnyElement> {
        let lead = self.metrics.name_lead;
        if lead <= 0.0 {
            return None;
        }
        let slot = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .w(px(lead))
            .h(px(line_normal_px(BODY_REM)));
        let toggle = row.ability.as_ref().and_then(|a| a.series_toggle.as_ref());
        let (Some(l), Some(t)) = (self.live, toggle) else {
            return Some(slot.into_any_element());
        };
        let (on_toggle, first_id) = (l.on_toggle_series.clone(), t.first_id.clone());
        let angle = if t.expanded {
            0.0
        } else {
            -std::f32::consts::FRAC_PI_2
        };
        Some(
            slot.id(ElementId::from(SharedString::from(format!(
                "sg-series-{first_id}"
            ))))
            .cursor_pointer()
            .tooltip(tooltip(if t.expanded {
                "Show the first hit only"
            } else {
                "Show every hit"
            }))
            .on_mouse_down(gpui::MouseButton::Left, stop_mouse_down)
            .on_click(move |_, w, cx| on_toggle(first_id.clone(), w, cx))
            .child(
                svg()
                    .path(crate::ui::icons::IconName::Chevron.path())
                    .size(px(12.0))
                    .flex_none()
                    .text_color(rgb_hex(theme::TEXT_ICON))
                    .with_transformation(Transformation::rotate(radians(angle))),
            )
            .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn slot_cell(
        &self,
        window: &mut Window,
        cx: &mut App,
        row: &GridRow,
        index: usize,
        slot: &SlotHead,
        cols: &Cols,
        edge: RowEdge,
        row_group: &SharedString,
        alt: bool,
        flash: Option<f32>,
    ) -> Div {
        let live = self.live;
        let tint = job_color(slot.job);
        let rest = tint.opacity(if alt { 0.22 } else { 0.12 });
        let hover = mix(tint, 0.32, rgb_hex(theme::GRID_CELL_HOVER_BASE));
        let cell_group: SharedString = format!("sg-cell-{}-{}", row.instance_id, slot.id).into();

        let nodes: Vec<AnyElement> = row.cells[index]
            .iter()
            .enumerate()
            .filter_map(|(n, node)| match node {
                CellNode::Chip(chip) => Some(self.chip(window, cx, chip, &slot.id, row.row_index)),
                // An empty sub-column takes no room: the icons start at the left edge.
                CellNode::Gap => None,
                CellNode::PlacementSlot { effect_time } => {
                    Some(self.placement_slot(window, cx, *effect_time, &slot.id, row.row_index, n))
                }
            })
            .collect();
        let inner = div()
            .relative()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(rem(0.2))
            .justify_start()
            .w(px(self.slot_content_w(index)))
            .children(nodes);

        let col = FIRST_SLOT + index;
        let mut cell = cell_box(cols.w(col), PAD_Y)
            .pl(px(PAD_X + 1.0))
            .group(cell_group.clone())
            .bg(rest)
            .group_hover(row_group.clone(), move |s| s.bg(hover))
            .children(flash_overlay(flash));
        if let (Some(l), false) = (live, slot.job == JobOrUnset::Unset) {
            cell = cell.child(self.add_overlay(window, cx, l, row, slot, &cell_group));
        }
        cell = cell
            .child(inner)
            .child(rule_v(
                cols.dx(col),
                if index == 0 {
                    theme::grid_data_rule()
                } else {
                    theme::grid_lane_rule()
                },
            ))
            .child(rule_h(edge.dy, theme::grid_cell_rule()));
        if let Some((slot_id, row_index, picker)) = live.and_then(|l| l.picker.as_ref()) {
            if *slot_id == slot.id && *row_index == row.row_index {
                cell = cell.child(fit_popover_in(
                    div().absolute().top_full().left_0().child(picker.clone()),
                    |fit| super::layer::clipped_layer(PICKER_PRIORITY, fit).into_any_element(),
                ));
            }
        }
        cell
    }

    /// The full-cell "Add mitigation" button under the chips.
    fn add_overlay(
        &self,
        window: &mut Window,
        cx: &mut App,
        live: &Live,
        row: &GridRow,
        slot: &SlotHead,
        cell_group: &SharedString,
    ) -> AnyElement {
        let id: SharedString = format!("sg-add-{}-{}", row.instance_id, slot.id).into();
        let (handle, ring) = focus_state(&id, window, cx);
        let open = live.on_open_picker.clone();
        let target = (slot.id.clone(), row.row_index);
        let key = {
            let (open, target) = (open.clone(), target.clone());
            activate_on_key(move |w, cx| open(target.clone(), w, cx))
        };
        div()
            .id(ElementId::from(id))
            .absolute()
            .inset_0()
            .track_focus(&handle.tab_stop(true))
            .cursor_pointer()
            .group_hover(cell_group.clone(), |s| s.bg(rgb_hex(theme::BG_BUTTON)))
            .tooltip(hiding_tooltip("Add mitigation", live.tips_hidden.clone()))
            .on_click(move |_, w, cx| open(target.clone(), w, cx))
            .on_key_down(key)
            .when(ring, |d| {
                d.child(focus::offset_outline(
                    1.0,
                    rgb_hex(theme::GRID_CELL_ADD_FOCUS),
                    -1.0,
                    0.0,
                ))
            })
            .into_any_element()
    }

    /// A Home chip or a faded Coverage marker, selectable.
    fn chip(
        &self,
        window: &mut Window,
        cx: &mut App,
        chip: &ChipInfo,
        slot_id: &str,
        row_index: usize,
    ) -> AnyElement {
        let size = px(self.display.icon_size);
        let live = self.live;
        let placing = self
            .model
            .placement
            .as_ref()
            .is_some_and(|p| p.child_id == chip.instance_id);
        let selected = live.is_some_and(|l| l.selected_mit.as_deref() == Some(&chip.instance_id));
        let dimmed = placing && !chip.is_home;
        let opacity = if dimmed {
            0.18
        } else if chip.is_home {
            1.0
        } else {
            0.4
        };
        let flash = live
            .and_then(|l| l.chip_flash.as_ref())
            .filter(|(id, _)| chip.is_home && *id == chip.instance_id)
            .map(|(_, a)| *a);
        let key_id: SharedString =
            format!("sg-chip-{row_index}-{slot_id}-{}", chip.instance_id).into();

        let icon_name = chip_icon_name(chip);
        let icon: AnyElement = if live.is_some() {
            MitIcon::new(
                ElementId::from(SharedString::from(format!("{key_id}-icon"))),
                icon_name.to_string(),
            )
            .size(size)
            .title(chip.title.clone())
            .into_any_element()
        } else {
            crate::ui::icons::mit_icon(icon_name, size).into_any_element()
        };
        let mut el = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(BADGE_GAP))
            .w(px(chip_width(chip, self.display.icon_size)))
            .h(size)
            .rounded(px(theme::RADIUS_SM))
            .opacity(opacity)
            .child(
                div()
                    .relative()
                    .flex_none()
                    .size(size)
                    .child(icon)
                    .children(chip.is_home.then(|| chip_lead_badge(chip, size)).flatten())
                    .children(
                        chip.is_home
                            .then(|| chip_stacks_badge(chip, size))
                            .flatten(),
                    ),
            )
            .children(chip_side_badges(
                chip,
                size,
                &key_id,
                live.map(|l| &l.on_select_mit),
            ));
        // The flash replaces the chip's own outline while it runs.
        match flash {
            Some(a) => {
                el = el.child(focus::offset_outline(
                    4.0 * a,
                    rgb_hex(theme::FLASH_COLOR).opacity(0.75 * a),
                    0.0,
                    theme::RADIUS_SM,
                ));
            }
            None if selected => {
                el = el.child(focus::offset_outline(
                    2.0,
                    rgb_hex(theme::SELECTION_ALT),
                    0.0,
                    theme::RADIUS_SM,
                ));
            }
            None => {}
        }
        if chip.is_gated {
            el = el.child(
                focus::offset_outline(
                    1.0,
                    rgb_hex(theme::GRID_CHIP_GATED_OUTLINE),
                    1.0,
                    theme::RADIUS_SM,
                )
                .border_dashed(),
            );
        }
        let Some(l) = live else {
            return el.into_any_element();
        };
        let (handle, ring) = focus_state(&key_id, window, cx);
        let on_select = l.on_select_mit.clone();
        let instance_id = chip.instance_id.clone();
        let key = {
            let (on_select, instance_id) = (on_select.clone(), instance_id.clone());
            activate_on_key(move |w, cx| on_select(instance_id.clone(), w, cx))
        };
        let el = el
            .children(
                chip.is_home
                    .then(|| (l.probe)(ProbeKind::Chip, &chip.instance_id))
                    .flatten(),
            )
            .when(ring, |d| d.child(focus::focus_ring(theme::RADIUS_SM)))
            .id(ElementId::from(key_id))
            .track_focus(&handle.tab_stop(true))
            .cursor_pointer()
            .on_mouse_down(gpui::MouseButton::Left, stop_mouse_down)
            .on_click(move |_, w, cx| on_select(instance_id.clone(), w, cx))
            .on_key_down(key);
        if !(placing && chip.is_home) {
            return el.into_any_element();
        }
        // The selected child's Home chip carries an x that deletes it.
        let remove = l.on_remove_child.clone();
        let child_id = chip.instance_id.clone();
        div()
            .relative()
            .flex()
            .flex_none()
            .child(el)
            .child(
                div()
                    .id(ElementId::from(SharedString::from(format!(
                        "sg-chip-x-{row_index}-{child_id}"
                    ))))
                    .absolute()
                    .top(px(-6.0))
                    .right(px(-6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded_full()
                    .bg(rgb_hex(theme::GRID_CHIP_REMOVE_BG))
                    .text_color(rgb_hex(theme::TEXT_STRONG))
                    .text_size(px(11.0))
                    .line_height(gpui::relative(1.0))
                    .cursor_pointer()
                    .tooltip(tooltip(REMOVE_CHILD_TITLE))
                    .on_mouse_down(gpui::MouseButton::Left, stop_mouse_down)
                    .on_click(move |_, w, cx| {
                        cx.stop_propagation();
                        remove(child_id.clone(), w, cx);
                    })
                    .child("\u{00d7}"),
            )
            .into_any_element()
    }

    /// The dashed re-anchor target of a selected gated child.
    fn placement_slot(
        &self,
        window: &mut Window,
        cx: &mut App,
        effect_time: f64,
        slot_id: &str,
        row_index: usize,
        n: usize,
    ) -> AnyElement {
        let size = px(self.display.icon_size);
        let Some(l) = self.live else {
            return div().flex_none().w(size).h(size).into_any_element();
        };
        let key_id: SharedString = format!("sg-place-{row_index}-{slot_id}-{n}").into();
        let (handle, ring) = focus_state(&key_id, window, cx);
        let reanchor = l.on_reanchor.clone();
        let key = {
            let reanchor = reanchor.clone();
            activate_on_key(move |w, cx| reanchor(effect_time, w, cx))
        };
        div()
            .id(ElementId::from(key_id))
            .relative()
            .flex_none()
            .w(size)
            .h(size)
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_dashed()
            .border_color(rgb_hex(theme::SELECTION_ALT))
            .track_focus(&handle.tab_stop(true))
            .cursor_pointer()
            .hover(|s| s.bg(theme::grid_placement_hover_bg()))
            .tooltip(tooltip(PLACEMENT_SLOT_TITLE))
            .on_mouse_down(gpui::MouseButton::Left, stop_mouse_down)
            .on_click(move |_, w, cx| reanchor(effect_time, w, cx))
            .on_key_down(key)
            .when(ring, |d| d.child(focus::focus_ring(theme::RADIUS_SM)))
            .into_any_element()
    }
}

/// Paint priority of the mit picker layer.
pub const PICKER_PRIORITY: usize = 10;
