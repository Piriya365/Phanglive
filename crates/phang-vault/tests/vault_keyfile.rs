//! vault.key handling. Go regenerates and OVERWRITES a missing/corrupt key; Rust creates one only
//! when the file does not exist and otherwise refuses, leaving the file untouched.

use std::fs;

use phang_vault::{KEY_FILE, Vault, VaultError};

#[test]
fn missing_key_is_created_32_bytes_mode_0600_and_reused() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join(KEY_FILE);
    let v1 = Vault::load_or_create(d.path()).unwrap();
    let key = fs::read(&p).unwrap();
    assert_eq!(key.len(), 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Go: os.WriteFile(p, key, 0o600) — same mode (both subject to the umask).
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let enc = v1.seal("คีย์สตรีมทดสอบ");
    let v2 = Vault::load_or_create(d.path()).unwrap();
    assert_eq!(fs::read(&p).unwrap(), key, "existing key is not replaced");
    assert_eq!(v2.open(&enc), "คีย์สตรีมทดสอบ");
}

#[test]
fn wrong_size_key_is_an_error_and_the_file_is_untouched() {
    for len in [0usize, 1, 31, 33, 64] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(KEY_FILE);
        let content: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
        fs::write(&p, &content).unwrap();
        let before = fs::metadata(&p).unwrap().modified().unwrap();
        let err = Vault::load_or_create(d.path()).unwrap_err();
        assert!(
            matches!(err, VaultError::KeyWrongSize { len: l, .. } if l == len as u64),
            "{err:?}"
        );
        let msg = err.to_string();
        assert!(
            msg.contains("ต้องเป็น 32 ไบต์") && msg.contains("ไม่สร้างกุญแจใหม่ทับ"),
            "{msg}"
        );
        assert_eq!(
            fs::read(&p).unwrap(),
            content,
            "len {len}: file must not change"
        );
        assert_eq!(fs::metadata(&p).unwrap().modified().unwrap(), before);
    }
}

#[test]
fn unreadable_key_is_an_error_not_a_new_key() {
    // vault.key that is a directory: reading fails with something other than NotFound.
    let d = tempfile::tempdir().unwrap();
    fs::create_dir(d.path().join(KEY_FILE)).unwrap();
    let err = Vault::load_or_create(d.path()).unwrap_err();
    assert!(matches!(err, VaultError::KeyUnreadable { .. }), "{err:?}");
    assert!(d.path().join(KEY_FILE).is_dir());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(KEY_FILE);
        fs::write(&p, [9u8; 32]).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&p).is_ok() {
            eprintln!("SKIP chmod 000 check: running with privileges that ignore file modes");
        } else {
            let err = Vault::load_or_create(d.path()).unwrap_err();
            assert!(matches!(err, VaultError::KeyUnreadable { .. }), "{err:?}");
        }
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read(&p).unwrap(), [9u8; 32]);
    }
}

#[test]
fn missing_data_dir_is_an_error_like_go() {
    let d = tempfile::tempdir().unwrap();
    let err = Vault::load_or_create(&d.path().join("no-such-dir")).unwrap_err();
    assert!(matches!(err, VaultError::KeyCreate { .. }), "{err:?}");
}
