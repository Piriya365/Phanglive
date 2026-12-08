//! Reply script: "keywords = reply | reply" lines the seller pastes or loads (replyhub.go).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::promo::parse_promo_lines;
use crate::text::{
    MAX_KEYWORD_LEN, REPLY_MAX_RUNES, collapse_spaces, go_lower, has_visible_rune, is_echo,
    rune_count, truncate,
};

/// `hubScriptMaxLen`: lines kept in a script.
pub const HUB_SCRIPT_MAX_LEN: usize = 300;
/// `hubScriptBytes`: the most bytes a pasted script (or promo text) may have.
pub const HUB_SCRIPT_BYTES: usize = 200 * 1024;

/// `hubLine`: one usable script line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubLine {
    pub line: usize,
    pub keywords: Vec<String>,
    pub replies: Vec<String>,
}

/// `hubProblem`: why a script (or promo) line was not taken, with its 1-based line number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubProblem {
    pub line: usize,
    pub message: String,
}

impl HubProblem {
    pub(crate) fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

/// `SampleReplyScript`: shown in the app so the seller can try the system before writing their own.
pub const SAMPLE_REPLY_SCRIPT: &str = "# สคริปตัวอย่าง — แก้หรือวางสคริปของคุณแทนได้
# รูปแบบ: คำที่ลูกค้าพิมพ์ (คั่นด้วย ,) = คำตอบ (มีหลายแบบให้คั่นด้วย |)
# ใส่ {name} ในคำตอบ = ชื่อคนที่คอมเมนต์
ราคา, เท่าไหร่, กี่บาท = ราคาอยู่ในตะกร้าสีส้มเลยค่ะ {name} | กดตะกร้าด้านล่างดูราคาได้เลยค่ะ
สั่งยังไง, สั่งซื้อ, สั่งได้ไหม = กดตะกร้าสีส้ม เลือกสินค้า แล้วกดซื้อได้เลยค่ะ | สั่งผ่านตะกร้าในไลฟ์ได้เลยค่ะ {name}
ส่งฟรี, ค่าส่ง = ดูโค้ดส่งฟรีในตะกร้าได้เลยค่ะ | มีโค้ดส่งฟรีในตะกร้าค่ะ
ปลายทาง, cod = เก็บเงินปลายทางได้ค่ะ {name}
ไซส์, size, ขนาด = รายละเอียดไซส์อยู่ในหน้าสินค้าในตะกร้าค่ะ
ของแท้, แท้ไหม = ของแท้ 100% ค่ะ มีรับประกันค่ะ
สวัสดี, หวัดดี = สวัสดีค่ะ {name} ยินดีต้อนรับค่ะ | หวัดดีค่ะ {name} ฝากกดติดตามด้วยนะคะ";

/// Go `strings.Split(strings.ReplaceAll(text, "\r\n", "\n"), "\n")` with 1-based line numbers.
pub(crate) fn numbered_lines(text: &str) -> Vec<(usize, String)> {
    text.replace("\r\n", "\n")
        .split('\n')
        .enumerate()
        .map(|(i, l)| (i + 1, l.to_string()))
        .collect()
}

/// `parseReplyScript`: reads "keywords = reply | reply" lines (or "keywords => reply", or
/// keyword<TAB>reply as copied from a spreadsheet). Blank lines and lines starting with # are
/// skipped. Returns the usable lines and the problems, in line order.
pub fn parse_reply_script(text: &str) -> (Vec<HubLine>, Vec<HubProblem>) {
    let mut lines = Vec::new();
    let mut probs = Vec::new();
    for (n, raw) in numbered_lines(text) {
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let (left, right) = if t.contains("=>") {
            t.split_once("=>").unwrap_or((t, ""))
        } else if t.contains('=') {
            t.split_once('=').unwrap_or((t, ""))
        } else if raw.contains('\t') {
            // Go: strings.Cut(strings.TrimSpace(raw), "\t") — a tab only at the ends of the line
            // is trimmed away, so the whole line becomes the keyword side.
            t.split_once('\t').unwrap_or((t, ""))
        } else {
            probs.push(HubProblem::new(
                n,
                "ไม่พบเครื่องหมาย = คั่นระหว่างคำที่ลูกค้าพิมพ์กับคำตอบ",
            ));
            continue;
        };
        let mut hl = HubLine {
            line: n,
            keywords: Vec::new(),
            replies: Vec::new(),
        };
        for k in left.split([',', '，', '、']) {
            let k = k.trim().trim_matches(['"', '\'', '“', '”']).trim();
            if !has_visible_rune(k) {
                continue;
            }
            if rune_count(k) > MAX_KEYWORD_LEN {
                probs.push(HubProblem::new(
                    n,
                    format!("คำ “{}” ยาวเกิน {} ตัวอักษร", truncate(k, 20), MAX_KEYWORD_LEN),
                ));
                continue;
            }
            hl.keywords.push(k.to_string());
        }
        for rp in right.split('|') {
            let rp = rp.trim();
            if !has_visible_rune(rp) {
                continue;
            }
            if rune_count(rp) > REPLY_MAX_RUNES {
                probs.push(HubProblem::new(
                    n,
                    format!("คำตอบยาวเกิน {REPLY_MAX_RUNES} ตัวอักษร (TikTok ตัดคอมเมนต์ยาว)"),
                ));
                continue;
            }
            hl.replies.push(rp.to_string());
        }
        if hl.keywords.is_empty() {
            probs.push(HubProblem::new(n, "ยังไม่มีคำที่ลูกค้าพิมพ์ (ด้านซ้ายของ =)"));
            continue;
        }
        if hl.replies.is_empty() {
            probs.push(HubProblem::new(n, "ยังไม่มีคำตอบ (ด้านขวาของ =)"));
            continue;
        }
        if lines.len() >= HUB_SCRIPT_MAX_LEN {
            probs.push(HubProblem::new(
                n,
                format!("สคริปยาวได้ไม่เกิน {HUB_SCRIPT_MAX_LEN} บรรทัด"),
            ));
            break;
        }
        lines.push(hl);
    }
    (lines, probs)
}

/// `matchScript`: the comment is lowercased and trimmed; the first line with a keyword inside it
/// wins. Returns the line and the keyword (as written in the script).
pub fn match_script<'a>(lines: &'a [HubLine], msg: &str) -> Option<(&'a HubLine, &'a str)> {
    let m = go_lower(msg.trim());
    if m.is_empty() {
        return None;
    }
    for l in lines {
        for k in &l.keywords {
            if m.contains(&go_lower(k)) {
                return Some((l, k.as_str()));
            }
        }
    }
    None
}

/// `isScriptReply`: a comment that is one of the script's own replies (our echo) is never answered.
/// A reply with `{name}` matches any comment that starts with the text before `{name}` and ends
/// with the text after it.
pub fn is_script_reply(lines: &[HubLine], msg: &str) -> bool {
    let m = go_lower(msg.trim());
    for l in lines {
        for rp in &l.replies {
            let r = go_lower(rp.trim());
            if let Some((head, tail)) = r.split_once("{name}") {
                let (head, tail) = (head.trim(), tail.trim());
                if (!head.is_empty() || !tail.is_empty())
                    && m.starts_with(head)
                    && m.ends_with(tail)
                {
                    return true;
                }
                continue;
            }
            if is_echo(&m, &r) {
                return true;
            }
        }
    }
    false
}

/// `fillReply`: puts the commenter's name in place of `{name}`, collapses spaces, adds "@name "
/// in front when `mention` is on and the reply has no `{name}`, and cuts to a TikTok comment.
pub fn fill_reply(reply: &str, name: &str, mention: bool) -> String {
    let name = name.trim();
    let mut out = collapse_spaces(&reply.replace("{name}", name));
    if mention && !name.is_empty() && !reply.contains("{name}") {
        out = format!("@{name} {out}");
    }
    truncate(&out, REPLY_MAX_RUNES)
}

/// `pickReply`: one of the line's replies at random, avoiding the one this live used last.
/// `last` maps a script line number to the reply index used last (Go `map[int]int`, may be nil).
pub fn pick_reply<'a>(
    hl: &'a HubLine,
    last: Option<&mut HashMap<usize, usize>>,
    rng: &mut fastrand::Rng,
) -> &'a str {
    let n = hl.replies.len();
    let mut idx = 0;
    if n > 1 {
        let prev = last.as_ref().and_then(|m| m.get(&hl.line).copied());
        idx = rng.usize(..n);
        if prev == Some(idx) {
            idx = (idx + 1 + rng.usize(..n - 1)) % n;
        }
    }
    if let Some(m) = last {
        m.insert(hl.line, idx);
    }
    &hl.replies[idx]
}

/// One row of `hTestHub`: what the hub would do with a comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestRow {
    pub comment: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyword: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
}

/// The `hTestHub` answer body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestResult {
    pub results: Vec<TestRow>,
    pub problems: Vec<HubProblem>,
    #[serde(rename = "lineCount")]
    pub line_count: usize,
    #[serde(rename = "promoProblems", skip_serializing_if = "Option::is_none")]
    pub promo_problems: Option<Vec<HubProblem>>,
    #[serde(rename = "promoCount", skip_serializing_if = "Option::is_none")]
    pub promo_count: Option<usize>,
}

/// `hTestHub` without HTTP: runs comments (one per line, at most 50) through a script without
/// sending anything. An empty name becomes "ลูกค้า".
pub fn test_script(
    script: &str,
    comments: &str,
    name: &str,
    mention: bool,
    promo_lines: Option<&str>,
    rng: &mut fastrand::Rng,
) -> TestResult {
    let (lines, problems) = parse_reply_script(script);
    let name = match name.trim() {
        "" => "ลูกค้า",
        n => n,
    };
    let mut last = HashMap::new();
    let mut results = Vec::new();
    for cm in comments.split('\n') {
        let cm = cm.trim();
        if cm.is_empty() {
            continue;
        }
        let mut row = TestRow {
            comment: cm.to_string(),
            skipped: None,
            keyword: None,
            line: None,
            reply: None,
        };
        if is_script_reply(&lines, cm) {
            row.skipped = Some("เป็นคำตอบของร้านเอง — ไม่ตอบซ้ำ".to_string());
        } else if let Some((hl, kw)) = match_script(&lines, cm) {
            row.keyword = Some(kw.to_string());
            row.line = Some(hl.line);
            row.reply = Some(fill_reply(
                pick_reply(hl, Some(&mut last), rng),
                name,
                mention,
            ));
        }
        results.push(row);
        if results.len() >= 50 {
            break;
        }
    }
    let (promo_problems, promo_count) = match promo_lines {
        Some(p) => {
            let (pl, pp) = parse_promo_lines(p);
            (Some(pp), Some(pl.len()))
        }
        None => (None, None),
    };
    TestResult {
        line_count: lines.len(),
        results,
        problems,
        promo_problems,
        promo_count,
    }
}
