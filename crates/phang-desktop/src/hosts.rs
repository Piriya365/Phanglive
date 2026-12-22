//! Who is on camera (an option of the "ผู้ช่วยไลฟ์" page): the hosts the seller enrolled for a
//! channel are looked for in its live video every few seconds, to tell who is on now and how long
//! each was on. Every channel has its own list; someone who is on several is in several.
//!
//! The picture looked at comes straight from the page's video, stays in memory and is dropped
//! right after; the snapshots (`capture.rs`) have nothing to do with it and may be off. Lives from
//! before that were looked at through their snapshots: those still kept can be looked at again.
//!
//! Off until the seller switches it on for a channel. Names and times go to the cloud
//! ([`share_loop`]); photos and face vectors stay in `<data>/hosts` on this computer, unless the
//! seller shares the list with their other computers (`roster.rs`, encrypted):
//! - `book.json`: channels it is on for; hosts with their channels, consent and photos' face vectors
//! - `sent.json`: which lives' times the cloud has, to send them again when they change
//! - `others.json`: when the same people were on camera on the seller's other computers (`others.rs`)
//! - `photos/<id>.jpg`: the photos
//! - `lives/<name>.jsonl`: one line about the live, then one for each time what is seen changes:
//!   which hosts, and how many faces of nobody enrolled (only the number, nothing about the face)

pub(crate) mod others;
pub mod roster;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use phang_faces::presence::{Frame, Steady, Summary, summary};
use phang_faces::{Engine, Picture, SAME, Vector, alike, match_hosts};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::WebviewWindow;

use crate::app::{Shell, lock};
use crate::cloud::{self, Entry, Outbox, PersonOut, SpanOut};
use crate::ids;
use crate::onair::{LiveRef, PageVideo};
use crate::{recap, scripts};

pub const DIR: &str = "hosts";
/// How often the live video is looked at (a look takes about a quarter of a second).
const EVERY: Duration = Duration::from_secs(3);
/// On a slow computer, or with many lives: rest this many times as long as a look took.
const REST: u32 = 4;
/// No picture of the live for this long while it is on air (the video stopped and would not
/// start again, or came out black): the page is loaded again.
const STUCK: Duration = Duration::from_secs(120);
/// At most this often.
const STUCK_RELOAD_EVERY: Duration = Duration::from_secs(300);
/// Looks further apart (ms) than this are not one line.
const TOGETHER: i64 = 30_000;
/// Faces smaller than this share of the picture's shorter side are not looked at.
const SMALLEST: f32 = 0.078;
/// The same for a host's photo, which should be a good one.
const SMALLEST_PHOTO: f32 = 70.0;
const MAX_PHOTO: usize = 6 * 1024 * 1024;
const MAX_PHOTOS: usize = 10;
const MAX_HOSTS: usize = 50;
/// How old (ms) the last look may be for "on camera now".
const NOW: i64 = 30_000;
/// How often changed times are put in the cloud's outbox.
const SHARE_EVERY: Duration = Duration::from_secs(30);
/// The cloud's key for everybody not on the list, together.
const UNKNOWN: &str = "unknown";
/// The cloud takes this many pieces of time a person.
const MAX_SPANS: usize = 1000;

/// The live video's place in the snapshot, as shares: x, y, width, height.
pub type Area = (f64, f64, f64, f64);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Book {
    /// Handles (lower case) the seller switched this on for.
    channels: Vec<String>,
    hosts: Vec<Host>,
    /// Goes up with every change of a list.
    version: u64,
    /// The version of each channel's (lower case) last change: its lives looked at with an earlier
    /// one are out of date.
    versions: BTreeMap<String, u64>,
    /// Ids of people removed, so that another computer's list doesn't bring them back.
    gone: Vec<String>,
}

impl Book {
    /// Only what concerns this channel.
    fn of(&self, handle: &str) -> Self {
        let mut b = self.clone();
        b.hosts.retain(|h| h.is_on(handle));
        b
    }

    fn version_of(&self, handle: &str) -> u64 {
        let v = self.versions.get(&handle.to_ascii_lowercase());
        v.copied().unwrap_or(0)
    }

    fn changed(&mut self, channels: &[String]) {
        self.version += 1;
        for c in channels {
            self.versions.insert(c.clone(), self.version);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Host {
    id: String,
    name: String,
    /// When the seller confirmed that this person agreed (local time, RFC 3339).
    consent_at: String,
    photos: Vec<Photo>,
    /// Handles (lower case) this person is looked for on. `None`: from before there was a list per
    /// channel (see `Hosts::give_channels`).
    #[serde(default)]
    channels: Option<Vec<String>>,
    /// When the name or channels last changed (ms since 1970).
    #[serde(default)]
    edited: i64,
    /// Like `Book::gone`.
    #[serde(default)]
    gone_photos: Vec<String>,
}

impl Host {
    fn is_on(&self, handle: &str) -> bool {
        self.channels
            .iter()
            .flatten()
            .any(|c| c.eq_ignore_ascii_case(handle))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started_at: Option<String>,
}

/// A live's file worked out, kept for as long as the file stays the same.
struct Worked {
    modified: Option<SystemTime>,
    len: u64,
    head: Head,
    last: Frame,
    /// Snapshots it was looked at through (older lives).
    pictures: Vec<PathBuf>,
    summary: Summary,
}

/// What the cloud has of a live.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Sent {
    handle: String,
    key: String,
    /// Of the people sent.
    digest: String,
}

/// One line: looks that showed the same, or one snapshot (older lives).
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
    State {
        all: bool,
    },
    Channel {
        handle: String,
        on: bool,
    },
    /// When one person was on camera on a channel, in every live kept here.
    Times {
        host: String,
        handle: String,
    },
    AddHost {
        name: String,
        consent: bool,
        handle: String,
    },
    /// Looks for this person on this channel, or no longer.
    HostChannel {
        host: String,
        handle: String,
        on: bool,
    },
    RemoveHost {
        host: String,
    },
    AddPhoto {
        host: String,
        jpeg: String,
    },
    RemovePhoto {
        photo: String,
    },
    Photo {
        photo: String,
    },
    Recheck {
        live: String,
    },
    RemoveLive {
        live: String,
    },
    /// What a channel's lives were like (see `recap.rs`), with who was on camera.
    Recaps {
        handle: String,
        all: bool,
    },
    RemoveRecap {
        live: String,
    },
    /// A snapshot of a channel kept on this computer from between `from` and `to` (ms), the one
    /// nearest the middle: base64 JPEG, or null.
    RecapShot {
        handle: String,
        from: i64,
        to: i64,
    },
    /// One list on several computers (see `roster.rs`).
    SyncStart {
        consent: bool,
    },
    SyncJoin {
        code: String,
        consent: bool,
    },
    SyncStop {
        wipe: bool,
    },
}

pub struct Hosts {
    dir: PathBuf,
    models: PathBuf,
    engine: OnceLock<Result<Engine, String>>,
    book: Mutex<Book>,
    /// Held while a live's file is written.
    files: Mutex<()>,
    /// The last line written of the live on now, by file, to take more looks in.
    tails: Mutex<HashMap<PathBuf, Tail>>,
    worked: Mutex<HashMap<PathBuf, Arc<Worked>>>,
    /// One look at a time, however many lives are on.
    looking: Mutex<()>,
    recheck: Mutex<Recheck>,
    /// The last error of a check (shown in the page).
    error: Mutex<Option<String>>,
    /// Why a channel's live gives no picture now (`scripts::VIDEO_WHY_JS`), by channel.
    why: Mutex<HashMap<String, String>>,
    sync: roster::Sync,
    others: Mutex<others::Others>,
}

struct Tail {
    /// Where the line starts, and where the file ended after it: another length means that the
    /// file was written by something else since.
    start: u64,
    end: u64,
    frame: Frame,
}

/// What `FACE_FRAME_JS` gives: the live video's picture now.
#[derive(Deserialize)]
struct Grab {
    #[serde(flatten)]
    video: PageVideo,
    jpeg: String,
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
pub fn live_name(key: &str) -> String {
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
                phang_log::log!("hosts: book.json: {e}");
                let _ = fs::rename(dir.join("book.json"), dir.join("book.broken.json"));
                Book::default()
            }),
            Err(_) => Book::default(),
        };
        let hosts = Self {
            dir,
            models,
            engine: OnceLock::new(),
            book: Mutex::new(book),
            files: Mutex::new(()),
            tails: Mutex::default(),
            worked: Mutex::default(),
            looking: Mutex::new(()),
            recheck: Mutex::new(Recheck::default()),
            error: Mutex::new(None),
            why: Mutex::new(HashMap::new()),
            sync: roster::Sync::default(),
            others: Mutex::default(),
        };
        hosts.give_channels();
        hosts.open_sync();
        hosts.open_others();
        hosts
    }

    /// People from before every channel had its own list go to the channel where they were seen
    /// most; seen nowhere yet: to the channels this is on for.
    fn give_channels(&self) {
        if lock(&self.book).hosts.iter().all(|h| h.channels.is_some()) {
            return;
        }
        let mut seen: HashMap<String, i64> = HashMap::new();
        for p in self.live_files() {
            if let Some(w) = self.worked(&p) {
                *seen.entry(w.head.handle.to_ascii_lowercase()).or_default() +=
                    w.summary.people.iter().map(|p| p.ms).sum::<i64>();
            }
        }
        let most = seen.into_iter().filter(|s| s.1 > 0).max_by_key(|s| s.1);
        let done = self.change(|b| {
            let to = most.map_or_else(|| b.channels.clone(), |m| vec![m.0]);
            for h in b.hosts.iter_mut().filter(|h| h.channels.is_none()) {
                h.channels = Some(to.clone());
            }
            for c in to {
                b.versions.insert(c, b.version);
            }
            Ok(())
        });
        if let Err(e) = done {
            phang_log::log!("hosts: channels: {e}");
        }
    }

    /// Loaded at the first use (a fifth of a second, 100 MB), not for sellers who never use it.
    fn engine(&self) -> Result<&Engine, String> {
        self.engine
            .get_or_init(|| Engine::load(&self.models))
            .as_ref()
            .map_err(|e| {
                phang_log::log!("hosts: models: {e}");
                "เปิดตัวจับใบหน้าไม่ได้ ลองติดตั้งแอปใหม่".to_string()
            })
    }

    /// Who was on camera on a channel at each of these times (ms): the names of those seen in
    /// the minute before, longest seen first; if nobody, in the three minutes before. Empty when
    /// nobody was seen or this is off for the channel.
    pub fn on_camera_at(&self, handle: &str, times: &[i64]) -> Vec<Vec<String>> {
        if times.is_empty() || !self.on_for(handle) {
            return vec![Vec::new(); times.len()];
        }
        let people = self.people_on(handle);
        let names: HashMap<String, String> = lock(&self.book)
            .hosts
            .iter()
            .map(|h| (h.id.clone(), h.name.clone()))
            .collect();
        times
            .iter()
            .map(|&t| {
                for back in [60_000, 180_000] {
                    let mut v: Vec<(i64, &String)> = people
                        .iter()
                        .map(|(id, s)| (time_in(s, t - back, t + 5_000), id))
                        .filter(|x| x.0 > 0)
                        .collect();
                    if !v.is_empty() {
                        v.sort_unstable_by(|a, b| b.cmp(a));
                        return v
                            .iter()
                            .filter_map(|(_, id)| names.get(*id).cloned())
                            .collect();
                    }
                }
                Vec::new()
            })
            .collect()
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
        self.touched();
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
            engine.detect(&pic, SMALLEST * pic.w.min(pic.h) as f32)?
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
            ..Frame::default()
        })
    }

    /// One look at the live video (`None`: no video plays now). Blocking.
    fn look_now(&self, handle: &str, jpeg: Option<&[u8]>) -> Result<(Frame, u64), String> {
        let _one = lock(&self.looking);
        let t = now_ms();
        let book = lock(&self.book).of(handle);
        let whole = (0.0, 0.0, 1.0, 1.0);
        let frame = match jpeg {
            Some(j) => self.look(&book, j, Some(whole), t)?,
            None => Frame {
                t,
                black: true,
                ..Frame::default()
            },
        };
        Ok((frame, book.version_of(handle)))
    }

    /// Writes down what a look showed; `version` is the book's when it was looked at.
    fn record(
        &self,
        handle: &str,
        live: &LiveRef,
        mut frame: Frame,
        version: u64,
    ) -> Result<(), String> {
        let _held = lock(&self.files);
        // Someone removed while this was being looked at stays removed.
        let seen = frame.hosts.len();
        let list = lock(&self.book).of(handle).hosts;
        frame.hosts.retain(|id| list.iter().any(|h| h.id == *id));
        frame.unknown += (seen - frame.hosts.len()) as u32;
        let dir = self.dir.join("lives");
        let path = dir.join(live_name(&live.key)).with_extension("jsonl");
        let mut tails = lock(&self.tails);
        let len = fs::metadata(&path).map(|m| m.len()).ok();
        let mut start = len.unwrap_or(0);
        let grown = tails.remove(&path).and_then(|mut t| {
            (len == Some(t.end) && t.frame.extend(&frame, TOGETHER)).then_some(t)
        });
        if let Some(t) = grown {
            (start, frame) = (t.start, t.frame);
        } else if len.is_none() {
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let head = Head {
                handle: handle.to_string(),
                key: live.key.clone(),
                version,
                started_at: live.started_at.clone(),
            };
            let head = serde_json::to_string(&head).map_err(|e| e.to_string())? + "\n";
            fs::write(&path, &head).map_err(|e| e.to_string())?;
            start = head.len() as u64;
        } else if !fs::read(&path).is_ok_and(|b| b.ends_with(b"\n")) {
            // After a crash the last line may have no end.
            fs::File::options()
                .append(true)
                .open(&path)
                .and_then(|mut f| f.write_all(b"\n"))
                .map_err(|e| e.to_string())?;
            start += 1;
        }
        let line = Line {
            frame: frame.clone(),
            file: None,
            area: None,
        };
        let text = serde_json::to_string(&line).map_err(|e| e.to_string())? + "\n";
        // The line only ever grows (more looks, a later time), so this covers the old one whole.
        fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|mut f| {
                f.seek(SeekFrom::Start(start))?;
                f.write_all(text.as_bytes())
            })
            .map_err(|e| e.to_string())?;
        let end = start + text.len() as u64;
        tails.retain(|_, t| now_ms() - t.frame.last() < TOGETHER);
        tails.insert(path, Tail { start, end, frame });
        Ok(())
    }

    /// Why `handle`'s live gives no picture now; `None` once it does.
    fn set_why(&self, handle: &str, why: Option<String>) {
        let mut all = lock(&self.why);
        let key = handle.to_ascii_lowercase();
        let word = |w: &str| w.split(' ').next().map(str::to_string);
        match why {
            Some(w) => {
                // The rest of it (how dark, say) is another at every look.
                if all.get(&key).map(|o| word(o)) != Some(word(&w)) {
                    phang_log::log!("hosts: {handle}: no picture: {w}");
                }
                all.insert(key, w);
            }
            None => {
                if all.remove(&key).is_some() {
                    phang_log::log!("hosts: {handle}: picture is back");
                }
            }
        }
    }

    fn why_of(&self, handle: &str) -> Option<String> {
        lock(&self.why).get(&handle.to_ascii_lowercase()).cloned()
    }

    fn note_error(&self, handle: &str, e: Option<String>) {
        let mut error = lock(&self.error);
        if let Some(e) = &e
            && error.as_ref() != Some(e)
        {
            phang_log::log!("hosts: {handle}: {e}");
        }
        *error = e;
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

    /// `None`: nothing in it (yet), or it can't be read.
    fn worked(&self, path: &Path) -> Option<Arc<Worked>> {
        let meta = fs::metadata(path).ok()?;
        let (modified, len) = (meta.modified().ok(), meta.len());
        if let Some(w) = lock(&self.worked).get(path)
            && (w.modified, w.len) == (modified, len)
        {
            return Some(Arc::clone(w));
        }
        let (head, lines) = Self::read_live(path)?;
        let pictures = lines.iter().filter_map(|l| l.file.clone()).collect();
        let frames: Vec<Frame> = lines.into_iter().map(|l| l.frame).collect();
        let w = Arc::new(Worked {
            modified,
            len,
            head,
            last: frames.last()?.clone(),
            pictures,
            summary: summary(&frames),
        });
        lock(&self.worked).insert(path.to_path_buf(), Arc::clone(&w));
        Some(w)
    }

    /// Everything the page shows, with each channel's latest `limit` lives.
    fn state(&self, limit: usize) -> Value {
        let book = lock(&self.book).clone();
        let all: Vec<(PathBuf, Arc<Worked>)> = self
            .live_files()
            .into_iter()
            .filter_map(|p| self.worked(&p).map(|w| (p, w)))
            .collect();
        let mut more: Vec<String> = Vec::new();
        let mut shown: HashMap<String, usize> = HashMap::new();
        let mut lives: Vec<(i64, Value)> = all
            .iter()
            .filter(|(_, w)| {
                let handle = w.head.handle.to_ascii_lowercase();
                let n = shown.entry(handle.clone()).or_default();
                *n += 1;
                if *n == limit + 1 {
                    more.push(handle);
                }
                *n <= limit
            })
            .filter_map(|(p, w)| {
                let (head, last, s) = (&w.head, &w.last, &w.summary);
                let on = now_ms() - last.last() < NOW;
                Some((
                    s.start,
                    json!({
                        "live": p.file_stem()?.to_str()?,
                        "handle": head.handle,
                        "now": on.then(|| json!({
                            "t": last.last(), "hosts": last.hosts,
                            "unknown": last.unknown, "black": last.black,
                            "why": last.black.then(|| self.why_of(&head.handle)).flatten(),
                        })),
                        "stale": head.version < book.version_of(&head.handle),
                        "pictures": w.pictures.iter().filter(|f| f.is_file()).count(),
                        "summary": s,
                    }),
                ))
            })
            .collect();
        lives.sort_by_key(|l| -l.0);
        let p = Periods::now();
        let spans = {
            let others = lock(&self.others);
            let here = all.iter().flat_map(|(_, w)| times_of(w));
            by_person(here.chain(others.of(&book)), p.week.min(p.month))
        };
        let (hours, today) = (hours(&spans, &p), since(&spans, p.today));
        json!({
            "channels": book.channels,
            "hosts": book.hosts.iter().map(|h| json!({
                "id": h.id, "name": h.name, "consentAt": h.consent_at, "channels": h.channels,
                "photos": h.photos.iter().map(|p| &p.id).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "lives": lives.into_iter().map(|l| l.1).collect::<Vec<_>>(),
            "more": more,
            "hours": hours,
            "today": today,
            "recheck": lock(&self.recheck).clone(),
            "error": lock(&self.error).clone(),
            "sync": self.sync_state(),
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
                return Err(format!(
                    "รูปนี้เหมือน “{}” ที่เพิ่มไว้แล้ว ถ้าเป็นคนเดียวกัน เลือกช่องเพิ่มที่ชื่อนั้นแทน",
                    o.name
                ));
            }
            let odd = !own.photos.is_empty() && like_own < SAME;
            fs::create_dir_all(self.dir.join("photos"))
                .and_then(|()| fs::write(&path, jpeg))
                .map_err(|e| format!("บันทึกรูปไม่ได้: {e}"))?;
            let mut channels = Vec::new();
            if let Some(h) = b.hosts.iter_mut().find(|h| h.id == host) {
                h.photos.push(Photo {
                    id: id.clone(),
                    vector: vector.clone(),
                });
                channels = h.channels.clone().unwrap_or_default();
            }
            b.changed(&channels);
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
            let gone = b.hosts.remove(i);
            b.gone.push(gone.id.clone());
            b.changed(gone.channels.as_deref().unwrap_or_default());
            Ok(gone)
        })?;
        self.delete_photos(&gone.photos);
        self.rewrite_lives(|f| {
            let at = f.hosts.iter().position(|h| h == id);
            if let Some(i) = at {
                f.hosts.remove(i);
                f.unknown += 1;
            }
            at.is_some()
        })
    }

    /// `f` changes a frame and says whether it did.
    fn rewrite_lives(&self, f: impl Fn(&mut Frame) -> bool) -> Result<(), String> {
        let _held = lock(&self.files);
        for path in self.live_files() {
            let Some((head, mut lines)) = Self::read_live(&path) else {
                continue;
            };
            let mut hit = false;
            for l in &mut lines {
                hit |= f(&mut l.frame);
            }
            if hit {
                Self::write_live(&path, &head, &lines)?;
                lock(&self.worked).remove(&path);
            }
        }
        Ok(())
    }

    /// When one person was on camera on a channel, from the first live kept here to now.
    fn times(&self, host: &str, handle: &str) -> Vec<[i64; 2]> {
        let one = self.people_on(handle).remove(host);
        one.unwrap_or_default()
    }

    /// Everyone's time on a channel, by id, here and on the seller's other computers.
    fn people_on(&self, handle: &str) -> BTreeMap<String, Vec<[i64; 2]>> {
        let book = lock(&self.book).clone();
        let here: Vec<Arc<Worked>> = self
            .live_files()
            .into_iter()
            .filter_map(|p| self.worked(&p))
            .collect();
        let others = lock(&self.others);
        let all = here.iter().flat_map(|w| times_of(w));
        by_person(all.chain(others.of(&book)), 0)
            .into_iter()
            .filter(|((h, _), _)| h.eq_ignore_ascii_case(handle))
            .map(|((_, host), spans)| (host, spans))
            .collect()
    }

    /// The channel's lives as `recap.rs` wrote them down, each with its people, longest first.
    fn recaps(&self, handle: &str, limit: usize) -> Value {
        let data = self.dir.parent().unwrap_or(&self.dir);
        let (lives, more) = recap::of_channel(data, handle, limit, now_ms());
        let people = self.people_on(handle);
        let lives: Vec<Value> = lives
            .into_iter()
            .map(|r| {
                let of = |[from, to]: [i64; 2]| {
                    let mut v: Vec<(i64, &String)> = people
                        .iter()
                        .map(|(id, s)| (time_in(s, from, to), id))
                        .filter(|x| x.0 > 0)
                        .collect();
                    v.sort_unstable_by(|a, b| b.cmp(a));
                    v
                };
                let on = of([r.from, r.to]);
                let peak = r.peak.map(of).unwrap_or_default();
                let drop = r.drop.map(of).unwrap_or_default();
                let mut v = json!(r);
                v["people"] = json!(
                    on.iter()
                        .map(|(ms, id)| {
                            let spans = clip(&people[*id], r.from, r.to);
                            let mut p = json!(r.during(&spans));
                            p["spans"] = json!(spans);
                            p["id"] = json!(id);
                            p["ms"] = json!(ms);
                            p
                        })
                        .collect::<Vec<_>>()
                );
                v["peakPeople"] = json!(peak.iter().map(|x| x.1).collect::<Vec<_>>());
                v["dropPeople"] = json!(drop.iter().map(|x| x.1).collect::<Vec<_>>());
                v
            })
            .collect();
        json!({"lives": lives, "more": more})
    }

    /// The people of a live as the cloud gets them: names and times, nothing else.
    fn people_out(book: &Book, s: &Summary) -> Vec<PersonOut> {
        let person = |key: &str, name: &str, ms: i64, spans: &[[i64; 2]]| PersonOut {
            key: key.into(),
            name: name.into(),
            seconds: (ms + 500) / 1000,
            spans: spans
                .iter()
                .take(MAX_SPANS)
                .filter_map(|[a, b]| {
                    Some(SpanOut {
                        from: utc(*a)?,
                        to: utc(*b)?,
                    })
                })
                .collect(),
        };
        let known = s.people.iter().filter_map(|p| {
            let h = book.hosts.iter().find(|h| h.id == p.id)?;
            Some(person(&h.id, &h.name, p.ms, &p.spans))
        });
        let unknown =
            (s.unknown_ms > 0).then(|| person(UNKNOWN, "", s.unknown_ms, &s.unknown_spans));
        known.chain(unknown).collect()
    }

    /// Puts what changed since the last time into the outbox: lives going on, and older ones after
    /// someone or something was removed here, which takes it out of the cloud too.
    fn share(&self, outbox: &Outbox) -> Result<(), String> {
        let file = self.dir.join("sent.json");
        let before: BTreeMap<String, Sent> = fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut sent = before.clone();
        let put = |live: &str, w: &Sent, started_at: Option<String>, people: Vec<PersonOut>| {
            let entry = Entry::Hosts {
                handle: w.handle.clone(),
                live: w.key.clone(),
                started_at,
                people,
            };
            outbox.put_latest(&entry, live).map_err(|e| e.to_string())
        };
        let book = lock(&self.book).clone();
        let mut gone: Vec<String> = before.keys().cloned().collect();
        let mut failed = None;
        for path in self.live_files() {
            let Some(name) = path.file_stem().and_then(|n| n.to_str()) else {
                continue;
            };
            gone.retain(|g| g != name);
            let Some(w) = self.worked(&path) else {
                continue;
            };
            if !cloud::sendable(&w.head.handle, &w.head.key) {
                continue;
            }
            let people = Self::people_out(&book, &w.summary);
            let text = serde_json::to_vec(&people).map_err(|e| e.to_string())?;
            let now = Sent {
                handle: w.head.handle.clone(),
                key: w.head.key.clone(),
                digest: uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, &text).to_string(),
            };
            let old = before.get(name);
            if old == Some(&now) || (old.is_none() && people.is_empty()) {
                continue;
            }
            let started = w.head.started_at.clone().or_else(|| utc(w.summary.start));
            match put(name, &now, started, people) {
                Ok(_) => drop(sent.insert(name.to_string(), now)),
                Err(e) => failed = Some(e),
            }
        }
        for name in gone {
            match put(&name, &before[&name], None, Vec::new()) {
                Ok(_) => drop(sent.remove(&name)),
                Err(e) => failed = Some(e),
            }
        }
        if sent != before {
            let bytes = serde_json::to_vec(&sent).map_err(|e| e.to_string())?;
            replace(&file, &bytes).map_err(|e| e.to_string())?;
        }
        failed.map_or(Ok(()), Err)
    }

    /// Looks at a live's kept snapshots again with the hosts as they are now. Blocking.
    fn recheck(&self, path: &Path) -> Result<(), String> {
        let (head, lines) = {
            let _held = lock(&self.files);
            Self::read_live(path).ok_or("อ่านไลฟ์นี้ไม่ได้")?
        };
        let book = lock(&self.book).of(&head.handle);
        lock(&self.recheck).total = lines.len();
        let mut fresh = HashMap::new();
        for l in &lines {
            if let Some(bytes) = l.file.as_ref().and_then(|f| fs::read(f).ok()) {
                fresh.insert(l.frame.t, self.look(&book, &bytes, l.area, l.frame.t)?);
            }
            lock(&self.recheck).done += 1;
        }
        // Snapshots may have come in, or hosts changed, meanwhile.
        let _held = lock(&self.files);
        let version = book.version_of(&head.handle);
        if lock(&self.book).version_of(&head.handle) != version {
            return Err("รายชื่อเปลี่ยนระหว่างตรวจ กดตรวจใหม่อีกครั้ง".into());
        }
        let (mut head, mut lines) = Self::read_live(path).ok_or("อ่านไลฟ์นี้ไม่ได้")?;
        head.version = version;
        for l in &mut lines {
            if let Some(f) = fresh.remove(&l.frame.t) {
                l.frame = f;
            }
        }
        Self::write_live(path, &head, &lines)?;
        lock(&self.worked).remove(path);
        Ok(())
    }
}

fn utc(ms: i64) -> Option<String> {
    let t = chrono::DateTime::from_timestamp_millis(ms)?;
    Some(t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// When today, the last 7 days (with today) and this month began here, ms since 1970.
struct Periods {
    today: i64,
    week: i64,
    month: i64,
}

impl Periods {
    fn now() -> Self {
        use chrono::{Datelike, Local, NaiveDate, NaiveTime};
        let d = Local::now().date_naive();
        let ms = |d: NaiveDate| {
            d.and_time(NaiveTime::MIN)
                .and_local_timezone(Local)
                .earliest()
                .map_or(i64::MAX, |t| t.timestamp_millis())
        };
        Self {
            today: ms(d),
            week: ms(d - chrono::Days::new(6)),
            month: ms(d.with_day(1).unwrap_or(d)),
        }
    }
}

/// How much of `spans` (that don't overlap) lies between two moments.
/// The parts of `spans` between `from` and `to`.
fn clip(spans: &[[i64; 2]], from: i64, to: i64) -> Vec<[i64; 2]> {
    spans
        .iter()
        .map(|[a, b]| [*a.max(&from), *b.min(&to)])
        .filter(|[a, b]| b > a)
        .collect()
}

fn time_in(spans: &[[i64; 2]], from: i64, to: i64) -> i64 {
    spans
        .iter()
        .map(|[a, b]| (b.min(&to) - a.max(&from)).max(0))
        .sum()
}

/// Channel, person (their id), when they were on camera.
type Time<'a> = (&'a str, &'a str, &'a [[i64; 2]]);
/// By channel (lower case) and person.
type Spans = BTreeMap<(String, String), Vec<[i64; 2]>>;

fn times_of(w: &Worked) -> impl Iterator<Item = Time<'_>> {
    let people = w.summary.people.iter();
    people.map(|p| (w.head.handle.as_str(), p.id.as_str(), p.spans.as_slice()))
}

/// What ended after `from`. Time that two computers saw, or two lives share, counts once.
fn by_person<'a>(times: impl Iterator<Item = Time<'a>>, from: i64) -> Spans {
    let mut all = Spans::new();
    for (handle, host, spans) in times {
        let late = spans.iter().filter(|s| s[1] > from).copied();
        let mut late = late.peekable();
        if late.peek().is_some() {
            let key = (handle.to_ascii_lowercase(), host.to_string());
            all.entry(key).or_default().extend(late);
        }
    }
    for s in all.values_mut() {
        *s = joined(std::mem::take(s));
    }
    all
}

/// Each person's pieces from `from` on, for the page.
fn since(all: &Spans, from: i64) -> Vec<Value> {
    all.iter()
        .filter_map(|((handle, host), spans)| {
            let late = spans.iter().filter(|s| s[1] > from);
            let late: Vec<[i64; 2]> = late.map(|[a, b]| [*a.max(&from), *b]).collect();
            (!late.is_empty()).then(|| json!({"handle": handle, "host": host, "spans": late}))
        })
        .collect()
}

/// In order, with pieces that touch or overlap made one.
fn joined(mut spans: Vec<[i64; 2]>) -> Vec<[i64; 2]> {
    spans.sort_unstable();
    let mut out: Vec<[i64; 2]> = Vec::new();
    for [a, b] in spans {
        match out.last_mut() {
            Some(last) if a <= last[1] => last[1] = last[1].max(b),
            _ => out.push([a, b]),
        }
    }
    out
}

/// Each person's time per channel in each period, most this month first.
fn hours(spans: &Spans, p: &Periods) -> Vec<Value> {
    let mut out: Vec<(i64, Value)> = spans
        .iter()
        .map(|((handle, host), s)| {
            let [today, week, month] =
                [p.today, p.week, p.month].map(|from| time_in(s, from, i64::MAX));
            let row = json!({
                "handle": handle, "host": host, "today": today, "week": week, "month": month,
            });
            (month.max(week), row)
        })
        .collect();
    out.sort_by_key(|o| -o.0);
    out.into_iter().map(|o| o.1).collect()
}

/// Keeps the cloud's names and times the same as here.
pub async fn share_loop(shell: Arc<Shell>) {
    loop {
        tokio::time::sleep(SHARE_EVERY).await;
        if shell.quitting.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let s = Arc::clone(&shell);
        let done =
            tauri::async_runtime::spawn_blocking(move || s.hosts.share(&Outbox::new(&s.data_dir)))
                .await;
        if let Ok(Err(e)) = done {
            phang_log::log!("hosts: share: {e}");
        }
    }
}

/// Looks at one hub window's live every [`EVERY`] while it is on and the seller wants it; ends
/// when the window is closed or replaced.
pub async fn watch(
    shell: Arc<Shell>,
    window: WebviewWindow,
    label: String,
    handle: String,
    sid: String,
) {
    let mut steady = Steady::default();
    let mut of: Option<String> = None;
    let mut rest = EVERY;
    // Since when the live has given no picture (only while it is on air and watched).
    let mut blind: Option<Instant> = None;
    loop {
        tokio::time::sleep(rest).await;
        rest = EVERY;
        if shell.quitting.load(std::sync::atomic::Ordering::SeqCst)
            || !lock(&shell.hubs).values().any(|e| e.label == label)
        {
            return;
        }
        let here = || {
            crate::hub::on_channel(&window, &handle)
                && lock(&shell.onair).on_air(&sid, Instant::now())
        };
        if !shell.hosts.on_for(&handle) || !here() {
            steady.clear();
            blind = None;
            continue;
        }
        let grab = match phang_native::eval_json(window.as_ref(), scripts::FACE_FRAME_JS).await {
            Ok(v) => serde_json::from_value::<Option<Grab>>(v).ok().flatten(),
            Err(e) if e == "webview closed" => return,
            Err(_) => continue,
        };
        // Another video than before, or the page moved meanwhile: not this channel's live.
        if let Some(g) = &grab {
            lock(&shell.onair).video(&sid, Some(&g.video), Instant::now());
        }
        if !here() {
            steady.clear();
            blind = None;
            continue;
        }
        if grab.is_none() {
            // Stopped while the screen was off, say: start it again (muted, as the page keeps it).
            if let Ok(v) = phang_native::eval_json(window.as_ref(), scripts::RESUME_VIDEO_JS).await
                && v == "started"
            {
                phang_log::log!("hosts {label}: the live video had stopped, started it again");
            }
        }
        let live = lock(&shell.onair).live(&sid);
        if of.as_ref() != Some(&live.key) {
            steady.clear();
            of = Some(live.key.clone());
        }
        let started = Instant::now();
        let looker = Arc::clone(&shell);
        let channel = handle.clone();
        let looked = tauri::async_runtime::spawn_blocking(move || {
            let jpeg = match &grab {
                Some(g) => Some(
                    base64::engine::general_purpose::STANDARD
                        .decode(&g.jpeg)
                        .map_err(|e| e.to_string())?,
                ),
                None => None,
            };
            looker.hosts.look_now(&channel, jpeg.as_deref())
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        rest = EVERY.max(started.elapsed() * REST);
        let seen = matches!(&looked, Ok((f, _)) if !f.black);
        if seen {
            shell.hosts.set_why(&handle, None);
        } else {
            let why = phang_native::eval_json(window.as_ref(), scripts::VIDEO_WHY_JS)
                .await
                .ok()
                .and_then(|v| v.as_str().map(str::to_string));
            // From another site without its permission: load it once more asking for it.
            if why
                .as_deref()
                .is_some_and(|w| w.starts_with("locked") && w.contains(" url "))
                && let Ok(v) =
                    phang_native::eval_json(window.as_ref(), scripts::VIDEO_CORS_JS).await
                && v == "tried"
            {
                phang_log::log!(
                    "hosts {label}: the live video could not be read, loading it with CORS"
                );
            }
            shell.hosts.set_why(&handle, why);
        }
        if seen {
            blind = None;
        } else if blind.get_or_insert_with(Instant::now).elapsed() >= STUCK {
            blind = None;
            crate::hub::reload_label(&shell, &label, STUCK_RELOAD_EVERY, "no live picture");
        }
        let done = looked.and_then(|(frame, version)| match steady.push(frame) {
            Some(f) if shell.hosts.on_for(&handle) => {
                shell.hosts.record(&handle, &live, f, version)
            }
            _ => Ok(()),
        });
        shell.hosts.note_error(&handle, done.err());
    }
}

/// Answers the page. Blocking work runs off the async threads.
pub async fn run(shell: Arc<Shell>, op: Op) -> Result<Value, String> {
    let ok = |()| json!({"ok": true});
    match &op {
        Op::SyncStart { consent } => return roster::start(&shell, *consent).await.map(ok),
        Op::SyncJoin { code, consent } => {
            return roster::join(&shell, code, *consent).await.map(ok);
        }
        Op::SyncStop { wipe } => return roster::stop(&shell, *wipe).await.map(ok),
        _ => {}
    }
    tauri::async_runtime::spawn_blocking(move || answer(&shell, op))
        .await
        .map_err(|e| e.to_string())?
}

/// A channel as the lists have it: no @, lower case.
fn channel(handle: &str) -> Result<String, String> {
    let handle = handle.trim_start_matches('@').to_ascii_lowercase();
    if ids::is_handle(&handle) {
        Ok(handle)
    } else {
        Err("ชื่อช่องไม่ถูกต้อง".into())
    }
}

fn answer(shell: &Arc<Shell>, op: Op) -> Result<Value, String> {
    let h = &shell.hosts;
    let ok = json!({"ok": true});
    match op {
        Op::State { all } => Ok(h.state(if all { 200 } else { 5 })),
        Op::Times { host, handle } => Ok(json!(h.times(&host, &channel(&handle)?))),
        Op::Channel { handle, on } => {
            let handle = channel(&handle)?;
            h.change(|b| {
                b.channels.retain(|c| *c != handle);
                if on {
                    b.channels.push(handle);
                }
                Ok(ok)
            })
        }
        Op::AddHost {
            name,
            consent,
            handle,
        } => {
            let handle = channel(&handle)?;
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
                if b.hosts.iter().any(|x| x.name == name && x.is_on(&handle)) {
                    return Err("ช่องนี้มีชื่อนี้อยู่แล้ว".into());
                }
                b.hosts.push(Host {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    name,
                    consent_at: chrono::Local::now().to_rfc3339(),
                    photos: Vec::new(),
                    channels: Some(vec![handle]),
                    edited: now_ms(),
                    gone_photos: Vec::new(),
                });
                Ok(ok)
            })
        }
        Op::HostChannel { host, handle, on } => {
            let handle = channel(&handle)?;
            h.change(|b| {
                let x = b
                    .hosts
                    .iter_mut()
                    .find(|x| x.id == host)
                    .ok_or("ไม่มีคนนี้ในรายชื่อแล้ว")?;
                let list = x.channels.get_or_insert_default();
                list.retain(|c| *c != handle);
                if on {
                    list.push(handle.clone());
                }
                x.edited = now_ms();
                b.changed(&[handle]);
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
                        let gone = x.photos.remove(i);
                        x.gone_photos.push(gone.id.clone());
                        let channels = x.channels.clone().unwrap_or_default();
                        b.changed(&channels);
                        return Ok(gone);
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
        Op::Recaps { handle, all } => Ok(h.recaps(&channel(&handle)?, if all { 500 } else { 5 })),
        Op::RemoveRecap { live } => {
            if !is_id(&live) {
                return Err("ไม่มีสรุปนี้แล้ว".into());
            }
            recap::remove(&shell.data_dir, &live).map(|()| ok)
        }
        Op::RecapShot { handle, from, to } => {
            let handle = channel(&handle)?;
            let jpeg = crate::capture::nearest(&shell.data_dir, &handle, from, to)
                .and_then(|p| fs::read(p).ok());
            Ok(json!(jpeg.map(|b| {
                base64::engine::general_purpose::STANDARD.encode(b)
            })))
        }
        Op::SyncStart { .. } | Op::SyncJoin { .. } | Op::SyncStop { .. } => Ok(ok),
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
        assert!(!h.on_for("shop"));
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
    fn looks_that_show_the_same_share_a_line() {
        let (dir, h) = scratch("looks");
        h.change(|b| {
            for id in ["a", "b"] {
                b.hosts.push(Host {
                    id: id.into(),
                    name: id.into(),
                    consent_at: String::new(),
                    photos: vec![],
                    channels: Some(vec!["shop".into()]),
                    ..Host::default()
                });
            }
            Ok(())
        })
        .unwrap();
        let live = LiveRef {
            key: "x-1:2".into(),
            started_at: None,
        };
        let t0 = now_ms() - 60_000;
        let put = |i: i64, who: &[&str]| {
            h.record("shop", &live, line(t0 + i * 3000, who).frame, 7)
                .unwrap();
        };
        let path = h.dir.join("lives/x-1_2.jsonl");
        let frames = || -> Vec<Frame> {
            let l = Hosts::read_live(&path).unwrap().1;
            l.into_iter().map(|l| l.frame).collect()
        };
        (0..10).for_each(|i| put(i, &["a"]));
        put(10, &["a", "b"]);
        put(11, &["a", "b"]);
        let got: Vec<_> = frames()
            .iter()
            .map(|f| (f.t - t0, f.last() - t0, f.count()))
            .collect();
        assert_eq!(got, [(0, 27_000, 10), (30_000, 33_000, 2)]);
        // The file written by something else in between, then a crash in the middle of a line.
        h.remove_host("b").unwrap();
        put(12, &["a"]);
        put(13, &["a"]);
        assert_eq!(frames().len(), 3);
        assert!(frames().iter().all(|f| f.hosts == ["a"]));
        let text = fs::read_to_string(&path).unwrap() + "{\"t\":2,\"fac";
        fs::write(&path, text).unwrap();
        put(14, &["a"]);
        put(15, &["a", "b"]);
        assert_eq!(frames().len(), 5);
        assert_eq!(frames()[4].hosts, ["a"], "b was removed");
        put(16, &["a", "b"]);
        assert_eq!((frames().len(), frames()[4].count()), (5, 2));
        let s = h.state(5);
        assert_eq!(s["lives"][0]["summary"]["people"][0]["ms"], 51_000);
        assert_eq!(s["lives"][0]["now"]["hosts"][0], "a");
        assert_eq!(s["lives"][0]["now"]["t"], t0 + 48_000);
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
                    channels: Some(vec!["shop".into()]),
                    ..Host::default()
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
            started_at: None,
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
            started_at: None,
        };
        Hosts::write_live(&path, &head, &[line(1, &["a"])]).unwrap();
        let text = fs::read_to_string(&path).unwrap() + "{\"t\":2,\"fac";
        fs::write(&path, text).unwrap();
        assert_eq!(Hosts::read_live(&path).unwrap().1.len(), 1);
        assert_eq!(h.state(5)["lives"][0]["summary"]["people"][0]["id"], "a");
        let _ = fs::remove_dir_all(dir);
    }

    fn host(id: &str, channels: Option<&[&str]>) -> Host {
        Host {
            id: id.into(),
            name: format!("ชื่อ {id}"),
            consent_at: String::new(),
            photos: vec![],
            channels: channels.map(|c| c.iter().map(|s| s.to_string()).collect()),
            ..Host::default()
        }
    }

    fn live(h: &Hosts, handle: &str, key: &str, lines: &[Line]) -> PathBuf {
        fs::create_dir_all(h.dir.join("lives")).unwrap();
        let path = h
            .dir
            .join("lives")
            .join(format!("{}.jsonl", live_name(key)));
        let head = Head {
            handle: handle.into(),
            key: key.into(),
            version: 0,
            started_at: None,
        };
        Hosts::write_live(&path, &head, lines).unwrap();
        path
    }

    #[test]
    fn each_channel_has_its_own_list() {
        let (dir, h) = scratch("lists");
        h.change(|b| {
            b.hosts = vec![
                host("a", Some(&["artee"])),
                host("b", Some(&["koko"])),
                host("c", Some(&["artee", "koko"])),
            ];
            b.changed(&["artee".into()]);
            Ok(())
        })
        .unwrap();
        let ids = |c: &str| -> Vec<String> {
            let of = lock(&h.book).of(c);
            of.hosts.into_iter().map(|h| h.id).collect()
        };
        assert_eq!(ids("Artee"), ["a", "c"]);
        assert_eq!(ids("koko"), ["b", "c"]);
        assert!(ids("other").is_empty());
        // A change of one list leaves the other channel's lives alone.
        live(&h, "artee", "l1", &[line(1, &["a"])]);
        live(&h, "koko", "l2", &[line(2, &["b"])]);
        let s = h.state(5);
        let stale = |handle: &str| {
            let all = s["lives"].as_array().unwrap();
            all.iter().find(|l| l["handle"] == handle).unwrap()["stale"].clone()
        };
        assert_eq!((stale("artee"), stale("koko")), (json!(true), json!(false)));
        // Not written down for a channel whose list they are not on.
        let on = LiveRef {
            key: "l3".into(),
            started_at: None,
        };
        h.record("koko", &on, line(now_ms(), &["a", "c"]).frame, 0)
            .unwrap();
        let (_, lines) = Hosts::read_live(&h.dir.join("lives/l3.jsonl")).unwrap();
        assert_eq!(lines[0].frame.hosts, ["c"]);
        assert_eq!(lines[0].frame.unknown, 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn people_from_before_go_to_the_channel_they_were_seen_on() {
        let (dir, h) = scratch("before");
        h.change(|b| {
            b.channels = vec!["koko".into(), "artee".into()];
            b.hosts = vec![host("a", None), host("never-seen", None)];
            b.version = 4;
            Ok(())
        })
        .unwrap();
        live(&h, "Artee", "l1", &[line(1, &["a"]), line(60_000, &["a"])]);
        live(&h, "koko", "l2", &[line(2, &[])]);
        let book = |dir: &Path| lock(&Hosts::open(dir, PathBuf::new()).book).clone();
        for x in book(&dir).hosts {
            assert_eq!(x.channels.unwrap(), ["artee"]);
        }
        assert_eq!(book(&dir).version_of("artee"), 4);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn hours_count_from_midnight_and_once() {
        assert_eq!(time_in(&[[0, 20], [30, 40]], 8, i64::MAX), 22);
        assert_eq!(time_in(&[[0, 20], [30, 40]], 8, 35), 17);
        assert_eq!(time_in(&[[0, 10]], 50, 60), 0);
        let (dir, h) = scratch("hours");
        let path = live(&h, "Shop", "l1", &[line(0, &["a"]), line(60_000, &["a"])]);
        let w = h.worked(&path).unwrap();
        let p = Periods {
            today: 60_000,
            week: 30_000,
            month: 0,
        };
        let spans = by_person(times_of(&w), p.week.min(p.month));
        let got = hours(&spans, &p);
        let want = json!([{"handle": "shop", "host": "a", "today": 60_000, "week": 90_000, "month": 120_000}]);
        assert_eq!(json!(got), want);
        let n = Periods::now();
        assert!(n.week < n.today && n.month <= n.today && n.today <= now_ms());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn times_cover_every_live_of_the_channel() {
        assert_eq!(
            joined(vec![[30, 40], [0, 10], [5, 20], [20, 22]]),
            [[0, 22], [30, 40]]
        );
        let (dir, h) = scratch("times");
        let m = 60_000;
        live(&h, "Shop", "l1", &[line(0, &["a"]), line(m, &["a", "b"])]);
        live(&h, "shop", "l2", &[line(90 * m, &["a"])]);
        live(&h, "other", "l3", &[line(200 * m, &["a"])]);
        let got = h.times("a", "shop");
        assert_eq!(got.len(), 2);
        assert_eq!((got[0][0], got[1][0]), (0, 90 * m));
        assert!(h.times("nobody", "shop").is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_cloud_gets_names_and_times_and_follows_removals() {
        let (dir, h) = scratch("share");
        h.change(|b| {
            b.hosts = vec![host("a", Some(&["shop"])), host("b", Some(&["shop"]))];
            Ok(())
        })
        .unwrap();
        let outbox = Outbox::new(&dir);
        let sent = || -> Vec<(String, String, Vec<PersonOut>)> {
            let all = outbox.list();
            all.iter()
                .map(|p| {
                    let text = fs::read(p).unwrap();
                    outbox.done(p, None);
                    match serde_json::from_slice(&text).unwrap() {
                        Entry::Hosts {
                            live,
                            started_at,
                            people,
                            ..
                        } => (live, started_at.unwrap_or_default(), people),
                        e => panic!("{e:?}"),
                    }
                })
                .collect()
        };
        let mut lines = vec![line(0, &["a", "b"]), line(60_000, &["a", "b"])];
        lines[1].frame.unknown = 1;
        let path = live(&h, "shop", "x-1:2", &lines);
        h.share(&outbox).unwrap();
        let got = sent();
        assert_eq!(got.len(), 1);
        let (key, started, people) = &got[0];
        assert_eq!(
            (key.as_str(), started.as_str()),
            ("x-1:2", "1970-01-01T00:00:00Z")
        );
        let brief: Vec<_> = people.iter().map(|p| (p.key.as_str(), p.seconds)).collect();
        assert_eq!(brief, [("a", 120), ("b", 120), ("unknown", 60)]);
        assert_eq!(people[0].name, "ชื่อ a");
        assert_eq!(people[0].spans[0].to, "1970-01-01T00:02:00Z");
        // Nothing new: nothing sent, also after a restart.
        h.share(&outbox).unwrap();
        Hosts::open(&dir, PathBuf::new()).share(&outbox).unwrap();
        assert!(sent().is_empty());
        // Offline, only the latest of a live waits.
        lines.push(line(90_000, &["a"]));
        live(&h, "shop", "x-1:2", &lines);
        h.share(&outbox).unwrap();
        h.remove_host("b").unwrap();
        h.share(&outbox).unwrap();
        let got = sent();
        assert_eq!(got.len(), 1);
        assert!(got[0].2.iter().all(|p| p.key != "b"));
        fs::remove_file(path).unwrap();
        h.share(&outbox).unwrap();
        assert_eq!(sent()[0].2, []);
        h.share(&outbox).unwrap();
        assert!(sent().is_empty());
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
