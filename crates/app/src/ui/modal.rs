//! The modal shell: the backdrop plus the panel shared by every modal (add-phase,
//! clear-timeline, job-defaults, ability-colors, mit-lane, update-notice, help, share).
//!
//! Geometry:
//!
//! * backdrop: fills the window, `rgba(0,0,0,.6)`, content centred, `2rem` padding,
//!   above the content and below the menu bar (priority 100 vs 200);
//! * panel: `#222`, 1px `#333` border, 8px radius, `1.25rem 1.5rem` padding, column flex
//!   with a `0.85rem` gap (`0.6rem` for the clear-timeline modal), width `min(W, 100%)`
//!   with the per-modal W, optional max height as a fraction of the viewport with
//!   vertical scrolling, no shadow;
//! * title: 1rem bold, `#e0e0e0`, uppercase, `0.04em` letter spacing, with the `×` close
//!   button on the right (drawn by the shell for every modal that has a title and a close
//!   handler);
//! * form actions: right-aligned row, `0.5rem` gap, in the order link (Cancel),
//!   secondary or danger buttons, primary button rightmost.
//!
//! Behaviour: a mouse press on the backdrop itself closes
//! (a press inside the panel never does), Escape always closes, and neither keyboard nor mouse
//! reaches the screen behind: the backdrop occludes the mouse and Tab cycles inside the
//! panel (`focus_trap` of the kit `Root`). The shell sets the key context `"Modal"`;
//! bind global shortcuts with the context `"!Modal"` so they stop while a modal is open.
//! The setup wizard's backdrop does not close: `.closable(false)`.

use std::rc::Rc;

use gpui::{
    deferred, div, prelude::*, px, AnyElement, App, ElementId, IntoElement, KeyDownEvent,
    ParentElement, RenderOnce, SharedString, Window,
};
use gpui_component::{scroll::ScrollableElement as _, FocusTrapElement as _};

use super::{
    buttons::ButtonKind,
    controls::{AppButton, ButtonLook},
    text::letter_spaced_upper,
    theme::{self, rgb_hex},
};

/// Draw priority of the modal backdrop (the menu bar is 200).
pub const MODAL_PRIORITY: usize = 100;

/// How the title of the panel looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TitleStyle {
    /// 1rem, bold, uppercase, `0.04em` letter spacing.
    Caps,
    /// Plain bold text at the given rem size (the home and wizard page titles).
    Plain(f32),
}

/// The title of a modal panel. Use it directly for headers that sit next to a close
/// button.
pub fn modal_title(window: &Window, text: impl AsRef<str>, style: TitleStyle) -> AnyElement {
    let base = div()
        .flex_none()
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb_hex(theme::TEXT))
        .line_height(theme::line_height(0.0, 1.0));
    match style {
        TitleStyle::Caps => base
            .text_size(theme::fs_base())
            .child(letter_spaced_upper(
                window,
                text,
                0.04,
                1.0,
                gpui::FontWeight::BOLD,
            ))
            .into_any_element(),
        TitleStyle::Plain(rem) => base
            .text_size(theme::rem(rem))
            .child(SharedString::from(text.as_ref().to_string()))
            .into_any_element(),
    }
}

/// A modal header: the title on the left, the `×` close
/// button (`ButtonKind::CloseGlyph`) on the right.
pub fn modal_header(
    window: &Window,
    id: impl Into<ElementId>,
    title: impl AsRef<str>,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    header_row(
        id,
        modal_title(window, title, TitleStyle::Caps),
        Rc::new(on_close),
    )
}

fn header_row(id: impl Into<ElementId>, title: AnyElement, on_close: CloseHandler) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .child(title)
        .child(
            AppButton::new(id, ButtonLook::Kind(ButtonKind::CloseGlyph))
                .label("\u{00d7}")
                .on_click(move |_, window, cx| on_close(window, cx)),
        )
        .into_any_element()
}

/// The header of a popover: the title in 0.72rem tracked capitals on the left, the
/// `×` close button (`ButtonKind::CloseGlyph`) on the right.
pub fn popover_header(
    window: &Window,
    id: impl Into<ElementId>,
    title: impl AsRef<str>,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let title = div()
        .flex_none()
        .text_size(theme::rem(0.72))
        .line_height(theme::line_height(0.0, 0.72))
        .text_color(rgb_hex(theme::TEXT_LABEL))
        .child(letter_spaced_upper(
            window,
            title,
            0.04,
            0.72,
            gpui::FontWeight::NORMAL,
        ))
        .into_any_element();
    header_row(id, title, Rc::new(on_close))
}

/// Right-aligned row of form actions with a fixed `0.5rem` gap. Order the children
/// link (Cancel), secondary or danger buttons, primary button rightmost.
pub fn form_actions(children: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .justify_end()
        .items_center()
        .gap(theme::rem(0.5))
        .children(children)
        .into_any_element()
}

/// A caption (`#aaa`, 0.85rem) above a control, 0.25rem gap.
pub fn modal_field(caption: impl Into<SharedString>, control: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(theme::rem(0.25))
        .text_size(theme::rem(0.85))
        .child(
            div()
                .text_color(rgb_hex(theme::TEXT_CAPTION))
                .child(caption.into()),
        )
        .child(control)
        .into_any_element()
}

type CloseHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// The backdrop + panel. Put it as the last child of the screen root (the root must be
/// `relative` and window-sized, `ui::app_root()` is) while the modal is open.
#[derive(IntoElement)]
pub struct Modal {
    id: ElementId,
    width: f32,
    max_height_fraction: Option<f32>,
    gap_rem: f32,
    /// `(horizontal, vertical)` panel padding in rem.
    padding_rem: (f32, f32),
    title: Option<(SharedString, TitleStyle)>,
    children: Vec<AnyElement>,
    on_close: Option<CloseHandler>,
    closable: bool,
    panel_scrolls: bool,
}

impl Modal {
    /// `width` is the panel width in px (capped at the window width).
    pub fn new(id: impl Into<ElementId>, width: f32) -> Self {
        Self {
            id: id.into(),
            width,
            max_height_fraction: None,
            gap_rem: 0.85,
            padding_rem: (1.5, 1.25),
            title: None,
            children: Vec::new(),
            on_close: None,
            closable: true,
            panel_scrolls: true,
        }
    }

    /// The title (uppercase 1rem) with the `×` close button when the modal can close.
    pub fn title(mut self, text: impl Into<SharedString>) -> Self {
        self.title = Some((text.into(), TitleStyle::Caps));
        self
    }

    /// The same as [`Modal::title`]; every modal title is uppercase.
    pub fn title_plain(self, text: impl Into<SharedString>) -> Self {
        self.title(text)
    }

    /// Maximum panel height as a fraction of the viewport, with vertical scrolling
    /// (0.85 for most modals, 0.88 share).
    pub fn max_height_fraction(mut self, fraction: f32) -> Self {
        self.max_height_fraction = Some(fraction);
        self
    }

    /// Maximum panel height as a fraction of the viewport, without scrolling the panel:
    /// the children shrink (zero minimum height) and scroll on their own (mit-lane modal).
    pub fn max_height_fraction_clipped(mut self, fraction: f32) -> Self {
        self.max_height_fraction = Some(fraction);
        self.panel_scrolls = false;
        self
    }

    /// The flex `gap` between the panel's children in rem (0.85 default, 0.6 clear).
    pub fn gap_rem(mut self, gap: f32) -> Self {
        self.gap_rem = gap;
        self
    }

    /// The panel padding in rem, `(horizontal, vertical)`; the shared default is
    /// `1.25rem 1.5rem` (`(1.5, 1.25)`), the setup wizard uses `1.5rem 2rem` (`(2.0, 1.5)`).
    pub fn padding_rem(mut self, x: f32, y: f32) -> Self {
        self.padding_rem = (x, y);
        self
    }

    /// Called for Escape and for a press on the backdrop. The modal does not remove
    /// itself: the screen drops it from its tree.
    pub fn on_close(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(f));
        self
    }

    /// `false` for backdrops that ignore Escape and outside presses (the setup wizard).
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }
}

impl ParentElement for Modal {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Modal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = window
            .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        // Move keyboard focus into the panel when the modal first appears.
        let opened = window.use_keyed_state((self.id.clone(), "opened"), cx, |_, _| false);
        if !*opened.read(cx) {
            opened.update(cx, |v, _| *v = true);
            let focus = handle.clone();
            window.defer(cx, move |window, cx| {
                if !focus.contains_focused(window, cx) {
                    window.focus(&focus, cx);
                }
            });
        }

        let on_close = self.on_close.filter(|_| self.closable);
        let header_close = on_close.clone();
        let close_id = (self.id.clone(), "close");
        let viewport = window.viewport_size();
        let panel = div()
            .id((self.id.clone(), "panel"))
            .flex()
            .flex_col()
            .flex_none()
            .gap(theme::rem(self.gap_rem))
            .w(px(self.width))
            .max_w_full()
            .px(theme::rem(self.padding_rem.0))
            .py(theme::rem(self.padding_rem.1))
            .rounded(px(theme::RADIUS_PANEL))
            .border_1()
            .border_color(rgb_hex(theme::BORDER))
            .bg(rgb_hex(theme::BG_PANEL))
            .text_color(rgb_hex(theme::TEXT))
            .when_some(self.max_height_fraction, |d, fraction| {
                d.max_h(viewport.height * fraction)
            })
            .when_some(self.title, |d, (text, style)| {
                let title = modal_title(window, text, style);
                d.child(match header_close {
                    Some(close) => header_row(close_id, title, close),
                    None => title,
                })
            })
            .children(self.children);
        // Vertical scrolling of the panel.
        let panel: AnyElement = if self.max_height_fraction.is_some() && self.panel_scrolls {
            panel.overflow_y_scrollbar().into_any_element()
        } else {
            panel.into_any_element()
        };
        // The focus-trap wrapper carries the key context and swallows presses so they
        // never reach the backdrop handler.
        let panel = div()
            .id((self.id.clone(), "trap"))
            .track_focus(&handle)
            .key_context("Modal")
            .flex()
            .flex_col()
            .flex_none()
            .max_w_full()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(panel)
            .focus_trap((self.id.clone(), "focus-trap"), &handle);

        let escape = on_close.clone();
        let backdrop_press = on_close;
        deferred(
            div()
                .id((self.id, "backdrop"))
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(theme::rem(2.0))
                .bg(theme::backdrop())
                .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        if let Some(close) = &escape {
                            close(window, cx);
                            cx.stop_propagation();
                        }
                    }
                })
                .on_any_mouse_down(move |_, window, cx| {
                    if let Some(close) = &backdrop_press {
                        close(window, cx);
                    }
                })
                .child(panel),
        )
        .with_priority(MODAL_PRIORITY)
    }
}
