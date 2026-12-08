//! Cross-language checks against the Go engine in `backend/`.
//!
//! Everything runs in temporary folders. The real data folder
//! (`~/Library/Application Support/ผังไลฟ์`) is never touched: the Go binary is always started
//! with an explicit `-data <tempdir>`.
//!
//! Tests that need `go` or `sqlite3` print the reason and return early when either is missing.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::Duration;

use phang_core::db::{MIGRATIONS, SCHEMA};
use phang_core::guard::{Verdict, check_host};
use phang_core::{Db, cli};

fn backend_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../backend")
}

fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(tool).is_file()))
        .unwrap_or(false)
}

/// Build the Go engine once per test run into Cargo's per-target temp dir. `None` = skip.
fn go_binary() -> Option<&'static Path> {
    static BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    BIN.get_or_init(|| {
        if !on_path("go") {
            eprintln!("SKIP: `go` not on PATH, Go cross-language test not run");
            return None;
        }
        let out_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("phang-core-go");
        std::fs::create_dir_all(&out_dir).unwrap();
        let bin = out_dir.join("phanglive-backend");
        // GOPROXY=off + -mod=readonly: no network and no change to go.mod/go.sum.
        let out = Command::new("go")
            .args(["build", "-mod=readonly", "-buildvcs=false", "-o"])
            .arg(&bin)
            .arg(".")
            .current_dir(backend_dir())
            .env("GOPROXY", "off")
            .env("GOFLAGS", "")
            .output()
            .expect("run go build");
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if err.contains("GOPROXY=off") || err.contains("module lookup disabled") {
                eprintln!("SKIP: Go modules not in the local cache (offline build failed): {err}");
                return None;
            }
            panic!("go build failed:\n{err}");
        }
        Some(bin)
    })
    .as_deref()
}

fn have_sqlite3() -> bool {
    if on_path("sqlite3") {
        true
    } else {
        eprintln!("SKIP: `sqlite3` CLI not on PATH, .schema comparison not run");
        false
    }
}

/// `sqlite3 <db> .schema`
fn schema_of(db: &Path) -> String {
    let out = Command::new("sqlite3")
        .arg(db)
        .arg(".schema")
        .output()
        .expect("run sqlite3");
    assert!(
        out.status.success(),
        "sqlite3 failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(
        s.contains("CREATE TABLE accounts"),
        "unexpected schema:\n{s}"
    );
    s
}

fn sqlite_scalar(db: &Path, sql: &str) -> String {
    let out = Command::new("sqlite3")
        .arg(db)
        .arg(sql)
        .output()
        .expect("run sqlite3");
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A running Go engine on a temp data folder; stopped with SIGTERM on drop.
struct GoEngine {
    child: Child,
    port: u16,
}

impl GoEngine {
    fn start(bin: &Path, data: &Path, web: &Path) -> GoEngine {
        let mut child = Command::new(bin)
            .arg("-data")
            .arg(data)
            .arg("-web")
            .arg(web)
            .args(["-port", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start Go engine");
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let line = match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(l) => l,
            Err(_) => {
                let _ = child.kill();
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut err);
                }
                panic!("Go engine did not print LISTEN; stderr:\n{err}");
            }
        };
        let port: u16 = line
            .strip_prefix("LISTEN ")
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(|| panic!("unexpected first stdout line {line:?}"));
        // Same line format the Rust server must print.
        assert_eq!(format!("{line}\n"), cli::listen_line(port));
        GoEngine { child, port }
    }

    /// Raw HTTP/1.1 GET with a chosen Host header; returns (status, body).
    fn get(&self, path: &str, host: Option<&str>) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let host_line = host.map(|h| format!("Host: {h}\r\n")).unwrap_or_default();
        let proto = if host.is_some() {
            "HTTP/1.1"
        } else {
            "HTTP/1.0"
        };
        write!(
            s,
            "GET {path} {proto}\r\n{host_line}Connection: close\r\n\r\n"
        )
        .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let status = resp
            .split(' ')
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or_else(|| panic!("bad response {resp:?}"));
        let body = resp
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_owned())
            .unwrap_or_default();
        (status, body)
    }

    fn stop(mut self) {
        self.terminate();
    }

    fn terminate(&mut self) {
        if let Ok(Some(_)) = self.child.try_wait() {
            return;
        }
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(self.child.id().to_string())
            .status();
        for _ in 0..50 {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for GoEngine {
    fn drop(&mut self) {
        self.terminate();
    }
}

/// SCHEMA and MIGRATIONS are byte-identical to the Go source (no Go toolchain needed).
#[test]
fn sql_is_verbatim_copy_of_go_source() {
    let src = std::fs::read_to_string(backend_dir().join("db.go")).expect("read backend/db.go");
    let start = src.find("const schema = `").unwrap() + "const schema = `".len();
    let len = src[start..].find('`').unwrap();
    assert_eq!(
        &src[start..start + len],
        SCHEMA,
        "schema differs from backend/db.go"
    );

    let list_start = src.find("for _, stmt := range []string{").unwrap();
    let list_end = list_start + src[list_start..].find("} {").unwrap();
    let go_migrations: Vec<&str> = src[list_start..list_end]
        .split('`')
        .skip(1)
        .step_by(2)
        .collect();
    assert_eq!(
        go_migrations,
        MIGRATIONS.to_vec(),
        "migrations differ from backend/db.go"
    );

    assert!(
        src.contains(r#"path+"?_pragma=foreign_keys(1)&_pragma=journal_mode(WAL)&_pragma=busy_timeout(5000)""#),
        "Go DSN pragmas changed; update PRAGMAS"
    );
    assert!(
        src.contains("db.SetMaxOpenConns(1)"),
        "Go no longer uses a single connection"
    );
}

/// Go creates → Rust opens (schema unchanged) · Rust creates (schema equals Go's) → Go opens.
#[test]
fn schema_round_trip_with_go() {
    let Some(bin) = go_binary() else { return };
    if !have_sqlite3() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let web = tmp.path().join("web");
    std::fs::create_dir_all(&web).unwrap();

    // 1. Go creates a fresh database.
    let go_dir = tmp.path().join("go-data");
    GoEngine::start(bin, &go_dir, &web).stop();
    let go_db = cli::db_path(&go_dir);
    let go_schema = schema_of(&go_db);

    // 2. Rust opens the Go database: schema must not change; data written must persist.
    {
        let db = Db::open(&go_db).unwrap();
        assert!(
            db.migration_errors().is_empty(),
            "{:?}",
            db.migration_errors()
        );
        db.set_setting("ffmpeg_path", "/usr/bin/true").unwrap();
        db.audit("test.rust", "เขียนจาก Rust").unwrap();
        assert_eq!(db.close_stale_sessions().unwrap(), 0);
    }
    assert_eq!(
        schema_of(&go_db),
        go_schema,
        "Rust changed the schema of a Go-created DB"
    );
    assert_eq!(sqlite_scalar(&go_db, "PRAGMA user_version"), "0");
    assert_eq!(sqlite_scalar(&go_db, "PRAGMA journal_mode"), "wal");

    // 3. Go opens the database Rust wrote to and reads the Rust rows.
    {
        let go = GoEngine::start(bin, &go_dir, &web);
        let (status, body) = go.get("/api/audit", Some("127.0.0.1"));
        assert_eq!(status, 200, "{body}");
        assert!(
            body.contains("test.rust") && body.contains("เขียนจาก Rust"),
            "{body}"
        );
        go.stop();
    }
    assert_eq!(schema_of(&go_db), go_schema);

    // 4. Rust creates a fresh database: schema must equal Go's.
    let rust_dir = tmp.path().join("rust-data");
    cli::ensure_data_dir(&rust_dir).unwrap();
    let rust_db = cli::db_path(&rust_dir);
    {
        let db = Db::open(&rust_db).unwrap();
        assert!(
            db.migration_errors().is_empty(),
            "{:?}",
            db.migration_errors()
        );
        db.set_setting("telegram_events", "{\"started\":true}")
            .unwrap();
        db.audit("test.rust.fresh", "").unwrap();
    }
    assert_eq!(
        schema_of(&rust_db),
        go_schema,
        "Rust-created schema differs from Go-created"
    );
    assert_eq!(sqlite_scalar(&rust_db, "PRAGMA user_version"), "0");
    assert_eq!(sqlite_scalar(&rust_db, "PRAGMA journal_mode"), "wal");

    // 5. Go starts cleanly on the Rust-created database.
    {
        let go = GoEngine::start(bin, &rust_dir, &web);
        let (status, body) = go.get("/api/health", Some("localhost"));
        assert_eq!(status, 200, "{body}");
        let (status, body) = go.get("/api/audit", Some("127.0.0.1"));
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("test.rust.fresh"), "{body}");
        go.stop();
    }
    assert_eq!(
        schema_of(&rust_db),
        go_schema,
        "Go changed the Rust-created schema"
    );

    // 6. And Rust again on the database both have used.
    let db = Db::open(&rust_db).unwrap();
    assert!(
        db.migration_errors().is_empty(),
        "{:?}",
        db.migration_errors()
    );
    assert_eq!(db.get_setting("telegram_events"), "{\"started\":true}");
}

/// The Rust guard decides exactly like the Go server for the same Host values.
#[test]
fn guard_matches_go() {
    let Some(bin) = go_binary() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let web = tmp.path().join("web");
    std::fs::create_dir_all(&web).unwrap();
    let go = GoEngine::start(bin, &tmp.path().join("data"), &web);

    let hosts = [
        "127.0.0.1",
        "localhost",
        "localhost:1234",
        "127.0.0.1:",
        "127.0.0.1:abc",
        "[127.0.0.1]:80",
        "[localhost]:9",
        "LOCALHOST",
        "localhost.",
        "127.0.0.2",
        "[::1]:80",
        "[127.0.0.1]",
        "evil.com",
        "evil.com:80",
        "127.0.0.1.evil.com",
        "127.0.0.1:80:80",
        ":80",
    ];
    for h in hosts {
        let (status, _) = go.get("/api/health", Some(h));
        let rust = check_host(h);
        match status {
            403 => assert_eq!(
                rust,
                Verdict::Forbidden,
                "host {h:?}: Go 403, Rust {rust:?}"
            ),
            200 => assert_eq!(rust, Verdict::Allow, "host {h:?}: Go 200, Rust {rust:?}"),
            // Go's HTTP layer rejects some malformed Host headers before the guard runs.
            400 => eprintln!("note: Go answered 400 for host {h:?} (Rust guard: {rust:?})"),
            s => panic!("host {h:?}: unexpected Go status {s}"),
        }
    }
    // HTTP/1.0 without Host: r.Host is "" → refused.
    let (status, body) = go.get("/api/health", None);
    assert_eq!(status, 403);
    assert_eq!(body, phang_core::guard::FORBIDDEN_BODY);
    assert_eq!(check_host(""), Verdict::Forbidden);
    go.stop();
}
