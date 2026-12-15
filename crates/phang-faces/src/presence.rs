//! From "who was seen at which look" to minutes on camera. No pictures, no files.

use serde::{Deserialize, Serialize};

/// How long (ms) a host may go unseen (a product in front of the face, a black picture) and still
/// count as there.
pub const GAP: i64 = 120_000;
/// Between looks, when there are too few to tell.
const DEFAULT_STEP: i64 = 30_000;

/// What one look at the live showed, or several in a row that showed the same.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Frame {
    /// When (the first of them), ms since 1970.
    pub t: i64,
    /// The last of them; 0 = there was one.
    #[serde(skip_serializing_if = "is_zero")]
    pub to: i64,
    /// How many; 0 = one.
    #[serde(skip_serializing_if = "is_zero")]
    pub looks: i64,
    pub faces: u32,
    /// Enrolled hosts seen (their ids).
    pub hosts: Vec<String>,
    /// Faces of nobody enrolled; only their number is kept.
    pub unknown: u32,
    /// The video was not in the picture.
    pub black: bool,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

impl Frame {
    pub fn last(&self) -> i64 {
        self.to.max(self.t)
    }

    pub fn count(&self) -> i64 {
        self.looks.max(1)
    }

    /// Takes `next` in when it shows the same and comes soon enough after.
    pub fn extend(&mut self, next: &Frame, within: i64) -> bool {
        let same = self.faces == next.faces
            && self.hosts == next.hosts
            && self.unknown == next.unknown
            && self.black == next.black
            && next.t > self.last()
            && next.t - self.last() <= within;
        if same {
            self.looks = self.count() + next.count();
            self.to = next.last();
        }
        same
    }
}

/// Looks every few seconds: one odd look (a face turned away, someone taken for someone else) must
/// not put a person on or off camera. A host counts when seen in two of the last three.
#[derive(Debug, Default)]
pub struct Steady(Vec<Frame>);

impl Steady {
    /// After this long (ms) without a look, start over.
    const BREAK: i64 = 30_000;

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// `None` until there are two looks to compare.
    pub fn push(&mut self, f: Frame) -> Option<Frame> {
        if self.0.last().is_some_and(|l| f.t - l.t > Self::BREAK) {
            self.0.clear();
        }
        if self.0.len() == 3 {
            self.0.remove(0);
        }
        let (t, black) = (f.t, f.black);
        self.0.push(f);
        if self.0.len() < 2 {
            return None;
        }
        if black {
            return Some(Frame {
                t,
                black,
                ..Frame::default()
            });
        }
        let mut hosts: Vec<String> = self.0.iter().flat_map(|f| f.hosts.clone()).collect();
        hosts.sort_unstable();
        hosts.dedup();
        hosts.retain(|h| self.0.iter().filter(|f| f.hosts.contains(h)).count() >= 2);
        // The second highest: seen at least twice.
        let twice = |n: fn(&Frame) -> u32| {
            let mut v: Vec<u32> = self.0.iter().map(n).collect();
            v.sort_unstable_by(|a, b| b.cmp(a));
            v[1]
        };
        let unknown = twice(|f| f.unknown);
        Some(Frame {
            t,
            faces: twice(|f| f.faces).max(hosts.len() as u32),
            hosts,
            unknown,
            black,
            ..Frame::default()
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub id: String,
    pub ms: i64,
    /// `[from, to]` pieces, ms since 1970.
    pub spans: Vec<[i64; 2]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub start: i64,
    pub end: i64,
    pub ms: i64,
    pub snapshots: usize,
    pub black: usize,
    /// Video there, but no face seen.
    pub no_face: usize,
    /// Hosts, longest first.
    pub people: Vec<Person>,
    pub unknown_ms: i64,
    pub unknown_spans: Vec<[i64; 2]>,
    /// Most people nobody enrolled at one moment / most people at one moment.
    pub unknown_most: u32,
    pub most: u32,
}

/// The usual time between looks.
fn step(frames: &[Frame]) -> i64 {
    let mut d: Vec<i64> = frames
        .windows(2)
        .map(|w| w[1].t - w[0].last())
        .chain(frames.iter().flat_map(|f| {
            let n = f.count() - 1;
            std::iter::repeat_n((f.last() - f.t) / n.max(1), n as usize)
        }))
        .filter(|d| (1..=300_000).contains(d))
        .collect();
    d.sort_unstable();
    d.get(d.len() / 2).copied().unwrap_or(DEFAULT_STEP)
}

/// Joins moments (in order) into pieces; each look stands for `step`.
fn spans<'a>(seen: impl Iterator<Item = &'a Frame>, step: i64) -> Vec<[i64; 2]> {
    let mut out: Vec<[i64; 2]> = Vec::new();
    for f in seen {
        match out.last_mut() {
            Some(s) if f.t - s[1] <= GAP.max(step * 3 / 2) => s[1] = f.last(),
            _ => out.push([f.t, f.last()]),
        }
    }
    for s in &mut out {
        s[1] += step;
    }
    out
}

fn total(spans: &[[i64; 2]]) -> i64 {
    spans.iter().map(|s| s[1] - s[0]).sum()
}

/// The highest number seen at least twice: one odd picture is not another person.
fn most(frames: &[Frame], n: fn(&Frame) -> u32) -> u32 {
    let mut v: Vec<u32> = frames
        .iter()
        .flat_map(|f| std::iter::repeat_n(n(f), f.count().min(2) as usize))
        .collect();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v.get(1).or(v.first()).copied().unwrap_or(0)
}

/// `frames` in time order.
pub fn summary(frames: &[Frame]) -> Summary {
    let (Some(start), Some(last)) = (frames.first(), frames.last()) else {
        return Summary::default();
    };
    let (start, last) = (start.t, last.last());
    let step = step(frames);
    let looks = |is: fn(&Frame) -> bool| -> usize {
        frames
            .iter()
            .filter(|f| is(f))
            .map(|f| f.count() as usize)
            .sum()
    };
    let mut ids: Vec<&String> = frames.iter().flat_map(|f| &f.hosts).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut people: Vec<Person> = ids
        .into_iter()
        .map(|id| {
            let spans = spans(frames.iter().filter(|f| f.hosts.contains(id)), step);
            Person {
                id: id.clone(),
                ms: total(&spans),
                spans,
            }
        })
        .collect();
    people.sort_by_key(|p| -p.ms);
    let unknown_spans = spans(frames.iter().filter(|f| f.unknown > 0), step);
    Summary {
        start,
        end: last + step,
        ms: total(&spans(frames.iter(), step)),
        snapshots: looks(|_| true),
        black: looks(|f| f.black),
        no_face: looks(|f| !f.black && f.faces == 0),
        people,
        unknown_ms: total(&unknown_spans),
        unknown_spans,
        unknown_most: most(frames, |f| f.unknown),
        most: most(frames, |f| f.faces),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(sec: i64, hosts: &[&str], unknown: u32) -> Frame {
        Frame {
            t: sec * 1000,
            faces: hosts.len() as u32 + unknown,
            hosts: hosts.iter().map(|h| h.to_string()).collect(),
            unknown,
            black: false,
            ..Frame::default()
        }
    }

    #[test]
    fn hidden_face_counts_but_a_break_does_not() {
        let v = [f(0, &[], 0), f(30, &[], 0), f(120, &[], 0), f(600, &[], 0)];
        let s = spans(v.iter(), 30_000);
        assert_eq!(s, [[0, 150_000], [600_000, 630_000]]);
    }

    #[test]
    fn two_hosts() {
        let v: Vec<Frame> = (0..20)
            .map(|i| f(i * 30, if i < 10 { &["a", "b"] } else { &["a"] }, 0))
            .collect();
        let s = summary(&v);
        let got: Vec<_> = s.people.iter().map(|p| (p.id.as_str(), p.ms)).collect();
        assert_eq!(got, [("a", 600_000), ("b", 300_000)]);
        assert_eq!((s.ms, s.most, s.unknown_ms), (600_000, 2, 0));
    }

    #[test]
    fn black_and_one_odd_face() {
        let black = Frame {
            t: 30_000,
            black: true,
            ..Frame::default()
        };
        let s = summary(&[f(0, &["a"], 0), black, f(60, &["a"], 1), f(90, &["a"], 0)]);
        assert_eq!((s.black, s.no_face, s.most), (1, 0, 1));
        assert_eq!(s.people[0].ms, 120_000);
    }

    #[test]
    fn looks_in_a_row_are_one_line_with_the_same_minutes() {
        let all: Vec<Frame> = (0..400)
            .map(|i| f(i * 3, if i < 200 { &["a", "b"] } else { &["a"] }, 0))
            .collect();
        let mut short: Vec<Frame> = Vec::new();
        for x in &all {
            if !short.last_mut().is_some_and(|l| l.extend(x, 30_000)) {
                short.push(x.clone());
            }
        }
        assert_eq!(short.len(), 2);
        assert_eq!(summary(&short), summary(&all));
        assert_eq!(summary(&all).people[0].ms, 1_200_000);
        let mut l = f(0, &["a"], 0);
        assert!(!l.extend(&f(60, &["a"], 0), 30_000), "a break in between");
    }

    #[test]
    fn one_odd_look_changes_nothing() {
        let mut s = Steady::default();
        assert_eq!(s.push(f(0, &["a"], 0)), None);
        assert_eq!(s.push(f(3, &["a"], 0)).unwrap().hosts, ["a"]);
        // Taken for someone else once, then turned away once.
        let x = s.push(f(6, &["b"], 0)).unwrap();
        assert_eq!((x.hosts, x.faces), (vec!["a".to_string()], 1));
        let x = s.push(f(9, &["a"], 0)).unwrap();
        assert_eq!((x.hosts, x.unknown), (vec!["a".to_string()], 0));
        let x = s.push(f(12, &[], 1)).unwrap();
        assert_eq!((x.hosts.len(), x.unknown), (0, 0), "b, a, nobody known");
        let x = s.push(f(15, &["a"], 0)).unwrap();
        assert_eq!(x.hosts, ["a"]);
        // Really gone, someone new there.
        s.push(f(18, &[], 1));
        let x = s.push(f(21, &[], 1)).unwrap();
        assert_eq!((x.hosts.len(), x.unknown, x.faces), (0, 1, 1));
        assert_eq!(s.push(f(60, &["a"], 0)), None, "starts over");
    }

    #[test]
    fn a_snapshot_every_five_minutes_still_joins() {
        let v: Vec<Frame> = (0..3).map(|i| f(i * 300, &["a"], 0)).collect();
        assert_eq!(summary(&v).people[0].ms, 900_000);
        assert_eq!(summary(&[]), Summary::default());
    }
}
