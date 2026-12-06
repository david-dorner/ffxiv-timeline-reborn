//! Text effects GPUI 0.3.15 has no style property for.
//!
//! `TextStyle` (gpui-pre 0.3.15 `style.rs`) carries colour, font, size, line height,
//! weight, slant, background, underline, strikethrough, white-space, overflow,
//! alignment and line clamp. There is no letter-spacing / tracking field and no
//! text-shadow field anywhere in the text system (`text_system/*`, `elements/text.rs`,
//! the platform shapers), so both effects are emulated with layout:
//!
//! * [`letter_spaced`]: the line is shaped once with the real font (kerning kept), then
//!   every character is placed at its shaped x position plus `index * spacing`.
//!   Single line only (no wrapping); use it for the short uppercase captions
//!   (`0.04em` spacing).
//! * [`text_shadow`]: the same text painted again underneath, offset; a blur radius
//!   is approximated with four faint offset copies.

use gpui::{
    div, prelude::*, px, Div, Font, FontFeatures, FontStyle, FontWeight, Hsla, Pixels,
    SharedString, TextRun, Window,
};

use super::theme;

/// Width of `text` shaped in `family` at `weight` and `font_size`.
pub fn shaped_width(
    window: &Window,
    text: &str,
    family: &'static str,
    weight: FontWeight,
    font_size: Pixels,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let run = TextRun {
        len: text.len(),
        font: Font {
            family: family.into(),
            features: FontFeatures::default(),
            fallbacks: None,
            weight,
            style: FontStyle::Normal,
        },
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(
        window
            .text_system()
            .shape_line(
                SharedString::from(text.to_string()),
                font_size,
                &[run],
                None,
            )
            .width(),
    )
}

/// One line of text with `em` ems of extra space after each character, in the page font
/// at `font_rem` rem and the given weight (it must match what the surrounding element
/// paints, so the shaped advances agree). Colour goes on the parent or on the returned `Div`.
///
/// Empty input yields an empty row; any Unicode scalar value is allowed (each `char`
/// is placed separately, so combining sequences are spaced individually; fine for the
/// ASCII captions this exists for).
pub fn letter_spaced(
    window: &Window,
    text: impl AsRef<str>,
    em: f32,
    font_rem: f32,
    weight: FontWeight,
) -> Div {
    let text = text.as_ref();
    let spacing = em * font_rem * theme::REM;
    let run = TextRun {
        len: text.len(),
        font: Font {
            family: theme::FONT_FAMILY.into(),
            features: FontFeatures::default(),
            fallbacks: None,
            weight,
            style: FontStyle::Normal,
        },
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(
        SharedString::from(text.to_string()),
        theme::rem(font_rem),
        &[run],
        None,
    );
    let count = text.chars().count();
    let total = f32::from(shaped.width()) + spacing * count as f32;
    let mut root = div()
        .relative()
        .flex_none()
        .w(px(total))
        .whitespace_nowrap();
    for (i, (byte, ch)) in text.char_indices().enumerate() {
        let x = f32::from(shaped.x_for_index(byte)) + spacing * i as f32;
        root = root.child(
            div()
                .absolute()
                .top_0()
                .left(px(x))
                .child(SharedString::from(ch.to_string())),
        );
    }
    // An invisible in-flow copy gives the row its line height.
    root.child(
        div()
            .invisible()
            .whitespace_nowrap()
            .child(SharedString::from(text.to_string())),
    )
}

/// `letter_spaced` of the upper-cased text.
pub fn letter_spaced_upper(
    window: &Window,
    text: impl AsRef<str>,
    em: f32,
    font_rem: f32,
    weight: FontWeight,
) -> Div {
    letter_spaced(window, text.as_ref().to_uppercase(), em, font_rem, weight)
}

/// Single-line text with a shadow offset by `dx` / `dy` px, blurred by `blur` px, in `color`.
///
/// The returned element is as wide/high as the text alone (the shadow does not take
/// part in layout). `blur` 0 draws one copy; `blur` > 0 draws four copies
/// at +-blur/2 px with half the alpha each (a coarse approximation of a Gaussian
/// blur, good for 1-3px halos).
pub fn text_shadow(text: impl Into<SharedString>, dx: f32, dy: f32, blur: f32, color: Hsla) -> Div {
    let text: SharedString = text.into();
    let copy = |x: f32, y: f32, c: Hsla| {
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .whitespace_nowrap()
            .text_color(c)
            .child(text.clone())
    };
    let mut root = div().relative().flex_none().whitespace_nowrap();
    if blur > 0.0 {
        let r = blur / 2.0;
        let faint = color.opacity(color.a * 0.5);
        root = root
            .child(copy(dx + r, dy, faint))
            .child(copy(dx - r, dy, faint))
            .child(copy(dx, dy + r, faint))
            .child(copy(dx, dy - r, faint));
    } else {
        root = root.child(copy(dx, dy, color));
    }
    // The real text is in flow and paints on top.
    root.child(div().whitespace_nowrap().child(text))
}
