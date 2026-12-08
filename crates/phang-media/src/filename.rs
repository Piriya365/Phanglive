//! File-name rules from media.go (`normalizeVideoFilename`) and stream.go (`safeName`).

/// Go `strings.ToLower`: per rune (`unicode.ToLower`), no context rules (so `Σ` → `σ`,
/// `İ` → `i`).
pub(crate) fn go_lower(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c == '\u{130}' {
                return 'i';
            }
            let mut l = c.to_lowercase();
            match (l.next(), l.next()) {
                (Some(x), None) => x,
                _ => c,
            }
        })
        .collect()
}

/// Go `filepath.Ext` (Unix separator rules; on Windows Go also stops at `\` and `:`).
pub(crate) fn go_ext(s: &str) -> &str {
    for (i, c) in s.char_indices().rev() {
        if c == '/' || (cfg!(windows) && (c == '\\' || c == ':')) {
            return "";
        }
        if c == '.' {
            return &s[i..];
        }
    }
    ""
}

/// Go `normalizeVideoFilename`: lowercase, every rune outside `[a-z0-9_.-]` → `_`, collapse
/// `_` runs, trim `_.-`, empty → `video`; the extension is kept as lowercased.
pub fn normalize_video_filename(name: &str) -> String {
    let s = go_lower(name.trim());
    let ext = go_ext(&s);
    let base = &s[..s.len() - ext.len()];
    let mut out = String::with_capacity(base.len());
    for c in base.chars() {
        let c = if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-') {
            c
        } else {
            '_'
        };
        if c == '_' && out.ends_with('_') {
            continue;
        }
        out.push(c);
    }
    let trimmed = out.trim_matches(|c| matches!(c, '_' | '.' | '-'));
    let base = if trimmed.is_empty() { "video" } else { trimmed };
    format!("{base}{ext}")
}

/// Go `safeName`: the account name as used in a test-output file name.
pub fn safe_name(s: &str) -> String {
    let out = normalize_video_filename(&format!("{s}.x"));
    out.strip_suffix(".x").map(str::to_owned).unwrap_or(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_table() {
        let cases = [
            ("My Clip.MP4", "my_clip.mp4"),
            ("  __a b__.mp4 ", "a_b.mp4"),
            ("คลิป.mp4", "video.mp4"),
            ("", "video"),
            ("a..b.mp4", "a..b.mp4"),
            ("-x-.mp4", "x.mp4"),
            ("a/b.mp4", "a_b.mp4"),
            ("x.ทดสอบ", "x.ทดสอบ"),
            ("ΣΑ.mp4", "video.mp4"),
            ("a___b", "a_b"),
            ("noext", "noext"),
        ];
        for (input, want) in cases {
            assert_eq!(normalize_video_filename(input), want, "{input:?}");
        }
    }

    #[test]
    fn safe_name_table() {
        let cases = [
            ("ร้านเสื้อ", "video"),
            ("Shop A", "shop_a"),
            ("shop.a", "shop.a"),
            ("", "video"),
            ("บัญชีไม่มีชื่อ", "video"),
        ];
        for (input, want) in cases {
            assert_eq!(safe_name(input), want, "{input:?}");
        }
    }
}
