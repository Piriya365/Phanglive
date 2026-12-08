//! Child processes that can never outlive the app.
//!
//! * every child: `kill_on_drop(true)`, stdin/stdout/stderr piped or null as asked;
//! * macOS/Linux: the child leads its own process group (`process_group(0)`), killed with
//!   `killpg(SIGKILL)` (only while the child is not yet reaped, so the group id cannot have been
//!   reused). Long-running children also get a *watchdog*: a tiny `/bin/sh` loop in the same
//!   group that checks every second whether the app is still alive and, if it is gone (crash,
//!   `kill -9`, force quit), kills the whole group — so even an abrupt end of the app leaves no
//!   ffmpeg behind;
//! * Windows: `CREATE_NO_WINDOW` and every child is put in one Job Object with
//!   `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`; the job handle lives until the app process ends, and
//!   Windows then kills everything in the job.

use std::ffi::OsStr;
use std::io;
use std::process::{ExitStatus, Stdio};

use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

/// The watchdog script: `$1` = the app's pid (`$2` = the group it guards, for `ps` only).
#[cfg(unix)]
pub const WATCHDOG_SCRIPT: &str =
    "while kill -0 \"$1\" 2>/dev/null; do sleep 1; done; kill -KILL 0 2>/dev/null";

/// A supervised child process.
pub struct Proc {
    child: Child,
    pid: Option<u32>,
    #[cfg(unix)]
    watchdog: Option<Child>,
}

/// How to wire the child.
#[derive(Debug, Clone, Copy)]
pub struct Spawn {
    pub stdin: bool,
    pub stdout: bool,
    pub stderr: bool,
    /// Add the app-death watchdog (Unix; Windows uses the job instead).
    pub watchdog: bool,
}

impl Spawn {
    /// stdin+stdout+stderr piped, with watchdog: the live push.
    pub const PUSH: Spawn = Spawn {
        stdin: true,
        stdout: true,
        stderr: true,
        watchdog: true,
    };
}

fn pipe(on: bool) -> Stdio {
    if on { Stdio::piped() } else { Stdio::null() }
}

/// Build and start a supervised child.
pub fn spawn<S: AsRef<OsStr>>(bin: &OsStr, args: &[S], how: Spawn) -> io::Result<Proc> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(pipe(how.stdin))
        .stdout(pipe(how.stdout))
        .stderr(pipe(how.stderr))
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let child = cmd.spawn()?;
    let pid = child.id();
    #[cfg(windows)]
    win::assign(&child);
    #[cfg(unix)]
    let watchdog = match (how.watchdog, pid) {
        (true, Some(pid)) => spawn_watchdog(pid).ok(),
        _ => None,
    };
    #[cfg(not(unix))]
    let _ = how.watchdog;
    Ok(Proc {
        child,
        pid,
        #[cfg(unix)]
        watchdog,
    })
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(unix)]
fn spawn_watchdog(pgid: u32) -> io::Result<Child> {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(WATCHDOG_SCRIPT)
        .arg("phang-media-watchdog")
        .arg(std::process::id().to_string())
        .arg(pgid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .process_group(pgid as i32);
    cmd.spawn()
}

impl Proc {
    /// The child's pid while it has not been reaped.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }
    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    /// Whether the watchdog is running (Unix).
    pub fn has_watchdog(&self) -> bool {
        #[cfg(unix)]
        {
            self.watchdog.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    /// Wait for the child to exit; then retire the watchdog.
    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        let st = self.child.wait().await;
        self.pid = None;
        self.retire_watchdog().await;
        st
    }

    /// Kill now (whole process group on Unix). Safe to call any number of times.
    pub fn kill_now(&mut self) {
        if let Ok(Some(_)) = self.child.try_wait() {
            self.pid = None;
        }
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            // Not reaped yet → the group id is still ours.
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(pid as i32),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
        let _ = self.child.start_kill();
        #[cfg(unix)]
        if let Some(w) = self.watchdog.as_mut() {
            let _ = w.start_kill();
        }
    }

    /// Kill and wait until the child (and watchdog) are gone.
    pub async fn kill_and_reap(&mut self) {
        self.kill_now();
        let _ = self.child.wait().await;
        self.pid = None;
        self.retire_watchdog().await;
    }

    async fn retire_watchdog(&mut self) {
        #[cfg(unix)]
        if let Some(mut w) = self.watchdog.take() {
            let _ = w.start_kill();
            let _ = w.wait().await;
        }
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        self.kill_now();
    }
}

/// Human text of an exit like Go's `(*exec.ExitError).Error()`: `exit status N` or
/// `signal: killed`; `None` for a clean exit (Go's `err == nil`).
pub fn exit_text(st: &ExitStatus) -> Option<String> {
    if st.success() {
        return None;
    }
    if let Some(code) = st.code() {
        return Some(format!("exit status {code}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = st.signal() {
            return Some(format!("signal: {}", signal_name(sig)));
        }
    }
    Some(st.to_string())
}

/// Go's `syscall.Errno.Error()` text for an OS error (the errnos exec and file writes produce;
/// others: the OS message, lower-cased first letter, without Rust's ` (os error N)`).
pub fn errno_text(e: &io::Error) -> String {
    #[cfg(unix)]
    let known = match e.raw_os_error() {
        Some(1) => Some("operation not permitted"),
        Some(2) => Some("no such file or directory"),
        Some(7) => Some("argument list too long"),
        Some(8) => Some("exec format error"),
        Some(12) => Some("cannot allocate memory"),
        Some(13) => Some("permission denied"),
        Some(20) => Some("not a directory"),
        Some(21) => Some("is a directory"),
        Some(26) => Some("text file busy"),
        Some(28) => Some("no space left on device"),
        Some(30) => Some("read-only file system"),
        Some(62) if cfg!(target_os = "macos") => Some("too many levels of symbolic links"),
        Some(63) if cfg!(target_os = "macos") => Some("file name too long"),
        _ => None,
    };
    #[cfg(not(unix))]
    let known: Option<&str> = None;
    if let Some(k) = known {
        return k.to_owned();
    }
    let s = e.to_string();
    let s = s.split(" (os error").next().unwrap_or(&s).to_owned();
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => s,
    }
}

/// Go's `exec.Cmd.Start` error text: `fork/exec <bin>: <errno>` (what Go writes into
/// `session_logs` when ffmpeg cannot be started).
pub fn start_error_text(bin: &OsStr, e: &io::Error) -> String {
    format!("fork/exec {}: {}", bin.to_string_lossy(), errno_text(e))
}

/// Go's `*fs.PathError` text: `<op> <path>: <errno>`.
pub fn path_error_text(op: &str, path: &std::path::Path, e: &io::Error) -> String {
    format!("{op} {}: {}", path.to_string_lossy(), errno_text(e))
}

/// Go's `syscall.Signal.String()` names for the signals that end ffmpeg.
#[cfg(unix)]
pub fn signal_name(sig: i32) -> String {
    let name = match sig {
        1 => "hangup",
        2 => "interrupt",
        3 => "quit",
        4 => "illegal instruction",
        6 => "abort trap",
        8 => "floating point exception",
        9 => "killed",
        10 if cfg!(target_os = "macos") => "bus error",
        11 => "segmentation fault",
        13 => "broken pipe",
        14 => "alarm clock",
        15 => "terminated",
        _ => return format!("signal {sig}"),
    };
    name.to_owned()
}

#[cfg(windows)]
mod win {
    use std::sync::OnceLock;
    use tokio::process::Child;
    use win32job::{ExtendedLimitInfo, Job};

    /// One job for the whole app; never closed while the app runs. When the app process ends
    /// (normally or not) Windows closes the handle and kills every process still in the job.
    fn job() -> Option<&'static Job> {
        static JOB: OnceLock<Option<Job>> = OnceLock::new();
        JOB.get_or_init(|| {
            let mut info = ExtendedLimitInfo::new();
            info.limit_kill_on_job_close();
            Job::create_with_limit_info(&info).ok()
        })
        .as_ref()
    }

    pub(super) fn assign(child: &Child) {
        if let (Some(job), Some(h)) = (job(), child.raw_handle()) {
            let _ = job.assign_process(h as isize);
        }
    }
}
