//! Native dialogs (file open, file save, message, confirm) built on `rfd`, with titles,
//! file-type filters, default file names, message kinds and button labels chosen by the
//! callers. The dialogs are owned by (modal over) the app window.
//!
//! Each function takes the `Window` (for the parent handle), starts the dialog and
//! returns a future to `.await` inside `cx.spawn`.
//!
//! Development aid for off-screen testing (a real dialog would appear on the user's
//! desktop): set `FFXIV_TIMELINE_DIALOG_ANSWER=ok|cancel` and/or
//! `FFXIV_TIMELINE_DIALOG_PATH=<file>` and no dialog is shown at all. Confirm dialogs
//! answer `ok` / `cancel` (default `ok` when only the path is set), file pickers return
//! the path (cancel when it is unset), message dialogs return at once. Every dialog
//! request is appended to `dialog-log.txt` in `FFXIV_TIMELINE_DATA_DIR` (when set) so
//! titles and texts can be verified.

use std::{cell::RefCell, future::Future, io::Write as _, path::PathBuf, rc::Rc};

use gpui::{AsyncApp, Window};
use rfd::{AsyncFileDialog, AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};

use ffxiv_timeline_core::persistence::storage::FileFilter;

use crate::{app::state::AppState, ui::modals::file_dialog::FileSpec};

/// The severity icon of a message or confirm dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Warning,
    Error,
}

impl DialogKind {
    fn level(self) -> MessageLevel {
        match self {
            DialogKind::Warning => MessageLevel::Warning,
            DialogKind::Error => MessageLevel::Error,
        }
    }
}

/// The scripted dialog behaviour, `Some` when either dev variable is set.
struct Scripted {
    ok: bool,
    path: Option<PathBuf>,
}

fn scripted() -> Option<Scripted> {
    let answer = std::env::var("FFXIV_TIMELINE_DIALOG_ANSWER").ok();
    let path = std::env::var_os("FFXIV_TIMELINE_DIALOG_PATH").map(PathBuf::from);
    if force_builtin() || (answer.is_none() && path.is_none()) {
        return None;
    }
    Some(Scripted {
        ok: answer.as_deref().is_none_or(|a| a == "ok"),
        path,
    })
}

fn log(line: &str) {
    let Some(dir) = std::env::var_os("FFXIV_TIMELINE_DATA_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("dialog-log.txt"))
    {
        let _ = writeln!(f, "{}", line.replace('\n', "\\n"));
    }
}

thread_local! {
    /// The handle the built-in file dialog is raised through (set on the main thread,
    /// where the dialog futures run).
    static HANDLE: std::cell::RefCell<Option<AsyncApp>> = const { std::cell::RefCell::new(None) };
}

/// Linux: rfd only has the xdg-desktop-portal backend (with a zenity fallback) and reports a
/// backend that cannot show a dialog solely as an error record through `log`, answering
/// `None` just like a cancelled dialog. This watches for that record so the app can show
/// its own file dialog instead.
#[cfg(target_os = "linux")]
mod portal {
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Set when the last file dialog could not be shown at all.
    static FAILED: AtomicBool = AtomicBool::new(false);

    struct Watcher;

    impl log::Log for Watcher {
        fn enabled(&self, metadata: &log::Metadata) -> bool {
            metadata.level() == log::Level::Error && metadata.target().starts_with("rfd")
        }

        fn log(&self, record: &log::Record) {
            // The final failure of a pick or save is the zenity fallback failing too.
            if self.enabled(record.metadata()) && record.args().to_string().contains("zenity") {
                FAILED.store(true, Ordering::SeqCst);
            }
        }

        fn flush(&self) {}
    }

    pub fn install() {
        // Another logger may already be installed; then failures simply go unnoticed.
        if log::set_logger(&Watcher).is_ok() {
            log::set_max_level(log::LevelFilter::Error);
        }
    }

    pub fn reset() {
        FAILED.store(false, Ordering::SeqCst);
    }

    /// True when the last dialog failed for lack of a backend.
    pub fn take_failed() -> bool {
        FAILED.swap(false, Ordering::SeqCst)
    }
}

#[cfg(not(target_os = "linux"))]
mod portal {
    pub fn install() {}
    pub fn reset() {}
    pub fn take_failed() -> bool {
        false
    }
}

/// Starts watching for a dialog backend that cannot show file dialogs (Linux only) and
/// remembers where the built-in dialog is shown.
pub fn watch_backend(cx: &gpui::App) {
    HANDLE.with(|h| *h.borrow_mut() = Some(cx.to_async()));
    portal::install();
}

/// `FFXIV_TIMELINE_FALLBACK_DIALOG=1` skips the system file dialogs and the scripted
/// answers, so the built-in dialog shows (for testing).
fn force_builtin() -> bool {
    std::env::var_os("FFXIV_TIMELINE_FALLBACK_DIALOG").is_some()
}

/// Shows the built-in file dialog over the window and waits for its answer.
async fn builtin_file_dialog(spec: FileSpec) -> Option<PathBuf> {
    let cx = HANDLE.with(|h| h.borrow().clone())?;
    let (reply, answer) = futures::channel::oneshot::channel();
    cx.update(|cx| {
        AppState::get(cx).update(cx, |s, cx| {
            s.set_file_dialog(Some((spec, Rc::new(RefCell::new(Some(reply))))), cx)
        });
    });
    answer.await.ok().flatten()
}

/// Awaits a native file dialog; when the system has no file chooser at all the built-in
/// dialog answers instead.
async fn run_file_dialog(
    dialog: impl Future<Output = Option<rfd::FileHandle>>,
    spec: FileSpec,
) -> Option<PathBuf> {
    portal::reset();
    let picked = dialog.await.map(|h| h.path().to_path_buf());
    if picked.is_none() && portal::take_failed() {
        return builtin_file_dialog(spec).await;
    }
    picked
}

/// Single-file open dialog restricted to `filter`: the picked file, or `None` when
/// cancelled.
pub fn pick_file(
    window: &Window,
    title: &str,
    filter: &FileFilter,
) -> impl Future<Output = Option<PathBuf>> {
    log(&format!("pick_file title={title:?} filter={}", filter.name));
    let script = scripted();
    let spec = FileSpec {
        save: false,
        title: title.to_string(),
        file_name: String::new(),
        extensions: filter.extensions,
    };
    let native = (script.is_none() && !force_builtin()).then(|| {
        AsyncFileDialog::new()
            .set_title(title)
            .add_filter(filter.name, filter.extensions)
            .set_parent(window)
            .pick_file()
    });
    async move {
        match (native, script) {
            (Some(dialog), _) => run_file_dialog(dialog, spec).await,
            (None, Some(script)) => script.path,
            (None, None) => builtin_file_dialog(spec).await,
        }
    }
}

/// Save dialog restricted to `filter`, pre-filled with `default_name`: the chosen path,
/// or `None` when cancelled.
pub fn save_file(
    window: &Window,
    title: &str,
    default_name: &str,
    filter: &FileFilter,
) -> impl Future<Output = Option<PathBuf>> {
    log(&format!(
        "save_file title={title:?} default_name={default_name:?} filter={}",
        filter.name
    ));
    let script = scripted();
    let spec = FileSpec {
        save: true,
        title: title.to_string(),
        file_name: default_name.to_string(),
        extensions: filter.extensions,
    };
    let native = (script.is_none() && !force_builtin()).then(|| {
        AsyncFileDialog::new()
            .set_title(title)
            .set_file_name(default_name)
            .add_filter(filter.name, filter.extensions)
            .set_parent(window)
            .save_file()
    });
    async move {
        match (native, script) {
            (Some(dialog), _) => run_file_dialog(dialog, spec).await,
            (None, Some(script)) => script.path,
            (None, None) => builtin_file_dialog(spec).await,
        }
    }
}

/// A message dialog with only an OK button.
pub fn message(
    window: &Window,
    title: &str,
    text: &str,
    kind: DialogKind,
) -> impl Future<Output = ()> {
    log(&format!(
        "message title={title:?} kind={kind:?} text={text:?}"
    ));
    let script = scripted();
    let native = script.is_none().then(|| {
        AsyncMessageDialog::new()
            .set_title(title)
            .set_description(text)
            .set_level(kind.level())
            .set_buttons(MessageButtons::Ok)
            .set_parent(window)
            .show()
    });
    async move {
        if let Some(dialog) = native {
            dialog.await;
        }
    }
}

/// A confirm dialog: true for OK. `labels` is the `(ok, cancel)` button label pair;
/// `None` keeps the system "OK" / "Cancel".
pub fn confirm(
    window: &Window,
    title: &str,
    text: &str,
    kind: DialogKind,
    labels: Option<(&str, &str)>,
) -> impl Future<Output = bool> {
    log(&format!(
        "confirm title={title:?} kind={kind:?} text={text:?}"
    ));
    let script = scripted();
    let buttons = match labels {
        Some((ok, cancel)) => MessageButtons::OkCancelCustom(ok.to_string(), cancel.to_string()),
        None => MessageButtons::OkCancel,
    };
    let ok_label = labels.map(|(ok, _)| ok.to_string());
    let native = script.is_none().then(|| {
        AsyncMessageDialog::new()
            .set_title(title)
            .set_description(text)
            .set_level(kind.level())
            .set_buttons(buttons)
            .set_parent(window)
            .show()
    });
    let scripted_ok = script.as_ref().is_some_and(|s| s.ok);
    async move {
        match native {
            Some(dialog) => match dialog.await {
                MessageDialogResult::Ok | MessageDialogResult::Yes => true,
                MessageDialogResult::Custom(label) => Some(label) == ok_label,
                MessageDialogResult::No | MessageDialogResult::Cancel => false,
            },
            None => scripted_ok,
        }
    }
}
