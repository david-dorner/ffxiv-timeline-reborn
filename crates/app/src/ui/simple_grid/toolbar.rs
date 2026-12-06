//! The Simple grid's toolbar value readout beside the shared slider.

use gpui::{div, prelude::*, IntoElement};

use crate::ui::theme::{self, rem, rgb_hex};

/// The slider's value readout: `0.72rem`, at least 3rem wide, centred.
pub fn readout(text: String) -> impl IntoElement {
    div()
        .flex_none()
        .min_w(rem(2.6))
        .text_center()
        .text_size(theme::fs_xs())
        .line_height(theme::line_height(0.0, 0.72))
        .text_color(rgb_hex(theme::TEXT_CAPTION))
        .child(text)
}
