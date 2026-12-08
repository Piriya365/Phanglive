//! Timed shop announcements ("คอมเมนต์ประกาศโปร", promo.go): while a chosen live is on air, the
//! shared account posts the seller's own promotion lines every N seconds, top to bottom.
//!
//! Announcements speak as the shop. Lines that pose as a customer ("I bought it", "got mine",
//! reviews…) are refused: fake buyer comments mislead viewers and are against TikTok's rules on
//! fake engagement, which can get the account and the channel banned.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::lenient;
use crate::script::{HubProblem, numbered_lines};
use crate::text::{REPLY_MAX_RUNES, collapse_spaces, go_lower, has_visible_rune, rune_count};

/// `promoMaxLines`.
pub const PROMO_MAX_LINES: usize = 100;
/// `promoEveryMinFloor`: never more often than every 30 s per live (estimated).
pub const PROMO_EVERY_MIN_FLOOR: i64 = 30;
/// `promoEveryMaxCeil`: one hour.
pub const PROMO_EVERY_MAX_CEIL: i64 = 3600;
/// `promoDefaultMin`.
pub const PROMO_DEFAULT_MIN: i64 = 120;
/// `promoDefaultMax`: unused by the current behaviour (EveryMax always equals EveryMin); kept for
/// parity with the Go constants.
pub const PROMO_DEFAULT_MAX: i64 = 240;
/// `promoActiveWindow`: the live's page must have reported in this recently to count as on air.
pub const PROMO_ACTIVE_WINDOW: Duration = Duration::from_secs(30);

/// `promoCfg`. `mode`/`order` stay in the stored JSON for older saves but are always
/// "fixed"/"sequence" after [`PromoCfg::normalize`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PromoCfg {
    #[serde(default, deserialize_with = "lenient")]
    pub enabled: bool,
    #[serde(default, deserialize_with = "lenient")]
    pub lines: String,
    /// seconds
    #[serde(rename = "everyMin", default, deserialize_with = "lenient")]
    pub every_min: i64,
    /// seconds
    #[serde(rename = "everyMax", default, deserialize_with = "lenient")]
    pub every_max: i64,
    #[serde(default, deserialize_with = "lenient")]
    pub mode: String,
    #[serde(default, deserialize_with = "lenient")]
    pub order: String,
}

impl PromoCfg {
    /// `promoCfg.normalize`: one way only — every `every_min` seconds, lines top to bottom.
    /// `every_min` outside 30..=3600 becomes 120; `every_max` always equals `every_min`.
    pub fn normalize(&mut self) {
        self.mode = "fixed".to_string();
        self.order = "sequence".to_string();
        if self.every_min < PROMO_EVERY_MIN_FLOOR || self.every_min > PROMO_EVERY_MAX_CEIL {
            self.every_min = PROMO_DEFAULT_MIN;
        }
        self.every_max = self.every_min;
    }
}

/// `promoDelay`: the wait between two announcements in one live — exactly `every_min` seconds.
pub fn promo_delay(c: &PromoCfg) -> Duration {
    Duration::from_secs(u64::try_from(c.every_min).unwrap_or(0))
}

/// `SamplePromoLines`: shop announcements to start from.
pub const SAMPLE_PROMO_LINES: &str = "🔥 โปรพิเศษเฉพาะในไลฟ์นี้ กดตะกร้าสีส้มด้านล่างได้เลยค่ะ
มีโค้ดส่งฟรีในตะกร้านะคะ ใช้ได้ถึงจบไลฟ์ค่ะ
ของมีจำนวนจำกัด สนใจกดตะกร้าสีส้มไว้ก่อนได้เลยค่ะ
สงสัยตัวไหน พิมพ์ถามในแชทได้เลยค่ะ แอดมินตอบให้ค่ะ
ฝากกดติดตามร้านไว้ จะได้ไม่พลาดโปรไลฟ์หน้านะคะ
เก็บเงินปลายทางได้ทุกชิ้นค่ะ กดสั่งในตะกร้าได้เลย";

/// `fakeBuyerPhrases`: what a customer would say about their own purchase or use — not something
/// a shop announces. Matched case-insensitively anywhere in the line.
pub const FAKE_BUYER_PHRASES: &[&str] = &[
    "ซื้อแล้ว",
    "สั่งแล้ว",
    "สั่งไปแล้ว",
    "ซื้อไปแล้ว",
    "ได้รับของแล้ว",
    "ได้ของแล้ว",
    "ของถึงแล้ว",
    "ได้รับแล้ว",
    "ใช้แล้วดี",
    "ใช้แล้วชอบ",
    "ลองแล้ว",
    "ใช้มาแล้ว",
    "ซื้อซ้ำ",
    "กลับมาซื้อ",
    "รีวิว",
    "ป้ายยา",
    "ตำแล้ว",
    "จัดไป 2",
    "cf แล้ว",
    "cfแล้ว",
    "just bought",
    "i bought",
    "i ordered",
    "got mine",
    "received mine",
    "my order",
    "review",
];

/// `looksLikeFakeBuyer`: the first customer phrase found in the line, if any.
pub fn looks_like_fake_buyer(line: &str) -> Option<&'static str> {
    let l = go_lower(line);
    FAKE_BUYER_PHRASES.iter().copied().find(|p| l.contains(p))
}

/// The refusal for a line that poses as a customer (exact Thai text from promo.go).
pub fn fake_buyer_message(phrase: &str) -> String {
    format!(
        "“{phrase}” เป็นคำพูดของลูกค้า — คอมเมนต์ต้องพูดในนามร้าน ระบบไม่โพสต์คอมเมนต์ที่แกล้งเป็นลูกค้า (TikTok ถือเป็นการปั่นยอด และอาจแบนบัญชี)"
    )
}

/// `parsePromoLines`: one announcement per line (spaces collapsed); blank lines and lines starting
/// with # are skipped; too long, customer-sounding, or past 100 lines → a problem.
pub fn parse_promo_lines(text: &str) -> (Vec<String>, Vec<HubProblem>) {
    let mut out = Vec::new();
    let mut probs = Vec::new();
    for (n, raw) in numbered_lines(text) {
        let t = collapse_spaces(&raw);
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if !has_visible_rune(&t) {
            continue;
        }
        if rune_count(&t) > REPLY_MAX_RUNES {
            probs.push(HubProblem::new(
                n,
                format!("ยาวเกิน {REPLY_MAX_RUNES} ตัวอักษร (TikTok ตัดคอมเมนต์ยาว)"),
            ));
            continue;
        }
        if let Some(p) = looks_like_fake_buyer(&t) {
            probs.push(HubProblem::new(n, fake_buyer_message(p)));
            continue;
        }
        if out.len() >= PROMO_MAX_LINES {
            probs.push(HubProblem::new(
                n,
                format!("ใส่ได้ไม่เกิน {PROMO_MAX_LINES} บรรทัด"),
            ));
            break;
        }
        out.push(t);
    }
    (out, probs)
}
