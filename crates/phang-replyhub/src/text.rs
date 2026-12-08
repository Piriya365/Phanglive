//! Text helpers the reply hub needs from elsewhere in the Go engine
//! (`api.go`: `hasVisibleRune`, `isEcho`; `stream.go`: `truncate`), plus the few Go `strings`
//! functions whose Unicode behaviour differs from Rust's std and matters here.

/// `replyMaxRunes` (features.go): estimated TikTok chat comment length.
pub const REPLY_MAX_RUNES: usize = 150;
/// `maxKeywordLen` (api.go): QATab.tsx MAX_KEYWORD.
pub const MAX_KEYWORD_LEN: usize = 64;
/// `echoMinWeight` (api.go): keywordreply.isEcho @0x100ee7990 (cmp #0x12a).
pub const ECHO_MIN_WEIGHT: usize = 298;

/// Go `strings.ToLower`: maps every rune on its own with the simple (one-rune) lowercase mapping.
/// Rust's `str::to_lowercase` uses the full mapping (U+0130 → two runes) and a context rule for a
/// final sigma, so it is not used here.
pub fn go_lower(s: &str) -> String {
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// Go `strings.Join(strings.Fields(s), " ")`: runs of white space become one space, ends trimmed.
pub fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Go `utf8.RuneCountInString`.
pub fn rune_count(s: &str) -> usize {
    s.chars().count()
}

/// `truncate` (stream.go): keep the first `n` runes and add "…" when the text is longer.
pub fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n).collect();
    out.push('…');
    out
}

/// `hasVisibleRune` (api.go): the text holds at least one printable rune that is not white space
/// (Go `unicode.IsPrint(r) && !unicode.IsSpace(r)`).
pub fn has_visible_rune(t: &str) -> bool {
    t.chars().any(is_visible)
}

/// Go `unicode.IsPrint` minus `unicode.IsSpace`: letters, marks, numbers, punctuation and symbols.
/// Rust std has no general-category lookup, so this rejects control (Cc), white space (Zs/Zl/Zp),
/// format (Cf, table below) and private-use (Co) runes. Unassigned code points (Cn) count as
/// visible here, where Go says not printable.
fn is_visible(c: char) -> bool {
    !(c.is_control() || c.is_whitespace() || is_format(c) || is_private_use(c))
}

/// Unicode 15.0 category Cf (Go 1.2x tables).
fn is_format(c: char) -> bool {
    const CF: &[(u32, u32)] = &[
        (0x00AD, 0x00AD),
        (0x0600, 0x0605),
        (0x061C, 0x061C),
        (0x06DD, 0x06DD),
        (0x070F, 0x070F),
        (0x0890, 0x0891),
        (0x08E2, 0x08E2),
        (0x180E, 0x180E),
        (0x200B, 0x200F),
        (0x202A, 0x202E),
        (0x2060, 0x2064),
        (0x2066, 0x206F),
        (0xFEFF, 0xFEFF),
        (0xFFF9, 0xFFFB),
        (0x110BD, 0x110BD),
        (0x110CD, 0x110CD),
        (0x13430, 0x1343F),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0001, 0xE0001),
        (0xE0020, 0xE007F),
    ];
    let u = c as u32;
    CF.iter().any(|&(lo, hi)| (lo..=hi).contains(&u))
}

fn is_private_use(c: char) -> bool {
    let u = c as u32;
    (0xE000..=0xF8FF).contains(&u)
        || (0xF0000..=0xFFFFD).contains(&u)
        || (0x100000..=0x10FFFD).contains(&u)
}

/// `isEcho` (api.go): the message equals a reply, is "@someone <reply>", or is a long reply that
/// chat cut short with "…" (only for messages weighing ≥ 298, counting 1 per ASCII byte and 2 per
/// other rune). Both arguments are expected lowercased and trimmed by the caller.
pub fn is_echo(msg: &str, reply: &str) -> bool {
    if reply.is_empty() {
        return false;
    }
    if msg == reply {
        return true;
    }
    if let Some(head) = msg.strip_suffix(reply) {
        let head = head.trim();
        if head.starts_with('@') && !head.contains([' ', '\t']) {
            return true;
        }
    }
    let weight: usize = msg.chars().map(|r| if r.is_ascii() { 1 } else { 2 }).sum();
    if weight < ECHO_MIN_WEIGHT {
        return false;
    }
    let mut stem = msg.trim();
    if stem.starts_with('@')
        && let Some(i) = stem.find(' ')
        && i > 0
    {
        stem = stem[i + 1..].trim();
    }
    let stem = stem.strip_suffix('…').unwrap_or(stem).trim();
    !stem.is_empty() && reply.starts_with(stem)
}

/// `handleRe` (replyhub.go): `^[A-Za-z0-9_.]{2,30}$`.
pub fn is_valid_handle(h: &str) -> bool {
    (2..=30).contains(&h.len())
        && h.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_adds_ellipsis() {
        assert_eq!(truncate("กขค", 3), "กขค");
        assert_eq!(truncate("กขคง", 3), "กขค…");
    }

    #[test]
    fn visible_runes() {
        assert!(has_visible_rune(" ก "));
        assert!(!has_visible_rune(" \t\u{200B}\u{FEFF}\u{00A0}\u{3000}"));
        assert!(!has_visible_rune("\u{E000}"));
        assert!(has_visible_rune("🔥"));
    }

    #[test]
    fn lower_like_go() {
        assert_eq!(go_lower("ABC İ ΣΑΣ"), "abc i σασ");
    }

    #[test]
    fn echo_rules() {
        assert!(is_echo("หวัดดีค่ะ", "หวัดดีค่ะ"));
        assert!(is_echo("@nok หวัดดีค่ะ", "หวัดดีค่ะ"));
        assert!(!is_echo("@nok x หวัดดีค่ะ", "หวัดดีค่ะ"));
        assert!(!is_echo("x", ""));
        let long = "ก".repeat(160);
        let cut = format!("@nok {}…", "ก".repeat(150));
        assert!(is_echo(&cut, &long));
    }

    #[test]
    fn handles() {
        assert!(is_valid_handle("shop_1.th"));
        assert!(!is_valid_handle("a"));
        assert!(!is_valid_handle("ร้าน"));
        assert!(!is_valid_handle(&"a".repeat(31)));
        assert!(!is_valid_handle("ab\n"));
    }
}
