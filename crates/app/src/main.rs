// No console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod assets;
mod ui;

use gpui::{px, size, App, AppContext as _};

/// `--gallery` opens the foundation widget gallery instead of the app (development aid).
fn gallery_requested() -> bool {
    std::env::args().skip(1).any(|a| a == "--gallery")
}

/// A release build has no console, so a start-up failure is shown in a message box
/// (and printed for debug builds).
fn report_startup_failure(message: &str) {
    eprintln!("{message}");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("FFXIV Timeline Reborn")
        .set_description(message)
        .show();
}

fn main() {
    let gallery = gallery_requested();
    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            ui::perf::stage("run");
            #[cfg(not(target_os = "windows"))]
            assets::register_fonts(cx);
            app::locale::install_system_locale();
            ui::init(cx);
            ui::perf::stage("ui-init");
            if !gallery {
                app::state::AppState::init(cx);
                app::update_check::start(cx);
                app::dialogs::watch_backend(cx);
            }
            // Initial window size 1400x900, minimum 1000x700.
            let options = ui::window_options(cx, 1400., 900., size(px(1000.), px(700.)));
            ui::perf::stage("state-init");
            let opened = cx.open_window(options, |window, cx| {
                let view: gpui::AnyView = if gallery {
                    cx.new(|cx| ui::gallery::Gallery::new(window, cx)).into()
                } else {
                    cx.new(|cx| app::root::AppRoot::new(window, cx)).into()
                };
                cx.new(|cx| gpui_component::Root::new(view, window, cx))
            });
            ui::perf::stage("window-opened");
            if let Err(err) = opened {
                report_startup_failure(&format!("The window could not be created: {err:#}"));
                cx.quit();
                return;
            }
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            if !ui::offscreen() {
                cx.activate(true);
            }
        });
}
