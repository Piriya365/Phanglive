//! The recognizer in a process of its own.
//!
//! Apple's recognizer stops answering now and then (macOS 14.5: after 200 to 300 files in one
//! process; its service sits idle and the answer never comes), and may not recover: once, an
//! hour and a half into a live, no file got an answer any more. Every task given up also kept
//! the process busy without end (the framework tells itself, over and over, that stopping the
//! task failed): the app used three cores until it was closed. Each file leaves a few Mach
//! ports behind, too. Nothing inside the process clears any of it; it all ends with the process.
//!
//! So the app runs its own program once more, with [`ARG`] and no window, and gives that worker
//! one file at a time: a JSON line in, a JSON line out. No answer in time: the worker is killed
//! and the next file gets a new one. To macOS the worker is part of the app, so what the seller
//! allowed the app counts for it too.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, TryLockError};
use std::time::{Duration, Instant};

use objc2_foundation::{NSDate, NSRunLoop};
use serde_json::{Value, json};

use super::{Access, Heard, Ready, TOO_LONG, Word, imp};

/// The program's argument that makes it a worker.
pub const ARG: &str = "--speech-worker";
/// Files one worker does before a new one takes over (25 minutes of a live): well before the
/// recognizer was seen to stop answering.
const MOST_FILES: u32 = 100;
/// A new worker has to load the recognizer first; more than this is not coming.
const READY_WAIT: Duration = Duration::from_secs(30);
const DIED: &str = "ตัวถอดเสียงปิดไปเอง";

static WORKER: Mutex<Option<Worker>> = Mutex::new(None);

struct Worker {
    child: Child,
    questions: ChildStdin,
    answers: mpsc::Receiver<Value>,
    asked: u32,
    used: Instant,
}

impl Worker {
    fn start(mut program: Command) -> Result<Worker, String> {
        let mut child = program
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("เปิดตัวถอดเสียงไม่ได้: {e}"))?;
        let (Some(questions), Some(out)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(DIED.into());
        };
        let (tx, answers) = mpsc::channel();
        // Ends with the worker (its end of the pipe closes).
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                // Anything else a framework may print is not an answer.
                if let Ok(v @ Value::Object(_)) = serde_json::from_str(&line)
                    && tx.send(v).is_err()
                {
                    break;
                }
            }
        });
        Ok(Worker {
            child,
            questions,
            answers,
            asked: 0,
            used: Instant::now(),
        })
    }

    /// Whether it can take one more question.
    fn fit(&mut self) -> bool {
        self.asked < MOST_FILES && matches!(self.child.try_wait(), Ok(None))
    }

    /// One question, one answer. An error: it gave none, and is of no more use.
    fn ask(&mut self, question: &Value, wait: Duration) -> Result<Value, String> {
        self.asked += 1;
        writeln!(self.questions, "{question}")
            .and_then(|()| self.questions.flush())
            .map_err(|_| DIED)?;
        let answer = self.answers.recv_timeout(wait).map_err(|e| match e {
            RecvTimeoutError::Timeout => TOO_LONG,
            RecvTimeoutError::Disconnected => DIED,
        })?;
        self.used = Instant::now();
        Ok(answer)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Asks the worker in `slot`, or a new one of `program`. One that gave no answer, or an error
/// (possibly the first sign that its recognizer is broken), is not used again.
fn ask(
    slot: &mut Option<Worker>,
    program: impl FnOnce() -> Result<Command, String>,
    question: &Value,
    wait: Duration,
) -> Result<Value, String> {
    // One that is not fit ends here.
    let mut worker = match slot.take().and_then(|mut w| w.fit().then_some(w)) {
        Some(w) => w,
        None => Worker::start(program()?)?,
    };
    let answer = worker.ask(question, wait)?;
    if let Some(e) = answer.get("error").and_then(Value::as_str) {
        return Err(e.to_string());
    }
    *slot = Some(worker);
    Ok(answer)
}

fn myself() -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|e| format!("เปิดตัวถอดเสียงไม่ได้: {e}"))?;
    let mut c = Command::new(exe);
    c.arg(ARG);
    Ok(c)
}

pub fn transcribe(
    file: &Path,
    locale: &str,
    hints: &[String],
    wait: Duration,
) -> Result<Heard, String> {
    let file = file.to_str().ok_or("bad path")?;
    let q = json!({"do": "text", "file": file, "locale": locale, "hints": hints});
    let mut slot = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    ask(&mut slot, myself, &q, wait).map(|a| heard_from(&a))
}

pub fn ready(locale: &str) -> Ready {
    // At work on a file: it is there.
    let mut slot = match WORKER.try_lock() {
        Ok(s) => s,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => return Ready::Yes,
    };
    let q = json!({"do": "ready", "locale": locale});
    match ask(&mut slot, myself, &q, READY_WAIT) {
        Err(e) => Ready::Later(e),
        Ok(a) => {
            let why = a["why"].as_str().unwrap_or_default().to_string();
            match a["ready"].as_str() {
                Some("yes") => Ready::Yes,
                Some("never") => Ready::Never(why),
                _ => Ready::Later(why),
            }
        }
    }
}

pub fn close_idle(after: Duration) {
    let mut slot = match WORKER.try_lock() {
        Ok(s) => s,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    if slot.as_ref().is_some_and(|w| w.used.elapsed() >= after) {
        *slot = None;
    }
}

/// The worker itself: answers until the app is gone, then exits.
pub fn serve() -> ! {
    let app = std::os::unix::process::parent_id();
    std::thread::spawn(|| {
        let (tx, questions) = mpsc::channel::<Value>();
        std::thread::spawn(move || {
            for q in questions {
                println!("{}", answer(&q));
            }
        });
        // Read apart from the work: the app going away is noticed even while the recognizer
        // does not answer.
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if let Ok(q) = serde_json::from_str(&line) {
                let _ = tx.send(q);
            }
        }
        std::process::exit(0);
    });
    // The main thread runs its loop, as an app's does: the framework may count on it.
    loop {
        NSRunLoop::mainRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(5.0));
        if std::os::unix::process::parent_id() != app {
            std::process::exit(0);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn answer(q: &Value) -> Value {
    let s = |k: &str| q[k].as_str().unwrap_or_default();
    if imp::access() != Access::Allowed {
        return json!({"error": "โปรเซสถอดเสียงไม่ได้รับอนุญาต"});
    }
    match s("do") {
        "ready" => match imp::ready(s("locale")) {
            Ready::Yes => json!({"ready": "yes"}),
            Ready::Later(why) => json!({"ready": "later", "why": why}),
            Ready::Never(why) => json!({"ready": "never", "why": why}),
        },
        "text" => {
            let hints: Vec<String> = q["hints"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|h| h.as_str().map(str::to_string))
                .collect();
            match imp::transcribe(Path::new(s("file")), s("locale"), &hints) {
                Ok(h) => answer_of(&h),
                Err(e) => json!({"error": e}),
            }
        }
        other => json!({"error": format!("unknown question {other}")}),
    }
}

fn answer_of(h: &Heard) -> Value {
    let words: Vec<Value> = h
        .words
        .iter()
        .map(|w| json!([w.at, w.dur, w.text]))
        .collect();
    json!({"text": h.text, "words": words})
}

fn heard_from(a: &Value) -> Heard {
    Heard {
        text: a["text"].as_str().unwrap_or_default().to_string(),
        words: a["words"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| {
                Some(Word {
                    at: w[0].as_f64()?,
                    dur: w[1].as_f64()?,
                    text: w[2].as_str()?.to_string(),
                })
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worker that is a shell script.
    fn script(s: &str) -> Result<Command, String> {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", s]);
        Ok(c)
    }

    const ECHO: &str =
        r#"while read -r q; do echo noise; echo 7; echo "{\"text\":\"hi $$\"}"; done"#;
    const SOON: Duration = Duration::from_secs(20);

    fn gone(pid: u32) -> bool {
        !Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    #[test]
    fn one_worker_answers_many() {
        let mut slot = None;
        let a = ask(&mut slot, || script(ECHO), &json!({}), SOON).unwrap();
        let b = ask(&mut slot, || Err("not needed".into()), &json!({}), SOON).unwrap();
        // The same process both times; what is not an answer is skipped.
        assert_eq!(a, b);
        assert!(heard_from(&a).text.starts_with("hi "));
        // Enough done: the next question goes to a new one.
        let pid = slot.as_ref().unwrap().child.id();
        slot.as_mut().unwrap().asked = MOST_FILES;
        let c = ask(&mut slot, || script(ECHO), &json!({}), SOON).unwrap();
        assert_ne!(a, c);
        assert!(gone(pid));
    }

    #[test]
    fn a_worker_that_does_not_answer_is_killed_and_replaced() {
        let mut slot = None;
        // Answers once, then hangs (and would ignore a polite request to stop).
        let hangs = r#"trap '' TERM; read -r q; echo '{"text":"a"}'; read -r q; exec sleep 600"#;
        ask(&mut slot, || script(hangs), &json!({}), SOON).unwrap();
        let pid = slot.as_ref().unwrap().child.id();
        let none = || Err("not needed".into());
        let r = ask(&mut slot, none, &json!({}), Duration::from_millis(300));
        assert_eq!(r, Err(TOO_LONG.to_string()));
        assert!(slot.is_none());
        assert!(gone(pid));
        assert!(ask(&mut slot, || script(ECHO), &json!({}), SOON).is_ok());
    }

    #[test]
    fn a_worker_that_died_or_failed_is_replaced() {
        let mut slot = None;
        // Quits on the first question.
        let r = ask(&mut slot, || script("read -r q"), &json!({}), SOON);
        assert_eq!(r, Err(DIED.to_string()));
        assert!(slot.is_none());
        // Reports an error.
        let bad = r#"while read -r q; do echo '{"error":"no"}'; done"#;
        assert_eq!(
            ask(&mut slot, || script(bad), &json!({}), SOON),
            Err("no".to_string())
        );
        assert!(slot.is_none());
        // Died between two questions: the next one does not pay for it.
        ask(&mut slot, || script(ECHO), &json!({}), SOON).unwrap();
        let w = slot.as_mut().unwrap();
        w.child.kill().unwrap();
        w.child.wait().unwrap();
        assert!(ask(&mut slot, || script(ECHO), &json!({}), SOON).is_ok());
    }

    #[test]
    fn answers_go_through_the_pipe_unchanged() {
        let h = Heard {
            text: "ไอโฟน 17 โปร\n\"สีส้ม\"".into(),
            words: vec![Word {
                at: 1.25,
                dur: 0.5,
                text: "ไอโฟน".into(),
            }],
        };
        let line = answer_of(&h).to_string();
        assert!(!line.contains('\n'));
        assert_eq!(heard_from(&serde_json::from_str(&line).unwrap()), h);
        assert_eq!(heard_from(&json!({"text": ""})), Heard::default());
    }
}
