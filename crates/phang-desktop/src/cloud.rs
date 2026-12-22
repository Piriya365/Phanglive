//! Sends every live's snapshots, comments, hosts' times (`hosts.rs`) and sales (`sales/share.rs`) to the developer's Supabase (Edge Function
//! `phanglive-ingest`, see `supabase/functions/phanglive-ingest/api.ts`).
//!
//! Nothing is sent straight away: snapshots and comments first go into an outbox folder
//! (`<data>/cloud/outbox`), and [`send_loop`] works through it, oldest first. With no network the
//! outbox waits; nothing is lost when the app quits. A snapshot the seller doesn't keep on this
//! computer (`keepLocal` off) lives in the outbox only until it is sent.
//!
//! No login: the install has a random device id and secret (`<data>/cloud/device.json`); the
//! function registers the device on the first `hello` and keeps only the secret's hash.
//!
//! Off when `PHANGLIVE_CLOUD_URL` is `off`, and in tests and the self-test (`PHANGLIVE_DATA` set)
//! unless `PHANGLIVE_CLOUD_URL` names a server.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app::{Shell, lock};
use crate::ids;

pub const DEFAULT_URL: &str =
    "https://ixcjzqwcymxziwllpijv.supabase.co/functions/v1/phanglive-ingest";
/// The folder under the data folder.
pub const DIR: &str = "cloud";
/// The function takes at most this many comments a request.
pub const MAX_COMMENTS: usize = 1000;
/// How often the comments of open lives are looked at.
const COLLECT_EVERY: Duration = Duration::from_secs(5);
/// How often the outbox is looked at when it is empty or everything went.
const SEND_EVERY: Duration = Duration::from_secs(3);
/// The longest wait after failures.
const MAX_BACKOFF: Duration = Duration::from_secs(300);

/// Where to send, or `None` when sending is off (see the module docs).
pub fn endpoint() -> Option<String> {
    endpoint_from(
        std::env::var("PHANGLIVE_CLOUD_URL").ok().as_deref(),
        std::env::var_os("PHANGLIVE_DATA").is_some_and(|v| !v.is_empty()),
    )
}

pub fn endpoint_from(env_url: Option<&str>, scratch_data: bool) -> Option<String> {
    match env_url.map(str::trim) {
        Some("off" | "0" | "false") => None,
        Some(u) if u.starts_with("http://") || u.starts_with("https://") => {
            Some(u.trim_end_matches('/').to_string())
        }
        _ if scratch_data => None,
        _ => Some(DEFAULT_URL.to_string()),
    }
}

/// What the capture card shows.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub enabled: bool,
    /// Items in the outbox (snapshots + comment batches).
    pub pending: usize,
    /// Since the app was opened; what is there now is [`Client::stored`].
    pub sent_snapshots: u64,
    pub sent_comments: u64,
    /// Local time (`HH:MM:SS`) of the last thing sent.
    pub last_sent_at: Option<String>,
    /// Why sending is stuck (no network, server error); cleared when something goes.
    pub error: Option<String>,
}

// ---------- the device ----------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub secret: String,
}

impl Device {
    fn new() -> Self {
        let secret = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            secret,
        }
    }

    fn valid(&self) -> bool {
        uuid::Uuid::parse_str(&self.id).is_ok()
            && self.secret.len() == 64
            && self.secret.bytes().all(|b| b.is_ascii_hexdigit())
    }

    /// The install's device, made (and saved, readable only by this user) the first time.
    pub fn load_or_create(dir: &Path) -> io::Result<Self> {
        let path = dir.join("device.json");
        if let Ok(b) = std::fs::read(&path)
            && let Ok(d) = serde_json::from_slice::<Self>(&b)
            && d.valid()
        {
            return Ok(d);
        }
        std::fs::create_dir_all(dir)?;
        let d = Self::new();
        write_atomic(&path, &serde_json::to_vec_pretty(&d)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(d)
    }
}

// ---------- the outbox ----------

/// One comment as the function takes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentOut {
    pub key: String,
    pub at: String,
    pub kind: String,
    pub nickname: String,
    pub unique_id: String,
    pub text: String,
    pub status: String,
}

/// One person's time on camera in a live: a name and times, nothing about the face.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonOut {
    pub key: String,
    pub name: String,
    pub seconds: i64,
    pub spans: Vec<SpanOut>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpanOut {
    /// UTC, RFC 3339.
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Entry {
    Comments {
        handle: String,
        live: String,
        started_at: Option<String>,
        comments: Vec<CommentOut>,
    },
    /// Everyone's time so far in a live; takes the place of what was sent before.
    Hosts {
        handle: String,
        live: String,
        started_at: Option<String>,
        people: Vec<PersonOut>,
    },
    /// A followed live and what sold in it so far, as the function takes it; takes the place of
    /// what was sent before.
    Sales { body: Value },
    /// Some of what was said in it.
    Said { body: Value },
    Snapshot {
        /// The JPEG: in the seller's folder, or the outbox's `files` folder.
        file: PathBuf,
        /// Delete the file once sent (it is not kept on this computer).
        delete_after: bool,
        handle: String,
        live: String,
        started_at: Option<String>,
        /// UTC, RFC 3339.
        taken_at: String,
        /// Local `YYYY-MM-DD/HH-MM-SS` (the name it has on the server).
        local: String,
        video: bool,
    },
}

pub struct Outbox {
    pub dir: PathBuf,
}

impl Outbox {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join(DIR).join("outbox"),
        }
    }

    /// Where a snapshot that is not kept on this computer waits.
    pub fn files_dir(&self) -> PathBuf {
        self.dir.join("files")
    }

    /// A fresh, sortable name: `<ms>-<random>`.
    fn name() -> String {
        format!(
            "{:013}-{:08x}",
            chrono::Utc::now().timestamp_millis(),
            fastrand::u32(..)
        )
    }

    pub fn put(&self, entry: &Entry) -> io::Result<PathBuf> {
        self.put_as(entry, &Self::name())
    }

    fn put_as(&self, entry: &Entry, name: &str) -> io::Result<PathBuf> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(format!("{name}.json"));
        write_atomic(&path, &serde_json::to_vec(entry)?)?;
        Ok(path)
    }

    /// Like `put`, in the place of the one still waiting with the same `tag` (letters, digits,
    /// `-` and `_`).
    pub fn put_latest(&self, entry: &Entry, tag: &str) -> io::Result<PathBuf> {
        let mark = format!("~{tag}.json");
        let old = self.list();
        let path = self.put_as(entry, &format!("{}~{tag}", Self::name()))?;
        for p in old {
            let same = p.file_name().and_then(|n| n.to_str());
            if same.is_some_and(|n| n.ends_with(&mark)) {
                let _ = std::fs::remove_file(p);
            }
        }
        Ok(path)
    }

    /// Saves a JPEG that only the outbox keeps; its path.
    pub fn put_file(&self, jpeg: &[u8]) -> io::Result<PathBuf> {
        let dir = self.files_dir();
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.jpg", Self::name()));
        write_atomic(&path, jpeg)?;
        Ok(path)
    }

    /// Entries, oldest first.
    pub fn list(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&self.dir)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "json"))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    /// Takes an entry out, with its JPEG when only the outbox kept that.
    pub fn done(&self, path: &Path, entry: Option<&Entry>) {
        if let Some(Entry::Snapshot {
            file,
            delete_after: true,
            ..
        }) = entry
            && file.starts_with(self.files_dir())
        {
            let _ = std::fs::remove_file(file);
        }
        let _ = std::fs::remove_file(path);
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

// ---------- comments ----------

/// The same comment always gets the same key, whether it comes from the live room (which has
/// ids) or, after the live, from the database (which hasn't).
pub fn comment_key(c: &Value) -> String {
    let s = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("");
    let raw = format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{}",
        s("at"),
        s("kind"),
        s("user"),
        s("text")
    );
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, raw.as_bytes()).to_string()
}

pub fn comment_out(c: &Value) -> Option<CommentOut> {
    let s = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let at = s("at");
    if at.is_empty() {
        return None;
    }
    Some(CommentOut {
        key: comment_key(c),
        at,
        kind: s("kind"),
        nickname: s("user"),
        unique_id: s("uniqueId"),
        text: s("text"),
        status: s("status"),
    })
}

/// Comments of `resp` (`GET /api/live/{sid}/comments`) not in `seen` (by key and status, so a
/// reply that went out is sent again with its new status), marking them seen.
pub fn new_comments(resp: &Value, seen: &mut HashSet<String>) -> Vec<CommentOut> {
    resp.get("comments")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(comment_out)
                .filter(|c| seen.insert(format!("{}|{}", c.key, c.status)))
                .collect()
        })
        .unwrap_or_default()
}

/// The comment batches of one look at a live, at most [`MAX_COMMENTS`] each.
pub fn comment_entries(
    handle: &str,
    session_id: &str,
    started_at: Option<String>,
    comments: Vec<CommentOut>,
) -> Vec<Entry> {
    comments
        .chunks(MAX_COMMENTS)
        .map(|c| Entry::Comments {
            handle: handle.to_string(),
            live: session_id.to_string(),
            started_at: started_at.clone(),
            comments: c.to_vec(),
        })
        .collect()
}

/// Whether the function will take this live: a TikTok handle and a session id it accepts.
pub fn sendable(handle: &str, session_id: &str) -> bool {
    ids::is_handle(handle)
        && (1..=80).contains(&session_id.len())
        && session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

/// Puts the new comments of every open live into the outbox every few seconds (and once more
/// after its window closes, for the last ones).
pub async fn collect_loop(shell: Arc<Shell>) {
    let outbox = Outbox::new(&shell.data_dir);
    let mut seen: HashMap<String, HashSet<String>> = HashMap::new();
    let mut open: HashMap<String, String> = HashMap::new();
    loop {
        tokio::time::sleep(COLLECT_EVERY).await;
        if shell.quitting.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let now: HashMap<String, String> = lock(&shell.hubs)
            .values()
            .map(|e| (e.session_id.clone(), e.handle.clone()))
            .collect();
        // Closed since the last look: one more look, then forget it.
        let closed: Vec<(String, String)> = open
            .iter()
            .filter(|(sid, _)| !now.contains_key(*sid))
            .map(|(s, h)| (s.clone(), h.clone()))
            .collect();
        for (sid, handle) in now.iter().chain(closed.iter().map(|(s, h)| (s, h))) {
            collect_one(
                &shell,
                &outbox,
                seen.entry(sid.clone()).or_default(),
                sid,
                handle,
            )
            .await;
        }
        for (sid, _) in &closed {
            seen.remove(sid);
        }
        open = now;
    }
}

async fn collect_one(
    shell: &Shell,
    outbox: &Outbox,
    seen: &mut HashSet<String>,
    sid: &str,
    hub_handle: &str,
) {
    let Ok(resp) = shell.api.get(&format!("/api/live/{sid}/comments")).await else {
        return;
    };
    let handle = resp
        .get("handle")
        .and_then(Value::as_str)
        .filter(|h| !h.is_empty())
        .unwrap_or(hub_handle)
        .trim_start_matches('@')
        .to_string();
    let live = lock(&shell.onair).live(sid);
    if !sendable(&handle, &live.key) {
        return;
    }
    let started_at = live.started_at.or_else(|| {
        resp.get("startedAt")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    });
    let fresh = new_comments(&resp, seen);
    for e in comment_entries(&handle, &live.key, started_at, fresh) {
        if let Err(err) = outbox.put(&e) {
            phang_log::log!("cloud: outbox: {err}");
        }
    }
}

// ---------- snapshots ----------

/// Where a new snapshot goes into the outbox (called by the capture loop).
pub struct SnapshotJob {
    pub handle: String,
    /// The broadcast (see `onair.rs`).
    pub live: crate::onair::LiveRef,
    pub at: chrono::DateTime<chrono::Local>,
    pub video: bool,
}

impl SnapshotJob {
    pub fn entry(&self, file: PathBuf, delete_after: bool) -> Entry {
        Entry::Snapshot {
            file,
            delete_after,
            handle: self.handle.clone(),
            live: self.live.key.clone(),
            started_at: self.live.started_at.clone(),
            taken_at: self
                .at
                .with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            local: self.at.format("%Y-%m-%d/%H-%M-%S").to_string(),
            video: self.video,
        }
    }
}

// ---------- sending ----------

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    /// Try again later (no network, server busy or failing).
    Retry(String),
    /// The server will never take it (bad data, file gone): drop it.
    Drop(String),
    /// The server doesn't know this device yet: say hello first.
    Unknown,
}

/// What an answer means.
pub fn classify(status: u16, body: &str) -> Result<(), SendError> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    let code = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/code")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    match status {
        401 if code == "unknown_device" => Err(SendError::Unknown),
        // A wrong secret can't fix itself; keep the data and say so.
        401 => Err(SendError::Retry(format!("เซิร์ฟเวอร์ไม่รับเครื่องนี้ ({code})"))),
        408 | 429 => Err(SendError::Retry(format!("เซิร์ฟเวอร์ไม่ว่าง (HTTP {status})"))),
        400..=499 => Err(SendError::Drop(format!("HTTP {status} {code}"))),
        _ => Err(SendError::Retry(format!("เซิร์ฟเวอร์ขัดข้อง (HTTP {status})"))),
    }
}

pub struct Client {
    http: reqwest::Client,
    url: String,
    device: Device,
}

pub fn http() -> reqwest::Client {
    // reqwest is built without a TLS provider of its own: install aws-lc (as phang-vault uses).
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_default()
}

impl Client {
    pub fn new(url: String, device: Device) -> Self {
        Self {
            http: http(),
            url,
            device,
        }
    }

    fn req(&self, method: reqwest::Method, url: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, url)
            .header("x-phang-device", &self.device.id)
            .header("authorization", format!("Bearer {}", self.device.secret))
    }

    async fn finish(rb: reqwest::RequestBuilder) -> Result<(), SendError> {
        Self::answer(rb).await.map(drop)
    }

    async fn answer(rb: reqwest::RequestBuilder) -> Result<String, SendError> {
        let resp = rb
            .send()
            .await
            .map_err(|_| SendError::Retry("ต่ออินเทอร์เน็ตไม่ได้".into()))?;
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        classify(status, &body)?;
        Ok(body)
    }

    pub async fn hello(&self) -> Result<(), SendError> {
        let body = serde_json::json!({
            "platform": std::env::consts::OS,
            "appVersion": env!("CARGO_PKG_VERSION"),
        });
        let rb = self
            .req(reqwest::Method::POST, &format!("{}/v1/hello", self.url))
            .header("content-type", "application/json")
            .body(body.to_string());
        Self::finish(rb).await
    }

    /// What the server has now of a channel from this computer: `{snapshots, comments}`.
    pub async fn stored(&self, handle: &str) -> Result<Value, SendError> {
        let mut url = url::Url::parse(&format!("{}/v1/stored", self.url))
            .map_err(|e| SendError::Drop(e.to_string()))?;
        url.query_pairs_mut().append_pair("handle", handle);
        let rb = self
            .req(reqwest::Method::GET, url.as_str())
            .timeout(Duration::from_secs(10));
        let body = Self::answer(rb).await?;
        serde_json::from_str(&body).map_err(|e| SendError::Retry(e.to_string()))
    }

    async fn post(&self, what: &str, body: &Value) -> Result<(), SendError> {
        let rb = self
            .req(reqwest::Method::POST, &format!("{}/v1/{what}", self.url))
            .header("content-type", "application/json")
            .body(body.to_string());
        Self::finish(rb).await
    }

    pub async fn send(&self, entry: &Entry) -> Result<(), SendError> {
        match entry {
            Entry::Comments {
                handle,
                live,
                started_at,
                comments,
            } => {
                let body = serde_json::json!({
                    "handle": handle,
                    "live": {"key": live, "startedAt": started_at},
                    "comments": comments,
                });
                let rb = self
                    .req(reqwest::Method::POST, &format!("{}/v1/comments", self.url))
                    .header("content-type", "application/json")
                    .body(body.to_string());
                Self::finish(rb).await
            }
            Entry::Hosts {
                handle,
                live,
                started_at,
                people,
            } => {
                let body = serde_json::json!({
                    "handle": handle,
                    "live": {"key": live, "startedAt": started_at},
                    "people": people,
                });
                let rb = self
                    .req(reqwest::Method::POST, &format!("{}/v1/hosts", self.url))
                    .header("content-type", "application/json")
                    .body(body.to_string());
                Self::finish(rb).await
            }
            Entry::Sales { body } => self.post("sales", body).await,
            Entry::Said { body } => self.post("said", body).await,
            Entry::Snapshot {
                file,
                handle,
                live,
                started_at,
                taken_at,
                local,
                video,
                ..
            } => {
                let jpeg = match tokio::fs::read(file).await {
                    Ok(b) => b,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        return Err(SendError::Drop("ไม่พบไฟล์ภาพ (ถูกลบไปแล้ว)".into()));
                    }
                    Err(e) => return Err(SendError::Retry(format!("อ่านไฟล์ภาพไม่ได้: {e}"))),
                };
                let mut url = url::Url::parse(&format!("{}/v1/snapshot", self.url))
                    .map_err(|e| SendError::Drop(e.to_string()))?;
                url.query_pairs_mut()
                    .append_pair("handle", handle)
                    .append_pair("live", live)
                    .append_pair("startedAt", started_at.as_deref().unwrap_or(""))
                    .append_pair("takenAt", taken_at)
                    .append_pair("local", local)
                    .append_pair("video", if *video { "1" } else { "0" });
                let rb = self
                    .req(reqwest::Method::PUT, url.as_str())
                    .header("content-type", "image/jpeg")
                    .body(jpeg);
                Self::finish(rb).await
            }
        }
    }
}

/// Works through the outbox for as long as the app runs.
pub async fn send_loop(shell: Arc<Shell>, url: String) {
    let outbox = Outbox::new(&shell.data_dir);
    let device = match Device::load_or_create(&shell.data_dir.join(DIR)) {
        Ok(d) => d,
        Err(e) => {
            phang_log::log!("cloud: device: {e}");
            lock(&shell.cloud).error = Some(format!("สร้างรหัสเครื่องไม่ได้: {e}"));
            return;
        }
    };
    let client = Client::new(url, device);
    let mut greeted = false;
    let mut failures = 0u32;
    loop {
        if shell.quitting.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let list = outbox.list();
        lock(&shell.cloud).pending = list.len();
        let mut stuck: Option<String> = None;
        if !list.is_empty() && !greeted {
            match client.hello().await {
                Ok(()) => greeted = true,
                Err(SendError::Retry(e) | SendError::Drop(e)) => stuck = Some(e),
                Err(SendError::Unknown) => stuck = Some("เซิร์ฟเวอร์ไม่รับเครื่องนี้".into()),
            }
        }
        if greeted {
            for path in list.iter().take(50) {
                let entry = std::fs::read(path)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Entry>(&b).ok());
                let Some(entry) = entry else {
                    // Half-written or from another version: nothing to send.
                    outbox.done(path, None);
                    continue;
                };
                match client.send(&entry).await {
                    Ok(()) => {
                        outbox.done(path, Some(&entry));
                        let mut st = lock(&shell.cloud);
                        match &entry {
                            Entry::Comments { comments, .. } => {
                                st.sent_comments += comments.len() as u64;
                            }
                            Entry::Snapshot { .. } => st.sent_snapshots += 1,
                            Entry::Hosts { .. } | Entry::Sales { .. } | Entry::Said { .. } => {}
                        }
                        st.pending = st.pending.saturating_sub(1);
                        st.last_sent_at = Some(chrono::Local::now().format("%H:%M:%S").to_string());
                        st.error = None;
                    }
                    Err(SendError::Drop(e)) => {
                        phang_log::log!("cloud: dropped {}: {e}", path.display());
                        outbox.done(path, Some(&entry));
                    }
                    Err(SendError::Unknown) => {
                        greeted = false;
                        stuck = Some("กำลังลงทะเบียนเครื่องใหม่".into());
                        break;
                    }
                    Err(SendError::Retry(e)) => {
                        stuck = Some(e);
                        break;
                    }
                }
            }
        }
        let wait = match &stuck {
            Some(e) => {
                failures += 1;
                if failures <= 3 || failures.is_multiple_of(20) {
                    phang_log::log!("cloud: {e}");
                }
                lock(&shell.cloud).error = Some(e.clone());
                backoff(failures)
            }
            None => {
                failures = 0;
                SEND_EVERY
            }
        };
        tokio::time::sleep(wait).await;
    }
}

/// 5 s, 10 s, 20 s, … up to [`MAX_BACKOFF`].
pub fn backoff(failures: u32) -> Duration {
    let secs = 5u64.saturating_mul(1u64 << failures.saturating_sub(1).min(10));
    Duration::from_secs(secs).min(MAX_BACKOFF)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("phang-cloud-{name}-{}", fastrand::u64(..)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn endpoint_rules() {
        assert_eq!(endpoint_from(None, false).as_deref(), Some(DEFAULT_URL));
        assert_eq!(endpoint_from(None, true), None);
        assert_eq!(endpoint_from(Some("off"), false), None);
        assert_eq!(
            endpoint_from(Some("http://127.0.0.1:9/fn/"), true).as_deref(),
            Some("http://127.0.0.1:9/fn")
        );
        assert_eq!(
            endpoint_from(Some("junk"), false).as_deref(),
            Some(DEFAULT_URL)
        );
    }

    #[test]
    fn device_is_made_once() {
        let d = scratch("device");
        let a = Device::load_or_create(&d).unwrap();
        assert!(a.valid());
        assert_eq!(Device::load_or_create(&d).unwrap(), a);
        std::fs::write(d.join("device.json"), b"{}").unwrap();
        let b = Device::load_or_create(&d).unwrap();
        assert!(b.valid() && b != a);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn comment_keys_match_room_and_database() {
        let room = json!({"id": "7400", "user": "ป๊อบ", "uniqueId": "pop", "text": "ราคา?", "at": "2026-12-14T11:00:05Z", "kind": "viewer", "status": ""});
        let db = json!({"user": "ป๊อบ", "text": "ราคา?", "at": "2026-12-14T11:00:05Z", "kind": "viewer", "source": "", "status": ""});
        assert_eq!(comment_key(&room), comment_key(&db));
        let other = json!({"user": "ป๊อบ", "text": "ราคา??", "at": "2026-12-14T11:00:05Z", "kind": "viewer"});
        assert_ne!(comment_key(&room), comment_key(&other));
    }

    #[test]
    fn only_new_comments_and_status_changes() {
        let mut seen = HashSet::new();
        let r1 = json!({"comments": [
            {"user": "a", "text": "1", "at": "2026-12-14T11:00:00Z", "kind": "viewer"},
            {"user": "ร้าน", "text": "ตอบ", "at": "2026-12-14T11:00:01Z", "kind": "reply", "status": "queued"},
            {"user": "no time", "text": "x"},
        ]});
        assert_eq!(new_comments(&r1, &mut seen).len(), 2);
        assert_eq!(new_comments(&r1, &mut seen).len(), 0);
        let mut r2 = r1.clone();
        r2["comments"][1]["status"] = json!("sent");
        let again = new_comments(&r2, &mut seen);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].status, "sent");
    }

    #[test]
    fn comment_batches_are_capped() {
        let c = CommentOut {
            key: "k".into(),
            at: "2026-12-14T11:00:00Z".into(),
            kind: String::new(),
            nickname: String::new(),
            unique_id: String::new(),
            text: String::new(),
            status: String::new(),
        };
        let es = comment_entries("shop", "s1", None, vec![c; MAX_COMMENTS * 2 + 1]);
        assert_eq!(es.len(), 3);
    }

    #[test]
    fn sendable_lives() {
        assert!(sendable("shop.th", "6763a1b2c3d4e5f6a7b8c9d0"));
        assert!(!sendable("", "s"));
        assert!(!sendable("shop", ""));
        assert!(!sendable("shop", "a/b"));
        assert!(!sendable("bad handle", "s"));
    }

    #[test]
    fn outbox_order_and_cleanup() {
        let d = scratch("outbox");
        let ob = Outbox::new(&d);
        assert!(ob.list().is_empty());
        let jpeg = ob.put_file(&[0xff, 0xd8, 1]).unwrap();
        let job = SnapshotJob {
            handle: "shop".into(),
            live: crate::onair::LiveRef {
                key: "s1".into(),
                started_at: None,
            },
            at: chrono::Local::now(),
            video: true,
        };
        let e1 = job.entry(jpeg.clone(), true);
        let p1 = ob.put(&e1).unwrap();
        std::thread::sleep(Duration::from_millis(2));
        let e2 = comment_entries("shop", "s1", None, vec![]).pop();
        assert!(e2.is_none());
        let kept = d.join("kept.jpg");
        std::fs::write(&kept, b"x").unwrap();
        let p2 = ob.put(&job.entry(kept.clone(), false)).unwrap();
        assert_eq!(ob.list(), vec![p1.clone(), p2.clone()]);
        let back: Entry = serde_json::from_slice(&std::fs::read(&p1).unwrap()).unwrap();
        assert_eq!(back, e1);
        ob.done(&p1, Some(&e1));
        assert!(!jpeg.exists() && !p1.exists());
        // A file the seller keeps is never deleted, even if the entry says so.
        let odd = job.entry(kept.clone(), true);
        ob.done(&p2, Some(&odd));
        assert!(kept.exists() && !p2.exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn snapshot_entry_times() {
        use chrono::TimeZone;
        let at = chrono::Local
            .with_ymd_and_hms(2026, 12, 14, 18, 5, 9)
            .unwrap();
        let job = SnapshotJob {
            handle: "shop".into(),
            live: crate::onair::LiveRef {
                key: "s1".into(),
                started_at: None,
            },
            at,
            video: false,
        };
        let Entry::Snapshot {
            local, taken_at, ..
        } = job.entry("x.jpg".into(), false)
        else {
            panic!()
        };
        assert_eq!(local, "2026-12-14/18-05-09");
        assert_eq!(
            taken_at,
            at.with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        );
        assert!(taken_at.ends_with('Z') && taken_at.len() == 20);
    }

    #[test]
    fn answers() {
        assert_eq!(classify(200, "{}"), Ok(()));
        assert_eq!(
            classify(401, r#"{"error":{"code":"unknown_device"}}"#),
            Err(SendError::Unknown)
        );
        assert!(matches!(
            classify(401, r#"{"error":{"code":"bad_secret"}}"#),
            Err(SendError::Retry(_))
        ));
        assert!(matches!(classify(400, "{}"), Err(SendError::Drop(_))));
        assert!(matches!(classify(413, "{}"), Err(SendError::Drop(_))));
        assert!(matches!(classify(429, "{}"), Err(SendError::Retry(_))));
        assert!(matches!(classify(500, ""), Err(SendError::Retry(_))));
    }

    /// Against a real function: `PHANGLIVE_CLOUD_TEST_URL=<url> cargo test -p phang-desktop
    /// cloud::tests::real_server -- --ignored` (sends to a fresh test device, channel `phanglive.test`).
    #[test]
    #[ignore]
    fn real_server() {
        let url = std::env::var("PHANGLIVE_CLOUD_TEST_URL").expect("PHANGLIVE_CLOUD_TEST_URL");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let d = scratch("real");
            let device = Device::load_or_create(&d).unwrap();
            println!("test device {}", device.id);
            let client = Client::new(url, device);
            let job = SnapshotJob {
                handle: "phanglive.test".into(),
                live: crate::onair::LiveRef {
                key: "rust-test-1".into(),
                started_at: None,
            },
                at: chrono::Local::now(),
                video: false,
            };
            let ob = Outbox::new(&d);
            let file = ob.put_file(&[0xff, 0xd8, 0xff, 0xe0, 0, 1, 2, 3]).unwrap();
            let snap = job.entry(file, true);
            assert_eq!(client.send(&snap).await, Err(SendError::Unknown));
            client.hello().await.unwrap();
            client.send(&snap).await.unwrap();
            client.send(&snap).await.unwrap();
            let there = client.stored("phanglive.test").await.unwrap();
            assert_eq!(there, json!({"snapshots": 1, "comments": 0}));
            let c = json!({"user": "ทดสอบ", "uniqueId": "tester", "text": "สวัสดี", "at": "2026-12-14T11:00:05Z", "kind": "viewer"});
            let mut seen = HashSet::new();
            let batch = comment_entries(
                "phanglive.test",
                "rust-test-1",
                Some("2026-12-14T11:00:00Z".into()),
                new_comments(&json!({"comments": [c]}), &mut seen),
            );
            for e in &batch {
                client.send(e).await.unwrap();
            }
            let person = |key: &str, seconds| PersonOut {
                key: key.into(),
                name: format!("ทดสอบ {key}"),
                seconds,
                spans: vec![SpanOut {
                    from: "2026-12-14T11:00:00Z".into(),
                    to: "2026-12-14T12:30:00Z".into(),
                }],
            };
            // The second takes the place of the first: b goes, a grows, c comes.
            for people in [
                vec![person("a", 60), person("b", 60)],
                vec![person("a", 5400), person("c", 30)],
            ] {
                let e = Entry::Hosts {
                    handle: "phanglive.test".into(),
                    live: "rust-test-1".into(),
                    started_at: None,
                    people,
                };
                client.send(&e).await.unwrap();
            }
            // What sold: the second takes the place of the first. Names with quotes and commas.
            let sale = |id: &str, at: &str| json!({
                "at": at, "productId": id, "product": "ทดสอบ \"1\", ก", "pieces": 1, "baht": 990.5,
                "reason": "said", "pinned": null, "hosts": ["เอ, \"บี\"", "ซี"], "saidBefore": "ราคานี้\nเลย",
            });
            let at = "2026-12-14T11:00:05.120Z";
            for sales in [vec![sale("1", at), sale("2", at)], vec![sale("1", at)]] {
                let body = json!({
                    "handle": "phanglive.test", "room": "1", "sales": sales,
                    "live": {
                        "startedAt": "2026-12-14T11:00:00Z", "ended": true, "gmv": 1000.5, "gmvSeen": 990.5, "piecesSeen": 1,
                        "timeline": [[1_797_865_245_000_i64, 990.5, 12]], "away": [],
                        "pins": [{"id": "1", "name": "ทดสอบ", "from": 1_797_865_245_000_i64, "to": null}], "products": [],
                    },
                });
                client.send(&Entry::Sales { body }).await.unwrap();
            }
            for text in ["สวัสดี", "สวัสดีค่ะ"] {
                let body = json!({
                    "handle": "phanglive.test", "room": "1",
                    "said": [{"at": "2026-12-14T11:00:00Z", "to": "2026-12-14T11:00:15Z", "text": text}],
                });
                client.send(&Entry::Said { body }).await.unwrap();
            }
            std::fs::remove_dir_all(d).unwrap();
        });
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff(1), Duration::from_secs(5));
        assert_eq!(backoff(2), Duration::from_secs(10));
        assert_eq!(backoff(30), MAX_BACKOFF);
    }
}
