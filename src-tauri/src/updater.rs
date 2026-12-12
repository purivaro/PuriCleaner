//! In-app updates: ask the release manifest (`latest.json`, published by the
//! Release workflow) for a newer version, download it in the background,
//! check its signature against the public key in `tauri.conf.json`, and
//! install it when the user says so.
//!
//! The UI drives this through the commands in this file only; the web view
//! is not given the updater plugin's own permissions. Texts are the UI's job:
//! this side reports states and error codes.
//!
//! Debug builds never look for updates unless a test points
//! `PURI_UPDATE_ENDPOINT` at its own manifest (`scripts/test-update.sh`).

use puri_core::App;
use serde::Serialize;
use serde_json::json;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

/// Where a copy that cannot update itself sends the user.
const DOWNLOAD_PAGE: &str = "https://github.com/purivaro/PuriCleaner/releases/latest";

/// What the UI shows; re-sent as the `update-status` event on every change.
#[derive(Clone, Default, Serialize)]
pub struct UpdateStatus {
    /// `unsupported` | `idle` | `checking` | `up_to_date` | `downloading` |
    /// `ready` | `manual` | `installing` | `failed`
    state: &'static str,
    current: String,
    /// The newer version found (from `downloading` or `manual` on).
    version: Option<String>,
    /// "What's new" from the manifest.
    notes: Option<String>,
    downloaded: u64,
    total: Option<u64>,
    /// Why checking, downloading or installing failed:
    /// `network` | `signature` | `not_in_applications` | `busy` | `other`.
    error: Option<&'static str>,
    /// The underlying message, for `other` and install failures.
    detail: Option<String>,
    /// Last successful answer from the server (ms since the Unix epoch).
    checked_at: Option<u64>,
}

#[derive(Default)]
pub struct Updates(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    status: UpdateStatus,
    /// Downloaded and signature-checked, waiting for the user.
    pending: Option<(Update, Vec<u8>)>,
}

const BUSY: [&str; 3] = ["checking", "downloading", "installing"];

fn supported() -> bool {
    !cfg!(debug_assertions) || std::env::var_os("PURI_UPDATE_ENDPOINT").is_some()
}

/// The updater on Windows runs the NSIS installer. A copy unpacked from the
/// portable zip was never installed, so that would add a second copy next to
/// it: such a copy only tells the user a new version exists.
fn self_installable() -> bool {
    if !cfg!(windows) {
        return true;
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("uninstall.exe").is_file()))
        .unwrap_or(false)
}

fn inner(app: &AppHandle) -> MutexGuard<'_, Inner> {
    app.state::<Updates>().inner().0.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Change the status and tell the UI; returns the status after the change.
fn set(app: &AppHandle, change: impl FnOnce(&mut UpdateStatus)) -> UpdateStatus {
    let status = {
        let mut guard = inner(app);
        change(&mut guard.status);
        guard.status.clone()
    };
    let _ = app.emit("update-status", &status);
    status
}

fn fail(app: &AppHandle, error: &Error) -> UpdateStatus {
    let (code, detail) = match error {
        // No manifest yet, or no answer: both are "could not ask" to the user.
        Error::Reqwest(_) | Error::Network(_) | Error::ReleaseNotFound => ("network", None),
        Error::Minisign(_) | Error::SignedVersionMismatch { .. } | Error::MissingSignedVersion => ("signature", None),
        other => ("other", Some(other.to_string())),
    };
    set(app, |s| (s.state, s.error, s.detail) = ("failed", Some(code), detail))
}

async fn find(app: &AppHandle) -> Result<Option<Update>, Error> {
    let builder = app.updater_builder().timeout(Duration::from_secs(30));
    #[cfg(debug_assertions)]
    let builder = match std::env::var("PURI_UPDATE_ENDPOINT") {
        Ok(url) => builder.endpoints(vec![url.parse()?])?,
        Err(_) => builder,
    };
    builder.build()?.check().await
}

/// Download in the background until ready to install (`Update::download`
/// checks the signature before it hands the file over).
fn download(app: AppHandle, update: Update) {
    tauri::async_runtime::spawn(async move {
        let mut downloaded = 0u64;
        let mut reported = 0u64;
        let progress = app.clone();
        let result = update
            .download(
                |chunk, total| {
                    downloaded += chunk as u64;
                    // Tell the UI every ~256 KB, not on every chunk.
                    if downloaded - reported >= 256 * 1024 {
                        reported = downloaded;
                        set(&progress, |s| (s.downloaded, s.total) = (downloaded, total));
                    }
                },
                || {},
            )
            .await;
        match result {
            Ok(bytes) => {
                inner(&app).pending = Some((update, bytes));
                set(&app, |s| s.state = "ready");
            }
            Err(e) => {
                fail(&app, &e);
            }
        }
    });
}

#[tauri::command]
pub fn update_status(app: AppHandle) -> UpdateStatus {
    inner(&app).status.clone()
}

/// Look for a newer version; when there is one, start downloading it.
/// Returns the status once the server has answered (not when the download ends).
/// A version already waiting to be installed is kept as it is.
#[tauri::command]
pub async fn update_check(app: AppHandle) -> UpdateStatus {
    {
        let mut guard = inner(&app);
        let state = guard.status.state;
        if !supported() || BUSY.contains(&state) || state == "ready" {
            return guard.status.clone();
        }
        guard.status.state = "checking";
        (guard.status.error, guard.status.detail) = (None, None);
    }
    set(&app, |_| {});
    match find(&app).await {
        Ok(None) => set(&app, |s| {
            (s.state, s.checked_at) = ("up_to_date", Some(now_ms()));
            (s.version, s.notes) = (None, None);
        }),
        Ok(Some(update)) => {
            let auto = self_installable();
            let status = set(&app, |s| {
                s.state = if auto { "downloading" } else { "manual" };
                s.version = Some(update.version.clone());
                s.notes = update.body.clone().filter(|notes| !notes.trim().is_empty());
                (s.downloaded, s.total, s.checked_at) = (0, None, Some(now_ms()));
            });
            if auto {
                download(app, update);
            }
            status
        }
        Err(e) => fail(&app, &e),
    }
}

/// Install the downloaded version and reopen the app (does not return on
/// success). macOS: the `.app` is swapped in place, then the app restarts.
/// Windows: the NSIS installer closes the app, installs, and opens it again.
#[tauri::command]
pub async fn update_install(app: AppHandle) -> Result<(), UpdateStatus> {
    // Never pull the app away from under a scan or a cleanup.
    let phase = app.state::<App>().call("status", &json!({})).ok();
    let phase = phase.as_ref().and_then(|s| s["phase"].as_str());
    if matches!(phase, Some("scanning" | "cleaning")) {
        return Err(set(&app, |s| (s.error, s.detail) = (Some("busy"), None)));
    }
    let Some((update, bytes)) = inner(&app).pending.take() else {
        return Err(inner(&app).status.clone());
    };
    set(&app, |s| (s.state, s.error, s.detail) = ("installing", None, None));
    let installed = tauri::async_runtime::spawn_blocking(move || {
        let result = update.install(&bytes);
        (result, update, bytes)
    })
    .await;
    let detail = match installed {
        Ok((Ok(()), ..)) => app.restart(),
        Ok((Err(e), update, bytes)) => {
            // The file is still whole: trying again needs no new download.
            inner(&app).pending = Some((update, bytes));
            e.to_string()
        }
        Err(e) => e.to_string(),
    };
    // Opened straight from the .dmg (or quarantined): macOS keeps the app on
    // a read-only path, so it cannot be swapped.
    let moved = std::env::current_exe().ok().is_some_and(|exe| {
        let path = exe.to_string_lossy();
        path.starts_with("/Volumes/") || path.contains("/AppTranslocation/")
    });
    let ready = inner(&app).pending.is_some();
    Err(set(&app, |s| {
        s.state = if ready { "ready" } else { "failed" };
        s.error = Some(if moved { "not_in_applications" } else { "other" });
        s.detail = Some(detail);
    }))
}

/// Open the download page in the browser (for copies that cannot update themselves).
#[tauri::command]
pub fn update_open_page() -> Result<(), String> {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", DOWNLOAD_PAGE]);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(DOWNLOAD_PAGE);
        c
    };
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Status when the app opens.
pub fn initial(app: &AppHandle) -> Updates {
    let status = UpdateStatus {
        state: if supported() { "idle" } else { "unsupported" },
        current: app.package_info().version.to_string(),
        ..Default::default()
    };
    Updates(Mutex::new(Inner { status, pending: None }))
}
