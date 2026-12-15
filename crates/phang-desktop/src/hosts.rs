//! Who is on camera (an option of the "ผู้ช่วยไลฟ์" page): the hosts the seller enrolled are looked for in each live
//! snapshot, to tell who is on now and how long each was on.
//!
//! Off until the seller switches it on for a channel. Everything stays in `<data>/hosts` on this
//! computer; nothing here is sent to the cloud:
//! - `book.json`: channels it is on for; hosts with their consent and their photos' face vectors
//! - `photos/<id>.jpg`: the photos
//! - `lives/<name>.jsonl`: one line about the live, then one per snapshot: which hosts, and how
//!   many faces of nobody enrolled (only the number, nothing about the face)

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine as _;
use phang_faces::presence::{Frame, Summary, summary};
use phang_faces::{Engine, Picture, SAME, Vector, alike, match_hosts};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::{Shell, lock};
use crate::ids;
use crate::onair::LiveRef;

pub const DIR: &str = "hosts";
/// Faces smaller than this in a snapshot are not looked at (pixels).
const SMALLEST: f32 = 40.0;
/// The same for a host's photo, which should be a good one.
const SMALLEST_PHOTO: f32 = 70.0;
const MAX_PHOTO: usize = 6 * 1024 * 1024;
const MAX_PHOTOS: usize = 10;
const MAX_HOSTS: usize = 50;
/// How old (ms) the last snapshot may be for "on camera now", on top of the capture interval.
const NOW: i64 = 90_000;

/// The live video's place in the snapshot, as shares: x, y, width, height.
pub type Area = (f64, f64, f64, f64);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Book {
    /// Handles (lower case) the seller switched this on for.
    channels: Vec<String>,
    hosts: Vec<Host>,
    /// Goes up when the hosts' photos change: lives looked at before are out of date.
    version: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Host {
    id: String,
    name: String,
    /// When the seller confirmed that this person agreed (local time, RFC 3339).
    consent_at: String,
    photos: Vec<Photo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Photo {
    id: String,
    vector: Vector,
}

/// The first line of a live's file.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Head {
    handle: String,
    key: String,
    version: u64,
}

/// One snapshot's line.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Line {
    #[serde(flatten)]
    frame: Frame,
    /// Where the snapshot is on this computer, to look again when photos are added later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    area: Option<Area>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Recheck {
    live: String,
    done: usize,
    total: usize,
    running: bool,
    error: Option<String>,
}

/// What the page may ask for.
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Op {
    State { all: bool },
    Channel { handle: String, on: bool },
    AddHost { name: String, consent: bool },
    RemoveHost { host: String },
    AddPhoto { host: String, jpeg: String },
    RemovePhoto { photo: String },
    Photo { photo: String },
    Recheck { live: String },
    RemoveLive { live: String },
}

pub struct Hosts {
    dir: PathBuf,
    models: PathBuf,
    engine: OnceLock<Result<Engine, String>>,
    book: Mutex<Book>,
    /// Held while a live's file is written.
    files: Mutex<()>,
    recheck: Mutex<Recheck>,
    /// The last error of a check (shown in the page).
    error: Mutex<Option<String>>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A live's file name: its key with everything else than letters and digits as `_`.
fn live_name(key: &str) -> String {
    key.chars()
        .take(90)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Writes beside the file, then swaps it in: a crash never leaves half a file.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

impl Hosts {
    pub fn open(data_dir: &Path, models: PathBuf) -> Self {
        let dir = data_dir.join(DIR);
        let book = match fs::read(dir.join("book.json")) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
                // Keep what can't be read: the next save would overwrite it.
                eprintln!("hosts: book.json: {e}");
                let _ = fs::rename(dir.join("book.json"), dir.join("book.broken.json"));
                Book::default()
            }),
            Err(_) => Book::default(),
        };
        Self {
            dir,
            models,
            engine: OnceLock::new(),
            book: Mutex::new(book),
            files: Mutex::new(()),
            recheck: Mutex::new(Recheck::default()),
            error: Mutex::new(None),
        }
    }

    /// Loaded at the first use (a fifth of a second, 100 MB), not for sellers who never use it.
    fn engine(&self) -> Result<&Engine, String> {
        self.engine
            .get_or_init(|| Engine::load(&self.models))
            .as_ref()
            .map_err(|e| {
                eprintln!("hosts: models: {e}");
                "เปิดตัวจับใบหน้าไม่ได้ ลองติดตั้งแอปใหม่".to_string()
            })
    }

    pub fn on_for(&self, handle: &str) -> bool {
        lock(&self.book)
            .channels
            .iter()
            .any(|c| c.eq_ignore_ascii_case(handle))
    }

    fn change<T>(&self, f: impl FnOnce(&mut Book) -> Result<T, String>) -> Result<T, String> {
        let mut book = lock(&self.book);
        let mut next = book.clone();
        let out = f(&mut next)?;
        let bytes = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        fs::create_dir_all(&self.dir)
            .and_then(|()| replace(&self.dir.join("book.json"), &bytes))
            .map_err(|e| format!("บันทึกไม่ได้: {e}"))?;
        *book = next;
        Ok(out)
    }

    /// One picture against the hosts in `book`. A panic in the models is an error like any other:
    /// it must not cost a snapshot or leave a recheck running for ever.
    fn look(&self, book: &Book, jpeg: &[u8], area: Option<Area>, t: i64) -> Result<Frame, String> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.look_inner(book, jpeg, area, t)
        }))
        .unwrap_or_else(|_| Err("ตัวจับใบหน้าขัดข้องกับภาพนี้".into()))
    }

    fn look_inner(
        &self,
        book: &Book,
        jpeg: &[u8],
        area: Option<Area>,
        t: i64,
    ) -> Result<Frame, String> {
        let engine = self.engine()?;
        let mut pic = Picture::from_jpeg(jpeg)?;
        if let Some(a) = area {
            pic = pic.crop(a);
        }
        let black = area.is_none() || pic.is_black();
        let found = if black {
            Vec::new()
        } else {
            engine.detect(&pic, SMALLEST)?
        };
        let known: Vec<(&str, &[f32])> = book
            .hosts
            .iter()
            .flat_map(|h| {
                h.photos
                    .iter()
                    .map(|p| (h.id.as_str(), p.vector.as_slice()))
            })
            .collect();
        let mut vectors = Vec::new();
        if !known.is_empty() {
            for f in &found {
                vectors.push(engine.vector(&pic, f)?);
            }
        }
        let hosts: Vec<String> = match_hosts(&vectors, &known)
            .into_iter()
            .map(str::to_string)
            .collect();
        Ok(Frame {
            t,
            faces: found.len() as u32,
            unknown: (found.len() - hosts.len()) as u32,
            hosts,
            black,
        })
    }

    /// Looks at a snapshot just taken and writes down who is in it. `area` is where the live video
    /// is (`None`: no video in the picture). Blocking.
    pub fn record(
        &self,
        handle: &str,
        live: &LiveRef,
        jpeg: &[u8],
        area: Option<Area>,
        file: Option<PathBuf>,
    ) {
        if !self.on_for(handle) {
            return;
        }
        let book = lock(&self.book).clone();
        let done = self
            .look(&book, jpeg, area, now_ms())
            .and_then(|mut frame| {
                let _held = lock(&self.files);
                // Someone removed while this was being looked at stays removed.
                let seen = frame.hosts.len();
                frame
                    .hosts
                    .retain(|id| lock(&self.book).hosts.iter().any(|h| h.id == *id));
                frame.unknown += (seen - frame.hosts.len()) as u32;
                let dir = self.dir.join("lives");
                let path = dir.join(live_name(&live.key)).with_extension("jsonl");
                let mut text = String::new();
                if !path.exists() {
                    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    let head = Head {
                        handle: handle.to_string(),
                        key: live.key.clone(),
                        version: book.version,
                    };
                    text = serde_json::to_string(&head).map_err(|e| e.to_string())? + "\n";
                }
                text += &serde_json::to_string(&Line { frame, file, area })
                    .map_err(|e| e.to_string())?;
                text.push('\n');
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .and_then(|mut f| f.write_all(text.as_bytes()))
                    .map_err(|e| e.to_string())
            });
        let mut error = lock(&self.error);
        if let Err(e) = &done
            && error.as_ref() != Some(e)
        {
            eprintln!("hosts: {handle}: {e}");
        }
        *error = done.err();
    }

    fn read_live(path: &Path) -> Option<(Head, Vec<Line>)> {
        let text = fs::read_to_string(path).ok()?;
        let mut rows = text.lines();
        let head = serde_json::from_str(rows.next()?).ok()?;
        // A line cut short by a crash is skipped.
        let mut lines: Vec<Line> = rows.filter_map(|l| serde_json::from_str(l).ok()).collect();
        lines.sort_by_key(|l| l.frame.t);
        Some((head, lines))
    }

    fn write_live(path: &Path, head: &Head, lines: &[Line]) -> Result<(), String> {
        let mut text = serde_json::to_string(head).map_err(|e| e.to_string())? + "\n";
        for l in lines {
            text += &serde_json::to_string(l).map_err(|e| e.to_string())?;
            text.push('\n');
        }
        // The file's time stays that of the last snapshot: `live_files` sorts by it.
        let at = fs::metadata(path).and_then(|m| m.modified());
        replace(path, text.as_bytes())
            .and_then(|()| match at {
                Ok(at) => fs::File::options()
                    .append(true)
                    .open(path)?
                    .set_modified(at),
                Err(_) => Ok(()),
            })
            .map_err(|e| format!("บันทึกไม่ได้: {e}"))
    }

    /// The lives, latest first.
    fn live_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<_> = fs::read_dir(self.dir.join("lives"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
            .map(|e| (e.metadata().and_then(|m| m.modified()).ok(), e.path()))
            .collect();
        files.sort_by(|a, b| b.cmp(a));
        files.into_iter().map(|f| f.1).collect()
    }

    fn live_path(&self, live: &str) -> Result<PathBuf, String> {
        let path = self.dir.join("lives").join(format!("{live}.jsonl"));
        if is_id(live) && path.is_file() {
            Ok(path)
        } else {
            Err("ไม่มีไลฟ์นี้แล้ว".into())
        }
    }

    /// Everything the page shows, with the latest `limit` lives. `every` is the capture interval
    /// in ms.
    fn state(&self, every: i64, limit: usize) -> Value {
        let book = lock(&self.book).clone();
        let files = self.live_files();
        let mut lives: Vec<(i64, Value)> = files
            .iter()
            .take(limit)
            .filter_map(|p| {
                let (head, lines) = Self::read_live(p)?;
                let frames: Vec<Frame> = lines.iter().map(|l| l.frame.clone()).collect();
                let last = frames.last()?;
                let s: Summary = summary(&frames);
                let on = now_ms() - last.t < every + NOW;
                Some((
                    s.start,
                    json!({
                        "live": p.file_stem()?.to_str()?,
                        "handle": head.handle,
                        "now": on.then_some(last),
                        "stale": head.version != book.version,
                        "pictures": lines.iter().filter(|l| l.file.as_ref().is_some_and(|f| f.is_file())).count(),
                        "summary": s,
                    }),
                ))
            })
            .collect();
        lives.sort_by_key(|l| -l.0);
        json!({
            "channels": book.channels,
            "hosts": book.hosts.iter().map(|h| json!({
                "id": h.id, "name": h.name, "consentAt": h.consent_at,
                "photos": h.photos.iter().map(|p| &p.id).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "lives": lives.into_iter().map(|l| l.1).collect::<Vec<_>>(),
            "more": files.len() > limit,
            "recheck": lock(&self.recheck).clone(),
            "error": lock(&self.error).clone(),
        })
    }

    fn add_photo(&self, host: &str, jpeg: &[u8]) -> Result<Value, String> {
        let pic = Picture::from_jpeg(jpeg).map_err(|_| "เปิดรูปนี้ไม่ได้")?;
        let engine = self.engine()?;
        let faces = engine.detect(&pic, 30.0)?;
        let [face] = faces.as_slice() else {
            return Err(if faces.is_empty() {
                "ไม่พบใบหน้าในรูปนี้ ใช้รูปที่เห็นหน้าชัด".into()
            } else {
                format!("รูปนี้มี {} หน้า ใช้รูปที่มีคนเดียว", faces.len())
            });
        };
        if face.side() < SMALLEST_PHOTO {
            return Err("หน้าในรูปเล็กเกินไป ใช้รูปที่ถ่ายใกล้กว่านี้".into());
        }
        let vector = engine.vector(&pic, face)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let path = self.dir.join("photos").join(format!("{id}.jpg"));
        let best = |h: &Host| {
            h.photos
                .iter()
                .map(|p| alike(&p.vector, &vector))
                .fold(-1.0, f32::max)
        };
        let added = self.change(|b| {
            let own = b
                .hosts
                .iter()
                .find(|h| h.id == host)
                .ok_or("ไม่มีคนนี้ในรายชื่อแล้ว")?;
            if own.photos.len() >= MAX_PHOTOS {
                return Err(format!("ใส่ได้คนละไม่เกิน {MAX_PHOTOS} รูป"));
            }
            let like_own = best(own);
            if let Some(o) = b
                .hosts
                .iter()
                .find(|h| h.id != host && best(h) >= SAME && best(h) > like_own)
            {
                return Err(format!("รูปนี้เหมือน “{}” ที่เพิ่มไว้แล้ว", o.name));
            }
            let odd = !own.photos.is_empty() && like_own < SAME;
            fs::create_dir_all(self.dir.join("photos"))
                .and_then(|()| fs::write(&path, jpeg))
                .map_err(|e| format!("บันทึกรูปไม่ได้: {e}"))?;
            if let Some(h) = b.hosts.iter_mut().find(|h| h.id == host) {
                h.photos.push(Photo {
                    id: id.clone(),
                    vector: vector.clone(),
                });
            }
            b.version += 1;
            Ok(json!({"id": id, "warning": odd.then_some("หน้าในรูปนี้ไม่ค่อยเหมือนรูปอื่นของคนนี้ เช็กว่าเป็นคนเดียวกัน")}))
        });
        if added.is_err() {
            let _ = fs::remove_file(&path);
        }
        added
    }

    fn delete_photos(&self, photos: &[Photo]) {
        for p in photos {
            let _ = fs::remove_file(self.dir.join("photos").join(format!("{}.jpg", p.id)));
        }
    }

    /// Photos, vectors and every mention in the lives (they count as nobody enrolled from then on).
    fn remove_host(&self, id: &str) -> Result<(), String> {
        let gone = self.change(|b| {
            let i = b
                .hosts
                .iter()
                .position(|h| h.id == id)
                .ok_or("ไม่มีคนนี้ในรายชื่อแล้ว")?;
            b.version += 1;
            Ok(b.hosts.remove(i))
        })?;
        self.delete_photos(&gone.photos);
        let _held = lock(&self.files);
        for path in self.live_files() {
            let Some((head, mut lines)) = Self::read_live(&path) else {
                continue;
            };
            let mut hit = false;
            for l in &mut lines {
                if let Some(i) = l.frame.hosts.iter().position(|h| h == id) {
                    l.frame.hosts.remove(i);
                    l.frame.unknown += 1;
                    hit = true;
                }
            }
            if hit {
                Self::write_live(&path, &head, &lines)?;
            }
        }
        Ok(())
    }

    /// Looks at a live's kept snapshots again with the hosts as they are now. Blocking.
    fn recheck(&self, path: &Path) -> Result<(), String> {
        let book = lock(&self.book).clone();
        let (_, lines) = {
            let _held = lock(&self.files);
            Self::read_live(path).ok_or("อ่านไลฟ์นี้ไม่ได้")?
        };
        lock(&self.recheck).total = lines.len();
        let mut fresh = std::collections::HashMap::new();
        for l in &lines {
            if let Some(bytes) = l.file.as_ref().and_then(|f| fs::read(f).ok()) {
                fresh.insert(l.frame.t, self.look(&book, &bytes, l.area, l.frame.t)?);
            }
            lock(&self.recheck).done += 1;
        }
        // Snapshots may have come in, or hosts changed, meanwhile.
        let _held = lock(&self.files);
        if lock(&self.book).version != book.version {
            return Err("รายชื่อเปลี่ยนระหว่างตรวจ กดตรวจใหม่อีกครั้ง".into());
        }
        let (mut head, mut lines) = Self::read_live(path).ok_or("อ่านไลฟ์นี้ไม่ได้")?;
        head.version = book.version;
        for l in &mut lines {
            if let Some(f) = fresh.remove(&l.frame.t) {
                l.frame = f;
            }
        }
        Self::write_live(path, &head, &lines)
    }
}

/// Answers the page. Blocking work runs off the async threads.
pub async fn run(shell: Arc<Shell>, op: Op) -> Result<Value, String> {
    let every = i64::try_from(lock(&shell.capture).every_seconds * 1000).unwrap_or(30_000);
    tauri::async_runtime::spawn_blocking(move || answer(&shell, op, every))
        .await
        .map_err(|e| e.to_string())?
}

fn answer(shell: &Arc<Shell>, op: Op, every: i64) -> Result<Value, String> {
    let h = &shell.hosts;
    let ok = json!({"ok": true});
    match op {
        Op::State { all } => Ok(h.state(every, if all { 200 } else { 5 })),
        Op::Channel { handle, on } => {
            let handle = handle.trim_start_matches('@').to_ascii_lowercase();
            if !ids::is_handle(&handle) {
                return Err("ชื่อช่องไม่ถูกต้อง".into());
            }
            h.change(|b| {
                b.channels.retain(|c| *c != handle);
                if on {
                    b.channels.push(handle);
                }
                Ok(ok)
            })
        }
        Op::AddHost { name, consent } => {
            let name = name.trim().to_string();
            if name.is_empty() || name.chars().count() > 60 {
                return Err("ใส่ชื่อคนไลฟ์ (ไม่เกิน 60 ตัวอักษร)".into());
            }
            if !consent {
                return Err("ต้องได้รับความยินยอมจากเจ้าของใบหน้าก่อน".into());
            }
            h.change(|b| {
                if b.hosts.len() >= MAX_HOSTS {
                    return Err(format!("เพิ่มได้ไม่เกิน {MAX_HOSTS} คน"));
                }
                if b.hosts.iter().any(|x| x.name == name) {
                    return Err("มีชื่อนี้อยู่แล้ว".into());
                }
                b.hosts.push(Host {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    name,
                    consent_at: chrono::Local::now().to_rfc3339(),
                    photos: Vec::new(),
                });
                Ok(ok)
            })
        }
        Op::RemoveHost { host } => h.remove_host(&host).map(|()| ok),
        Op::AddPhoto { host, jpeg } => {
            if jpeg.len() > MAX_PHOTO / 3 * 4 {
                return Err("รูปใหญ่เกินไป".into());
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(jpeg)
                .map_err(|_| "เปิดรูปนี้ไม่ได้")?;
            h.add_photo(&host, &bytes)
        }
        Op::RemovePhoto { photo } => {
            let gone = h.change(|b| {
                for x in &mut b.hosts {
                    if let Some(i) = x.photos.iter().position(|p| p.id == photo) {
                        b.version += 1;
                        return Ok(x.photos.remove(i));
                    }
                }
                Err("ไม่มีรูปนี้แล้ว".into())
            })?;
            h.delete_photos(&[gone]);
            Ok(ok)
        }
        Op::Photo { photo } => {
            if !is_id(&photo) {
                return Err("ไม่มีรูปนี้แล้ว".into());
            }
            let bytes = fs::read(h.dir.join("photos").join(format!("{photo}.jpg")))
                .map_err(|_| "ไม่มีรูปนี้แล้ว")?;
            Ok(json!(
                base64::engine::general_purpose::STANDARD.encode(bytes)
            ))
        }
        Op::Recheck { live } => {
            let path = h.live_path(&live)?;
            {
                let mut r = lock(&h.recheck);
                if r.running {
                    return Err("กำลังตรวจอีกไลฟ์อยู่ รอให้เสร็จก่อน".into());
                }
                *r = Recheck {
                    live,
                    running: true,
                    ..Recheck::default()
                };
            }
            let shell = Arc::clone(shell);
            std::thread::spawn(move || {
                let h = &shell.hosts;
                let done = h.recheck(&path);
                let mut r = lock(&h.recheck);
                r.running = false;
                r.error = done.err();
            });
            Ok(ok)
        }
        Op::RemoveLive { live } => {
            let path = h.live_path(&live)?;
            let _held = lock(&h.files);
            fs::remove_file(path).map_err(|e| e.to_string())?;
            Ok(ok)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> (PathBuf, Hosts) {
        let dir = std::env::temp_dir().join(format!("phang-hosts-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let models = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/models"));
        let h = Hosts::open(&dir, models);
        (dir, h)
    }

    fn line(t: i64, hosts: &[&str]) -> Line {
        Line {
            frame: Frame {
                t,
                faces: hosts.len() as u32,
                hosts: hosts.iter().map(|s| s.to_string()).collect(),
                ..Frame::default()
            },
            file: None,
            area: None,
        }
    }

    #[test]
    fn off_unless_switched_on() {
        let (dir, h) = scratch("off");
        let live = LiveRef {
            key: "x-1:2".into(),
            started_at: None,
        };
        h.record("shop", &live, b"not a picture", None, None);
        assert!(!dir.join(DIR).exists(), "nothing is written while off");
        h.change(|b| {
            b.channels.push("shop".into());
            Ok(())
        })
        .unwrap();
        assert!(h.on_for("Shop") && !h.on_for("other"));
        assert!(Hosts::open(&dir, PathBuf::new()).on_for("shop"), "kept");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn removing_a_host_removes_them_everywhere() {
        let (dir, h) = scratch("remove");
        h.change(|b| {
            for id in ["a", "b"] {
                b.hosts.push(Host {
                    id: id.into(),
                    name: id.into(),
                    consent_at: String::new(),
                    photos: vec![Photo {
                        id: format!("p{id}"),
                        vector: vec![1.0],
                    }],
                });
            }
            Ok(())
        })
        .unwrap();
        for d in ["photos", "lives"] {
            fs::create_dir_all(h.dir.join(d)).unwrap();
        }
        fs::write(h.dir.join("photos/pa.jpg"), b"x").unwrap();
        let path = h.dir.join("lives/l.jsonl");
        let head = Head {
            handle: "shop".into(),
            key: "l".into(),
            version: 0,
        };
        Hosts::write_live(&path, &head, &[line(1, &["a", "b"]), line(2, &["b"])]).unwrap();
        h.remove_host("a").unwrap();
        assert!(!h.dir.join("photos/pa.jpg").exists());
        let (_, lines) = Hosts::read_live(&path).unwrap();
        assert_eq!(lines[0].frame.hosts, ["b"]);
        assert_eq!((lines[0].frame.faces, lines[0].frame.unknown), (2, 1));
        assert!(
            !fs::read_to_string(h.dir.join("book.json"))
                .unwrap()
                .contains("\"pa\"")
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_line_cut_short_is_skipped() {
        let (dir, h) = scratch("cut");
        fs::create_dir_all(h.dir.join("lives")).unwrap();
        let path = h.dir.join("lives/l.jsonl");
        let head = Head {
            handle: "shop".into(),
            key: "l".into(),
            version: 0,
        };
        Hosts::write_live(&path, &head, &[line(1, &["a"])]).unwrap();
        let text = fs::read_to_string(&path).unwrap() + "{\"t\":2,\"fac";
        fs::write(&path, text).unwrap();
        assert_eq!(Hosts::read_live(&path).unwrap().1.len(), 1);
        assert_eq!(
            h.state(30_000, 5)["lives"][0]["summary"]["people"][0]["id"],
            "a"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn names_are_safe_paths() {
        assert_eq!(live_name("x-ab:74../\\1"), "x-ab_74____1");
        let (_, h) = scratch("path");
        assert!(h.live_path("../book").is_err());
    }

    /// By hand, on a scratch copy of real lives: `PHANG_HOSTS_DATA=<data folder> cargo test -p
    /// phang-desktop recheck_real -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a folder of real lives"]
    fn recheck_real() {
        let dir = PathBuf::from(std::env::var_os("PHANG_HOSTS_DATA").expect("PHANG_HOSTS_DATA"));
        let models = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/models"));
        let h = Hosts::open(&dir, models);
        for p in h.live_files() {
            let t = std::time::Instant::now();
            h.recheck(&p).unwrap();
            let frames: Vec<Frame> = Hosts::read_live(&p)
                .unwrap()
                .1
                .into_iter()
                .map(|l| l.frame)
                .collect();
            let mut s = summary(&frames);
            s.unknown_spans.clear();
            println!("{:?} {s:?} {:?}", p.file_name(), t.elapsed());
        }
    }
}
