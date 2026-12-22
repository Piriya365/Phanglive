//! What was said in an audio file, as text, on this computer only.
//!
//! macOS: Apple's speech recognizer (`SFSpeechRecognizer`) with `requiresOnDeviceRecognition`,
//! the same engine as dictation and Live Captions; nothing leaves the computer. It needs the
//! seller's yes once (Speech Recognition in Privacy & Security) and the app's
//! `NSSpeechRecognitionUsageDescription`. Elsewhere: not available yet.
//!
//! The recognizer runs in a process of its own (see [`worker`]): it can stop answering for good,
//! and then only ending its process helps.
//!
//! Every function here but [`access`] blocks (it waits for the recognizer): call it from a
//! blocking thread.

#[cfg(target_os = "macos")]
mod worker;

use std::path::Path;
use std::time::Duration;

/// One recognised word or phrase: where it starts in the file and how long it is (seconds).
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub at: f64,
    pub dur: f64,
    pub text: String,
}

/// What one file said. Empty when nobody spoke.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    pub text: String,
    pub words: Vec<Word>,
}

/// Whether this computer can turn speech into text at all (macOS only so far).
pub const SUPPORTED: bool = cfg!(target_os = "macos");

/// The error of a file that got no answer in time.
pub const TOO_LONG: &str = "ตัวถอดเสียงของเครื่องไม่ตอบ";

/// Whether a language can be turned into text here (with why not).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ready {
    Yes,
    /// Not now: worth trying again.
    Later(String),
    /// Not on this computer as it is set up.
    Never(String),
}

/// The seller's answer about speech recognition, without asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Allowed,
    /// Never asked: [`authorize`] asks.
    NotAsked,
    /// Refused (or not allowed on this computer, or not supported here).
    Denied,
}

pub fn access() -> Access {
    imp::access()
}

/// Whether `locale` can be turned into text on this computer now (the recognizer is there and
/// works without the network). At most half a minute.
pub fn ready(locale: &str) -> Ready {
    #[cfg(target_os = "macos")]
    return worker::ready(locale);
    #[cfg(not(target_os = "macos"))]
    imp::ready(locale)
}

/// Whether the seller allowed speech recognition, asking them once if they were never asked.
/// Waits for their answer at most `wait`. `Ok(false)`: they said no (or it is not allowed here).
pub fn authorize(wait: Duration) -> Result<bool, String> {
    imp::authorize(wait)
}

/// Turns speech in `file` (any audio format the system reads, such as AAC) into text, in
/// `locale` (e.g. `th-TH`), on this computer. At most `wait`. `hints`: words likely to be said
/// (product names, the shop's words), short ones, at most [`MAX_HINTS`] are used. After a
/// failure the next file gets a fresh recognizer.
pub fn transcribe(
    file: &Path,
    locale: &str,
    hints: &[String],
    wait: Duration,
) -> Result<Heard, String> {
    #[cfg(target_os = "macos")]
    return worker::transcribe(file, locale, hints, wait);
    #[cfg(not(target_os = "macos"))]
    imp::transcribe(file, locale, hints, wait)
}

/// Lets go of the recognizer once it has had nothing to do for `after` (it holds about 300 MB);
/// the next file starts it again. Does not block.
pub fn close_idle(after: Duration) {
    #[cfg(target_os = "macos")]
    worker::close_idle(after);
    #[cfg(not(target_os = "macos"))]
    let _ = after;
}

/// First thing in `main`: if this process was started as the recognizer's own, does that work
/// and never returns.
pub fn serve_if_worker() {
    #[cfg(target_os = "macos")]
    if std::env::args_os().nth(1).is_some_and(|a| a == worker::ARG) {
        worker::serve();
    }
}

/// Apple asks for no more than this many.
pub const MAX_HINTS: usize = 100;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod imp {
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::mpsc;
    use std::time::Duration;

    use block2::RcBlock;
    use objc2::AllocAnyThread;
    use objc2::rc::Retained;
    use objc2_foundation::{NSArray, NSError, NSLocale, NSOperationQueue, NSString, NSURL};
    use objc2_speech::{
        SFSpeechRecognitionResult, SFSpeechRecognizer, SFSpeechRecognizerAuthorizationStatus,
        SFSpeechURLRecognitionRequest,
    };

    use super::{Access, Heard, Ready, Word};

    pub fn access() -> Access {
        // SAFETY: a plain class method of the Speech framework.
        match unsafe { SFSpeechRecognizer::authorizationStatus() } {
            SFSpeechRecognizerAuthorizationStatus::Authorized => Access::Allowed,
            SFSpeechRecognizerAuthorizationStatus::NotDetermined => Access::NotAsked,
            _ => Access::Denied,
        }
    }

    /// The recognizer of `locale`, or why it can not be used.
    fn recognizer(locale: &str) -> Result<Retained<SFSpeechRecognizer>, Ready> {
        let id = NSString::from_str(locale);
        let loc = NSLocale::initWithLocaleIdentifier(NSLocale::alloc(), &id);
        // SAFETY: a Speech framework object made and asked on this thread.
        unsafe {
            let Some(rec) = SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &loc)
            else {
                return Err(Ready::Never(format!("เครื่องนี้ถอดเสียงภาษา {locale} ไม่ได้")));
            };
            if !rec.supportsOnDeviceRecognition() {
                return Err(Ready::Never("เครื่องนี้ยังไม่มีภาษาไทยสำหรับถอดเสียง เปิดการป้อนตามคำบอก (ตั้งค่าระบบ › แป้นพิมพ์) เลือกภาษาไทย แล้วรอเครื่องโหลด".into()));
            }
            if !rec.isAvailable() {
                return Err(Ready::Later("ตัวถอดเสียงของเครื่องยังไม่พร้อม".into()));
            }
            Ok(rec)
        }
    }

    pub fn ready(locale: &str) -> Ready {
        objc2::rc::autoreleasepool(|_| recognizer(locale).err().unwrap_or(Ready::Yes))
    }

    pub fn authorize(wait: Duration) -> Result<bool, String> {
        // SAFETY: plain class methods of the Speech framework.
        let now = unsafe { SFSpeechRecognizer::authorizationStatus() };
        if now == SFSpeechRecognizerAuthorizationStatus::Authorized {
            return Ok(true);
        }
        if now != SFSpeechRecognizerAuthorizationStatus::NotDetermined {
            return Ok(false);
        }
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(Some(tx));
        let handler = RcBlock::new(move |st: SFSpeechRecognizerAuthorizationStatus| {
            if let Some(tx) = tx.lock().ok().and_then(|mut t| t.take()) {
                let _ = tx.send(st == SFSpeechRecognizerAuthorizationStatus::Authorized);
            }
        });
        // SAFETY: the block lives until the call returns; the framework copies it.
        unsafe { SFSpeechRecognizer::requestAuthorization(&handler) };
        rx.recv_timeout(wait)
            .map_err(|_| "ยังไม่ได้ตอบเรื่องสิทธิ์ถอดเสียง".to_string())
    }

    /// Waits for the recognizer however long it takes: the app ends this process if it is too
    /// long.
    pub fn transcribe(file: &Path, locale: &str, hints: &[String]) -> Result<Heard, String> {
        // The framework's autoreleased objects go when this returns (the thread has no pool of
        // its own).
        objc2::rc::autoreleasepool(|_| transcribe_in_pool(file, locale, hints))
    }

    fn transcribe_in_pool(file: &Path, locale: &str, hints: &[String]) -> Result<Heard, String> {
        let path = file.to_str().ok_or("bad path")?;
        let (tx, rx) = mpsc::channel::<Result<Heard, String>>();
        // Kept alive until the answer comes.
        let _task;
        {
            let rec = recognizer(locale).map_err(|r| match r {
                Ready::Later(why) | Ready::Never(why) => why,
                Ready::Yes => String::new(),
            })?;
            // SAFETY: Speech framework objects made and used on this thread; the handler runs
            // on `queue` and only sends on a channel.
            unsafe {
                let queue = NSOperationQueue::new();
                rec.setQueue(&queue);
                let url = NSURL::fileURLWithPath(&NSString::from_str(path));
                let req = SFSpeechURLRecognitionRequest::initWithURL(
                    SFSpeechURLRecognitionRequest::alloc(),
                    &url,
                );
                req.setRequiresOnDeviceRecognition(true);
                req.setShouldReportPartialResults(false);
                req.setAddsPunctuation(true);
                if !hints.is_empty() {
                    let list: Vec<Retained<NSString>> = hints
                        .iter()
                        .take(super::MAX_HINTS)
                        .map(|h| NSString::from_str(h))
                        .collect();
                    req.setContextualStrings(&NSArray::from_retained_slice(&list));
                }
                let tx = Mutex::new(Some(tx));
                let handler = RcBlock::new(
                    move |res: *mut SFSpeechRecognitionResult, err: *mut NSError| {
                        let answer = if let Some(res) = res.as_ref() {
                            if !res.isFinal() {
                                return;
                            }
                            let best = res.bestTranscription();
                            let words = best
                                .segments()
                                .iter()
                                .map(|s| Word {
                                    at: s.timestamp(),
                                    dur: s.duration(),
                                    text: s.substring().to_string(),
                                })
                                .collect();
                            Ok(Heard {
                                text: best.formattedString().to_string(),
                                words,
                            })
                        } else if let Some(e) = err.as_ref() {
                            // 1110: no speech in the file. That is an answer, not a failure.
                            // (203, "retry", may be a real failure: it stays one.)
                            if e.code() == 1110 {
                                Ok(Heard::default())
                            } else {
                                Err(format!("ถอดเสียงไม่สำเร็จ ({} {})", e.domain(), e.code()))
                            }
                        } else {
                            return;
                        };
                        if let Some(tx) = tx.lock().ok().and_then(|mut t| t.take()) {
                            let _ = tx.send(answer);
                        }
                    },
                );
                _task = (
                    rec.recognitionTaskWithRequest_resultHandler(&req, &handler),
                    rec,
                    queue,
                );
            }
        }
        rx.recv()
            .unwrap_or_else(|_| Err("ตัวถอดเสียงของเครื่องไม่ตอบ".into()))
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::path::Path;
    use std::time::Duration;

    use super::{Access, Heard, Ready};

    const NOT_HERE: &str = "ถอดเสียงในเครื่องทำได้เฉพาะบน Mac";

    pub fn access() -> Access {
        Access::Denied
    }

    pub fn ready(_locale: &str) -> Ready {
        Ready::Never(NOT_HERE.into())
    }

    pub fn authorize(_wait: Duration) -> Result<bool, String> {
        Err(NOT_HERE.into())
    }

    pub fn transcribe(
        _file: &Path,
        _locale: &str,
        _hints: &[String],
        _wait: Duration,
    ) -> Result<Heard, String> {
        Err(NOT_HERE.into())
    }
}
