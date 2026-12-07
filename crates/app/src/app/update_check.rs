//! The start-up check for a newer release.
//!
//! On a background thread it reads the update manifest (`latest.json`) of the latest
//! published release of the project repository and hands a newer version to
//! `AppState::found_update`, which opens the Update Notice unless that version was
//! declined (the once-per-version rule) and otherwise leaves the menu-bar "Update
//! available" button (the Deferred Update). Every failure is silent: offline start-ups
//! just show no Notice. The install itself is `update_install`.
//!
//! The check never touches the network when a development switch is set
//! (`FFXIV_TIMELINE_OFFSCREEN`, `FFXIV_TIMELINE_DATA_DIR`), so test runs cannot hit it by
//! accident. Two switches read a local file instead (always allowed):
//!
//! * `FFXIV_TIMELINE_FAKE_RELEASE=<path>` reads a manifest (or a bare `{"tag_name": ..,
//!   "body": ..}` document) from a file; it only shows the Notice.
//! * `FFXIV_TIMELINE_UPDATE_TEST_DIR=<dir>` runs the whole update against a local folder:
//!   `latest.json` is the manifest, `test.pub` the minisign public key that replaces the
//!   embedded one, and an installer named in the manifest by bare file name is read from
//!   the folder (an `http://127.0.0.1` URL is downloaded). That copy also counts as
//!   installed, so "Install and restart" runs the full flow.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::App;

use ffxiv_timeline_core::logic::{
    modal_state::PendingUpdate,
    update_check::{
        is_newer, parse_fake_release, parse_manifest, parse_manifest_with, Release,
        MAX_MANIFEST_BYTES, UPDATE_MANIFEST_URL,
    },
    update_install::public_key_from_pub_file,
};

use crate::app::{state::AppState, update_install::remove_stale_downloads};

/// The running version (the workspace package version).
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// How long the manifest request may take before the check is abandoned.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a connection may take to be established (the check and the download).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long to wait for the app data (the declined version) to finish loading.
const LOAD_WAIT: Duration = Duration::from_secs(10);

/// The environment variable of the local test setup (see the module docs).
pub const TEST_DIR_VAR: &str = "FFXIV_TIMELINE_UPDATE_TEST_DIR";

/// The local test setup: the folder and the public key that stands in for the embedded one.
#[derive(Clone, Debug)]
pub struct TestSetup {
    pub dir: PathBuf,
    pub public_key: String,
}

/// The test setup selected by [`TEST_DIR_VAR`]; `None` when the variable is not set or the
/// folder has no usable `test.pub`.
pub fn test_setup() -> Option<TestSetup> {
    let dir = PathBuf::from(std::env::var_os(TEST_DIR_VAR)?);
    let public_key =
        public_key_from_pub_file(&std::fs::read_to_string(dir.join("test.pub")).ok()?)?;
    Some(TestSetup { dir, public_key })
}

/// An installer URL the test setup accepts: a bare file name in the folder, or a loopback
/// HTTP address.
pub fn test_url_allowed(url: &str) -> bool {
    url.starts_with("http://127.0.0.1:")
        || url.starts_with("http://localhost:")
        || (!url.is_empty() && !url.contains(['/', '\\', ':']))
}

/// The TLS stack of the update flow: the system one on Windows, rustls elsewhere.
#[cfg(windows)]
const TLS_PROVIDER: ureq::tls::TlsProvider = ureq::tls::TlsProvider::NativeTls;
#[cfg(not(windows))]
const TLS_PROVIDER: ureq::tls::TlsProvider = ureq::tls::TlsProvider::Rustls;

/// The HTTP client of the update flow: redirects followed, `overall` as the limit for a whole
/// request.
pub fn http_agent(overall: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(TLS_PROVIDER)
                .build(),
        )
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(overall))
        .user_agent(format!("ffxiv-timeline/{CURRENT_VERSION}"))
        .build()
        .into()
}

/// Where the manifest comes from.
enum Source {
    Fake(PathBuf),
    Test(TestSetup),
    Network,
}

fn source() -> Option<Source> {
    if let Some(path) = std::env::var_os("FFXIV_TIMELINE_FAKE_RELEASE") {
        return Some(Source::Fake(PathBuf::from(path)));
    }
    if std::env::var_os(TEST_DIR_VAR).is_some() {
        return test_setup().map(Source::Test);
    }
    let dev_switch = std::env::var_os("FFXIV_TIMELINE_OFFSCREEN").is_some()
        || std::env::var_os("FFXIV_TIMELINE_DATA_DIR").is_some();
    (!dev_switch).then_some(Source::Network)
}

/// The manifest as text, `None` on any failure.
fn fetch(source: &Source) -> Option<String> {
    match source {
        Source::Fake(path) => std::fs::read_to_string(path).ok(),
        Source::Test(setup) => std::fs::read_to_string(setup.dir.join("latest.json")).ok(),
        Source::Network => http_agent(REQUEST_TIMEOUT)
            .get(UPDATE_MANIFEST_URL)
            .call()
            .ok()?
            .body_mut()
            .with_config()
            .limit(MAX_MANIFEST_BYTES as u64)
            .read_to_string()
            .ok(),
    }
}

/// The release to announce: the manifest's release, when it is newer than this build.
fn newer_release(source: &Source, json: &str) -> Option<Release> {
    let release = match source {
        Source::Fake(_) => parse_fake_release(json),
        Source::Test(_) => parse_manifest_with(json, test_url_allowed),
        Source::Network => parse_manifest(json),
    };
    release.filter(|release| is_newer(&release.version, CURRENT_VERSION))
}

/// Called once from `main` after `AppState::init`. Fire-and-forget.
pub fn start(cx: &mut App) {
    let Some(source) = source() else {
        return;
    };
    cx.spawn(async move |cx| {
        let release = cx
            .background_executor()
            .spawn(async move {
                let release = fetch(&source).and_then(|json| newer_release(&source, &json));
                if matches!(source, Source::Network | Source::Test(_)) {
                    // An earlier update may have left its download behind.
                    remove_stale_downloads();
                }
                release
            })
            .await;
        let Some(release) = release else {
            return;
        };
        let state = cx.update(|cx| AppState::get(cx));
        // The declined version is loaded as part of the initial load, so wait for it.
        let start = Instant::now();
        while !cx.update(|cx| state.read(cx).loaded()) {
            if start.elapsed() > LOAD_WAIT {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
        let pending = PendingUpdate {
            version: release.version,
            body: release.body,
            download_url: release.download_url,
            signature: release.signature,
        };
        state.update(cx, |s, cx| s.found_update(pending, cx));
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffxiv_timeline_core::logic::update_check::{expected_asset_name, UPDATE_PLATFORM};

    fn manifest(version: &str, url: &str) -> String {
        format!(
            r#"{{"version":"{version}","notes":"notes","platforms":{{"{UPDATE_PLATFORM}":{{"signature":"c2ln","url":"{url}"}}}}}}"#
        )
    }

    /// The repository URL of this platform's asset for 99.0.0.
    fn repo_url() -> String {
        format!(
            "https://github.com/david-dorner/ffxiv-timeline-reborn/releases/download/v99.0.0/{}",
            expected_asset_name(UPDATE_PLATFORM, "99.0.0").unwrap()
        )
    }

    /// A bare file name with the extension of this platform's asset.
    fn stand_in() -> String {
        let name = expected_asset_name(UPDATE_PLATFORM, "99.0.0").unwrap();
        format!("stand-in{}", &name[name.rfind('.').unwrap()..])
    }

    #[test]
    fn only_a_newer_release_is_announced() {
        let network = Source::Network;
        assert!(newer_release(&network, &manifest("99.0.0", &repo_url())).is_some());
        assert_eq!(
            newer_release(&network, &manifest("99.0.0", &repo_url()))
                .unwrap()
                .body,
            "notes"
        );
        assert!(newer_release(&network, &manifest(CURRENT_VERSION, &repo_url())).is_none());
        assert!(newer_release(&network, &manifest("0.0.1", &repo_url())).is_none());
        assert!(newer_release(&network, "not json").is_none());
    }

    #[test]
    fn the_network_only_trusts_installers_of_the_repository() {
        let elsewhere = manifest("99.0.0", &format!("https://example.com/{}", stand_in()));
        assert!(newer_release(&Source::Network, &elsewhere).is_none());
        assert!(newer_release(&Source::Fake(PathBuf::new()), &elsewhere).is_some());
    }

    #[test]
    fn the_test_setup_accepts_local_installers_only() {
        assert!(test_url_allowed("stand-in.exe"));
        assert!(test_url_allowed("stand-in.AppImage"));
        assert!(test_url_allowed("http://127.0.0.1:8123/stand-in.exe"));
        assert!(test_url_allowed("http://localhost:8123/stand-in.exe"));
        assert!(!test_url_allowed(""));
        assert!(!test_url_allowed(&repo_url()));
        assert!(!test_url_allowed("https://127.0.0.1:8123/a.exe"));
        assert!(!test_url_allowed("..\\stand-in.exe"));
        assert!(!test_url_allowed("C:\\stand-in.exe"));
        let setup = TestSetup {
            dir: PathBuf::new(),
            public_key: String::new(),
        };
        assert!(newer_release(&Source::Test(setup), &manifest("99.0.0", &stand_in())).is_some());
    }

    /// Network smoke test (`cargo test -p ffxiv-timeline -- --ignored live_manifest`): once a
    /// release is published, the manifest answers over TLS with a document `parse_manifest`
    /// accepts.
    #[test]
    #[ignore = "needs network access and a published release"]
    fn live_manifest_answers() {
        let json = fetch(&Source::Network).expect("the manifest answered");
        let release = parse_manifest(&json).expect("a usable manifest");
        eprintln!(
            "latest release: {} ({} chars of notes)",
            release.version,
            release.body.len()
        );
    }
}
