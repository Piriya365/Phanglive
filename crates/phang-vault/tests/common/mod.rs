//! Runs the Go helper in tests/go-vectors (copies of backend/cookie.go). `None` = Go missing.
#![allow(dead_code)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn go_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/go-vectors")
}

pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// `go run . <args>` with `stdin`; returns stdout. Prints why and returns `None` without Go.
pub fn go_run(args: &[&str], stdin: &[u8]) -> Option<String> {
    if Command::new("go").arg("version").output().is_err() {
        eprintln!("SKIP Go cross-check: `go` is not installed");
        return None;
    }
    let mut child = Command::new("go")
        .arg("run")
        .arg(".")
        .args(args)
        .current_dir(go_dir())
        .env("GOTOOLCHAIN", "local")
        .env("GOFLAGS", "-mod=mod")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn go");
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "go run failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(String::from_utf8(out.stdout).unwrap())
}
