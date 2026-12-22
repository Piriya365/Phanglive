//! A followed live's sound, as text: its TikTok page says where the audio-only stream is (the
//! live helper's page for that channel when it is open, so no second page plays it), the
//! app reads that stream (sound only, about 15 MB per 10 minutes), cuts it into 15-second files
//! and has this computer turn each into text ([`phang_native::speech`]). Each file is deleted once
//! it is text. Nothing is sent anywhere.
//!
//! With "later" on (a slow computer), the files are only kept during the live, named
//! `<live file>~<from ms>~<to ms>.aac`, and [`catch_up`] turns them into text once no live is
//! followed.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde_json::json;
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, WebviewUrl, WebviewWindowBuilder};

use super::flv::{Chunker, Flv};
use super::{Live, append, now_ms};
use crate::app::{Shell, lock};
use crate::{ids, scripts};
use phang_native::speech;

/// The language the hosts speak.
const LOCALE: &str = "th-TH";
/// Waiting for the seller to answer the permission question (in the background).
const ASK_WAIT: Duration = Duration::from_secs(3600);
/// 15 s of sound takes a few seconds; this is plenty.
const TEXT_WAIT: Duration = Duration::from_secs(90);
/// Nothing from the stream for this long: it is gone.
const SILENT: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_secs(15);
/// No sound-only stream found: look again after this long (longer after each try).
const NO_STREAM_WAIT: Duration = Duration::from_secs(60);
const MOST_WAIT: Duration = Duration::from_secs(300);
/// More pieces than this waiting for the recognizer, all lives together (two minutes of one
/// live): the rest is kept for after the live instead of piling up.
const MOST_WAITING: usize = 8;
/// Shorter pieces (the last bit of a stream) hold no words, and the recognizer may not read them.
const LEAST_MS: u32 = 1000;
/// Why sound can not become text here is asked again this often during a live.
const ASK_AGAIN: Duration = Duration::from_secs(120);
/// A live's sound does not wait longer than this to know whether it can become text.
const READY_SOON: Duration = Duration::from_secs(5);
/// After the seller refused speech recognition, sound already kept waits this long for them to
/// change their mind (ms): the question comes again after every update, and a wrong click must
/// not cost a live.
const REFUSED_KEEP: i64 = 7 * 24 * 3_600_000;
/// The file beside that sound with when the refusal was first seen (ms).
const REFUSED: &str = "refused";
/// Most sound kept for later, all lives together (bytes).
const MOST_KEPT: u64 = 1_500_000_000;

/// One file at a time goes to the recognizer, whatever live it is from.
static SPEECH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// A followed live is on: sound kept for later waits.
pub static LIVE_NOW: AtomicBool = AtomicBool::new(false);
/// [`catch_up`] is running.
static CATCHING_UP: AtomicBool = AtomicBool::new(false);
/// The permission question is out.
static ASKING: AtomicBool = AtomicBool::new(false);
/// Pieces on their way to becoming text now.
static WAITING: AtomicUsize = AtomicUsize::new(0);
/// The kept sound reached [`MOST_KEPT`] (said in the log once).
static SAID_FULL: AtomicBool = AtomicBool::new(false);
const LATER_EXT: &str = "aac";
/// The recognizer is let go after this long with nothing to do (its next start takes seconds).
pub const IDLE: Duration = Duration::from_secs(120);

/// How the recognizer has done since the app was opened, whatever live it was for.
static RECORD: Mutex<Record> = Mutex::new(Record::NEW);

struct Record {
    /// The last file became text.
    worked: bool,
    /// Files that failed in a row since one worked.
    failed: u32,
    /// The last of them.
    last: String,
    /// No file is given to it before this (ms since 1970); sound is kept meanwhile.
    rest_until: i64,
    /// Why, for the seller.
    why: String,
}

impl Record {
    const NEW: Record = Record {
        worked: false,
        failed: 0,
        last: String::new(),
        rest_until: 0,
        why: String::new(),
    };

    fn worked(&mut self) {
        *self = Record {
            worked: true,
            ..Record::NEW
        };
    }

    /// `file` failed. One failure: the next file is tried right away (with a fresh recognizer).
    /// More files in a row: it rests 10 minutes, then 20, 40, and 60 from then on. Returns
    /// whether the file is to blame: the one before it went well, or it failed the last time
    /// too, with no other in between.
    fn failed(&mut self, file: &str, why: &str, now: i64) -> bool {
        let again = self.last == file;
        let blame = self.worked || again;
        self.worked = false;
        if !again {
            self.failed += 1;
            self.last = file.to_string();
            if self.failed >= 2 {
                self.rest((10 << (self.failed - 2).min(3)).min(60), why, now);
            }
        }
        blame
    }

    fn rest(&mut self, minutes: i64, why: &str, now: i64) {
        self.rest_until = now + minutes * 60_000;
        self.why = why.to_string();
    }

    fn resting(&self, now: i64) -> bool {
        now < self.rest_until
    }
}

fn resting() -> bool {
    lock(&RECORD).resting(now_ms())
}

/// Why sound does not become text now, if so: it is kept, and tried again later.
pub fn problem() -> Option<String> {
    let r = lock(&RECORD);
    r.resting(now_ms()).then(|| r.why.clone())
}

/// From the live page's own data: the room, and its audio-only stream (else the smallest).
const STREAM_JS: &str = r#"(()=>{try{const el=document.getElementById('SIGI_STATE');if(!el)return null;const s=JSON.parse(el.textContent||'null');const info=s&&s.LiveRoom&&s.LiveRoom.liveRoomUserInfo;if(!info)return null;const r=info.liveRoom||{};const room=String((info.user&&info.user.roomId)||r.roomId||'');const sd=r.streamData&&r.streamData.pull_data&&r.streamData.pull_data.stream_data;if(!sd)return {room,url:'',q:''};const d=(JSON.parse(sd)||{}).data||{};for(const q of ['ao','ld','sd','hd','origin']){const u=d[q]&&d[q].main&&d[q].main.flv;if(u)return {room,url:String(u),q};}return {room,url:'',q:''};}catch(e){return null;}})()"#;

/// What the live page holds when no stream address is found (for the log; no addresses).
const WHY_JS: &str = r#"(()=>{try{const el=document.getElementById('SIGI_STATE');let lr=false,sd=false,qs='',st=null;if(el){const s=JSON.parse(el.textContent||'null');const info=s&&s.LiveRoom&&s.LiveRoom.liveRoomUserInfo;lr=!!info;const r=(info&&info.liveRoom)||{};st=typeof r.status==='number'?r.status:null;const raw=r.streamData&&r.streamData.pull_data&&r.streamData.pull_data.stream_data;sd=!!raw;if(raw){try{qs=Object.keys((JSON.parse(raw)||{}).data||{}).join(' ');}catch(e){qs='unreadable';}}}return 'path '+location.pathname+', SIGI '+!!el+', LiveRoom '+lr+', status '+st+', stream_data '+sd+(qs?' ('+qs+')':'')+', ready '+document.readyState;}catch(e){return 'error '+e;}})()"#;

#[derive(Debug, Default, Deserialize)]
struct Stream {
    #[serde(default)]
    room: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    q: String,
}

/// The live helper's own page on this channel, if one is open there: read where its sound is,
/// without opening the live a second time.
async fn stream_from_helper(shell: &Shell, handle: &str) -> Option<Stream> {
    let h = handle.trim_start_matches('@');
    // Copied out first: asking a window its address waits on the main thread, which may be
    // waiting for this lock (a hub window being closed).
    let entries: Vec<(tauri::WebviewWindow, String)> = crate::app::lock(&shell.hubs)
        .values()
        .filter(|e| e.handle.trim_start_matches('@').eq_ignore_ascii_case(h))
        .map(|e| (e.window.clone(), e.handle.clone()))
        .collect();
    let windows = entries
        .into_iter()
        .filter(|(w, handle)| crate::hub::on_channel(w, handle))
        .map(|(w, _)| w);
    for w in windows {
        if let Ok(v) = phang_native::eval_json(w.as_ref(), STREAM_JS).await
            && let Ok(Some(s)) = serde_json::from_value::<Option<Stream>>(v)
            && !s.url.is_empty()
        {
            return Some(s);
        }
    }
    None
}

/// Opens the channel's live page in a throwaway window (no login) for its stream address; it is
/// closed again as soon as the address is read.
async fn stream_from_page(app: &AppHandle, shell: &Shell, handle: &str) -> Option<Stream> {
    let url = ids::live_url(handle.trim_start_matches('@'))?;
    let n = shell.next_label.fetch_add(1, Ordering::SeqCst);
    let w = WebviewWindowBuilder::new(app, format!("sales-page-{n}"), WebviewUrl::External(url))
        .title("ผังไลฟ์")
        .inner_size(900.0, 700.0)
        .visible(false)
        .focused(false)
        .skip_taskbar(true)
        .incognito(true)
        .initialization_script(scripts::MUTE_JS)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()
        .ok()?;
    let mut found = None;
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if let Ok(v) = phang_native::eval_json(w.as_ref(), STREAM_JS).await
            && let Ok(Some(s)) = serde_json::from_value::<Option<Stream>>(v)
            && !s.url.is_empty()
        {
            found = Some(s);
            break;
        }
    }
    if found.is_none() {
        let why = phang_native::eval_json(w.as_ref(), WHY_JS)
            .await
            .map(|v| v.as_str().unwrap_or("").to_string())
            .unwrap_or_else(|e| e);
        phang_log::log!(
            "sales: @{} live page gave no stream: {why}",
            handle.trim_start_matches('@')
        );
    }
    let _ = w.destroy();
    found
}

fn client() -> reqwest::Client {
    let _ = crate::cloud::http(); // installs the TLS provider
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_default()
}

/// Follows one live's sound until `stop`, writing `said` lines to `file`.
pub async fn follow(
    app: AppHandle,
    shell: Arc<Shell>,
    live: Live,
    file: PathBuf,
    stop: Arc<AtomicBool>,
) {
    let off = |why: &str| {
        phang_log::log!("sales: @{} no text for this live: {why}", live.handle);
        append(
            &file,
            &json!({"k": "speech", "at": now_ms(), "ok": false, "why": why}),
        );
    };
    // No sound is fetched where it cannot become text.
    if !speech::SUPPORTED {
        off("ถอดเสียงในเครื่องทำได้เฉพาะบน Mac");
        return;
    }
    // Whether it was asked if this live's sound can become text, and the answer was no.
    let mut asked = false;
    let mut is_off = false;
    let mut fails = 0u32;
    while !stop.load(Ordering::SeqCst) && !shell.quitting.load(Ordering::SeqCst) {
        if !asked || is_off || speech::access() == speech::Access::Denied {
            asked = true;
            if let Some(why) = cannot().await {
                if !is_off {
                    is_off = true;
                    off(&why);
                }
                // The seller may put it right during the live.
                wait_or_stop(&stop, ASK_AGAIN).await;
                continue;
            }
            if is_off {
                is_off = false;
                phang_log::log!("sales: @{} its sound can become text now", live.handle);
                append(&file, &json!({"k": "speech", "at": now_ms(), "ok": true}));
            }
        }
        // Sound only (about 20 KB/s, nothing to draw). Partner Center's own stream is the whole
        // live, picture too, so it is not used: without the page's address, try again later.
        // The live page is opened only while the helper does not say the channel is off air.
        let (page, from) = match stream_from_helper(&shell, &live.handle).await {
            Some(s) => (Some(s), "helper page"),
            None if super::channel_on_air(&shell, &live.handle) != Some(false) => (
                stream_from_page(&app, &shell, &live.handle).await,
                "live page",
            ),
            None => (None, "helper page"),
        };
        let Some(s) = page else {
            phang_log::log!("sales: @{} no sound-only stream yet", live.handle);
            fails += 1;
            wait_or_stop(&stop, backoff(fails)).await;
            continue;
        };
        // Another room of the channel: its live started again; that sound is the new room's.
        if !s.room.is_empty() && s.room != live.room {
            phang_log::log!(
                "sales: @{} the {from} plays room {}, not {}: not this room's sound",
                live.handle,
                s.room,
                live.room
            );
            fails += 1;
            wait_or_stop(&stop, backoff(fails)).await;
            continue;
        }
        phang_log::log!(
            "sales: @{} sound from the {from} ({}, room {})",
            live.handle,
            s.q,
            if s.room.is_empty() {
                "not said"
            } else {
                "same as Partner Center"
            }
        );
        if s.q != "ao" {
            phang_log::log!(
                "sales: @{} the page has no sound-only stream; using its smallest",
                live.handle
            );
        }
        let mut got = false;
        match listen(&s.url, &shell.data_dir, &live, &file, &stop, &mut got).await {
            Ok(()) => phang_log::log!("sales: @{} stream ({from}) ended", live.handle),
            Err(e) => phang_log::log!("sales: @{} stream ({from}): {e}", live.handle),
        }
        fails = if got { 0 } else { fails + 1 };
        wait_or_stop(&stop, RETRY.max(backoff(fails))).await;
    }
}

const DENIED: &str =
    "ไม่ได้อนุญาตให้ถอดเสียง (เปิดได้ที่ ตั้งค่าระบบ › ความเป็นส่วนตัวและความปลอดภัย › การรู้จำเสียงพูด)";

async fn ready() -> speech::Ready {
    tauri::async_runtime::spawn_blocking(|| speech::ready(LOCALE))
        .await
        .unwrap_or_else(|e| speech::Ready::Later(e.to_string()))
}

/// Why sound can not become text here as things are, if so. Trouble that may pass is not a
/// reason: the sound is kept meanwhile.
async fn cannot() -> Option<String> {
    match speech::access() {
        speech::Access::Denied => Some(DENIED.into()),
        // Asked in the background; the sound kept until they answer becomes text after the live.
        speech::Access::NotAsked => {
            ask_once();
            None
        }
        speech::Access::Allowed => match tokio::time::timeout(READY_SOON, ready()).await {
            Ok(speech::Ready::Never(why)) => Some(why),
            // A new live is a new chance, whatever happened to the last files.
            Ok(speech::Ready::Yes) => {
                lock(&RECORD).rest_until = 0;
                None
            }
            _ => None,
        },
    }
}

/// Only into a live's file that is still there (its history may have been deleted meanwhile).
fn append_existing(file: &Path, line: &serde_json::Value) {
    if file.exists() {
        append(file, line);
    }
}

/// Longer waits after each try that found no sound: 1, 2, 4, then 5 minutes.
fn backoff(fails: u32) -> Duration {
    if fails == 0 {
        return Duration::ZERO;
    }
    (NO_STREAM_WAIT * 2u32.pow(fails.min(4) - 1)).min(MOST_WAIT)
}

/// Sleeps `d`, waking early when the live is no longer followed.
async fn wait_or_stop(stop: &AtomicBool, d: Duration) {
    let end = tokio::time::Instant::now() + d;
    while tokio::time::Instant::now() < end && !stop.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Asks the seller about speech recognition once (they answer when they want; the app does
/// not wait for it).
fn ask_once() {
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn_blocking(|| {
        let r = speech::authorize(ASK_WAIT);
        phang_log::log!("sales: speech recognition asked: {r:?}");
        ASKING.store(false, Ordering::SeqCst);
    });
}

/// Reads the stream until it ends or `stop`, handing over each piece. `got`: some sound came.
async fn listen(
    url: &str,
    data_dir: &Path,
    live: &Live,
    file: &Path,
    stop: &AtomicBool,
    got: &mut bool,
) -> Result<(), String> {
    let mut chunks = Chunker::default();
    let mut said_behind = false;
    let mut last = now_ms();
    let end = read(url, stop, |ts, frame| {
        *got = true;
        last = now_ms();
        if let Some((audio, ms)) = chunks.add(ts, frame) {
            hand_over(data_dir, live, file, (audio, ms, last), &mut said_behind);
        }
    })
    .await;
    // However it ended: what came since the last whole piece.
    if let Some((audio, ms)) = chunks.take() {
        hand_over(data_dir, live, file, (audio, ms, last), &mut said_behind);
    }
    end
}

/// Gives each audio frame of the stream (its time in ms, its bytes) to `sound`.
async fn read(
    url: &str,
    stop: &AtomicBool,
    mut sound: impl FnMut(u32, &[u8]),
) -> Result<(), String> {
    let mut res = client()
        .get(url)
        .send()
        .await
        .map_err(|e| format!("connect: {}", e.without_url()))?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }
    let mut flv = Flv::default();
    while !stop.load(Ordering::SeqCst) {
        let bytes = match tokio::time::timeout(SILENT, res.chunk()).await {
            Err(_) => return Err("no sound for 30 s".into()),
            Ok(Err(e)) => return Err(format!("read: {}", e.without_url())),
            Ok(Ok(None)) => break,
            Ok(Ok(Some(b))) => b,
        };
        for (ts, frame) in flv.push(&bytes)? {
            sound(ts, &frame);
        }
    }
    Ok(())
}

/// One piece of a live's sound (its bytes, length in ms, and when the last of it came): to
/// become text now, or kept for later. Does not wait for it.
fn hand_over(
    data_dir: &Path,
    live: &Live,
    file: &Path,
    (audio, ms, end): (Vec<u8>, u32, i64),
    said_behind: &mut bool,
) {
    if ms < LEAST_MS {
        return;
    }
    let dir = audio_dir(data_dir);
    match how(data_dir, WAITING.load(Ordering::SeqCst)) {
        How::Now => {
            let waiting = Waiting::one();
            let file = file.to_path_buf();
            tauri::async_runtime::spawn(async move {
                to_text(dir, audio, ms, end, file).await;
                drop(waiting);
            });
        }
        How::Later => keep_for_later(&dir, file, audio, ms, end),
        How::Behind => {
            if !*said_behind {
                *said_behind = true;
                phang_log::log!(
                    "sales: @{} turning sound into text falls behind: keeping it for after the live",
                    live.handle
                );
            }
            keep_for_later(&dir, file, audio, ms, end);
        }
    }
}

/// Counted in [`WAITING`] while it lives.
struct Waiting;

impl Waiting {
    fn one() -> Waiting {
        WAITING.fetch_add(1, Ordering::SeqCst);
        Waiting
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        WAITING.fetch_sub(1, Ordering::SeqCst);
    }
}

enum How {
    /// Turned into text now.
    Now,
    /// Kept for after the live: the seller asked so, has not allowed speech yet, or the
    /// recognizer rests after failures.
    Later,
    /// Kept for after the live: too many pieces wait already.
    Behind,
}

fn how(data_dir: &Path, waiting: usize) -> How {
    if super::Settings::load(data_dir).speech_later
        || speech::access() != speech::Access::Allowed
        || resting()
    {
        How::Later
    } else if waiting >= MOST_WAITING {
        How::Behind
    } else {
        How::Now
    }
}

fn audio_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(super::DIR).join("audio")
}

/// `<live file stem>~<from>~<to>.aac`
fn later_name(file: &Path, from: i64, to: i64) -> Option<String> {
    let stem = file.file_stem()?.to_str()?;
    Some(format!("{stem}~{from}~{to}.{LATER_EXT}"))
}

/// The live file stem and times of a file kept for later.
fn parse_later(name: &str) -> Option<(String, i64, i64)> {
    let base = name.strip_suffix(&format!(".{LATER_EXT}"))?;
    let mut it = base.rsplitn(3, '~');
    // `<to>` or `<to>.<failed tries>`.
    let to = it.next()?;
    let (to, tries) = to.split_once('.').unwrap_or((to, "0"));
    let _: u32 = tries.parse().ok()?;
    let to = to.parse().ok()?;
    let from = it.next()?.parse().ok()?;
    let stem = it.next()?.to_string();
    (!stem.is_empty()).then_some((stem, from, to))
}

fn keep_for_later(dir: &Path, file: &Path, audio: Vec<u8>, ms: u32, end: i64) {
    let Some(name) = later_name(file, end - i64::from(ms), end) else {
        return;
    };
    // About 16 hours of sound: past that, newer pieces are not kept (the disk is not filled).
    let used: u64 = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum();
    if used + audio.len() as u64 > MOST_KEPT {
        if !SAID_FULL.swap(true, Ordering::SeqCst) {
            phang_log::log!("sales: sound kept for later is full; newer pieces are not kept");
        }
        return;
    }
    SAID_FULL.store(false, Ordering::SeqCst);
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(name), audio);
}

/// Files kept for later, oldest first (failed ones last): (path, live file stem, from, to).
fn kept(data_dir: &Path) -> Vec<(PathBuf, String, i64, i64)> {
    let mut v: Vec<_> = std::fs::read_dir(audio_dir(data_dir))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let (stem, from, to) = parse_later(&e.file_name().to_string_lossy())?;
            Some((e.path(), stem, from, to))
        })
        .collect();
    // Pieces that failed before go last.
    v.sort_by_key(|k| (blamed(&k.0).is_some(), k.2));
    v
}

/// How often a piece that failed was to blame (from its name); `None`: it never failed.
fn blamed(path: &Path) -> Option<u32> {
    let name = path.file_stem()?.to_str()?;
    name.rsplit('~').next()?.split_once('.')?.1.parse().ok()
}

/// Whether to try a piece now: one that was to blame twice waits an hour for its last try.
fn due(path: &Path) -> bool {
    blamed(path).is_none_or(|n| n + 1 < MOST_BLAMED)
        || std::fs::metadata(path)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e >= LAST_TRY_AFTER))
}

/// Minutes of sound of this live (its file stem) still waiting to become text.
pub fn waiting_minutes(data_dir: &Path, stem: &str) -> f64 {
    kept(data_dir)
        .iter()
        .filter(|k| k.1 == stem)
        .map(|k| (k.3 - k.2) as f64 / 60_000.0)
        .sum()
}

/// Since when speech is refused, as far as the app has seen: from the first look on, kept in a
/// file beside the sound. The wait counts from here, however old the sound is.
fn refused_since(data_dir: &Path, now: i64) -> i64 {
    let mark = audio_dir(data_dir).join(REFUSED);
    let since = std::fs::read_to_string(&mark)
        .ok()
        .and_then(|t| t.trim().parse().ok());
    since.unwrap_or_else(|| {
        let _ = std::fs::write(&mark, now.to_string());
        now
    })
}

/// Speech is not refused (any more): another refusal starts a wait of its own.
fn not_refused(data_dir: &Path) {
    let _ = std::fs::remove_file(audio_dir(data_dir).join(REFUSED));
}

/// Starts [`catch_up`] unless it runs already or nothing waits.
pub fn catch_up_soon(shell: &Arc<Shell>) {
    if CATCHING_UP.load(Ordering::SeqCst)
        || resting()
        || !kept(&shell.data_dir).iter().any(|k| due(&k.0))
    {
        return;
    }
    CATCHING_UP.store(true, Ordering::SeqCst);
    let shell = Arc::clone(shell);
    tauri::async_runtime::spawn(async move {
        catch_up(&shell).await;
        CATCHING_UP.store(false, Ordering::SeqCst);
    });
}

/// Turns the sound kept for later into text, oldest first; stops when a followed live starts
/// or the app quits (the rest waits for the next time).
pub async fn catch_up(shell: &Shell) {
    let access = speech::access();
    if access != speech::Access::Denied {
        not_refused(&shell.data_dir);
    }
    match access {
        // Refused: what is kept waits a while (none is added meanwhile), then goes.
        speech::Access::Denied => {
            let now = now_ms();
            if now - refused_since(&shell.data_dir, now) > REFUSED_KEEP {
                let old = kept(&shell.data_dir);
                phang_log::log!(
                    "sales: speech not allowed for a week: deleting {} kept piece(s) of sound",
                    old.len()
                );
                for (path, ..) in old {
                    let _ = std::fs::remove_file(path);
                }
                not_refused(&shell.data_dir);
            }
            return;
        }
        // Not asked yet, or asked for another version of the app (macOS ties the answer to the
        // exact app, so an update is asked again): ask now, not only at the next live.
        speech::Access::NotAsked => {
            if !ASKING.load(Ordering::SeqCst) {
                phang_log::log!("sales: kept sound waits for speech recognition to be allowed");
            }
            ask_once();
            return;
        }
        speech::Access::Allowed => {}
    }
    match ready().await {
        speech::Ready::Yes => {}
        speech::Ready::Later(why) | speech::Ready::Never(why) => {
            phang_log::log!("sales: kept sound waits: {why}");
            lock(&RECORD).rest(10, &why, now_ms());
            return;
        }
    }
    let mut todo = kept(&shell.data_dir);
    todo.retain(|k| due(&k.0));
    phang_log::log!(
        "sales: turning {} kept piece(s) of sound into text",
        todo.len()
    );
    let mut done = 0usize;
    for (path, stem, from, to) in todo {
        if LIVE_NOW.load(Ordering::SeqCst) || shell.quitting.load(Ordering::SeqCst) {
            break;
        }
        let file = shell
            .data_dir
            .join(super::DIR)
            .join(format!("{stem}.jsonl"));
        let Ok(ms) = u32::try_from(to - from) else {
            let _ = std::fs::remove_file(&path);
            continue;
        };
        if !file.exists() {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        done += usize::from(text_of_file(path, ms, to, file).await);
        // Not a matter of one file: the rest waits for another time.
        if resting() {
            break;
        }
    }
    phang_log::log!("sales: {done} kept piece(s) are text now");
}

/// Writes a piece of sound, turns it into text, writes the `said` line, deletes the sound.
/// `end` is when the last of it arrived (ms since 1970).
async fn to_text(dir: PathBuf, audio: Vec<u8>, ms: u32, end: i64, file: PathBuf) {
    // Named as kept sound from the start: if the recognizer fails or the app quits meanwhile,
    // it is picked up later.
    let Some(name) = later_name(&file, end - i64::from(ms), end) else {
        return;
    };
    let path = dir.join(name);
    let _ = std::fs::create_dir_all(&dir);
    let wrote = std::fs::write(&path, &audio).is_ok();
    // On disk now: not kept in memory while it waits for the recognizer.
    drop(audio);
    if wrote {
        text_of_file(path, ms, end, file).await;
    }
}

/// Times a piece is to blame for a failure before it is given up (a file the recognizer can not
/// read must not wait for ever).
const MOST_BLAMED: u32 = 3;
const LAST_TRY_AFTER: Duration = Duration::from_secs(3600);

/// The name of a piece that failed: `<stem>~<from>~<to>.<times to blame>.aac` (0: tried, but the
/// recognizer itself did not work). `None`: given up.
fn after_failure(name: &str, blame: bool) -> Option<String> {
    let (head, to) = name
        .strip_suffix(&format!(".{LATER_EXT}"))?
        .rsplit_once('~')?;
    let (to, times) = to.split_once('.').unwrap_or((to, "0"));
    let times = times.parse::<u32>().ok()? + u32::from(blame);
    (times < MOST_BLAMED).then(|| format!("{head}~{to}.{times}.{LATER_EXT}"))
}

/// Keeps a piece that failed for another time, behind the others. Whether it is still kept.
fn keep_failed(path: &Path, blame: bool) -> bool {
    let Some(to) = path
        .file_name()
        .and_then(|n| after_failure(&n.to_string_lossy(), blame))
        .map(|n| path.with_file_name(n))
    else {
        return false;
    };
    if std::fs::rename(path, &to).is_err() {
        return false;
    }
    // When it was tried (see `due`).
    let _ = std::fs::File::options()
        .write(true)
        .open(&to)
        .and_then(|f| f.set_modified(SystemTime::now()));
    true
}

/// Turns a sound file into a `said` line of `file`, then deletes the sound; whether it did. On a
/// failure the sound stays for another time (see [`MOST_BLAMED`]).
async fn text_of_file(path: PathBuf, ms: u32, end: i64, file: PathBuf) -> bool {
    let _turn = SPEECH.lock().await;
    // The recognizer went to rest while this piece waited (it stays as it is), or the piece is
    // done or deleted meanwhile.
    if resting() || !path.exists() {
        return false;
    }
    let p = path.clone();
    let live = file.clone();
    let heard = tauri::async_runtime::spawn_blocking(move || {
        // `<data>/sales/<live>.jsonl`: the settings are in the same folder's parent.
        let words = live
            .parent()
            .and_then(Path::parent)
            .map(|d| super::Settings::load(d).hints())
            .unwrap_or_default();
        let hints = super::moments::hints_of(&live, &words, speech::MAX_HINTS);
        speech::transcribe(&p, LOCALE, &hints, TEXT_WAIT)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    let start = end - i64::from(ms);
    let line = match &heard {
        Ok(h) => {
            lock(&RECORD).worked();
            // Nothing said is written too: that stretch was listened to.
            if h.text.trim().is_empty() {
                json!({"k": "said", "at": start, "to": end, "text": ""})
            } else {
                let words: Vec<_> = h
                    .words
                    .iter()
                    .map(|w| json!([start + (w.at * 1000.0) as i64, w.text]))
                    .collect();
                json!({"k": "said", "at": start, "to": end, "text": h.text, "w": words})
            }
        }
        Err(e) => {
            let piece = format!("{}~{start}", file.to_string_lossy());
            let (blame, rest) = {
                let mut r = lock(&RECORD);
                (r.failed(&piece, e, now_ms()), r.resting(now_ms()))
            };
            phang_log::log!(
                "sales: speech: {e}{}",
                if rest {
                    " (again: sound is kept, trying later)"
                } else {
                    ""
                }
            );
            if keep_failed(&path, blame) {
                return false;
            }
            json!({"k": "said", "at": start, "to": end, "error": e})
        }
    };
    // Written before the sound goes: stopped in between, it is only heard twice.
    append_existing(&file, &line);
    let _ = std::fs::remove_file(&path);
    heard.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_sound_kept_for_later() {
        let file = Path::new("/d/sales/someshop-7721.jsonl");
        let n = later_name(file, 1000, 16000).unwrap();
        assert_eq!(n, "someshop-7721~1000~16000.aac");
        assert_eq!(parse_later(&n), Some(("someshop-7721".into(), 1000, 16000)));
        assert_eq!(parse_later("7721-3.aac"), None);
        assert_eq!(parse_later("a~b~c.aac"), None);
        // Failed: still the same piece; given up once it was to blame three times.
        let tried = after_failure(&n, false).unwrap();
        assert_eq!(tried, "someshop-7721~1000~16000.0.aac");
        assert_eq!(parse_later(&tried), parse_later(&n));
        assert_eq!(after_failure(&tried, false).as_ref(), Some(&tried));
        let one = after_failure(&tried, true).unwrap();
        assert_eq!(one, "someshop-7721~1000~16000.1.aac");
        assert_eq!(after_failure(&n, true), Some(one.clone()));
        let two = after_failure(&one, true).unwrap();
        assert_eq!(parse_later(&two), parse_later(&n));
        assert_eq!(after_failure(&two, true), None);
        // Without its fault it waits on.
        assert_eq!(after_failure(&two, false), Some(two));
    }

    #[test]
    fn failures_in_a_row_make_it_rest() {
        const MIN: i64 = 60_000;
        let mut r = Record::NEW;
        // The first file ever fails: not its fault for sure, and the next is tried at once.
        assert!(!r.failed("a", "no", 0));
        assert!(!r.resting(0));
        r.worked();
        // One bad file among good ones: its fault, no rest.
        assert!(r.failed("a", "no", 0));
        assert!(!r.resting(0));
        // Alone again and again: still its fault, and the recognizer does not rest for it.
        assert!(r.failed("a", "no", 0));
        assert!(!r.resting(0));
        // Others too: the recognizer's fault; longer rests each time, at most an hour.
        for (file, minutes) in [("b", 10), ("c", 20), ("d", 40), ("e", 60), ("f", 60)] {
            assert!(!r.failed(file, "no", 0));
            assert!(r.resting(minutes * MIN - 1));
            assert!(!r.resting(minutes * MIN));
        }
        assert_eq!(r.why, "no");
        r.worked();
        assert!(!r.resting(0));
    }

    #[test]
    fn a_failed_piece_waits_its_turn() {
        let dir = std::env::temp_dir().join(format!("phang-failed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("shop-1~0~15000.aac");
        std::fs::write(&p, b"x").unwrap();
        assert!(due(&p) && blamed(&p).is_none());
        // Failed, not to blame, then to blame once: tried again with the rest.
        assert!(keep_failed(&p, false));
        let p0 = dir.join("shop-1~0~15000.0.aac");
        assert!(due(&p0) && blamed(&p0) == Some(0) && !p.exists());
        assert!(keep_failed(&p0, true));
        let p1 = dir.join("shop-1~0~15000.1.aac");
        assert!(due(&p1));
        // Twice: an hour's wait.
        assert!(keep_failed(&p1, true));
        let p2 = dir.join("shop-1~0~15000.2.aac");
        assert!(p2.exists() && !due(&p2));
        std::fs::File::options()
            .write(true)
            .open(&p2)
            .unwrap()
            .set_modified(SystemTime::now() - LAST_TRY_AFTER)
            .unwrap();
        assert!(due(&p2));
        // The third time it is given up (the caller writes that down and deletes it).
        assert!(!keep_failed(&p2, true));
        assert!(p2.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_click_on_dont_allow_does_not_cost_the_sound() {
        const DAY: i64 = 24 * 3_600_000;
        let dir = std::env::temp_dir().join(format!("phang-refused-{}", std::process::id()));
        std::fs::create_dir_all(audio_dir(&dir)).unwrap();
        // Counted from the first look after it, not again at each.
        assert_eq!(refused_since(&dir, 10 * DAY), 10 * DAY);
        assert_eq!(refused_since(&dir, 16 * DAY), 10 * DAY);
        // The mark is no piece of sound.
        assert!(kept(&dir).is_empty());
        // Allowed, or asked again after an update, and then refused once more.
        not_refused(&dir);
        assert_eq!(refused_since(&dir, 30 * DAY), 30 * DAY);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn waiting_minutes_counts_only_that_live() {
        let dir = std::env::temp_dir().join(format!("phang-later-{}", std::process::id()));
        let a = audio_dir(&dir);
        std::fs::create_dir_all(&a).unwrap();
        for n in [
            "shop-1~0~30000.2.aac",
            "shop-1~30000~60000.aac",
            "other-2~0~60000.aac",
            "shop-1-3.aac",
        ] {
            std::fs::write(a.join(n), b"x").unwrap();
        }
        assert!((waiting_minutes(&dir, "shop-1") - 1.0).abs() < 1e-9);
        assert_eq!(kept(&dir).len(), 3);
        assert!(kept(&dir)[2].0.ends_with("shop-1~0~30000.2.aac"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
