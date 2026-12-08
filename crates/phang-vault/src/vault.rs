//! Local encryption of secrets, byte-compatible with `backend/cookie.go` (`openVault`, `seal`,
//! `open`, lines 54–102).
//!
//! Format (verified against cookie.go):
//! * key file `<dataDir>/vault.key`: the raw 32 key bytes, nothing else; created with mode 0600.
//! * cipher: AES-256-GCM, 12-byte random nonce, 16-byte tag, no associated data.
//! * stored value: standard base64 **with** `=` padding of `nonce ‖ ciphertext ‖ tag`.
//! * the empty string is stored as `""` and opens to `""`; anything that does not open gives `""`.
//!
//! One deliberate difference from Go: Go makes a new key and **overwrites** `vault.key` when the
//! file cannot be read or is not 32 bytes long, which makes every stored secret unreadable.
//! [`Vault::load_or_create`] creates a key only when the file does not exist at all and otherwise
//! returns a [`VaultError`] and leaves the file alone.

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit};
use base64::Engine;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

/// Name of the key file inside the data dir (same as Go).
pub const KEY_FILE: &str = "vault.key";

const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;

/// Go's `base64.StdEncoding`: standard alphabet, `=` padding required on decode and written on
/// encode, and — unlike Rust's `STANDARD` — non-zero trailing bits are accepted on decode (Go's
/// StdEncoding is not `.Strict()`).
const GO_STD: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_encode_padding(true)
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::RequireCanonical),
);

/// Why the vault could not be opened. Messages are Thai because they reach the person.
#[derive(Debug)]
pub enum VaultError {
    /// `vault.key` exists but is not 32 bytes. Never overwritten.
    KeyWrongSize { path: PathBuf, len: u64 },
    /// `vault.key` exists (or may exist) but could not be read. Never overwritten.
    KeyUnreadable { path: PathBuf, source: io::Error },
    /// `vault.key` did not exist and could not be created.
    KeyCreate { path: PathBuf, source: io::Error },
    /// The operating system's random source failed.
    Random(String),
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VaultError::KeyWrongSize { path, len } => write!(
                f,
                "ไฟล์กุญแจ {} มีขนาด {len} ไบต์ (ต้องเป็น 32 ไบต์) — แอปไม่สร้างกุญแจใหม่ทับ \
                 เพราะ cookie และคีย์สตรีมที่เก็บไว้จะถอดไม่ได้อีกเลย: ให้กู้ไฟล์เดิมจากสำรอง \
                 หรือถ้าตั้งใจเริ่มใหม่ ให้ย้ายไฟล์นี้ออกเองแล้วเปิดแอปอีกครั้ง",
                path.display()
            ),
            VaultError::KeyUnreadable { path, source } => write!(
                f,
                "อ่านไฟล์กุญแจ {} ไม่ได้ ({source}) — แอปไม่สร้างกุญแจใหม่ทับ \
                 ให้ตรวจสิทธิ์ของไฟล์หรือกู้ไฟล์จากสำรอง",
                path.display()
            ),
            VaultError::KeyCreate { path, source } => {
                write!(f, "สร้างไฟล์กุญแจ {} ไม่ได้ ({source})", path.display())
            }
            VaultError::Random(e) => write!(f, "สุ่มกุญแจไม่ได้ ({e})"),
        }
    }
}

impl std::error::Error for VaultError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            VaultError::KeyUnreadable { source, .. } | VaultError::KeyCreate { source, .. } => {
                Some(source)
            }
            _ => None,
        }
    }
}

/// The AES-256-GCM vault. Cheap to share by reference; holds no file handle.
#[derive(Clone)]
pub struct Vault {
    aead: Aes256Gcm,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Vault { .. }")
    }
}

impl Vault {
    /// Port of Go `openVault(dir)`: loads `<dir>/vault.key`, or creates it (mode 0600 on Unix)
    /// **only if the file does not exist**. A file of the wrong size or one that cannot be read
    /// is an error and is left untouched. Like Go, the directory itself must already exist.
    pub fn load_or_create(dir: &Path) -> Result<Vault, VaultError> {
        let path = dir.join(KEY_FILE);
        match fs::read(&path) {
            Ok(key) => {
                let key: [u8; KEY_LEN] =
                    key.as_slice()
                        .try_into()
                        .map_err(|_| VaultError::KeyWrongSize {
                            path: path.clone(),
                            len: key.len() as u64,
                        })?;
                Ok(Vault::from_key(&key))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut key = [0u8; KEY_LEN];
                getrandom::fill(&mut key).map_err(|e| VaultError::Random(e.to_string()))?;
                write_new_key(&path, &key)?;
                Ok(Vault::from_key(&key))
            }
            Err(source) => Err(VaultError::KeyUnreadable { path, source }),
        }
    }

    /// A vault from a known key (tests, golden fixtures, migration tools).
    pub fn from_key(key: &[u8; KEY_LEN]) -> Vault {
        Vault {
            aead: Aes256Gcm::new(key.into()),
        }
    }

    /// Port of Go `seal`: `""` → `""`, otherwise base64(nonce ‖ ciphertext ‖ tag) with a fresh
    /// random nonce.
    ///
    /// # Panics
    /// If the operating system's random source fails (Go would silently use an all-zero nonce).
    pub fn seal(&self, plain: &str) -> String {
        if plain.is_empty() {
            return String::new();
        }
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).expect("ผังไลฟ์: OS random source failed (vault nonce)");
        let ct = self
            .aead
            .encrypt(&nonce.into(), plain.as_bytes())
            .expect("AES-GCM encryption of an in-memory buffer cannot fail");
        let mut raw = Vec::with_capacity(NONCE_LEN + ct.len());
        raw.extend_from_slice(&nonce);
        raw.extend_from_slice(&ct);
        GO_STD.encode(raw)
    }

    /// Port of Go `open`: returns `""` for `""` and for anything that is not valid base64, is too
    /// short, or fails authentication. Like Go's decoder, `\r` and `\n` inside the text are
    /// ignored. A plaintext that is not UTF-8 (Go never writes one) also gives `""`.
    pub fn open(&self, enc: &str) -> String {
        if enc.is_empty() {
            return String::new();
        }
        let cleaned: Vec<u8> = enc.bytes().filter(|b| *b != b'\r' && *b != b'\n').collect();
        let Ok(raw) = GO_STD.decode(cleaned) else {
            return String::new();
        };
        if raw.len() < NONCE_LEN {
            return String::new();
        }
        let (nonce, ct) = raw.split_at(NONCE_LEN);
        let Ok(nonce) = <[u8; NONCE_LEN]>::try_from(nonce) else {
            return String::new();
        };
        match self.aead.decrypt(&nonce.into(), ct) {
            Ok(p) => String::from_utf8(p).unwrap_or_default(),
            Err(_) => String::new(),
        }
    }
}

/// Creates the key file without ever replacing an existing one (`create_new`), mode 0600.
fn write_new_key(path: &Path, key: &[u8; KEY_LEN]) -> Result<(), VaultError> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(|source| VaultError::KeyCreate {
        path: path.to_path_buf(),
        source,
    })?;
    let written = f.write_all(key).and_then(|()| f.sync_all());
    if let Err(source) = written {
        drop(f);
        // The file is ours (create_new succeeded) and holds no usable key: remove it so the next
        // start does not stop on a half-written key.
        let _ = fs::remove_file(path);
        return Err(VaultError::KeyCreate {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_vault() -> Vault {
        let mut key = [0u8; 32];
        for (i, b) in key.iter_mut().enumerate() {
            *b = i as u8;
        }
        Vault::from_key(&key)
    }

    #[test]
    fn roundtrip_and_empty() {
        let v = test_vault();
        assert_eq!(v.seal(""), "");
        assert_eq!(v.open(""), "");
        for p in ["a", "sessionid=fake", "ผังไลฟ์ ทดสอบ", &"x".repeat(10_000)]
        {
            let e = v.seal(p);
            assert_eq!(v.open(&e), p);
            // nonce(12) + plaintext + tag(16), padded base64
            assert_eq!(GO_STD.decode(&e).unwrap().len(), 12 + p.len() + 16);
            assert_eq!(e.len() % 4, 0);
        }
        assert_ne!(v.seal("same"), v.seal("same"), "nonce must be random");
    }

    #[test]
    fn open_rejects_garbage_like_go() {
        let v = test_vault();
        for bad in [
            "bad",
            "AAAA",
            "!!!!",
            "AAAAAAAAAAAAAAAA",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ] {
            assert_eq!(v.open(bad), "", "{bad}");
        }
        // Unpadded base64 is rejected by Go's StdEncoding.
        let e = v.seal("hello");
        let unpadded = e.trim_end_matches('=');
        if unpadded != e {
            assert_eq!(v.open(unpadded), "");
        }
        // Tampering is detected.
        let mut raw = GO_STD.decode(&e).unwrap();
        raw[13] ^= 1;
        assert_eq!(v.open(&GO_STD.encode(raw)), "");
    }

    #[test]
    fn open_ignores_newlines_like_go() {
        let v = test_vault();
        let e = v.seal("cookie-with-newline-in-storage");
        let (a, b) = e.split_at(10);
        assert_eq!(
            v.open(&format!("{a}\r\n{b}\n")),
            "cookie-with-newline-in-storage"
        );
    }
}
