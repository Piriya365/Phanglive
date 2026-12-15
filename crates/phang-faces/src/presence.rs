//! From "who was seen in which snapshot" to minutes on camera. No pictures, no files.

use serde::{Deserialize, Serialize};

/// How long (ms) a host may go unseen (a product in front of the face, a black picture) and still
/// count as there.
pub const GAP: i64 = 120_000;
/// Between snapshots, when there are too few to tell.
const DEFAULT_STEP: i64 = 30_000;

/// What one snapshot showed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Frame {
    /// When, ms since 1970.
    pub t: i64,
    pub faces: u32,
    /// Enrolled hosts seen (their ids).
    pub hosts: Vec<String>,
    /// Faces of nobody enrolled; only their number is kept.
    pub unknown: u32,
    /// The video was not in the picture.
    pub black: bool,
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

/// The usual time between snapshots.
fn step(times: &[i64]) -> i64 {
    let mut d: Vec<i64> = times
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|d| (1..=300_000).contains(d))
        .collect();
    d.sort_unstable();
    d.get(d.len() / 2).copied().unwrap_or(DEFAULT_STEP)
}

/// Joins moments (in order) into pieces; each snapshot stands for `step`.
fn spans(seen: impl Iterator<Item = i64>, step: i64) -> Vec<[i64; 2]> {
    let mut out: Vec<[i64; 2]> = Vec::new();
    for t in seen {
        match out.last_mut() {
            Some(s) if t - s[1] <= GAP.max(step * 3 / 2) => s[1] = t,
            _ => out.push([t, t]),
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
fn most(counts: impl Iterator<Item = u32>) -> u32 {
    let mut v: Vec<u32> = counts.collect();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v.get(1).or(v.first()).copied().unwrap_or(0)
}

/// `frames` in time order.
pub fn summary(frames: &[Frame]) -> Summary {
    let times: Vec<i64> = frames.iter().map(|f| f.t).collect();
    let (Some(&start), Some(&last)) = (times.first(), times.last()) else {
        return Summary::default();
    };
    let step = step(&times);
    let mut ids: Vec<&String> = frames.iter().flat_map(|f| &f.hosts).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut people: Vec<Person> = ids
        .into_iter()
        .map(|id| {
            let spans = spans(
                frames.iter().filter(|f| f.hosts.contains(id)).map(|f| f.t),
                step,
            );
            Person {
                id: id.clone(),
                ms: total(&spans),
                spans,
            }
        })
        .collect();
    people.sort_by_key(|p| -p.ms);
    let unknown_spans = spans(frames.iter().filter(|f| f.unknown > 0).map(|f| f.t), step);
    Summary {
        start,
        end: last + step,
        ms: total(&spans(times.iter().copied(), step)),
        snapshots: frames.len(),
        black: frames.iter().filter(|f| f.black).count(),
        no_face: frames.iter().filter(|f| !f.black && f.faces == 0).count(),
        people,
        unknown_ms: total(&unknown_spans),
        unknown_spans,
        unknown_most: most(frames.iter().map(|f| f.unknown)),
        most: most(frames.iter().map(|f| f.faces)),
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
        }
    }

    #[test]
    fn hidden_face_counts_but_a_break_does_not() {
        let s = spans([0, 30_000, 120_000, 600_000].into_iter(), 30_000);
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
    fn a_snapshot_every_five_minutes_still_joins() {
        let v: Vec<Frame> = (0..3).map(|i| f(i * 300, &["a"], 0)).collect();
        assert_eq!(summary(&v).people[0].ms, 900_000);
        assert_eq!(summary(&[]), Summary::default());
    }
}
