//! Vault byte compatibility with Go, both directions (`backend/cookie.go` openVault/seal/open,
//! copied verbatim into tests/go-vectors/main.go). Temp dirs only; the key is the fixed test key
//! 00 01 02 … 1f, never a real vault.key.

mod common;

use phang_vault::{KEY_FILE, Vault};
use serde::Deserialize;

#[derive(Deserialize)]
struct Vector {
    name: String,
    plain: String,
    enc: String,
}

fn test_key() -> [u8; 32] {
    std::array::from_fn(|i| i as u8)
}

fn dir_with_key(key: &[u8; 32]) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join(KEY_FILE), key).unwrap();
    d
}

/// Flips the 2 unused low bits of the last base64 digit: Go's StdEncoding (not Strict) still
/// decodes it to the same bytes.
fn with_trailing_bits(enc: &str) -> Option<String> {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if !enc.ends_with('=') || enc.ends_with("==") {
        return None;
    }
    let i = enc.len() - 2;
    let v = A.iter().position(|c| *c == enc.as_bytes()[i])?;
    let mut b = enc.as_bytes().to_vec();
    b[i] = A[v ^ 0b11];
    Some(String::from_utf8(b).unwrap())
}

#[test]
fn rust_opens_committed_go_fixture() {
    let raw = std::fs::read(common::fixture("go_vectors_key00-1f.json")).unwrap();
    let vectors: Vec<Vector> = serde_json::from_slice(&raw).unwrap();
    assert!(vectors.len() >= 4);
    let v = Vault::from_key(&test_key());
    for x in &vectors {
        assert_eq!(v.open(&x.enc), x.plain, "{}", x.name);
        if x.plain.is_empty() {
            assert_eq!(x.enc, "", "Go stores empty as empty");
        }
    }
    // The fixture went through the key FILE path too.
    let d = dir_with_key(&test_key());
    let loaded = Vault::load_or_create(d.path()).unwrap();
    assert_eq!(loaded.open(&vectors[0].enc), vectors[0].plain);
}

#[test]
fn go_and_rust_agree_both_directions() {
    let key = test_key();
    let d = dir_with_key(&key);
    let dir = d.path().to_str().unwrap();

    // Go encrypts → Rust decrypts.
    let Some(out) = common::go_run(&["-dir", dir, "encrypt"], b"") else {
        return;
    };
    let vectors: Vec<Vector> = serde_json::from_str(&out).unwrap();
    let names: Vec<&str> = vectors.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["ascii", "thai", "empty", "long", "one-byte"]);
    let v = Vault::load_or_create(d.path()).unwrap();
    for x in &vectors {
        assert_eq!(v.open(&x.enc), x.plain, "Go→Rust {}", x.name);
    }

    // Rust encrypts → Go decrypts (plus the lenient inputs Go's decoder accepts).
    let mut encs: Vec<String> = vectors.iter().map(|x| v.seal(&x.plain)).collect();
    let mut wants: Vec<String> = vectors.iter().map(|x| x.plain.clone()).collect();
    let one = v.seal("x");
    let tweaked = with_trailing_bits(&one).expect("29 raw bytes → one '=' of padding");
    assert_ne!(tweaked, one);
    let (a, b) = one.split_at(8);
    for (e, w) in [
        (tweaked, "x"),
        (format!("{a}\r\n{b}"), "x"),
        (one.trim_end_matches('=').to_owned(), ""),
        ("not base64!".to_owned(), ""),
        ("AAAA".to_owned(), ""),
    ] {
        encs.push(e);
        wants.push(w.to_owned());
    }
    let out = common::go_run(
        &["-dir", dir, "decrypt"],
        &serde_json::to_vec(&encs).unwrap(),
    )
    .unwrap();
    let go_plain: Vec<String> = serde_json::from_str(&out).unwrap();
    assert_eq!(go_plain, wants, "Rust→Go");
    // …and Rust reads the lenient inputs exactly like Go.
    let rust_plain: Vec<String> = encs.iter().map(|e| v.open(e)).collect();
    assert_eq!(rust_plain, wants, "Rust lenient decoding = Go");
}

#[test]
fn go_reads_a_key_file_rust_created() {
    let d = tempfile::tempdir().unwrap();
    let v = Vault::load_or_create(d.path()).unwrap();
    let enc = v.seal("สร้างกุญแจโดย Rust");
    let dir = d.path().to_str().unwrap();
    let Some(out) = common::go_run(&["-dir", dir, "decrypt"], format!("[\"{enc}\"]").as_bytes())
    else {
        return;
    };
    let got: Vec<String> = serde_json::from_str(&out).unwrap();
    assert_eq!(got, ["สร้างกุญแจโดย Rust"]);
}
