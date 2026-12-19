//! Auto-update (tauri-plugin-updater): the app checks the release feed a little after start and
//! every few hours; the seller sees "new version" in the sidebar and installs it with one click.
//!
//! - The feed URL and the public key are in `tauri.conf.json` (`plugins.updater`); every
//!   download must carry a signature made with the matching private key, and the signature must
//!   name the announced version (`requireSignedVersion`), so neither a changed file nor an older
//!   release can be passed off as an update.
//! - Never while a live is on air or the shared reply account is reading a live's chat: installing
//!   restarts the app. The seller is told to finish (and download the comments) first.
//! - Only an installed build updates itself: a debug build, or one run from the mounted `.dmg`,
//!   says so instead (the updater would otherwise replace the folder the program is in).

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tauri::AppHandle;
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::app::{Shell, lock};
use crate::hub;

/// First check this long after start (the engine and the hub loop get going first).
const FIRST_CHECK: Duration = Duration::from_secs(20);
/// Then again this often.
const EVERY: Duration = Duration::from_secs(6 * 3600);

/// What the sidebar shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    /// `idle` · `checking` · `upToDate` · `available` · `downloading` · `installing` ·
    /// `error` · `unsupported`
    pub phase: &'static str,
    /// The running version.
    pub current: String,
    /// The version on offer (`available`, `downloading`, `installing`, or an `error` while
    /// installing it).
    pub latest: Option<String>,
    /// Release notes of `latest`.
    pub notes: Option<String>,
    /// Download progress 0–100, when the size is known.
    pub percent: Option<u8>,
    /// Why the last check or install failed, or why this build can't update itself.
    pub error: Option<String>,
}

/// The updater's state plus the update on offer.
#[derive(Default)]
pub struct Updates {
    pub state: State,
    pending: Option<Update>,
}

impl Updates {
    pub fn new(current: String) -> Self {
        let mut state = State {
            phase: "idle",
            current,
            ..State::default()
        };
        if let Some(why) = unsupported_reason(std::env::current_exe().ok().as_deref()) {
            state.phase = "unsupported";
            state.error = Some(why.into());
        }
        Self {
            state,
            pending: None,
        }
    }
}

/// Why this copy of the app can't replace itself, if it can't.
fn unsupported_reason(exe: Option<&std::path::Path>) -> Option<&'static str> {
    if cfg!(debug_assertions) {
        return Some("แอปตัวทดสอบ (debug) ไม่อัปเดตตัวเอง");
    }
    bundle_problem(
        &exe?.to_string_lossy().replace('\\', "/"),
        cfg!(target_os = "macos"),
    )
}

/// macOS: the program must be inside an `.app` the seller can write to (not the mounted `.dmg`,
/// nor the read-only copy macOS runs a quarantined app from).
fn bundle_problem(exe: &str, macos: bool) -> Option<&'static str> {
    if !macos {
        return None;
    }
    if !exe.contains(".app/Contents/MacOS/") {
        return Some("อัปเดตได้เฉพาะแอปที่ติดตั้งแล้ว");
    }
    if exe.starts_with("/Volumes/") {
        return Some("ลากแอปไปไว้ใน Applications ก่อน แล้วเปิดจากที่นั่น");
    }
    if exe.contains("/AppTranslocation/") {
        return Some("ย้ายแอปไปไว้ใน Applications แล้วเปิดใหม่ ถึงจะอัปเดตได้");
    }
    None
}

pub fn state(shell: &Shell) -> State {
    lock(&shell.updates).state.clone()
}

/// Set (with `PHANGLIVE_DATA`) to check at once and install whatever is on offer, logging each
/// step: the end-to-end update test (a local feed, see the README of phang-desktop).
pub const SELFTEST_ENV: &str = "PHANGLIVE_UPDATE_SELFTEST";

/// The check loop (not in the self-test).
pub async fn run_loop(app: AppHandle, shell: Arc<Shell>) {
    let selftest = std::env::var_os(SELFTEST_ENV).is_some_and(|v| !v.is_empty())
        && std::env::var_os("PHANGLIVE_DATA").is_some_and(|v| !v.is_empty());
    if selftest {
        let s = check(&app, &shell).await;
        println!(
            "UPDATE-SELFTEST check -> {}",
            serde_json::to_string(&s).unwrap_or_default()
        );
        if s.phase == "available" {
            let r = install(&app, &shell).await;
            println!("UPDATE-SELFTEST install -> {r:?}");
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let s = state(&shell);
                if s.phase != "downloading" && s.phase != "installing" {
                    println!(
                        "UPDATE-SELFTEST ended -> {}",
                        serde_json::to_string(&s).unwrap_or_default()
                    );
                    break;
                }
            }
        }
        return;
    }
    tokio::time::sleep(FIRST_CHECK).await;
    loop {
        if shell.quitting.load(Ordering::SeqCst) {
            return;
        }
        check(&app, &shell).await;
        tokio::time::sleep(EVERY).await;
    }
}

/// Asks the feed whether there is a newer version. Does nothing while one is being installed.
pub async fn check(app: &AppHandle, shell: &Shell) -> State {
    {
        let mut u = lock(&shell.updates);
        if matches!(
            u.state.phase,
            "unsupported" | "checking" | "downloading" | "installing"
        ) {
            return u.state.clone();
        }
        u.state.phase = "checking";
        u.state.error = None;
    }
    let found = match app.updater() {
        Ok(up) => up.check().await.map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    let mut u = lock(&shell.updates);
    match found {
        Ok(Some(up)) => {
            u.state.phase = "available";
            u.state.latest = Some(up.version.clone());
            u.state.notes = up.body.clone().filter(|b| !b.trim().is_empty());
            u.pending = Some(up);
        }
        Ok(None) => {
            u.state.phase = "upToDate";
            u.state.latest = None;
            u.state.notes = None;
            u.pending = None;
        }
        Err(e) => {
            phang_log::log!("update: check failed: {e}");
            // Keep an update already found on offer.
            u.state.phase = if u.pending.is_some() {
                "available"
            } else {
                "error"
            };
            u.state.error = Some(format!("ตรวจหาอัปเดตไม่สำเร็จ: {e}"));
        }
    }
    u.state.clone()
}

/// Why installing now would hurt the seller, if it would: lives on air, or lives whose chat the
/// shared reply account is reading (a restart loses what hasn't been saved).
pub async fn busy_reason(shell: &Shell) -> Option<String> {
    let live = shell
        .api
        .get("/api/live")
        .await
        .ok()
        .and_then(|v| v.get("items").and_then(Value::as_array).map(Vec::len))
        .unwrap_or(0);
    if live > 0 {
        return Some(format!(
            "ตอนนี้มีไลฟ์อยู่ {live} ห้อง จบไลฟ์ก่อนแล้วค่อยอัปเดต (อัปเดตแล้วแอปจะเปิดใหม่)"
        ));
    }
    let sessions: Vec<String> = lock(&shell.hubs).keys().cloned().collect();
    let now = std::time::Instant::now();
    let watching = {
        let onair = lock(&shell.onair);
        sessions.iter().filter(|s| onair.on_air(s, now)).count()
    };
    if watching > 0 {
        return Some(format!(
            "ผู้ช่วยเข้าไลฟ์อยู่ {watching} ช่อง รอไลฟ์จบ หรือปิดสวิตช์ “ผู้ช่วย” ก่อน แล้วค่อยอัปเดต"
        ));
    }
    None
}

/// Starts installing the update on offer: download (with progress), verify, stop the engine the
/// way quitting does, install, restart. Returns at once; the top bar follows [`state`].
pub async fn install(app: &AppHandle, shell: &Arc<Shell>) -> Result<(), String> {
    if let Some(why) = busy_reason(shell).await {
        return Err(why);
    }
    let up = {
        let mut u = lock(&shell.updates);
        let Some(up) = u.pending.clone().filter(|_| u.state.phase == "available") else {
            return Err("ไม่มีอัปเดตให้ติดตั้ง".into());
        };
        u.state.phase = "downloading";
        u.state.percent = Some(0);
        u.state.error = None;
        up
    };
    let app = app.clone();
    let shell = Arc::clone(shell);
    tauri::async_runtime::spawn(async move {
        if let Err(e) = download_and_install(&app, &shell, up).await {
            phang_log::log!("update: {e}");
            let mut u = lock(&shell.updates);
            u.state.phase = "available";
            u.state.percent = None;
            u.state.error = Some(e);
        }
    });
    Ok(())
}

async fn download_and_install(
    app: &AppHandle,
    shell: &Arc<Shell>,
    up: Update,
) -> Result<(), String> {
    let mut got = 0u64;
    let progress = Arc::clone(shell);
    // `download` checks the signature before handing the bytes back.
    let bytes = up
        .download(
            |n, total| {
                got += n as u64;
                if let Some(t) = total.filter(|t| *t > 0) {
                    let p = (got.saturating_mul(100) / t).min(100) as u8;
                    lock(&progress.updates).state.percent = Some(p);
                }
            },
            || {},
        )
        .await
        .map_err(|e| format!("ดาวน์โหลดอัปเดตไม่สำเร็จ: {e}"))?;
    // A live may have started during the download.
    if let Some(why) = busy_reason(shell).await {
        return Err(why);
    }
    {
        let mut u = lock(&shell.updates);
        u.state.phase = "installing";
        u.state.percent = None;
    }
    // From here on the app goes down: stop it like quitting does (lives, hub windows, database),
    // because the installer (Windows) or the restart (macOS) won't wait for it.
    shell.exit_started.store(true, Ordering::SeqCst);
    shell.quitting.store(true, Ordering::SeqCst);
    hub::close_all(shell);
    shell.engine.shutdown().await;
    shell.exit_ready.store(true, Ordering::SeqCst);
    // Windows: runs the installer and exits; it starts the new version when done.
    let installed = tauri::async_runtime::spawn_blocking(move || up.install(bytes))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()));
    if let Err(e) = installed {
        // The engine is already down: restart into the old version rather than limp on.
        phang_log::log!("update: install failed: {e}");
    }
    app.request_restart();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn only_installed_release_builds_update() {
        // Tests are debug builds.
        assert!(
            unsupported_reason(Some(Path::new("/Applications/a.app/Contents/MacOS/a"))).is_some()
        );
        assert_eq!(Updates::new("1.0.0".into()).state.phase, "unsupported");

        let ok = "/Applications/ผังไลฟ์.app/Contents/MacOS/phanglive";
        assert_eq!(bundle_problem(ok, true), None);
        assert!(bundle_problem("/Users/x/phanglive/target/release/phanglive", true).is_some());
        assert!(
            bundle_problem("/Volumes/ผังไลฟ์/ผังไลฟ์.app/Contents/MacOS/phanglive", true).is_some()
        );
        assert!(
            bundle_problem(
                "/private/var/folders/x/AppTranslocation/1/d/ผังไลฟ์.app/Contents/MacOS/phanglive",
                true
            )
            .is_some()
        );
        assert_eq!(
            bundle_problem("C:/Users/x/AppData/Local/ผังไลฟ์/phanglive.exe", false),
            None
        );
    }
}
