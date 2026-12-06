//! The non-blocking notice that sits over the editor's lower right corner: a short
//! heading line, optional detail lines under it, and a close button. It does not take
//! focus or block the editor; it stays until it is closed or the document changes.
//!
//! Panel: the popover fill, 1px strong border, 4px radius, `0.7rem 0.9rem` padding, the
//! menu panel's drop shadow; 360px wide, `1rem` from the window edges, drawn above the
//! editor and below the modals.

use gpui::{
    deferred, div, point, prelude::*, px, App, BoxShadow, FontWeight, IntoElement, SharedString,
    Window,
};

use super::{
    buttons::ButtonKind,
    controls::{AppButton, ButtonLook},
    modal::MODAL_PRIORITY,
    theme::{self, rgb_hex},
};

/// Width of the panel.
const NOTICE_WIDTH_PX: f32 = 360.0;

/// The notice: `lines[0]` is the heading, the rest are detail lines. Put it among the
/// last children of the window root (it is positioned against the root).
pub fn notice(
    id: &'static str,
    lines: &[String],
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let mut lines = lines.iter();
    let heading = lines.next().cloned().unwrap_or_default();
    let details: Vec<SharedString> = lines.map(|l| SharedString::from(l.clone())).collect();
    let panel = div()
        .id(id)
        .occlude()
        .absolute()
        .bottom(theme::rem(1.0))
        .right(theme::rem(1.0))
        .w(px(NOTICE_WIDTH_PX))
        .flex()
        .flex_col()
        .gap(theme::rem(0.35))
        .px(theme::rem(0.9))
        .py(theme::rem(0.7))
        .rounded(px(theme::RADIUS_MD))
        .bg(rgb_hex(theme::BG_POPOVER))
        .border_1()
        .border_color(rgb_hex(theme::BORDER_STRONG))
        .shadow(vec![BoxShadow {
            color: theme::shadow_a(0.4),
            offset: point(px(0.), px(4.)),
            blur_radius: px(10.),
            spread_radius: px(0.),
            inset: false,
        }])
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(theme::rem(0.5))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb_hex(theme::TEXT))
                        .text_size(theme::rem(0.85))
                        .line_height(theme::line_height(1.3, 0.85))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(heading),
                )
                .child(
                    AppButton::new(
                        SharedString::from(format!("{id}-close")),
                        ButtonLook::Kind(ButtonKind::CloseGlyph),
                    )
                    .label("\u{00d7}")
                    .tooltip("Close")
                    .on_click(move |_, window, cx| on_close(window, cx)),
                ),
        )
        .children(details.into_iter().map(|line| {
            div()
                .text_color(rgb_hex(theme::TEXT_MUTED))
                .text_size(theme::rem(0.78))
                .line_height(theme::line_height(1.35, 0.78))
                .child(line)
        }));
    deferred(panel).with_priority(MODAL_PRIORITY - 1)
}
