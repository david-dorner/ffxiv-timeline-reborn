//! The built-in file dialog, shown when the system has no usable file chooser (Linux
//! without a desktop portal or zenity).
//!
//! A plain folder browser: an editable path, an Up button, the subfolders and the files
//! the dialog accepts, and for saving a file-name field. It answers through a oneshot
//! channel, `None` for a cancel just like a cancelled system dialog; dropping the modal
//! cancels it too.

use std::{
    cmp::Ordering,
    path::{Component, Path, PathBuf},
};

use futures::channel::oneshot;
use gpui::{
    div, prelude::*, px, ClickEvent, Context, Entity, EventEmitter, Focusable as _, IntoElement,
    KeyDownEvent, Render, ScrollHandle, SharedString, Subscription, Window,
};
use gpui_component::input::{InputEvent, InputState};

use super::form_input::{input_state, plain_input, ADD_PHASE_INPUT};
use crate::ui::{
    buttons::{ButtonKind, ButtonSize},
    controls::{AppButton, ButtonLook},
    modal::{form_actions, modal_field, Modal},
    scrollbar::classic_scrollbars,
    theme::{self, rgb_hex},
};

/// What the dialog asks for.
#[derive(Clone, Debug)]
pub struct FileSpec {
    pub save: bool,
    pub title: String,
    /// The suggested file name (save only).
    pub file_name: String,
    /// The accepted extensions without dots; the first one is appended when saving.
    pub extensions: &'static [&'static str],
}

/// The dialog is finished (answered or cancelled).
pub enum FileDialogEvent {
    Close,
}

/// The visible contents of a folder: subfolders, then the files with an accepted extension.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub dirs: Vec<String>,
    pub files: Vec<String>,
}

fn by_name(a: &String, b: &String) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn has_extension(name: &str, extensions: &[&str]) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Lists `dir`, hiding dot files, sorted case-insensitively.
pub fn list_dir(dir: &Path, extensions: &[&str]) -> std::io::Result<Listing> {
    let mut listing = Listing::default();
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        // `metadata` follows symlinks, so a linked folder lists as a folder.
        let Ok(meta) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if meta.is_dir() {
            listing.dirs.push(name);
        } else if has_extension(&name, extensions) {
            listing.files.push(name);
        }
    }
    listing.dirs.sort_by(by_name);
    listing.files.sort_by(by_name);
    Ok(listing)
}

/// `name` with the first accepted extension appended unless it already has one.
pub fn with_extension(name: &str, extensions: &[&str]) -> String {
    match extensions.first() {
        Some(ext) if !has_extension(name, extensions) => format!("{name}.{ext}"),
        _ => name.to_string(),
    }
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// The path typed into the path field: `~` is the home folder, a relative path is taken
/// from `base`, and `.` / `..` are folded away.
pub fn resolve(base: &Path, typed: &str) -> PathBuf {
    let typed = typed.trim();
    let joined = if let Some(rest) = typed.strip_prefix('~') {
        home_dir().join(rest.trim_start_matches(['/', '\\']))
    } else {
        base.join(typed)
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

pub struct FileDialogModal {
    spec: FileSpec,
    reply: Option<oneshot::Sender<Option<PathBuf>>>,
    dir: PathBuf,
    listing: Listing,
    /// Why the folder could not be shown, or why the typed path was refused.
    error: Option<String>,
    selected: Option<String>,
    /// A save to an existing file waiting for the user's "Replace".
    replacing: Option<PathBuf>,
    path_input: Entity<InputState>,
    name_input: Entity<InputState>,
    scroll: ScrollHandle,
    /// The folder just changed: the scroll extents are stale until the next frame.
    relayout: bool,
    focused: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<FileDialogEvent> for FileDialogModal {}

impl FileDialogModal {
    pub fn new(
        spec: FileSpec,
        reply: oneshot::Sender<Option<PathBuf>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let path_input = input_state("", "", window, cx);
        let name_input = input_state(spec.file_name.clone(), "", window, cx);
        let subs = vec![
            cx.subscribe_in(&path_input, window, |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.go_typed(window, cx);
                }
            }),
            cx.subscribe_in(&name_input, window, |this, _, event, _, cx| match event {
                InputEvent::PressEnter { .. } => this.confirm(cx),
                InputEvent::Change => this.clear_messages(cx),
                _ => {}
            }),
        ];
        let mut modal = Self {
            spec,
            reply: Some(reply),
            dir: PathBuf::new(),
            listing: Listing::default(),
            error: None,
            selected: None,
            replacing: None,
            path_input,
            name_input,
            scroll: ScrollHandle::new(),
            relayout: false,
            focused: false,
            _subs: subs,
        };
        modal.enter(home_dir(), window, cx);
        modal
    }

    fn clear_messages(&mut self, cx: &mut Context<Self>) {
        if self.error.take().is_some() | self.replacing.take().is_some() {
            cx.notify();
        }
    }

    /// Shows `dir`; an unreadable folder shows its error and an empty list.
    fn enter(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match list_dir(&dir, self.spec.extensions) {
            Ok(listing) => {
                self.listing = listing;
                self.error = None;
            }
            Err(e) => {
                self.listing = Listing::default();
                self.error = Some(format!("Cannot open this folder: {e}"));
            }
        }
        let text = dir.to_string_lossy().into_owned();
        self.path_input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.dir = dir;
        self.selected = None;
        self.replacing = None;
        self.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        self.relayout = true;
        cx.notify();
    }

    fn go_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.path_input.read(cx).value().to_string();
        let target = resolve(&self.dir, &typed);
        // Clicking a file leaves the focus in this field, so Enter on the unchanged
        // folder opens the selected file rather than reloading the folder.
        if target == self.dir && self.selected.is_some() && !self.spec.save {
            self.confirm(cx);
        } else if target.is_dir() {
            self.enter(target, window, cx);
        } else {
            self.error = Some("That folder does not exist".into());
            self.replacing = None;
            cx.notify();
        }
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.dir.parent().map(Path::to_path_buf) {
            self.enter(parent, window, cx);
        }
    }

    fn select(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(name.to_string());
        self.replacing = None;
        self.error = None;
        if self.spec.save {
            let name = name.to_string();
            self.name_input
                .update(cx, |input, cx| input.set_value(name, window, cx));
        }
        cx.notify();
    }

    fn finish(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(path);
        }
        cx.emit(FileDialogEvent::Close);
    }

    /// The Open / Save button: opens the selected file, or saves under the typed name
    /// (asking first when that file exists).
    fn confirm(&mut self, cx: &mut Context<Self>) {
        if !self.spec.save {
            if let Some(name) = self.selected.clone() {
                self.finish(Some(self.dir.join(name)), cx);
            }
            return;
        }
        let typed = self.name_input.read(cx).value().trim().to_string();
        if typed.is_empty() {
            return;
        }
        if typed.contains(['/', '\\']) {
            self.error = Some("A file name cannot contain slashes".into());
            cx.notify();
            return;
        }
        let path = self.dir.join(with_extension(&typed, self.spec.extensions));
        if path.exists() && self.replacing.as_ref() != Some(&path) {
            self.replacing = Some(path);
            cx.notify();
        } else {
            self.finish(Some(path), cx);
        }
    }

    fn row(
        &self,
        index: usize,
        name: &str,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = !is_dir && self.selected.as_deref() == Some(name);
        let owned = name.to_string();
        let label = if is_dir {
            format!("{name}/")
        } else {
            name.to_string()
        };
        div()
            .id(("file-dialog-row", index))
            .flex_none()
            .h(px(26.0))
            .px(theme::rem(0.5))
            .flex()
            .items_center()
            .overflow_hidden()
            .cursor_pointer()
            .text_size(theme::rem(0.85))
            .text_color(rgb_hex(if is_dir {
                theme::TEXT_LINK
            } else {
                theme::TEXT
            }))
            .when(selected, |d| d.bg(rgb_hex(theme::BG_SELECTED)))
            .hover(|d| d.bg(rgb_hex(theme::BG_TILE_HOVER)))
            .child(SharedString::from(label))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if is_dir {
                    let dir = this.dir.join(&owned);
                    this.enter(dir, window, cx);
                } else {
                    this.select(&owned, window, cx);
                    if ev.click_count() >= 2 {
                        this.confirm(cx);
                    }
                }
            }))
    }
}

impl Render for FileDialogModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            let handle = if self.spec.save {
                self.name_input.focus_handle(cx)
            } else {
                self.path_input.focus_handle(cx)
            };
            window.defer(cx, move |window, cx| window.focus(&handle, cx));
        }
        let entity = cx.entity();
        if std::mem::take(&mut self.relayout) {
            let entity = entity.clone();
            window.on_next_frame(move |_, cx| entity.update(cx, |_, cx| cx.notify()));
        }
        let save = self.spec.save;

        let path = plain_input(
            "file-dialog-path",
            &self.path_input,
            ADD_PHASE_INPUT,
            false,
            window,
            cx,
        )
        .flex_1()
        .min_w_0()
        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
            if ev.keystroke.key == "escape" {
                this.finish(None, cx);
                cx.stop_propagation();
            }
        }));
        let location = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::rem(0.5))
            .child(path)
            .child(
                AppButton::new(
                    "file-dialog-go",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Go")
                .on_click(cx.listener(|this, _, window, cx| this.go_typed(window, cx))),
            )
            .child(
                AppButton::new(
                    "file-dialog-up",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Up")
                .disabled(self.dir.parent().is_none())
                .on_click(cx.listener(|this, _, window, cx| this.up(window, cx))),
            );

        let dirs = self.listing.dirs.clone();
        let files = self.listing.files.clone();
        let empty = dirs.is_empty() && files.is_empty();
        let mut rows = Vec::new();
        for (i, name) in dirs.iter().enumerate() {
            rows.push(self.row(i, name, true, cx).into_any_element());
        }
        for (i, name) in files.iter().enumerate() {
            rows.push(self.row(dirs.len() + i, name, false, cx).into_any_element());
        }
        let overflowing = f32::from(self.scroll.max_offset().y).abs() > 0.5;
        let list = div()
            .relative()
            .flex()
            .flex_col()
            .flex_shrink(1.0)
            .min_h_0()
            .h(px(280.0))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgb_hex(theme::BORDER_FIELD))
            .bg(rgb_hex(theme::BG_FIELD))
            .child(
                div()
                    .id("file-dialog-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(overflowing, |d| d.pr(px(theme::SCROLLBAR_WIDTH)))
                    .children(rows)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .p(theme::rem(0.5))
                                .text_size(theme::rem(0.85))
                                .text_color(rgb_hex(theme::TEXT_MUTED))
                                .child("No matching files in this folder"),
                        )
                    }),
            )
            .when(overflowing, |d| {
                d.child(classic_scrollbars(
                    "file-dialog-list",
                    &self.scroll,
                    true,
                    false,
                ))
            });

        let name_field = save.then(|| {
            modal_field(
                "File name",
                plain_input(
                    "file-dialog-name",
                    &self.name_input,
                    ADD_PHASE_INPUT,
                    false,
                    window,
                    cx,
                )
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" {
                        this.finish(None, cx);
                        cx.stop_propagation();
                    }
                })),
            )
        });

        let message = |text: String, color| {
            div()
                .flex_none()
                .text_size(theme::rem(0.75))
                .line_height(theme::line_height(0.0, 0.75))
                .text_color(rgb_hex(color))
                .child(text)
        };
        let notice = match (&self.replacing, &self.error) {
            (Some(path), _) => Some(message(
                format!(
                    "{} already exists. Replace it?",
                    path.file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
                ),
                theme::TEXT,
            )),
            (None, Some(error)) => Some(message(error.clone(), theme::DANGER_TEXT)),
            (None, None) => None,
        };

        let cancel = AppButton::new(
            "file-dialog-cancel",
            ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
        )
        .label("Cancel")
        .on_click(cx.listener(|this, _, _, cx| this.finish(None, cx)))
        .into_any_element();
        let actions = if self.replacing.is_some() {
            form_actions([
                AppButton::new(
                    "file-dialog-keep",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Back")
                .on_click(cx.listener(|this, _, _, cx| this.clear_messages(cx)))
                .into_any_element(),
                AppButton::new(
                    "file-dialog-replace",
                    ButtonLook::Kind(ButtonKind::Danger(ButtonSize::Regular)),
                )
                .label("Replace")
                .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))
                .into_any_element(),
            ])
        } else {
            let can_confirm = if save {
                !self.name_input.read(cx).value().trim().is_empty()
            } else {
                self.selected.is_some()
            };
            form_actions([
                cancel,
                AppButton::new(
                    "file-dialog-confirm",
                    ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)),
                )
                .label(if save { "Save" } else { "Open" })
                .disabled(!can_confirm)
                .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))
                .into_any_element(),
            ])
        };

        Modal::new("file-dialog", 560.0)
            .title(self.spec.title.clone())
            .max_height_fraction_clipped(0.9)
            .on_close(move |_, cx| entity.update(cx, |this, cx| this.finish(None, cx)))
            .child(location)
            .child(list)
            .children(name_field)
            .children(notice)
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_hides_dot_files_filters_and_sorts() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        for d in ["zeta", "Alpha", ".hidden_dir"] {
            std::fs::create_dir(p.join(d)).unwrap();
        }
        for f in ["b.json", "A.JSON", "c.png", ".dot.json", "noext"] {
            std::fs::write(p.join(f), "").unwrap();
        }
        let listing = list_dir(p, &["json"]).unwrap();
        assert_eq!(listing.dirs, ["Alpha", "zeta"]);
        assert_eq!(listing.files, ["A.JSON", "b.json"]);
        assert!(list_dir(&p.join("missing"), &["json"]).is_err());
    }

    #[test]
    fn extension_is_appended_only_when_missing() {
        assert_eq!(with_extension("plan", &["fftl"]), "plan.fftl");
        assert_eq!(with_extension("plan.FFTL", &["fftl"]), "plan.FFTL");
        assert_eq!(with_extension("plan.v2", &["png"]), "plan.v2.png");
        assert_eq!(with_extension("a.json", &["fftl", "json"]), "a.json");
        assert_eq!(with_extension("a", &[]), "a");
    }

    #[test]
    fn typed_paths_resolve_against_the_current_folder() {
        let base = Path::new("/data/work");
        assert_eq!(resolve(base, "sub"), Path::new("/data/work/sub"));
        assert_eq!(resolve(base, "../other"), Path::new("/data/other"));
        assert_eq!(resolve(base, "/etc/./x"), Path::new("/etc/x"));
        assert_eq!(resolve(base, " ./ "), Path::new("/data/work"));
        assert_eq!(resolve(base, "~/docs"), home_dir().join("docs"));
    }
}
