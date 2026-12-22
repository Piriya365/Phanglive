//! One list of hosts on several computers: names, channels, photos and face vectors, kept the same
//! through the Edge Function `phanglive-roster` (see `supabase/functions/phanglive-roster/api.ts`).
//!
//! Off until the seller starts it on one computer, which gives a sync code, and enters that code
//! on the others. Everything is encrypted here with a key made from the code, and the code is
//! never sent: whoever has the database has nothing they can read. The code stays in
//! `<data>/hosts/sync.json`.
//!
//! Each computer has the whole list. Who changed what when they were both offline is worked out
//! from the list itself: a person or photo that was removed stays removed, photos are put
//! together, and the latest name and channels win. The server takes a new list only from a
//! computer that has seen the last one.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Mutex;
use std::time::Duration;

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::others::Order;
use super::{Book, Host, Hosts, MAX_PHOTOS, Photo, is_id, now_ms, replace};
use crate::app::{Shell, lock};
use crate::cloud;

const FILE: &str = "sync.json";
/// How often the others' changes are looked for.
const EVERY: Duration = Duration::from_secs(180);
/// …while a live is on, when the other computers' times change all the time.
const EVERY_LIVE: Duration = Duration::from_secs(30);
const AFTER_ERROR: Duration = Duration::from_secs(60);
/// Changes made here go together when they come right after each other (ten photos, say).
const SETTLE: Duration = Duration::from_secs(2);
const NONCE: usize = 12;
/// Without 0/O, 1/I/L mixed up when typed (Crockford's base 32).
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

const NO_CLOUD: &str = "เครื่องนี้ปิดการส่งขึ้นคลาวด์ไว้ จึงซิงก์ไม่ได้";
const NO_NETWORK: &str = "ต่ออินเทอร์เน็ตไม่ได้";

/// Where the lists are, or `None` when sending to the cloud is off.
pub fn endpoint() -> Option<String> {
    match std::env::var("PHANGLIVE_ROSTER_URL") {
        Ok(u) if u.starts_with("http") => Some(u.trim_end_matches('/').to_string()),
        _ => cloud::endpoint()?
            .strip_suffix("/phanglive-ingest")
            .map(|u| format!("{u}/phanglive-roster")),
    }
}

// ---------- the code ----------

#[derive(Clone, Copy, PartialEq, Eq)]
struct Code([u8; 20]);

impl Code {
    fn new() -> Result<Self, String> {
        let mut b = [0; 20];
        getrandom::fill(&mut b).map_err(|e| e.to_string())?;
        Ok(Self(b))
    }

    /// What was typed or pasted: any case, spaces and dashes.
    fn read(text: &str) -> Option<Self> {
        let mut out = [0; 20];
        let mut letters = 0;
        for c in text.chars().filter(|c| !c.is_whitespace() && *c != '-') {
            let c = match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            let v = LETTERS.iter().position(|l| char::from(*l) == c)?;
            for bit in 0..5 {
                let at = letters * 5 + bit;
                if v >> (4 - bit) & 1 == 1 {
                    *out.get_mut(at / 8)? |= 0x80 >> (at % 8);
                }
            }
            letters += 1;
        }
        (letters == 32).then_some(Self(out))
    }

    fn derive(&self, what: &str) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(b"phanglive roster ");
        h.update(what.as_bytes());
        h.update([0]);
        h.update(self.0);
        h.finalize().into()
    }

    fn hex(&self, what: &str) -> String {
        self.derive(what)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// `about`: what this is, so that one thing can't be put in the place of another.
    fn seal(&self, about: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        let mut nonce = [0; NONCE];
        getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
        let (msg, aad) = (plain, about.as_bytes());
        let body = Aes256Gcm::new(&self.derive("key").into())
            .encrypt(&nonce.into(), Payload { msg, aad })
            .map_err(|_| "เข้ารหัสไม่ได้")?;
        Ok([&nonce[..], &body].concat())
    }

    fn open(&self, about: &str, sealed: &[u8]) -> Option<Vec<u8>> {
        let (nonce, msg) = sealed.split_at_checked(NONCE)?;
        let nonce: [u8; NONCE] = nonce.try_into().ok()?;
        let aad = about.as_bytes();
        Aes256Gcm::new(&self.derive("key").into())
            .decrypt(&nonce.into(), Payload { msg, aad })
            .ok()
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for i in 0..32 {
            let v = (0..5).fold(0, |v, bit| {
                let at = i * 5 + bit;
                v << 1 | usize::from(self.0[at / 8] >> (7 - at % 8) & 1)
            });
            if i > 0 && i % 4 == 0 {
                f.write_str("-")?;
            }
            write!(f, "{}", char::from(LETTERS[v]))?;
        }
        Ok(())
    }
}

// ---------- the list as the computers share it ----------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Shared {
    hosts: Vec<Host>,
    gone: Vec<String>,
}

impl Shared {
    fn of(book: &Book) -> Self {
        let mut s = Self {
            hosts: book.hosts.clone(),
            gone: book.gone.clone(),
        };
        s.sort();
        s
    }

    /// The same list is always the same text.
    fn sort(&mut self) {
        self.hosts.sort_by(|a, b| a.id.cmp(&b.id));
        for h in &mut self.hosts {
            h.gone_photos.sort();
        }
        self.gone.sort();
    }

    fn photos(&self) -> impl Iterator<Item = &String> {
        self.hosts.iter().flat_map(|h| &h.photos).map(|p| &p.id)
    }

    /// It came from another computer: nothing in it may name a file elsewhere.
    fn sound(&self) -> bool {
        self.hosts.iter().all(|h| is_id(&h.id)) && self.photos().all(|p| is_id(p))
    }
}

#[derive(Debug, Default, PartialEq)]
struct Merged {
    /// People here who are someone in the shared list: the id here → the id there.
    renamed: HashMap<String, String>,
    removed: HashSet<String>,
    /// Photos no longer in the list.
    photos: Vec<Photo>,
}

/// Takes the shared list into the one here.
fn merge(book: &mut Book, theirs: &Shared) -> Merged {
    let before = book.hosts.clone();
    let mut out = Merged::default();
    for id in &theirs.gone {
        if !book.gone.contains(id) {
            book.gone.push(id.clone());
        }
    }
    let gone = book.gone.clone();
    book.hosts.retain(|h| {
        let stays = !gone.contains(&h.id);
        if !stays {
            out.removed.insert(h.id.clone());
        }
        stays
    });
    for t in theirs.hosts.iter().filter(|t| !gone.contains(&t.id)) {
        let shared = |id: &str| theirs.hosts.iter().any(|x| x.id == id);
        let on = |h: &Host| h.channels.iter().flatten().any(|c| t.is_on(c));
        let at = book.hosts.iter().position(|h| h.id == t.id).or_else(|| {
            // Added on both computers before they had one list.
            let same = |h: &Host| h.name.trim() == t.name.trim() && on(h) && !shared(&h.id);
            let i = book.hosts.iter().position(same)?;
            let old = std::mem::replace(&mut book.hosts[i].id, t.id.clone());
            out.renamed.insert(old, t.id.clone());
            Some(i)
        });
        let Some(i) = at else {
            book.hosts.push(t.clone());
            continue;
        };
        let h = &mut book.hosts[i];
        for p in &t.gone_photos {
            if !h.gone_photos.contains(p) {
                h.gone_photos.push(p.clone());
            }
        }
        // Theirs first, in their order: computers with the same photos have the same list.
        let mut photos = t.photos.clone();
        photos.extend(std::mem::take(&mut h.photos));
        let mut seen = HashSet::new();
        photos.retain(|p| !h.gone_photos.contains(&p.id) && seen.insert(p.id.clone()));
        for p in photos.drain(photos.len().min(MAX_PHOTOS)..) {
            h.gone_photos.push(p.id);
        }
        h.photos = photos;
        if t.edited >= h.edited {
            h.name.clone_from(&t.name);
            h.consent_at.clone_from(&t.consent_at);
            h.channels.clone_from(&t.channels);
            h.edited = t.edited;
        }
    }
    let kept: HashSet<&String> = book
        .hosts
        .iter()
        .flat_map(|h| &h.photos)
        .map(|p| &p.id)
        .collect();
    let dropped = before.iter().flat_map(|h| &h.photos);
    out.photos = dropped.filter(|p| !kept.contains(&p.id)).cloned().collect();
    // Lives of the channels where it makes a difference were looked at with an older list.
    let mut channels: Vec<String> = Vec::new();
    for h in before.iter().filter(|h| !book.hosts.contains(h)) {
        channels.extend(h.channels.iter().flatten().cloned());
    }
    for h in book.hosts.iter().filter(|h| !before.contains(h)) {
        channels.extend(h.channels.iter().flatten().cloned());
    }
    channels.sort();
    channels.dedup();
    if !channels.is_empty() {
        book.changed(&channels);
    }
    out
}

// ---------- keeping it the same ----------

#[derive(Serialize, Deserialize)]
struct Saved {
    code: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    /// When the lists were last the same (ms since 1970).
    last_at: Option<i64>,
    error: Option<String>,
    /// Another computer deleted the shared list.
    ended: bool,
}

/// What the server has, as far as this computer knows.
#[derive(Default)]
struct Known {
    rev: i64,
    photos: HashSet<String>,
    /// The list as text.
    text: Vec<u8>,
}

#[derive(Default)]
pub struct Sync {
    code: Mutex<Option<Code>>,
    status: Mutex<Status>,
    /// Held during a pass, and while it is started or stopped.
    known: tokio::sync::Mutex<Known>,
    wake: tokio::sync::Notify,
    /// The version another computer with the code asked this one to install.
    order: Mutex<Option<Order>>,
}

#[derive(Debug, PartialEq)]
enum Fail {
    /// There is no such list (any more).
    None,
    /// The server has another list, or fewer photos, than this computer thought.
    Changed,
    Other(String),
}

impl From<String> for Fail {
    fn from(e: String) -> Self {
        Self::Other(e)
    }
}

/// One list on the server.
struct Remote {
    http: reqwest::Client,
    url: String,
    code: Code,
    /// Which of the seller's computers this is, where that matters.
    device: Option<cloud::Device>,
    /// The app that is running here, when it says so (not the command in a terminal).
    version: Option<&'static str>,
}

impl Remote {
    fn new(url: &str, code: Code) -> Self {
        Self {
            http: cloud::http(),
            url: url.to_string(),
            code,
            device: None,
            version: None,
        }
    }

    async fn call(&self, method: Method, path: &str, body: Vec<u8>) -> Result<Vec<u8>, Fail> {
        let offline = |_| Fail::Other(NO_NETWORK.into());
        let mut req = self.http.request(method, format!("{}{path}", self.url));
        if let Some(d) = &self.device {
            req = req
                .header("x-phang-device", &d.id)
                .header("x-phang-device-secret", &d.secret);
        }
        if let Some(v) = self.version {
            req = req.header("x-phang-version", v);
        }
        let resp = req
            .header("x-phang-roster", self.code.hex("id"))
            .header(
                "authorization",
                format!("Bearer {}", self.code.hex("token")),
            )
            .body(body)
            .send()
            .await
            .map_err(offline)?;
        let status = resp.status().as_u16();
        let bytes = resp.bytes().await.map_err(offline)?;
        if (200..300).contains(&status) {
            return Ok(bytes.to_vec());
        }
        let why: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let why = why["error"]["code"].as_str().unwrap_or("").to_string();
        Err(match (status, why.as_str()) {
            (404, "no_roster") => Fail::None,
            (409, "photo_missing" | "changed") => Fail::Changed,
            (413, _) => Fail::Other("รูปทั้งหมดรวมกันมากเกินไปสำหรับการซิงก์".into()),
            (429, _) => Fail::Other("เซิร์ฟเวอร์ไม่ว่าง ลองใหม่อีกสักครู่".into()),
            _ => Fail::Other(format!("เซิร์ฟเวอร์ขัดข้อง (HTTP {status} {why})")),
        })
    }

    /// The list when it isn't revision `have`.
    async fn get(&self, have: i64) -> Result<Option<(Shared, i64, HashSet<String>)>, Fail> {
        #[derive(Deserialize)]
        struct Answer {
            rev: i64,
            #[serde(default)]
            body: String,
            #[serde(default)]
            photos: HashSet<String>,
        }
        let path = format!("/v1/roster?rev={have}");
        let bytes = self.call(Method::GET, &path, Vec::new()).await?;
        let a: Answer = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if a.rev == have {
            return Ok(None);
        }
        let list = STANDARD.decode(a.body).ok();
        let list: Option<Shared> = list
            .and_then(|b| self.code.open("list", &b))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .filter(Shared::sound);
        // A newer app may have written it.
        let list = list.ok_or_else(|| "อ่านรายชื่อที่ซิงก์ไม่ได้ ลองอัปเดตแอป".to_string())?;
        Ok(Some((list, a.rev, a.photos)))
    }

    async fn put(&self, text: &[u8], rev: i64, photos: &HashSet<String>) -> Result<(), Fail> {
        let body = STANDARD.encode(self.code.seal("list", text)?);
        let body = json!({"rev": rev, "body": body, "photos": photos});
        let body = body.to_string().into_bytes();
        self.call(Method::PUT, "/v1/roster", body).await.map(drop)
    }
}

impl Hosts {
    pub(super) fn open_sync(&self) {
        let saved = std::fs::read(self.dir.join(FILE)).ok();
        let saved = saved.and_then(|b| serde_json::from_slice::<Saved>(&b).ok());
        *lock(&self.sync.code) = saved.and_then(|s| Code::read(&s.code));
    }

    fn save_code(&self, code: Option<Code>) -> Result<(), String> {
        let path = self.dir.join(FILE);
        if let Some(c) = code {
            let text = json!({"code": c.to_string()}).to_string();
            std::fs::create_dir_all(&self.dir)
                .and_then(|()| replace(&path, text.as_bytes()))
                .map_err(|e| format!("บันทึกไม่ได้: {e}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        } else if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!("บันทึกไม่ได้: {e}"));
        }
        *lock(&self.sync.code) = code;
        *lock(&self.sync.order) = None;
        *lock(&self.sync.status) = Status::default();
        // Another code, other computers.
        self.forget_others();
        Ok(())
    }

    /// Something in the list changed here.
    pub(super) fn touched(&self) {
        self.sync.wake.notify_one();
    }

    /// For the page.
    pub(super) fn sync_state(&self) -> Value {
        let code = *lock(&self.sync.code);
        let mut v = json!(lock(&self.sync.status).clone());
        v["available"] = json!(endpoint().is_some());
        v["code"] = json!(code.map(|c| c.to_string()));
        v["waiting"] = json!(code.map_or(0, |_| self.missing().len()));
        v["computers"] = self.computers();
        v
    }

    fn photo_path(&self, id: &str) -> std::path::PathBuf {
        self.dir.join("photos").join(format!("{id}.jpg"))
    }

    /// Photos in the list whose picture is not on this computer yet.
    fn missing(&self) -> Vec<String> {
        let list = Shared::of(&lock(&self.book));
        let not_here = |p: &&String| !self.photo_path(p).is_file();
        list.photos().filter(not_here).cloned().collect()
    }

    fn take_in(&self, theirs: &Shared) -> Result<(), String> {
        {
            let mut trial = lock(&self.book).clone();
            merge(&mut trial, theirs);
            if Shared::of(&trial) == Shared::of(&lock(&self.book)) {
                return Ok(());
            }
        }
        let done = self.change(|b| Ok(merge(b, theirs)))?;
        self.delete_photos(&done.photos);
        if done.renamed.is_empty() && done.removed.is_empty() {
            return Ok(());
        }
        self.rewrite_lives(|f| {
            let n = f.hosts.len();
            f.hosts.retain(|h| !done.removed.contains(h));
            f.unknown += (n - f.hosts.len()) as u32;
            let mut hit = n != f.hosts.len();
            for h in &mut f.hosts {
                if let Some(new) = done.renamed.get(h) {
                    h.clone_from(new);
                    hit = true;
                }
            }
            hit
        })
    }

    /// Makes the list here and the one on the server the same.
    async fn pass(&self, url: &str, known: &mut Known) -> Result<(), Fail> {
        let Some(code) = *lock(&self.sync.code) else {
            return Ok(());
        };
        let remote = Remote::new(url, code);
        let mut left = 4;
        loop {
            if let Some((theirs, rev, photos)) = remote.get(known.rev).await? {
                self.take_in(&theirs)?;
                let text = serde_json::to_vec(&theirs).map_err(|e| e.to_string())?;
                *known = Known { rev, photos, text };
            }
            let mine = Shared::of(&lock(&self.book));
            let text = serde_json::to_vec(&mine).map_err(|e| e.to_string())?;
            if text == known.text {
                break;
            }
            let mut photos = HashSet::new();
            for p in mine.photos() {
                if !known.photos.contains(p) {
                    // A picture lost on this computer: its face vector still goes.
                    let Ok(jpeg) = std::fs::read(self.photo_path(p)) else {
                        continue;
                    };
                    let body = code.seal(p, &jpeg)?;
                    let path = format!("/v1/photo/{p}");
                    remote.call(Method::PUT, &path, body).await?;
                }
                photos.insert(p.clone());
            }
            match remote.put(&text, known.rev, &photos).await {
                Ok(()) => {
                    let rev = known.rev + 1;
                    *known = Known { rev, photos, text };
                    break;
                }
                Err(Fail::Changed) if left > 0 => {
                    left -= 1;
                    *known = Known::default();
                }
                Err(e) => return Err(e),
            }
        }
        for p in self.missing() {
            if !known.photos.contains(&p) {
                continue;
            }
            let path = format!("/v1/photo/{p}");
            let sealed = match remote.call(Method::GET, &path, Vec::new()).await {
                Ok(b) => b,
                // Gone since: the next pass knows.
                Err(Fail::Other(e)) if e.contains("no_photo") => continue,
                Err(e) => return Err(e),
            };
            let jpeg = code.open(&p, &sealed).ok_or("รูปที่ซิงก์มาเสียหาย".to_string())?;
            let dir = self.dir.join("photos");
            std::fs::create_dir_all(&dir)
                .and_then(|()| replace(&self.photo_path(&p), &jpeg))
                .map_err(|e| format!("บันทึกรูปไม่ได้: {e}"))?;
        }
        // Someone removed while their pictures came in.
        let now = Shared::of(&lock(&self.book));
        let now: HashSet<&String> = now.photos().collect();
        for p in known.photos.iter().filter(|p| !now.contains(p)) {
            let _ = std::fs::remove_file(self.photo_path(p));
        }
        Ok(())
    }

    /// A pass, and what the page says about it.
    async fn sync_now(&self, url: &str, known: &mut Known) {
        if lock(&self.sync.code).is_none() {
            return;
        }
        match self.pass(url, known).await {
            Ok(()) => {
                *lock(&self.sync.status) = Status {
                    last_at: Some(now_ms()),
                    ..Status::default()
                };
            }
            Err(Fail::None) => {
                // Deleted from another computer. What is here stays.
                if let Err(e) = self.save_code(None) {
                    phang_log::log!("hosts: sync: {e}");
                }
                lock(&self.sync.status).ended = true;
            }
            Err(e) => {
                let e = match e {
                    Fail::Other(e) => e,
                    _ => "รายชื่อเปลี่ยนอยู่ตลอด จะลองใหม่เอง".into(),
                };
                let mut s = lock(&self.sync.status);
                if s.error.as_ref() != Some(&e) {
                    phang_log::log!("hosts: sync: {e}");
                }
                s.error = Some(e);
            }
        }
    }

    /// This computer, as the cloud knows it (see `cloud.rs`).
    fn device(&self) -> Result<cloud::Device, String> {
        let data = self.dir.parent().ok_or("no data folder")?;
        cloud::Device::load_or_create(&data.join(cloud::DIR)).map_err(|e| e.to_string())
    }

    /// Fetches what the other computers saw (`others.rs`). Held: `known`, so that the code can't
    /// change meanwhile.
    async fn times_now(&self, url: &str, known: &mut Known) -> Result<(), String> {
        self.times_once(url, known).await?;
        if lock(&self.others).wants_all() {
            self.times_once(url, known).await?;
        }
        Ok(())
    }

    async fn times_once(&self, url: &str, _known: &mut Known) -> Result<(), String> {
        let Some(code) = *lock(&self.sync.code) else {
            return Ok(());
        };
        let mut remote = Remote::new(url, code);
        remote.device = Some(self.device()?);
        remote.version = Some(env!("CARGO_PKG_VERSION"));
        let (from, path) = {
            let others = lock(&self.others);
            let (from, tag) = others.ask(now_ms());
            let mut q = url::form_urlencoded::Serializer::new(String::new());
            q.append_pair("from", &from.to_string());
            q.append_pair("have", tag);
            (from, format!("/v1/times?{}", q.finish()))
        };
        match remote.call(Method::GET, &path, Vec::new()).await {
            Ok(b) => {
                let a: super::others::Answer =
                    serde_json::from_slice(&b).map_err(|e| e.to_string())?;
                *lock(&self.sync.order) = a.update.clone();
                self.take_others(from, a)
            }
            // The list was deleted (the next pass sees to it), or this computer has sent nothing
            // to the cloud yet.
            Err(Fail::None) => Ok(()),
            Err(Fail::Other(e)) if e.contains("unknown_device") => Ok(()),
            Err(Fail::Other(e)) => Err(e),
            Err(Fail::Changed) => Err("changed".into()),
        }
    }

    /// The version another computer with the code asked for, while this one is older.
    pub fn asked_to_update(&self) -> Option<Order> {
        lock(&self.sync.order).clone()
    }

    /// Tells the others how that goes: `waiting`, `installing` or `failed`.
    pub async fn say_update(&self, to: &str, state: &str, note: Option<&str>) {
        let (Some(url), Some(code)) = (endpoint(), *lock(&self.sync.code)) else {
            return;
        };
        let mut remote = Remote::new(&url, code);
        remote.device = self.device().ok();
        let body = json!({"to": to, "state": state, "note": note}).to_string();
        let said = remote.call(Method::POST, "/v1/update", body.into_bytes());
        if let Err(e) = said.await {
            phang_log::log!("update: telling the other computers: {e:?}");
        }
    }

    async fn sync_start(&self, url: &str, consent: bool) -> Result<(), String> {
        let mut known = self.sync.known.lock().await;
        if !consent {
            return Err("ต้องได้รับความยินยอมจากเจ้าของใบหน้าก่อน".into());
        }
        if lock(&self.sync.code).is_some() {
            return Err("เครื่องนี้ซิงก์อยู่แล้ว".into());
        }
        let code = Code::new()?;
        let empty = serde_json::to_vec(&Shared::default()).map_err(|e| e.to_string())?;
        let made = Remote::new(url, code).put(&empty, 0, &HashSet::new()).await;
        made.map_err(|e| match e {
            Fail::Other(e) => e,
            _ => "เริ่มซิงก์ไม่ได้ ลองใหม่อีกครั้ง".into(),
        })?;
        self.save_code(Some(code))?;
        *known = Known::default();
        self.sync_now(url, &mut known).await;
        Ok(())
    }

    async fn sync_join(&self, url: &str, code: &str, consent: bool) -> Result<(), String> {
        let mut known = self.sync.known.lock().await;
        if !consent && !lock(&self.book).hosts.is_empty() {
            return Err("ต้องได้รับความยินยอมจากเจ้าของใบหน้าก่อน".into());
        }
        if lock(&self.sync.code).is_some() {
            return Err("เครื่องนี้ซิงก์อยู่แล้ว".into());
        }
        let code = Code::read(code).ok_or("รหัสไม่ครบหรือพิมพ์ผิด คัดลอกมาทั้งบรรทัด")?;
        let got = Remote::new(url, code).get(0).await.map_err(|e| match e {
            Fail::Other(e) => e,
            _ => "ไม่พบรายชื่อของรหัสนี้ เช็กว่าคัดลอกมาครบ".into(),
        })?;
        self.save_code(Some(code))?;
        *known = Known::default();
        self.sync_now(url, &mut known).await;
        // This computer should need nothing more: time the channels these people are on.
        let hosts = got.map(|g| g.0.hosts).unwrap_or_default();
        self.change(|b| {
            for c in hosts.iter().flat_map(|h| h.channels.iter().flatten()) {
                if !b.channels.contains(c) {
                    b.channels.push(c.clone());
                }
            }
            Ok(())
        })
    }

    /// Keeps what is on this computer. `wipe`: deletes the shared list, for every computer.
    async fn sync_stop(&self, url: Option<&str>, wipe: bool) -> Result<(), String> {
        let mut known = self.sync.known.lock().await;
        let Some(code) = *lock(&self.sync.code) else {
            return Ok(());
        };
        if let (false, Some(url)) = (wipe, url) {
            // The others stop counting this computer's times. Without a network it stops all the
            // same; they go on having its times.
            let mut remote = Remote::new(url, code);
            remote.device = self.device().ok();
            if remote.device.is_some()
                && let Err(e) = remote.call(Method::DELETE, "/v1/device", Vec::new()).await
            {
                phang_log::log!("hosts: sync: leaving: {e:?}");
            }
        }
        if wipe {
            let remote = Remote::new(url.ok_or(NO_CLOUD)?, code);
            let gone = remote.call(Method::DELETE, "/v1/roster", Vec::new()).await;
            if let Err(Fail::Other(e)) = gone {
                return Err(e);
            }
        }
        *known = Known::default();
        self.save_code(None)
    }
}

/// For `phanglive --team` (see `team.rs`): asks the server as this computer, without the app. Only
/// reads the code and which device this is.
pub async fn as_this_computer(
    data: &std::path::Path,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let saved = std::fs::read(data.join("hosts").join(FILE)).ok();
    let saved = saved.and_then(|b| serde_json::from_slice::<Saved>(&b).ok());
    let code = saved
        .and_then(|s| Code::read(&s.code))
        .ok_or("เครื่องนี้ยังไม่ได้ซิงก์กับเครื่องอื่น (คนไลฟ์ › ใช้รายชื่อเดียวกันหลายเครื่อง)")?;
    let mut remote = Remote::new(&endpoint().ok_or(NO_CLOUD)?, code);
    let dir = data.join(cloud::DIR);
    remote.device = Some(cloud::Device::load_or_create(&dir).map_err(|e| e.to_string())?);
    let body = body.map_or_else(Vec::new, |b| b.to_string().into_bytes());
    let b = remote.call(method, path, body).await.map_err(|e| match e {
        Fail::None => "ไม่มีรายชื่อของรหัสซิงก์นี้แล้ว".into(),
        Fail::Other(e) if e.contains("no_computer") => "ไม่มีเครื่องนี้ในทีม".into(),
        Fail::Other(e) => e,
        Fail::Changed => "ลองใหม่อีกครั้ง".to_string(),
    })?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

/// What the page asks for (`SyncStart`, `SyncJoin`, `SyncStop`).
pub async fn start(shell: &Shell, consent: bool) -> Result<(), String> {
    let url = endpoint().ok_or(NO_CLOUD)?;
    shell.hosts.sync_start(&url, consent).await
}

pub async fn join(shell: &Shell, code: &str, consent: bool) -> Result<(), String> {
    let url = endpoint().ok_or(NO_CLOUD)?;
    shell.hosts.sync_join(&url, code, consent).await
}

pub async fn stop(shell: &Shell, wipe: bool) -> Result<(), String> {
    shell.hosts.sync_stop(endpoint().as_deref(), wipe).await
}

/// For as long as the app runs: right after a change here, and now and then for the others'.
pub async fn run_loop(shell: std::sync::Arc<Shell>, url: String) {
    let h = &shell.hosts;
    let mut said = None;
    loop {
        if shell.quitting.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        {
            let mut known = h.sync.known.lock().await;
            h.sync_now(&url, &mut known).await;
            let e = h.times_now(&url, &mut known).await.err();
            if e != said {
                match &e {
                    Some(e) => phang_log::log!("hosts: the other computers' times: {e}"),
                    None => phang_log::log!("hosts: the other computers' times: fine again"),
                }
                said = e;
            }
        }
        let failed = lock(&h.sync.status).error.is_some();
        let live = {
            let hubs: Vec<String> = lock(&shell.hubs)
                .values()
                .map(|e| e.session_id.clone())
                .collect();
            let onair = lock(&shell.onair);
            hubs.iter()
                .any(|sid| onair.on_air(sid, std::time::Instant::now()))
        };
        let rest = match (failed, live) {
            (true, _) => AFTER_ERROR,
            (_, true) => EVERY_LIVE,
            _ => EVERY,
        };
        if tokio::time::timeout(rest, h.sync.wake.notified())
            .await
            .is_ok()
        {
            tokio::time::sleep(SETTLE).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn host(id: &str, name: &str, photos: &[&str], edited: i64) -> Host {
        Host {
            id: id.into(),
            name: name.into(),
            photos: photos.iter().map(|p| photo(p)).collect(),
            channels: Some(vec!["shop".into()]),
            edited,
            ..Host::default()
        }
    }

    fn photo(id: &str) -> Photo {
        Photo {
            id: id.into(),
            vector: vec![0.25, -1.5e-7],
        }
    }

    fn book(hosts: Vec<Host>) -> Book {
        Book {
            hosts,
            ..Book::default()
        }
    }

    fn ids(b: &Book, host: &str) -> Vec<String> {
        let h = b.hosts.iter().find(|h| h.id == host).unwrap();
        h.photos.iter().map(|p| p.id.clone()).collect()
    }

    #[test]
    fn codes_survive_being_written_down() {
        let c = Code::new().unwrap();
        let text = c.to_string();
        assert_eq!(text.len(), 39);
        assert!(Code::read(&text) == Some(c));
        let typed = format!(" {} ", text.to_lowercase().replace('-', " "));
        assert!(Code::read(&typed.replace('0', "o").replace('1', "l")) == Some(c));
        for bad in [
            "",
            "ABCD",
            &text[1..],
            &format!("{text}A"),
            &text.replace('-', "ก"),
        ] {
            assert!(Code::read(bad).is_none(), "{bad}");
        }
        assert_ne!(c.hex("id"), c.hex("token"));
    }

    #[test]
    fn only_the_code_opens_it_and_only_as_what_it_is() {
        let c = Code([7; 20]);
        let s = c.seal("list", b"secret").unwrap();
        assert_eq!(c.open("list", &s).as_deref(), Some(&b"secret"[..]));
        assert_eq!(c.open("other", &s), None);
        assert_eq!(Code([8; 20]).open("list", &s), None);
        assert_eq!(c.open("list", &s[..5]), None);
        assert!(!s.windows(6).any(|w| w == b"secret"));
    }

    #[test]
    fn lists_changed_on_both_come_together() {
        let a = host("a", "A", &["p1", "p2"], 5);
        // Here: a photo added, the name changed. There: a photo removed, another added.
        let mut here = book(vec![Host {
            photos: vec![photo("p1"), photo("p2"), photo("p3")],
            name: "A2".into(),
            edited: 9,
            ..a.clone()
        }]);
        let there = Shared {
            hosts: vec![
                Host {
                    photos: vec![photo("p2"), photo("p4")],
                    gone_photos: vec!["p1".into()],
                    edited: 7,
                    ..a
                },
                host("b", "B", &["q1"], 1),
            ],
            gone: vec![],
        };
        let m = merge(&mut here, &there);
        assert_eq!(ids(&here, "a"), ["p2", "p4", "p3"]);
        assert_eq!(here.hosts[0].name, "A2", "changed last");
        assert_eq!(here.hosts.len(), 2);
        assert_eq!(m.photos.len(), 1, "p1 is deleted here too");
        assert_eq!(here.version_of("shop"), 1);
        // The other computer takes that in: both have the same, and nothing more to say.
        let mut other = book(there.hosts.clone());
        merge(&mut other, &Shared::of(&here));
        assert_eq!(Shared::of(&other), Shared::of(&here));
        let v = here.version;
        assert_eq!(merge(&mut here, &Shared::of(&other)), Merged::default());
        assert_eq!(here.version, v);
    }

    #[test]
    fn removed_people_stay_removed() {
        let mut here = book(vec![host("a", "A", &["p1"], 99), host("b", "B", &[], 1)]);
        let there = Shared {
            hosts: vec![host("b", "B", &[], 1), host("c", "C", &[], 1)],
            gone: vec!["a".into()],
        };
        here.gone.push("c".into());
        let m = merge(&mut here, &there);
        assert_eq!(here.hosts.len(), 1);
        assert_eq!(m.removed, HashSet::from(["a".to_string()]));
        assert_eq!(m.photos.len(), 1);
    }

    #[test]
    fn the_same_person_added_on_both_is_one() {
        let many: Vec<String> = (0..9).map(|i| format!("t{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut elsewhere = host("z", "พี่เอ๋", &[], 1);
        elsewhere.channels = Some(vec!["koko".into()]);
        let mut here = book(vec![elsewhere, host("x", "พี่เอ๋", &["p1", "p2", "p3"], 1)]);
        let there = Shared {
            hosts: vec![host("y", "พี่เอ๋ ", &many, 1)],
            gone: vec![],
        };
        let m = merge(&mut here, &there);
        assert_eq!(here.hosts.len(), 2, "another channel's is someone else");
        assert_eq!(m.renamed, HashMap::from([("x".into(), "y".into())]));
        assert_eq!(ids(&here, "y").len(), MAX_PHOTOS);
        assert_eq!(m.photos.len(), 2);
    }

    #[test]
    fn a_list_that_names_other_files_is_refused() {
        let bad = |h, p: &str| Shared {
            hosts: vec![host(h, "A", &[p], 1)],
            gone: vec![],
        };
        assert!(bad("a", "p").sound());
        assert!(!bad("../a", "p").sound() && !bad("a", "../../x").sound());
    }

    fn computer(name: &str) -> Hosts {
        let dir = std::env::temp_dir().join(format!("phang-roster-{name}-{}", fastrand::u64(..)));
        Hosts::open(&dir, PathBuf::new())
    }

    fn id32(c: char) -> String {
        c.to_string().repeat(32)
    }

    /// Against the function's code or the deployed function:
    /// `deno run -A supabase/functions/phanglive-roster/api_test.ts --serve 8795`, then
    /// `PHANGLIVE_ROSTER_TEST_URL=http://127.0.0.1:8795 cargo test -p phang-desktop real_server -- --ignored`
    #[tokio::test]
    #[ignore = "needs a server"]
    async fn real_server() {
        let url = std::env::var("PHANGLIVE_ROSTER_TEST_URL").unwrap();
        let (a, b) = (computer("a"), computer("b"));
        let add = |h: &Hosts, id: String, name: &str, pics: &[char]| {
            let pics: Vec<String> = pics.iter().map(|c| id32(*c)).collect();
            std::fs::create_dir_all(h.dir.join("photos")).unwrap();
            for p in &pics {
                std::fs::write(h.photo_path(p), format!("picture {p}")).unwrap();
            }
            let pics: Vec<&str> = pics.iter().map(String::as_str).collect();
            let x = host(&id, name, &pics, now_ms());
            h.change(|b| {
                b.hosts.push(x);
                Ok(())
            })
            .unwrap();
        };
        let same = |t: &str| {
            let of = |h: &Hosts| Shared::of(&lock(&h.book));
            assert_eq!(of(&a), of(&b), "{t}");
            assert_eq!((a.missing().len(), b.missing().len()), (0, 0), "{t}");
        };
        async fn pass(h: &Hosts, url: &str) {
            h.sync_now(url, &mut *h.sync.known.lock().await).await;
            assert_eq!(lock(&h.sync.status).error, None);
        }

        add(&a, id32('1'), "A", &['a', 'b']);
        assert!(a.sync_start(&url, false).await.is_err(), "no consent");
        a.sync_start(&url, true).await.unwrap();
        let code = a.sync_state()["code"].as_str().unwrap().to_string();

        // B knew A under another id, and someone A doesn't have.
        add(&b, id32('2'), "A", &['c']);
        add(&b, id32('3'), "B", &['d']);
        assert!(b.sync_join(&url, &code, false).await.is_err(), "no consent");
        let wrong = Code::new().unwrap().to_string();
        assert!(b.sync_join(&url, &wrong, true).await.is_err());
        b.sync_join(&url, &code, true).await.unwrap();
        assert!(b.on_for("shop"), "times this channel now");
        pass(&a, &url).await;
        same("joined");
        assert_eq!(ids(&lock(&a.book), &id32('1')).len(), 3);
        let pic = std::fs::read(a.photo_path(&id32('d'))).unwrap();
        assert_eq!(pic, format!("picture {}", id32('d')).into_bytes());

        // Changed on both at once, then someone removed.
        add(&a, id32('4'), "C", &['e']);
        add(&b, id32('5'), "D", &['f']);
        for h in [&a, &b, &a] {
            pass(h, &url).await;
        }
        same("both");
        assert_eq!(lock(&a.book).hosts.len(), 4);
        b.remove_host(&id32('1')).unwrap();
        pass(&b, &url).await;
        pass(&a, &url).await;
        same("removed");
        assert!(!a.photo_path(&id32('a')).exists(), "the picture too");

        // Each has the other's times, as long as both have the code.
        if std::env::var_os("PHANGLIVE_ROSTER_TEST_DEPLOYED").is_none() {
            let who = id32('4');
            for (h, at) in [(&a, 1000), (&b, 2000)] {
                h.times_now(&url, &mut *h.sync.known.lock().await)
                    .await
                    .expect("not known yet: no error");
                let d = h.device().unwrap();
                let times =
                    json!([{"handle": "shop", "host": who, "at": at, "spans": [[at, at + 500]]}]);
                let body = json!({"id": d.id, "secret": d.secret, "times": times});
                let req = cloud::http().post(format!("{url}/test/device"));
                req.body(body.to_string()).send().await.unwrap();
            }
            for h in [&a, &b, &a] {
                h.times_now(&url, &mut *h.sync.known.lock().await)
                    .await
                    .unwrap();
            }
            assert_eq!(a.times(&who, "shop"), [[2000, 2500]]);
            assert_eq!(b.times(&who, "shop"), [[1000, 1500]]);
            assert_eq!(a.sync_state()["computers"], 1);
            let code = a.sync_state()["code"].as_str().unwrap().to_string();
            b.sync_stop(Some(&url), false).await.unwrap();
            assert!(b.times(&who, "shop").is_empty(), "gone with the code");
            lock(&a.others).clone_from(&Default::default());
            a.times_now(&url, &mut *a.sync.known.lock().await)
                .await
                .unwrap();
            assert_eq!(a.sync_state()["computers"], 0);
            b.sync_join(&url, &code, true).await.unwrap();
        }

        // It is found again after a restart; deleted on one, the other stops and keeps its list.
        let again = Hosts::open(a.dir.parent().unwrap(), PathBuf::new());
        assert_eq!(again.sync_state()["code"], json!(code));
        a.sync_stop(Some(&url), true).await.unwrap();
        pass(&b, &url).await;
        let s = b.sync_state();
        assert_eq!((&s["ended"], &s["code"]), (&json!(true), &Value::Null));
        assert_eq!(lock(&b.book).hosts.len(), 3);
        for h in [&a, &b] {
            std::fs::remove_dir_all(h.dir.parent().unwrap()).unwrap();
        }
    }
}
