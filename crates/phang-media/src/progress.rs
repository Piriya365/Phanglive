//! Progress parsing and the playlist position tracker (Go `readProgress` + `onProgress`),
//! plus the resume plan used after ffmpeg crashes (new in Rust: Go restarted the playlist from
//! the first clip, so viewers saw clips again).
//!
//! The tracker is pure: it returns [`Action`]s in Go's order and the supervisor carries them
//! out (database rows, session log, pin queue, events).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::consts::{
    RESUME_MAX_ENTRIES, RESUME_MIN_INPOINT_SECONDS, RESUME_SPAN_SECONDS, RESUME_TAIL_SKIP_SECONDS,
};

/// Go `pinCue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PinCue {
    pub id: String,
    pub product: String,
    pub offset_seconds: i64,
    pub duration_seconds: i64,
    pub product_id: String,
}

/// What the tracker needs from a clip.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackClip {
    pub name: String,
    pub duration: f64,
    pub cues: Vec<PinCue>,
}

/// Go `readProgress` line filter: `out_time_us=<int>` (value trimmed, key exact, negative or
/// unparsable skipped) → seconds.
pub fn parse_progress_line(line: &str) -> Option<f64> {
    let (k, v) = line.split_once('=')?;
    if k != "out_time_us" {
        return None;
    }
    let us: i64 = v.trim().parse().ok()?;
    if us < 0 {
        return None;
    }
    Some(us as f64 / 1e6)
}

/// One side effect of a progress tick, in the order Go performs them.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// `UPDATE sessions SET state='live'` + log `info/live ส่งภาพขึ้นไลฟ์แล้ว`.
    WentLive,
    /// `UPDATE sessions SET clips_played=?` + log `info/clip เล่นคลิป i/n: name (รอบที่ k)`.
    ClipStarted {
        clips_played: i64,
        index: usize,
        loop_number: i64,
    },
    /// log `info/pin ถึงเวลาเลิกปักหมุด: product`, then (if the product has an id and auto-pin
    /// is on) queue `unpin`.
    Unpin { product: String, product_id: String },
    /// (if the product has an id and auto-pin is on) queue `pin`, then
    /// `UPDATE sessions SET pins_fired=?` + log `pin/pin ถึงเวลาปักหมุดสินค้า: product`.
    Pin {
        product: String,
        product_id: String,
        pins_fired: i64,
    },
}

/// Maps the elapsed time of the current ffmpeg run onto the session's continuous ("virtual")
/// playlist time. Go has only the identity map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunMap {
    /// Virtual time at which this run starts.
    pub base: f64,
    /// Length of the run's list file (it loops with `-stream_loop -1`); 0 = no wrap correction.
    pub file_cycle: f64,
    /// Virtual time one pass of the list file covers.
    pub virt_cycle: f64,
}

impl RunMap {
    pub const IDENTITY: RunMap = RunMap {
        base: 0.0,
        file_cycle: 0.0,
        virt_cycle: 0.0,
    };

    pub fn virtual_time(&self, run_elapsed: f64) -> f64 {
        if self.file_cycle > 0.0 && run_elapsed >= self.file_cycle {
            let n = (run_elapsed / self.file_cycle).floor();
            self.base + n * self.virt_cycle + (run_elapsed - n * self.file_cycle)
        } else {
            self.base + run_elapsed
        }
    }
}

/// Where a restarted ffmpeg run should begin.
#[derive(Debug, Clone, PartialEq)]
pub struct ResumePlan {
    /// `None` = use the session's original list (start of the playlist, Go behaviour).
    pub list: Option<Vec<ListEntry>>,
    pub map: RunMap,
}

/// One entry of a resume list.
#[derive(Debug, Clone, PartialEq)]
pub struct ListEntry {
    pub clip: usize,
    /// concat `inpoint` in seconds (only on the first entry).
    pub inpoint: Option<f64>,
}

/// Plan the next run so the playlist continues where the last one stopped, without playing a
/// clip again: the interrupted clip continues from its offset (concat `inpoint`), then the rest
/// of the playlist, then the whole playlist repeated (so the file only wraps after
/// [`RESUME_SPAN_SECONDS`]; if it does wrap, [`RunMap`] accounts for the jump).
///
/// `virt` is the last virtual time reported. Durations ≤ 0 everywhere, or nothing played yet,
/// fall back to the original list from the start.
pub fn plan_resume(durations: &[f64], virt: f64) -> ResumePlan {
    let total: f64 = durations.iter().sum();
    let n = durations.len();
    if n == 0 || total <= 0.0 || virt <= 0.0 {
        return ResumePlan {
            list: None,
            map: RunMap {
                base: virt.max(0.0),
                ..RunMap::IDENTITY
            },
        };
    }
    let lp = (virt / total).floor();
    let mut pos = virt - lp * total;
    let mut k = n - 1;
    let mut start_k = 0.0;
    for (i, d) in durations.iter().enumerate() {
        if pos < *d || i == n - 1 {
            k = i;
            break;
        }
        pos -= d;
        start_k += d;
    }
    let mut cycle = lp;
    let mut p = pos;
    if p >= durations[k] - RESUME_TAIL_SKIP_SECONDS {
        // practically at the end of the clip: start with the next one
        start_k += durations[k];
        k += 1;
        p = 0.0;
        if k == n {
            k = 0;
            start_k = 0.0;
            cycle += 1.0;
        }
    }
    if p < RESUME_MIN_INPOINT_SECONDS {
        p = 0.0;
    }
    let base = cycle * total + start_k + p;
    if p == 0.0 {
        // clean clip boundary: the rotated playlist loops exactly like the original
        if k == 0 {
            return ResumePlan {
                list: None,
                map: RunMap {
                    base,
                    ..RunMap::IDENTITY
                },
            };
        }
        let list = (k..n)
            .chain(0..k)
            .map(|clip| ListEntry {
                clip,
                inpoint: None,
            })
            .collect();
        return ResumePlan {
            list: Some(list),
            map: RunMap {
                base,
                ..RunMap::IDENTITY
            },
        };
    }
    let by_span = (RESUME_SPAN_SECONDS / total).ceil().max(1.0) as usize;
    let by_lines = (RESUME_MAX_ENTRIES / n).max(1);
    let repeats = by_span.min(by_lines);
    let mut list = vec![ListEntry {
        clip: k,
        inpoint: Some(p),
    }];
    list.extend((k + 1..n).map(|clip| ListEntry {
        clip,
        inpoint: None,
    }));
    for _ in 0..repeats {
        list.extend((0..n).map(|clip| ListEntry {
            clip,
            inpoint: None,
        }));
    }
    let pos_in_cycle = start_k + p;
    ResumePlan {
        list: Some(list),
        map: RunMap {
            base,
            file_cycle: (total - pos_in_cycle) + repeats as f64 * total,
            virt_cycle: (repeats as f64 + 1.0) * total,
        },
    }
}

/// Text of a resume list (`file '…'` + `inpoint …` lines).
pub fn resume_list_text(entries: &[ListEntry], paths: &[String]) -> String {
    let mut out = String::new();
    for e in entries {
        out.push_str(&crate::args::concat_file_line(&paths[e.clip]));
        if let Some(p) = e.inpoint {
            out.push_str(&format!("inpoint {p:.3}\n"));
        }
    }
    out
}

/// Go `liveSession` playback fields + `onProgress`.
#[derive(Debug, Clone)]
pub struct Tracker {
    clips: Vec<TrackClip>,
    total: f64,
    /// Go `State != "starting"`.
    pub live: bool,
    /// Last virtual elapsed time.
    pub elapsed: f64,
    pub loops: i64,
    pub cur_index: usize,
    pub cur_offset: f64,
    pub pinned: String,
    pinned_till: f64,
    pinned_clip: String,
    pinned_pid: String,
    fired: HashSet<String>,
    pub clips_done: i64,
    pub pins_fired: i64,
    run: RunMap,
}

impl Tracker {
    pub fn new(clips: Vec<TrackClip>) -> Self {
        let total = clips.iter().map(|c| c.duration).sum();
        Tracker {
            clips,
            total,
            live: false,
            elapsed: 0.0,
            loops: 0,
            cur_index: 0,
            cur_offset: 0.0,
            pinned: String::new(),
            pinned_till: 0.0,
            pinned_clip: String::new(),
            pinned_pid: String::new(),
            fired: HashSet::new(),
            clips_done: 0,
            pins_fired: 0,
            run: RunMap::IDENTITY,
        }
    }

    pub fn clips(&self) -> &[TrackClip] {
        &self.clips
    }

    pub fn total(&self) -> f64 {
        self.total
    }

    /// Start a new ffmpeg run mapped with `map`.
    pub fn set_run(&mut self, map: RunMap) {
        self.run = map;
    }

    /// Plan the restart from the last reported position.
    pub fn plan_resume(&self) -> ResumePlan {
        let d: Vec<f64> = self.clips.iter().map(|c| c.duration).collect();
        plan_resume(&d, self.elapsed)
    }

    /// One `out_time_us` value of the current run (seconds). Go `onProgress`.
    pub fn on_progress(&mut self, run_elapsed: f64) -> Vec<Action> {
        let mut out = Vec::new();
        if !self.live {
            self.live = true;
            out.push(Action::WentLive);
        }
        let elapsed = self.run.virtual_time(run_elapsed);
        self.elapsed = elapsed;
        if self.total <= 0.0 {
            return out;
        }
        let lp = (elapsed / self.total) as i64;
        let mut pos = elapsed - lp as f64 * self.total;
        let mut idx = 0;
        let n = self.clips.len();
        for (i, c) in self.clips.iter().enumerate() {
            if pos < c.duration || i == n - 1 {
                idx = i;
                break;
            }
            pos -= c.duration;
        }
        if lp != self.loops || idx != self.cur_index || self.clips_done == 0 {
            if self.clips_done > 0 || elapsed > 0.0 {
                self.clips_done += 1;
                out.push(Action::ClipStarted {
                    clips_played: self.clips_done,
                    index: idx,
                    loop_number: lp + 1,
                });
            }
            self.loops = lp;
            self.cur_index = idx;
        }
        self.cur_offset = pos;
        let clip_key = format!("{lp}:{idx}");
        if !self.pinned.is_empty()
            && self.pinned_till > 0.0
            && self.pinned_clip == clip_key
            && pos >= self.pinned_till
        {
            out.push(Action::Unpin {
                product: self.pinned.clone(),
                product_id: self.pinned_pid.clone(),
            });
            self.pinned.clear();
            self.pinned_till = 0.0;
            self.pinned_clip.clear();
            self.pinned_pid.clear();
        }
        let clip_len = self.clips[idx].duration;
        for cue in &self.clips[idx].cues {
            let at = cue.offset_seconds as f64;
            let key = format!("{clip_key}:{}", cue.id);
            if self.fired.contains(&key) || pos < at || (clip_len > 0.0 && at >= clip_len) {
                continue;
            }
            self.fired.insert(key);
            self.pinned = cue.product.clone();
            self.pinned_till = 0.0;
            self.pinned_clip = clip_key.clone();
            self.pinned_pid = cue.product_id.clone();
            if cue.duration_seconds > 0
                && (clip_len <= 0.0 || at + (cue.duration_seconds as f64) < clip_len)
            {
                self.pinned_till = at + cue.duration_seconds as f64;
            }
            self.pins_fired += 1;
            out.push(Action::Pin {
                product: cue.product.clone(),
                product_id: cue.product_id.clone(),
                pins_fired: self.pins_fired,
            });
        }
        out
    }

    /// Go `Status` next-pin part: the nearest cue ahead in the current clip.
    pub fn next_pin(&self) -> (String, f64) {
        let mut best = -1.0;
        let mut name = String::new();
        if let Some(c) = self.clips.get(self.cur_index) {
            for cue in &c.cues {
                let d = cue.offset_seconds as f64 - self.cur_offset;
                if d > 0.0 && (best < 0.0 || d < best) {
                    best = d;
                    name = cue.product.clone();
                }
            }
        }
        (name, if best > 0.0 { best } else { 0.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines() {
        let cases = [
            ("out_time_us=1500000", Some(1.5)),
            ("out_time_us= 2000000 ", Some(2.0)),
            ("out_time_us=+3000000", Some(3.0)),
            ("out_time_us=0", Some(0.0)),
            ("out_time_us=-1", None),
            ("out_time_us=N/A", None),
            ("out_time_us=1.5", None),
            ("out_time_ms=1500000", None),
            (" out_time_us=1", None),
            ("out_time=00:00:01.500000", None),
            ("progress=continue", None),
            ("out_time_us", None),
            ("", None),
        ];
        for (line, want) in cases {
            assert_eq!(parse_progress_line(line), want, "{line:?}");
        }
    }

    fn clip(name: &str, d: f64, cues: &[(&str, i64, i64, &str)]) -> TrackClip {
        TrackClip {
            name: name.into(),
            duration: d,
            cues: cues
                .iter()
                .map(|(id, off, dur, pid)| PinCue {
                    id: (*id).into(),
                    product: format!("P{id}"),
                    offset_seconds: *off,
                    duration_seconds: *dur,
                    product_id: (*pid).into(),
                })
                .collect(),
        }
    }

    fn started(a: &[Action]) -> Vec<(i64, usize, i64)> {
        a.iter()
            .filter_map(|x| match x {
                Action::ClipStarted {
                    clips_played,
                    index,
                    loop_number,
                } => Some((*clips_played, *index, *loop_number)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn on_progress_table() {
        let mut t = Tracker::new(vec![
            clip("a", 10.0, &[("c1", 2, 3, "p1"), ("c2", 9, 5, "")]),
            clip("b", 5.0, &[("c3", 0, 0, "p3"), ("c4", 5, 1, "p4")]),
        ]);
        // (elapsed, expected actions)
        let a = t.on_progress(0.0);
        assert_eq!(a, vec![Action::WentLive]); // elapsed 0 and nothing done: no clip count yet
        assert_eq!((t.cur_index, t.loops, t.clips_done), (0, 0, 0));
        let a = t.on_progress(0.5);
        assert_eq!(started(&a), vec![(1, 0, 1)]);
        let a = t.on_progress(2.0);
        assert_eq!(
            a,
            vec![Action::Pin {
                product: "Pc1".into(),
                product_id: "p1".into(),
                pins_fired: 1
            }]
        );
        assert_eq!(t.pinned, "Pc1");
        assert!(t.on_progress(4.9).is_empty());
        // unpin at offset+duration = 5 (inside the 10 s clip)
        assert_eq!(
            t.on_progress(5.0),
            vec![Action::Unpin {
                product: "Pc1".into(),
                product_id: "p1".into()
            }]
        );
        // c2 at 9 s with 5 s duration runs past the clip end: stays pinned (no unpin time)
        let a = t.on_progress(9.0);
        assert_eq!(a.len(), 1);
        assert_eq!(t.pinned, "Pc2");
        // clip b at 10 s: counted, c3 at 0 fires; c4 at 5 ≥ length 5 is rejected
        let a = t.on_progress(10.0);
        assert_eq!(started(&a), vec![(2, 1, 1)]);
        assert!(matches!(&a[1], Action::Pin { product, .. } if product == "Pc3"));
        assert_eq!(a.len(), 2);
        assert!(t.on_progress(14.99).is_empty());
        // Go's next pin does not skip a cue the clip is too short for
        let (name, inn) = t.next_pin();
        assert_eq!(name, "Pc4");
        assert!((inn - 0.01).abs() < 1e-9);
        // loop 2: clip a again, cues fire again (new loop key)
        let a = t.on_progress(15.0);
        assert_eq!(started(&a), vec![(3, 0, 2)]);
        let a = t.on_progress(17.0);
        assert_eq!(a.len(), 1);
        assert_eq!(t.pins_fired, 4);
        assert_eq!(t.next_pin(), ("Pc2".into(), 7.0));
        // a jump back in time inside the same clip does not refire
        assert!(t.on_progress(16.5).is_empty());
    }

    #[test]
    fn last_clip_absorbs_overrun_and_zero_total() {
        let mut t = Tracker::new(vec![clip("a", 1.0, &[]), clip("b", 1.0, &[])]);
        t.on_progress(1.999);
        assert_eq!(t.cur_index, 1);
        let mut z = Tracker::new(vec![clip("a", 0.0, &[])]);
        assert_eq!(z.on_progress(5.0), vec![Action::WentLive]);
        assert_eq!(z.on_progress(6.0), vec![]);
        assert_eq!(z.clips_done, 0);
    }

    #[test]
    fn resume_plan_table() {
        let d = [3.0, 3.0, 3.0];
        // nothing played: original list
        assert_eq!(plan_resume(&d, 0.0).list, None);
        // mid clip 1 (green) at 1.5 s, first loop
        let p = plan_resume(&d, 4.5);
        let l = p.list.unwrap();
        assert_eq!(
            l[0],
            ListEntry {
                clip: 1,
                inpoint: Some(1.5)
            }
        );
        assert_eq!(l[1].clip, 2);
        assert_eq!(l[2].clip, 0);
        assert_eq!(p.map.base, 4.5);
        let repeats = (l.len() - 2) / 3;
        assert_eq!(p.map.file_cycle, 4.5 + repeats as f64 * 9.0);
        // near the end of a clip → next clip, clean boundary → rotated list
        let p = plan_resume(&d, 5.8);
        assert_eq!(
            p.list.unwrap().iter().map(|e| e.clip).collect::<Vec<_>>(),
            vec![2, 0, 1]
        );
        assert_eq!(
            p.map,
            RunMap {
                base: 6.0,
                ..RunMap::IDENTITY
            }
        );
        // end of the last clip of loop 3 → start of loop 4 = original list from virtual 27
        let p = plan_resume(&d, 26.9);
        assert_eq!(p.list, None);
        assert_eq!(p.map.base, 27.0);
        // second loop, clip 0 at 1 s
        let p = plan_resume(&d, 10.0);
        assert_eq!(p.map.base, 10.0);
        assert_eq!(p.list.as_ref().unwrap()[0].inpoint, Some(1.0));
        // no durations known: Go behaviour (start over)
        assert_eq!(plan_resume(&[0.0, 0.0], 12.0).list, None);
    }

    #[test]
    fn resumed_run_never_recounts_a_clip() {
        let clips = vec![
            clip("red", 3.0, &[("r", 1, 0, "")]),
            clip("green", 3.0, &[("g", 1, 0, "")]),
            clip("blue", 3.0, &[]),
        ];
        let mut t = Tracker::new(clips);
        let mut seen = Vec::new();
        let mut e = 0.0;
        while e <= 4.5 {
            seen.extend(started(&t.on_progress(e)));
            e += 0.25;
        }
        // crash in green at 4.5 → resume
        let plan = t.plan_resume();
        t.set_run(plan.map);
        let mut e = 0.0;
        let mut pins = 0;
        while e <= 9.0 {
            let a = t.on_progress(e);
            pins += a.iter().filter(|x| matches!(x, Action::Pin { .. })).count();
            seen.extend(started(&a));
            e += 0.25;
        }
        let order: Vec<usize> = seen.iter().map(|s| s.1).collect();
        assert_eq!(order, vec![0, 1, 2, 0, 1]);
        let played: Vec<i64> = seen.iter().map(|s| s.0).collect();
        assert_eq!(played, vec![1, 2, 3, 4, 5]);
        // green's cue (at 1 s) fired before the crash and does not fire again in loop 1;
        // red's and green's cues fire in loop 2
        assert_eq!(pins, 2);
    }

    #[test]
    fn run_map_wrap() {
        let m = RunMap {
            base: 4.5,
            file_cycle: 13.5,
            virt_cycle: 18.0,
        };
        assert_eq!(m.virtual_time(0.0), 4.5);
        assert_eq!(m.virtual_time(13.0), 17.5);
        // the file wraps back to the partial clip: virtual jumps to the same spot one cycle on
        assert_eq!(m.virtual_time(13.5), 22.5);
        assert_eq!(m.virtual_time(27.0), 40.5);
    }

    #[test]
    fn resume_list_text_format() {
        let paths = vec!["/a.mp4".to_string(), "/b'c.mp4".to_string()];
        let text = resume_list_text(
            &[
                ListEntry {
                    clip: 1,
                    inpoint: Some(1.25),
                },
                ListEntry {
                    clip: 0,
                    inpoint: None,
                },
            ],
            &paths,
        );
        assert_eq!(text, "file '/b'\\''c.mp4'\ninpoint 1.250\nfile '/a.mp4'\n");
    }
}
