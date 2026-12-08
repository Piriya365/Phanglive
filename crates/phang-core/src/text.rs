//! String helpers whose exact output ends up in the database.

/// Go `truncate(s, n)` (`backend/stream.go`): keep the first `n` Unicode scalar values and add
/// `…` when anything was cut. Counts runes, not bytes, so Thai text is cut on a character.
pub fn truncate_runes(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        None => s.to_owned(),
        Some((at, _)) => {
            let mut out = String::with_capacity(at + '…'.len_utf8());
            out.push_str(&s[..at]);
            out.push('…');
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_table() {
        let cases = [
            ("", 3, ""),
            ("abc", 3, "abc"),
            ("abcd", 3, "abc…"),
            ("abcd", 0, "…"),
            ("", 0, ""),
            ("สวัสดีครับ", 4, "สวัส…"),
            ("สวัสดี", 6, "สวัสดี"),
            ("a😀b", 2, "a😀…"),
        ];
        for (input, n, want) in cases {
            assert_eq!(truncate_runes(input, n), want, "truncate({input:?}, {n})");
        }
    }
}
