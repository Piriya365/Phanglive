//! Auto-update (tauri-plugin-updater): the app checks the release feed a little after start and
//! every few hours; the seller sees "new version" in the sidebar and installs it with one click.
//!
//! - The feed URL and the public key are in `tauri.conf.json` (`plugins.updater`); every
//!   download must carry a signature made with the matching private key, and the signature must
//!   name the announced version (`requireSignedVersion`), so neither a changed file nor an older
//!   release can be passed off as an update.
//! - Never while a live is on air or the shared reply account is reading a live's chat: installing
//!   restarts the app. The seller is told to finish (and download the comments) first.
//! - Another computer with the same sync code can ask this one to update (`phanglive --team`, see
//!   `team.rs`): the same update from the same feed, with the same checks, at the first moment
//!   without a live, and after a notice in the window. Nothing else can be asked for.
//! - Only an installed build updates itself: a debug build, or one run from the mounted `.dmg`,
//!   says so instead (the updater would otherwise replace the folder the program is in).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::AppHandle;
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::app::{Shell, lock};
use crate::hosts::others::Order;
use crate::hub;

/// First check this long after start (the engine and the hub loop get going first).
const FIRST_CHECK: Duration = Duration::from_secs(20);
/// Then again this often.
const EVERY: Duration = Duration::from_secs(6 * 3600);

/// Whether what was asked for from another computer can be done now.
const ORDER_EVERY: Duration = Duration::from_secs(10);
/// How long the window says so before the app goes down.
const NOTICE: Duration = Duration::from_secs(120);
/// After a try that failed; and how many tries one order gets, over restarts too.
const ORDER_AGAIN: Duration = Duration::from_secs(600);
const ORDER_TRIES: u32 = 3;
const ORDER_FILE: &str = "update-order.json";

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
    /// The version another computer asked for, while it is still to be installed.
    pub asked: Option<String>,
    /// When that starts (ms since 1970), once it is about to.
    pub asked_at: Option<i64>,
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

/// Why the check failed, for the seller. A release may be for the other system only.
fn check_problem(e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error;
    if matches!(e, Error::TargetNotFound(_) | Error::TargetsNotFound(_)) {
        let system = if cfg!(windows) { "Windows" } else { "Mac" };
        return format!("ยังไม่มีอัปเดตสำหรับ {system} ใช้รุ่นนี้ต่อได้ตามปกติ แอปจะตรวจให้ใหม่เอง");
    }
    format!("ตรวจหาอัปเดตไม่สำเร็จ: {e}")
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
        Ok(up) => up.check().await,
        Err(e) => Err(e),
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
            u.state.error = Some(check_problem(&e));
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

/// How often one order was tried, in `<data>/update-order.json`: an install that fails restarts
/// the app, which would otherwise try for ever.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Tried {
    order: Order,
    times: u32,
}

fn tries(data: &Path, order: &Order) -> u32 {
    let t = std::fs::read(data.join(ORDER_FILE)).ok();
    let t = t.and_then(|b| serde_json::from_slice::<Tried>(&b).ok());
    t.filter(|t| t.order == *order).map_or(0, |t| t.times)
}

/// Before the try. Without the note there is no try.
fn note_try(data: &Path, order: &Order) -> Result<(), String> {
    let t = Tried {
        times: tries(data, order) + 1,
        order: order.clone(),
    };
    let text = serde_json::to_string(&t).map_err(|e| e.to_string())?;
    std::fs::write(data.join(ORDER_FILE), text).map_err(|e| format!("บันทึกไม่ได้: {e}"))
}

/// Whether version `have` is at least `want` (both `1.2.3`).
pub(crate) fn new_enough(have: &str, want: &str) -> bool {
    let n = |v: &str| -> Option<Vec<u32>> { v.split('.').map(|p| p.parse().ok()).collect() };
    matches!((n(have), n(want)), (Some(a), Some(b)) if a >= b)
}

/// More than `busy_reason`: nobody at this computer chose this moment.
async fn busy_for_order(shell: &Shell) -> Option<String> {
    if let Some(why) = busy_reason(shell).await {
        return Some(why);
    }
    if crate::sales::follows_a_live() {
        return Some("กำลังเก็บยอดขายของไลฟ์อยู่".into());
    }
    (!lock(&shell.logins).is_empty()).then(|| "มีหน้าต่างล็อกอินเปิดอยู่".into())
}

/// Installs what another computer with the sync code asked for (see the top).
pub async fn order_loop(app: AppHandle, shell: Arc<Shell>) {
    // The last thing the others were told, so that they are told once.
    let mut told = None;
    let mut rest = Duration::ZERO;
    loop {
        tokio::time::sleep(ORDER_EVERY.max(rest)).await;
        rest = Duration::ZERO;
        if shell.quitting.load(Ordering::SeqCst) {
            return;
        }
        let order = shell.hosts.asked_to_update();
        lock(&shell.updates).state.asked = order.as_ref().map(|o| o.to.clone());
        let Some(order) = order else {
            told = None;
            continue;
        };
        let (state, note) = match follow_order(&app, &shell, &order).await {
            Step::Installing => continue,
            Step::Wait(why) => ("waiting", why),
            Step::Failed(why) => {
                rest = ORDER_AGAIN;
                ("failed", why)
            }
        };
        lock(&shell.updates).state.asked_at = None;
        let tell = (order.clone(), state, note);
        if told.as_ref() != Some(&tell) {
            phang_log::log!("update: asked for {}: {state}: {}", order.to, tell.2);
            shell
                .hosts
                .say_update(&order.to, state, Some(&tell.2))
                .await;
            told = Some(tell);
        }
    }
}

enum Step {
    Installing,
    Wait(String),
    Failed(String),
}

async fn follow_order(app: &AppHandle, shell: &Arc<Shell>, order: &Order) -> Step {
    let s = state(shell);
    match s.phase {
        "unsupported" => return Step::Failed(s.error.unwrap_or_default()),
        // Someone here pressed the button.
        "checking" | "downloading" | "installing" => return Step::Installing,
        _ => {}
    }
    if tries(&shell.data_dir, order) >= ORDER_TRIES {
        return Step::Failed(format!(
            "ลองติดตั้งแล้ว {ORDER_TRIES} ครั้งไม่สำเร็จ ให้กดอัปเดตที่เครื่องนี้"
        ));
    }
    if let Some(why) = busy_for_order(shell).await {
        return Step::Wait(why);
    }
    let there = |s: &State| {
        s.phase == "available"
            && s.latest
                .as_deref()
                .is_some_and(|v| new_enough(v, &order.to))
    };
    let mut s = s;
    if !there(&s) {
        s = check(app, shell).await;
    }
    if !there(&s) {
        return Step::Failed(
            s.error
                .unwrap_or_else(|| format!("ยังไม่มีรุ่น {} ให้โหลด", order.to)),
        );
    }
    phang_log::log!("update: asked for {}, installing in {NOTICE:?}", order.to);
    shell.hosts.say_update(&order.to, "installing", None).await;
    let at = crate::sales::now_ms() + NOTICE.as_millis() as i64;
    lock(&shell.updates).state.asked_at = Some(at);
    while crate::sales::now_ms() < at {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if shell.quitting.load(Ordering::SeqCst) || state(shell).phase != "available" {
            return Step::Installing;
        }
        // Taken back meanwhile.
        if shell.hosts.asked_to_update().as_ref() != Some(order) {
            lock(&shell.updates).state.asked_at = None;
            return Step::Installing;
        }
    }
    if let Some(why) = busy_for_order(shell).await {
        return Step::Wait(why);
    }
    if let Err(e) = note_try(&shell.data_dir, order) {
        return Step::Failed(e);
    }
    if let Err(e) = install(app, shell).await {
        return Step::Failed(e);
    }
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let s = state(shell);
        if s.phase == "available" {
            return Step::Failed(s.error.unwrap_or_default());
        }
        if s.phase == "installing" {
            return Step::Installing;
        }
    }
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

    #[test]
    fn a_release_for_the_other_system_is_said_plainly() {
        use tauri_plugin_updater::Error;
        let none = Error::TargetsNotFound(vec!["windows-x86_64".into()]);
        let said = check_problem(&none);
        assert!(said.starts_with("ยังไม่มีอัปเดตสำหรับ") && !said.contains("platforms"));
        assert!(check_problem(&Error::ReleaseNotFound).starts_with("ตรวจหาอัปเดตไม่สำเร็จ: "));
    }

    #[test]
    fn an_order_is_tried_a_few_times_and_a_new_one_again() {
        let dir = std::env::temp_dir().join(format!("phang-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let order = |at| Order {
            to: "0.13.0".into(),
            at,
        };
        assert_eq!(tries(&dir, &order(1)), 0);
        note_try(&dir, &order(1)).unwrap();
        note_try(&dir, &order(1)).unwrap();
        assert_eq!((tries(&dir, &order(1)), tries(&dir, &order(2))), (2, 0));
        note_try(&dir, &order(2)).unwrap();
        assert_eq!(tries(&dir, &order(2)), 1);
        assert!(note_try(&dir.join("none"), &order(1)).is_err());
        std::fs::remove_dir_all(dir).unwrap();

        assert!(new_enough("0.13.0", "0.13.0") && new_enough("0.13.1", "0.13.0"));
        assert!(new_enough("0.13.0", "0.9.9") && new_enough("1.0.0", "0.13.0"));
        assert!(!new_enough("0.9.9", "0.13.0") && !new_enough("x", "0.13.0"));
    }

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
