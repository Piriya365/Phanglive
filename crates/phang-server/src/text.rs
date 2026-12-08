//! Small text helpers from the Go engine (stream.go, media.go).

pub use phang_replyhub::text::{go_lower, has_visible_rune, is_echo, rune_count, truncate};

/// Go `normalizeVideoFilename`: lowercase, `[^a-z0-9_.-]` → "_", runs of "_" collapsed, "_.-"
/// trimmed from the name part, empty → "video"; the extension is kept as it was (lowercased).
pub fn normalize_video_filename(name: &str) -> String {
    let s = go_lower(name.trim());
    let ext = crate::gopath::ext(&s).to_string();
    let base = &s[..s.len() - ext.len()];
    let mut out = String::with_capacity(base.len());
    for c in base.chars() {
        let ok = c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-');
        let c = if ok { c } else { '_' };
        if c == '_' && out.ends_with('_') {
            continue;
        }
        out.push(c);
    }
    let trimmed = out.trim_matches(|c| matches!(c, '_' | '.' | '-'));
    let base = if trimmed.is_empty() { "video" } else { trimmed };
    format!("{base}{ext}")
}

/// Go `safeName`.
pub fn safe_name(s: &str) -> String {
    let out = normalize_video_filename(&format!("{s}.x"));
    out.strip_suffix(".x").map_or(out.clone(), str::to_string)
}

/// Go `thaiDuration`.
pub fn thai_duration(sec: i64) -> String {
    let (h, m, s) = (sec / 3600, (sec % 3600) / 60, sec % 60);
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(format!("{h} ชม."));
    }
    if m > 0 {
        parts.push(format!("{m} นาที"));
    }
    if s > 0 {
        parts.push(format!("{s} วินาที"));
    }
    if parts.is_empty() {
        return "0 วินาที".to_string();
    }
    parts.join(" ")
}

/// Go `digitsRe` (`^\d{3,25}$`, ASCII digits).
pub fn is_digits_id(s: &str) -> bool {
    (3..=25).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames() {
        assert_eq!(normalize_video_filename("My Clip!!.MP4"), "my_clip.mp4");
        assert_eq!(normalize_video_filename("คลิป.mp4"), "video.mp4");
        assert_eq!(safe_name("ร้านหลัก ทดสอบ"), "video");
        assert_eq!(safe_name("Shop A"), "shop_a");
    }

    #[test]
    fn durations() {
        assert_eq!(thai_duration(0), "0 วินาที");
        assert_eq!(thai_duration(3661), "1 ชม. 1 นาที 1 วินาที");
        assert_eq!(thai_duration(3600), "1 ชม.");
    }
}
