//! App start-up and exit (the parts of electron/main.js this build ports).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use phang_server::server::{Config, Engine};
use serde_json::Value;
use tauri::ipc::CapabilityBuilder;
use tauri::webview::{NewWindowResponse, WebviewBuilder};
use tauri::window::{Color, WindowBuilder};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder,
    Window, WindowEvent,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use url::Url;

use crate::engine::EngineApi;
use crate::{
    avatars, awake, capture, cloud, commands, hosts, hub, ids, ingest, monitor, onair, paths,
    recap, sales, scripts, selftest, update,
};

/// The main window, and the UI webview inside it (left part; the monitor panel's webviews sit on
/// the right, see `monitor.rs`). Window and webview labels are separate namespaces in Tauri.
pub const MAIN_LABEL: &str = "main";

/// The commands behind `window.phang` (the main UI may call these and nothing else).
pub const MAIN_COMMANDS: &[&str] = &[
    "phang_pick_videos",
    "phang_login_tiktok",
    "phang_logout_tiktok",
    "phang_fetch_stream_key",
    "phang_import_products",
    "phang_pick_image",
    "phang_show_reply_hub",
    "phang_monitor_live",
    "phang_monitor_wall",
    "phang_open_data_folder",
    "phang_open_external",
    "phang_open_captures",
    "phang_capture_settings",
    "phang_pick_capture_folder",
    "phang_capture_status",
    "phang_stored",
    "phang_last_snapshot",
    "phang_avatars",
    "phang_open_privacy_settings",
    "phang_save_comments",
    "phang_hosts",
    "phang_sales",
    "phang_update_state",
    "phang_update_check",
    "phang_update_install",
];

/// Everything the windows and commands share.
pub struct Shell {
    pub engine: Arc<Engine>,
    pub api: EngineApi,
    pub port: u16,
    pub data_dir: PathBuf,
    /// Hub windows by session id.
    pub hubs: Mutex<HashMap<String, hub::HubEntry>>,
    pub gate: Mutex<ingest::FrameGate>,
    /// Live snapshot settings (see `capture.rs`).
    pub capture: Mutex<capture::AllSettings>,
    /// How each live's snapshots are going, by hub window label.
    pub capture_status: Mutex<capture::Statuses>,
    /// The last snapshot of each live, by hub window label (in memory only).
    pub last_shots: Mutex<HashMap<String, capture::LastShot>>,
    /// Held while a channel picture is looked up (see `avatars.rs`).
    pub avatar_gate: tokio::sync::Mutex<()>,
    /// Who is on camera (see `hosts.rs`).
    pub hosts: hosts::Hosts,
    /// Sending snapshots and comments to the cloud (see `cloud.rs`); `enabled` false when off.
    pub cloud: Mutex<cloud::Status>,
    /// Which channels added by @handle are live now, and in which TikTok room (see `onair.rs`).
    pub onair: Mutex<onair::OnAir>,
    /// The system's folder-permission page was opened this run (only once, not every 30 s).
    pub privacy_page_opened: AtomicBool,
    /// The live monitor panel docked in the main window, if open.
    pub panel: Mutex<Option<monitor::Panel>>,
    /// Self-test only: the local page the panel shows instead of TikTok (see `selftest.rs`).
    pub panel_test_page: Option<Url>,
    /// Accounts with a login window open.
    pub logins: Mutex<HashSet<String>>,
    /// Makes window labels unique (a destroyed window's label may still be taken for a moment).
    pub next_label: AtomicU64,
    /// Set once the app is closing: hub windows close instead of hiding, loops stop.
    pub quitting: AtomicBool,
    /// Auto-update state (see `update.rs`).
    pub updates: Mutex<update::Updates>,
    pub(crate) exit_started: AtomicBool,
    pub(crate) exit_ready: AtomicBool,
    pub exit_code: AtomicI32,
}

/// Lock a std mutex, ignoring poisoning.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `PHANGLIVE_TYPING_SELFTEST=<url>`: hidden test hook, see `selftest.rs`.
pub const SELFTEST_ENV: &str = "PHANGLIVE_TYPING_SELFTEST";

pub fn run() {
    // This program also runs as the speech recognizer's own process (no window, no app).
    phang_native::speech::serve_if_worker();
    // Nor with `--team`: a command for the terminal.
    if let Some(code) = crate::team::run_if_asked() {
        std::process::exit(code);
    }
    let selftest = std::env::var(SELFTEST_ENV).ok().filter(|s| !s.is_empty());
    let app = tauri::Builder::default();
    // Two copies on the same data would both type into the live: the second one only brings the
    // first one's window forward. First of the plugins, so that nothing else has started yet.
    // Not with `PHANGLIVE_DATA` (tests, on data of their own).
    #[cfg(windows)]
    let app = if std::env::var_os("PHANGLIVE_DATA").is_some_and(|v| !v.is_empty()) {
        app
    } else {
        app.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            bring_forward(app);
        }))
    };
    let app = app
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::phang_ingest_frame,
            commands::phang_pick_videos,
            commands::phang_login_tiktok,
            commands::phang_logout_tiktok,
            commands::phang_fetch_stream_key,
            commands::phang_import_products,
            commands::phang_pick_image,
            commands::phang_show_reply_hub,
            commands::phang_monitor_live,
            commands::phang_monitor_wall,
            commands::phang_open_data_folder,
            commands::phang_open_external,
            commands::phang_open_captures,
            commands::phang_capture_settings,
            commands::phang_pick_capture_folder,
            commands::phang_capture_status,
            commands::phang_stored,
            commands::phang_last_snapshot,
            commands::phang_avatars,
            commands::phang_open_privacy_settings,
            commands::phang_save_comments,
            commands::phang_hosts,
            commands::phang_sales,
            commands::phang_update_state,
            commands::phang_update_check,
            commands::phang_update_install,
        ])
        .setup(move |app| setup(app, selftest.clone()))
        .build(tauri::generate_context!());
    let app = match app {
        Ok(a) => a,
        Err(e) => {
            eprintln!("ผังไลฟ์: {e}");
            std::process::exit(1);
        }
    };
    app.run(on_run_event);
}

fn setup(app: &mut tauri::App, selftest: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let env_data = std::env::var_os("PHANGLIVE_DATA");
    if selftest.is_some() && env_data.as_ref().is_none_or(|v| v.is_empty()) {
        // Never let the test hook run against the real data folder.
        eprintln!("SELFTEST refused: set PHANGLIVE_DATA to a scratch folder");
        std::process::exit(2);
    }
    let data_dir =
        paths::data_dir(env_data, handle.path().data_dir().ok()).ok_or("no user data folder")?;
    if selftest.is_none() {
        phang_log::open(&data_dir);
        phang_log::log!(
            "app: started, version {}, {} {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        );
    }
    let web_dir = paths::web_dir(
        std::env::var_os("PHANGLIVE_WEB"),
        handle.path().resource_dir().ok(),
    );
    let cfg = Config {
        data_dir: data_dir.to_string_lossy().into_owned(),
        web_dir: web_dir.to_string_lossy().into_owned(),
        port: 0,
    };
    let engine = match tauri::async_runtime::block_on(phang_server::server::start(cfg)) {
        Ok(e) => Arc::new(e),
        Err(e) => {
            if selftest.is_some() {
                eprintln!("SELFTEST engine failed: {e}");
                std::process::exit(1);
            }
            phang_log::log!("app: the engine did not start: {e}");
            error_window(&handle, &e)?;
            return Ok(());
        }
    };
    let port = engine.port;
    let capture_settings = capture::AllSettings::load(&data_dir);
    let hosts = hosts::Hosts::open(
        &data_dir,
        paths::models_dir(handle.path().resource_dir().ok()),
    );
    let shell = Arc::new(Shell {
        api: EngineApi {
            engine: Arc::clone(&engine),
        },
        engine,
        port,
        data_dir,
        hubs: Mutex::new(HashMap::new()),
        gate: Mutex::new(ingest::FrameGate::default()),
        onair: Mutex::new(onair::OnAir::default()),
        capture: Mutex::new(capture_settings),
        capture_status: Mutex::new(HashMap::new()),
        last_shots: Mutex::new(HashMap::new()),
        avatar_gate: tokio::sync::Mutex::new(()),
        hosts,
        cloud: Mutex::new(cloud::Status {
            enabled: cloud::endpoint().is_some(),
            ..cloud::Status::default()
        }),
        privacy_page_opened: AtomicBool::new(false),
        panel: Mutex::new(None),
        panel_test_page: selftest
            .as_deref()
            .and_then(|u| Url::parse(u).ok())
            .and_then(|u| u.join(selftest::PANEL_PAGE).ok()),
        logins: Mutex::new(HashSet::new()),
        next_label: AtomicU64::new(1),
        quitting: AtomicBool::new(false),
        updates: Mutex::new(update::Updates::new(
            handle.package_info().version.to_string(),
        )),
        exit_started: AtomicBool::new(false),
        exit_ready: AtomicBool::new(false),
        exit_code: AtomicI32::new(0),
    });
    app.manage(Arc::clone(&shell));

    let origin = engine_origin(port);
    // By webview label, not window label: the monitor panel's webviews live in the same window.
    let mut cap = CapabilityBuilder::new("main-ui")
        .remote(origin.clone())
        .local(false)
        .webview(MAIN_LABEL);
    for c in MAIN_COMMANDS {
        cap = cap.permission(permission_for(c));
    }
    app.add_capability(cap)?;

    let main = main_window(&handle, &origin, selftest.is_some())?;
    {
        let app = handle.clone();
        let shell = Arc::clone(&shell);
        main.on_window_event(move |ev| match ev {
            WindowEvent::CloseRequested { api, .. }
                if !shell.exit_started.load(Ordering::SeqCst) =>
            {
                api.prevent_close();
                let app = app.clone();
                let shell = Arc::clone(&shell);
                tauri::async_runtime::spawn(async move { confirm_close(&app, &shell).await });
            }
            // The UI webview no longer fills the window by itself: lay it (and the panel) out.
            WindowEvent::Resized(size) => {
                if let Some(scale) = app
                    .get_window(MAIN_LABEL)
                    .and_then(|w| w.scale_factor().ok())
                {
                    let l = size.to_logical::<f64>(scale);
                    monitor::place(&app, &shell, l.width, l.height);
                }
                // Full screen hides the title bar: measure its inset again.
                let app = app.clone();
                let shell = Arc::clone(&shell);
                tauri::async_runtime::spawn(async move {
                    monitor::measure_top_inset(&app, &shell).await
                });
            }
            WindowEvent::ScaleFactorChanged {
                scale_factor,
                new_inner_size,
                ..
            } => {
                let l = new_inner_size.to_logical::<f64>(*scale_factor);
                monitor::place(&app, &shell, l.width, l.height);
            }
            _ => {}
        });
    }
    {
        let app = handle.clone();
        let shell = Arc::clone(&shell);
        tauri::async_runtime::spawn(async move { monitor::measure_top_inset(&app, &shell).await });
    }
    match selftest {
        Some(url) => {
            let shell = Arc::clone(&shell);
            tauri::async_runtime::spawn(async move { selftest::run(handle, shell, url).await });
        }
        None => {
            tauri::async_runtime::spawn(capture::prune_loop(Arc::clone(&shell)));
            tauri::async_runtime::spawn(awake::run_loop(Arc::clone(&shell)));
            tauri::async_runtime::spawn(recap::run_loop(Arc::clone(&shell)));
            if let Some(url) = cloud::endpoint() {
                tauri::async_runtime::spawn(cloud::send_loop(Arc::clone(&shell), url));
                tauri::async_runtime::spawn(cloud::collect_loop(Arc::clone(&shell)));
                tauri::async_runtime::spawn(hosts::share_loop(Arc::clone(&shell)));
                tauri::async_runtime::spawn(sales::share::run_loop(Arc::clone(&shell)));
            }
            if let Some(url) = hosts::roster::endpoint() {
                tauri::async_runtime::spawn(hosts::roster::run_loop(Arc::clone(&shell), url));
            }
            if avatars::automatic() {
                tauri::async_runtime::spawn(avatars::run_loop(handle.clone(), Arc::clone(&shell)));
            }
            tauri::async_runtime::spawn(update::run_loop(handle.clone(), Arc::clone(&shell)));
            tauri::async_runtime::spawn(update::order_loop(handle.clone(), Arc::clone(&shell)));
            tauri::async_runtime::spawn(sales::run_loop(handle.clone(), Arc::clone(&shell)));
            tauri::async_runtime::spawn(hub::run_loop(handle, shell));
        }
    }
    Ok(())
}

/// `http://127.0.0.1:<port>`: the main UI's origin.
pub fn engine_origin(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// The ACL permission tauri-build generates for an app command.
pub fn permission_for(command: &str) -> String {
    format!("allow-{}", command.replace('_', "-"))
}

/// Same origin as the engine.
pub fn is_engine_url(url: &Url, origin: &str) -> bool {
    url.origin().ascii_serialization() == origin
}

/// The main window: a plain window holding the UI webview (label [`MAIN_LABEL`] too), which
/// `monitor::place` keeps at the window's size, or at its left part while the panel is open.
fn main_window(app: &AppHandle, origin: &str, hidden: bool) -> tauri::Result<Window> {
    let mut url = format!("{origin}/");
    if let Ok(route) = std::env::var("PHANGLIVE_ROUTE")
        && !route.is_empty()
    {
        url.push_str("#/");
        url.push_str(&route);
    }
    let url = Url::parse(&url).map_err(|e| tauri::Error::Anyhow(e.into()))?;
    let nav_origin = origin.to_string();
    let window = WindowBuilder::new(app, MAIN_LABEL)
        .title("ผังไลฟ์")
        .inner_size(1360.0, 860.0)
        .min_inner_size(900.0, 600.0)
        // the UI is light only, so the title bar is too
        .theme(Some(tauri::Theme::Light))
        .background_color(Color(0xf7, 0xf5, 0xf1, 0xff))
        .visible(!hidden)
        .build()?;
    let (w, h) = monitor::logical_size(&window).unwrap_or((1360.0, 860.0));
    let ui = WebviewBuilder::new(MAIN_LABEL, WebviewUrl::External(url))
        .background_color(Color(0xf7, 0xf5, 0xf1, 0xff))
        // The page handles dropped photos itself.
        .disable_drag_drop_handler()
        // The self-test keeps nothing on disk.
        .incognito(hidden)
        .initialization_script(scripts::phang_shim(origin))
        .on_new_window(|url, _| {
            if url.scheme() == "https" {
                let _ = tauri_plugin_opener::open_url(url.as_str(), None::<&str>);
            }
            NewWindowResponse::Deny
        })
        .on_navigation(move |url| {
            if is_engine_url(url, &nav_origin) {
                return true;
            }
            if url.scheme() == "https" {
                let _ = tauri_plugin_opener::open_url(url.as_str(), None::<&str>);
            }
            false
        });
    window.add_child(ui, LogicalPosition::new(0.0, 0.0), LogicalSize::new(w, h))?;
    Ok(window)
}

/// main.js shows the start-up error in the window.
fn error_window(app: &AppHandle, msg: &str) -> tauri::Result<()> {
    let msg: String = msg.chars().filter(|c| !"<>&".contains(*c)).collect();
    let html = format!(
        r#"<meta charset="utf-8"><body style="font-family:sans-serif;padding:40px;background:#f7f5f1;color:#2e2c28"><h2>ผังไลฟ์เปิดไม่สำเร็จ</h2><p>{msg}</p></body>"#
    );
    let url = format!(
        "data:text/html;charset=utf-8,{}",
        ids::encode_uri_component(&html)
    );
    let url = Url::parse(&url).map_err(|e| tauri::Error::Anyhow(e.into()))?;
    WebviewWindowBuilder::new(app, MAIN_LABEL, WebviewUrl::External(url))
        .title("ผังไลฟ์")
        .inner_size(900.0, 600.0)
        .build()?;
    Ok(())
}

/// Ask before closing while lives are on air (the original's DesktopCloseGuard).
async fn confirm_close(app: &AppHandle, shell: &Shell) {
    let live = shell
        .api
        .get("/api/live")
        .await
        .ok()
        .and_then(|v| v.get("items").and_then(Value::as_array).map(Vec::len))
        .unwrap_or(0);
    if live == 0 {
        app.exit(0);
        return;
    }
    let app2 = app.clone();
    let mut d = app
        .dialog()
        .message("ถ้าปิดแอป ไลฟ์ทุกห้องจะหยุด")
        .title(format!("ตอนนี้มีไลฟ์อยู่ {live} ห้อง"))
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "ปิดแอปและหยุดไลฟ์ทั้งหมด".into(),
            "ยกเลิก".into(),
        ));
    if let Some(w) = app.get_window(MAIN_LABEL) {
        d = d.parent(&w);
    }
    d.show(move |close| {
        if close {
            app2.exit(0);
        }
    });
}

/// Exit like the engine's SIGTERM path: stop every live (waiting for ffmpeg), let requests
/// finish, checkpoint the database, then really exit.
/// Brings the main window back when it is minimized or hidden, and on Windows also when it is
/// behind other windows (a Mac has done that already).
#[cfg(any(target_os = "macos", windows))]
fn bring_forward(app: &AppHandle) {
    let app = app.clone();
    // After the caller's callback, not in it: a window coming back may draw at once, and drawing
    // waits for the event loop, which would be waiting for the callback.
    tauri::async_runtime::spawn(async move {
        if let Some(w) = app.get_window(MAIN_LABEL)
            && (cfg!(windows)
                || w.is_minimized().unwrap_or(false)
                || !w.is_visible().unwrap_or(true))
        {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
    });
}

fn on_run_event(app: &AppHandle, event: RunEvent) {
    // The Dock icon was clicked. macOS brings a minimized window back only when the app has no
    // other window open, and it counts the hidden ones (live helper, Partner Center): do it here.
    #[cfg(target_os = "macos")]
    if let RunEvent::Reopen { .. } = event {
        bring_forward(app);
        return;
    }
    if let RunEvent::ExitRequested { api, .. } = event {
        let Some(shell) = app.try_state::<Arc<Shell>>().map(|s| Arc::clone(&s)) else {
            return;
        };
        if shell.exit_ready.load(Ordering::SeqCst) {
            return;
        }
        api.prevent_exit();
        if shell.exit_started.swap(true, Ordering::SeqCst) {
            return;
        }
        shell.quitting.store(true, Ordering::SeqCst);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            hub::close_all(&shell);
            shell.engine.shutdown().await;
            phang_log::log!("app: closed");
            shell.exit_ready.store(true, Ordering::SeqCst);
            app.exit(shell.exit_code.load(Ordering::SeqCst));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_and_origin() {
        assert_eq!(
            permission_for("phang_open_external"),
            "allow-phang-open-external"
        );
        assert_eq!(engine_origin(5123), "http://127.0.0.1:5123");
        let o = engine_origin(5123);
        assert!(is_engine_url(
            &Url::parse("http://127.0.0.1:5123/#/live").unwrap(),
            &o
        ));
        assert!(!is_engine_url(
            &Url::parse("http://127.0.0.1:5124/").unwrap(),
            &o
        ));
        assert!(!is_engine_url(
            &Url::parse("http://localhost:5123/").unwrap(),
            &o
        ));
        assert!(!is_engine_url(
            &Url::parse("https://www.tiktok.com/").unwrap(),
            &o
        ));
    }

    #[test]
    fn main_commands_are_the_shim() {
        assert_eq!(MAIN_COMMANDS.len(), scripts::SHIM_FUNCTIONS.len());
        let shim = scripts::phang_shim("http://127.0.0.1:1");
        for c in MAIN_COMMANDS {
            assert!(shim.contains(&format!("'{c}'")), "{c}");
        }
        assert!(!MAIN_COMMANDS.contains(&"phang_ingest_frame"));
    }
}
