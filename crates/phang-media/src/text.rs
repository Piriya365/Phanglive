//! Thai text helpers from stream.go.

/// Go `thaiDuration(sec)`: `1 ชม. 2 นาที 3 วินาที`, parts that are 0 left out, `0 วินาที` for 0.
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
        return "0 วินาที".into();
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thai_duration_table() {
        let cases = [
            (0, "0 วินาที"),
            (59, "59 วินาที"),
            (60, "1 นาที"),
            (180, "3 นาที"),
            (3600, "1 ชม."),
            (3661, "1 ชม. 1 นาที 1 วินาที"),
            (86400, "24 ชม."),
            (-5, "0 วินาที"),
        ];
        for (s, want) in cases {
            assert_eq!(thai_duration(s), want, "{s}");
        }
    }
}
