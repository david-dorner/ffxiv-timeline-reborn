//! The Ability Colors modal. A surfaced-scheme chooser on top,
//! then one swatch row per damage type and per target pattern.
//!
//! Entry: `cx.new(|cx| AbilityColorsModal::new(window, cx))`. The modal host creates the
//! view when the modal opens and drops it on close, so the draft is re-seeded from the
//! saved config on every open (Cancel discards this session's edits).
//!
//! The swatch is the trigger of the kit [`ColorPicker`] (palette, sliders and hex inside its
//! popover), followed by the clear button. An unset value shows the checkerboard chip; `×`
//! clears it back to the theme-neutral default.

use ffxiv_timeline_core::{
    domain::types::{DamageType, TargetPattern},
    prefs::ability_colors::{AbilityColorConfig, SurfacedScheme},
};
use gpui::{
    div, prelude::*, px, AnyElement, Context, ElementId, Entity, FocusHandle, FontWeight,
    IntoElement, KeyDownEvent, Render, Subscription, Window,
};
use gpui_component::{
    color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
    Icon,
};

use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        checkbox::Radio,
        controls::{delete_glyph, AppButton, ButtonLook},
        modal::{form_actions, modal_header, Modal},
        shared::capitalize,
        text::letter_spaced_upper,
        theme::{self, parse_hex_color, rgb_hex, to_hex_color},
    },
};

/// Where the picker opens for a value that is not customised.
const UNSET_PICKER_SEED: &str = "#888888";

/// One colour row: a damage type or a target pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorKey {
    Damage(DamageType),
    Pattern(TargetPattern),
}

impl ColorKey {
    fn all() -> impl Iterator<Item = ColorKey> {
        DamageType::ALL
            .iter()
            .map(|t| ColorKey::Damage(*t))
            .chain(TargetPattern::ALL.iter().map(|p| ColorKey::Pattern(*p)))
    }

    fn name(self) -> &'static str {
        match self {
            ColorKey::Damage(t) => t.as_str(),
            ColorKey::Pattern(p) => p.as_str(),
        }
    }

    fn get(self, config: &AbilityColorConfig) -> Option<&String> {
        match self {
            ColorKey::Damage(t) => config.damage_type_colors.get(&t),
            ColorKey::Pattern(p) => config.target_pattern_colors.get(&p),
        }
    }

    fn set(self, config: &mut AbilityColorConfig, hex: Option<String>) {
        match (self, hex) {
            (ColorKey::Damage(t), Some(hex)) => {
                config.damage_type_colors.insert(t, hex);
            }
            (ColorKey::Damage(t), None) => {
                config.damage_type_colors.remove(&t);
            }
            (ColorKey::Pattern(p), Some(hex)) => {
                config.target_pattern_colors.insert(p, hex);
            }
            (ColorKey::Pattern(p), None) => {
                config.target_pattern_colors.remove(&p);
            }
        }
    }
}

struct ColorRow {
    key: ColorKey,
    picker: Entity<ColorPickerState>,
}

pub struct AbilityColorsModal {
    draft: AbilityColorConfig,
    rows: Vec<ColorRow>,
    scheme_focus: [FocusHandle; 2],
    focused_first: bool,
    _subs: Vec<Subscription>,
}

const SCHEMES: [(SurfacedScheme, &str); 2] = [
    (SurfacedScheme::DamageType, "Damage type"),
    (SurfacedScheme::TargetPattern, "Target pattern"),
];

impl AbilityColorsModal {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = AppState::get(cx).read(cx).ability_colors().clone();
        let mut rows = Vec::new();
        let mut subs = Vec::new();
        for key in ColorKey::all() {
            let current = key.get(&draft).cloned();
            let seed = parse_hex_color(current.as_deref().unwrap_or(UNSET_PICKER_SEED));
            let picker = cx.new(|cx| {
                let state = ColorPickerState::new(window, cx);
                match seed {
                    Some(seed) => state.default_value(seed),
                    None => state,
                }
            });
            subs.push(
                cx.subscribe(&picker, move |this, _, event: &ColorPickerEvent, cx| {
                    let ColorPickerEvent::Change(Some(color)) = event else {
                        return;
                    };
                    this.pick(key, to_hex_color(*color), cx);
                }),
            );
            rows.push(ColorRow { key, picker });
        }
        Self {
            draft,
            rows,
            scheme_focus: [cx.focus_handle(), cx.focus_handle()],
            focused_first: false,
            _subs: subs,
        }
    }

    fn row(&self, key: ColorKey) -> Option<&ColorRow> {
        self.rows.iter().find(|r| r.key == key)
    }

    /// A colour chosen in the picker popover.
    fn pick(&mut self, key: ColorKey, hex: String, cx: &mut Context<Self>) {
        key.set(&mut self.draft, Some(hex));
        cx.notify();
    }

    /// Clears a colour: back to the theme-neutral default.
    fn clear(&mut self, key: ColorKey, window: &mut Window, cx: &mut Context<Self>) {
        key.set(&mut self.draft, None);
        if let Some(row) = self.row(key) {
            if let Some(seed) = parse_hex_color(UNSET_PICKER_SEED) {
                row.picker.update(cx, |p, cx| p.set_value(seed, window, cx));
            }
        }
        cx.notify();
    }

    fn set_scheme(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.surfaced_scheme = SCHEMES[index].0;
        window.focus(&self.scheme_focus[index], cx);
        cx.notify();
    }

    /// Escape (or a press on the backdrop) while a picker popover is open closes the popover
    /// only. `true` if one was open.
    fn close_open_picker(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.rows.iter().find(|r| r.picker.read(cx).is_open()) else {
            return false;
        };
        row.picker.update(cx, |p, cx| p.set_open(false, cx));
        true
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let state = AppState::get(cx);
        if self.draft == *state.read(cx).ability_colors() {
            return;
        }
        let draft = self.draft.clone();
        state.update(cx, |s, cx| {
            s.update_ability_colors(cx, |store| store.set_config(draft));
            s.close_modal(cx);
        });
    }

    /// One option of the surfaced-scheme chooser: a radio circle and its label.
    fn scheme_radio(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let (scheme, label) = SCHEMES[index];
        let checked = self.draft.surfaced_scheme == scheme;
        let focus = self.scheme_focus[index].clone();
        let this = cx.weak_entity();
        div()
            .id(("scheme-radio", index))
            .flex()
            .flex_none()
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let last = SCHEMES.len() - 1;
                let target = match ev.keystroke.key.as_str() {
                    "left" | "up" => Some(if index == 0 { last } else { index - 1 }),
                    "right" | "down" => Some(if index == last { 0 } else { index + 1 }),
                    "space" => Some(index),
                    _ => None,
                };
                if let Some(target) = target {
                    this.set_scheme(target, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                Radio::new(("scheme-radio-button", index))
                    .selected(checked)
                    .focus_handle(focus)
                    .label(label, rgb_hex(theme::TEXT_LABEL), 0.85, 0.35)
                    .on_select(move |window, cx| {
                        this.update(cx, |this, cx| this.set_scheme(index, window, cx))
                            .ok();
                    }),
            )
            .into_any_element()
    }

    /// The surfaced-scheme group: the border starts half-way down the legend, which
    /// is knocked out of it.
    fn scheme_fieldset(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        const LEGEND_HEIGHT: f32 = 15.0;
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .absolute()
                    .top(px(((LEGEND_HEIGHT - 1.0) / 2.0_f32).floor()))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .border_1()
                    .border_color(rgb_hex(theme::BORDER))
                    .rounded(px(theme::RADIUS_MD)),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(13.0))
                    .h(px(LEGEND_HEIGHT))
                    .px(theme::rem(0.35))
                    .bg(rgb_hex(theme::BG_PANEL))
                    .text_size(theme::rem(0.7))
                    .line_height(theme::line_height(0.0, 0.7))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb_hex(theme::TEXT_CAPTION))
                    .child(letter_spaced_upper(
                        window,
                        "Surface on canvas & panel",
                        0.05,
                        0.7,
                        FontWeight::SEMIBOLD,
                    )),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(theme::rem(1.25))
                    .gap_y(theme::rem(0.25))
                    .pt(px(LEGEND_HEIGHT + 8.0))
                    .pb(px(9.0))
                    .px(px(13.0))
                    .child(self.scheme_radio(0, cx))
                    .child(self.scheme_radio(1, cx)),
            )
            .into_any_element()
    }

    fn color_row(&self, key: ColorKey, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.row(key) else {
            return div().into_any_element();
        };
        let name = key.name();
        let value = key.get(&self.draft).and_then(|hex| parse_hex_color(hex));
        let picker = ColorPicker::new(&row.picker)
            .accessibility_label(format!("{} color", capitalize(name)))
            .icon(Icon::empty().w(px(32.0)).h(px(22.0)));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::rem(0.5))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme::rem(0.85))
                    .line_height(theme::line_height(0.0, 0.85))
                    .text_color(rgb_hex(theme::TEXT_LABEL))
                    .child(capitalize(name)),
            )
            .child(swatch(name, value, picker))
            .child(
                delete_glyph((ElementId::from("ability-colors-clear"), name))
                    .disabled(value.is_none())
                    .tooltip("Clear to default")
                    .on_click(cx.listener(move |this, _, window, cx| this.clear(key, window, cx))),
            )
            .into_any_element()
    }

    fn group(
        &self,
        title: &str,
        keys: impl Iterator<Item = ColorKey>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(theme::rem(0.3))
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
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme::rem(0.25))
                    .children(keys.map(|key| self.color_row(key, cx))),
            )
            .into_any_element()
    }
}

/// The 32x22 swatch: a framed colour chip (1px border, 3px radius, 2px inner padding, a
/// 2px-radius chip) or the checkerboard of an unset value, with the invisible kit picker
/// trigger on top.
fn swatch(name: &'static str, value: Option<gpui::Hsla>, picker: ColorPicker) -> AnyElement {
    let face = match value {
        Some(color) => div()
            .size_full()
            .border_1()
            .border_color(rgb_hex(theme::BORDER_FIELD))
            .rounded(px(theme::RADIUS_SM))
            .bg(rgb_hex(theme::BG_APP))
            .p(px(2.0))
            .child(div().size_full().rounded(px(2.0)).bg(color)),
        None => checkerboard(),
    };
    div()
        .id((ElementId::from("ability-colors-swatch"), name))
        .relative()
        .flex_none()
        .w(px(32.0))
        .h(px(22.0))
        .child(face)
        .child(div().absolute().top_0().left_0().child(picker))
        .into_any_element()
}

/// The unset swatch: 4px cells, light on dark, cell (0,0) dark.
fn checkerboard() -> gpui::Div {
    const CELL: f32 = 4.0;
    const COLS: usize = 8;
    const ROWS: usize = 6;
    // The 6th row of cells is cut in half by the 22px height.
    let mut board = div()
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded(px(theme::RADIUS_SM))
        .bg(rgb_hex(theme::BG_BUTTON));
    for row in 0..ROWS {
        for col in 0..COLS {
            if (row + col) % 2 == 0 {
                continue;
            }
            let cell = div()
                .absolute()
                .left(px(col as f32 * CELL))
                .top(px(row as f32 * CELL))
                .size(px(CELL))
                .bg(rgb_hex(theme::BORDER_STRONG));
            // The two light corner cells follow the 3px rounding of the chip.
            let cell = match (row, col) {
                (0, c) if c == COLS - 1 => cell.rounded_tr(px(theme::RADIUS_SM)),
                (r, 0) if r == ROWS - 1 => cell.rounded_bl(px(theme::RADIUS_SM)),
                _ => cell,
            };
            board = board.child(cell);
        }
    }
    board
}

impl Render for AbilityColorsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused_first {
            self.focused_first = true;
            let handle = self.scheme_focus[0].clone();
            window.defer(cx, move |window, cx| window.focus(&handle, cx));
        }

        let dirty = self.draft != *AppState::get(cx).read(cx).ability_colors();
        let close = |cx: &mut gpui::App| AppState::get(cx).update(cx, |s, cx| s.close_modal(cx));
        let weak = cx.weak_entity();
        let dismiss = move |_: &mut Window, cx: &mut gpui::App| {
            let picker_closed = weak
                .update(cx, |this, cx| this.close_open_picker(cx))
                .unwrap_or(false);
            if !picker_closed {
                close(cx);
            }
        };
        let damage = self.group(
            "Damage types",
            DamageType::ALL.iter().map(|t| ColorKey::Damage(*t)),
            window,
            cx,
        );
        let patterns = self.group(
            "Target patterns",
            TargetPattern::ALL.iter().map(|p| ColorKey::Pattern(*p)),
            window,
            cx,
        );

        Modal::new("ability-colors", 440.0)
            .max_height_fraction(0.85)
            .on_close(dismiss)
            .child(modal_header(window, "ability-colors-close", "Ability Colors", move |_, cx| {
                close(cx)
            }))
            .child(self.scheme_fieldset(window, cx))
            .child(
                div()
                    .flex_none()
                    .text_size(theme::rem(0.75))
                    .line_height(theme::line_height(0.0, 0.75))
                    .text_color(rgb_hex(theme::TEXT_MUTED))
                    .child("Applies to the timeline canvas and Boss Abilities panel. The Simple view always shows both."),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(theme::rem(0.85))
                    .child(damage)
                    .child(patterns),
            )
            .child(form_actions(
                [
                    AppButton::new(
                        "ability-colors-cancel",
                        ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                    )
                    .label("Cancel")
                    .on_click(move |_, _, cx| close(cx))
                    .into_any_element(),
                    AppButton::new(
                        "ability-colors-save",
                        ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)),
                    )
                    .label("Save")
                    .disabled(!dirty)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                    .into_any_element(),
                ],
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_clear_touch_only_their_own_key() {
        let mut config = AbilityColorConfig::default();
        ColorKey::Damage(DamageType::Magical).set(&mut config, Some("#aa00ff".into()));
        ColorKey::Pattern(TargetPattern::Stack).set(&mut config, Some("#00ff00".into()));
        assert_eq!(
            ColorKey::Damage(DamageType::Magical)
                .get(&config)
                .map(String::as_str),
            Some("#aa00ff")
        );
        assert!(ColorKey::Damage(DamageType::Physical)
            .get(&config)
            .is_none());
        ColorKey::Damage(DamageType::Magical).set(&mut config, None);
        assert!(config.damage_type_colors.is_empty());
        assert_eq!(config.target_pattern_colors.len(), 1);
    }
}
