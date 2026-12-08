//! Command-line contract of `bin/phanglive-backend` (Go `main()` in `backend/main.go`).
//!
//! Electron starts the engine as `phanglive-backend -data <dir> -web <dir>` (no `-port`, so 0)
//! and waits for a stdout line matching `/LISTEN (\d+)/` (`startBackend()` in
//! `electron/main.js`). Startup order in Go:
//!
//! 1. parse flags ([`parse_flags`]; bad flags: message + usage on stderr, exit 2; `-h`: exit 0)
//! 2. `-data` empty → `$HOME/.phanglive` ([`resolve_data_dir`]); `MkdirAll(dir, 0755)`
//!    ([`ensure_data_dir`]); failure → `log.Fatal` (exit 1)
//! 3. open `<data>/phanglive.db` ([`crate::Db::open`]), then the vault (`<data>/vault.key`)
//! 4. close sessions a crash left live ([`crate::Db::close_stale_sessions`])
//! 5. listen on `127.0.0.1:<port>` ([`listen_addr`]), then print [`listen_line`] and flush
//! 6. serve with `guard` ([`crate::guard`]) and `ReadHeaderTimeout` 10 s; on SIGINT/SIGTERM
//!    stop all streams, then graceful shutdown with a 3 s limit.

use std::fmt;
use std::path::{Path, PathBuf};

/// Go `appVersion`.
pub const APP_VERSION: &str = "0.1.0";
/// Name of the database file inside the data folder.
pub const DB_FILE_NAME: &str = "phanglive.db";
/// Folder under `$HOME` used when `-data` is empty.
pub const DEFAULT_DATA_DIR_NAME: &str = ".phanglive";
/// The engine only ever listens on this address.
pub const LISTEN_HOST: &str = "127.0.0.1";
/// Go `ReadHeaderTimeout`.
pub const READ_HEADER_TIMEOUT_SECS: u64 = 10;
/// Go graceful-shutdown limit after SIGINT/SIGTERM.
pub const SHUTDOWN_TIMEOUT_SECS: u64 = 3;

/// `-data`: folder for the database and library.
pub const FLAG_DATA: &str = "data";
/// `-web`: folder with the built UI (served with SPA fallback; empty = no UI).
pub const FLAG_WEB: &str = "web";
/// `-port`: port on 127.0.0.1 (0 picks a free one).
pub const FLAG_PORT: &str = "port";

/// Parsed flags. Defaults are Go's: empty strings and port 0.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flags {
    pub data: String,
    pub web: String,
    /// Kept as Go's `int`; out-of-range values fail later at listen time, as in Go.
    pub port: i64,
}

/// Why [`parse_flags`] stopped. `Display` gives Go's message (without the usage text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlagError {
    /// `-h` / `-help`: Go prints usage and exits 0.
    Help,
    BadSyntax(String),
    NotDefined(String),
    NeedsArgument(String),
    /// `-port` value that `strconv.ParseInt(s, 0, 64)` rejects as malformed.
    InvalidPort(String),
    /// `-port` value outside the 64-bit range.
    PortOutOfRange(String),
}

impl fmt::Display for FlagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FlagError::Help => f.write_str("flag: help requested"),
            FlagError::BadSyntax(a) => write!(f, "bad flag syntax: {a}"),
            FlagError::NotDefined(n) => write!(f, "flag provided but not defined: -{n}"),
            FlagError::NeedsArgument(n) => write!(f, "flag needs an argument: -{n}"),
            FlagError::InvalidPort(v) => {
                write!(f, "invalid value {v:?} for flag -port: parse error")
            }
            FlagError::PortOutOfRange(v) => {
                write!(f, "invalid value {v:?} for flag -port: value out of range")
            }
        }
    }
}

impl std::error::Error for FlagError {}

impl FlagError {
    /// Exit status Go's `flag.ExitOnError` uses.
    pub fn exit_code(&self) -> i32 {
        match self {
            FlagError::Help => 0,
            _ => 2,
        }
    }
}

/// Go's `flag.PrintDefaults` text for this program, preceded by `Usage of <prog>:`.
pub fn usage(prog: &str) -> String {
    format!(
        "Usage of {prog}:\n  -data string\n    \tfolder for the database and library\n  -port int\n    \tport on 127.0.0.1 (0 picks a free one)\n  -web string\n    \tfolder with the built UI\n"
    )
}

/// Parse arguments (without the program name) with Go `flag` package rules: `-name value`,
/// `-name=value`, one or two dashes, later repeats win, parsing stops at the first non-flag
/// argument or after `--`; the value after `-name` is taken even if it starts with `-`.
pub fn parse_flags<I, S>(args: I) -> Result<Flags, FlagError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut flags = Flags::default();
    let mut it = args.into_iter().map(Into::into);
    while let Some(arg) = it.next() {
        if arg.len() < 2 || !arg.starts_with('-') {
            break;
        }
        let minuses = if arg.as_bytes()[1] == b'-' { 2 } else { 1 };
        if minuses == 2 && arg.len() == 2 {
            break; // "--" ends the flags
        }
        let name = &arg[minuses..];
        if name.is_empty() || name.starts_with('-') || name.starts_with('=') {
            return Err(FlagError::BadSyntax(arg.clone()));
        }
        let (name, inline) = match name.split_once('=') {
            Some((n, v)) => (n.to_owned(), Some(v.to_owned())),
            None => (name.to_owned(), None),
        };
        if ![FLAG_DATA, FLAG_WEB, FLAG_PORT].contains(&name.as_str()) {
            return Err(if name == "help" || name == "h" {
                FlagError::Help
            } else {
                FlagError::NotDefined(name)
            });
        }
        let value = match inline {
            Some(v) => v,
            None => it.next().ok_or(FlagError::NeedsArgument(name.clone()))?,
        };
        match name.as_str() {
            FLAG_DATA => flags.data = value,
            FLAG_WEB => flags.web = value,
            _ => {
                flags.port = parse_go_int(&value).map_err(|e| match e {
                    IntError::Syntax => FlagError::InvalidPort(value),
                    IntError::Range => FlagError::PortOutOfRange(value),
                })?;
            }
        }
    }
    Ok(flags)
}

/// Why [`parse_go_int`] failed (Go `strconv.ErrSyntax` / `strconv.ErrRange`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntError {
    Syntax,
    Range,
}

/// Go `strconv.ParseInt(s, 0, 64)`: optional sign, `0x`/`0o`/`0b` prefixes, a bare leading `0`
/// means octal, `_` allowed between digits.
pub fn parse_go_int(s: &str) -> Result<i64, IntError> {
    let (neg, body) = match s.as_bytes().first() {
        Some(b'+') => (false, &s[1..]),
        Some(b'-') => (true, &s[1..]),
        _ => (false, s),
    };
    let un = parse_go_uint(body)?;
    if neg {
        if un > 1u64 << 63 {
            return Err(IntError::Range);
        }
        Ok((un as i64).wrapping_neg())
    } else {
        i64::try_from(un).map_err(|_| IntError::Range)
    }
}

fn parse_go_uint(s0: &str) -> Result<u64, IntError> {
    if s0.is_empty() {
        return Err(IntError::Syntax);
    }
    let b = s0.as_bytes();
    let (base, digits) = if b[0] == b'0' {
        if b.len() >= 3 && matches!(b[1].to_ascii_lowercase(), b'b' | b'o' | b'x') {
            let base = match b[1].to_ascii_lowercase() {
                b'b' => 2,
                b'o' => 8,
                _ => 16,
            };
            (base, &b[2..])
        } else {
            (8, &b[1..])
        }
    } else {
        (10, b)
    };
    let mut n: u64 = 0;
    let mut underscores = false;
    for &c in digits {
        let d = match c {
            b'_' => {
                underscores = true;
                continue;
            }
            b'0'..=b'9' => u64::from(c - b'0'),
            b'a'..=b'z' | b'A'..=b'Z' => u64::from(c.to_ascii_lowercase() - b'a') + 10,
            _ => return Err(IntError::Syntax),
        };
        if d >= base {
            return Err(IntError::Syntax);
        }
        n = n
            .checked_mul(base)
            .and_then(|n| n.checked_add(d))
            .ok_or(IntError::Range)?;
    }
    if underscores && !underscore_ok(s0) {
        return Err(IntError::Syntax);
    }
    Ok(n)
}

/// Go `strconv.underscoreOK`.
fn underscore_ok(s: &str) -> bool {
    let mut b = s.as_bytes();
    if let Some(b'+' | b'-') = b.first() {
        b = &b[1..];
    }
    let mut saw = b'^';
    let mut i = 0;
    let mut hex = false;
    if b.len() >= 2 && b[0] == b'0' && matches!(b[1].to_ascii_lowercase(), b'b' | b'o' | b'x') {
        i = 2;
        saw = b'0';
        hex = b[1].eq_ignore_ascii_case(&b'x');
    }
    while i < b.len() {
        let c = b[i];
        i += 1;
        if c.is_ascii_digit() || (hex && c.to_ascii_lowercase().is_ascii_hexdigit()) {
            saw = b'0';
            continue;
        }
        if c == b'_' {
            if saw != b'0' {
                return false;
            }
            saw = b'_';
            continue;
        }
        if saw == b'_' {
            return false;
        }
        saw = b'!';
    }
    saw != b'_'
}

/// Data folder: the `-data` value, or `<home>/.phanglive` when it is empty. Go ignores a
/// missing home (`home, _ := os.UserHomeDir()`) and ends up with the relative `.phanglive`.
pub fn resolve_data_dir(flag_data: &str, home: Option<&Path>) -> PathBuf {
    if flag_data.is_empty() {
        home.unwrap_or(Path::new("")).join(DEFAULT_DATA_DIR_NAME)
    } else {
        PathBuf::from(flag_data)
    }
}

/// Go `os.MkdirAll(dir, 0o755)`.
pub fn ensure_data_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o755);
    }
    b.create(dir)
}

/// `<data>/phanglive.db`.
pub fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join(DB_FILE_NAME)
}

/// Go `fmt.Sprintf("127.0.0.1:%d", port)`.
pub fn listen_addr(port: i64) -> String {
    format!("{LISTEN_HOST}:{port}")
}

/// The line Electron waits for, written to stdout once the socket is bound (Go
/// `fmt.Printf("LISTEN %d\n", port)`; Go's stdout is unbuffered, so flush after writing).
pub fn listen_line(port: u16) -> String {
    format!("LISTEN {port}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(data: &str, web: &str, port: i64) -> Flags {
        Flags {
            data: data.into(),
            web: web.into(),
            port,
        }
    }

    /// Expected values checked against Go 1.27 `flag` / `strconv.ParseInt` on the same inputs.
    #[test]
    fn parse_flags_table() {
        let cases: &[(&[&str], Result<Flags, FlagError>)] = &[
            (&[], Ok(f("", "", 0))),
            (&["-data", "/d", "-web", "/w"], Ok(f("/d", "/w", 0))), // what Electron sends
            (
                &["-data=/d", "--web=/w", "--port", "8080"],
                Ok(f("/d", "/w", 8080)),
            ),
            (&["-port=0x1F"], Ok(f("", "", 31))),
            (&["-port", "010"], Ok(f("", "", 8))),
            (&["-port", "1_000"], Ok(f("", "", 1000))),
            (&["-port", "-1"], Ok(f("", "", -1))),
            (&["-data", "-web"], Ok(f("-web", "", 0))),
            (&["-data", "a", "-data", "b"], Ok(f("b", "", 0))),
            (&["-data="], Ok(f("", "", 0))),
            (&["-data", "a", "extra", "-web", "x"], Ok(f("a", "", 0))),
            (&["-data", "a", "--", "-web", "x"], Ok(f("a", "", 0))),
            (&["-", "-web", "x"], Ok(f("", "", 0))),
            (&["-data"], Err(FlagError::NeedsArgument("data".into()))),
            (&["-x"], Err(FlagError::NotDefined("x".into()))),
            (&["-Data", "a"], Err(FlagError::NotDefined("Data".into()))),
            (&["-h"], Err(FlagError::Help)),
            (&["--help"], Err(FlagError::Help)),
            (&["---data"], Err(FlagError::BadSyntax("---data".into()))),
            (&["-=x"], Err(FlagError::BadSyntax("-=x".into()))),
            (&["-port", "abc"], Err(FlagError::InvalidPort("abc".into()))),
            (&["-port", "08"], Err(FlagError::InvalidPort("08".into()))),
            (&["-port", ""], Err(FlagError::InvalidPort("".into()))),
            (&["-port", "_1"], Err(FlagError::InvalidPort("_1".into()))),
            (
                &["-port", "1__0"],
                Err(FlagError::InvalidPort("1__0".into())),
            ),
            (
                &["-port", "99999999999999999999"],
                Err(FlagError::PortOutOfRange("99999999999999999999".into())),
            ),
        ];
        for (args, want) in cases {
            assert_eq!(&parse_flags(args.iter().copied()), want, "{args:?}");
        }
    }

    #[test]
    fn go_int_table() {
        use IntError::{Range, Syntax};
        let cases = [
            ("0", Ok(0)),
            ("+7", Ok(7)),
            ("0b101", Ok(5)),
            ("0o17", Ok(15)),
            ("0O17", Ok(15)),
            ("0x_ff", Ok(255)),
            ("0_7", Ok(7)),
            ("9223372036854775807", Ok(i64::MAX)),
            ("-9223372036854775808", Ok(i64::MIN)),
            ("9223372036854775808", Err(Range)),
            ("99999999999999999999x", Err(Range)),
            ("0x", Err(Syntax)),
            ("1_", Err(Syntax)),
            ("1e3", Err(Syntax)),
            (" 1", Err(Syntax)),
            ("-", Err(Syntax)),
        ];
        for (s, want) in cases {
            assert_eq!(parse_go_int(s), want, "{s:?}");
        }
    }

    #[test]
    fn listen_contract() {
        assert_eq!(listen_line(54321), "LISTEN 54321\n");
        assert_eq!(listen_addr(0), "127.0.0.1:0");
        assert_eq!(
            FlagError::NotDefined("x".into()).to_string(),
            "flag provided but not defined: -x"
        );
        assert_eq!(FlagError::Help.exit_code(), 0);
        assert_eq!(
            usage("phanglive-backend"),
            "Usage of phanglive-backend:\n  -data string\n    \tfolder for the database and library\n  -port int\n    \tport on 127.0.0.1 (0 picks a free one)\n  -web string\n    \tfolder with the built UI\n"
        );
        assert_eq!(FlagError::NeedsArgument("data".into()).exit_code(), 2);
    }

    #[test]
    fn data_dir_rules() {
        let home = Path::new("/Users/x");
        assert_eq!(
            resolve_data_dir("", Some(home)),
            PathBuf::from("/Users/x/.phanglive")
        );
        assert_eq!(
            resolve_data_dir("/tmp/d", Some(home)),
            PathBuf::from("/tmp/d")
        );
        assert_eq!(resolve_data_dir("", None), PathBuf::from(".phanglive"));
        assert_eq!(db_path(Path::new("/d")), PathBuf::from("/d/phanglive.db"));
    }

    #[test]
    fn ensure_data_dir_creates_nested() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("a/b/c");
        ensure_data_dir(&d).unwrap();
        ensure_data_dir(&d).unwrap(); // already there: fine, like MkdirAll
        assert!(d.is_dir());
    }
}
