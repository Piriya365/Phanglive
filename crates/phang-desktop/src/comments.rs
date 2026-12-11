//! The comments download: every chat line of a live (`GET /api/live/{sid}/comments`) as a CSV
//! file the seller opens in Excel or Google Sheets, with the clock time of each comment and how far
//! into the live it came.

use chrono::{DateTime, TimeZone};
use serde_json::Value;

/// Column headers.
pub const HEADERS: [&str; 8] = [
    "วันที่",
    "เวลา",
    "นาทีที่ของไลฟ์",
    "ประเภท",
    "ชื่อ",
    "@ไอดี",
    "ข้อความ",
    "สถานะ",
];

/// Excel reads a UTF-8 CSV as Thai only with a byte order mark.
const BOM: &str = "\u{feff}";

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// One CSV cell: quoted when needed, and text a spreadsheet would run as a formula
/// (`=`, `+`, `-`, `@`, …) starts with `'` so it stays text.
pub fn cell(text: &str) -> String {
    let mut t = text.to_string();
    if t.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        t.insert(0, '\'');
    }
    if t.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", t.replace('"', "\"\""))
    } else {
        t
    }
}

/// `H:MM:SS` from a number of seconds (never negative).
pub fn elapsed(secs: i64) -> String {
    let s = secs.max(0);
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// What the line is: a customer's comment, the shop's reply, or an announcement.
pub fn kind_label(kind: &str, source: &str) -> &'static str {
    match (kind, source) {
        ("reply", "promo") => "ประกาศ",
        ("reply", _) => "ร้านตอบ",
        _ => "ลูกค้า",
    }
}

pub fn status_label(status: &str) -> String {
    match status {
        "queued" => "รอส่ง".into(),
        "sent" => "ส่งแล้ว".into(),
        "failed" => "ส่งไม่สำเร็จ".into(),
        "answered" => "ตอบแล้ว".into(),
        other => other.to_string(),
    }
}

/// Without a known start (a channel that airs from the TikTok app: its room keeps every live since
/// the app opened), a pause this long starts a new live for "นาทีที่ของไลฟ์".
pub const NEW_LIVE_GAP_SECS: i64 = 30 * 60;

/// The CSV for one live, times shown in `tz`. "นาทีที่ของไลฟ์" counts from the live's start; when
/// that is unknown, from the first line after a pause of [`NEW_LIVE_GAP_SECS`] (or the first line).
pub fn csv<Tz: TimeZone>(resp: &Value, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let lines: &[Value] = resp
        .get("comments")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    let parse = |t: &str| DateTime::parse_from_rfc3339(t).ok();
    let known = parse(s(resp, "startedAt"));
    let mut start = known;
    let mut prev: Option<DateTime<chrono::FixedOffset>> = None;
    let mut out = String::from(BOM);
    out.push_str(&HEADERS.join(","));
    out.push_str("\r\n");
    for l in lines {
        let at = parse(s(l, "at"));
        let (date, time) = at.map_or((String::new(), String::new()), |t| {
            let t = t.with_timezone(tz);
            (
                t.format("%Y-%m-%d").to_string(),
                t.format("%H:%M:%S").to_string(),
            )
        });
        if known.is_none()
            && let Some(a) = at
        {
            if start.is_none() || prev.is_some_and(|p| (a - p).num_seconds() >= NEW_LIVE_GAP_SECS) {
                start = Some(a);
            }
            prev = Some(a);
        }
        let into = match (at, start) {
            (Some(a), Some(b)) => elapsed((a - b).num_seconds()),
            _ => String::new(),
        };
        let unique = s(l, "uniqueId");
        let row = [
            date,
            time,
            into,
            kind_label(s(l, "kind"), s(l, "source")).to_string(),
            s(l, "user").to_string(),
            if unique.is_empty() {
                String::new()
            } else {
                format!("@{unique}")
            },
            s(l, "text").to_string(),
            status_label(s(l, "status")),
        ];
        out.push_str(&row.iter().map(|c| cell(c)).collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    out
}

/// How many lines the answer holds.
pub fn count(resp: &Value) -> usize {
    resp.get("comments")
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

/// `คอมเมนต์-@handle-YYYY-MM-DD-HHMM.csv` (the live's start, else its first line, else now).
pub fn file_name<Tz: TimeZone>(resp: &Value, handle: &str, tz: &Tz, now: DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let first = resp
        .get("comments")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .map(|l| s(l, "at"))
        .unwrap_or("");
    let when = [s(resp, "startedAt"), first]
        .iter()
        .find_map(|t| DateTime::parse_from_rfc3339(t).ok())
        .map_or(now, |t| t.with_timezone(tz));
    let who = if crate::ids::is_handle(handle) {
        format!("@{handle}-")
    } else {
        String::new()
    };
    format!("คอมเมนต์-{who}{}.csv", when.format("%Y-%m-%d-%H%M"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;
    use serde_json::json;

    fn bkk() -> FixedOffset {
        FixedOffset::east_opt(7 * 3600).unwrap()
    }

    #[test]
    fn cells() {
        assert_eq!(cell("สวัสดีค่ะ"), "สวัสดีค่ะ");
        assert_eq!(cell("a,b"), "\"a,b\"");
        assert_eq!(cell("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(cell("two\nlines"), "\"two\nlines\"");
        assert_eq!(cell("=HYPERLINK(\"x\")"), "\"'=HYPERLINK(\"\"x\"\")\"");
        assert_eq!(cell("@shop"), "'@shop");
        assert_eq!(cell("-50%"), "'-50%");
    }

    #[test]
    fn elapsed_format() {
        assert_eq!(elapsed(0), "0:00:00");
        assert_eq!(elapsed(755), "0:12:35");
        assert_eq!(elapsed(3 * 3600 + 61), "3:01:01");
        assert_eq!(elapsed(-5), "0:00:00");
    }

    #[test]
    fn whole_file() {
        let resp = json!({
            "startedAt": "2026-12-11T13:00:00Z",
            "comments": [
                {"at": "2026-12-11T13:12:35Z", "kind": "viewer", "user": "น้องเอ", "uniqueId": "a_1", "text": "ราคาเท่าไหร่คะ, ส่งฟรีไหม"},
                {"at": "2026-12-11T13:12:41Z", "kind": "reply", "user": "ร้าน", "text": "กดตะกร้าดูราคาได้เลยค่ะ", "source": "script", "status": "sent"},
                {"at": "2026-12-11T13:15:00Z", "kind": "reply", "user": "ร้าน", "text": "โปรวันนี้ลด 50%", "source": "promo", "status": "failed"},
                {"at": "bad", "kind": "viewer", "user": "x", "text": "?"}
            ]
        });
        let out = csv(&resp, &bkk());
        assert!(out.starts_with('\u{feff}'));
        let lines: Vec<&str> = out.trim_start_matches('\u{feff}').split("\r\n").collect();
        assert_eq!(lines[0], "วันที่,เวลา,นาทีที่ของไลฟ์,ประเภท,ชื่อ,@ไอดี,ข้อความ,สถานะ");
        assert_eq!(
            lines[1],
            "2026-12-11,20:12:35,0:12:35,ลูกค้า,น้องเอ,'@a_1,\"ราคาเท่าไหร่คะ, ส่งฟรีไหม\","
        );
        assert_eq!(
            lines[2],
            "2026-12-11,20:12:41,0:12:41,ร้านตอบ,ร้าน,,กดตะกร้าดูราคาได้เลยค่ะ,ส่งแล้ว"
        );
        assert_eq!(
            lines[3],
            "2026-12-11,20:15:00,0:15:00,ประกาศ,ร้าน,,โปรวันนี้ลด 50%,ส่งไม่สำเร็จ"
        );
        assert_eq!(lines[4], ",,,ลูกค้า,x,,?,");
        assert_eq!(lines[5], "");
        assert_eq!(count(&resp), 4);

        // No start: counted from the first line.
        let resp = json!({"comments": [
            {"at": "2026-12-11T13:12:35Z", "kind": "viewer", "user": "a", "text": "1"},
            {"at": "2026-12-11T13:13:40Z", "kind": "viewer", "user": "b", "text": "2"}
        ]});
        let out = csv(&resp, &bkk());
        assert!(out.contains(",0:00:00,ลูกค้า,a,"));
        assert!(out.contains(",0:01:05,ลูกค้า,b,"));

        // No start, two lives an hour apart: the second counts from its own first line.
        let resp = json!({"comments": [
            {"at": "2026-12-11T13:00:00Z", "kind": "viewer", "user": "a", "text": "1"},
            {"at": "2026-12-11T13:20:00Z", "kind": "viewer", "user": "b", "text": "2"},
            {"at": "2026-12-11T15:00:00Z", "kind": "viewer", "user": "c", "text": "3"},
            {"at": "2026-12-11T15:02:30Z", "kind": "viewer", "user": "d", "text": "4"}
        ]});
        let out = csv(&resp, &bkk());
        assert!(out.contains(",0:20:00,ลูกค้า,b,"));
        assert!(out.contains(",0:00:00,ลูกค้า,c,"));
        assert!(out.contains(",0:02:30,ลูกค้า,d,"));
        assert_eq!(count(&json!({})), 0);
    }

    #[test]
    fn names() {
        let now = bkk().with_ymd_and_hms(2026, 12, 12, 9, 0, 0).unwrap();
        let resp = json!({"startedAt": "2026-12-11T13:05:00Z", "comments": []});
        assert_eq!(
            file_name(&resp, "shop.th", &bkk(), now),
            "คอมเมนต์-@shop.th-2026-12-11-2005.csv"
        );
        assert_eq!(
            file_name(&json!({}), "", &bkk(), now),
            "คอมเมนต์-2026-12-12-0900.csv"
        );
        assert_eq!(
            file_name(&json!({}), "a/b", &bkk(), now),
            "คอมเมนต์-2026-12-12-0900.csv"
        );
    }
}
