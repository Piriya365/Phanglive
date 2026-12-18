//! Engine state (Go `server`) and the request path: Host guard → Go mux → handler.
//!
//! The database is phang-core's single `rusqlite` connection behind a mutex (Go
//! `SetMaxOpenConns(1)`). Handlers that only touch the database and the file system run whole
//! on a blocking thread (`spawn_blocking`); handlers that also talk to the network are async and
//! hop to a blocking thread for each database step ([`App::run`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use axum::body::Body;
use bytes::Bytes;
use http::{HeaderValue, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use phang_core::Db;
use phang_replyhub::{HubLine, HubPacer};
use phang_vault::{CookieClient, Vault};
use rusqlite::Connection;

use crate::gojson::{self, J};
use crate::media::ServerHooks;
use crate::model::{self, Account};
use crate::resp::{self, Resp};
use crate::rooms::Room;
use crate::router::{self, H, Mux, Outcome};

/// What a handler sees of the request (Go `*http.Request` parts the handlers use).
#[derive(Debug, Clone)]
pub struct Req {
    pub method: Method,
    /// `r.URL.Path` (decoded).
    pub path: String,
    /// `r.URL.EscapedPath()`.
    pub escaped_path: String,
    pub raw_query: String,
    pub headers: http::HeaderMap,
    /// At most [`gojson::BODY_LIMIT`] bytes (all `readBody` ever looks at).
    pub body: Bytes,
    /// `{wildcard}` values in pattern order (`r.PathValue`).
    pub params: Vec<String>,
}

impl Req {
    /// `r.PathValue(...)` for the n-th wildcard.
    pub fn p(&self, i: usize) -> &str {
        self.params.get(i).map_or("", String::as_str)
    }

    /// `r.URL.Query().Get(key)`.
    pub fn query(&self, key: &str) -> String {
        router::query_get(&self.raw_query, key)
    }

    /// The first JSON value of the body (`readBody` before it fills the target).
    pub fn json(&self) -> Result<J, gojson::DecodeError> {
        gojson::decode_body(&self.body)
    }

    pub fn header(&self, name: &str) -> String {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    }
}

/// Go `server` + the package-level state of the Go engine (rooms, pacer, script cache).
pub struct App {
    pub db: Arc<Db>,
    /// `-data` as given (Go keeps it relative: `/api/system` shows it, stored paths use it).
    pub data_dir: String,
    /// `-web` ("" = no UI routes).
    pub web_dir: String,
    pub vault: Arc<Vault>,
    pub cookie: CookieClient,
    /// ffmpeg/ffprobe and every live (the one owner of `sessions` rows).
    pub media: phang_media::Media,
    pub rooms: Mutex<HashMap<String, Arc<Room>>>,
    pub pacer: Mutex<HubPacer>,
    pub hub_cache: Mutex<HashMap<String, (String, Vec<HubLine>)>>,
    pub rng: Mutex<fastrand::Rng>,
    pub rt: tokio::runtime::Handle,
    pub mux: Mux,
    me: Weak<App>,
}

/// Lock a std mutex, ignoring poisoning (a panicking handler must not wedge the engine).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl App {
    pub fn new(
        db: Db,
        data_dir: String,
        web_dir: String,
        vault: Vault,
        cookie: CookieClient,
        tunables: phang_media::Tunables,
        rt: tokio::runtime::Handle,
    ) -> Arc<App> {
        let with_ui = !web_dir.is_empty();
        let db = Arc::new(db);
        let vault = Arc::new(vault);
        Arc::new_cyclic(|me: &Weak<App>| App {
            media: phang_media::Media::new(
                Arc::clone(&db),
                Arc::clone(&vault),
                &data_dir,
                Arc::new(ServerHooks { app: me.clone() }),
                tunables,
            ),
            db,
            data_dir,
            web_dir,
            vault,
            cookie,
            rooms: Mutex::new(HashMap::new()),
            pacer: Mutex::new(HubPacer::default()),
            hub_cache: Mutex::default(),
            rng: Mutex::new(fastrand::Rng::new()),
            rt,
            mux: Mux::new(with_ui),
            me: me.clone(),
        })
    }

    /// A strong handle to self (for timers and background work).
    pub fn arc(&self) -> Arc<App> {
        self.me.upgrade().expect("app alive while handling")
    }

    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        self.db.conn()
    }

    /// Run blocking work (database, files, processes) off the async threads.
    pub async fn run<R, F>(self: &Arc<Self>, f: F) -> R
    where
        F: FnOnce(&App) -> R + Send + 'static,
        R: Send + 'static,
    {
        let me = Arc::clone(self);
        match tokio::task::spawn_blocking(move || f(&me)).await {
            Ok(r) => r,
            Err(e) => std::panic::resume_unwind(e.into_panic()),
        }
    }

    pub fn get_setting(&self, k: &str) -> String {
        self.db.get_setting(k)
    }

    pub fn set_setting(&self, k: &str, v: &str) -> rusqlite::Result<()> {
        self.db.set_setting(k, v)
    }

    pub fn load_account(&self, id: &str) -> Option<Account> {
        model::load_account(&self.conn(), id)
    }

    /// Go `audit(action, accountID, detail)`: the account's name goes in front of the detail.
    pub fn audit(&self, action: &str, account_id: &str, detail: &str) {
        let mut d = detail.to_string();
        if !account_id.is_empty()
            && let Some(a) = self.load_account(account_id)
        {
            d = phang_core::db::audit_detail(&a.display_name(), detail);
        }
        let _ = self.db.audit(action, &d);
    }

    /// Go `ffmpeg()` ("" when not found).
    pub fn ffmpeg(&self) -> String {
        phang_media::tools::display(&phang_media::tools::ffmpeg_path(&self.db))
    }

    /// Go `ffprobe()`: next to the ffmpeg override when there is one.
    pub fn ffprobe(&self) -> String {
        phang_media::tools::display(&phang_media::tools::ffprobe_path(&self.db))
    }

    /// `filepath.Join(s.dataDir, parts...)`.
    pub fn data_path(&self, parts: &[&str]) -> String {
        let mut all = vec![self.data_dir.as_str()];
        all.extend_from_slice(parts);
        crate::gopath::join(&all)
    }

    pub fn rand_intn(&self, n: u64) -> u64 {
        lock(&self.rng).u64(..n.max(1))
    }
}

// ---------------------------------------------------------------- request path

/// Read the body, keeping at most `limit` bytes (the rest is not read; hyper closes the
/// connection if it was not drained).
async fn read_body(body: Body, limit: usize) -> Bytes {
    let mut out = Vec::new();
    let mut body = body;
    while out.len() < limit {
        match body.frame().await {
            Some(Ok(f)) => {
                if let Ok(d) = f.into_data() {
                    out.extend_from_slice(&d);
                }
            }
            _ => break,
        }
    }
    out.truncate(limit);
    Bytes::from(out)
}

/// The whole engine as one request handler: guard, mux, handler.
pub async fn handle(app: Arc<App>, req: Request<Body>) -> Resp {
    // Go `guard`: only 127.0.0.1 / localhost (DNS-rebinding protection).
    let authority = req.uri().authority().map(|a| a.as_str().to_string());
    let host_header = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let host = phang_core::guard::effective_host(authority.as_deref(), host_header.as_deref());
    if phang_core::guard::check_host(host) == phang_core::guard::Verdict::Forbidden {
        return resp::http_error(403, "forbidden");
    }
    // net/http answers `OPTIONS *` itself.
    if req.method() == Method::OPTIONS && req.uri().path() == "*" {
        let mut r = resp::empty(200);
        r.headers_mut()
            .insert(header::CONTENT_LENGTH, HeaderValue::from_static("0"));
        return r;
    }
    let raw_path = req.uri().path().to_string();
    let Some((path, escaped)) = router::request_paths(&raw_path) else {
        return resp::bad_request_close();
    };
    let raw_query = req.uri().query().unwrap_or("").to_string();
    let method = req.method().clone();
    let outcome = app.mux.find(method.as_str(), &escaped, &raw_query);
    let (parts, body) = req.into_parts();
    let (h, params) = match outcome {
        Outcome::Redirect(loc) => return resp::redirect(&method, &loc),
        Outcome::NotFound => return resp::not_found(),
        Outcome::MethodNotAllowed(allow) => {
            let mut r = resp::http_error(405, "Method Not Allowed");
            if let Ok(v) = HeaderValue::from_str(&allow) {
                r.headers_mut().insert(header::ALLOW, v);
            }
            return r;
        }
        Outcome::Handler(h, params) => (h, params),
    };
    let body = read_body(body, gojson::BODY_LIMIT).await;
    let req = Req {
        method,
        path,
        escaped_path: escaped,
        raw_query,
        headers: parts.headers,
        body,
        params,
    };
    let mut r = dispatch(app, h, req).await;
    if r.status() == StatusCode::NO_CONTENT {
        r.headers_mut().remove(header::CONTENT_TYPE);
    }
    r
}

async fn dispatch(app: Arc<App>, h: H, req: Req) -> Resp {
    match h {
        H::Verify => app.h_verify(req.p(0).to_string()).await,
        H::SetCookie => app.h_set_cookie(req).await,
        H::ApiCall => app.h_api_call(req).await,
        H::PutTelegram => app.h_put_telegram(req).await,
        H::DiscoverTelegram => app.h_discover_telegram().await,
        H::TestTelegram => app.h_test_telegram().await,
        H::TryAi => app.h_try_ai(req).await,
        H::StartLive => app.h_start_live(req.p(0).to_string()).await,
        H::PrepareVideo => app.h_prepare_video(req.p(0).to_string()).await,
        _ => app.run(move |a| a.sync_handler(h, &req)).await,
    }
}

impl App {
    fn sync_handler(&self, h: H, r: &Req) -> Resp {
        match h {
            H::Health => resp::json(
                200,
                &J::map([
                    ("ok", J::Bool(true)),
                    ("version", J::str(phang_core::cli::APP_VERSION)),
                ]),
            ),
            H::System => self.h_system(),
            H::PutSettings => self.h_put_settings(r),
            H::ListAccounts => self.h_list_accounts(),
            H::CreateAccount => self.h_create_account(r),
            H::GetAccount => self.h_get_account(r.p(0)),
            H::UpdateAccount => self.h_update_account(r),
            H::DeleteAccount => self.h_delete_account(r.p(0)),
            H::ClearCookie => self.h_clear_cookie(r.p(0)),
            H::ListRules => self.h_list_rules(r.p(0)),
            H::CreateRule => self.h_create_rule(r),
            H::UpdateRule => self.h_update_rule(r),
            H::DeleteRule => self.h_delete_rule(r.p(0)),
            H::TestRules => self.h_test_rules(r),
            H::StopLive => self.h_stop_live(r.p(0)),
            H::LiveAll => self.h_live_all(),
            H::Sessions => self.h_sessions(r),
            H::SessionSummary => self.h_session_summary(r),
            H::Session => self.h_session(r.p(0)),
            H::ListVideos => self.h_list_videos(),
            H::ImportVideos => self.h_import_videos(r),
            H::DeleteVideo => self.h_delete_video(r.p(0)),
            H::Thumb => self.h_thumb(r),
            H::VideoFile => self.h_video_file(r),
            H::ListPlaylists => self.h_list_playlists(),
            H::CreatePlaylist => self.h_create_playlist(r),
            H::RenamePlaylist => self.h_rename_playlist(r),
            H::DeletePlaylist => self.h_delete_playlist(r.p(0)),
            H::AddItems => self.h_add_items(r),
            H::Reorder => self.h_reorder(r),
            H::RemoveItem => self.h_remove_item(r.p(0)),
            H::PutCues => self.h_put_cues(r),
            H::GetOptions => self.h_get_options(r.p(0)),
            H::PutOptions => self.h_put_options(r),
            H::SetOverlay => self.h_set_overlay(r),
            H::ClearOverlay => self.h_clear_overlay(r.p(0)),
            H::OverlayImage => self.h_overlay_image(r),
            H::ListProducts => self.h_list_products(r.p(0)),
            H::ImportProducts => self.h_import_products(r),
            H::ClearProducts => self.h_clear_products(r.p(0)),
            H::AllProducts => self.h_list_products(""),
            H::ListPlaylistRules => self.h_list_playlist_rules(r.p(0)),
            H::CreatePlaylistRule => self.h_create_playlist_rule(r),
            H::Audit => self.h_audit(),
            H::GetTelegram => self.h_get_telegram(),
            H::GetAi => self.h_get_ai(),
            H::PutAi => self.h_put_ai(r),
            H::Diagnostics => self.h_diagnostics(),
            H::RoomState => self.h_room_state(r.p(0)),
            H::RoomComments => self.h_room_comments(r.p(0)),
            H::RoomReply => self.h_room_reply(r),
            H::RoomPin => self.h_room_pin(r),
            H::KeeperState => self.h_keeper_state(r),
            H::KeeperChat => self.h_keeper_chat(r),
            H::KeeperOutbox => self.h_keeper_outbox(r),
            H::KeeperResult => self.h_keeper_result(r),
            H::KeeperGmv => self.h_keeper_gmv(r),
            H::KeeperRoom => self.h_keeper_room(r),
            H::GetHub => self.h_get_hub(),
            H::PutHub => self.h_put_hub(r),
            H::TestHub => self.h_test_hub(r),
            H::AddHubChannel => self.h_add_hub_channel(r),
            H::EditHubChannel => self.h_edit_hub_channel(r),
            H::RemoveHubChannel => self.h_remove_hub_channel(r.p(0)),
            H::PromoNow => self.h_promo_now(r),
            H::Web => self.h_web(r),
            // Async handlers are dispatched before this point.
            H::Verify
            | H::SetCookie
            | H::ApiCall
            | H::PutTelegram
            | H::DiscoverTelegram
            | H::TestTelegram
            | H::TryAi
            | H::StartLive
            | H::PrepareVideo => resp::not_found(),
        }
    }
}
