//! Signed self-update (docs/e2e-design.md section 10): `tauri-plugin-updater` reads `latest.json` from the public
//! releases repo, and only an artifact signed with the easyPrax minisign key (public key in tauri.conf.json, which
//! also requires the signature to name the announced version) is ever installed. Everything runs here in Rust:
//! the webview gets no updater permission and no network access, it only calls `update_check`, `update_install`
//! and `update_status` through the one `core` command.
//!
//! Nothing installs without the user's click: `update_install` downloads, verifies, locks the vault through the
//! core's normal lock path, installs and restarts. On Windows the NSIS installer ends the app itself.
//!
//! Channels: every device reads the stable feed (`releases/latest`, which GitHub never points at a prerelease) and
//! takes only final versions from it. A device with the hidden rc switch on (file `channel` = `rc` in the app data
//! dir, which survives updates) also reads the rc feed, a file on the releases repo's main branch that
//! `release.sh` rewrites on every rc and every final, and takes the higher of the two (semver: x.y.z-rc.N <
//! x.y.z, so rc devices move onto the final by themselves). Both feeds are signed the same way.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use easyprax_core::{Core, CoreError};
use serde_json::{json, Value};
use tauri::utils::platform::bundle_type;
use tauri::utils::config::BundleType;
use semver::Version;
use tauri::AppHandle;
use tauri_plugin_updater::{Update, UpdaterExt};

/// The rc feed (the stable one is `plugins.updater.endpoints` in tauri.conf.json). A file on the main branch, not a
/// release asset: a commit replaces it atomically (re-uploading an asset leaves a moment without it), and a fixed
/// release for it would itself have to be a prerelease, which would trigger the installer tests. raw.githubusercontent
/// caches up to 5 minutes, which is fine for a daily check.
pub const RC_FEED: &str = "https://raw.githubusercontent.com/stemiwe/easyprax-releases/main/channel/latest-rc.json";
/// Name of the switch file in the app data dir; content `rc` = rc channel, anything else or missing = stable.
pub const CHANNEL_FILE: &str = "channel";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Rc,
}

impl Channel {
    pub fn name(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Rc => "rc",
        }
    }

    pub fn parse(s: &str) -> Option<Channel> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "stable" => Some(Channel::Stable),
            "rc" => Some(Channel::Rc),
            _ => None,
        }
    }
}

/// The device's channel; stable unless the file says exactly `rc` (case and whitespace ignored).
pub fn read_channel(dir: &Path) -> Channel {
    match std::fs::read_to_string(dir.join(CHANNEL_FILE)) {
        Ok(s) if Channel::parse(&s) == Some(Channel::Rc) => Channel::Rc,
        _ => Channel::Stable,
    }
}

/// rc writes the file, stable removes it (stable is the default, so a missing file is the normal case).
pub fn write_channel(dir: &Path, channel: Channel) -> std::io::Result<()> {
    let path = dir.join(CHANNEL_FILE);
    match channel {
        Channel::Rc => {
            std::fs::create_dir_all(dir)?;
            std::fs::write(path, "rc\n")
        }
        Channel::Stable => match std::fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
    }
}

/// Stable feed: a final version newer than the running one. Never a prerelease, even if one were announced there by
/// mistake; a device running an rc moves on to the final of that version (rc < final).
pub fn stable_accepts(current: &Version, offered: &Version) -> bool {
    offered.pre.is_empty() && offered > current
}

/// rc feed: anything newer, prerelease or final. Never a downgrade, also not to an older rc.
pub fn rc_accepts(current: &Version, offered: &Version) -> bool {
    offered > current
}

/// rc devices ask both feeds and take the higher version. One feed failing (offline, rc feed not there yet) does not
/// hide what the other found; only when both fail is it an error (the stable feed's).
pub fn choose<T, E>(
    stable: Result<Option<T>, E>,
    rc: Result<Option<T>, E>,
    version: impl Fn(&T) -> Option<Version>,
) -> Result<Option<T>, E> {
    match (stable, rc) {
        (Ok(Some(a)), Ok(Some(b))) => Ok(Some(if version(&b) > version(&a) { b } else { a })),
        (Ok(a), Ok(b)) => Ok(a.or(b)),
        (Ok(a), Err(_)) => Ok(a),
        (Err(_), Ok(b)) => Ok(b),
        (Err(e), Err(_)) => Err(e),
    }
}

#[derive(Default)]
struct Inner {
    data_dir: Option<PathBuf>,
    pending: Option<Update>,
    /// "idle" | "downloading" | "installing" | "error"
    phase: &'static str,
    downloaded: u64,
    total: Option<u64>,
    error: String,
}

#[derive(Default)]
pub struct UpdateState(Mutex<Inner>);

fn fail(message: impl Into<String>) -> CoreError {
    CoreError { code: "update_failed".into(), message: message.into() }
}

/// Only an installed AppImage or NSIS build can replace itself. A .deb would need root (pkexec) and a separate
/// package in the release; dev builds have no bundle to replace.
fn installable() -> bool {
    !cfg!(debug_assertions) && matches!(bundle_type(), Some(BundleType::AppImage) | Some(BundleType::Nsis))
}

fn reason(e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error as E;
    match e {
        E::Reqwest(_) | E::Network(_) => "Der Update-Server ist nicht erreichbar (offline?).".into(),
        E::ReleaseNotFound => "Es ist noch keine Version veröffentlicht.".into(),
        E::Minisign(_) | E::Base64(_) | E::SignatureUtf8(_) | E::SignedVersionMismatch { .. } | E::MissingSignedVersion => {
            "Die Signatur des Updates ist ungültig; es wurde nicht installiert.".into()
        }
        other => format!("Fehler beim Update: {other}"),
    }
}

impl UpdateState {
    /// Called once at startup with the app data dir (the one the core uses, `EASYPRAX_DATA_DIR` included).
    pub fn set_data_dir(&self, dir: PathBuf) {
        self.0.lock().unwrap().data_dir = Some(dir);
    }

    fn channel(&self) -> Channel {
        self.0.lock().unwrap().data_dir.as_deref().map(read_channel).unwrap_or(Channel::Stable)
    }

    fn set_channel(&self, channel: Channel) -> Result<Value, CoreError> {
        let mut s = self.0.lock().unwrap();
        if matches!(s.phase, "downloading" | "installing") {
            return Err(fail("Ein Update wird gerade installiert."));
        }
        let dir = s.data_dir.clone().ok_or_else(|| fail("Kein Datenordner."))?;
        write_channel(&dir, channel).map_err(|e| fail(format!("Der Kanal konnte nicht gespeichert werden: {e}")))?;
        // what an earlier check found may belong to the other channel
        s.pending = None;
        Ok(json!({ "channel": channel.name() }))
    }

    fn status(&self) -> Value {
        let s = self.0.lock().unwrap();
        json!({
            "phase": if s.phase.is_empty() { "idle" } else { s.phase },
            "downloaded": s.downloaded,
            "total": s.total,
            "error": s.error,
        })
    }
}

pub async fn dispatch(
    app: &AppHandle,
    state: &Arc<UpdateState>,
    core: &Arc<Core>,
    cmd: &str,
    args: &Value,
) -> Result<Value, CoreError> {
    match cmd {
        "update_status" => Ok(state.status()),
        "update_channel" => Ok(json!({ "channel": state.channel().name() })),
        "update_channel_set" => {
            let unlocked = core
                .dispatch("app_state", json!({}))
                .map(|s| s["stage"] == "unlocked")
                .unwrap_or(false);
            if !unlocked {
                return Err(CoreError { code: "locked".into(), message: "Die Anwendung ist gesperrt.".into() });
            }
            let channel = args["channel"].as_str().and_then(Channel::parse).ok_or_else(|| CoreError {
                code: "invalid".into(),
                message: "Unbekannter Kanal.".into(),
            })?;
            state.set_channel(channel)
        }
        "update_check" => check(app, state).await,
        "update_install" => install(app, state, core),
        _ => Err(CoreError { code: "unknown_command".into(), message: format!("Unbekannter Befehl {cmd}") }),
    }
}

async fn check(app: &AppHandle, state: &Arc<UpdateState>) -> Result<Value, CoreError> {
    let current = app.package_info().version.to_string();
    {
        let s = state.0.lock().unwrap();
        if matches!(s.phase, "downloading" | "installing") {
            return Err(fail("Ein Update wird gerade installiert."));
        }
    }
    let channel = state.channel();
    // the stable feed is the endpoint in tauri.conf.json; the signature check (pubkey, requireSignedVersion) is the
    // same for both feeds
    let stable = app
        .updater_builder()
        .timeout(Duration::from_secs(30))
        .version_comparator(|current, release| stable_accepts(&current, &release.version))
        .build()
        .map_err(|e| fail(reason(&e)))?;
    let found = match channel {
        Channel::Stable => stable.check().await,
        Channel::Rc => {
            let rc = app
                .updater_builder()
                .timeout(Duration::from_secs(30))
                .endpoints(vec![RC_FEED.parse().expect("RC_FEED is a valid URL")])
                .and_then(|b| b.version_comparator(|current, release| rc_accepts(&current, &release.version)).build())
                .map_err(|e| fail(reason(&e)))?;
            let from_stable = stable.check().await;
            let from_rc = rc.check().await;
            choose(from_stable, from_rc, |u: &Update| Version::parse(&u.version).ok())
        }
    }
    .map_err(|e| fail(reason(&e)))?;
    let answer = match &found {
        None => json!({ "current": current, "channel": channel.name(), "available": null }),
        Some(u) => json!({
            "current": current,
            "channel": channel.name(),
            "available": {
                "version": u.version,
                "prerelease": Version::parse(&u.version).map(|v| !v.pre.is_empty()).unwrap_or(false),
                "notes": u.body.clone().unwrap_or_default(),
                "date": u.date.map(|d| d.date().to_string()),
                "installable": installable(),
            }
        }),
    };
    let mut s = state.0.lock().unwrap();
    s.pending = found;
    s.phase = "idle";
    s.error.clear();
    Ok(answer)
}

fn install(app: &AppHandle, state: &Arc<UpdateState>, core: &Arc<Core>) -> Result<Value, CoreError> {
    if !installable() {
        return Err(fail("Diese Installation kann sich nicht selbst aktualisieren; bitte das neue Paket installieren."));
    }
    let update = {
        let mut s = state.0.lock().unwrap();
        if matches!(s.phase, "downloading" | "installing") {
            return Ok(json!({}));
        }
        let update = s.pending.clone().ok_or_else(|| fail("Zuerst nach Updates suchen."))?;
        s.phase = "downloading";
        s.downloaded = 0;
        s.total = None;
        s.error.clear();
        update
    };
    let (app, state, core) = (app.clone(), state.clone(), core.clone());
    tauri::async_runtime::spawn(async move {
        let progress = state.clone();
        let result = update
            .download(
                move |chunk, total| {
                    let mut s = progress.0.lock().unwrap();
                    s.downloaded += chunk as u64;
                    s.total = total;
                },
                || {},
            )
            .await;
        let bytes = match result {
            Ok(b) => b,
            Err(e) => {
                let mut s = state.0.lock().unwrap();
                s.phase = "error";
                s.error = reason(&e);
                return;
            }
        };
        state.0.lock().unwrap().phase = "installing";
        // Lock the vault the normal way: keys leave memory, the database is closed, nothing half-written stays.
        let _ = core.dispatch("lock", json!({}));
        match update.install(bytes) {
            Ok(()) => app.restart(),
            Err(e) => {
                let mut s = state.0.lock().unwrap();
                s.phase = "error";
                s.error = reason(&e);
            }
        }
    });
    Ok(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn channel_file() {
        let dir = std::env::temp_dir().join(format!("easyprax-channel-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read_channel(&dir), Channel::Stable, "missing dir = stable");
        write_channel(&dir, Channel::Rc).unwrap();
        assert_eq!(read_channel(&dir), Channel::Rc);
        std::fs::write(dir.join(CHANNEL_FILE), "  RC \r\n").unwrap();
        assert_eq!(read_channel(&dir), Channel::Rc, "set by hand: case and whitespace ignored");
        for other in ["beta", "rc1", "stable", ""] {
            std::fs::write(dir.join(CHANNEL_FILE), other).unwrap();
            assert_eq!(read_channel(&dir), Channel::Stable, "{other:?}");
        }
        write_channel(&dir, Channel::Stable).unwrap();
        assert!(!dir.join(CHANNEL_FILE).exists());
        write_channel(&dir, Channel::Stable).unwrap(); // already gone: fine
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn channel_names() {
        assert_eq!(Channel::parse("rc"), Some(Channel::Rc));
        assert_eq!(Channel::parse("stable"), Some(Channel::Stable));
        assert_eq!(Channel::parse("nightly"), None);
        assert_eq!(Channel::Rc.name(), "rc");
    }

    #[test]
    fn semver_order() {
        assert!(v("0.1.3-rc.1") < v("0.1.3-rc.2"));
        assert!(v("0.1.3-rc.2") < v("0.1.3-rc.10"), "numeric identifiers compare as numbers");
        assert!(v("0.1.3-rc.10") < v("0.1.3"), "rc before its final");
        assert!(v("0.1.2") < v("0.1.3-rc.1"));
    }

    #[test]
    fn stable_never_takes_an_rc() {
        assert!(stable_accepts(&v("0.1.2"), &v("0.1.3")));
        assert!(!stable_accepts(&v("0.1.2"), &v("0.1.3-rc.1")));
        assert!(!stable_accepts(&v("0.1.3"), &v("0.1.3")));
        assert!(!stable_accepts(&v("0.1.3"), &v("0.1.2")), "no downgrade");
        // a device that ran an rc and was switched back gets the final, but never an older final
        assert!(stable_accepts(&v("0.1.3-rc.2"), &v("0.1.3")));
        assert!(!stable_accepts(&v("0.1.3-rc.2"), &v("0.1.2")));
    }

    #[test]
    fn rc_takes_newer_rc_and_final() {
        assert!(rc_accepts(&v("0.1.2"), &v("0.1.3-rc.1")));
        assert!(rc_accepts(&v("0.1.3-rc.1"), &v("0.1.3-rc.2")));
        assert!(rc_accepts(&v("0.1.3-rc.2"), &v("0.1.3")));
        assert!(!rc_accepts(&v("0.1.3-rc.2"), &v("0.1.3-rc.1")), "no downgrade to an older rc");
        assert!(!rc_accepts(&v("0.1.3"), &v("0.1.3-rc.2")), "no downgrade from the final");
        assert!(!rc_accepts(&v("0.1.3"), &v("0.1.3")));
    }

    #[test]
    fn choose_takes_the_higher_feed() {
        let ver = |s: &&str| Version::parse(s).ok();
        let ok = |s: Option<&'static str>| -> Result<Option<&'static str>, &'static str> { Ok(s) };
        assert_eq!(choose(ok(Some("0.1.3")), ok(Some("0.1.4-rc.1")), ver), Ok(Some("0.1.4-rc.1")));
        assert_eq!(choose(ok(Some("0.1.3")), ok(Some("0.1.3-rc.2")), ver), Ok(Some("0.1.3")), "final beats its rc");
        assert_eq!(choose(ok(Some("0.1.3")), ok(Some("0.1.3")), ver), Ok(Some("0.1.3")));
        assert_eq!(choose(ok(None), ok(Some("0.1.3-rc.1")), ver), Ok(Some("0.1.3-rc.1")));
        assert_eq!(choose(ok(Some("0.1.3")), ok(None), ver), Ok(Some("0.1.3")));
        assert_eq!(choose(ok(None), ok(None), ver), Ok(None));
        // one feed down: the other still counts; both down: the stable feed's error
        assert_eq!(choose(ok(Some("0.1.3")), Err("rc"), ver), Ok(Some("0.1.3")));
        assert_eq!(choose(Err("stable"), ok(Some("0.1.4-rc.1")), ver), Ok(Some("0.1.4-rc.1")));
        assert_eq!(choose::<&str, _>(Err("stable"), Err("rc"), ver), Err("stable"));
    }
}
