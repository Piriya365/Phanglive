//! When the people on the list were on camera on the seller's other computers, so that hours count
//! every live whichever computer watched it. Only with a sync code (`roster.rs`): the server hands
//! a computer the times that the others with the same code put in the cloud.
//!
//! A copy stays in `<data>/hosts/others.json` for when there is no network. These times never go
//! back to the cloud: every computer sends only what it saw itself.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Book, Hosts, Time, now_ms, replace};
use crate::app::lock;

const FILE: &str = "others.json";
/// After everything was fetched once, only lives that began this lately (ms) are asked for.
const RECENT: i64 = 3 * 24 * 3_600_000;
/// Everything again after this long (ms): an older live may have been removed or sent again.
const ALL_EVERY: i64 = 3_600_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Theirs {
    handle: String,
    /// The person's id, which is the same on every computer with the list.
    host: String,
    /// When the live began (ms).
    at: i64,
    spans: Vec<[i64; 2]>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Others {
    /// How many other computers have the code.
    computers: usize,
    times: Vec<Theirs>,
    /// What the server called its last answer.
    #[serde(skip)]
    tag: String,
    /// When everything was last fetched (ms).
    #[serde(skip)]
    all_at: i64,
}

/// `at`: when it was asked (ms), which tells two for the same version apart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub to: String,
    pub at: i64,
}

/// What the server says.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Answer {
    /// Another computer with the code asked this one to update.
    pub(super) update: Option<Order>,
    tag: String,
    same: bool,
    computers: usize,
    times: Vec<Theirs>,
}

impl Others {
    /// The last answer was only a part of what is new.
    pub(super) fn wants_all(&self) -> bool {
        self.all_at == 0
    }

    /// The times of people on the list here.
    pub(super) fn of<'a>(&'a self, book: &'a Book) -> impl Iterator<Item = Time<'a>> {
        self.times
            .iter()
            .filter(|t| book.hosts.iter().any(|h| h.id == t.host))
            .map(|t| (t.handle.as_str(), t.host.as_str(), t.spans.as_slice()))
    }

    /// What to ask for now: lives from when on (ms; 0 = all), and the last answer's tag.
    pub(super) fn ask(&self, now: i64) -> (i64, &str) {
        let all = now - self.all_at > ALL_EVERY;
        // For everything the tag says too little: older ones may have gone.
        if all {
            (0, "")
        } else {
            (now - RECENT, &self.tag)
        }
    }

    /// Takes the answer to `ask`; whether anything changed.
    pub(super) fn take(&mut self, from: i64, a: Answer, now: i64) -> bool {
        if from == 0 {
            self.all_at = now;
        }
        self.tag = a.tag;
        if a.same {
            return false;
        }
        let mut times = std::mem::take(&mut self.times);
        let before = (self.computers, times.clone());
        times.retain(|t| t.at < from);
        times.extend(
            a.times
                .into_iter()
                .filter(|t| t.spans.iter().all(|s| s[0] <= s[1])),
        );
        if from > 0 && a.computers != self.computers {
            // Another computer came with all its older lives, or one left with them.
            self.all_at = 0;
        }
        (self.computers, self.times) = (a.computers, times);
        before != (self.computers, self.times.clone())
    }
}

impl Hosts {
    pub(super) fn open_others(&self) {
        // Left behind when the code went while the app was off.
        if self.sync_state()["code"].is_null() {
            return self.forget_others();
        }
        let saved = std::fs::read(self.dir.join(FILE)).ok();
        let saved = saved.and_then(|b| serde_json::from_slice(&b).ok());
        *lock(&self.others) = saved.unwrap_or_default();
    }

    pub(super) fn forget_others(&self) {
        let _ = std::fs::remove_file(self.dir.join(FILE));
        *lock(&self.others) = Others::default();
    }

    /// The answer to a question asked while `code` was this computer's.
    pub(super) fn take_others(&self, from: i64, a: Answer) -> Result<(), String> {
        let mut others = lock(&self.others);
        if others.take(from, a, now_ms()) {
            let bytes = serde_json::to_vec(&*others).map_err(|e| e.to_string())?;
            replace(&self.dir.join(FILE), &bytes).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// For the page: how many other computers' times are counted.
    pub(super) fn computers(&self) -> Value {
        json!(lock(&self.others).computers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(host: &str, at: i64) -> Theirs {
        Theirs {
            handle: "shop".into(),
            host: host.into(),
            at,
            spans: vec![[at, at + 10]],
        }
    }

    fn answer(tag: &str, times: &[Theirs]) -> Answer {
        Answer {
            tag: tag.into(),
            computers: 1,
            times: times.to_vec(),
            ..Answer::default()
        }
    }

    #[test]
    fn everything_once_then_the_latest() {
        let now = 1000 * RECENT;
        let old = now - 2 * RECENT;
        let mut o = Others::default();
        assert_eq!(o.ask(now), (0, ""));
        assert!(o.take(0, answer("1", &[t("a", old), t("a", now - 50)]), now));
        let (from, tag) = o.ask(now + 1);
        assert_eq!((from, tag), (now + 1 - RECENT, "1"));
        // The live grew and another came; the old one was not asked about.
        assert!(o.take(from, answer("2", &[t("a", now - 40), t("b", now)]), now + 1));
        assert_eq!(o.times, [t("a", old), t("a", now - 40), t("b", now)]);
        let same = Answer {
            tag: "2".into(),
            same: true,
            ..Answer::default()
        };
        assert!(!o.take(from, same, now + 2));
        assert_eq!((o.times.len(), o.computers), (3, 1));
        assert!(!o.wants_all());
        // One more computer: its older lives too.
        let more = Answer {
            computers: 2,
            ..answer("2b", &[t("b", now)])
        };
        let mut p = o.clone();
        p.take(from, more, now + 2);
        assert!(p.wants_all());
        assert_eq!(p.ask(now + 3), (0, ""));
        assert_eq!(o.ask(now + ALL_EVERY + 1), (0, ""));
        assert!(o.take(0, answer("3", &[]), now + ALL_EVERY + 1));
        assert!(o.times.is_empty());
    }

    #[test]
    fn a_live_two_computers_watched_counts_once() {
        let dir = std::env::temp_dir().join(format!("phang-others-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let h = Hosts::open(&dir, std::path::PathBuf::new());
        h.change(|b| {
            b.hosts.push(super::super::Host {
                id: "a".into(),
                name: "A".into(),
                channels: Some(vec!["shop".into()]),
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();
        // Here: seen from minute 0 to 10 (and its last look's half minute).
        let m = 60_000;
        let t0 = now_ms() - 3_600_000;
        let lives = dir.join("hosts/lives");
        std::fs::create_dir_all(&lives).unwrap();
        let mut text = String::from("{\"handle\":\"Shop\",\"key\":\"l\",\"version\":0}\n");
        for i in 0..=20 {
            let t = t0 + i * m / 2;
            text += &format!(
                "{{\"t\":{t},\"faces\":1,\"hosts\":[\"a\"],\"unknown\":0,\"black\":false}}\n"
            );
        }
        std::fs::write(lives.join("l.jsonl"), text).unwrap();
        let alone = h.times("a", "shop");
        assert_eq!(alone, [[t0, t0 + 10 * m + m / 2]]);
        // There: from minute 5 to 20, and another live; somebody who is not on the list.
        let theirs = |host: &str, spans: &[[i64; 2]]| Theirs {
            spans: spans.iter().map(|s| s.map(|x| t0 + x * m)).collect(),
            ..t(host, t0)
        };
        let a = answer(
            "1",
            &[
                theirs("a", &[[5, 20]]),
                theirs("a", &[[40, 50]]),
                theirs("x", &[[0, 9]]),
            ],
        );
        h.take_others(0, a).unwrap();
        let both = [[t0, t0 + 20 * m], [t0 + 40 * m, t0 + 50 * m]];
        assert_eq!(h.times("a", "shop"), both);
        let s = h.state(5);
        assert_eq!(s["hours"].as_array().unwrap().len(), 1);
        assert_eq!(s["hours"][0]["week"], 30 * m);
        assert_eq!(s["sync"]["computers"], 1);
        // What this computer sends is still only what it saw.
        let people = s["lives"][0]["summary"]["people"].clone();
        assert_eq!(people[0]["ms"], 10 * m + m / 2);
        // Kept for when there is no network, but not without the code.
        assert!(dir.join("hosts/others.json").is_file());
        let again = Hosts::open(&dir, std::path::PathBuf::new());
        assert_eq!(again.times("a", "shop"), alone);
        assert!(!dir.join("hosts/others.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
