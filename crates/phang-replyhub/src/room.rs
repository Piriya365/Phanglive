//! The part of a live room (`liveRoom` in features.go) the reply hub and the announcements touch,
//! as a plain struct, plus the announcement timer decisions (`promoRooms`, `promoTick`,
//! `promoNow`, `postNextPromo`) and the pacing across every live (`hubTakeTurn`).
//!
//! Time is always passed in (`now`), so callers and tests decide the clock.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::{ApiError, HubCfg};
use crate::promo::{PROMO_ACTIVE_WINDOW, parse_promo_lines, promo_delay};
use crate::text::{REPLY_MAX_RUNES, go_lower, truncate};

/// `outItem`: something the live's helper page sends (a reply, or a pin/unpin).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OutItem {
    pub id: String,
    /// reply, pin, unpin
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(
        rename = "productId",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub product_id: String,
    /// keyword, ai, manual, hub, promo, schedule…
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
}

/// Room state the hub logic needs. The server embeds this in its own room (chat, viewers, GMV,
/// the stop channel… stay there).
#[derive(Debug, Clone, Default)]
pub struct RoomState {
    pub session_id: String,
    /// The channel (account id, or an "x-…" outside channel) this live belongs to.
    pub account_id: String,
    pub outbox: Vec<OutItem>,
    /// Lowercased texts queued lately (last 50), to recognise our own comments in chat.
    pub sent_texts: Vec<String>,
    /// Last time the live's own helper page reported in (`KeeperSeen`).
    pub keeper_seen: Option<Instant>,
    /// Last time the shared reply account's page reported in (`HubSeen`).
    pub hub_seen: Option<Instant>,
    /// Script line → reply index used last (`hubPick`).
    pub hub_pick: HashMap<usize, usize>,
    /// When the next announcement goes out (`promoNext`; `None` = not counting yet).
    pub promo_next: Option<Instant>,
    /// Announcement line used last (`promoLast`).
    pub promo_last: usize,
    /// Announcements posted in this live (`promoCount`).
    pub promo_count: usize,
}

/// `"r" + newID()`: 24 hex digits from 12 random bytes.
fn new_reply_id() -> String {
    let mut s = String::with_capacity(25);
    s.push('r');
    for _ in 0..12 {
        s.push_str(&format!("{:02x}", fastrand::u8(..)));
    }
    s
}

impl RoomState {
    pub fn new(session_id: impl Into<String>, account_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            account_id: account_id.into(),
            ..Self::default()
        }
    }

    /// `enqueueReply` (outbox part): trims and cuts the text to a TikTok comment, queues it with its
    /// source and remembers it as ours. The server must also add the "ร้าน" chat line with status
    /// "queued" (Go does that inside enqueueReply). Returns the queued item.
    pub fn enqueue_reply(&mut self, text: &str, source: &str) -> &OutItem {
        let text = truncate(text.trim(), REPLY_MAX_RUNES);
        self.sent_texts.push(go_lower(&text));
        if self.sent_texts.len() > 50 {
            let cut = self.sent_texts.len() - 50;
            self.sent_texts.drain(..cut);
        }
        self.outbox.push(OutItem {
            id: new_reply_id(),
            kind: "reply".to_string(),
            text,
            product_id: String::new(),
            source: source.to_string(),
        });
        self.outbox.last().expect("just pushed")
    }

    /// `hasPendingPromo`: an announcement is still waiting in the outbox.
    pub fn has_pending_promo(&self) -> bool {
        self.outbox.iter().any(|o| o.source == "promo")
    }

    /// Replies still waiting in the outbox (the "pending" count of the hub view).
    pub fn pending_replies(&self) -> usize {
        self.outbox.iter().filter(|o| o.kind == "reply").count()
    }

    /// `postNextPromo`: queues the next line (top to bottom, then again from the top) and restarts
    /// the timer. Returns `None` (and changes nothing) when there are no lines — Go would panic.
    pub fn post_next_promo(
        &mut self,
        lines: &[String],
        promo: &crate::promo::PromoCfg,
        now: Instant,
    ) -> Option<&OutItem> {
        if lines.is_empty() {
            return None;
        }
        let idx = self.promo_count % lines.len();
        self.promo_last = idx;
        self.promo_count += 1;
        self.promo_next = Some(now + promo_delay(promo));
        Some(self.enqueue_reply(&lines[idx], "promo"))
    }

    /// The per-room part of `promoRooms`: the live counts as on air when the page that posts for it
    /// reported in within the last 30 s — the shared account's page (`hub_seen`), or the live's own
    /// page when the shared account is this channel itself (`own`). A live that is not on air stops
    /// counting (`promo_next` cleared) so the timer starts afresh once it is.
    pub fn promo_on_air(&mut self, own: bool, now: Instant) -> bool {
        let seen = if own { self.keeper_seen } else { self.hub_seen };
        let on = match seen {
            // Go: now.Sub(seen) > window; a `seen` after `now` gives a negative span → on air.
            Some(s) => now.saturating_duration_since(s) <= PROMO_ACTIVE_WINDOW,
            None => false,
        };
        if !on {
            self.promo_next = None;
        }
        on
    }
}

/// `promoNextIn`: seconds until the next announcement (0 when due), or -1 when not counting.
pub fn promo_next_in(promo_next: Option<Instant>, now: Instant) -> i64 {
    match promo_next {
        None => -1,
        Some(t) => i64::try_from(t.saturating_duration_since(now).as_secs()).unwrap_or(i64::MAX),
    }
}

/// What one `promo_tick` did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromoTickReport {
    /// Positions (in the order given) of the rooms whose timer started now.
    pub started: Vec<usize>,
    /// Positions of the rooms that got their next line queued.
    pub posted: Vec<usize>,
}

/// `promoTick` (run every 5 s by the server): in every chosen live that is on air, starts the
/// timer if it is not counting, or queues the next line once its time came — unless the previous
/// announcement is still waiting to go out.
///
/// `rooms` must be the rooms the shared account covers (Go `hubFor(rm.AccountID)` on: hub
/// enabled, hub account set and signed in to TikTok, channel chosen) — see [`HubCfg::covers`].
/// Each live gets the lines and the interval of its own channel. Nothing happens in a live (not even
/// a timer reset) while the hub or the channel's announcements are off or it has no usable lines.
pub fn promo_tick<'a>(
    cfg: &HubCfg,
    rooms: impl IntoIterator<Item = &'a mut RoomState>,
    now: Instant,
) -> PromoTickReport {
    let mut rep = PromoTickReport::default();
    if !cfg.enabled {
        return rep;
    }
    for (i, rm) in rooms.into_iter().enumerate() {
        let promo = cfg.say(&rm.account_id).promo;
        let (lines, _) = parse_promo_lines(&promo.lines);
        if !promo.enabled || lines.is_empty() {
            continue;
        }
        let own = cfg.account_id == rm.account_id;
        if !rm.promo_on_air(own, now) {
            continue;
        }
        match rm.promo_next {
            None => {
                rm.promo_next = Some(now + promo_delay(&promo));
                rep.started.push(i);
            }
            Some(next) if now >= next && !rm.has_pending_promo() => {
                rm.post_next_promo(&lines, &promo, now);
                rep.posted.push(i);
            }
            Some(_) => {}
        }
    }
    rep
}

/// Result of `promo_now`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PromoNowOutcome {
    /// Lives that got a line now.
    pub sent: usize,
    /// Lives skipped because an announcement is still waiting to go out there.
    pub waiting: usize,
    /// Positions (in the order given) of the rooms that got a line.
    #[serde(skip)]
    pub posted: Vec<usize>,
}

/// `promoNow` error: hub switched off (exact Thai text of promo.go).
pub const PROMO_NOW_NOT_ENABLED: &str = "เปิดสวิตช์ “ผู้ช่วย” มุมขวาบนก่อน ผู้ช่วยจึงจะเข้าห้องไลฟ์ได้";
/// `promoNow` error: no usable announcement lines.
pub const PROMO_NOW_NO_SCRIPT: &str = "ยังไม่มีข้อความให้ส่ง เพิ่มข้อความใน “ตั้งค่าช่อง” ก่อน";
/// `hPromoNow` when nothing was sent and nothing was waiting.
pub const PROMO_NOW_NO_LIVE: &str = "ยังไม่มีช่องที่เลือกไว้กำลังไลฟ์ (หรือบัญชีคอมเมนต์ยังเข้าห้องไม่ได้)";

/// `promoNow` (the "ส่งทันที" button): queues the next line right away in every chosen live that is
/// on air, whether or not the timer is switched on. A live that still has an announcement waiting
/// is skipped (counted in `waiting`) so one press never stacks two. Same `rooms` rule as
/// [`promo_tick`]. The error is the Thai message Go returns.
pub fn promo_now<'a>(
    cfg: &HubCfg,
    rooms: impl IntoIterator<Item = &'a mut RoomState>,
    now: Instant,
) -> Result<PromoNowOutcome, &'static str> {
    if !cfg.enabled {
        return Err(PROMO_NOW_NOT_ENABLED);
    }
    let mut out = PromoNowOutcome::default();
    let mut silent = false;
    for (i, rm) in rooms.into_iter().enumerate() {
        let promo = cfg.say(&rm.account_id).promo;
        let (lines, _) = parse_promo_lines(&promo.lines);
        if lines.is_empty() {
            silent = true;
            continue;
        }
        let own = cfg.account_id == rm.account_id;
        if !rm.promo_on_air(own, now) {
            continue;
        }
        if rm.has_pending_promo() {
            out.waiting += 1;
        } else {
            rm.post_next_promo(&lines, &promo, now);
            out.sent += 1;
            out.posted.push(i);
        }
    }
    if silent && out.sent == 0 && out.waiting == 0 {
        return Err(PROMO_NOW_NO_SCRIPT);
    }
    Ok(out)
}

/// `hPromoNow` status mapping: an error → 409 NOT_READY; nothing sent and nothing waiting →
/// 409 NO_LIVE; otherwise the `{"sent","waiting"}` body.
pub fn promo_now_response(
    res: Result<PromoNowOutcome, &'static str>,
) -> Result<PromoNowOutcome, ApiError> {
    match res {
        Err(msg) => Err(ApiError::new(409, "NOT_READY", msg)),
        Ok(o) if o.sent == 0 && o.waiting == 0 => {
            Err(ApiError::new(409, "NO_LIVE", PROMO_NOW_NO_LIVE))
        }
        Ok(o) => Ok(o),
    }
}

/// `hubGapJitterMs`: up to 2 s added at random to every gap.
pub const HUB_GAP_JITTER_MS: u64 = 2000;

/// `hubTakeTurn` pacing: one comment from the shared account at a time, across every live. The Go
/// version is a package-level variable; here the server keeps one `HubPacer` behind a mutex.
#[derive(Debug, Clone, Default)]
pub struct HubPacer {
    next_at: Option<Instant>,
}

impl HubPacer {
    /// The shared account may send one comment now if its gap has passed; if so the next turn is
    /// `gap_seconds` + 0..=2000 ms of jitter away.
    pub fn take_turn(&mut self, gap_seconds: i64, now: Instant, rng: &mut fastrand::Rng) -> bool {
        if let Some(next) = self.next_at
            && now < next
        {
            return false;
        }
        let gap = Duration::from_secs(u64::try_from(gap_seconds).unwrap_or(0))
            + Duration::from_millis(rng.u64(..=HUB_GAP_JITTER_MS));
        self.next_at = Some(now + gap);
        true
    }

    /// When the next turn opens (`None` before the first turn).
    pub fn next_at(&self) -> Option<Instant> {
        self.next_at
    }
}
