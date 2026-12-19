//! What a live was like, ready when it ends: how long it was, when the comments came, and what the
//! customers asked about. `hosts.rs` adds who was on camera.
//!
//! Written down while the live is on ([`run_loop`]), so it is there whether the live ended by
//! itself, the app was closed or the computer went off. One file a live, on this computer only:
//! `<data>/recaps/<live>.jsonl`, first a line about the live, then one for each comment (the text
//! and when; not who, only a mark that tells the same person again) and for how far it has come.
//!
//! What was asked is told from words in the comment ([`TOPICS`]); nothing is sent anywhere.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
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
}

#[derive(Clone, Debug, Serialize)]
pub struct Bar {
    pub t: i64,
    pub n: usize,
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

/// The comments on one clock, and the busiest stretch.
fn bars(times: &[i64], from: i64, to: i64) -> (i64, Vec<Bar>, Option<[i64; 2]>) {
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
        })
        .collect();
    for t in times {
        let i = usize::try_from(t.div_euclid(w) - first).ok();
        if let Some(b) = i.and_then(|i| out.get_mut(i)) {
            b.n += 1;
        }
    }
    let peak = out
        .iter()
        .rev()
        .max_by_key(|b| b.n)
        .filter(|b| b.n >= PEAK)
        .map(|b| [b.t.max(from), (b.t + w).min(to)]);
    (step, out, peak)
}

// ---------- the files ----------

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
    let (mut from, mut to) = (head.from, head.from);
    let mut seen = HashSet::new();
    for l in lines {
        match l {
            Line::Comment { k, at, u, t } => {
                if seen.insert(k) {
                    from = from.min(at);
                    to = to.max(at);
                    comments.push((at, u, t));
                }
            }
            Line::On { to: t } => to = to.max(t),
        }
    }
    if comments.is_empty() && to - from < SHORTEST {
        return None;
    }
    comments.sort_by_key(|c| c.0);
    let times: Vec<i64> = comments.iter().map(|c| c.0).collect();
    let (step, bars, peak) = bars(&times, from, to);
    Some(Recap {
        live: path.file_stem()?.to_str()?.to_string(),
        handle: head.handle,
        from,
        to,
        on: now - to < OVER,
        comments: comments.len(),
        writers: comments.iter().map(|c| &c.1).collect::<HashSet<_>>().len(),
        step,
        bars,
        peak,
        topics: topics(&comments),
    })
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
    let mut all: Vec<Recap> = files(data_dir)
        .iter()
        .filter_map(|p| recap(p, now))
        .filter(|r| r.handle.eq_ignore_ascii_case(handle))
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
    /// Adds what is new of a live (`resp`: `GET /api/live/{sid}/comments`).
    fn note(
        &mut self,
        data_dir: &Path,
        handle: &str,
        live: &onair::LiveRef,
        resp: &Value,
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
                            Line::On { .. } => None,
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
            let (is_on, live) = {
                let o = lock(&shell.onair);
                (o.on_air(&sid, Instant::now()), o.live(&sid))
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
            let now = chrono::Utc::now().timestamp_millis();
            match open.note(&shell.data_dir, handle, &live, &resp, now) {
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
        let (step, b, peak) = bars(&times, from, to);
        assert_eq!((step, b.len(), b[0].t), (5, 12, 600 * m));
        assert_eq!((b[0].n, b[6].n, b[11].n), (1, 3, 1));
        assert_eq!(peak, Some([630 * m, 635 * m]));
        // At the very start it begins with the live.
        let (_, _, peak) = bars(&[604 * m; 3], from, to);
        assert_eq!(peak, Some([603 * m, 605 * m]));
        assert_eq!(bars(&times[..2], from, to).2, None, "too few");
        let (step, b, _) = bars(&[], 0, 9 * 60 * m);
        assert_eq!((step, b.len()), (30, 18));
        assert_eq!(bars(&[5], 5, 5).1.len(), 1);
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
        open.note(&dir, "shop", &one, &r, min(2)).unwrap();
        open.note(&dir, "shop", &one, &r, min(3)).unwrap();
        // The app was started again: the room is new and "began" later.
        let path = dir.join("recaps/x-1_2.jsonl");
        let cut = fs::read_to_string(&path).unwrap() + "{\"k\":\"";
        fs::write(&path, cut).unwrap();
        let mut open = Open::default();
        let again = live("x-1:2", "2026-12-19T03:01:30Z");
        let r = json!({"comments": [first, second]});
        open.note(&dir, "shop", &again, &r, min(10)).unwrap();
        let other = live("x-1:3", "2026-12-19T05:00:00Z");
        open.note(&dir, "shop", &other, &json!({"comments": []}), min(120))
            .unwrap();

        let (all, more) = of_channel(&dir, "Shop", 5, min(11));
        assert_eq!((all.len(), more), (1, false), "the other was a moment");
        let r = &all[0];
        assert_eq!((r.from, r.to, r.on), (min(0), min(10), true));
        assert_eq!((r.comments, r.writers), (2, 2));
        assert_eq!(r.bars.iter().map(|b| b.n).sum::<usize>(), 2);
        let keys: Vec<_> = r.topics.iter().map(|t| t.key).collect();
        assert_eq!(keys, ["basket", "price"]);
        assert!(!of_channel(&dir, "shop", 5, min(13)).0[0].on);
        assert!(of_channel(&dir, "else", 5, min(13)).0.is_empty());
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("shop\",\"t\"") && !text.contains("ตะกร้า 3"));

        remove(&dir, "x-1_2").unwrap();
        assert!(remove(&dir, "x-1_2").is_err());
        // Deleted while it is on: it starts over with everything so far.
        let r = json!({"comments": [first, second]});
        assert!(open.note(&dir, "shop", &one, &r, min(14)).is_err());
        open.note(&dir, "shop", &one, &r, min(15)).unwrap();
        assert_eq!(of_channel(&dir, "shop", 5, min(15)).0[0].comments, 2);
        fs::remove_dir_all(dir).unwrap();
    }
}
