//! IDs and timestamps, byte-identical to Go's `newID` and `nowISO` (`backend/db.go`).

use chrono::{DateTime, SecondsFormat, Utc};

/// Random bytes in an ID (`make([]byte, 12)` in Go): the hex string is twice as long.
pub const ID_BYTES: usize = 12;
/// Length of an ID string: 24 lowercase hex characters.
pub const ID_LEN: usize = ID_BYTES * 2;

/// Go `newID()`: 12 bytes from the OS CSPRNG as lowercase hex (`hex.EncodeToString`).
///
/// # Panics
/// If the OS random source fails. Go's `crypto/rand.Read` (Go 1.24+) never returns an error
/// and aborts the program in that case, so this is the same outcome.
pub fn new_id() -> String {
    let mut b = [0u8; ID_BYTES];
    getrandom::fill(&mut b).expect("OS random source unavailable");
    hex_lower(&b)
}

/// Lowercase hex, same as Go `hex.EncodeToString`.
pub fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(DIGITS[usize::from(b >> 4)] as char);
        s.push(DIGITS[usize::from(b & 0x0f)] as char);
    }
    s
}

/// Go `nowISO()`: `time.Now().UTC().Format(time.RFC3339)`, e.g. `2026-12-08T09:05:03Z`.
pub fn now_iso() -> String {
    format_iso(Utc::now())
}

/// Format a UTC time the way Go's `Format(time.RFC3339)` does for a UTC time: whole seconds
/// (fraction truncated, not rounded) and a literal `Z`.
pub fn format_iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Timelike};

    #[test]
    fn new_id_is_24_lowercase_hex() {
        for _ in 0..200 {
            let id = new_id();
            assert_eq!(id.len(), ID_LEN, "{id}");
            assert!(
                id.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
                "{id}"
            );
        }
        assert_ne!(new_id(), new_id());
    }

    #[test]
    fn hex_matches_go_encoding() {
        let cases: &[(&[u8], &str)] = &[
            (&[], ""),
            (&[0x00], "00"),
            (&[0x0f, 0xf0, 0xab], "0ff0ab"),
            (
                &[0xde, 0xad, 0xbe, 0xef, 0, 1, 2, 3, 4, 5, 6, 0xff],
                "deadbeef00010203040506ff",
            ),
        ];
        for (input, want) in cases {
            assert_eq!(hex_lower(input), *want);
        }
    }

    #[test]
    fn iso_matches_go_rfc3339_utc() {
        // Values checked against Go: time.Date(...).UTC().Format(time.RFC3339)
        let cases = [
            ((2026, 12, 8, 9, 5, 3, 0), "2026-12-08T09:05:03Z"),
            ((2026, 1, 1, 0, 0, 0, 999_999_999), "2026-01-01T00:00:00Z"),
            (
                (1999, 12, 31, 23, 59, 59, 500_000_000),
                "1999-12-31T23:59:59Z",
            ),
            ((2024, 2, 29, 12, 0, 0, 1), "2024-02-29T12:00:00Z"),
            ((1, 1, 1, 0, 0, 0, 0), "0001-01-01T00:00:00Z"),
        ];
        for ((y, mo, d, h, mi, s, ns), want) in cases {
            let t = Utc
                .with_ymd_and_hms(y, mo, d, h, mi, s)
                .unwrap()
                .with_nanosecond(ns)
                .unwrap();
            assert_eq!(format_iso(t), want);
        }
    }

    #[test]
    fn now_iso_shape() {
        let s = now_iso();
        assert_eq!(s.len(), 20, "{s}");
        let b = s.as_bytes();
        assert_eq!(
            (b[4], b[7], b[10], b[13], b[16], b[19]),
            (b'-', b'-', b'T', b':', b':', b'Z')
        );
    }
}
