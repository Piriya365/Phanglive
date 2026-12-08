//! Small helpers that reproduce Go standard-library string behaviour exactly where Rust's
//! obvious equivalent differs.

/// `string(b)` as Go's `encoding/json` would print it: every byte that is not part of a valid
/// UTF-8 sequence becomes one U+FFFD (Go's `utf8.DecodeRune` reports invalid input one byte at a
/// time; `String::from_utf8_lossy` would merge a broken sequence into a single U+FFFD).
pub(crate) fn lossy_per_byte(mut b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len());
    loop {
        match std::str::from_utf8(b) {
            Ok(s) => {
                out.push_str(s);
                return out;
            }
            Err(e) => {
                let good = e.valid_up_to();
                // SAFETY-free: from_utf8 just told us this prefix is valid.
                out.push_str(std::str::from_utf8(&b[..good]).unwrap_or_default());
                let bad = e.error_len().unwrap_or(b.len() - good);
                for _ in 0..bad {
                    out.push('\u{FFFD}');
                }
                b = &b[good + bad..];
            }
        }
    }
}

/// Go `strings.ToLower`: per-rune simple lowercase mapping (U+0130 → 'i', no final-sigma rule),
/// unlike `str::to_lowercase`.
pub(crate) fn to_lower(s: &str) -> String {
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// Folds one rune the way Go's `strings.EqualFold` / `encoding/json` key matching would, but only
/// as far as matters for comparing with an ASCII name: the two non-ASCII runes whose fold orbit
/// contains an ASCII letter are U+017F (ſ ~ s) and U+212A (Kelvin ~ k).
fn fold_to_ascii_upper(c: char) -> char {
    match c {
        '\u{017F}' => 'S',
        '\u{212A}' => 'K',
        _ => c.to_ascii_uppercase(),
    }
}

/// Go `strings.EqualFold(s, name)` for an ASCII `name`.
pub(crate) fn equal_fold_ascii(s: &str, name: &str) -> bool {
    debug_assert!(name.is_ascii());
    let mut a = s.chars();
    let mut b = name.chars();
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if fold_to_ascii_upper(x) == y.to_ascii_uppercase() => {}
            _ => return false,
        }
    }
}

/// Go `url.QueryUnescape`: `+` → space, `%XX` → byte; any bad escape is an error.
pub(crate) fn query_unescape(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hi = b.get(i + 1).and_then(|c| (*c as char).to_digit(16))?;
                let lo = b.get(i + 2).and_then(|c| (*c as char).to_digit(16))?;
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    Some(out)
}

/// Go `%q` for the plain strings that appear in error messages (URLs).
pub(crate) fn quote(s: &str) -> String {
    format!("{s:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lossy_matches_go_json() {
        // A Thai character (3 bytes) cut after 2 bytes → Go prints two U+FFFD.
        let thai = "ก".as_bytes();
        assert_eq!(lossy_per_byte(&thai[..2]), "\u{FFFD}\u{FFFD}");
        assert_eq!(
            lossy_per_byte(b"a\xED\xA0\x80b"),
            "a\u{FFFD}\u{FFFD}\u{FFFD}b"
        );
        assert_eq!(lossy_per_byte("ผัง".as_bytes()), "ผัง");
    }

    #[test]
    fn lower_and_fold() {
        assert_eq!(to_lower("LOGİN"), "login");
        assert!(equal_fold_ascii("COOKIE", "cookie"));
        assert!(equal_fold_ascii("Coo\u{212A}ie", "cookie"));
        assert!(equal_fold_ascii("me\u{017F}sage", "message"));
        assert!(!equal_fold_ascii("cookies", "cookie"));
        assert!(!equal_fold_ascii("cookıe", "cookie"));
    }

    #[test]
    fn unescape() {
        assert_eq!(query_unescape("a%7Cb+c").unwrap(), b"a|b c");
        assert!(query_unescape("a%zz").is_none());
        assert!(query_unescape("a%7").is_none());
    }
}
