//! The app's log: one file a day, `<data>/logs/phanglive-YYYY-MM-DD.log`, so that what went wrong
//! can be looked up afterwards. [`log!`] writes a line there and to stderr; before [`open`] (tests,
//! the command-line engine) only to stderr.
//!
//! The seller may send a file to someone for help: stream addresses (they end in the stream key),
//! what comes after `?` in an address, and anything that looks like a key or token never get in.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};

/// The folder under the data folder.
pub const DIR: &str = "logs";
const KEEP_FILES: usize = 14;
/// A day's file stops here: something that goes wrong over and over must not fill the disk.
const MAX_BYTES: u64 = 5 * 1024 * 1024;
const MAX_LINE: usize = 2000;
/// Letters and digits in a row: longer than any id the app uses, shorter than keys and tokens.
const TOKEN: usize = 33;

struct Log {
    dir: PathBuf,
    day: String,
    /// `None`: it can't be written, or the day's file is full.
    file: Option<File>,
    bytes: u64,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// Writes a line like `eprintln!`, and into the day's file.
#[macro_export]
macro_rules! log {
    ($($a:tt)*) => { $crate::write(&format!($($a)*)) };
}

/// From now on lines go to `<data>/logs` too, and so do panics.
pub fn open(data_dir: &Path) {
    *lock() = Some(Log::new(data_dir.join(DIR)));
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| {
            // Not through `write`: the panic may have come while the log was held.
            if let Ok(mut l) = LOG.try_lock()
                && let Some(l) = l.as_mut()
            {
                l.line(&format!("panic: {p}"));
            }
            before(p);
        }));
    });
}

pub fn write(text: &str) {
    eprintln!("{text}");
    if let Some(l) = lock().as_mut() {
        l.line(text);
    }
}

fn lock() -> std::sync::MutexGuard<'static, Option<Log>> {
    LOG.lock().unwrap_or_else(|e| e.into_inner())
}

impl Log {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            day: String::new(),
            file: None,
            bytes: 0,
        }
    }

    fn line(&mut self, text: &str) {
        let now = chrono::Local::now();
        self.line_at(
            &now.format("%Y-%m-%d").to_string(),
            &now.format("%H:%M:%S").to_string(),
            text,
        );
    }

    fn line_at(&mut self, day: &str, time: &str, text: &str) {
        if self.day != day {
            self.day = day.to_string();
            let opened = self.start();
            (self.file, self.bytes) = opened.map_or((None, 0), |(f, n)| (Some(f), n));
        }
        let Some(f) = &mut self.file else {
            return;
        };
        let mut line = format!("{time} {}\n", clean(text));
        let full = self.bytes + line.len() as u64 > MAX_BYTES;
        if full {
            line = format!("{time} the file is full, nothing more today\n");
        }
        let _ = f.write_all(line.as_bytes());
        self.bytes += line.len() as u64;
        if full {
            self.file = None;
        }
    }

    /// The day's file, after deleting the oldest ones.
    fn start(&self) -> io::Result<(File, u64)> {
        fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(format!("phanglive-{}.log", self.day));
        let f = File::options().create(true).append(true).open(path)?;
        let bytes = f.metadata()?.len();
        let mut all: Vec<PathBuf> = fs::read_dir(&self.dir)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                name.starts_with("phanglive-") && name.ends_with(".log")
            })
            .collect();
        all.sort();
        for old in &all[..all.len().saturating_sub(KEEP_FILES)] {
            let _ = fs::remove_file(old);
        }
        Ok((f, bytes))
    }
}

/// One line, without what nobody else may see (see the top).
fn clean(text: &str) -> String {
    let mut out = String::new();
    for (i, word) in text.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let low = word.to_ascii_lowercase();
        if let Some(at) = low.find("rtmp://").or_else(|| low.find("rtmps://")) {
            out.push_str(&word[..at]);
            out.push_str("rtmp://…");
        } else if let Some(at) = low.find("://").and_then(|_| word.find('?')) {
            tokens(&word[..at], &mut out);
            out.push_str("?…");
        } else {
            tokens(word, &mut out);
        }
        if out.len() > MAX_LINE {
            out.push('…');
            break;
        }
    }
    out
}

/// `word` with long runs of letters and digits cut to their first four.
fn tokens(word: &str, out: &mut String) {
    let of_token = |c: char| c.is_ascii_alphanumeric() || "_+=".contains(c);
    let mut rest = word;
    while let Some(c) = rest.chars().next() {
        let same = of_token(c);
        let end = rest.find(|c| of_token(c) != same).unwrap_or(rest.len());
        let (run, after) = rest.split_at(end);
        if same && run.len() >= TOKEN {
            out.push_str(&run[..4]);
            out.push('…');
        } else {
            out.push_str(run);
        }
        rest = after;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_tokens_stay_out() {
        for (text, want) in [
            ("hub hub-3-x: not live", "hub hub-3-x: not live"),
            ("แปลก\nสองบรรทัด", "แปลก สองบรรทัด"),
            (
                "to rtmps://push.tiktok.com/live/stream-123?sign=abc failed",
                "to rtmp://… failed",
            ),
            (
                "(https://www.tiktok.com/@shop/live?enter=1&t=2), again",
                "(https://www.tiktok.com/@shop/live?…",
            ),
            (
                "Bearer 0123456789abcdef0123456789abcdef0123",
                "Bearer 0123…",
            ),
            (
                "x-908db3abd74c095d13edec55:7720843979222354696",
                "x-908db3abd74c095d13edec55:7720843979222354696",
            ),
        ] {
            let got = clean(text);
            assert!(got.starts_with(want), "{got}");
            assert!(!got.contains("sign=") && !got.contains("enter="), "{got}");
        }
        assert!(clean(&"ก ".repeat(5000)).len() < MAX_LINE + 10);
    }

    #[test]
    fn a_file_a_day_and_only_the_latest() {
        let dir = std::env::temp_dir().join(format!("phang-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut l = Log::new(dir.clone());
        for d in 1..=20 {
            l.line_at(&format!("2026-12-{d:02}"), "10:00:00", "hello");
        }
        fs::write(dir.join("mine.txt"), "x").unwrap();
        l.line_at("2026-12-20", "10:00:01", "again");
        let last = fs::read_to_string(dir.join("phanglive-2026-12-20.log")).unwrap();
        assert_eq!(last, "10:00:00 hello\n10:00:01 again\n");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), KEEP_FILES + 1);
        assert!(!dir.join("phanglive-2026-12-06.log").exists());
        // Started again the same day: goes on in the same file, and stops when it is full.
        let mut l = Log::new(dir.clone());
        l.line_at("2026-12-20", "11:00:00", "restarted");
        l.bytes = MAX_BYTES;
        l.line_at("2026-12-20", "11:00:01", "too much");
        l.line_at("2026-12-20", "11:00:02", "nothing");
        let last = fs::read_to_string(dir.join("phanglive-2026-12-20.log")).unwrap();
        assert!(last.starts_with("10:00:00 hello"));
        assert!(last.ends_with("11:00:01 the file is full, nothing more today\n"));
        l.line_at("2026-12-21", "00:00:01", "new day");
        assert!(dir.join("phanglive-2026-12-21.log").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
