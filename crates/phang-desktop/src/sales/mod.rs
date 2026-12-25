//! What sold when in a live, and what the host was saying then (TikTok Shop Partner Center).
//!
//! For each channel the seller follows (`<data>/sales/settings.json`, `{"handles": [...]}`):
//!
//! - a hidden window on the seller's Partner Center (they log in there themselves, once) opens the
//!   list of lives on air now every [`LIST_EVERY`] and reads which room each channel is live in;
//! - for a followed channel that is live, a hidden window keeps that live's LIVE dashboard open.
//!   The dashboard asks Partner Center for its own numbers every few seconds; [`HOOK_JS`] only
//!   keeps a short copy of the answers the page already got (no request of ours), and every
//!   [`EVERY`] the app takes it: each product's sales, the pin history, GMV and viewers;
//! - the live's sound comes from its TikTok page's audio-only stream and is turned into text on
//!   this computer, 15 seconds at a time ([`audio`]);
//! - once the live is over its dashboard is opened again for a moment, an hour later and the next
//!   morning ([`again_at`]): TikTok also counts what is bought later from a link opened in the live.
//!
//! Everything goes to `<data>/sales/<channel>-<room>.jsonl` on this computer only: a head line,
//! then `base` (the products as first seen; `had`: one that came to the list later), `sold` (a
//! product sold more since the last look), `pin`, `show`, `core`, `said`, `end` and `later` (read
//! again after the live) lines, each with its time (ms since 1970).

pub mod audio;
pub mod flv;
pub mod moments;
pub mod share;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use url::Url;

use crate::app::Shell;
use crate::ids;
use moments::LiveSales;

pub const DIR: &str = "sales";
const SETTINGS: &str = "settings.json";
/// How often each open dashboard's copy is taken.
const EVERY: Duration = Duration::from_secs(10);
/// How often the list of lives on air is looked at while a followed channel is live (or the
/// live helper sees one on air).
const LIST_EVERY: Duration = Duration::from_secs(120);
/// ... while the live helper does not watch every followed channel and none is followed now.
const LIST_IDLE: Duration = Duration::from_secs(600);
/// ... while the live helper watches every followed channel and none is on air.
const LIST_OFF_AIR: Duration = Duration::from_secs(1800);
/// Partner Center asked for a login: look again this much later (the seller logs in from the
/// page's button; nothing opens by itself).
const LOGIN_RETRY: Duration = Duration::from_secs(600);
/// A followed room with no new numbers at all (not even viewers) for this long has ended.
const QUIET_END: Duration = Duration::from_secs(600);
/// A list page that has not shown the lives on air by then is left (and said in the log).
const LIST_WAIT: Duration = Duration::from_secs(60);
/// A room missing from this many lists in a row has ended.
const GONE_AFTER: u32 = 2;
/// At most this many lives are followed at once.
const MOST: usize = 3;
/// A live that is over is read again this long after it (ms), and at this hour here the next
/// morning (at least [`NIGHT`] ms after it) ...
const AGAIN_AFTER: i64 = 60 * 60_000;
const MORNING: u32 = 8;
const NIGHT: i64 = 6 * 60 * 60_000;
/// ... or when the app is next open, but not a live that was over longer ago than this (ms).
const AGAIN_WITHIN: i64 = 7 * 24 * 60 * 60_000;
/// How often the lives kept are looked through for one to read again, and how long one that
/// could not be read waits at first ([`retry_after`]).
const AGAIN_EVERY: Duration = Duration::from_secs(300);
const AGAIN_RETRY: Duration = Duration::from_secs(3600);
const HOST: &str = "partner.tiktokshop.com";
const LIST_URL: &str =
    "https://partner.tiktokshop.com/compass/creator-service/live?live_tab=ongoing_live";
const LIST_PREFIX: &str = "sales-list-";
const ROOM_PREFIX: &str = "sales-room-";
/// The browser profile the seller's Partner Center login lives in.
const PROFILE: &str = "partner-center";

/// Runs in every Partner Center page of these windows, before the page's own scripts. Keeps a
/// short copy of the answers the page gets about lives (no request of its own), and keeps the
/// pages from loading the lives' video (about 2 Mbit/s each, for no one), and the recording that
/// stands in its place once a live is over. The LIVE dashboard is
/// not drawn at all (it still asks for its numbers): drawing its comments and charts every few
/// seconds took most of a core.
pub const HOOK_JS: &str = r#"(()=>{try{
if(location.hostname!=='partner.tiktokshop.com'||window.__phangSales)return;
const S=window.__phangSales={seq:0};
const num=v=>{const n=Number(v);return isFinite(n)?n:null;};
const amt=v=>v&&typeof v==='object'?num(v.amount):num(v);
const find=(o,re,d,f)=>{if(!o||typeof o!=='object'||d>6)return null;for(const k in o){if(re.test(k)){const a=f(o[k]);if(a!=null)return a;}}for(const k in o){const r=find(o[k],re,d+1,f);if(r!=null)return r;}return null;};
const keep=(u,t)=>{try{
 u=String(u||'');if(!/\/api\/v\d+\/insights\//.test(u))return;
 const pid=(u.match(/[?&]partner_id=(\d+)/)||[])[1];if(pid)S.partnerId=pid;
 const j=JSON.parse(t);if(!j||j.code!==0||!j.data)return;const d=j.data,at=Date.now();
 if(/\/partner\/live\/ongoing\/list/.test(u)){S.ongoing={at,lives:(d.lives||[]).map(l=>({room:String(l.room_id||''),handle:String((l.creator_meta&&l.creator_meta.creator_handle)||''),start:num(l.start_timestamp)||0}))};}
 else if(/\/live\/detail\/core\/stats(\?|$)/.test(u)){S.core={at,gmv:find(d,/gmv/i,0,amt),viewers:find(d,/current_visitor|online|viewer/i,0,num)};if(!S.coreKeys)S.coreKeys=Object.keys(d).join(',').slice(0,300);}
 else if(/\/live\/detail\/product\/list(\?|$)/.test(u)){S.products={at,list:(d.segments||[]).flatMap(s=>s.stats||[]).map(p=>[String(p.id||''),String(p.name||'').slice(0,120),num(p.sales)||0,amt(p.gmv_local)||0,num(p.add_shop_cart_cnt)||0])};}
 else if(/\/live\/detail\/event\/timeline/.test(u)){const ev=(d.stats&&d.stats.events)||[];S.pins={at,list:ev.filter(e=>e&&e.pin_product_event).map(e=>{const p=e.pin_product_event;return[num(p.start_timestamp)||0,num(p.end_timestamp),String(p.product_id||''),String(p.product_name||'').slice(0,120)];})};}
 else if(/\/live\/detail\/showing\/product/.test(u)){S.showing={at,id:String(find(d,/^(product_id|id)$/,0,v=>typeof v==='string'||typeof v==='number'?String(v):null)||''),name:String(find(d,/name/i,0,v=>typeof v==='string'?v:null)||'').slice(0,120)};}
 else if(/\/live\/detail\/room\/info(\?|$)/.test(u)){S.info={at,over:num(d.status&&d.status.ended_at)||0};}
 else return;
 S.seq++;
}catch(e){}};
if(!window.__phangShown&&/^\/workbench\/live\//.test(location.pathname)){const st=()=>{try{const s=document.createElement('style');s.textContent='html{display:none!important}*{animation:none!important;transition:none!important}';(document.head||document.documentElement).appendChild(s);}catch(e){}};if(document.documentElement)st();else document.addEventListener('DOMContentLoaded',st);}
const media=u=>/\.(flv|m3u8)(\?|$)|\/\/pull-[^/]*\//i.test(String(u||''));
if(!window.__phangShown)try{const M=HTMLMediaElement.prototype,D=Object.getOwnPropertyDescriptor(M,'src'),sa=M.setAttribute,rec=v=>/^https?:/i.test(String(v))&&!media(v);
Object.defineProperty(M,'src',{configurable:true,enumerable:true,get(){return D.get.call(this);},set(v){if(!rec(v))D.set.call(this,v);}});
M.setAttribute=function(k,v){if(String(k).toLowerCase()==='src'&&rec(v))return;return sa.call(this,k,v);};}catch(e){}
try{HTMLMediaElement.prototype.play=function(){try{this.muted=true;this.pause();}catch(e){}return Promise.resolve();};}catch(e){}
const of=window.fetch;if(of)window.fetch=function(i,o){const u0=typeof i==='string'?i:(i&&i.url);if(media(u0))return Promise.reject(new TypeError('video is not loaded here'));const p=of.apply(this,arguments);try{const u=typeof i==='string'?i:(i&&i.url);if(/\/api\/v\d+\/insights\//.test(String(u||'')))p.then(r=>{try{r.clone().text().then(t=>keep(u,t)).catch(()=>{});}catch(e){}}).catch(()=>{});}catch(e){}return p;};
const xo=XMLHttpRequest.prototype.open,xs=XMLHttpRequest.prototype.send;
XMLHttpRequest.prototype.open=function(m,u){this.__phangU=u;return xo.apply(this,arguments);};
XMLHttpRequest.prototype.send=function(){if(media(this.__phangU)){const x=this;setTimeout(()=>{try{x.dispatchEvent(new Event('error'));}catch(e){}},0);return;}try{this.addEventListener('load',()=>{try{if(this.responseType===''||this.responseType==='text')keep(this.__phangU,this.responseText);}catch(e){}});}catch(e){}return xs.apply(this,arguments);};
}catch(e){}})()"#;

/// Runs in the hidden pages and every page inside them: no service workers. Partner Center's
/// login page (inside each of its pages) installs one that puts 43 MB of files on the disk;
/// inside another page they last only as long as the window, so every look at the list wrote
/// them again (13 GB in seven hours). A page can not count on service workers: browsers refuse
/// them in private windows the same way. The window the seller logs in in is left as it is.
const NO_WORKERS_JS: &str = r#"(()=>{try{ServiceWorkerContainer.prototype.register=function(){return Promise.reject(new DOMException('not used here','SecurityError'));};}catch(e){}})()"#;

/// Takes the copy [`HOOK_JS`] kept (and clears it), and keeps the page's videos still.
pub const TAKE_JS: &str = r#"(()=>{try{document.querySelectorAll('video').forEach(v=>{try{v.muted=true;if(!v.paused)v.pause();if(v.getAttribute('src')||v.currentSrc){v.removeAttribute('src');v.load();}}catch(e){}});const S=window.__phangSales;const o={host:location.hostname,path:location.pathname,seq:S?S.seq:-1,partnerId:(S&&S.partnerId)||'',coreKeys:(S&&S.coreKeys)||'',ongoing:(S&&S.ongoing)||null,core:(S&&S.core)||null,products:(S&&S.products)||null,pins:(S&&S.pins)||null,showing:(S&&S.showing)||null,info:(S&&S.info)||null};if(S){S.ongoing=S.core=S.products=S.pins=S.showing=S.info=null;}return o;}catch(e){return null;}})()"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Settings {
    #[serde(default)]
    pub handles: Vec<String>,
    /// For a slow computer: during a live only keep the sound; turn it into text once no live
    /// is followed ([`audio::catch_up`]).
    #[serde(default, rename = "speechLater")]
    pub speech_later: bool,
    /// Partner Center was logged in at the last look (for the page, before the next one).
    #[serde(default, rename = "loggedIn")]
    pub logged_in: bool,
    /// Words the recognizer gets wrong, put right in what is shown and matched. `None`: never
    /// edited, [`DEFAULT_FIXES`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixes: Option<Vec<Fix>>,
    /// Words given to the recognizer as likely, besides the live's products. `None`: never
    /// edited, [`DEFAULT_HINTS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hints: Option<Vec<String>>,
}

/// A word the recognizer writes wrong, and what was said.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Fix {
    pub from: String,
    pub to: String,
}

/// None ship: what a recognizer gets wrong depends on the shop's words (the seller adds their own).
pub const DEFAULT_FIXES: &[(&str, &str)] = &[];
/// Said on most Thai shopping lives, whatever is sold.
pub const DEFAULT_HINTS: &[&str] = &["ลงตะกร้า", "กดตะกร้า", "ส่งฟรี", "โค้ดส่วนลด", "ผ่อน 0%"];

/// Held while the settings are read, changed and written (two changes at once lose neither).
static CHANGING: Mutex<()> = Mutex::new(());

impl Settings {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(DIR).join(SETTINGS);
        let Ok(bytes) = fs::read(&path) else {
            return Self::default();
        };
        match serde_json::from_slice(&bytes) {
            Ok(s) => s,
            Err(e) => {
                // Unreadable: kept aside (not written over by the next change), start afresh.
                let aside = path.with_extension(format!("broken-{}.json", now_ms()));
                phang_log::log!(
                    "sales: settings unreadable ({e}), kept as {}",
                    aside.display()
                );
                let _ = fs::rename(&path, aside);
                Self::default()
            }
        }
    }

    /// Reads, changes and writes the settings, one change at a time.
    fn change(data_dir: &Path, f: impl FnOnce(&mut Self)) -> Result<(), String> {
        let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = Self::load(data_dir);
        f(&mut s);
        s.save(data_dir)
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        let dir = data_dir.join(DIR);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let tmp = dir.join(format!("{SETTINGS}.tmp"));
        fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        fs::rename(&tmp, dir.join(SETTINGS)).map_err(|e| e.to_string())
    }

    pub fn fixes(&self) -> Vec<Fix> {
        self.fixes.clone().unwrap_or_else(|| {
            DEFAULT_FIXES
                .iter()
                .map(|(f, t)| Fix {
                    from: (*f).into(),
                    to: (*t).into(),
                })
                .collect()
        })
    }

    pub fn hints(&self) -> Vec<String> {
        self.hints
            .clone()
            .unwrap_or_else(|| DEFAULT_HINTS.iter().map(|h| (*h).to_string()).collect())
    }

    fn follows(&self, handle: &str) -> bool {
        let h = handle.trim_start_matches('@');
        self.handles
            .iter()
            .any(|x| x.trim_start_matches('@').eq_ignore_ascii_case(h))
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Live {
    pub room: String,
    pub handle: String,
    /// Seconds (or ms) since 1970, as the page gives it.
    #[serde(default, deserialize_with = "lenient_i64")]
    pub start: i64,
}

/// A whole number from the page however it comes (1, 1.0, "1", null → 0).
fn lenient_i64<'de, D: serde::Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(match &v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Value::String(s) => s.trim().parse::<f64>().map(|f| f as i64).unwrap_or(0),
        _ => 0,
    })
}

fn lenient_opt_i64<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    lenient_i64(v).map(Some).map_err(serde::de::Error::custom)
}

/// Seconds to ms; a time already in ms (after year 5138 in seconds) stays as it is.
fn to_ms(t: i64) -> i64 {
    if t.unsigned_abs() >= 100_000_000_000 {
        t
    } else {
        t.saturating_mul(1000)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Ongoing {
    lives: Vec<Live>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Core {
    #[serde(default, deserialize_with = "lenient_i64")]
    at: i64,
    gmv: Option<f64>,
    viewers: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Products {
    #[serde(default, deserialize_with = "lenient_i64")]
    at: i64,
    /// `[id, name, sales, gmv, added to cart]`
    list: Vec<(String, String, f64, f64, f64)>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Pins {
    /// `[start s, end s or null, id, name]`
    list: Vec<Pin>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Pin(
    #[serde(deserialize_with = "lenient_i64")] i64,
    #[serde(deserialize_with = "lenient_opt_i64")] Option<i64>,
    String,
    String,
);

#[derive(Clone, Debug, Default, Deserialize)]
struct Showing {
    #[serde(default, deserialize_with = "lenient_i64")]
    at: i64,
    id: String,
    name: String,
}

/// About the live itself.
#[derive(Clone, Debug, Default, Deserialize)]
struct Info {
    /// When it was over (seconds since 1970), 0 while it is on air.
    #[serde(default, deserialize_with = "lenient_i64")]
    over: i64,
}

/// What [`TAKE_JS`] gave. Each part is read on its own ([`parse_taken`]): one the page sends in
/// an unexpected shape is left out, not the whole take.
#[derive(Clone, Debug, Default)]
pub struct Taken {
    host: String,
    path: String,
    partner_id: String,
    core_keys: String,
    ongoing: Option<Ongoing>,
    core: Option<Core>,
    products: Option<Products>,
    pins: Option<Pins>,
    showing: Option<Showing>,
    info: Option<Info>,
}

/// What one live's file knows so far (to write only what changed).
#[derive(Default)]
pub struct Book {
    pub path: PathBuf,
    products: HashMap<String, (f64, f64, f64)>,
    pins: HashSet<(i64, String)>,
    ended_pins: HashSet<(i64, String)>,
    gmv: Option<f64>,
    viewers: Option<f64>,
    showing: String,
    based: bool,
    /// When the live's GMV was last seen (ms), new or not.
    looked: i64,
}

/// How following is going, for the UI.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Partner Center wants the seller to log in (the page shows a button for its window).
    pub login: bool,
    /// When the list of lives on air was last read (ms), 0 never.
    pub listed_at: i64,
    /// `[channel, room]` followed now.
    pub following: Vec<(String, String)>,
}

pub static STATUS: Mutex<Status> = Mutex::new(Status {
    login: false,
    listed_at: 0,
    following: Vec::new(),
});
/// The seller asked to see the Partner Center window (to log in).
static SHOW: AtomicBool = AtomicBool::new(false);
/// A channel was just switched on, and Partner Center was logged in at the last look: look again
/// now, and if it wants a login after all, show that window. (Not logged in then: [`SHOW`], as a
/// look can take a minute.) At other times no window comes up by itself, not in the middle of a
/// live: the page says a login is needed, with a button.
static SWITCHED_ON: AtomicBool = AtomicBool::new(false);
/// The seller asked to log out.
static LOG_OUT: AtomicBool = AtomicBool::new(false);

fn status() -> std::sync::MutexGuard<'static, Status> {
    STATUS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the sales of a live are being kept right now.
pub fn follows_a_live() -> bool {
    !status().following.is_empty()
}

/// What a look at Partner Center (or a log-out) showed: logged in or not.
fn note_login(data_dir: &Path, logged_in: bool) {
    status().login = !logged_in;
    if Settings::load(data_dir).logged_in != logged_in {
        let _ = Settings::change(data_dir, |s| s.logged_in = logged_in);
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Op {
    /// The channels that are followed.
    State,
    /// Whether the channel is followed, how following goes, its lives in short (the newest, or
    /// `all`), and all of the one in room `open` (none given: the newest; empty: none).
    Channel {
        handle: String,
        #[serde(default)]
        open: Option<String>,
        #[serde(default)]
        all: bool,
    },
    /// What was said before one sale.
    Said {
        handle: String,
        room: String,
        at: i64,
    },
    Follow {
        handle: String,
        on: bool,
    },
    /// Turn the sound into text only after the live (a slow computer).
    SpeechLater {
        on: bool,
    },
    /// The words put right and the words given to the recognizer (all channels).
    Words {
        fixes: Vec<Fix>,
        hints: Vec<String>,
    },
    /// Show the Partner Center window (log in there).
    ShowLogin,
    /// Forget the Partner Center login on this computer. Following stops until the next login;
    /// what was kept of lives stays.
    LogOut,
    /// Open System Settings where speech recognition is allowed (macOS).
    OpenSpeechSettings,
    /// Delete what was kept of one channel's lives, or of the one in `room` (sales, pins, text,
    /// kept sound).
    Forget {
        handle: String,
        #[serde(default)]
        room: Option<String>,
    },
    /// Open a live's LIVE dashboard (GMV and the rest) in a window of its own, without its video.
    ShowDashboard {
        room: String,
    },
}

pub fn run_op(shell: &Shell, op: Op) -> Result<Value, String> {
    match op {
        Op::State => Ok(json!({"channels": Settings::load(&shell.data_dir).handles})),
        Op::Channel { handle, open, all } => {
            let s = Settings::load(&shell.data_dir);
            let st = status().clone();
            let h = handle.trim_start_matches('@').to_lowercase();
            let most = if all { LIVES_ALL } else { LIVES_SHOWN };
            let (mut lives, more) = moments::of_channel(&shell.data_dir, &handle, most);
            let now = now_ms();
            for l in &mut lives {
                l.ended = l.ended || is_over(l, &st.following, now);
            }
            let short: Vec<Value> = lives
                .iter()
                .map(|l| {
                    json!({
                        "room": l.room,
                        "from": l.from,
                        "to": l.to,
                        "ended": l.ended,
                        "gmv": l.gmv.max(l.gmv_live),
                    })
                })
                .collect();
            let at = match &open {
                Some(room) => lives.iter().position(|l| l.room == *room),
                None => (!lives.is_empty()).then_some(0),
            };
            let mut open = at.map(|i| lives.swap_remove(i));
            if let Some(l) = &mut open {
                l.waiting_minutes = audio::waiting_minutes(&shell.data_dir, &l.file);
                l.again_at = (l.ended && s.follows(&handle))
                    .then(|| next_read(l, now))
                    .flatten();
                // Who was on camera at each sale, in one look at the faces' times.
                let times: Vec<i64> = l.moments.iter().map(|m| m.at).collect();
                let who = shell.hosts.on_camera_at(&h, &times);
                for (m, who) in l.moments.iter_mut().zip(who) {
                    m.hosts = who;
                }
            }
            use phang_native::speech::Access;
            Ok(json!({
                "on": s.follows(&handle),
                "speech": phang_native::speech::SUPPORTED,
                "speechAccess": match phang_native::speech::access() {
                    Access::Allowed => "allowed",
                    Access::NotAsked => "ask",
                    Access::Denied => "denied",
                },
                "speechLater": s.speech_later,
                "speechProblem": audio::problem(),
                "fixes": s.fixes(),
                "hints": s.hints(),
                "login": st.login,
                "loggedIn": s.logged_in,
                "listedAt": st.listed_at,
                "live": st.following.iter().any(|(fh, _)| fh.trim_start_matches('@').eq_ignore_ascii_case(&h)),
                "lives": short,
                "open": open,
                "more": more,
            }))
        }
        Op::Said { handle, room, at } => Ok(json!(moments::said_before(
            &shell.data_dir,
            &handle,
            &room,
            at
        ))),
        Op::Words { fixes, hints } => {
            let clean = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut fx: Vec<Fix> = Vec::new();
            for f in fixes {
                let (from, to) = (clean(&f.from), clean(&f.to));
                // Both sides: an empty "to" would take the word out of every text.
                if !from.is_empty()
                    && !to.is_empty()
                    && from != to
                    && !fx.iter().any(|x| x.from == from)
                {
                    fx.push(Fix { from, to });
                }
            }
            let mut hs: Vec<String> = Vec::new();
            for h in hints {
                let h = clean(&h);
                if !h.is_empty() && !hs.contains(&h) {
                    hs.push(h);
                }
            }
            hs.truncate(phang_native::speech::MAX_HINTS);
            Settings::change(&shell.data_dir, |s| {
                s.fixes = Some(fx);
                s.hints = Some(hs);
            })?;
            Ok(json!({"ok": true}))
        }
        Op::OpenSpeechSettings => Ok(json!(open_speech_settings())),
        Op::Forget { handle, room } => {
            let h = handle.trim_start_matches('@').to_lowercase();
            let now = status().following.iter().any(|(fh, r)| {
                fh.trim_start_matches('@').eq_ignore_ascii_case(&h)
                    && room.as_ref().is_none_or(|x| x == r)
            });
            if now {
                return Err("ช่องนี้กำลังเก็บยอดไลฟ์อยู่ ลบได้หลังไลฟ์จบ".into());
            }
            let n = moments::forget(&shell.data_dir, &handle, room.as_deref());
            phang_log::log!("sales: forgot {n} live(s) of @{h}");
            Ok(json!({"ok": true, "lives": n}))
        }
        Op::Follow { handle, on } => {
            let h = handle.trim_start_matches('@').trim().to_string();
            if h.is_empty() {
                return Err("ไม่มีชื่อช่อง".into());
            }
            let mut logged_in = false;
            Settings::change(&shell.data_dir, |s| {
                s.handles
                    .retain(|x| !x.trim_start_matches('@').eq_ignore_ascii_case(&h));
                if on {
                    s.handles.push(h);
                }
                logged_in = s.logged_in;
            })?;
            SWITCHED_ON.store(on && logged_in, Ordering::SeqCst);
            if on && !logged_in {
                SHOW.store(true, Ordering::SeqCst);
            }
            WAKE.notify_one();
            Ok(json!({"ok": true}))
        }
        Op::SpeechLater { on } => {
            Settings::change(&shell.data_dir, |s| s.speech_later = on)?;
            Ok(json!({"ok": true}))
        }
        Op::ShowLogin => {
            SHOW.store(true, Ordering::SeqCst);
            WAKE.notify_one();
            Ok(json!({"ok": true}))
        }
        Op::LogOut => {
            // The page shows it at once; the loop does it.
            note_login(&shell.data_dir, false);
            LOG_OUT.store(true, Ordering::SeqCst);
            WAKE.notify_one();
            Ok(json!({"ok": true}))
        }
        Op::ShowDashboard { room } => {
            let room: String = room.chars().filter(char::is_ascii_digit).collect();
            if room.is_empty() {
                return Err("ไม่มีเลขห้องไลฟ์".into());
            }
            *lock_open() = Some(room);
            WAKE.notify_one();
            Ok(json!({"ok": true}))
        }
    }
}

/// Lives of a channel sent to the page at most (newest first; the rest stay in their files), and
/// when it asks for all (as many as of their comments, `hosts.rs`).
const LIVES_SHOWN: usize = 30;
const LIVES_ALL: usize = 500;
/// A live not followed now whose last line is older than this has ended (ms).
const STALE: i64 = 15 * 60_000;

/// Whether a live is over: it says so, or it is not followed now and nothing new came for a while
/// (it ended while the app was closed, or was let go of without an `end` line).
fn is_over(l: &LiveSales, following: &[(String, String)], now: i64) -> bool {
    !following.iter().any(|(_, r)| *r == l.room) && (l.ended || now - l.to > STALE)
}

/// The next [`MORNING`] here at least [`NIGHT`] after `over` (ms).
fn next_morning(over: i64) -> i64 {
    use chrono::{Days, Local, NaiveTime, TimeZone};
    let Some(t) = Local.timestamp_millis_opt(over).single() else {
        return over + 24 * AGAIN_AFTER;
    };
    let at = NaiveTime::from_hms_opt(MORNING, 0, 0).unwrap_or_default();
    (0..3)
        .filter_map(|d| {
            (t.date_naive() + Days::new(d))
                .and_time(at)
                .and_local_timezone(Local)
                .earliest()
        })
        .map(|m| m.timestamp_millis())
        .find(|m| m - over >= NIGHT)
        .unwrap_or(over + 24 * AGAIN_AFTER)
}

/// When a live that was over at `over` is to be read again next: an hour after it, then the next
/// morning. `read`: when it was last read again (0: not yet). `None`: that was the last time.
fn again_at(over: i64, read: i64) -> Option<i64> {
    let (hour, morning) = (over + AGAIN_AFTER, next_morning(over));
    if read < hour {
        Some(hour)
    } else if read < morning {
        Some(morning)
    } else {
        None
    }
}

/// [`again_at`] for a live that is over, as long as it is not from too long ago.
fn next_read(l: &LiveSales, now: i64) -> Option<i64> {
    let (over, read) = l.later.as_ref().map_or((l.to, 0), |x| (x.over, x.at));
    again_at(over, read).filter(|_| now - over <= AGAIN_WITHIN)
}

/// How long a live that could not be read again `n` times waits: twice as long each time (a page
/// that TikTok changed would keep the computer busy for nothing).
fn retry_after(n: u32) -> Duration {
    AGAIN_RETRY * 2_u32.pow(n.clamp(1, 8) - 1)
}

/// The live of a followed channel that is to be read again now, the oldest first; not one of
/// `tried` (rooms).
fn to_read_again(
    data_dir: &Path,
    handles: &[String],
    following: &[(String, String)],
    tried: &[String],
    now: i64,
) -> Option<LiveSales> {
    handles
        .iter()
        .flat_map(|h| moments::of_channel(data_dir, h, LIVES_SHOWN).0)
        .filter(|l| is_over(l, following, now) && !tried.contains(&l.room))
        .filter(|l| next_read(l, now).is_some_and(|t| t <= now))
        .min_by_key(|l| l.to)
}

/// What the dashboard of a live that is over showed, taken in one look or more.
#[derive(Debug, Default)]
struct Again {
    over: i64,
    gmv: Option<f64>,
    products: Vec<(String, String, f64, f64, f64)>,
}

impl Again {
    fn note(&mut self, t: Taken) {
        if let Some(i) = t.info {
            self.over = to_ms(i.over);
        }
        if let Some(g) = t.core.and_then(|c| c.gmv) {
            self.gmv = Some(g);
        }
        if let Some(p) = t.products.filter(|p| !p.list.is_empty()) {
            self.products = p.list;
        }
    }

    fn whole(&self) -> bool {
        self.over > 0 && self.gmv.is_some() && !self.products.is_empty()
    }

    /// The line for the live's file. `None`: the page did not say its GMV, or that it is over
    /// (it may still be on air).
    fn line(&self, at: i64) -> Option<Value> {
        let gmv = self.gmv.filter(|_| self.over > 0)?;
        let products: Vec<Value> = self
            .products
            .iter()
            .filter(|p| p.2 > 0.0)
            .map(|(id, name, n, gmv, _)| json!([id, name, n, gmv]))
            .collect();
        Some(json!({"k": "later", "at": at, "over": self.over, "gmv": gmv, "products": products}))
    }
}

/// A live that is over, its dashboard open in a hidden window to be read once more.
struct Reading {
    handle: String,
    room: String,
    path: PathBuf,
    window: WebviewWindow,
    since: Instant,
    got: Again,
}

/// System Settings › Privacy & Security › Speech Recognition (macOS).
fn open_speech_settings() -> bool {
    cfg!(target_os = "macos")
        && tauri_plugin_opener::open_url(
            "x-apple.systempreferences:com.apple.preference.security?Privacy_SpeechRecognition",
            None::<&str>,
        )
        .is_ok()
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn append(path: &Path, line: &Value) {
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        // In one write: the numbers and the text are added by different threads, and `writeln!`
        // writes a line in many small pieces, which then mix.
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// `<channel>-<room>.jsonl` (the channel lower-cased, only safe characters).
pub fn live_file(data_dir: &Path, handle: &str, room: &str) -> PathBuf {
    let h: String = handle
        .trim_start_matches('@')
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
        .collect();
    let r: String = room.chars().filter(char::is_ascii_digit).collect();
    data_dir.join(DIR).join(format!("{h}-{r}.jsonl"))
}

impl Book {
    pub fn open(data_dir: &Path, live: &Live) -> Self {
        let path = live_file(data_dir, &live.handle, &live.room);
        if !path.exists() {
            append(
                &path,
                &json!({"k": "live", "handle": live.handle, "room": live.room, "start": to_ms(live.start), "at": now_ms()}),
            );
        }
        let mut b = Self {
            path,
            ..Self::default()
        };
        // Opened again (the app restarted during the live): the pins written already stay as
        // they are. Sales start again from what is seen next (a new `base`).
        for line in fs::read_to_string(&b.path).unwrap_or_default().lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let id = v
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            match v.get("k").and_then(Value::as_str) {
                Some("pin") => {
                    let key = (v.get("at").and_then(Value::as_i64).unwrap_or(0) / 1000, id);
                    if v.get("end").is_some_and(|e| !e.is_null()) {
                        b.ended_pins.insert(key.clone());
                    }
                    b.pins.insert(key);
                }
                Some("unpin") => {
                    b.ended_pins.insert((
                        v.get("start").and_then(Value::as_i64).unwrap_or(0) / 1000,
                        id,
                    ));
                }
                _ => {}
            }
        }
        b
    }

    /// Writes what is new in one take: how many products sold since the last look, and whether
    /// anything was written.
    fn note(&mut self, t: &Taken) -> Noted {
        let mut n = Noted::default();
        if let Some(p) = &t.products {
            if !self.based {
                self.based = true;
                n.wrote = true;
                let (count, gmv) = p
                    .list
                    .iter()
                    .fold((0.0, 0.0), |a, x| (a.0 + x.2, a.1 + x.3));
                let had: Vec<Value> = p
                    .list
                    .iter()
                    .filter(|x| x.2 > 0.0)
                    .map(|(id, name, n, gmv, _)| json!([id, name, n, gmv]))
                    .collect();
                append(
                    &self.path,
                    &json!({"k": "base", "at": p.at, "products": p.list.len(), "sales": count, "gmv": gmv, "had": had}),
                );
                for (id, _, sales, gmv, cart) in &p.list {
                    self.products.insert(id.clone(), (*sales, *gmv, *cart));
                }
            } else {
                for (id, name, sales, gmv, cart) in &p.list {
                    match self.products.get(id).copied() {
                        // First seen after the base (added to the live, or further down the
                        // list): what it sold before is not known to be now, so it is its base.
                        None => {
                            if *sales > 0.0 {
                                n.wrote = true;
                                append(
                                    &self.path,
                                    &json!({"k": "had", "at": p.at, "id": id, "name": name, "n": sales, "gmv": gmv}),
                                );
                            }
                            self.products.insert(id.clone(), (*sales, *gmv, *cart));
                        }
                        Some((s0, g0, _)) if *sales > s0 => {
                            n.sold += 1;
                            n.wrote = true;
                            append(
                                &self.path,
                                &json!({"k": "sold", "at": p.at, "id": id, "name": name, "n": sales - s0, "gmv": gmv - g0, "total": sales}),
                            );
                            self.products.insert(id.clone(), (*sales, *gmv, *cart));
                        }
                        // The same or fewer (a count that went down and may come back up is not
                        // a new sale): the highest seen stays.
                        Some(_) => {}
                    }
                }
            }
        }
        if let Some(p) = &t.pins {
            for Pin(start, end, id, name) in &p.list {
                // In seconds, as `Book::open` reads them back from the file.
                let key = (to_ms(*start) / 1000, id.clone());
                if self.pins.insert(key.clone()) {
                    n.wrote = true;
                    append(
                        &self.path,
                        &json!({"k": "pin", "at": to_ms(*start), "end": end.map(to_ms), "id": id, "name": name}),
                    );
                    if end.is_some() {
                        self.ended_pins.insert(key);
                    }
                } else if let Some(e) = end
                    && self.ended_pins.insert(key)
                {
                    n.wrote = true;
                    append(
                        &self.path,
                        &json!({"k": "unpin", "at": to_ms(*e), "id": id, "start": to_ms(*start)}),
                    );
                }
            }
        }
        if let Some(s) = &t.showing
            && s.id != self.showing
        {
            n.wrote = true;
            self.showing = s.id.clone();
            append(
                &self.path,
                &json!({"k": "show", "at": s.at, "id": s.id, "name": s.name}),
            );
        }
        if let Some(c) = t.core.as_ref().filter(|c| c.gmv.is_some()) {
            self.looked = self.looked.max(c.at);
        }
        if let Some(c) = &t.core
            && (c.gmv != self.gmv || c.viewers != self.viewers)
        {
            n.wrote = true;
            self.gmv = c.gmv;
            self.viewers = c.viewers;
            append(
                &self.path,
                &json!({"k": "core", "at": c.at, "gmv": c.gmv, "viewers": c.viewers}),
            );
        }
        n
    }
}

#[derive(Debug, Default)]
struct Noted {
    sold: usize,
    wrote: bool,
}

/// The Partner Center page asks the seller to log in (or is not Partner Center at all).
fn needs_login(t: &Taken) -> bool {
    if loading(t) {
        return false;
    }
    t.host != HOST || t.path.contains("login") || t.path.contains("/account/")
}

/// Still on the blank page a window starts with (or left for the next look).
fn loading(t: &Taken) -> bool {
    t.host.is_empty() || t.path == "blank"
}

pub fn dashboard_url(room: &str, partner_id: &str) -> Option<Url> {
    if room.is_empty() || !room.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut u = Url::parse("https://partner.tiktokshop.com/workbench/live/overview").ok()?;
    u.query_pairs_mut()
        .append_pair("room_id", room)
        .append_pair("region", "TH")
        .append_pair("biz_role", "2");
    if !partner_id.is_empty() {
        u.query_pairs_mut().append_pair("partner_id", partner_id);
    }
    Some(u)
}

struct Room {
    live: Live,
    window: WebviewWindow,
    book: Book,
    missed: u32,
    stop: Arc<AtomicBool>,
    said_keys: bool,
    /// When its take last wrote something.
    changed_at: Instant,
    /// Since when its dashboard is on Partner Center's login page.
    on_login_since: Option<Instant>,
}

fn window(
    app: &AppHandle,
    shell: &Shell,
    prefix: &str,
    url: Url,
    title: &str,
    shown: bool,
) -> Result<WebviewWindow, String> {
    let n = shell.next_label.fetch_add(1, Ordering::SeqCst);
    let label = format!("{prefix}{n}");
    let mut b = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(url));
    if shown {
        // Drawn: HOOK_JS leaves a window the seller looks at as it is (its video stays off).
        b = b.initialization_script("window.__phangShown=1;");
    }
    if !shown && !cfg!(target_os = "macos") {
        // Off-screen from the start (Windows): not even a flash on the seller's screen.
        b = b.position(crate::hub::PARK_X, crate::hub::PARK_Y);
    }
    if !shown {
        b = b.initialization_script_for_all_frames(NO_WORKERS_JS);
    }
    let w = b
        .title(title)
        .inner_size(1280.0, 860.0)
        .visible(shown || !cfg!(target_os = "macos"))
        .focused(shown)
        .skip_taskbar(!shown)
        .profile_identifier(ids::profile_id(PROFILE))
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
        .initialization_script(HOOK_JS)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()
        .map_err(|e| e.to_string())?;
    if shown {
        // A normal window the seller logs in in; closing it closes it.
        let _ = w.center();
        let _ = w.set_focus();
        return Ok(w);
    }
    {
        let w2 = w.clone();
        w.on_window_event(move |ev| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = ev {
                api.prevent_close();
                let w = w2.clone();
                tauri::async_runtime::spawn(async move { crate::hub::stow(&w).await });
            }
        });
    }
    {
        let w = w.clone();
        tauri::async_runtime::spawn(async move {
            crate::hub::stow(&w).await;
            let _ = phang_native::set_muted(w.as_ref(), true).await;
        });
    }
    Ok(w)
}

/// A normal window on Partner Center for the seller to log in (or look).
fn login_window(app: &AppHandle, shell: &Shell) -> Option<WebviewWindow> {
    let u = Url::parse(LIST_URL).ok()?;
    match window(
        app,
        shell,
        LIST_PREFIX,
        u,
        "ล็อกอิน Partner Center (บัญชี MCN) — ผังไลฟ์",
        true,
    ) {
        Ok(w) => Some(w),
        Err(e) => {
            phang_log::log!("sales: login window: {e}");
            None
        }
    }
}

async fn take(w: &WebviewWindow) -> Option<Taken> {
    let v = phang_native::eval_json(w.as_ref(), TAKE_JS).await.ok()?;
    parse_taken(&v)
}

/// The parts that did not read already said in the log (once each).
static SAID_BAD: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn part<T: serde::de::DeserializeOwned>(
    o: &serde_json::Map<String, Value>,
    k: &'static str,
) -> Option<T> {
    let v = o.get(k).filter(|v| !v.is_null())?;
    match serde_json::from_value(v.clone()) {
        Ok(p) => Some(p),
        Err(e) => {
            let mut said = SAID_BAD.lock().unwrap_or_else(|e| e.into_inner());
            if !said.contains(&k) {
                said.push(k);
                phang_log::log!("sales: Partner Center's {k} did not read: {e}");
            }
            None
        }
    }
}

fn parse_taken(v: &Value) -> Option<Taken> {
    let o = v.as_object()?;
    let text = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Some(Taken {
        host: text("host"),
        path: text("path"),
        partner_id: text("partnerId"),
        core_keys: text("coreKeys"),
        ongoing: part(o, "ongoing"),
        core: part(o, "core"),
        products: part(o, "products"),
        pins: part(o, "pins"),
        showing: part(o, "showing"),
        info: part(o, "info"),
    })
}

/// A live's dashboard the seller asked to see (its room).
static OPEN: Mutex<Option<String>> = Mutex::new(None);
/// Wakes the loop early for something the seller asked for.
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

fn lock_open() -> std::sync::MutexGuard<'static, Option<String>> {
    OPEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the live helper says the channel is on air: `None` when no helper page watches it.
pub(crate) fn channel_on_air(shell: &Shell, handle: &str) -> Option<bool> {
    let h = handle.trim_start_matches('@');
    // Only pages that watch the channel (`x-…`): the others are lives started from the app,
    // always "on air" while their page is open.
    let sessions: Vec<String> = crate::app::lock(&shell.hubs)
        .values()
        .filter(|e| crate::onair::watches_channel(&e.session_id))
        .filter(|e| e.handle.trim_start_matches('@').eq_ignore_ascii_case(h))
        .map(|e| e.session_id.clone())
        .collect();
    if sessions.is_empty() {
        return None;
    }
    let now = Instant::now();
    let onair = crate::app::lock(&shell.onair);
    Some(sessions.iter().any(|s| onair.on_air(s, now)))
}

/// The same for all followed channels: on air if one is, off air if the helper watches all of
/// them and none is, else `None`.
fn followed_on_air(shell: &Shell, handles: &[String]) -> Option<bool> {
    let mut all_known = true;
    for h in handles {
        match channel_on_air(shell, h) {
            Some(true) => return Some(true),
            Some(false) => {}
            None => all_known = false,
        }
    }
    all_known.then_some(false)
}

/// When to look at the list of lives on air again.
fn next_look(following: bool, on_air: Option<bool>) -> Duration {
    if following || on_air == Some(true) {
        LIST_EVERY
    } else if on_air == Some(false) {
        LIST_OFF_AIR
    } else {
        LIST_IDLE
    }
}

/// A room ended for having no new numbers comes back while it is still on the list after this
/// long (a small live with nothing new for a while, a dashboard that was logged out).
const QUIET_REOPEN: Duration = Duration::from_secs(1200);

/// What one read of the list of lives on air means for the rooms followed.
#[derive(Debug, Default)]
struct ListPlan {
    /// Each open room's misses now.
    missed: Vec<(String, u32)>,
    /// Rooms over, and why.
    end: Vec<(String, &'static str)>,
    /// Lives to start following, in the list's order.
    open: Vec<Live>,
}

/// `followed`: the list's lives of followed channels, in its order. `open`: rooms followed now
/// (room, channel, misses so far). `quiet`: rooms ended for having no new numbers, and when.
fn plan_list(
    followed: &[Live],
    open: &[(String, String, u32)],
    quiet: &HashMap<String, Instant>,
    on_air: &dyn Fn(&str) -> Option<bool>,
    now: Instant,
) -> ListPlan {
    let mut plan = ListPlan::default();
    // Another room of the same channel on the list: its live started again.
    let other = |handle: &str, room: &str| {
        followed
            .iter()
            .any(|l| same_channel(&l.handle, handle) && l.room != room)
    };
    for (room, handle, missed) in open {
        let listed = followed.iter().any(|l| l.room == *room);
        let restarted = !listed && other(handle, room);
        // Not on the list, but the live helper sees the channel on air: the list may be short
        // or late; not a miss.
        let excused = !listed && !restarted && on_air(handle) == Some(true);
        let m = if listed || excused { 0 } else { missed + 1 };
        plan.missed.push((room.clone(), m));
        if restarted {
            plan.end
                .push((room.clone(), "the channel's live started again"));
        } else if m >= GONE_AFTER {
            plan.end
                .push((room.clone(), "not on the list of lives on air"));
        }
    }
    let staying = open.len() - plan.end.len();
    for l in followed {
        if staying + plan.open.len() >= MOST {
            break;
        }
        if open.iter().any(|o| o.0 == l.room) || plan.open.iter().any(|o| o.room == l.room) {
            continue;
        }
        if let Some(at) = quiet.get(&l.room) {
            let back = !other(&l.handle, &l.room)
                && (on_air(&l.handle) == Some(true)
                    || now.saturating_duration_since(*at) >= QUIET_REOPEN);
            if !back {
                continue;
            }
        }
        plan.open.push(l.clone());
    }
    plan
}

/// The rooms followed now, for the page.
fn set_following(rooms: &HashMap<String, Room>) {
    status().following = rooms
        .values()
        .map(|r| (r.live.handle.clone(), r.live.room.clone()))
        .collect();
}

fn same_channel(a: &str, b: &str) -> bool {
    a.trim_start_matches('@')
        .eq_ignore_ascii_case(b.trim_start_matches('@'))
}

/// Writes that a room's live ended and lets go of it.
fn end_room(r: Room, why: &str) {
    phang_log::log!(
        "sales: @{} room {} ended ({why})",
        r.live.handle,
        r.live.room
    );
    append(
        &r.book.path,
        &json!({"k": "end", "at": now_ms(), "seen": r.book.looked}),
    );
    r.stop.store(true, Ordering::SeqCst);
    let _ = r.window.destroy();
}

/// The loop: started once with the app; does nothing while no channel is followed.
pub async fn run_loop(app: AppHandle, shell: Arc<Shell>) {
    // The hidden list of lives on air (opened for one look, then closed).
    let mut list: Option<WebviewWindow> = None;
    let mut list_open_since: Option<Instant> = None;
    let mut next_list = Instant::now();
    // The window the seller logs in in: opened when they ask, or have just switched a channel on.
    let mut login: Option<WebviewWindow> = None;
    let mut login_at_once = false;
    let mut partner_id = String::new();
    let mut rooms: HashMap<String, Room> = HashMap::new();
    let mut said_login = false;
    let mut said_no_partner = false;
    // Whether a followed channel was on air at the last look (to look at the list as it starts).
    let mut was_on_air = false;
    // Whether lives on air are known (read at least once, or a login is needed): before that,
    // "no room followed" may just mean not looked yet, and kept sound waits.
    let mut known = false;
    // Rooms ended for having no new numbers: a list that still shows them (it lags) does not
    // open them again unless the live helper sees the channel on air.
    let mut quiet_ended: HashMap<String, Instant> = HashMap::new();
    // When Partner Center last showed it is logged in (a dashboard sent to the login page goes
    // back to its live after that).
    let mut logged_in_at: Option<Instant> = None;
    // The dashboard the seller opened to look at, if still open.
    let mut seen: Option<WebviewWindow> = None;
    // A live that is over being read again, when to look for the next one, and those that could
    // not be read: when that was last, and how many times.
    let mut again: Option<Reading> = None;
    let mut next_again = Instant::now();
    let mut tried: HashMap<String, (Instant, u32)> = HashMap::new();
    loop {
        tokio::select! {
            () = tokio::time::sleep(EVERY) => {}
            () = WAKE.notified() => {}
        }
        if shell.quitting.load(Ordering::SeqCst) {
            for r in rooms.values() {
                r.stop.store(true, Ordering::SeqCst);
            }
            return;
        }
        phang_native::speech::close_idle(audio::IDLE);
        // What the seller asked for, whether or not a channel is followed.
        if let Some(room) = lock_open().take() {
            let url = if partner_id.is_empty() {
                Url::parse(LIST_URL).ok()
            } else {
                dashboard_url(&room, &partner_id)
            };
            if let Some(u) = url {
                match seen.as_ref().filter(|w| w.is_visible().is_ok()) {
                    Some(w) => {
                        let _ = w.navigate(u);
                        let _ = w.set_focus();
                    }
                    None => {
                        match window(&app, &shell, LIST_PREFIX, u, "LIVE dashboard — ผังไลฟ์", true)
                        {
                            Ok(w) => seen = Some(w),
                            Err(e) => phang_log::log!("sales: dashboard to look at: {e}"),
                        }
                    }
                }
            }
        }
        if LOG_OUT.swap(false, Ordering::SeqCst) {
            // Nothing may use the profile while it is cleared.
            let again = again.take().map(|a| a.window);
            for w in [list.take(), login.take(), seen.take(), again]
                .into_iter()
                .flatten()
            {
                let _ = w.destroy();
            }
            list_open_since = None;
            for (_, r) in rooms.drain() {
                end_room(r, "the seller logged out of Partner Center");
            }
            set_following(&rooms);
            crate::login::clear_profile(&app, &shell, ids::profile_id(PROFILE)).await;
            phang_log::log!("sales: logged out of Partner Center");
            partner_id.clear();
            logged_in_at = None;
            quiet_ended.clear();
            login_at_once = false;
            // The next look says a login is needed; known already.
            note_login(&shell.data_dir, false);
            status().listed_at = 0;
            said_login = true;
            known = true;
            next_list = Instant::now() + LOGIN_RETRY;
        }
        if SHOW.swap(false, Ordering::SeqCst) {
            match login.as_ref().filter(|w| w.is_visible().is_ok()) {
                Some(w) => {
                    let _ = w.set_focus();
                }
                None => {
                    if let Some(w) = list.take() {
                        let _ = w.destroy();
                    }
                    list_open_since = None;
                    login = login_window(&app, &shell);
                }
            }
        }
        if let Some(w) = login.clone() {
            if w.is_visible().is_err() {
                // Closed: look whether they logged in. If not, nothing opens again by itself;
                // the page says a login is needed, with its button.
                login = None;
                next_list = Instant::now();
            } else if let Some(t) = take(&w).await {
                if needs_login(&t) {
                    note_login(&shell.data_dir, false);
                    known = true;
                } else if t.ongoing.is_some() {
                    // The lives on air came: logged in (the address alone may still turn into the
                    // login page once the page's script runs).
                    if !t.partner_id.is_empty() {
                        partner_id = t.partner_id.clone();
                    }
                    said_login = false;
                    note_login(&shell.data_dir, true);
                    logged_in_at = Some(Instant::now());
                    // Rooms let go of meanwhile (their dashboard was on the login page) may come
                    // back.
                    quiet_ended.clear();
                    phang_log::log!("sales: logged in to Partner Center");
                    let _ = w.destroy();
                    login = None;
                    next_list = Instant::now();
                }
            }
        }
        let settings = Settings::load(&shell.data_dir);
        if settings.handles.is_empty() {
            if let Some(w) = list.take() {
                let _ = w.destroy();
            }
            list_open_since = None;
            next_list = Instant::now();
            if let Some(a) = again.take() {
                let _ = a.window.destroy();
            }
            for (_, r) in rooms.drain() {
                end_room(r, "no channel is followed");
            }
            {
                let mut st = status();
                st.listed_at = 0;
                st.login = false;
                st.following.clear();
            }
            known = false;
            audio::LIVE_NOW.store(false, Ordering::SeqCst);
            audio::catch_up_soon(&shell);
            continue;
        }
        if SWITCHED_ON.swap(false, Ordering::SeqCst) {
            next_list = Instant::now();
            login_at_once = login.is_none();
        }
        // A channel switched off: its rooms stop now.
        let unfollowed: Vec<String> = rooms
            .iter()
            .filter(|(_, r)| !settings.follows(&r.live.handle))
            .map(|(k, _)| k.clone())
            .collect();
        for k in unfollowed {
            if let Some(r) = rooms.remove(&k) {
                end_room(r, "the seller stopped following the channel");
            }
        }
        let on_air = followed_on_air(&shell, &settings.handles);
        if on_air == Some(true) && !was_on_air && rooms.is_empty() {
            // A followed channel just went on air (the live helper saw it): look now.
            next_list = next_list.min(Instant::now());
        }
        was_on_air = on_air == Some(true);
        // The list of lives on air: a fresh hidden window for each look, closed once read.
        // (Loading the page again in the same window gave no lives, tried 2026-12-21.)
        if list.is_none() && login.is_none() && Instant::now() >= next_list {
            match Url::parse(LIST_URL)
                .map_err(|e| e.to_string())
                .and_then(|u| {
                    window(
                        &app,
                        &shell,
                        LIST_PREFIX,
                        u,
                        "Partner Center — ไลฟ์ที่กำลังออนแอร์",
                        false,
                    )
                }) {
                Ok(w) => {
                    list = Some(w);
                    list_open_since = Some(Instant::now());
                }
                Err(e) => {
                    phang_log::log!("sales: list window: {e}");
                    // Not knowable now: kept sound is not held back for it.
                    known = true;
                }
            }
            next_list = Instant::now() + next_look(!rooms.is_empty(), on_air);
        }
        if let Some(w) = list.clone() {
            let t = take(&w).await;
            if let Some(t) = &t
                && !t.partner_id.is_empty()
            {
                partner_id = t.partner_id.clone();
            }
            let waited = list_open_since.is_some_and(|at| at.elapsed() >= LIST_WAIT);
            match t {
                Some(t) if needs_login(&t) => {
                    note_login(&shell.data_dir, false);
                    known = true;
                    if !said_login {
                        said_login = true;
                        phang_log::log!("sales: Partner Center asks to log in ({})", t.path);
                    }
                    let _ = w.destroy();
                    list = None;
                    list_open_since = None;
                    next_list = Instant::now() + LOGIN_RETRY;
                    if std::mem::take(&mut login_at_once) {
                        login = login_window(&app, &shell);
                    }
                }
                Some(Taken {
                    ongoing: Some(o), ..
                }) => {
                    known = true;
                    said_login = false;
                    login_at_once = false;
                    note_login(&shell.data_dir, true);
                    logged_in_at = Some(Instant::now());
                    // Every followed live on the list (the most followed at once applies only
                    // to opening, so a room further down the list is not taken for over).
                    let wanted: Vec<Live> = o
                        .lives
                        .iter()
                        .filter(|l| !l.room.is_empty() && settings.follows(&l.handle))
                        .cloned()
                        .collect();
                    phang_log::log!(
                        "sales: {} lives on air, following {} ({})",
                        o.lives.len(),
                        wanted.len().min(MOST),
                        wanted
                            .iter()
                            .map(|l| format!("@{} {}", l.handle, l.room))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    let open: Vec<(String, String, u32)> = rooms
                        .values()
                        .map(|r| (r.live.room.clone(), r.live.handle.clone(), r.missed))
                        .collect();
                    let plan = plan_list(
                        &wanted,
                        &open,
                        &quiet_ended,
                        &|h| channel_on_air(&shell, h),
                        Instant::now(),
                    );
                    for (room, missed) in &plan.missed {
                        if let Some(r) = rooms.get_mut(room) {
                            r.missed = *missed;
                        }
                    }
                    for (room, why) in &plan.end {
                        if let Some(r) = rooms.remove(room) {
                            end_room(r, why);
                        }
                    }
                    if partner_id.is_empty() && !plan.open.is_empty() && !said_no_partner {
                        said_no_partner = true;
                        phang_log::log!(
                            "sales: Partner Center gave no partner id yet: the dashboards wait"
                        );
                    }
                    quiet_ended.retain(|room, _| wanted.iter().any(|l| l.room == *room));
                    for l in &plan.open {
                        if partner_id.is_empty() {
                            break;
                        }
                        let Some(u) = dashboard_url(&l.room, &partner_id) else {
                            continue;
                        };
                        match window(
                            &app,
                            &shell,
                            ROOM_PREFIX,
                            u,
                            &format!("LIVE dashboard — @{}", l.handle),
                            false,
                        ) {
                            Ok(win) => {
                                phang_log::log!("sales: following @{} room {}", l.handle, l.room);
                                quiet_ended.remove(&l.room);
                                let stop = Arc::new(AtomicBool::new(false));
                                let book = Book::open(&shell.data_dir, l);
                                tauri::async_runtime::spawn(audio::follow(
                                    app.clone(),
                                    Arc::clone(&shell),
                                    l.clone(),
                                    book.path.clone(),
                                    Arc::clone(&stop),
                                ));
                                rooms.insert(
                                    l.room.clone(),
                                    Room {
                                        live: l.clone(),
                                        window: win,
                                        book,
                                        missed: 0,
                                        stop,
                                        said_keys: false,
                                        changed_at: Instant::now(),
                                        on_login_since: None,
                                    },
                                );
                            }
                            Err(e) => phang_log::log!("sales: dashboard window: {e}"),
                        }
                    }
                    status().listed_at = now_ms();
                    set_following(&rooms);
                    // The list page plays every live's video: close it until the next look.
                    let _ = w.destroy();
                    list = None;
                    list_open_since = None;
                    next_list =
                        Instant::now() + next_look(!rooms.is_empty() || !wanted.is_empty(), on_air);
                }
                t if waited => {
                    // Loaded but gave no lives within LIST_WAIT: say what it shows, and close it
                    // until the next look.
                    let what = t
                        .map(|t| format!("{}{}", t.host, t.path))
                        .unwrap_or_else(|| "no answer".to_string());
                    phang_log::log!("sales: the list page gave no lives within a minute ({what})");
                    // Not knowable now: kept sound is not held back for it.
                    known = true;
                    login_at_once = false;
                    let _ = w.destroy();
                    list = None;
                    list_open_since = None;
                }
                _ => {}
            }
        }
        // A live of a followed channel may be on (the helper sees it before the list does):
        // kept sound waits.
        let live_now = !rooms.is_empty() || !known || on_air == Some(true);
        audio::LIVE_NOW.store(live_now, Ordering::SeqCst);
        if !live_now {
            audio::catch_up_soon(&shell);
        }
        // A live that is over, read once more: one at a time, and not while another page loads.
        if let Some(mut a) = again.take() {
            let t = take(&a.window).await;
            let login_needed = t.as_ref().is_some_and(needs_login);
            match t {
                Some(_) if login_needed => note_login(&shell.data_dir, false),
                Some(t) => a.got.note(t),
                None => {}
            }
            if a.got.whole() || login_needed || a.since.elapsed() >= LIST_WAIT {
                let line = a.got.line(now_ms()).filter(|_| !login_needed);
                match line {
                    // Deleted by the seller meanwhile: it stays deleted.
                    Some(line) if a.path.exists() => {
                        append(&a.path, &line);
                        tried.remove(&a.room);
                        phang_log::log!("sales: @{} room {} read again", a.handle, a.room);
                    }
                    Some(_) => {}
                    None => {
                        phang_log::log!(
                            "sales: @{} room {} could not be read again (login {login_needed}, over {}, gmv {:?})",
                            a.handle,
                            a.room,
                            a.got.over,
                            a.got.gmv
                        );
                        if !login_needed {
                            let n = tried.get(&a.room).map_or(0, |t| t.1) + 1;
                            tried.insert(a.room.clone(), (Instant::now(), n));
                        }
                        next_again = Instant::now() + AGAIN_EVERY;
                    }
                }
                let _ = a.window.destroy();
            } else {
                again = Some(a);
            }
        } else if list.is_none()
            && login.is_none()
            && logged_in_at.is_some()
            && !status().login
            && !partner_id.is_empty()
            && Instant::now() >= next_again
        {
            let (dir, handles) = (shell.data_dir.clone(), settings.handles.clone());
            let following: Vec<(String, String)> = rooms
                .values()
                .map(|r| (r.live.handle.clone(), r.live.room.clone()))
                .collect();
            let skip: Vec<String> = tried
                .iter()
                .filter(|(_, (at, n))| at.elapsed() < retry_after(*n))
                .map(|(room, _)| room.clone())
                .collect();
            let found = tauri::async_runtime::spawn_blocking(move || {
                to_read_again(&dir, &handles, &following, &skip, now_ms())
            })
            .await
            .ok()
            .flatten();
            match found.and_then(|l| Some((dashboard_url(&l.room, &partner_id)?, l))) {
                Some((u, l)) => {
                    let title = format!("LIVE dashboard — @{}", l.handle);
                    match window(&app, &shell, ROOM_PREFIX, u, &title, false) {
                        Ok(window) => {
                            again = Some(Reading {
                                path: live_file(&shell.data_dir, &l.handle, &l.room),
                                handle: l.handle,
                                room: l.room,
                                window,
                                since: Instant::now(),
                                got: Again::default(),
                            });
                        }
                        Err(e) => {
                            phang_log::log!("sales: dashboard to read again: {e}");
                            next_again = Instant::now() + AGAIN_EVERY;
                        }
                    }
                }
                None => next_again = Instant::now() + AGAIN_EVERY,
            }
        }
        let mut quiet: Vec<String> = Vec::new();
        // The newest room of each channel: only it may be excused by the helper's "on air".
        let newest: HashMap<String, String> = {
            let mut m: HashMap<String, (i64, String)> = HashMap::new();
            for r in rooms.values() {
                let h = r.live.handle.trim_start_matches('@').to_lowercase();
                let e = m.entry(h).or_insert((i64::MIN, String::new()));
                // Ties (no start time): the larger room id, the same every pass.
                if (r.live.start, r.live.room.as_str()) > (e.0, e.1.as_str()) {
                    *e = (r.live.start, r.live.room.clone());
                }
            }
            m.into_iter().map(|(h, (_, room))| (h, room)).collect()
        };
        for (k, r) in rooms.iter_mut() {
            match take(&r.window).await {
                Some(t) if needs_login(&t) => {
                    note_login(&shell.data_dir, false);
                    let since = *r.on_login_since.get_or_insert_with(Instant::now);
                    // Logged in again since: back to its live's dashboard.
                    if logged_in_at.is_some_and(|l| l > since)
                        && let Some(u) = dashboard_url(&r.live.room, &partner_id)
                    {
                        phang_log::log!("sales: room {} back to its dashboard", r.live.room);
                        let _ = r.window.navigate(u);
                        r.on_login_since = None;
                    }
                }
                Some(t) => {
                    r.on_login_since = None;
                    if !r.said_keys && !t.core_keys.is_empty() {
                        r.said_keys = true;
                        phang_log::log!(
                            "sales: room {} stats fields: {}",
                            r.live.room,
                            t.core_keys
                        );
                    }
                    let n = r.book.note(&t);
                    if n.wrote {
                        r.changed_at = Instant::now();
                    }
                    if n.sold > 0 {
                        phang_log::log!(
                            "sales: @{} {} product(s) sold more",
                            r.live.handle,
                            n.sold
                        );
                    }
                }
                None => {}
            }
            // Nothing new (not even the viewers) for this long, and the helper does not see it
            // on air: over, even if the list could not be read (logged out, not loading).
            let h = r.live.handle.trim_start_matches('@').to_lowercase();
            let excused = newest.get(&h) == Some(&r.live.room)
                && channel_on_air(&shell, &r.live.handle) == Some(true);
            if r.changed_at.elapsed() >= QUIET_END && !excused {
                quiet.push(k.clone());
            }
        }
        for k in quiet {
            if let Some(r) = rooms.remove(&k) {
                quiet_ended.insert(r.live.room.clone(), Instant::now());
                end_room(r, "no new numbers for 10 minutes");
            }
        }
        set_following(&rooms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(v: Value) -> Taken {
        parse_taken(&v).unwrap()
    }

    #[test]
    fn lines_written_at_the_same_time_stay_whole() {
        let dir = std::env::temp_dir().join(format!("phang-whole-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("a.jsonl");
        std::thread::scope(|s| {
            for who in 0..4 {
                let path = &path;
                s.spawn(move || {
                    for n in 0..200 {
                        append(
                            path,
                            &json!({"k": "said", "who": who, "n": n, "text": "ลดราคา \"วันนี้\""}),
                        );
                    }
                });
            }
        });
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 800);
        assert!(
            text.lines()
                .all(|l| serde_json::from_str::<Value>(l).is_ok())
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn writes_only_what_changed() {
        let dir = std::env::temp_dir().join(format!("phang-sales-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let live = Live {
            room: "77".into(),
            handle: "@Shop".into(),
            start: 100,
        };
        let mut b = Book::open(&dir, &live);
        assert!(b.path.ends_with("sales/shop-77.jsonl"));
        let first = taken(json!({"host": HOST, "path": "/workbench/live/overview",
            "products": {"at": 1, "list": [["a", "iPad", 2, 100.0, 1], ["b", "POCO", 0, 0.0, 0]]},
            "pins": {"list": [[10, null, "a", "iPad"]]},
            "core": {"at": 1, "gmv": 100.0, "viewers": 5}}));
        assert_eq!(b.note(&first).sold, 0);
        let second = taken(json!({"host": HOST, "path": "/x",
            "products": {"at": 2, "list": [["a", "iPad", 2, 100.0, 1], ["b", "POCO", 1, 12973.0, 1]]},
            "pins": {"list": [[10, 20, "a", "iPad"], [20, null, "c", "S26"]]},
            "core": {"at": 2, "gmv": 13073.0, "viewers": 5}}));
        assert_eq!(b.note(&second).sold, 1);
        let same = b.note(&second);
        assert_eq!((same.sold, same.wrote), (0, false));
        let text = fs::read_to_string(&b.path).unwrap();
        let kinds: Vec<String> = text
            .lines()
            .map(|l| {
                serde_json::from_str::<Value>(l).unwrap()["k"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "live", "base", "pin", "core", "sold", "unpin", "pin", "core"
            ]
        );
        assert!(text.contains(r#""gmv":12973.0"#));
        // Opened again: the same pins are not written twice.
        let mut again = Book::open(&dir, &live);
        again.note(&second);
        let pins = fs::read_to_string(&b.path)
            .unwrap()
            .matches(r#""k":"pin""#)
            .count();
        assert_eq!(pins, 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn login_and_urls() {
        assert!(needs_login(&taken(
            json!({"host": "partner.tiktokshop.com", "path": "/account/login"})
        )));
        assert!(needs_login(&taken(
            json!({"host": "www.tiktok.com", "path": "/"})
        )));
        assert!(!needs_login(&taken(
            json!({"host": HOST, "path": "/compass/creator-service/live"})
        )));
        assert!(!needs_login(&taken(json!({"host": "", "path": "blank"}))));
        assert_eq!(
            dashboard_url("123", "9").unwrap().as_str(),
            "https://partner.tiktokshop.com/workbench/live/overview?room_id=123&region=TH&biz_role=2&partner_id=9"
        );
        assert!(dashboard_url("12a", "9").is_none());
        let s = Settings {
            handles: vec!["@SomeShop".into()],
            ..Settings::default()
        };
        assert!(s.follows("someshop"));
        assert!(!s.follows("other"));
    }

    #[test]
    fn odd_page_data_keeps_the_rest() {
        // A pin time as a float or a string, a start in ms: still read.
        let t = taken(json!({"host": HOST, "path": "/workbench/live/overview",
            "pins": {"list": [[1.0e9, "1000000010", "a", "iPad"]]},
            "ongoing": {"lives": [{"room": "7", "handle": "x", "start": 1_797_839_994_000_i64}]},
            "core": {"at": 5, "gmv": 10.0, "viewers": null}}));
        let pins = t.pins.unwrap();
        assert_eq!(pins.list[0].0, 1_000_000_000);
        assert_eq!(pins.list[0].1, Some(1_000_000_010));
        assert_eq!(to_ms(t.ongoing.unwrap().lives[0].start), 1_797_839_994_000);
        assert_eq!(to_ms(1_797_839_994), 1_797_839_994_000);
        // One part in a shape it cannot read: only that part is left out.
        let t = taken(json!({"host": HOST, "path": "/p", "pins": {"list": "nope"},
            "core": {"at": 5, "gmv": 10.0, "viewers": 3}}));
        assert!(t.pins.is_none());
        assert_eq!(t.core.unwrap().gmv, Some(10.0));
        assert!(parse_taken(&Value::Null).is_none());
    }

    #[test]
    fn late_products_and_counts_that_go_down() {
        let dir = std::env::temp_dir().join(format!("phang-sales-late-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let live = Live {
            room: "78".into(),
            handle: "shop".into(),
            start: 100,
        };
        let mut b = Book::open(&dir, &live);
        let at = |n: i64, list: Value| {
            taken(json!({"host": HOST, "path": "/x", "products": {"at": n, "list": list}}))
        };
        b.note(&at(1, json!([["a", "iPad", 2, 100.0, 0]])));
        // "b" shows up later with 5 sold before: its base, not a sale now.
        assert_eq!(
            b.note(&at(
                2,
                json!([["a", "iPad", 2, 100.0, 0], ["b", "Case", 5, 50.0, 0]])
            ))
            .sold,
            0
        );
        // "a" wobbles 2 → 1 → 2: no sale; then 3: one.
        assert_eq!(b.note(&at(3, json!([["a", "iPad", 1, 50.0, 0]]))).sold, 0);
        assert_eq!(b.note(&at(4, json!([["a", "iPad", 2, 100.0, 0]]))).sold, 0);
        assert_eq!(
            b.note(&at(
                5,
                json!([["a", "iPad", 3, 150.0, 0], ["b", "Case", 6, 60.0, 0]])
            ))
            .sold,
            2
        );
        let text = fs::read_to_string(&b.path).unwrap();
        assert_eq!(text.matches(r#""k":"sold""#).count(), 2);
        assert!(text.contains(r#""n":1.0"#));
        // What each had sold when first seen is kept.
        let l = moments::read(&b.path, &[]).unwrap();
        assert_eq!(l.gmv, 60.0);
        assert!(text.contains(r#""had":[["a","iPad",2.0,100.0]]"#));
        assert_eq!(text.matches(r#""k":"had""#).count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_live_is_read_again_after_an_hour_and_the_next_morning() {
        use chrono::{Local, NaiveDate};
        let t = |d: u32, h: u32, m: u32| {
            let day = NaiveDate::from_ymd_opt(2027, 1, d).unwrap();
            let at = day.and_hms_opt(h, m, 0).unwrap();
            at.and_local_timezone(Local)
                .earliest()
                .unwrap()
                .timestamp_millis()
        };
        let over = t(10, 22, 0);
        assert_eq!(again_at(over, 0), Some(t(10, 23, 0)));
        assert_eq!(again_at(over, t(10, 23, 1)), Some(t(11, 8, 0)));
        assert_eq!(again_at(over, t(11, 8, 1)), None);
        // The app was closed until noon: once is enough.
        assert_eq!(again_at(over, t(11, 12, 0)), None);
        // One that cannot be read is left alone for longer each time.
        let hours: Vec<u64> = [1, 2, 3, 20]
            .map(|n| retry_after(n).as_secs() / 3600)
            .into();
        assert_eq!(hours, [1, 2, 4, 128]);
        // Over after midnight: that day's morning. Shortly before it: the next day's.
        assert_eq!(again_at(t(11, 0, 30), t(11, 2, 0)), Some(t(11, 8, 0)));
        assert_eq!(again_at(t(11, 5, 0), t(11, 6, 30)), Some(t(12, 8, 0)));
    }

    #[test]
    fn which_live_is_read_again() {
        let dir = std::env::temp_dir().join(format!("phang-sales-again-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (now, hour) = (now_ms(), 60 * 60_000);
        let kept = |room: &str, over: i64, more: &[Value]| {
            let p = live_file(&dir, "shop", room);
            append(
                &p,
                &json!({"k": "live", "handle": "shop", "room": room, "start": over - hour, "at": over - hour}),
            );
            append(
                &p,
                &json!({"k": "core", "at": over, "gmv": 100.0, "viewers": 3}),
            );
            for m in more {
                append(&p, m);
            }
        };
        let end = |over: i64| json!({"k": "end", "at": over + 180_000, "seen": over});
        kept("1", now - 2 * hour, &[end(now - 2 * hour)]);
        // Not an hour ago; too long ago; read again already, and the morning is still to come.
        kept("2", now - hour / 2, &[end(now - hour / 2)]);
        kept("3", now - 8 * 24 * hour, &[end(now - 8 * 24 * hour)]);
        let read = json!({"k": "later", "at": now - 2 * hour, "over": now - 4 * hour, "gmv": 120.0, "products": []});
        kept("4", now - 4 * hour, &[end(now - 4 * hour), read]);
        // The app was closed as this one ended: no `end`.
        kept("5", now - 3 * hour, &[]);
        let shop = ["shop".to_string()];
        let find = |following: &[(String, String)], tried: &[&str]| {
            let tried: Vec<String> = tried.iter().map(|r| (*r).to_string()).collect();
            to_read_again(&dir, &shop, following, &tried, now).map(|l| l.room)
        };
        assert_eq!(find(&[], &[]).as_deref(), Some("5"));
        assert_eq!(find(&[], &["5"]).as_deref(), Some("1"));
        assert_eq!(find(&[], &["1", "5"]), None);
        // On air again (or still): not now.
        let on = [("shop".to_string(), "5".to_string())];
        assert_eq!(find(&on, &["1"]), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_live_read_again_says_it_is_over() {
        let mut a = Again::default();
        a.note(taken(
            json!({"host": HOST, "path": "/workbench/live/overview",
            "core": {"at": 1, "gmv": 120.5, "viewers": 0}, "info": {"at": 1, "over": 0}}),
        ));
        // Still on air, or the page did not say.
        assert!(!a.whole() && a.line(9).is_none());
        a.note(taken(
            json!({"host": HOST, "path": "/workbench/live/overview",
            "info": {"at": 2, "over": 1_797_865_245},
            "products": {"at": 2, "list": [["a", "iPad", 2, 100.5, 0], ["b", "Case", 0, 0.0, 3]]}}),
        ));
        assert!(a.whole());
        assert_eq!(
            a.line(9).unwrap(),
            json!({"k": "later", "at": 9, "over": 1_797_865_245_000_i64, "gmv": 120.5,
                "products": [["a", "iPad", 2.0, 100.5]]})
        );
    }

    #[test]
    fn how_often_the_list_is_read() {
        assert_eq!(next_look(true, None), LIST_EVERY);
        assert_eq!(next_look(false, Some(true)), LIST_EVERY);
        assert_eq!(next_look(false, None), LIST_IDLE);
        assert_eq!(next_look(false, Some(false)), LIST_OFF_AIR);
    }

    #[test]
    fn what_a_list_read_does() {
        let live = |h: &str, r: &str| Live {
            room: r.into(),
            handle: h.into(),
            start: 0,
        };
        let open = |r: &str, h: &str, m: u32| (r.to_string(), h.to_string(), m);
        let now = Instant::now();
        let none = HashMap::new();
        let off = |_: &str| Some(false);
        let on = |_: &str| Some(true);
        // Listed: kept, no miss. A new followed live: opened.
        let p = plan_list(
            &[live("a", "1"), live("b", "2")],
            &[open("1", "a", 1)],
            &none,
            &off,
            now,
        );
        assert_eq!(p.missed, [("1".to_string(), 0)]);
        assert!(p.end.is_empty());
        assert_eq!(p.open.len(), 1);
        assert_eq!(p.open[0].room, "2");
        // Not listed twice: over; while the helper sees it on air: not a miss.
        let p = plan_list(&[], &[open("1", "a", 1)], &none, &off, now);
        assert_eq!(p.end.len(), 1);
        let p = plan_list(&[], &[open("1", "a", 1)], &none, &on, now);
        assert_eq!((p.missed[0].1, p.end.len()), (0, 0));
        // The live started again (another room of the channel listed): the old room is over at
        // once, even with the helper saying on air, and the new one opens.
        let p = plan_list(&[live("a", "9")], &[open("1", "a", 0)], &none, &on, now);
        assert_eq!(p.end.len(), 1);
        assert_eq!(p.open[0].room, "9");
        // At most MOST open; a fourth listed live does not count as a miss for the others.
        let four = [
            live("a", "1"),
            live("b", "2"),
            live("c", "3"),
            live("d", "4"),
        ];
        let p = plan_list(&four, &[open("4", "d", 0)], &none, &off, now);
        assert_eq!(p.open.len(), MOST - 1);
        assert_eq!(p.missed, [("4".to_string(), 0)]);
        // Ended for no new numbers: back only when the helper sees it on air, or after a while,
        // and never while another room of the channel is listed.
        let mut quiet = HashMap::new();
        quiet.insert("1".to_string(), now);
        assert!(
            plan_list(&[live("a", "1")], &[], &quiet, &off, now)
                .open
                .is_empty()
        );
        assert_eq!(
            plan_list(&[live("a", "1")], &[], &quiet, &on, now)
                .open
                .len(),
            1
        );
        let later = now + QUIET_REOPEN;
        assert_eq!(
            plan_list(&[live("a", "1")], &[], &quiet, &off, later)
                .open
                .len(),
            1
        );
        let both = [live("a", "1"), live("a", "9")];
        let p = plan_list(&both, &[open("9", "a", 0)], &quiet, &on, later);
        assert!(p.open.is_empty());
    }
}
