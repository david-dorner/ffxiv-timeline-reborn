//! UI foundation: theme, icons, kit wrappers and the widget gallery.

pub mod anim;
pub mod buttons;
pub mod canvas;
pub mod checkbox;
pub mod controls;
pub mod drag;
pub mod export_menu;
pub mod fields;
pub mod focus;
pub mod gallery;
pub mod icons;
pub mod menubar;
pub mod modal;
pub mod modals;
pub mod notice;
pub mod panels;
pub mod perf;
pub mod popover_fit;
pub mod scrollbar;
pub mod share_image;
pub mod shared;
pub mod simple_grid;
pub mod slider;
pub mod snap;
pub mod text;
pub mod theme;
pub mod toggle;
pub mod validation;

use gpui::{
    div, prelude::*, px, relative, size, App, Bounds, Div, Point, Size, TitlebarOptions,
    WindowBounds, WindowKind, WindowOptions,
};

/// Development switch: with `FFXIV_TIMELINE_OFFSCREEN=1` every window is created
/// hidden (`show: false`), unfocused and as a tool window (no taskbar entry). The
/// gpui Windows backend ignores bounds outside every monitor (it falls back to
/// the default on-screen bounds), so the window cannot be positioned off-screen
/// from here; an external driver moves the still-hidden window to
/// x = -20000 and then shows it without activation, so it never appears on the
/// real desktop and never takes focus.
pub fn offscreen() -> bool {
    std::env::var("FFXIV_TIMELINE_OFFSCREEN").is_ok_and(|v| v == "1")
}

/// Options for every top-level window of the app. Use this instead of building
/// `WindowOptions` by hand so the off-screen switch applies everywhere.
pub fn window_options(cx: &App, width: f32, height: f32, min: Size<gpui::Pixels>) -> WindowOptions {
    let window_size = size(px(width), px(height));
    let titlebar = Some(TitlebarOptions {
        title: Some("FFXIV Timeline Reborn".into()),
        ..Default::default()
    });
    if offscreen() {
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Point::default(),
                window_size,
            ))),
            titlebar,
            focus: false,
            // On Linux a hidden window is the input-less capture surface of the image export,
            // so the switch only hides windows where an external driver can show them again.
            show: cfg!(target_os = "linux"),
            kind: WindowKind::PopUp,
            window_min_size: Some(min),
            ..Default::default()
        }
    } else {
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                window_size,
                cx,
            ))),
            titlebar,
            window_min_size: Some(min),
            app_id: linux_app_id(),
            icon: linux_window_icon(),
            ..Default::default()
        }
    }
}

/// The desktop-file id Linux window managers match the window against.
fn linux_app_id() -> Option<String> {
    cfg!(target_os = "linux").then(|| "io.github.david_dorner.FFXIVTimelineReborn".to_string())
}

/// The window icon (only X11 reads it; Wayland takes the icon from the desktop file).
fn linux_window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    const PNG: &[u8] = include_bytes!(
        "../../../../installer/linux/icons/hicolor/128x128/apps/io.github.david_dorner.FFXIVTimelineReborn.png"
    );
    image::load_from_memory(PNG)
        .ok()
        .map(|img| std::sync::Arc::new(img.to_rgba8()))
}

/// One-time setup for every app window: kit globals (`gpui_component::init`),
/// the app theme, and "no kit motion" (the UI animates neither dialogs
/// nor popovers nor scrollbars; our own timed transitions opt back in with
/// `ReducedMotion::Continue`).
pub fn init(cx: &mut App) {
    gpui_component::init(cx);
    fields::bind_input_keys(cx);
    theme::install(cx);
    gpui_base::set_reduce_motion_preference(gpui_base::ReduceMotionPreference::Reduce, cx);
}

/// The root element of every screen: window-sized and `relative` (modals and the menu
/// bar position against it), `#1a1a1a` background, `#e0e0e0` text, the page font at
/// 1rem and the normal line height of Segoe UI (GPUI's default of 1.618 would make every
/// text line 20% taller).
pub fn app_root() -> Div {
    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme::rgb_hex(theme::BG_APP))
        .text_color(theme::rgb_hex(theme::TEXT))
        .font_family(theme::FONT_FAMILY)
        .text_size(theme::fs_base())
        .line_height(relative(theme::LINE_NORMAL))
}
