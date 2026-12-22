//! Tauri build step. Every app command gets an ACL permission (`allow-<command>`), so no command
//! is reachable from a page unless a capability grants it: `capabilities/hub-frames.json` (TikTok
//! pages in hub windows → frame ingest only) and the main UI capability added at run time
//! (`src/app.rs`, for the engine's random port).

const COMMANDS: &[&str] = &[
    "phang_ingest_frame",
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

fn main() {
    let attrs = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS));
    if let Err(e) = tauri_build::try_build(attrs) {
        panic!("tauri build: {e:#}");
    }
}
