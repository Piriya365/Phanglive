//! What a live was like, ready when it ends: how long it was, when the comments came, and what the
//! customers asked about. `hosts.rs` adds who was on camera.
//!
//! Written down while the live is on ([`run_loop`]), so it is there whether the live ended by
//! itself, the app was closed or the computer went off. One file a live, on this computer only:
//! `<data>/recaps/<live>.jsonl`, first a line about the live, then one for each comment (the text
//! and when; not who, only a mark that tells the same person again), for how many watched (what
//! TikTok's live data says, while it comes) and for how far it has come.
//!
//! What was asked is told from words in the comment ([`TOPICS`]); nothing is sent anywhere.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app::{Shell, lock};
use crate::{cloud, onair};

pub const DIR: &str = "recaps";
const EVERY: Duration = Duration::from_secs(10);
/// Nothing new for this long (ms): the live is over.
const OVER: i64 = 150_000;
/// Shorter than this (ms) with no comments: not worth a card.
const SHORTEST: i64 = 60_000;
/// At most this many bars, each one of these many minutes.
const BARS: i64 = 24;
const STEPS: [i64; 6] = [5, 10, 15, 30, 60, 120];
const MINUTE: i64 = 60_000;
/// Fewer comments in the best stretch than this say nothing about it.
const PEAK: usize = 3;
const EXAMPLES: usize = 2;
/// Questions shown while the live is on: from the last this many ms, newest first, at most
/// [`QUESTIONS`].
const ASKED_WITHIN: i64 = 30 * MINUTE;
const QUESTIONS: usize = 30;
/// Fewer watching than this lost between two bars says nothing about it.
const DROP: i64 = 5;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Head {
    handle: String,
    key: String,
    /// When it began, as far as the app knows (ms).
    from: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum Line {
    Comment {
        k: String,
        at: i64,
        /// The same for everything one person wrote.
        u: String,
        t: String,
    },
    /// It was still on then.
    On { to: i64 },
    /// How many watched then.
    Watching { at: i64, v: i64 },
}

#[derive(Clone, Debug, Serialize)]
pub struct Bar {
    pub t: i64,
    pub n: usize,
    /// How many watched on average, when the live data said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v: Option<i64>,
}

/// How many watched the live.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Watched {
    pub most: i64,
    pub most_at: i64,
    pub average: i64,
}

/// A comment that asks something, for the list while the live is on.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Question {
    pub k: String,
    pub at: i64,
    pub t: String,
    pub topics: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Topic {
    pub key: &'static str,
    pub n: usize,
    pub examples: Vec<String>,
}

/// One live, for the page.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recap {
    pub live: String,
    #[serde(skip)]
    pub handle: String,
    pub from: i64,
    pub to: i64,
    /// Still going on.
    pub on: bool,
    pub comments: usize,
    /// How many people wrote them.
    pub writers: usize,
    /// Minutes a bar.
    pub step: i64,
    pub bars: Vec<Bar>,
    /// The stretch with the most comments.
    pub peak: Option<[i64; 2]>,
    pub topics: Vec<Topic>,
    /// Comments a minute, the whole live.
    pub per_minute: f64,
    /// When the live data said how many watched.
    pub watched: Option<Watched>,
    /// The stretch that lost the most of those watching.
    pub drop: Option<[i64; 2]>,
    /// While it is on: what was asked lately, newest first.
    pub questions: Vec<Question>,
    /// When each comment came, in order (for who was on camera then).
    #[serde(skip)]
    pub times: Vec<i64>,
    /// How many watched, when.
    #[serde(skip)]
    pub watching: Vec<(i64, i64)>,
}

/// What it was like while someone was on camera (`spans`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct While {
    pub comments: usize,
    pub per_minute: f64,
    /// How many watched on average, when the live data said.
    pub watching: Option<i64>,
    /// Comments a minute for every 100 watching.
    pub per_hundred: Option<f64>,
}

impl Recap {
    pub fn during(&self, spans: &[[i64; 2]]) -> While {
        let inside = |t: i64| spans.iter().any(|[a, b]| (*a..*b).contains(&t));
        let ms: i64 = spans.iter().map(|[a, b]| (b - a).max(0)).sum();
        let comments = self.times.iter().filter(|t| inside(**t)).count();
        let v: Vec<i64> = self
            .watching
            .iter()
            .filter(|w| inside(w.0))
            .map(|w| w.1)
            .collect();
        let watching = average(&v);
        let per_minute = rate(comments, ms);
        While {
            comments,
            per_minute,
            watching,
            per_hundred: watching
                .filter(|w| *w > 0)
                .map(|w| round(per_minute * 100.0 / w as f64)),
        }
    }
}

fn average(v: &[i64]) -> Option<i64> {
    let n = i64::try_from(v.len()).ok().filter(|n| *n > 0)?;
    Some((v.iter().sum::<i64>() + n / 2) / n)
}

fn round(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Comments a minute, to one decimal.
fn rate(comments: usize, ms: i64) -> f64 {
    if ms < MINUTE {
        return 0.0;
    }
    round(comments as f64 * MINUTE as f64 / ms as f64)
}

// ---------- what was asked ----------

/// Topics and the words that tell them, in lower case without spaces. A comment can be about
/// several. From what viewers of real lives wrote, with their usual misspellings.
const TOPICS: &[(&str, &[&str])] = &[
    ("basket", &[]), // see `about_basket`
    (
        "price",
        &[
            "ราคา",
            "กี่บาท",
            "ลดอีก",
            "ลดไหม",
            "ลดมั้ย",
            "ลดได้",
            "จะลด",
            "จะรด",
            "ลดเท่า",
            "ลดโหด",
            "ลดบ่อย",
            "ส่วนลด",
            "จัดโปร",
            "โปรโมชั่น",
            "โปรโมชัน",
            "สิทธิลด",
            "สิทธิ์ลด",
            "คูปอง",
            "โค้ด",
            "โค๊ด",
        ],
    ),
    (
        "stock",
        &[
            "มีของ",
            "ของหมด",
            "หมดแล้ว",
            "หมดยัง",
            "เหลือ",
            "เติมของ",
            "เติมไหม",
            "เติมมั้ย",
            "เติมอีก",
            "เติมใหม่",
            "เติมสต",
            "มาเติม",
            "เข้าอีก",
            "เข้าใหม่",
            "เข้าเพิ่ม",
            "เข้าไหม",
            "เข้ามั้ย",
            "สต็อก",
            "สต๊อก",
            "สตอก",
            "พร้อมส่ง",
        ],
    ),
    (
        "choose",
        &[
            "ตัวไหนดี",
            "อันไหนดี",
            "รุ่นไหน",
            "ไหนดี",
            "ต่างกัน",
            "แตกต่าง",
            "แนะนำ",
            "เทียบ",
            "เลือกตัว",
            "เลือกอัน",
            "คุ้มกว่า",
            "ดีกว่า",
            "เชียร์ตัว",
            "ลังเล",
        ],
    ),
    (
        "color",
        &["สีไหน", "สีอะไร", "สีอื่น", "มีสี", "สีไร", "กี่สี", "ไม่มีสี", "เลือกสี"],
    ),
    (
        "size",
        &[
            "ไซส์",
            "ไซซ์",
            "ไซต์",
            "ไซด์",
            "size",
            "รอบอก",
            "รอบเอว",
            "สะโพก",
            "กี่โล",
            "ใส่ได้ไหม",
            "ใส่ได้มั้ย",
        ],
    ),
    (
        "delivery",
        &[
            "กี่วัน",
            "ขนส่ง",
            "ไปรษณีย์",
            "จัดส่ง",
            "ค่าส่ง",
            "ส่งฟรี",
            "ส่งวันไหน",
            "ส่งวันนี้",
            "ส่งเมื่อ",
            "ส่งของ",
            "ส่งไว",
            "ได้ของ",
            "ได้รับของ",
            "ของถึง",
            "ที่อยู่ส่ง",
            "ship",
        ],
    ),
    (
        "warranty",
        &[
            "ประกัน",
            "มือ1",
            "มือหนึ่ง",
            "มือสอง",
            "มือ2",
            "ของแท้",
            "แท้ไหม",
            "แท้มั้ย",
            "เคลม",
        ],
    ),
    (
        "payment",
        &[
            "ผ่อน",
            "บัตร",
            "ปลายทาง",
            "paylater",
            "เงินคืน",
            "0%",
            "โอนเงิน",
            "ชำระ",
            "สลิป",
        ],
    ),
    (
        "trouble",
        &[
            "ซื้อไม่ได้",
            "กดไม่ได้",
            "กดไม่ติด",
            "สั่งไม่ได้",
            "บล็อค",
            "บล็อก",
            "มีรอย",
            "พัง",
            "ทำไงดี",
            "ทำไงครับ",
            "ทำไงคะ",
            "เข้าไม่ได้",
            "ยกเลิก",
        ],
    ),
];

/// "ตะกร้าไหนคะ", "ตก.ไหน", "ตะกร้าเท่าไหร่": which basket, not a comment about basket 3.
fn about_basket(t: &str) -> bool {
    ["ตะกร้า", "ตระกร้า", "ตะกล้า", "ตระกล้า", "ตก.", "ตต."]
        .iter()
        .filter_map(|b| t.find(b).map(|i| &t[i + b.len()..]))
        .any(|after| {
            ["ไหน", "หหน", "ที่เท่า", "เท่า", "อะไร", "ที่อะไร", "เบอร์"]
                .iter()
                .any(|w| after.starts_with(w))
        })
}

/// Lower case without spaces, to compare.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn topics_of(text: &str) -> impl Iterator<Item = &'static str> {
    let t = plain(text);
    TOPICS
        .iter()
        .filter(move |(key, words)| {
            if *key == "basket" {
                about_basket(&t)
            } else {
                words.iter().any(|w| t.contains(w))
            }
        })
        .map(|t| t.0)
}

/// Most asked first, with what was written most often (then: most recently) as examples.
fn topics(comments: &[(i64, String, String)]) -> Vec<Topic> {
    let mut by: BTreeMap<&'static str, Vec<&str>> = BTreeMap::new();
    for (_, _, text) in comments {
        for key in topics_of(text) {
            by.entry(key).or_default().push(text);
        }
    }
    let mut out: Vec<Topic> = by
        .into_iter()
        .map(|(key, texts)| {
            let mut same: HashMap<String, (usize, usize, &str)> = HashMap::new();
            for (i, t) in texts.iter().enumerate() {
                let e = same.entry(plain(t)).or_insert((0, i, t));
                *e = (e.0 + 1, i, t);
            }
            let mut best: Vec<_> = same
                .into_values()
                .filter(|(_, _, t)| (6..=90).contains(&t.chars().count()))
                .collect();
            best.sort_unstable_by_key(|a| std::cmp::Reverse((a.0, a.1)));
            Topic {
                key,
                n: texts.len(),
                examples: best
                    .into_iter()
                    .take(EXAMPLES)
                    .map(|b| b.2.trim().to_string())
                    .collect(),
            }
        })
        .collect();
    out.sort_by_key(|t| std::cmp::Reverse(t.n));
    out
}

/// From when to when (ms), if anything stood out.
type Stretch = Option<[i64; 2]>;

/// The comments and how many watched on one clock; the busiest stretch, and the one that lost the
/// most of those watching.
fn bars(
    times: &[i64],
    watching: &[(i64, i64)],
    from: i64,
    to: i64,
) -> (i64, Vec<Bar>, Stretch, Stretch) {
    let step = STEPS
        .into_iter()
        .find(|s| (to - from) / (s * MINUTE) < BARS)
        .unwrap_or(STEPS[STEPS.len() - 1]);
    let w = step * MINUTE;
    let first = from.div_euclid(w);
    let count = (to - 1).max(from).div_euclid(w) - first + 1;
    let mut out: Vec<Bar> = (0..count.clamp(1, 1000))
        .map(|i| Bar {
            t: (first + i) * w,
            n: 0,
            v: None,
        })
        .collect();
    let at = |t: i64| usize::try_from(t.div_euclid(w) - first).ok();
    for t in times {
        if let Some(b) = at(*t).and_then(|i| out.get_mut(i)) {
            b.n += 1;
        }
    }
    let mut seen: Vec<Vec<i64>> = vec![Vec::new(); out.len()];
    for (t, v) in watching {
        if let Some(s) = at(*t).and_then(|i| seen.get_mut(i)) {
            s.push(*v);
        }
    }
    for (b, s) in out.iter_mut().zip(&seen) {
        b.v = average(s);
    }
    // From one bar that says to the next that says.
    let said: Vec<&Bar> = out.iter().filter(|b| b.v.is_some()).collect();
    let drop = said
        .windows(2)
        .map(|p| (p[0].v.unwrap_or(0) - p[1].v.unwrap_or(0), p[0].t, p[1].t))
        .filter(|(lost, ..)| *lost >= DROP)
        .max_by_key(|(lost, t, _)| (*lost, std::cmp::Reverse(*t)))
        .map(|(_, a, b)| [(a + w / 2).max(from), (b + w / 2).min(to)]);
    let peak = out
        .iter()
        .rev()
        .max_by_key(|b| b.n)
        .filter(|b| b.n >= PEAK)
        .map(|b| [b.t.max(from), (b.t + w).min(to)]);
    (step, out, peak, drop)
}

// ---------- the files ----------

/// A file's first line alone: whose live it is and when it began.
fn head(path: &Path) -> Option<Head> {
    let mut line = String::new();
    BufReader::new(fs::File::open(path).ok()?)
        .read_line(&mut line)
        .ok()?;
    serde_json::from_str(&line).ok()
}

fn read(path: &Path) -> Option<(Head, Vec<Line>)> {
    let text = fs::read_to_string(path).ok()?;
    let mut rows = text.lines();
    let head = serde_json::from_str(rows.next()?).ok()?;
    // A line cut short by a crash is skipped.
    Some((
        head,
        rows.filter_map(|l| serde_json::from_str(l).ok()).collect(),
    ))
}

fn recap(path: &Path, now: i64) -> Option<Recap> {
    let (head, lines) = read(path)?;
    let mut comments: Vec<(i64, String, String)> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    let mut watching: Vec<(i64, i64)> = Vec::new();
    let (mut from, mut to) = (head.from, head.from);
    let mut seen = HashSet::new();
    for l in lines {
        match l {
            Line::Comment { k, at, u, t } => {
                if seen.insert(k.clone()) {
                    from = from.min(at);
                    to = to.max(at);
                    comments.push((at, u, t));
                    keys.push(k);
                }
            }
            Line::On { to: t } => to = to.max(t),
            Line::Watching { at, v } => watching.push((at, v)),
        }
    }
    if comments.is_empty() && to - from < SHORTEST {
        return None;
    }
    let on = now - to < OVER;
    let questions = if on {
        asked(&comments, &keys, to)
    } else {
        Vec::new()
    };
    comments.sort_by_key(|c| c.0);
    watching.sort_unstable();
    let times: Vec<i64> = comments.iter().map(|c| c.0).collect();
    let (step, bars, peak, drop) = bars(&times, &watching, from, to);
    let watched = watching.iter().rev().max_by_key(|w| w.1).map(|m| Watched {
        most: m.1,
        most_at: m.0,
        average: average(&watching.iter().map(|w| w.1).collect::<Vec<_>>()).unwrap_or(0),
    });
    Some(Recap {
        live: path.file_stem()?.to_str()?.to_string(),
        handle: head.handle,
        from,
        to,
        on,
        comments: comments.len(),
        writers: comments.iter().map(|c| &c.1).collect::<HashSet<_>>().len(),
        step,
        bars,
        peak,
        topics: topics(&comments),
        per_minute: rate(comments.len(), to - from),
        watched,
        drop,
        questions,
        times,
        watching,
    })
}

/// What was asked in the last [`ASKED_WITHIN`] before `to`, newest first; the same words from the
/// same person once.
fn asked(comments: &[(i64, String, String)], keys: &[String], to: i64) -> Vec<Question> {
    let mut order: Vec<usize> = (0..comments.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse(comments[*i].0));
    let mut said = HashSet::new();
    order
        .into_iter()
        .filter(|i| comments[*i].0 > to - ASKED_WITHIN)
        .filter_map(|i| {
            let (at, u, t) = &comments[i];
            let topics: Vec<&'static str> = topics_of(t).collect();
            (!topics.is_empty() && said.insert((u.clone(), plain(t)))).then(|| Question {
                k: keys[i].clone(),
                at: *at,
                t: t.trim().to_string(),
                topics,
            })
        })
        .take(QUESTIONS)
        .collect()
}

fn files(data_dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(data_dir.join(DIR))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect()
}

/// A channel's lives, latest first, and whether there are more than `limit`.
pub fn of_channel(data_dir: &Path, handle: &str, limit: usize, now: i64) -> (Vec<Recap>, bool) {
    // A file's first line says whose live it is and when it began: only this channel's latest
    // are read whole.
    let mut mine: Vec<(i64, PathBuf)> = files(data_dir)
        .into_iter()
        .filter_map(|p| {
            let h = head(&p)?;
            h.handle.eq_ignore_ascii_case(handle).then_some((h.from, p))
        })
        .collect();
    mine.sort_by_key(|m| std::cmp::Reverse(m.0));
    let mut all: Vec<Recap> = mine
        .iter()
        .filter_map(|(_, p)| recap(p, now))
        .take(limit + 1)
        .collect();
    all.sort_by_key(|r| std::cmp::Reverse(r.from));
    let more = all.len() > limit;
    all.truncate(limit);
    (all, more)
}

/// `live`: checked to be a plain file name.
pub fn remove(data_dir: &Path, live: &str) -> Result<(), String> {
    fs::remove_file(data_dir.join(DIR).join(format!("{live}.jsonl")))
        .map_err(|_| "ไม่มีสรุปนี้แล้ว".into())
}

/// The lives going on now: which comments their files have.
#[derive(Default)]
struct Open(HashMap<String, HashSet<String>>);

impl Open {
    /// Adds what is new of a live (`resp`: `GET /api/live/{sid}/comments`), and how many watch
    /// now when the live data says.
    fn note(
        &mut self,
        data_dir: &Path,
        handle: &str,
        live: &onair::LiveRef,
        resp: &Value,
        watching: Option<i64>,
        now: i64,
    ) -> std::io::Result<()> {
        let dir = data_dir.join(DIR);
        let path = dir
            .join(crate::hosts::live_name(&live.key))
            .with_extension("jsonl");
        let ms = |t: &str| {
            DateTime::parse_from_rfc3339(t)
                .ok()
                .map(|t| t.timestamp_millis())
        };
        let began = live.started_at.as_deref().and_then(ms).or_else(|| {
            let t = resp.get("startedAt").and_then(Value::as_str)?;
            ms(t)
        });
        let mut text = String::new();
        let seen = match self.0.entry(live.key.clone()) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let had = read(&path);
                if had.is_none() {
                    let head = Head {
                        handle: handle.to_string(),
                        key: live.key.clone(),
                        from: began.unwrap_or(now),
                    };
                    fs::create_dir_all(&dir)?;
                    fs::write(&path, serde_json::to_string(&head)? + "\n")?;
                } else if !fs::read(&path)?.ends_with(b"\n") {
                    // After a crash the last line may have no end.
                    text.push('\n');
                }
                e.insert(
                    had.into_iter()
                        .flat_map(|h| h.1)
                        .filter_map(|l| match l {
                            Line::Comment { k, .. } => Some(k),
                            Line::On { .. } | Line::Watching { .. } => None,
                        })
                        .collect(),
                )
            }
        };
        let all = resp.get("comments").and_then(Value::as_array);
        for c in all.into_iter().flatten() {
            // Not what the shop itself wrote.
            if c.get("kind").and_then(Value::as_str) == Some("reply") {
                continue;
            }
            let Some(c) = cloud::comment_out(c) else {
                continue;
            };
            let Some(at) = ms(&c.at) else {
                continue;
            };
            // The room of a channel added by @handle keeps the lives before this one too.
            if began.is_some_and(|b| at < b) || seen.contains(&c.key) {
                continue;
            }
            let who = if c.unique_id.is_empty() {
                &c.nickname
            } else {
                &c.unique_id
            };
            let mark = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, who.as_bytes());
            let line = Line::Comment {
                k: c.key.clone(),
                at,
                u: mark.simple().to_string()[..12].to_string(),
                t: c.text,
            };
            text += &(serde_json::to_string(&line)? + "\n");
            seen.insert(c.key);
        }
        if let Some(v) = watching.filter(|v| *v > 0) {
            text += &(serde_json::to_string(&Line::Watching { at: now, v })? + "\n");
        }
        text += &(serde_json::to_string(&Line::On { to: now })? + "\n");
        let written = fs::File::options()
            .append(true)
            .open(&path)
            .and_then(|mut f| f.write_all(text.as_bytes()));
        if written.is_err() {
            // Deleted by the seller meanwhile, or not all of it went in: look again next time.
            self.0.remove(&live.key);
        }
        written
    }
}

/// Writes down every live that is on, for as long as the app runs.
pub async fn run_loop(shell: Arc<Shell>) {
    let mut open = Open::default();
    let mut failed = false;
    loop {
        tokio::time::sleep(EVERY).await;
        if shell.quitting.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let hubs: Vec<(String, String)> = lock(&shell.hubs)
            .values()
            .map(|e| (e.session_id.clone(), e.handle.clone()))
            .collect();
        let mut on = HashSet::new();
        for (sid, hub_handle) in hubs {
            let (is_on, hears, live) = {
                let o = lock(&shell.onair);
                let now = Instant::now();
                (o.on_air(&sid, now), !o.no_chat(&sid, now), o.live(&sid))
            };
            // Without its room one live can't be told from the next.
            if !is_on || (onair::watches_channel(&sid) && live.started_at.is_none()) {
                continue;
            }
            let Ok(resp) = shell.api.get(&format!("/api/live/{sid}/comments")).await else {
                continue;
            };
            let handle = resp
                .get("handle")
                .and_then(Value::as_str)
                .filter(|h| !h.is_empty())
                .unwrap_or(&hub_handle)
                .trim_start_matches('@');
            on.insert(live.key.clone());
            // Only while the live data comes: else the number is an old one.
            let watching = if hears {
                let room = shell.api.get(&format!("/api/live/{sid}/room")).await.ok();
                room.as_ref()
                    .and_then(|r| r.get("viewers"))
                    .and_then(Value::as_i64)
            } else {
                None
            };
            let now = chrono::Utc::now().timestamp_millis();
            match open.note(&shell.data_dir, handle, &live, &resp, watching, now) {
                Ok(()) => failed = false,
                Err(e) if !failed => {
                    failed = true;
                    phang_log::log!("recap: {e}");
                }
                Err(_) => {}
            }
        }
        open.0.retain(|k, _| on.contains(k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn about(t: &str) -> Vec<&'static str> {
        topics_of(t).collect()
    }

    #[test]
    fn what_a_comment_asks() {
        for (text, want) in [
            ("ตะกร้าไหนคะ", &["basket"][..]),
            ("รุ่นนี้ ตระกร้า ไหน", &["basket"]),
            ("ตก.หหนคะ", &["basket"]),
            ("ตะกร้า 2 เก็บเงินปลายทางได้ไหม", &["payment"]),
            ("ตะกร้า5 จะรดกว่านี้อีกไหม", &["price"]),
            ("สีขาวเติมอีกมั้ยคะ ของหมด", &["stock"]),
            ("กับรุ่นเก่า ตัวไหนดีกว่าครับ", &["choose"]),
            ("มีสีอื่นไหม", &["color"]),
            ("สั่งวันนี้กี่วันได้ของ", &["delivery"]),
            ("มือ 1 ประกันศูนย์ไหม", &["warranty"]),
            ("SIZE ใหญ่สุด", &["size"]),
            ("ซื้อไม่ได้", &["trouble"]),
            ("ขอบคุณค่ะ", &[]),
            ("18 โปร", &[]),
            ("👏👏", &[]),
        ] {
            assert_eq!(about(text), want, "{text}");
        }
    }

    #[test]
    fn most_asked_first_with_examples() {
        let c = |t: &str| (0, "u".to_string(), t.to_string());
        let t = topics(&[
            c("ราคาเท่าไหร่"),
            c("ตะกร้าไหนคะ"),
            c("ราคา"),
            c("ตะกร้า ไหนคะ"),
            c("ตะกร้าไหน"),
            c("ตะกร้าอะไรครับ"),
        ]);
        assert_eq!((t[0].key, t[0].n), ("basket", 4));
        assert_eq!(t[0].examples, ["ตะกร้า ไหนคะ", "ตะกร้าอะไรครับ"]);
        assert_eq!((t[1].key, t[1].n), ("price", 2));
        assert_eq!(t[1].examples, ["ราคาเท่าไหร่"], "one word says nothing");
    }

    #[test]
    fn the_busiest_stretch() {
        let m = MINUTE;
        // 10:03 to 11:00: bars of 5 minutes from 10:00.
        let (from, to) = (603 * m, 660 * m);
        let times = [604, 631, 632, 633, 659].map(|t| t * m);
        let (step, b, peak, _) = bars(&times, &[], from, to);
        assert_eq!((step, b.len(), b[0].t), (5, 12, 600 * m));
        assert_eq!((b[0].n, b[6].n, b[11].n), (1, 3, 1));
        assert_eq!(peak, Some([630 * m, 635 * m]));
        // At the very start it begins with the live.
        let (_, _, peak, _) = bars(&[604 * m; 3], &[], from, to);
        assert_eq!(peak, Some([603 * m, 605 * m]));
        assert_eq!(bars(&times[..2], &[], from, to).2, None, "too few");
        let (step, b, ..) = bars(&[], &[], 0, 9 * 60 * m);
        assert_eq!((step, b.len()), (30, 18));
        assert_eq!(bars(&[5], &[], 5, 5).1.len(), 1);
    }

    #[test]
    fn how_many_watched_and_when_they_left() {
        let m = MINUTE;
        let (from, to) = (600 * m, 630 * m);
        // 100 for the first ten minutes, then 40 (lost 60 between 10:05 and 10:10), 38 at the end.
        let mut w: Vec<(i64, i64)> = (600..610).map(|t| (t * m, 100)).collect();
        w.extend((610..625).map(|t| (t * m, 40)));
        w.extend((625..630).map(|t| (t * m, 38)));
        let (step, b, _, drop) = bars(&[], &w, from, to);
        assert_eq!(step, 5);
        assert_eq!(
            b.iter().map(|b| b.v).collect::<Vec<_>>(),
            [100, 100, 40, 40, 40, 38].map(Some)
        );
        assert_eq!(drop, Some([607 * m + 30_000, 612 * m + 30_000]));
        // Small changes say nothing.
        let calm = [(600 * m, 50), (606 * m, 47)];
        assert_eq!(bars(&[], &calm, from, to).3, None);
        // Bars without a number are skipped over.
        let gap = [(600 * m, 50), (621 * m, 20)];
        let (_, b, _, drop) = bars(&[], &gap, from, to);
        assert_eq!(
            (b[1].v, drop),
            (None, Some([602 * m + 30_000, 622 * m + 30_000]))
        );
    }

    #[test]
    fn what_it_was_like_while_someone_was_on() {
        let m = MINUTE;
        let r = Recap {
            live: "x".into(),
            handle: "shop".into(),
            from: 0,
            to: 20 * m,
            on: false,
            comments: 6,
            writers: 3,
            step: 5,
            bars: Vec::new(),
            peak: None,
            topics: Vec::new(),
            per_minute: 0.3,
            watched: None,
            drop: None,
            questions: Vec::new(),
            times: vec![m, 2 * m, 3 * m, 4 * m, 15 * m, 16 * m],
            watching: vec![(0, 100), (5 * m, 200), (12 * m, 50), (18 * m, 50)],
        };
        // On for the first ten minutes: 4 comments, 150 watching on average.
        let a = r.during(&[[0, 10 * m]]);
        assert_eq!(
            (a.comments, a.per_minute, a.watching, a.per_hundred),
            (4, 0.4, Some(150), Some(0.3))
        );
        let b = r.during(&[[10 * m, 14 * m], [14 * m, 20 * m]]);
        assert_eq!(
            (b.comments, b.per_minute, b.watching, b.per_hundred),
            (2, 0.2, Some(50), Some(0.4))
        );
        // Less than a minute, or no number: nothing to say.
        let c = r.during(&[[19 * m, 19 * m + 1000]]);
        assert_eq!((c.per_minute, c.watching, c.per_hundred), (0.0, None, None));
    }

    #[test]
    fn what_was_asked_lately() {
        let m = MINUTE;
        let c = |at: i64, u: &str, t: &str| (at * m, u.to_string(), t.to_string());
        let comments = [
            c(1, "a", "ราคาเท่าไหร่"),
            c(40, "a", "สวยมาก"),
            c(41, "b", "ตะกร้าไหนคะ"),
            c(42, "a", "ราคา เท่าไหร่"),
            c(43, "a", "ราคาเท่าไหร่"),
            c(44, "c", "ราคาเท่าไหร่"),
        ];
        let keys: Vec<String> = (0..comments.len()).map(|i| format!("k{i}")).collect();
        let q = asked(&comments, &keys, 45 * m);
        let got: Vec<(&str, i64)> = q.iter().map(|q| (q.k.as_str(), q.at / m)).collect();
        // Newest first; the same words from the same person once; not what is too old.
        assert_eq!(got, [("k5", 44), ("k4", 43), ("k2", 41)]);
        assert_eq!(q[2].topics, ["basket"]);
    }

    #[test]
    fn a_live_is_written_down_as_it_goes() {
        let dir = std::env::temp_dir().join(format!("phang-recap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let live = |key: &str, at: &str| onair::LiveRef {
            key: key.into(),
            started_at: Some(at.into()),
        };
        let one = live("x-1:2", "2026-12-19T03:00:00Z");
        let t0 = 1_797_649_200_000;
        let say = |at: &str, kind: &str, who: &str, text: &str| json!({"at": at, "kind": kind, "user": who, "uniqueId": who, "text": text});
        let before = say("2026-12-19T02:00:00Z", "viewer", "a", "ไลฟ์ก่อน");
        let first = say("2026-12-19T03:01:00Z", "viewer", "a", "ตะกร้าไหนคะ");
        let ours = say("2026-12-19T03:01:05Z", "reply", "shop", "ตะกร้า 3 ค่ะ");
        let second = say("2026-12-19T03:02:00Z", "viewer", "b", "ราคาเท่าไหร่");
        let mut open = Open::default();
        let min = |n: i64| t0 + n * MINUTE;
        let r = json!({"comments": [before, first, ours]});
        open.note(&dir, "shop", &one, &r, Some(120), min(2))
            .unwrap();
        open.note(&dir, "shop", &one, &r, Some(0), min(3)).unwrap();
        // The app was started again: the room is new and "began" later.
        let path = dir.join("recaps/x-1_2.jsonl");
        let cut = fs::read_to_string(&path).unwrap() + "{\"k\":\"";
        fs::write(&path, cut).unwrap();
        let mut open = Open::default();
        let again = live("x-1:2", "2026-12-19T03:01:30Z");
        let r = json!({"comments": [first, second]});
        open.note(&dir, "shop", &again, &r, Some(80), min(10))
            .unwrap();
        let other = live("x-1:3", "2026-12-19T05:00:00Z");
        open.note(
            &dir,
            "shop",
            &other,
            &json!({"comments": []}),
            None,
            min(120),
        )
        .unwrap();

        let (all, more) = of_channel(&dir, "Shop", 5, min(11));
        assert_eq!((all.len(), more), (1, false), "the other was a moment");
        let r = &all[0];
        assert_eq!((r.from, r.to, r.on), (min(0), min(10), true));
        assert_eq!((r.comments, r.writers), (2, 2));
        assert_eq!(r.bars.iter().map(|b| b.n).sum::<usize>(), 2);
        let keys: Vec<_> = r.topics.iter().map(|t| t.key).collect();
        assert_eq!(keys, ["basket", "price"]);
        let watched = r.watched.as_ref().unwrap();
        assert_eq!(
            (watched.most, watched.most_at, watched.average),
            (120, min(2), 100)
        );
        assert_eq!(r.per_minute, 0.2);
        // While it is on, newest first.
        let q: Vec<_> = r.questions.iter().map(|q| q.t.as_str()).collect();
        assert_eq!(q, ["ราคาเท่าไหร่", "ตะกร้าไหนคะ"]);
        let done = &of_channel(&dir, "shop", 5, min(13)).0[0];
        assert!(!done.on && done.questions.is_empty());
        assert!(of_channel(&dir, "else", 5, min(13)).0.is_empty());
        assert!(of_channel(&dir, "shop", 0, min(13)).1, "there is more");
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("shop\",\"t\"") && !text.contains("ตะกร้า 3"));

        remove(&dir, "x-1_2").unwrap();
        assert!(remove(&dir, "x-1_2").is_err());
        // Deleted while it is on: it starts over with everything so far.
        let r = json!({"comments": [first, second]});
        assert!(open.note(&dir, "shop", &one, &r, None, min(14)).is_err());
        open.note(&dir, "shop", &one, &r, None, min(15)).unwrap();
        assert_eq!(of_channel(&dir, "shop", 5, min(15)).0[0].comments, 2);
        fs::remove_dir_all(dir).unwrap();
    }
}
