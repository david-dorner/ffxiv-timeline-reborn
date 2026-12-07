//! The pure parts of "Install and restart": downloading the installer to disk, checking its
//! minisign signature, deciding whether this copy of the app is the installed one, and the
//! messages shown when a step fails.
//!
//! The installer is trusted only after [`verify_installer`] accepts it: the signature is
//! base64 of the installer's `.minisig` file, made with the key embedded in the app
//! ([`UPDATER_PUBLIC_KEY`](super::update_check::UPDATER_PUBLIC_KEY)), and its trusted comment
//! names the installer file of the version being installed on this platform.
//!
//! On Linux an AppImage updates itself in place ([`appimage_update_decision`],
//! [`appimage_staging_name`]); every other Linux copy only gets the notice.

use std::{
    fmt,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use base64::Engine as _;
use minisign_verify::{PublicKey, Signature};

use super::update_check::{expected_asset_name, UPDATE_PLATFORM};

/// A download larger than this is refused (the real installer is about 10 MB).
pub const MAX_INSTALLER_BYTES: u64 = 200 * 1024 * 1024;

/// The installer's command line: passive progress window, update mode, start the app again.
pub const INSTALLER_ARGS: [&str; 3] = ["/P", "/UPDATE", "/R"];

/// The prefix of the per-download directory in the temp folder.
const UPDATE_DIR_PREFIX: &str = "ffxiv-timeline-update-";

/// Why an install step failed.
#[derive(Debug)]
pub enum UpdateError {
    /// The download failed, was cut off, or did not have the announced size.
    Download(String),
    /// The download is larger than [`MAX_INSTALLER_BYTES`].
    TooLarge,
    /// The signature is malformed, made with another key, made for another file or version, or
    /// does not match the downloaded file.
    BadSignature,
    /// The installer could not be written to or read from disk.
    Io(io::Error),
    /// The installer could not be started.
    Launch(io::Error),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Download(why) => write!(f, "download failed: {why}"),
            Self::TooLarge => write!(f, "download is larger than {MAX_INSTALLER_BYTES} bytes"),
            Self::BadSignature => write!(f, "installer signature check failed"),
            Self::Io(e) => write!(f, "installer file error: {e}"),
            Self::Launch(e) => write!(f, "installer could not be started: {e}"),
        }
    }
}

impl std::error::Error for UpdateError {}

impl From<io::Error> for UpdateError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl UpdateError {
    /// The line the Update Notice shows for this failure.
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Download(_) | Self::TooLarge => {
                "Update failed \u{2014} the download did not complete. Try again, or download it from GitHub."
            }
            Self::BadSignature => {
                "Update refused \u{2014} the download failed the signature check, so it was not run. Try again, or download it from GitHub."
            }
            Self::Io(_) => {
                "Update failed \u{2014} the installer could not be saved. Try again, or download it from GitHub."
            }
            Self::Launch(_) => {
                "Update failed \u{2014} the installer could not be started. Try again, or download it from GitHub."
            }
        }
    }
}

/// The trusted-comment entry a signature must carry for this platform and version, `None` for
/// an unknown platform.
fn signed_file_entry(platform: &str, version: &str) -> Option<String> {
    expected_asset_name(platform, version).map(|name| format!("file:{name}"))
}

/// Checks that `path` is the update asset of `version` for this build's platform, signed with
/// the key `public_key` (the base64 key line of a minisign `.pub` file). `signature_b64` is the
/// manifest's signature field: base64 of the complete `.minisig` text.
pub fn verify_installer(
    path: &Path,
    signature_b64: &str,
    version: &str,
    public_key: &str,
) -> Result<(), UpdateError> {
    verify_installer_for(path, signature_b64, UPDATE_PLATFORM, version, public_key)
}

/// [`verify_installer`] for an explicit platform key.
pub fn verify_installer_for(
    path: &Path,
    signature_b64: &str,
    platform: &str,
    version: &str,
    public_key: &str,
) -> Result<(), UpdateError> {
    let text = base64::engine::general_purpose::STANDARD
        .decode(signature_b64.trim())
        .map_err(|_| UpdateError::BadSignature)?;
    let text = std::str::from_utf8(&text).map_err(|_| UpdateError::BadSignature)?;
    let signature = Signature::decode(text).map_err(|_| UpdateError::BadSignature)?;
    // The trusted comment is covered by the signature; it names the file, which ties the
    // signature to this version and stops an old signed installer being replayed as a new one.
    let expected = signed_file_entry(platform, version).ok_or(UpdateError::BadSignature)?;
    if !signature
        .trusted_comment()
        .split('\t')
        .any(|part| part == expected)
    {
        return Err(UpdateError::BadSignature);
    }
    let key = PublicKey::from_base64(public_key).map_err(|_| UpdateError::BadSignature)?;
    // Legacy (non pre-hashed) signatures are refused.
    let mut verifier = key
        .verify_stream(&signature)
        .map_err(|_| UpdateError::BadSignature)?;
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        verifier.update(&buf[..n]);
    }
    verifier.finalize().map_err(|_| UpdateError::BadSignature)
}

/// The base64 key line of a minisign `.pub` file (the line after the untrusted comment).
pub fn public_key_from_pub_file(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("untrusted comment:"))
        .map(str::to_string)
}

/// Copies `reader` to `writer`, calling `on_progress` with the bytes copied so far. Fails with
/// [`UpdateError::TooLarge`] as soon as more than `cap` bytes arrive. Returns the byte count.
pub fn copy_capped(
    reader: &mut impl Read,
    writer: &mut impl Write,
    cap: u64,
    mut on_progress: impl FnMut(u64),
) -> Result<u64, UpdateError> {
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(UpdateError::Download(e.to_string())),
        };
        total += n as u64;
        if total > cap {
            return Err(UpdateError::TooLarge);
        }
        writer.write_all(&buf[..n])?;
        on_progress(total);
    }
    Ok(total)
}

/// Saves a download as `<dir>/<file_name>`: the bytes go to `<file_name>.part` first, which is
/// renamed once the whole body arrived, so a cut-off download never leaves a file that looks
/// complete. With `expected_len` (the announced size) a body of another length is a failure.
/// The partial file is removed on any failure.
pub fn store_download(
    reader: &mut impl Read,
    dir: &Path,
    file_name: &str,
    expected_len: Option<u64>,
    cap: u64,
    on_progress: impl FnMut(u64),
) -> Result<PathBuf, UpdateError> {
    let part = dir.join(format!("{file_name}.part"));
    let target = dir.join(file_name);
    let written = (|| {
        let mut file = File::create(&part)?;
        let total = copy_capped(reader, &mut file, cap, on_progress)?;
        file.flush()?;
        file.sync_all()?;
        Ok::<u64, UpdateError>(total)
    })();
    let result = written.and_then(|total| match expected_len {
        Some(expected) if expected != total => Err(UpdateError::Download(format!(
            "received {total} of {expected} bytes"
        ))),
        _ => std::fs::rename(&part, &target).map_err(UpdateError::from),
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result.map(|()| target)
}

/// The name of the download directory for one install attempt.
pub fn update_dir_name(pid: u32, unix_nanos: u128) -> String {
    format!("{UPDATE_DIR_PREFIX}{pid}-{unix_nanos}")
}

/// True for a directory name made by [`update_dir_name`].
pub fn is_update_dir_name(name: &str) -> bool {
    name.strip_prefix(UPDATE_DIR_PREFIX).is_some_and(|rest| {
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '-')
    })
}

/// The leftover download directories of earlier attempts in `temp_dir`.
pub fn stale_update_dirs(temp_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(temp_dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| e.file_name().to_str().is_some_and(is_update_dir_name))
        .map(|e| e.path())
        .collect()
}

/// A path as a comparable string: forward slashes become backslashes, the `\\?\` prefix and
/// trailing separators go, case is ignored (Windows paths).
fn normalize_dir(path: &str) -> String {
    let path = path.trim().replace('/', "\\");
    let path = path.strip_prefix("\\\\?\\").unwrap_or(&path);
    path.trim_end_matches('\\').to_lowercase()
}

/// The directory of the registered uninstaller: the `UninstallString` value is a quoted path
/// to `uninstall.exe`.
pub fn uninstaller_dir(uninstall_string: &str) -> Option<String> {
    let s = uninstall_string.trim();
    let exe = match s.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => s,
    };
    let normalized = normalize_dir(exe);
    let (dir, _) = normalized.rsplit_once('\\')?;
    (!dir.is_empty()).then(|| dir.to_string())
}

/// True when the running executable lives in the directory of the registered uninstaller, i.e.
/// it is the installed copy that the installer would replace.
pub fn is_installed_copy(exe_path: &str, uninstall_string: &str) -> bool {
    let Some(installed) = uninstaller_dir(uninstall_string) else {
        return false;
    };
    let exe = normalize_dir(exe_path);
    exe.rsplit_once('\\')
        .is_some_and(|(dir, _)| dir == installed)
}

/// How an AppImage copy is updated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppImageUpdate {
    /// Replace this file in place.
    Replace(PathBuf),
    /// This copy cannot replace itself: show the notice and open the release page.
    ReleasePage,
}

/// Decides how a Linux copy is updated from the `APPIMAGE` environment value (the path of the
/// running AppImage file, unset for a tar.gz or development copy) and whether its directory
/// accepts a new file next to it (the download is renamed over the old file, which needs that).
/// A Flatpak install (`in_flatpak`) is updated by Flatpak, never by the app itself.
pub fn appimage_update_decision(
    appimage: Option<&str>,
    dir_writable: bool,
    in_flatpak: bool,
) -> AppImageUpdate {
    if in_flatpak {
        return AppImageUpdate::ReleasePage;
    }
    let Some(appimage) = appimage.filter(|p| !p.is_empty()) else {
        return AppImageUpdate::ReleasePage;
    };
    // Unix paths only: an absolute one with a file name after the last separator.
    let named = appimage
        .rsplit_once('/')
        .is_some_and(|(_, name)| !name.is_empty());
    if !appimage.starts_with('/') || !named || !dir_writable {
        return AppImageUpdate::ReleasePage;
    }
    AppImageUpdate::Replace(PathBuf::from(appimage))
}

/// True inside a Flatpak sandbox: `FLATPAK_ID` is set there and `/.flatpak-info` exists.
pub fn running_in_flatpak(flatpak_id: Option<&str>, info_file_exists: bool) -> bool {
    info_file_exists || flatpak_id.is_some_and(|id| !id.is_empty())
}

/// The name the new AppImage is saved under in the directory of `appimage` before it replaces
/// it: hidden, tied to the current file name, the same for every attempt so a crashed one is
/// overwritten by the next.
pub fn appimage_staging_name(appimage: &Path) -> Option<String> {
    let name = appimage.file_name()?.to_str()?;
    Some(format!(".{name}.update"))
}

/// A download progress report for the Update Notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DownloadProgress {
    pub done: u64,
    /// The announced size, when the server sent one.
    pub total: Option<u64>,
}

impl DownloadProgress {
    /// The fraction downloaded in `0.0..=1.0`, `None` without a known size.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total.filter(|t| *t > 0)?;
        Some((self.done as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }

    /// The caption under the progress bar.
    pub fn caption(&self) -> String {
        match (self.total.filter(|t| *t > 0), self.fraction()) {
            (Some(total), _) if self.done >= total => "Verifying\u{2026}".to_string(),
            (Some(total), Some(fraction)) => format!(
                "{} of {} ({}%)",
                megabytes(self.done),
                megabytes(total),
                (fraction * 100.0).floor() as u32
            ),
            _ => format!("{} downloaded", megabytes(self.done)),
        }
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::update_check::UPDATER_PUBLIC_KEY;

    /// The message of the checked-in signature vector.
    const VECTOR_MESSAGE: &[u8] = b"ffxiv-timeline updater test vector\n";
    /// Its signature field, made with the production key; the trusted comment names version 9.9.9.
    const VECTOR_SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIG1pbmlzaWduIHNlY3JldCBrZXkNClJVUk9iMjV4aHY4Rk1uZW1aQ2xwNmc3blNtUUpGdDR5WDdsVmlWdWc0VkhyczY3T3V0b1lQdmZHcklCc0FQckNBejJPMTM1Q3VrSHFqY2JrZXR5Q1p6d24zNzExR3BIRUZnQT0NCnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjE3OTYzOTYwMjUJZmlsZTpGRlhJVi1UaW1lbGluZV85LjkuOV94NjQtc2V0dXAuZXhlCWhhc2hlZA0KNXpYZ0lyZ2NpU2lCNk40RXhKY3ZKWXE1UStJZzlmQXJ2YlZ2eWJuaFJNL0o0SVp0R1JQU0kvMUExakNhT0FvNmNpQ0pYVWZVNldpYm94MEF3azVDRGc9PQ0K";
    /// The public key of minisign upstream (what the retired updater trusted).
    const OTHER_KEY: &str = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";

    /// A throwaway key made for these tests; nothing it signs is trusted anywhere else.
    const TEST_KEY: &str = "RWQY8G+TohpgORGld4+SSeI+DwNcvFfCvUSzIdMi6dYuyWFAUwuPLhKH";
    /// `VECTOR_MESSAGE` signed with the test key, trusted comment naming `FFXIV-Timeline_9.9.9_x64-setup.exe`.
    const SIG_WIN_X64: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRocm93YXdheSB0ZXN0IGtleQpSVVFZOEcrVG9ocGdPZFJzbEo1N01zM05NN3ZWV0hNdDV4bXEyUzI3cnVDbzRHZkpoWDNoVCtLTlFib09YNDBsZG1wREJOWGNVS2I5Um5LUFN1bEljeFhOVzNKRFRiWEUvUW89CnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjE3OTYzOTYwMjUJZmlsZTpGRlhJVi1UaW1lbGluZV85LjkuOV94NjQtc2V0dXAuZXhlCWhhc2hlZAp1c2pWeWJFNThTZWNCcXBERTFoWWQ5WHVNbmZ5aExmM3liR2pENFZabFdtRFAwL29nemMxT2Y2OFZZUVV0aGtuaSthdU0zQjlpRWJKWjgzanc5SEdEUT09Cg==";
    /// `VECTOR_MESSAGE` signed with the test key, trusted comment naming `FFXIV-Timeline_9.9.9_arm64-setup.exe`.
    const SIG_WIN_ARM64: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRocm93YXdheSB0ZXN0IGtleQpSVVFZOEcrVG9ocGdPZFJzbEo1N01zM05NN3ZWV0hNdDV4bXEyUzI3cnVDbzRHZkpoWDNoVCtLTlFib09YNDBsZG1wREJOWGNVS2I5Um5LUFN1bEljeFhOVzNKRFRiWEUvUW89CnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjE3OTYzOTYwMjUJZmlsZTpGRlhJVi1UaW1lbGluZV85LjkuOV9hcm02NC1zZXR1cC5leGUJaGFzaGVkCm8xbzJCZ01mdnNJaWVtbTc2a1UvNWxPRnM5TE8yT0xZdHVacnFHK2VvWkF1R25ZV0ZIb3pYQ0g0MEVTN05QdkZ4UVkvS1NsL1lLUWYvSFYva0JpcEJ3PT0K";
    /// `VECTOR_MESSAGE` signed with the test key, trusted comment naming `FFXIV-Timeline_9.9.9_x86_64.AppImage`.
    const SIG_LINUX_X64: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRocm93YXdheSB0ZXN0IGtleQpSVVFZOEcrVG9ocGdPZFJzbEo1N01zM05NN3ZWV0hNdDV4bXEyUzI3cnVDbzRHZkpoWDNoVCtLTlFib09YNDBsZG1wREJOWGNVS2I5Um5LUFN1bEljeFhOVzNKRFRiWEUvUW89CnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjE3OTYzOTYwMjUJZmlsZTpGRlhJVi1UaW1lbGluZV85LjkuOV94ODZfNjQuQXBwSW1hZ2UJaGFzaGVkCmEzTzRqS05PMUtTN1J2QzUzVHQyeldIWTV5c1BoN0grY3ZYRGEyNnA1cENQM3l0UW1MdkJ0QzQyTXhMVmlMcFVVMEpSTGN1dkZtN1ZiWHNFNGE4TkN3PT0K";
    /// `VECTOR_MESSAGE` signed with the test key, trusted comment naming `FFXIV-Timeline_9.9.9_aarch64.AppImage`.
    const SIG_LINUX_ARM64: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRocm93YXdheSB0ZXN0IGtleQpSVVFZOEcrVG9ocGdPZFJzbEo1N01zM05NN3ZWV0hNdDV4bXEyUzI3cnVDbzRHZkpoWDNoVCtLTlFib09YNDBsZG1wREJOWGNVS2I5Um5LUFN1bEljeFhOVzNKRFRiWEUvUW89CnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjE3OTYzOTYwMjUJZmlsZTpGRlhJVi1UaW1lbGluZV85LjkuOV9hYXJjaDY0LkFwcEltYWdlCWhhc2hlZAp3TDk5UjExNmdTQzJCR3lDbkJnMS9QNGNrMmJDWVEzR3JiYTNxSDV6ZUwvajVvQ3JNZGRwV1ZEU2pxUDlqU1BOajZZY1J0TmIxaVVRd0RwMGQwOFZEQT09Cg==";

    fn write_message(dir: &Path, bytes: &[u8]) -> PathBuf {
        let path = dir.join("installer.exe");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn the_production_key_verifies_the_signed_vector() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_message(dir.path(), VECTOR_MESSAGE);
        verify_installer_for(
            &path,
            VECTOR_SIGNATURE,
            "windows-x86_64",
            "9.9.9",
            UPDATER_PUBLIC_KEY,
        )
        .unwrap();
    }

    #[test]
    fn a_changed_file_fails_verification() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = VECTOR_MESSAGE.to_vec();
        bytes[3] ^= 1;
        let path = write_message(dir.path(), &bytes);
        let result = verify_installer_for(
            &path,
            VECTOR_SIGNATURE,
            "windows-x86_64",
            "9.9.9",
            UPDATER_PUBLIC_KEY,
        );
        assert!(matches!(result, Err(UpdateError::BadSignature)));
    }

    #[test]
    fn a_truncated_or_extended_file_fails_verification() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_message(dir.path(), &VECTOR_MESSAGE[..20]);
        assert!(matches!(
            verify_installer_for(
                &path,
                VECTOR_SIGNATURE,
                "windows-x86_64",
                "9.9.9",
                UPDATER_PUBLIC_KEY
            ),
            Err(UpdateError::BadSignature)
        ));
        let mut longer = VECTOR_MESSAGE.to_vec();
        longer.push(b'!');
        let path = write_message(dir.path(), &longer);
        assert!(matches!(
            verify_installer_for(
                &path,
                VECTOR_SIGNATURE,
                "windows-x86_64",
                "9.9.9",
                UPDATER_PUBLIC_KEY
            ),
            Err(UpdateError::BadSignature)
        ));
    }

    #[test]
    fn another_key_fails_verification() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_message(dir.path(), VECTOR_MESSAGE);
        let result = verify_installer_for(
            &path,
            VECTOR_SIGNATURE,
            "windows-x86_64",
            "9.9.9",
            OTHER_KEY,
        );
        assert!(matches!(result, Err(UpdateError::BadSignature)));
    }

    #[test]
    fn a_signature_for_another_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_message(dir.path(), VECTOR_MESSAGE);
        for version in ["9.9.8", "1.3.0", "9.9.9-rc.1", ""] {
            let result = verify_installer_for(
                &path,
                VECTOR_SIGNATURE,
                "windows-x86_64",
                version,
                UPDATER_PUBLIC_KEY,
            );
            assert!(
                matches!(result, Err(UpdateError::BadSignature)),
                "version {version:?}"
            );
        }
    }

    #[test]
    fn malformed_signatures_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_message(dir.path(), VECTOR_MESSAGE);
        let b64 = base64::engine::general_purpose::STANDARD;
        for signature in [
            "",
            "   ",
            "not base64 !!",
            &b64.encode("not a minisig file"),
            &b64.encode([0xff, 0xfe, 0x00]),
        ] {
            let result = verify_installer_for(
                &path,
                signature,
                "windows-x86_64",
                "9.9.9",
                UPDATER_PUBLIC_KEY,
            );
            assert!(
                matches!(result, Err(UpdateError::BadSignature)),
                "signature {signature:?}"
            );
        }
        let result = verify_installer_for(
            &path,
            VECTOR_SIGNATURE,
            "windows-x86_64",
            "9.9.9",
            "not a key",
        );
        assert!(matches!(result, Err(UpdateError::BadSignature)));
    }

    #[test]
    fn a_missing_file_is_an_io_error_not_a_pass() {
        let dir = tempfile::tempdir().unwrap();
        let result = verify_installer_for(
            &dir.path().join("missing.exe"),
            VECTOR_SIGNATURE,
            "windows-x86_64",
            "9.9.9",
            UPDATER_PUBLIC_KEY,
        );
        assert!(matches!(result, Err(UpdateError::Io(_))));
    }

    #[test]
    fn the_key_line_is_read_from_a_pub_file() {
        let pub_file = "untrusted comment: minisign public key 3205FF86716E6F4E\r\nRWROb25xhv8FMqFQ3XbSNwgGNJ//FwJXGGPT+tcamcNGNLDTaYBXEzf2\r\n";
        assert_eq!(
            public_key_from_pub_file(pub_file).as_deref(),
            Some(UPDATER_PUBLIC_KEY)
        );
        assert_eq!(public_key_from_pub_file("untrusted comment: x\n"), None);
    }

    #[test]
    fn a_download_is_saved_under_its_name_and_reports_progress() {
        let dir = tempfile::tempdir().unwrap();
        let body = vec![7u8; 200_000];
        let mut seen = Vec::new();
        let path = store_download(
            &mut body.as_slice(),
            dir.path(),
            "setup.exe",
            Some(body.len() as u64),
            MAX_INSTALLER_BYTES,
            |n| seen.push(n),
        )
        .unwrap();
        assert_eq!(path, dir.path().join("setup.exe"));
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert!(!dir.path().join("setup.exe.part").exists());
        assert_eq!(seen.last(), Some(&200_000));
        assert!(seen.windows(2).all(|w| w[0] < w[1]), "monotonic");
    }

    /// A reader that delivers some bytes and then fails, like a dropped connection.
    struct CutOff(usize);
    impl Read for CutOff {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                return Err(io::Error::new(io::ErrorKind::ConnectionReset, "reset"));
            }
            let n = self.0.min(buf.len()).min(10);
            buf[..n].fill(1);
            self.0 -= n;
            Ok(n)
        }
    }

    #[test]
    fn a_cut_off_download_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let result = store_download(
            &mut CutOff(50),
            dir.path(),
            "setup.exe",
            None,
            MAX_INSTALLER_BYTES,
            |_| {},
        );
        assert!(matches!(result, Err(UpdateError::Download(_))));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_body_shorter_than_announced_is_a_failed_download() {
        let dir = tempfile::tempdir().unwrap();
        let body = [1u8; 100];
        let result = store_download(
            &mut body.as_slice(),
            dir.path(),
            "setup.exe",
            Some(150),
            MAX_INSTALLER_BYTES,
            |_| {},
        );
        assert!(matches!(result, Err(UpdateError::Download(_))));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_download_over_the_cap_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let body = vec![1u8; 1000];
        let result = store_download(
            &mut body.as_slice(),
            dir.path(),
            "setup.exe",
            None,
            999,
            |_| {},
        );
        assert!(matches!(result, Err(UpdateError::TooLarge)));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        let ok = store_download(
            &mut body.as_slice(),
            dir.path(),
            "setup.exe",
            None,
            1000,
            |_| {},
        );
        assert!(ok.is_ok());
    }

    #[test]
    fn a_corrupted_download_is_saved_but_never_passes_verification() {
        // The bytes arrive in full (the length matches) but one is wrong.
        let dir = tempfile::tempdir().unwrap();
        let mut body = VECTOR_MESSAGE.to_vec();
        body[10] ^= 0x20;
        let path = store_download(
            &mut body.as_slice(),
            dir.path(),
            "setup.exe",
            Some(body.len() as u64),
            MAX_INSTALLER_BYTES,
            |_| {},
        )
        .unwrap();
        let result = verify_installer_for(
            &path,
            VECTOR_SIGNATURE,
            "windows-x86_64",
            "9.9.9",
            UPDATER_PUBLIC_KEY,
        );
        assert!(matches!(result, Err(UpdateError::BadSignature)));
    }

    #[test]
    fn update_directories_are_recognised_by_name() {
        let name = update_dir_name(4242, 1_796_396_025_000_000_000);
        assert_eq!(name, "ffxiv-timeline-update-4242-1796396025000000000");
        assert!(is_update_dir_name(&name));
        assert!(!is_update_dir_name("ffxiv-timeline-update-"));
        assert!(!is_update_dir_name("ffxiv-timeline-update-x1"));
        assert!(!is_update_dir_name("other-4242-1"));
        assert!(!is_update_dir_name("ffxiv-timeline"));
    }

    #[test]
    fn only_update_directories_are_stale() {
        let temp = tempfile::tempdir().unwrap();
        let stale = temp.path().join(update_dir_name(1, 2));
        std::fs::create_dir(&stale).unwrap();
        std::fs::create_dir(temp.path().join("other")).unwrap();
        std::fs::write(temp.path().join(update_dir_name(3, 4)), b"a file").unwrap();
        assert_eq!(stale_update_dirs(temp.path()), vec![stale]);
        assert!(stale_update_dirs(&temp.path().join("missing")).is_empty());
    }

    #[test]
    fn the_installed_copy_is_found_by_the_uninstaller_directory() {
        let uninstall = r#""C:\Users\Me\AppData\Local\FFXIV Timeline\uninstall.exe""#;
        assert_eq!(
            uninstaller_dir(uninstall).as_deref(),
            Some(r"c:\users\me\appdata\local\ffxiv timeline")
        );
        assert!(is_installed_copy(
            r"C:\Users\Me\AppData\Local\FFXIV Timeline\ffxiv-timeline.exe",
            uninstall
        ));
        // Case, separators and the verbatim prefix of a canonicalized path do not matter.
        assert!(is_installed_copy(
            r"\\?\c:\users\me\appdata\local\ffxiv timeline\FFXIV-Timeline.exe",
            uninstall
        ));
        assert!(is_installed_copy(
            "C:/Users/Me/AppData/Local/FFXIV Timeline/ffxiv-timeline.exe",
            uninstall
        ));
        // A portable copy, a development build and a sibling folder are not the installed copy.
        assert!(!is_installed_copy(
            r"C:\Tools\ffxiv-timeline.exe",
            uninstall
        ));
        assert!(!is_installed_copy(
            r"C:\Users\Me\AppData\Local\FFXIV Timeline\sub\ffxiv-timeline.exe",
            uninstall
        ));
        assert!(!is_installed_copy(
            r"C:\Users\Me\AppData\Local\FFXIV Timeline 2\ffxiv-timeline.exe",
            uninstall
        ));
        // Without a registered uninstaller nothing is installed.
        assert!(!is_installed_copy(r"C:\Tools\ffxiv-timeline.exe", ""));
        assert!(!is_installed_copy(r"C:\Tools\ffxiv-timeline.exe", "\"\""));
    }

    #[test]
    fn an_unquoted_uninstall_string_works_too() {
        assert!(is_installed_copy(
            r"C:\App\ffxiv-timeline.exe",
            r"C:\App\uninstall.exe"
        ));
    }

    #[test]
    fn progress_is_reported_as_a_fraction_and_a_caption() {
        let p = DownloadProgress {
            done: 5 * 1024 * 1024,
            total: Some(10 * 1024 * 1024),
        };
        assert_eq!(p.fraction(), Some(0.5));
        assert_eq!(p.caption(), "5.0 MB of 10.0 MB (50%)");
        let done = DownloadProgress {
            done: 10,
            total: Some(10),
        };
        assert_eq!(done.fraction(), Some(1.0));
        assert_eq!(done.caption(), "Verifying\u{2026}");
        let unknown = DownloadProgress {
            done: 3 * 1024 * 1024 / 2,
            total: None,
        };
        assert_eq!(unknown.fraction(), None);
        assert_eq!(unknown.caption(), "1.5 MB downloaded");
        let zero = DownloadProgress {
            done: 0,
            total: Some(0),
        };
        assert_eq!(zero.fraction(), None);
    }

    const PLATFORM_VECTORS: [(&str, &str); 4] = [
        ("windows-x86_64", SIG_WIN_X64),
        ("windows-aarch64", SIG_WIN_ARM64),
        ("linux-x86_64", SIG_LINUX_X64),
        ("linux-aarch64", SIG_LINUX_ARM64),
    ];

    #[test]
    fn every_platform_accepts_only_its_own_signed_asset_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_message(dir.path(), VECTOR_MESSAGE);
        for (platform, signature) in PLATFORM_VECTORS {
            verify_installer_for(&path, signature, platform, "9.9.9", TEST_KEY)
                .unwrap_or_else(|e| panic!("{platform}: {e}"));
            // The trusted comment names one file: no other platform, version or key matches.
            for (other, _) in PLATFORM_VECTORS.iter().filter(|(p, _)| *p != platform) {
                let result = verify_installer_for(&path, signature, other, "9.9.9", TEST_KEY);
                assert!(
                    matches!(result, Err(UpdateError::BadSignature)),
                    "{platform} signature accepted as {other}"
                );
            }
            let result = verify_installer_for(&path, signature, platform, "9.9.8", TEST_KEY);
            assert!(matches!(result, Err(UpdateError::BadSignature)));
            let result =
                verify_installer_for(&path, signature, platform, "9.9.9", UPDATER_PUBLIC_KEY);
            assert!(
                matches!(result, Err(UpdateError::BadSignature)),
                "{platform}"
            );
        }
    }

    #[test]
    fn an_unknown_platform_never_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_message(dir.path(), VECTOR_MESSAGE);
        let result =
            verify_installer_for(&path, SIG_LINUX_X64, "freebsd-x86_64", "9.9.9", TEST_KEY);
        assert!(matches!(result, Err(UpdateError::BadSignature)));
    }

    #[test]
    fn a_tampered_linux_asset_fails_verification() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = VECTOR_MESSAGE.to_vec();
        bytes[0] ^= 1;
        let path = write_message(dir.path(), &bytes);
        let result = verify_installer_for(&path, SIG_LINUX_X64, "linux-x86_64", "9.9.9", TEST_KEY);
        assert!(matches!(result, Err(UpdateError::BadSignature)));
    }

    #[test]
    fn the_installer_check_uses_this_builds_platform() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_message(dir.path(), VECTOR_MESSAGE);
        let (_, signature) = PLATFORM_VECTORS
            .iter()
            .find(|(p, _)| *p == UPDATE_PLATFORM)
            .unwrap();
        verify_installer(&path, signature, "9.9.9", TEST_KEY).unwrap();
    }

    #[test]
    fn an_appimage_with_a_writable_directory_replaces_itself() {
        assert_eq!(
            appimage_update_decision(Some("/home/me/Apps/FFXIV-Timeline.AppImage"), true, false),
            AppImageUpdate::Replace(PathBuf::from("/home/me/Apps/FFXIV-Timeline.AppImage"))
        );
        // A renamed file is still the running AppImage.
        assert_eq!(
            appimage_update_decision(Some("/opt/Timeline App"), true, false),
            AppImageUpdate::Replace(PathBuf::from("/opt/Timeline App"))
        );
    }

    #[test]
    fn everything_else_gets_the_release_page() {
        let page = AppImageUpdate::ReleasePage;
        // Not started from an AppImage (tar.gz, development build).
        assert_eq!(appimage_update_decision(None, true, false), page);
        assert_eq!(appimage_update_decision(Some(""), true, false), page);
        assert_eq!(appimage_update_decision(Some("   "), true, false), page);
        // The value is taken verbatim, never trimmed into a different path.
        assert_eq!(
            appimage_update_decision(Some(" /opt/timeline "), true, false),
            page
        );
        // Read-only directory.
        assert_eq!(
            appimage_update_decision(Some("/usr/bin/x.AppImage"), false, false),
            page
        );
        // Relative or directory-less paths cannot be trusted to point at the running file.
        assert_eq!(
            appimage_update_decision(Some("x.AppImage"), true, false),
            page
        );
        assert_eq!(
            appimage_update_decision(Some("./x.AppImage"), true, false),
            page
        );
        assert_eq!(appimage_update_decision(Some("/"), true, false), page);
    }

    #[test]
    fn the_staging_file_is_hidden_and_next_to_the_appimage() {
        assert_eq!(
            appimage_staging_name(Path::new("/home/me/Apps/FFXIV-Timeline.AppImage")).as_deref(),
            Some(".FFXIV-Timeline.AppImage.update")
        );
        assert_eq!(appimage_staging_name(Path::new("/")), None);
    }

    #[test]
    fn every_failure_has_a_message_that_says_what_happened() {
        assert!(UpdateError::BadSignature
            .user_message()
            .contains("signature"));
        assert!(UpdateError::Download(String::new())
            .user_message()
            .contains("download"));
        assert!(UpdateError::TooLarge.user_message().contains("download"));
        let io = || io::Error::other("x");
        assert!(UpdateError::Io(io()).user_message().contains("saved"));
        assert!(UpdateError::Launch(io()).user_message().contains("started"));
    }
}
