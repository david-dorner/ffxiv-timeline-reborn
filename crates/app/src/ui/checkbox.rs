//! A dark-theme checkbox: a 13x13 box with 2px corners; unchecked `#3b3b3b` fill and
//! `#858585` 1px border; checked `#99c8ff` fill and border with a `#3b3b3b` tick;
//! disabled unchecked border `#626262`, disabled checked `#757575` fill; margin
//! `3px 3px 3px 4px`; keyboard focus ring: a 3px `#101010` band one pixel off the
//! box. Hover colours are estimates.

use std::rc::Rc;

use gpui::{
    div, prelude::*, px, svg, AnyElement, App, ClickEvent, ElementId, Hsla, IntoElement,
    ParentElement, RenderOnce, SharedString, Window,
};

use super::{
    focus::control_focus_ring,
    icons::IconName,
    theme::{self, rgb_hex},
};

const FILL: theme::Token = theme::RADIO_FILL;
const BORDER: theme::Token = theme::RADIO_BORDER;
const BORDER_HOVER: theme::Token = theme::RADIO_BORDER_HOVER;
const ACCENT: theme::Token = theme::RADIO_CHECKED;
const ACCENT_HOVER: theme::Token = theme::RADIO_CHECKED_HOVER;
const DISABLED_BORDER: theme::Token = theme::CHECK_DISABLED_BORDER;
const DISABLED_ACCENT: theme::Token = theme::CHECK_DISABLED_FILL;

type Change = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type SelectHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A checkbox, optionally followed by a clickable label (a row with a configurable
/// gap, e.g. `0.4rem` in the Share options).
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    checked: bool,
    disabled: bool,
    label: Option<SharedString>,
    label_color: Hsla,
    label_rem: f32,
    gap_rem: f32,
    margin: bool,
    on_change: Option<Change>,
    extra: Option<AnyElement>,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            checked: false,
            disabled: false,
            label: None,
            label_color: rgb_hex(theme::TEXT),
            label_rem: 1.0,
            gap_rem: 0.0,
            margin: true,
            on_change: None,
            extra: None,
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// A clickable label after the box. `colour`, `rem` and `gap_rem` are the label's
    /// text colour, font size and the gap to the box (Share options: `#ccc`,
    /// 0.85rem, 0.4rem).
    pub fn label(
        mut self,
        text: impl Into<SharedString>,
        colour: Hsla,
        rem: f32,
        gap_rem: f32,
    ) -> Self {
        self.label = Some(text.into());
        self.label_color = colour;
        self.label_rem = rem;
        self.gap_rem = gap_rem;
        self
    }

    /// Called with the new state when clicked (Space/Enter on focus too).
    pub fn on_change(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let (checked, disabled) = (self.checked, self.disabled);
        let (fill, border) = match (checked, disabled) {
            (true, false) => (ACCENT, ACCENT),
            (true, true) => (DISABLED_ACCENT, DISABLED_ACCENT),
            (false, false) => (FILL, BORDER),
            (false, true) => (FILL, DISABLED_BORDER),
        };
        let hover_border = if checked { ACCENT_HOVER } else { BORDER_HOVER };
        let focused_visible = focus.is_focused(window) && window.last_input_was_keyboard();

        let box_el = div()
            .id((self.id.clone(), "box"))
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(13.))
            .rounded(px(2.))
            .border_1()
            .border_color(rgb_hex(border))
            .bg(rgb_hex(fill))
            .when(!disabled, |d| {
                d.hover(move |s| {
                    let s = s.border_color(rgb_hex(hover_border));
                    if checked {
                        s.bg(rgb_hex(hover_border))
                    } else {
                        s
                    }
                })
            })
            .when(checked, |d| {
                d.child(
                    svg()
                        .path(IconName::Checkmark.path())
                        .absolute()
                        .top(px(-1.))
                        .left(px(-1.))
                        .size(px(13.))
                        .text_color(rgb_hex(FILL)),
                )
            })
            .when(focused_visible && !disabled, |d| {
                d.child(control_focus_ring(2.0))
            });

        let on_change = self.on_change;
        let mut row = div()
            .id(self.id)
            .track_focus(&focus.clone().tab_stop(!disabled))
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::rem(self.gap_rem))
            .when(!disabled, |d| d.cursor_pointer())
            .child(
                div()
                    .flex_none()
                    .when(self.margin, |d| {
                        d.mt(px(3.)).mb(px(3.)).mr(px(3.)).ml(px(4.))
                    })
                    .child(box_el),
            )
            .when_some(self.label, |d, text| {
                d.child(
                    div()
                        .text_size(theme::rem(self.label_rem))
                        .text_color(self.label_color)
                        .line_height(theme::line_height(0.0, self.label_rem))
                        .child(text),
                )
            })
            .children(self.extra);
        if !disabled {
            if let Some(f) = on_change {
                row = row.on_click(move |_: &ClickEvent, window, cx| f(!checked, window, cx));
            }
        }
        row
    }
}

/// A radio button with the box metrics, margins, focus ring and label of [`Checkbox`]:
/// a 13px circle, a 7px dot when selected. The owner keeps the group state and moves the
/// selection in `on_select`; clicking (or Space / Enter on focus) a radio calls it.
#[derive(IntoElement)]
pub struct Radio {
    id: ElementId,
    selected: bool,
    disabled: bool,
    label: Option<SharedString>,
    label_color: Hsla,
    label_rem: f32,
    gap_rem: f32,
    focus: Option<gpui::FocusHandle>,
    on_select: Option<SelectHandler>,
}

impl Radio {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            selected: false,
            disabled: false,
            label: None,
            label_color: rgb_hex(theme::TEXT),
            label_rem: 1.0,
            gap_rem: 0.0,
            focus: None,
            on_select: None,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// A clickable label after the circle; same arguments as [`Checkbox::label`].
    pub fn label(
        mut self,
        text: impl Into<SharedString>,
        colour: Hsla,
        rem: f32,
        gap_rem: f32,
    ) -> Self {
        self.label = Some(text.into());
        self.label_color = colour;
        self.label_rem = rem;
        self.gap_rem = gap_rem;
        self
    }

    /// Use this focus handle instead of the internal one, so the owner can move focus
    /// between the radios of a group with the arrow keys.
    pub fn focus_handle(mut self, handle: gpui::FocusHandle) -> Self {
        self.focus = Some(handle);
        self
    }

    pub fn on_select(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Radio {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = match self.focus {
            Some(handle) => handle,
            None => window
                .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone(),
        };
        let (selected, disabled) = (self.selected, self.disabled);
        let (fill, border) = match (selected, disabled) {
            (true, false) => (FILL, ACCENT),
            (true, true) => (FILL, DISABLED_ACCENT),
            (false, false) => (FILL, BORDER),
            (false, true) => (FILL, DISABLED_BORDER),
        };
        let dot = if disabled { DISABLED_ACCENT } else { ACCENT };
        let hover_border = if selected { ACCENT_HOVER } else { BORDER_HOVER };
        let focused_visible = focus.is_focused(window) && window.last_input_was_keyboard();
        let group = SharedString::from(format!("radio-{}", self.id));

        let circle = div()
            .relative()
            .flex_none()
            .size(px(13.))
            .rounded_full()
            .border_1()
            .border_color(rgb_hex(border))
            .bg(rgb_hex(fill))
            .when(!disabled, |d| {
                d.group_hover(group.clone(), move |s| {
                    s.border_color(rgb_hex(hover_border))
                })
            })
            .when(selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .left(px(2.))
                        .size(px(7.))
                        .rounded_full()
                        .bg(rgb_hex(dot))
                        .when(!disabled, |d| {
                            d.group_hover(group.clone(), |s| s.bg(rgb_hex(ACCENT_HOVER)))
                        }),
                )
            })
            .when(focused_visible && !disabled, |d| {
                d.child(control_focus_ring(6.5))
            });

        let on_select = self.on_select;
        let mut row = div()
            .id(self.id)
            .group(group)
            .track_focus(&focus.tab_stop(!disabled && selected))
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::rem(self.gap_rem))
            .when(!disabled, |d| d.cursor_pointer())
            .child(
                div()
                    .flex_none()
                    .mt(px(3.))
                    .mb(px(3.))
                    .mr(px(3.))
                    .ml(px(4.))
                    .child(circle),
            )
            .when_some(self.label, |d, text| {
                d.child(
                    div()
                        .text_size(theme::rem(self.label_rem))
                        .text_color(self.label_color)
                        .line_height(theme::line_height(0.0, self.label_rem))
                        .child(text),
                )
            });
        if !disabled {
            if let Some(f) = on_select {
                row = row.on_click(move |_: &ClickEvent, window, cx| f(window, cx));
            }
        }
        row
    }
}
