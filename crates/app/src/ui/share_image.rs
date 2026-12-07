//! Rasterising the Simple grid to a PNG (the Simple view's image export).
//!
//! The capture renders the grid in a second, never-shown gpui window (`show: false`, so
//! nothing ever appears on screen), sized to the whole grid regardless of the live scroll
//! position, and reads the frame back with `Window::render_to_image`, enabled through the
//! `test-support` feature of the platform crate in `Cargo.toml`. On Windows that is the
//! DirectX renderer's read-back of the hidden window; on Linux a `show: false` window is an
//! off-screen window drawn by the wgpu headless renderer (the patched `gpui-pre-linux`, see
//! the workspace `Cargo.toml`), so nothing is mapped on the display server either.
//!
//! Pipeline (`capture`): open the hidden window -> draw once so the content reports its
//! natural size -> resize the window to that size -> draw again -> read the frame back ->
//! crop to the content -> encode PNG. The optional title band is part of the rendered
//! content (a `TITLE_BAND_PX` high strip in the page background, the title in bold
//! `TITLE_FONT_PX` text `TITLE_PAD_PX` from the left, vertically centred). Pure helpers
//! (pixel ratio, file names) are `ffxiv_timeline_core::logic::share_image`.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    io::Cursor,
    rc::Rc,
    time::Duration,
};

use gpui::{
    canvas, div, point, prelude::*, px, size, AnyView, AnyWindowHandle, AsyncApp, Bounds,
    ClipboardEntry, ClipboardItem, Context, Entity, FontWeight, IntoElement, Modifiers,
    MouseMoveEvent, Pixels, PlatformInput, Point, Render, Size, Window, WindowKind, WindowOptions,
};
use gpui_component::Root;
use image::{ImageFormat, RgbaImage};

use ffxiv_timeline_core::logic::{
    mit_display::{non_group_mit_ids, tank_buster_type_ids},
    share_image::{
        clamp_pixel_ratio, tile_origins, MAX_CANVAS_PX, TITLE_BAND_PX, TITLE_FONT_PX, TITLE_PAD_PX,
    },
};

use crate::{
    app::state::AppState,
    ui::{
        simple_grid::{
            model::{phase_position_of, DisplayOptions, GridModel, RowFilter},
            StaticGrid,
        },
        theme::{self, rgb_hex},
    },
};

/// Builds the capture window's content view.
pub type ContentBuilder = Box<dyn FnOnce(&mut Window, &mut gpui::App) -> AnyView>;

/// What the capture needs from the export controls.
pub struct CaptureOptions {
    /// `""` (or blank) means no title band.
    pub title: String,
    /// Builds the content to rasterise in the capture window: the Simple grid in its export
    /// form (the editing chrome dropped). It must lay out at its natural size.
    pub content: ContentBuilder,
}

/// The capture window's root view: the optional title band above the content, laid out at
/// natural size and shifted by `offset` (the tile being captured), reporting its size
/// through `measured`.
struct CaptureRoot {
    title: String,
    content: AnyView,
    measured: Rc<Cell<Option<Size<Pixels>>>>,
    /// Logical pixels of the content that are scrolled out of the window's top-left corner.
    offset: Point<Pixels>,
}

impl Render for CaptureRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let measured = self.measured.clone();
        let band = (!self.title.trim().is_empty()).then(|| {
            // Zero width with a full-width minimum: the band spans the grid but never widens it.
            div()
                .flex_none()
                .w_0()
                .min_w_full()
                .h(px(TITLE_BAND_PX as f32))
                .overflow_hidden()
                .flex()
                .items_center()
                .pl(px(TITLE_PAD_PX as f32))
                // Centres the em box rather than the line box: the em box sits 2.5px above
                // the centre of the line box, hence the 5px bottom padding.
                .pb(px(5.))
                .text_size(px(TITLE_FONT_PX as f32))
                .line_height(theme::line_height(0.0, TITLE_FONT_PX as f32 / theme::REM))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb_hex(theme::TEXT))
                .whitespace_nowrap()
                .child(self.title.clone())
        });
        div()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_start()
            .bg(rgb_hex(theme::BG_APP))
            .text_color(rgb_hex(theme::TEXT))
            .font_family(theme::FONT_FAMILY)
            .text_size(theme::fs_base())
            .child(
                div()
                    .relative()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .ml(-self.offset.x)
                    .mt(-self.offset.y)
                    .children(band)
                    .child(self.content.clone())
                    .child(
                        canvas(
                            move |bounds, _, _| measured.set(Some(bounds.size)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    ),
            )
    }
}

/// The window is a viewport of this many device pixels per side and the grid is captured
/// tile by tile: a window cannot be larger than the desktop (Windows clamps it), the grid
/// can be.
const TILE: f32 = 1000.;

/// One frame at 60 Hz: the pause that lets the UI repaint between heavy steps.
const FRAME: Duration = Duration::from_millis(16);

/// How long to wait for the OS to apply a window resize before giving up.
const RESIZE_TIMEOUT: Duration = Duration::from_secs(3);

/// Rasterise the Simple grid. Runs on the foreground executor (`cx.spawn`); the window is
/// always closed again, also on failure.
pub async fn capture(options: CaptureOptions, cx: &mut AsyncApp) -> Result<RgbaImage, String> {
    // Let the caller's "Capturing…" status paint before the main thread gets busy.
    cx.background_executor().timer(FRAME).await;
    let measured: Rc<Cell<Option<Size<Pixels>>>> = Rc::default();
    let root: Rc<RefCell<Option<Entity<CaptureRoot>>>> = Rc::default();
    let CaptureOptions { title, content } = options;
    let window_options = WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)),
            size(px(TILE), px(TILE)),
        ))),
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        is_resizable: false,
        is_movable: false,
        is_minimizable: false,
        ..Default::default()
    };
    let handle = cx.update(|cx| {
        let (measured, root) = (measured.clone(), root.clone());
        cx.open_window(window_options, move |window, cx| {
            let content = content(window, cx);
            let view = cx.new(|_| CaptureRoot {
                title,
                content,
                measured,
                offset: Point::default(),
            });
            *root.borrow_mut() = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })
    });
    let handle = handle.map_err(|e| format!("could not open the capture window: {e}"))?;
    let any = handle.into();
    park_pointer(any, cx);

    let built = root.borrow().clone();
    let result = match built {
        Some(root) => render(any, &root, &measured, cx).await,
        None => Err("the capture window has no content".into()),
    };
    cx.update(|cx| {
        cx.update_window(any, |_, window, _| window.remove_window())
            .ok();
    });
    result
}

/// A window takes the real cursor's position whenever its bounds change, which would paint a
/// hover tint on the row under it; park the pointer far outside the window instead.
fn park_pointer(any: AnyWindowHandle, cx: &mut AsyncApp) {
    cx.update(|cx| {
        cx.update_window(any, |_, window, cx| {
            let away = point(px(-1.0e6), px(-1.0e6));
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: away,
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
        })
        .ok();
    });
}

/// Draw the window once now (the platform only requests frames for visible windows).
fn draw(any: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(Size<Pixels>, f32), String> {
    cx.update(|cx| {
        cx.update_window(any, |_, window, cx| {
            let needed = window.draw(cx);
            needed.clear(cx);
            (window.viewport_size(), window.scale_factor())
        })
    })
    .map_err(|e| format!("capture window gone: {e}"))
}

fn same_size(a: Size<Pixels>, b: Size<Pixels>) -> bool {
    (f32::from(a.width) - f32::from(b.width)).abs() < 1.0
        && (f32::from(a.height) - f32::from(b.height)).abs() < 1.0
}

async fn render(
    any: AnyWindowHandle,
    root: &Entity<CaptureRoot>,
    measured: &Rc<Cell<Option<Size<Pixels>>>>,
    cx: &mut AsyncApp,
) -> Result<RgbaImage, String> {
    // Pass 1: the content reports its natural size (in logical pixels).
    let (mut viewport, platform_scale) = draw(any, cx)?;
    let content = measured.get().ok_or("the capture window never laid out")?;
    // Pixel ratio 2 for crisp text and icons, stepped down so neither dimension exceeds the
    // canvas ceiling (`clamp_pixel_ratio`).
    let ratio = clamp_pixel_ratio(
        f64::from(f32::from(content.width)),
        f64::from(f32::from(content.height)),
        MAX_CANVAS_PX,
    ) as f32;
    if f64::from(f32::from(content.width).max(f32::from(content.height)) * ratio) > MAX_CANVAS_PX {
        return Err("the grid is too large to capture".into());
    }

    // The viewport is one tile of `TILE` device pixels, or the whole content when that is
    // smaller. The platform window is sized in the display's logical pixels.
    let tile_w = (f32::from(content.width) * ratio).ceil().min(TILE);
    let tile_h = (f32::from(content.height) * ratio).ceil().min(TILE);
    let tile = size(px(tile_w / platform_scale), px(tile_h / platform_scale));
    if !same_size(viewport, tile) {
        cx.update(|cx| {
            cx.update_window(any, |_, window, cx| {
                window.resize(tile);
                // The Linux off-screen window resizes at once but has no event loop to
                // report it, so the new size is taken over here.
                if cfg!(target_os = "linux") {
                    window.bounds_changed(cx);
                }
            })
            .ok();
        });
        let start = std::time::Instant::now();
        while !same_size(viewport, tile) {
            if start.elapsed() > RESIZE_TIMEOUT {
                return Err("the capture window could not be resized".into());
            }
            cx.background_executor()
                .timer(Duration::from_millis(15))
                .await;
            viewport = draw(any, cx)?.0;
        }
    }

    // Render at the pixel ratio whatever the display's scale is: the scene is rasterised at
    // `ratio` device pixels per logical pixel into the platform window's render target.
    cx.update(|cx| {
        cx.update_window(any, |_, window, _| window.set_scale_factor(ratio))
            .ok();
    });
    park_pointer(any, cx);
    draw(any, cx)?;
    let content = measured.get().ok_or("the capture window never laid out")?;
    let device_w = (f32::from(content.width) * ratio).ceil().max(1.0) as u32;
    let device_h = (f32::from(content.height) * ratio).ceil().max(1.0) as u32;
    if f64::from(device_w.max(device_h)) > MAX_CANVAS_PX {
        return Err("the grid is too large to capture".into());
    }

    // Tile by tile: shift the content, draw, read the frame back, paste the visible part.
    let (step_x, step_y) = (tile_w as u32, tile_h as u32);
    let mut out = RgbaImage::new(device_w, device_h);
    for y in tile_origins(device_h, step_y) {
        for x in tile_origins(device_w, step_x) {
            let at = point(px(x as f32 / ratio), px(y as f32 / ratio));
            cx.update(|cx| {
                root.update(cx, |root, cx| {
                    root.offset = at;
                    cx.notify();
                })
            });
            park_pointer(any, cx);
            let frame = cx
                .update(|cx| {
                    cx.update_window(any, |_, window, cx| {
                        // The platform resets the scale factor to the display's whenever
                        // the window reports a bounds change (e.g. while the live window is
                        // being resized), so it is set again for every tile, in the same
                        // step as the draw, where no platform event can intervene.
                        window.set_scale_factor(ratio);
                        let needed = window.draw(cx);
                        needed.clear(cx);
                        window.render_to_image()
                    })
                })
                .map_err(|e| format!("capture window gone: {e}"))?
                .map_err(|e| format!("render failed: {e}"))?;
            if (frame.width(), frame.height()) != (step_x, step_y) {
                return Err("the capture window changed size during the capture".into());
            }
            let w = frame.width().min(device_w - x);
            let h = frame.height().min(device_h - y);
            let part = image::imageops::crop_imm(&frame, 0, 0, w, h).to_image();
            image::imageops::replace(&mut out, &part, i64::from(x), i64::from(y));
            cx.background_executor()
                .timer(Duration::from_millis(1))
                .await;
        }
    }

    Ok(out)
}

/// PNG bytes of a captured image, encoded on a background thread (a large grid takes a
/// moment to compress).
pub async fn encode_png(image: RgbaImage, cx: &AsyncApp) -> Result<Vec<u8>, String> {
    cx.background_executor()
        .spawn(async move {
            let mut png = Vec::new();
            image
                .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
                .map(|()| png)
                .map_err(|e| format!("PNG encoding failed: {e}"))
        })
        .await
}

/// Writes `item` to the clipboard. Development aid for off-screen
/// verification (like the scripted dialogs): with `FFXIV_TIMELINE_CLIPBOARD_DIR` set the item
/// is written to `clipboard.txt` / `clipboard.png` in that folder instead of the real
/// clipboard, which holds the user's own data. Off-screen runs default to the data dir.
pub fn write_clipboard(cx: &mut gpui::App, item: ClipboardItem) {
    let dir = std::env::var_os("FFXIV_TIMELINE_CLIPBOARD_DIR")
        .or_else(|| {
            super::offscreen()
                .then(|| std::env::var_os("FFXIV_TIMELINE_DATA_DIR"))
                .flatten()
        })
        .map(std::path::PathBuf::from);
    let Some(dir) = dir else {
        cx.write_to_clipboard(item);
        return;
    };
    for entry in item.entries() {
        let (name, bytes) = match entry {
            ClipboardEntry::String(text) => ("clipboard.txt", text.text().as_bytes().to_vec()),
            ClipboardEntry::Image(image) => ("clipboard.png", image.bytes().to_vec()),
            _ => continue,
        };
        if let Err(e) =
            std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(name), bytes))
        {
            eprintln!("clipboard stand-in write failed: {e}");
        }
    }
}

/// The content the capture window renders: the Simple grid in its export form (`StaticGrid`:
/// no toolbar, add overlays, placement slots, filler column or selection), built from the
/// same view settings the live grid uses, so the image shows what the Simple view shows.
pub fn grid_content() -> ContentBuilder {
    Box::new(move |_, cx| {
        let state = AppState::get(cx).read(cx);
        let timeline = state.timeline();
        let view = state.view().clone();
        let colors = state.ability_colors().clone();
        let evaluation = state.evaluation();
        let display = DisplayOptions {
            column_width: view.column_width.column_width as f32,
            icon_size: view.simple_icon_size.icon_size as f32,
            show_coverage_markers: view.coverage_markers.show_coverage_markers,
            columns: view.simple_columns.clone(),
            row_toggles: false,
        };
        let Some(timeline) = timeline else {
            return cx.new(|_| gpui::Empty).into();
        };
        let hidden_type_ids = if view.hide_tank_busters {
            tank_buster_type_ids(&timeline.boss_ability_types)
        } else {
            HashSet::new()
        };
        let hidden_mit_ids = if view.group_mitigation_only {
            non_group_mit_ids(&timeline.roster, &timeline.mitigation_instances)
        } else {
            HashSet::new()
        };
        let model = GridModel::build_filtered(
            &timeline,
            &view.lanes.hidden_slot_ids,
            display.show_coverage_markers,
            None,
            &colors,
            state.app_settings().alias_display,
            Some(&evaluation),
            view.show_lead_time
                .then_some(state.app_settings().lead_time_threshold_sec),
            Some(RowFilter {
                phase_position: phase_position_of(&timeline.phases, view.phase_focus.as_deref()),
                hidden_type_ids: &hidden_type_ids,
                hidden_mit_ids: &hidden_mit_ids,
                all_hits: view.simple_all_hits,
                expansion: &view.series_expansion,
            }),
        );
        cx.new(|_| StaticGrid::new(model, display)).into()
    })
}
