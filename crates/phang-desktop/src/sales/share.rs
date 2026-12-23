//! Followed lives into the cloud (`cloud.rs`), so what sold is not only on this computer: a
//! live's numbers, every sale with who was on camera and what was said before it, and all that
//! was said. Never the sound.
//!
//! Every [`EVERY`] each live's file that changed is read again. Its sales go up whole, in the
//! place of what was there (text that comes late changes them); what was said goes up from where
//! the file was read to the last time. `<data>/sales/sent.json` says what went. A live deleted
//! here stays in the cloud.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::moments::{self, LiveSales};
use super::{Fix, Settings};
use crate::app::Shell;
use crate::cloud::{self, Entry, Outbox};

const EVERY: Duration = Duration::from_secs(300);
/// The first look, a while after the app opened.
const FIRST: Duration = Duration::from_secs(30);
/// Who was on camera can still change (another computer's times come in) this long after a file
/// was last written (ms).
const SETTLED: i64 = 2 * 24 * 60 * 60_000;
/// The function takes at most this many of each in a request.
const SAID_AT_ONCE: usize = 500;
const MOST_SALES: usize = 5000;
const MOST_PINS: usize = 10_000;
const MOST_MINUTES: usize = 3000;

/// What the cloud has of a live's file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Sent {
    len: u64,
    modified: i64,
    /// Of the seller's word fixes: with others, every text is another.
    fixes: u64,
    /// Of who was on camera at each sale.
    hosts: u64,
    /// The file was read up to here for what was said.
    said_to: u64,
    /// The live was over.
    over: bool,
}

fn digest(v: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn utc(ms: i64) -> Option<String> {
    if ms <= 0 {
        return None;
    }
    let t = chrono::DateTime::from_timestamp_millis(ms)?;
    Some(t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// Baht and pieces as the function takes them.
fn amount(v: f64) -> f64 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

fn id(s: &str) -> String {
    let s: String = s.chars().take(64).collect();
    if s.is_empty() { "?".into() } else { s }
}

/// A live as the function takes it (`POST /v1/sales`).
fn sales_body(l: &LiveSales) -> Value {
    let items = |v: &[moments::Item]| -> Vec<Value> {
        v.iter()
            .take(MOST_SALES)
            .map(|p| {
                json!({"id": id(&p.id), "name": p.name, "pieces": amount(p.n), "baht": amount(p.gmv)})
            })
            .collect()
    };
    let later = l.later.as_ref();
    let pins: Vec<Value> = l
        .pins
        .iter()
        .take(MOST_PINS)
        .map(|p| json!({"id": id(&p.id), "name": p.name, "from": p.at.max(0), "to": p.end}))
        .collect();
    let sales: Vec<Value> = l
        .moments
        .iter()
        .flat_map(|m| m.items.iter().map(move |it| (m, it)))
        .take(MOST_SALES)
        .filter_map(|(m, it)| {
            Some(json!({
                "at": utc(m.at)?,
                "productId": id(&it.id),
                "product": it.name,
                "pieces": amount(it.n),
                "baht": amount(it.gmv),
                "reason": m.verdict,
                "pinned": m.pinned,
                "hosts": m.hosts,
                "saidBefore": m.said,
            }))
        })
        .collect();
    let minutes = &l.minutes[l.minutes.len().saturating_sub(MOST_MINUTES)..];
    json!({
        "handle": l.handle.trim_start_matches('@'),
        "room": l.room,
        "live": {
            "startedAt": utc(l.from),
            "watchedFrom": utc(l.watched_from),
            "lastAt": utc(l.to),
            "ended": l.ended,
            "gmv": amount(l.gmv.max(l.gmv_live)),
            "gmvAtStart": amount(l.gmv_at_start),
            "gmvSeen": amount(l.gmv),
            "piecesSeen": amount(l.items),
            "gmvAfter": amount(later.map_or(0.0, |x| x.gmv)),
            "piecesAfter": amount(later.map_or(0.0, |x| x.n)),
            "readAgainAt": later.and_then(|x| utc(x.at)),
            "peakViewers": amount(l.peak_viewers),
            "heardMinutes": amount(l.heard_minutes),
            "timeline": minutes
                .iter()
                .map(|(at, g, v)| json!([at, amount(*g), amount(*v)]))
                .collect::<Vec<_>>(),
            "away": l.away,
            "pins": pins,
            "products": items(later.map_or(&[][..], |x| &x.products)),
        },
        "sales": sales,
    })
}

/// What was said in a live's file from byte `from` on, and how far that is (whole lines only: the
/// last may still be being written).
fn said_since(path: &Path, from: u64, fixes: &[Fix]) -> std::io::Result<(Vec<Value>, u64)> {
    let mut f = fs::File::open(path)?;
    f.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let said = bytes[..whole]
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(|v| v.get("k").and_then(Value::as_str) == Some("said"))
        .filter_map(|v| {
            let at = v.get("at")?.as_i64()?;
            let to = v.get("to").and_then(Value::as_i64).unwrap_or(at);
            let text = moments::fix_words(v.get("text")?.as_str()?.trim(), fixes);
            (!text.is_empty())
                .then(|| Some(json!({"at": utc(at)?, "to": utc(to)?, "text": text})))?
        })
        .collect();
    Ok((said, from + whole as u64))
}

/// The live files, with the room in their names.
fn files(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut v: Vec<(PathBuf, String)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension()? != "jsonl" {
                return None;
            }
            let room = p.file_stem()?.to_str()?.rsplit_once('-')?.1.to_string();
            let digits = (1..=30).contains(&room.len()) && room.bytes().all(|b| b.is_ascii_digit());
            digits.then_some((p, room))
        })
        .collect();
    v.sort();
    v
}

/// Puts what changed since the last time into the outbox. `on_camera`: who was, on a channel at
/// these times (`hosts.rs`). `following`: the channels and rooms followed now. How many lives.
fn share(
    data_dir: &Path,
    outbox: &Outbox,
    now: i64,
    following: &[(String, String)],
    on_camera: impl Fn(&str, &[i64]) -> Vec<Vec<String>>,
) -> Result<usize, String> {
    let dir = data_dir.join(super::DIR);
    let sent_file = dir.join("sent.json");
    let before: BTreeMap<String, Sent> = fs::read(&sent_file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let fixes = Settings::load(data_dir).fixes();
    let fixes_now = digest(
        &fixes
            .iter()
            .map(|f| (f.from.as_str(), f.to.as_str()))
            .collect::<Vec<_>>(),
    );
    let mut sent = before.clone();
    let mut n = 0;
    let mut failed = None;
    for (path, room) in files(&dir) {
        let (Some(name), Ok(meta)) = (
            path.file_stem().map(|s| s.to_string_lossy().into_owned()),
            fs::metadata(&path),
        ) else {
            continue;
        };
        let old = before.get(&name);
        let mut new = Sent {
            len: meta.len(),
            modified: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0)),
            fixes: fixes_now,
            ..Sent::default()
        };
        let same =
            old.is_some_and(|o| (o.len, o.modified, o.fixes) == (new.len, new.modified, new.fixes));
        if same && now - new.modified > SETTLED && old.is_some_and(|o| o.over) {
            continue;
        }
        // Who was on camera first: it is known without the long texts, and mostly nothing changed.
        let Some(short) = moments::read_kept(&path, &fixes) else {
            continue;
        };
        if !cloud::sendable(short.handle.trim_start_matches('@'), &room) || short.room != room {
            continue;
        }
        let times: Vec<i64> = short.moments.iter().map(|m| m.at).collect();
        let who = on_camera(short.handle.trim_start_matches('@'), &times);
        new.hosts = digest(&who);
        // As the page says it: with the app closed before the live was over, no line says so, and
        // that it is over comes with time and not with a change of the file.
        new.over = short.ended || super::is_over(&short, following, now);
        if same && old.is_some_and(|o| (o.hosts, o.over) == (new.hosts, new.over)) {
            continue;
        }
        let Some(mut live) = moments::read(&path, &fixes) else {
            continue;
        };
        // Something sold between the two reads: the next look has everybody.
        for (m, who) in live.moments.iter_mut().zip(who) {
            m.hosts = who;
        }
        live.ended = new.over;
        // From the start again if the file is another one, or its words are put right otherwise.
        let from = old
            .filter(|o| o.fixes == new.fixes && o.said_to <= new.len)
            .map_or(0, |o| o.said_to);
        let put = || -> std::io::Result<u64> {
            let (said, to) = said_since(&path, from, &fixes)?;
            outbox.put_latest(
                &Entry::Sales {
                    body: sales_body(&live),
                },
                &format!("sales-{room}"),
            )?;
            for some in said.chunks(SAID_AT_ONCE) {
                outbox.put(&Entry::Said {
                    body: json!({
                        "handle": live.handle.trim_start_matches('@'),
                        "room": room,
                        "said": some,
                    }),
                })?;
            }
            Ok(to)
        };
        match put() {
            Ok(to) => {
                new.said_to = to;
                sent.insert(name, new);
                n += 1;
            }
            Err(e) => failed = Some(e.to_string()),
        }
    }
    if sent != before {
        let bytes = serde_json::to_vec(&sent).map_err(|e| e.to_string())?;
        let tmp = sent_file.with_extension("tmp");
        fs::write(&tmp, bytes)
            .and_then(|()| fs::rename(&tmp, &sent_file))
            .map_err(|e| e.to_string())?;
    }
    failed.map_or(Ok(n), Err)
}

pub async fn run_loop(shell: Arc<Shell>) {
    let mut wait = FIRST;
    loop {
        tokio::time::sleep(wait).await;
        wait = EVERY;
        if shell.quitting.load(Ordering::SeqCst) {
            return;
        }
        let s = Arc::clone(&shell);
        let done = tauri::async_runtime::spawn_blocking(move || {
            let following = super::status().following.clone();
            share(
                &s.data_dir,
                &Outbox::new(&s.data_dir),
                super::now_ms(),
                &following,
                |h, t| s.hosts.on_camera_at(h, t),
            )
        })
        .await;
        match done {
            Ok(Ok(0)) | Err(_) => {}
            Ok(Ok(n)) => phang_log::log!("sales: {n} live(s) to the cloud"),
            Ok(Err(e)) => phang_log::log!("sales: share: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_797_865_200_000;

    fn write(path: &Path, lines: &[Value]) {
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        fs::write(path, text).unwrap();
    }

    fn live() -> Vec<Value> {
        vec![
            json!({"k": "live", "at": T, "handle": "shop.th", "room": "77", "start": T - 60_000}),
            json!({"k": "base", "at": T, "gmv": 0.0, "sales": 0.0, "products": 2}),
            json!({"k": "core", "at": T, "gmv": 100.0, "viewers": 5}),
            json!({"k": "pin", "at": T + 1000, "end": null, "id": "1", "name": "iPad Air 8"}),
            json!({"k": "said", "at": T + 10_000, "to": T + 130_000, "text": "ไอแผด รุ่นนี้"}),
            json!({"k": "sold", "at": T + 140_000, "id": "1", "name": "iPad Air 8", "n": 1.0, "gmv": 900.0, "total": 1.0}),
            json!({"k": "sold", "at": T + 141_000, "id": "", "name": "เคส", "n": 1.0, "gmv": -3.0, "total": 1.0}),
            json!({"k": "core", "at": T + 142_000, "gmv": 1000.0, "viewers": 9}),
        ]
    }

    fn entries(o: &Outbox) -> Vec<Entry> {
        o.list()
            .iter()
            .map(|p| serde_json::from_slice(&fs::read(p).unwrap()).unwrap())
            .collect()
    }

    #[test]
    fn lives_go_up_once_and_again_when_they_change() {
        let data = std::env::temp_dir().join(format!("phang-share-{}", fastrand::u64(..)));
        let dir = data.join(super::super::DIR);
        fs::create_dir_all(&dir).unwrap();
        let mut s = Settings::load(&data);
        s.fixes = Some(vec![Fix {
            from: "ไอแผด".into(),
            to: "ไอแพด".into(),
        }]);
        s.save(&data).unwrap();
        let file = dir.join("shop.th-77.jsonl");
        write(&file, &live());
        // Not a live's file.
        fs::write(dir.join("notes.jsonl"), "x\n").unwrap();
        let outbox = Outbox::new(&data);
        let now = super::super::now_ms().max(T + 24 * 60 * 60_000);
        let by = |who: &'static str| {
            move |h: &str, t: &[i64]| {
                assert_eq!(h, "shop.th");
                vec![vec![who.to_string()]; t.len()]
            }
        };
        assert_eq!(share(&data, &outbox, now, &[], by("เอ")), Ok(1));
        let all = entries(&outbox);
        assert_eq!(all.len(), 2);
        // Put in within the same millisecond, either may be the first; the function takes both ways.
        let ((Entry::Sales { body }, Entry::Said { body: said })
        | (Entry::Said { body: said }, Entry::Sales { body })) = (&all[0], &all[1])
        else {
            panic!("{all:?}")
        };
        assert_eq!(body["room"], "77");
        assert_eq!(body["live"]["gmv"], 1000.0);
        assert_eq!(body["live"]["gmvAtStart"], 100.0);
        assert_eq!(body["live"]["pins"][0]["to"], Value::Null);
        assert_eq!(body["live"]["timeline"].as_array().unwrap().len(), 2);
        let sales = body["sales"].as_array().unwrap();
        assert_eq!(sales.len(), 2);
        let ipad = sales.iter().find(|x| x["productId"] == "1").unwrap();
        assert_eq!(ipad["hosts"], json!(["เอ"]));
        assert_eq!(ipad["reason"], "said");
        assert_eq!(ipad["saidBefore"], "ไอแพด รุ่นนี้");
        assert_eq!(ipad["at"], utc(T + 140_000).unwrap());
        // The function refuses less than nothing and no id: neither may cost the whole live.
        let case = sales.iter().find(|x| x["productId"] == "?").unwrap();
        assert_eq!(case["baht"], 0.0);
        assert_eq!(said["said"][0]["text"], "ไอแพด รุ่นนี้");

        // Nothing new: nothing sent.
        assert_eq!(share(&data, &outbox, now, &[], by("เอ")), Ok(0));
        // Someone else after all: the sales in the place of the ones waiting, the words not again.
        assert_eq!(share(&data, &outbox, now, &[], by("บี")), Ok(1));
        let all = entries(&outbox);
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(
            |e| matches!(e, Entry::Sales { body } if body["sales"][0]["hosts"] == json!(["บี"]))
        ));
        // More was said, and a line is half written: only the new whole one.
        let mut text = fs::read_to_string(&file).unwrap();
        let more = json!({"k": "said", "at": T + 200_000, "to": T + 210_000, "text": "ขอบคุณ"});
        text.push_str(&format!("{more}\n{{\"k\":\"sa"));
        fs::write(&file, text).unwrap();
        assert_eq!(share(&data, &outbox, now, &[], by("บี")), Ok(1));
        let said: Vec<Value> = entries(&outbox)
            .into_iter()
            .filter_map(|e| match e {
                Entry::Said { body } => Some(body["said"].clone()),
                _ => None,
            })
            .collect();
        assert_eq!(said.len(), 2);
        assert_eq!(said[1].as_array().unwrap().len(), 1);
        assert_eq!(said[1][0]["text"], "ขอบคุณ");
        // Long after, a file that did not change is not even read.
        let years = now + 400 * 24 * 60 * 60_000;
        assert_eq!(
            share(&data, &outbox, years, &[], |_, _| panic!("read")),
            Ok(0)
        );
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_live_left_before_its_end_is_over_after_a_while() {
        let data = std::env::temp_dir().join(format!("phang-share-{}", fastrand::u64(..)));
        let dir = data.join(super::super::DIR);
        fs::create_dir_all(&dir).unwrap();
        write(&dir.join("shop.th-77.jsonl"), &live());
        let outbox = Outbox::new(&data);
        let nobody = |_: &str, t: &[i64]| vec![Vec::new(); t.len()];
        let ended = || {
            let all = entries(&outbox);
            let mut sales = all.iter().filter_map(|e| match e {
                Entry::Sales { body } => body["live"]["ended"].as_bool(),
                _ => None,
            });
            (sales.next(), sales.next())
        };
        let (soon, later) = (T + 200_000, T + 142_000 + super::super::STALE + 1);
        let followed = [("shop.th".to_string(), "77".to_string())];
        // On air: not over, also when nothing new came for long.
        assert_eq!(share(&data, &outbox, soon, &[], nobody), Ok(1));
        assert_eq!(ended(), (Some(false), None));
        assert_eq!(share(&data, &outbox, later, &followed, nobody), Ok(0));
        // The app was closed before the end: the same file, sent again once.
        assert_eq!(share(&data, &outbox, later, &[], nobody), Ok(1));
        assert_eq!(ended(), (Some(true), None));
        assert_eq!(share(&data, &outbox, later, &[], nobody), Ok(0));
        // One the cloud has as on air is looked at however old its file is.
        let sent = dir.join("sent.json");
        let old = fs::read_to_string(&sent).unwrap();
        fs::write(&sent, old.replace(",\"over\":true", "")).unwrap();
        let years = super::super::now_ms().max(T) + 400 * 24 * 60 * 60_000;
        assert_eq!(share(&data, &outbox, years, &[], nobody), Ok(1));
        assert_eq!(share(&data, &outbox, years, &[], nobody), Ok(0));
        fs::remove_dir_all(data).unwrap();
    }
}
