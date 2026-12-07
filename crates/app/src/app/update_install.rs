//! "Install and restart" of the Update Notice.
//!
//! An installed copy updates itself: the installer of the pending release is downloaded to a
//! fresh folder in the temp directory with its progress shown in the Notice, its minisign
//! signature is checked against the embedded public key, pending saves are flushed, the
//! installer is started in update mode (it waits for this process to exit and starts the app
//! again) and the app quits. Any failure leaves the app running with the reason in the Notice
//! and the downloaded files removed; an installer that does not verify is never started.
//!
//! A copy that is not the installed one (portable, development build) cannot be updated by the
//! installer, so the Notice opens the release page instead (`can_self_update`).
//!
//! On Linux only an AppImage updates itself: the new AppImage is downloaded next to the running
//! one, its signature is checked, it is made executable and renamed over the old file, and the
//! new file is started once this process has quit. That needs `$APPIMAGE` to name the running
//! file and its directory to be writable; a tar.gz copy, a development build or a read-only
//! location gets the release page instead.
//!
//! `FFXIV_TIMELINE_UPDATE_DRY_RUN=1` does everything up to and including the signature check,
//! then reports success without starting the installer or quitting. The local test setup
//! (`update_check::TestSetup`) points the flow at a local folder and a test key.

use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gpui::App;

use ffxiv_timeline_core::logic::{
    modal_state::PendingUpdate,
    update_check::{installer_file_name, UPDATER_PUBLIC_KEY, UPDATE_PLATFORM},
    update_install::{
        appimage_staging_name, stale_update_dirs, store_download, update_dir_name,
        verify_installer_for, DownloadProgress, UpdateError, INSTALLER_ARGS, MAX_INSTALLER_BYTES,
    },
};

use crate::app::{
    state::AppState,
    update_check::{http_agent, test_setup, TestSetup},
};

/// The whole download may take this long.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// How often the Notice's progress is refreshed.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// The announced size is stored as this when the server did not send one.
const UNKNOWN_TOTAL: u64 = u64::MAX;

fn dry_run() -> bool {
    std::env::var_os("FFXIV_TIMELINE_UPDATE_DRY_RUN").is_some_and(|v| v != "0" && !v.is_empty())
}

/// Progress shared between the download thread and the Notice.
struct Shared {
    done: AtomicU64,
    total: AtomicU64,
    finished: AtomicBool,
}

impl Shared {
    fn progress(&self) -> DownloadProgress {
        let total = self.total.load(Ordering::Relaxed);
        DownloadProgress {
            done: self.done.load(Ordering::Relaxed),
            total: (total != UNKNOWN_TOTAL).then_some(total),
        }
    }
}

/// True when "Install and restart" can update this copy: it is the installed one (its folder is
/// the folder of the registered uninstaller), a self-replacing AppImage, or the local test setup
/// is active.
pub fn can_self_update() -> bool {
    test_setup().is_some() || is_installed() || appimage_target().is_some()
}

/// The running AppImage file when it can replace itself, decided once: see
/// [`appimage_update_decision`].
#[cfg(not(windows))]
fn appimage_target() -> Option<PathBuf> {
    use ffxiv_timeline_core::logic::update_install::{
        appimage_update_decision, running_in_flatpak, AppImageUpdate,
    };
    static TARGET: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    TARGET
        .get_or_init(|| {
            // `APPIMAGE` and `APPDIR` are inherited by child processes, so they only count when
            // this very executable lies inside the mounted AppImage.
            let inside = std::env::var_os("APPDIR")
                .and_then(|dir| std::fs::canonicalize(dir).ok())
                .zip(std::env::current_exe().and_then(std::fs::canonicalize).ok())
                .is_some_and(|(dir, exe)| exe.starts_with(dir));
            let value = std::env::var("APPIMAGE").ok().filter(|_| inside);
            let path = value.as_deref().map(Path::new);
            let usable = path.is_some_and(|p| p.is_file() && p.parent().is_some_and(dir_writable));
            let flatpak = running_in_flatpak(
                std::env::var("FLATPAK_ID").ok().as_deref(),
                Path::new("/.flatpak-info").exists(),
            );
            match appimage_update_decision(value.as_deref(), usable, flatpak) {
                AppImageUpdate::Replace(path) => Some(path),
                AppImageUpdate::ReleasePage => None,
            }
        })
        .clone()
}

#[cfg(windows)]
fn appimage_target() -> Option<PathBuf> {
    None
}

/// True when a new file can be created in `dir` (probed by creating and removing one).
#[cfg(not(windows))]
fn dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".ffxiv-timeline-write-test-{}", std::process::id()));
    let ok = File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

#[cfg(windows)]
fn is_installed() -> bool {
    let Some(uninstall) = registry_string(UNINSTALL_KEY, "UninstallString") else {
        return false;
    };
    std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .is_ok_and(|exe| {
            ffxiv_timeline_core::logic::update_install::is_installed_copy(
                &exe.to_string_lossy(),
                &uninstall,
            )
        })
}

#[cfg(not(windows))]
fn is_installed() -> bool {
    false
}

/// The registry key (under `HKEY_CURRENT_USER`) in which the installer registers the app.
#[cfg(windows)]
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\FFXIV Timeline";

/// A string value of the current user's registry, `None` when the key or value is missing.
#[cfg(windows)]
fn registry_string(key: &str, value: &str) -> Option<String> {
    use windows::{
        core::HSTRING,
        Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ},
    };
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    let mut bytes = 0u32;
    // SAFETY: the first call only asks for the size of the value; the second call writes at
    // most `bytes` bytes into a buffer of exactly that size.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
        let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &value,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        String::from_utf16(&buffer[..len]).ok()
    }
}

/// How old an AppImage staging file must be before startup treats it as left over.
const STALE_DOWNLOAD_AGE: Duration = Duration::from_secs(3600);

/// Removes the download folders earlier updates left in the temp directory (best effort).
pub fn remove_stale_downloads() {
    for dir in stale_update_dirs(&std::env::temp_dir()) {
        let _ = std::fs::remove_dir_all(dir);
    }
    if let Some(target) = appimage_target() {
        if let Some(staging) = appimage_staging_name(&target) {
            // A fresh file may belong to a second instance that is downloading right now.
            for name in [staging.clone(), format!("{staging}.part")] {
                let file = target.with_file_name(name);
                let old = std::fs::metadata(&file)
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > STALE_DOWNLOAD_AGE));
                if old {
                    let _ = std::fs::remove_file(file);
                }
            }
        }
    }
}

/// The Install and restart button: download, verify, save, start the installer, quit.
pub fn start(cx: &mut App) {
    let state = AppState::get(cx);
    let Some(pending) = state.update(cx, |s, cx| s.begin_update_install(cx)) else {
        return;
    };
    let setup = test_setup();
    let target = appimage_target();
    let shared = Arc::new(Shared {
        done: AtomicU64::new(0),
        total: AtomicU64::new(UNKNOWN_TOTAL),
        finished: AtomicBool::new(false),
    });
    let job = shared.clone();
    cx.spawn(async move |cx| {
        let replaced = target.clone();
        let task = cx.background_executor().spawn(async move {
            let result = match &replaced {
                Some(target) => {
                    download_appimage(&pending, setup.as_ref(), target, UPDATE_PLATFORM, &job)
                }
                None => {
                    let temp = std::env::temp_dir();
                    download_and_verify(&pending, setup.as_ref(), &temp, UPDATE_PLATFORM, &job)
                }
            };
            job.finished.store(true, Ordering::Release);
            result
        });
        let mut shown = None;
        while !shared.finished.load(Ordering::Acquire) {
            cx.background_executor().timer(PROGRESS_INTERVAL).await;
            let progress = shared.progress();
            if shown != Some(progress) {
                shown = Some(progress);
                state.update(cx, |s, cx| s.set_update_progress(progress, cx));
            }
        }
        let (dir, installer) = match task.await {
            Ok(downloaded) => downloaded,
            Err(error) => {
                state.update(cx, |s, cx| {
                    s.update_install_failed(error.user_message(), cx)
                });
                return;
            }
        };
        // The installer may close the app by force, so everything pending goes to disk first.
        state.update(cx, |s, _| s.flush_pending_saves());
        if dry_run() {
            remove_download(&dir);
            state.update(cx, |s, cx| s.update_install_succeeded(cx));
            return;
        }
        let started = match &target {
            Some(target) => replace_and_relaunch(&installer, target),
            None => launch_installer(&installer),
        };
        match started {
            Ok(()) => cx.update(|cx| cx.quit()),
            Err(error) => {
                eprintln!("Update failed: {error}");
                remove_download(&dir);
                state.update(cx, |s, cx| {
                    s.update_install_failed(error.user_message(), cx)
                });
            }
        }
    })
    .detach();
}

/// Removes what a download left: its folder (installer) or its staging file (AppImage).
fn remove_download(path: &Path) {
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

/// Downloads the installer into a fresh folder and checks its signature. Returns the folder
/// and the installer; on failure the folder is already removed.
fn download_and_verify(
    pending: &PendingUpdate,
    setup: Option<&TestSetup>,
    temp_dir: &Path,
    platform: &str,
    shared: &Shared,
) -> Result<(PathBuf, PathBuf), UpdateError> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = temp_dir.join(update_dir_name(std::process::id(), nanos));
    std::fs::create_dir_all(&dir)?;
    let result = (|| {
        let name = installer_file_name(&pending.download_url)
            .ok_or_else(|| UpdateError::Download("the manifest has no installer".into()))?;
        let installer = fetch_installer(&pending.download_url, setup, &dir, &name, shared)?;
        let public_key = setup.map_or(UPDATER_PUBLIC_KEY, |s| s.public_key.as_str());
        verify_installer_for(
            &installer,
            &pending.signature,
            platform,
            &pending.version,
            public_key,
        )?;
        Ok(installer)
    })();
    match result {
        Ok(installer) => Ok((dir, installer)),
        Err(error) => {
            eprintln!("Update failed: {error}");
            let _ = std::fs::remove_dir_all(&dir);
            Err(error)
        }
    }
}

/// Saves the installer as `<dir>/<name>`: from the test folder when the test setup names it by
/// file name, otherwise over HTTP.
fn fetch_installer(
    url: &str,
    setup: Option<&TestSetup>,
    dir: &Path,
    name: &str,
    shared: &Shared,
) -> Result<PathBuf, UpdateError> {
    fetch_installer_as(url, setup, dir, name, name, shared)
}

/// [`fetch_installer`] saving the file as `<dir>/<save_as>` while `name` is the file looked up
/// in the test folder.
fn fetch_installer_as(
    url: &str,
    setup: Option<&TestSetup>,
    dir: &Path,
    name: &str,
    save_as: &str,
    shared: &Shared,
) -> Result<PathBuf, UpdateError> {
    let on_progress = |done: u64| shared.done.store(done, Ordering::Relaxed);
    if let Some(setup) = setup.filter(|_| !url.starts_with("http")) {
        let mut file = File::open(setup.dir.join(name))?;
        let len = file.metadata()?.len();
        shared.total.store(len, Ordering::Relaxed);
        return store_download(
            &mut file,
            dir,
            save_as,
            Some(len),
            MAX_INSTALLER_BYTES,
            on_progress,
        );
    }
    let response = http_agent(DOWNLOAD_TIMEOUT)
        .get(url)
        .call()
        .map_err(|e| UpdateError::Download(e.to_string()))?;
    let announced = response.body().content_length();
    if let Some(len) = announced {
        if len > MAX_INSTALLER_BYTES {
            return Err(UpdateError::TooLarge);
        }
        shared.total.store(len, Ordering::Relaxed);
    }
    let mut body = response.into_body();
    let mut reader = body.with_config().limit(MAX_INSTALLER_BYTES + 1).reader();
    store_download(
        &mut reader,
        dir,
        save_as,
        announced,
        MAX_INSTALLER_BYTES,
        on_progress,
    )
}

/// Downloads the new AppImage next to `target` under its staging name and checks its signature.
/// Returns the staging file twice (what to remove on failure, what to install); on failure it is
/// already removed.
fn download_appimage(
    pending: &PendingUpdate,
    setup: Option<&TestSetup>,
    target: &Path,
    platform: &str,
    shared: &Shared,
) -> Result<(PathBuf, PathBuf), UpdateError> {
    let dir = target
        .parent()
        .ok_or_else(|| UpdateError::Download("the AppImage has no folder".into()))?;
    let staging = appimage_staging_name(target)
        .ok_or_else(|| UpdateError::Download("the AppImage has no name".into()))?;
    let result = (|| {
        let name = installer_file_name(&pending.download_url)
            .ok_or_else(|| UpdateError::Download("the manifest has no AppImage".into()))?;
        let file = fetch_installer_as(&pending.download_url, setup, dir, &name, &staging, shared)?;
        let public_key = setup.map_or(UPDATER_PUBLIC_KEY, |s| s.public_key.as_str());
        verify_installer_for(
            &file,
            &pending.signature,
            platform,
            &pending.version,
            public_key,
        )?;
        Ok(file)
    })();
    match result {
        Ok(file) => Ok((file.clone(), file)),
        Err(error) => {
            eprintln!("Update failed: {error}");
            let _ = std::fs::remove_file(dir.join(&staging));
            Err(error)
        }
    }
}

/// Makes the verified `staging` file executable, renames it over `target` (the running AppImage
/// keeps working: its old file stays open) and starts the new file after this process has quit.
#[cfg(not(windows))]
fn replace_and_relaunch(staging: &Path, target: &Path) -> Result<(), UpdateError> {
    use std::os::unix::process::CommandExt;
    replace_appimage(staging, target)?;
    // The file is replaced from here on, so a failed start is not an update failure: the new
    // version simply opens the next time the user starts it.
    // The pause lets this process exit first, so the two never run side by side.
    let _ = std::process::Command::new("sh")
        .args(["-c", "sleep 1; exec \"$0\"", &target.to_string_lossy()])
        .env_remove("APPDIR")
        .env_remove("ARGV0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn();
    Ok(())
}

/// The swap itself: executable bit, then an atomic rename within one directory.
#[cfg(any(not(windows), test))]
fn replace_appimage(staging: &Path, target: &Path) -> Result<(), UpdateError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(staging, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(staging, target)?;
    Ok(())
}

#[cfg(windows)]
fn replace_and_relaunch(_staging: &Path, _target: &Path) -> Result<(), UpdateError> {
    Err(UpdateError::Launch(std::io::Error::other(
        "AppImages are Linux only",
    )))
}

/// Starts the installer in update mode without waiting for it.
fn launch_installer(installer: &Path) -> Result<(), UpdateError> {
    let mut command = std::process::Command::new(installer);
    command.args(INSTALLER_ARGS);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    command.spawn().map(drop).map_err(UpdateError::Launch)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        thread,
    };

    use super::*;

    /// Answers each connection with `respond(request_path)`: `(status line, headers, body)`.
    fn serve(respond: impl Fn(&str) -> (String, String, Vec<u8>) + Send + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut request = [0u8; 2048];
                let n = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..n]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (status, headers, body) = respond(&path);
                let _ = write_response(&mut stream, &status, &headers, &body);
            }
        });
        format!("http://{address}")
    }

    fn write_response(
        stream: &mut TcpStream,
        status: &str,
        headers: &str,
        body: &[u8],
    ) -> std::io::Result<()> {
        write!(
            stream,
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )?;
        stream.write_all(body)
    }

    fn shared() -> Shared {
        Shared {
            done: AtomicU64::new(0),
            total: AtomicU64::new(UNKNOWN_TOTAL),
            finished: AtomicBool::new(false),
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_registry_string_is_read_and_a_missing_one_is_none() {
        let appdata = registry_string(
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders",
            "AppData",
        )
        .expect("the AppData shell folder is registered");
        assert!(appdata.to_lowercase().ends_with("roaming"), "{appdata}");
        assert_eq!(
            registry_string(r"Software\ffxiv-timeline-no-such-key", "x"),
            None
        );
    }

    #[test]
    fn a_development_build_is_not_the_installed_copy() {
        assert!(!is_installed());
    }

    #[test]
    fn an_installer_is_downloaded_over_http_following_a_redirect() {
        let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let served = body.clone();
        let base = serve(move |path| match path {
            "/latest/setup.exe" => (
                "302 Found".into(),
                "Location: /cdn/setup.exe\r\n".into(),
                Vec::new(),
            ),
            "/cdn/setup.exe" => ("200 OK".into(), String::new(), served.clone()),
            _ => ("404 Not Found".into(), String::new(), Vec::new()),
        });
        let dir = tempfile::tempdir().unwrap();
        let shared = shared();
        let path = fetch_installer(
            &format!("{base}/latest/setup.exe"),
            None,
            dir.path(),
            "setup.exe",
            &shared,
        )
        .unwrap();
        assert_eq!(std::fs::read(path).unwrap(), body);
        assert_eq!(
            shared.progress(),
            DownloadProgress {
                done: 300_000,
                total: Some(300_000)
            }
        );
    }

    #[test]
    fn an_http_error_is_a_failed_download_and_leaves_nothing() {
        let base = serve(|_| ("404 Not Found".into(), String::new(), b"nope".to_vec()));
        let dir = tempfile::tempdir().unwrap();
        let result = fetch_installer(
            &format!("{base}/setup.exe"),
            None,
            dir.path(),
            "setup.exe",
            &shared(),
        );
        assert!(matches!(result, Err(UpdateError::Download(_))));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_connection_cut_off_mid_body_is_a_failed_download() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 1024];
                let _ = stream.read(&mut request);
                // Announces 1000 bytes, sends 100, hangs up.
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(&[9u8; 100]);
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let result = fetch_installer(
            &format!("http://{address}/setup.exe"),
            None,
            dir.path(),
            "setup.exe",
            &shared(),
        );
        assert!(matches!(result, Err(UpdateError::Download(_))));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn an_announced_size_over_the_cap_is_refused_before_downloading() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 1024];
                let _ = stream.read(&mut request);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    MAX_INSTALLER_BYTES + 1
                );
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let result = fetch_installer(
            &format!("http://{address}/setup.exe"),
            None,
            dir.path(),
            "setup.exe",
            &shared(),
        );
        assert!(matches!(result, Err(UpdateError::TooLarge)));
    }

    #[test]
    fn the_test_setup_reads_a_bare_file_name_from_its_folder() {
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join("stand-in.exe"), b"stand-in bytes").unwrap();
        let setup = TestSetup {
            dir: source.path().to_path_buf(),
            public_key: String::new(),
        };
        let dir = tempfile::tempdir().unwrap();
        let shared = shared();
        let path = fetch_installer(
            "stand-in.exe",
            Some(&setup),
            dir.path(),
            "stand-in.exe",
            &shared,
        )
        .unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"stand-in bytes");
        assert_eq!(shared.progress().total, Some(14));
    }

    /// The signed test vector of the core crate: this file, named like the 9.9.9 installer, is
    /// what the production key signed.
    const VECTOR_NAME: &str = "FFXIV-Timeline_9.9.9_x64-setup.exe";
    const VECTOR_PLATFORM: &str = "windows-x86_64";
    const VECTOR_MESSAGE: &[u8] = b"ffxiv-timeline updater test vector
";
    const VECTOR_SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIG1pbmlzaWduIHNlY3JldCBrZXkNClJVUk9iMjV4aHY4Rk1uZW1aQ2xwNmc3blNtUUpGdDR5WDdsVmlWdWc0VkhyczY3T3V0b1lQdmZHcklCc0FQckNBejJPMTM1Q3VrSHFqY2JrZXR5Q1p6d24zNzExR3BIRUZnQT0NCnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjE3OTYzOTYwMjUJZmlsZTpGRlhJVi1UaW1lbGluZV85LjkuOV94NjQtc2V0dXAuZXhlCWhhc2hlZA0KNXpYZ0lyZ2NpU2lCNk40RXhKY3ZKWXE1UStJZzlmQXJ2YlZ2eWJuaFJNL0o0SVp0R1JQU0kvMUExakNhT0FvNmNpQ0pYVWZVNldpYm94MEF3azVDRGc9PQ0K";

    fn vector_pending() -> PendingUpdate {
        PendingUpdate {
            version: "9.9.9".into(),
            body: String::new(),
            download_url: VECTOR_NAME.into(),
            signature: VECTOR_SIGNATURE.into(),
        }
    }

    fn vector_setup(message: &[u8]) -> (tempfile::TempDir, TestSetup) {
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join(VECTOR_NAME), message).unwrap();
        let setup = TestSetup {
            dir: source.path().to_path_buf(),
            public_key: UPDATER_PUBLIC_KEY.to_string(),
        };
        (source, setup)
    }

    #[test]
    fn a_signed_installer_is_downloaded_and_verified_into_a_fresh_folder() {
        let (_source, setup) = vector_setup(VECTOR_MESSAGE);
        let temp = tempfile::tempdir().unwrap();
        let (dir, installer) = download_and_verify(
            &vector_pending(),
            Some(&setup),
            temp.path(),
            VECTOR_PLATFORM,
            &shared(),
        )
        .unwrap();
        assert_eq!(installer, dir.join(VECTOR_NAME));
        assert_eq!(std::fs::read(&installer).unwrap(), VECTOR_MESSAGE);
        assert!(dir.starts_with(temp.path()));
        assert_eq!(stale_update_dirs(temp.path()), vec![dir]);
    }

    #[test]
    fn a_tampered_installer_is_refused_and_its_folder_removed() {
        let mut tampered = VECTOR_MESSAGE.to_vec();
        tampered[0] ^= 1;
        let (_source, setup) = vector_setup(&tampered);
        let temp = tempfile::tempdir().unwrap();
        let result = download_and_verify(
            &vector_pending(),
            Some(&setup),
            temp.path(),
            VECTOR_PLATFORM,
            &shared(),
        );
        assert!(matches!(result, Err(UpdateError::BadSignature)));
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_signature_made_for_another_version_is_refused() {
        let (_source, setup) = vector_setup(VECTOR_MESSAGE);
        let temp = tempfile::tempdir().unwrap();
        let mut pending = vector_pending();
        pending.version = "9.9.10".into();
        let result = download_and_verify(
            &pending,
            Some(&setup),
            temp.path(),
            VECTOR_PLATFORM,
            &shared(),
        );
        assert!(matches!(result, Err(UpdateError::BadSignature)));
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_signature_from_another_key_is_refused() {
        // The key of minisign upstream, which the retired updater trusted.
        let (_source, mut setup) = vector_setup(VECTOR_MESSAGE);
        setup.public_key = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3".into();
        let temp = tempfile::tempdir().unwrap();
        let result = download_and_verify(
            &vector_pending(),
            Some(&setup),
            temp.path(),
            VECTOR_PLATFORM,
            &shared(),
        );
        assert!(matches!(result, Err(UpdateError::BadSignature)));
    }

    #[test]
    fn a_manifest_without_an_installer_fails_without_leaving_a_folder() {
        let pending = PendingUpdate {
            version: "9.9.9".into(),
            body: String::new(),
            download_url: String::new(),
            signature: String::new(),
        };
        let temp = tempfile::tempdir().unwrap();
        let result = download_and_verify(&pending, None, temp.path(), VECTOR_PLATFORM, &shared());
        assert!(matches!(result, Err(UpdateError::Download(_))));
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    /// A throwaway key made for these tests; nothing it signs is trusted anywhere else.
    const TEST_KEY: &str = "RWQY8G+TohpgORGld4+SSeI+DwNcvFfCvUSzIdMi6dYuyWFAUwuPLhKH";
    /// `VECTOR_MESSAGE` signed with the test key for `FFXIV-Timeline_9.9.9_x86_64.AppImage`.
    const SIG_LINUX_X64: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRocm93YXdheSB0ZXN0IGtleQpSVVFZOEcrVG9ocGdPZFJzbEo1N01zM05NN3ZWV0hNdDV4bXEyUzI3cnVDbzRHZkpoWDNoVCtLTlFib09YNDBsZG1wREJOWGNVS2I5Um5LUFN1bEljeFhOVzNKRFRiWEUvUW89CnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjE3OTYzOTYwMjUJZmlsZTpGRlhJVi1UaW1lbGluZV85LjkuOV94ODZfNjQuQXBwSW1hZ2UJaGFzaGVkCmEzTzRqS05PMUtTN1J2QzUzVHQyeldIWTV5c1BoN0grY3ZYRGEyNnA1cENQM3l0UW1MdkJ0QzQyTXhMVmlMcFVVMEpSTGN1dkZtN1ZiWHNFNGE4TkN3PT0K";
    /// The same for `FFXIV-Timeline_9.9.9_aarch64.AppImage`.
    const SIG_LINUX_ARM64: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRocm93YXdheSB0ZXN0IGtleQpSVVFZOEcrVG9ocGdPZFJzbEo1N01zM05NN3ZWV0hNdDV4bXEyUzI3cnVDbzRHZkpoWDNoVCtLTlFib09YNDBsZG1wREJOWGNVS2I5Um5LUFN1bEljeFhOVzNKRFRiWEUvUW89CnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjE3OTYzOTYwMjUJZmlsZTpGRlhJVi1UaW1lbGluZV85LjkuOV9hYXJjaDY0LkFwcEltYWdlCWhhc2hlZAp3TDk5UjExNmdTQzJCR3lDbkJnMS9QNGNrMmJDWVEzR3JiYTNxSDV6ZUwvajVvQ3JNZGRwV1ZEU2pxUDlqU1BOajZZY1J0TmIxaVVRd0RwMGQwOFZEQT09Cg==";
    const APPIMAGE_NAME: &str = "FFXIV-Timeline_9.9.9_x86_64.AppImage";

    /// A test folder holding the signed new AppImage, and the folder of the installed copy.
    struct AppImageSetup {
        _source: tempfile::TempDir,
        install: tempfile::TempDir,
        setup: TestSetup,
        target: PathBuf,
    }

    fn appimage_setup(new_bytes: &[u8]) -> AppImageSetup {
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join(APPIMAGE_NAME), new_bytes).unwrap();
        let install = tempfile::tempdir().unwrap();
        let target = install.path().join("FFXIV-Timeline.AppImage");
        std::fs::write(&target, b"old version").unwrap();
        let setup = TestSetup {
            dir: source.path().to_path_buf(),
            public_key: TEST_KEY.to_string(),
        };
        AppImageSetup {
            _source: source,
            install,
            setup,
            target,
        }
    }

    fn appimage_pending(signature: &str) -> PendingUpdate {
        PendingUpdate {
            version: "9.9.9".into(),
            body: String::new(),
            download_url: APPIMAGE_NAME.into(),
            signature: signature.into(),
        }
    }

    fn folder_entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_signed_appimage_is_downloaded_next_to_the_old_one_and_replaces_it() {
        let a = appimage_setup(VECTOR_MESSAGE);
        let (remove, staging) = download_appimage(
            &appimage_pending(SIG_LINUX_X64),
            Some(&a.setup),
            &a.target,
            "linux-x86_64",
            &shared(),
        )
        .unwrap();
        assert_eq!(remove, staging);
        assert_eq!(
            staging,
            a.install.path().join(".FFXIV-Timeline.AppImage.update")
        );
        // Nothing replaced yet.
        assert_eq!(std::fs::read(&a.target).unwrap(), b"old version");
        replace_appimage(&staging, &a.target).unwrap();
        assert_eq!(std::fs::read(&a.target).unwrap(), VECTOR_MESSAGE);
        assert_eq!(
            folder_entries(a.install.path()),
            ["FFXIV-Timeline.AppImage"]
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&a.target).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }
    }

    #[test]
    fn a_tampered_appimage_is_refused_and_the_old_one_stays() {
        let mut tampered = VECTOR_MESSAGE.to_vec();
        tampered[0] ^= 1;
        let a = appimage_setup(&tampered);
        let result = download_appimage(
            &appimage_pending(SIG_LINUX_X64),
            Some(&a.setup),
            &a.target,
            "linux-x86_64",
            &shared(),
        );
        assert!(matches!(result, Err(UpdateError::BadSignature)));
        assert_eq!(std::fs::read(&a.target).unwrap(), b"old version");
        assert_eq!(
            folder_entries(a.install.path()),
            ["FFXIV-Timeline.AppImage"]
        );
    }

    #[test]
    fn a_signature_for_the_other_architecture_is_refused() {
        let a = appimage_setup(VECTOR_MESSAGE);
        let result = download_appimage(
            &appimage_pending(SIG_LINUX_ARM64),
            Some(&a.setup),
            &a.target,
            "linux-x86_64",
            &shared(),
        );
        assert!(matches!(result, Err(UpdateError::BadSignature)));
        assert_eq!(
            folder_entries(a.install.path()),
            ["FFXIV-Timeline.AppImage"]
        );
    }

    #[test]
    fn a_missing_download_leaves_the_install_folder_untouched() {
        let a = appimage_setup(VECTOR_MESSAGE);
        let mut pending = appimage_pending(SIG_LINUX_X64);
        pending.download_url = "missing.AppImage".into();
        let result = download_appimage(
            &pending,
            Some(&a.setup),
            &a.target,
            "linux-x86_64",
            &shared(),
        );
        assert!(matches!(result, Err(UpdateError::Io(_))));
        assert_eq!(
            folder_entries(a.install.path()),
            ["FFXIV-Timeline.AppImage"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_replaced_appimage_is_started_again() {
        let install = tempfile::tempdir().unwrap();
        let marker = install.path().join("started");
        let target = install.path().join("app.AppImage");
        std::fs::write(&target, b"old").unwrap();
        let staging = install.path().join(".app.AppImage.update");
        std::fs::write(
            &staging,
            format!(
                "#!/bin/sh
echo started > '{}'
",
                marker.display()
            ),
        )
        .unwrap();
        replace_and_relaunch(&staging, &target).unwrap();
        let start = std::time::Instant::now();
        while !marker.exists() && start.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(marker.exists(), "the new file was not started");
    }
}
