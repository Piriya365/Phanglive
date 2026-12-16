//! ผังไลฟ์ M6 — the shared reply account ("ตอบคอมเมนต์รวม") and timed shop announcements
//! ("คอมเมนต์ประกาศโปร"), pure logic ported from `backend/replyhub.go` and `backend/promo.go`.
//!
//! One TikTok account signed in to the app answers viewer comments, and posts the shop's own
//! announcements, in the seller's own lives only — lives started from this app or channels the
//! seller confirmed are theirs. Announcements speak as the shop; lines that pose as a customer
//! are refused.
//!
//! No HTTP, storage, timers or browser here: the server crate wires those (see README.md).

pub mod config;
pub mod promo;
pub mod room;
pub mod script;
pub mod text;

pub use config::{
    AddChannelInput, AddChannelPlan, ApiError, EXT_PREFIX, HUB_EXTRA_MAX, HUB_GAP_DEFAULT,
    HUB_GAP_MAX, HUB_GAP_MIN, HubCfg, HubExtra, HubPatch, PromoPatch, Say, apply_patch,
    invalid_request, is_ext_id, plan_add_channel,
};
pub use promo::{
    FAKE_BUYER_PHRASES, PROMO_ACTIVE_WINDOW, PROMO_DEFAULT_MAX, PROMO_DEFAULT_MIN,
    PROMO_EVERY_MAX_CEIL, PROMO_EVERY_MIN_FLOOR, PROMO_MAX_LINES, PromoCfg, SAMPLE_PROMO_LINES,
    fake_buyer_message, looks_like_fake_buyer, parse_promo_lines, promo_delay,
};
pub use room::{
    HUB_GAP_JITTER_MS, HubPacer, OutItem, PROMO_NOW_NO_LIVE, PROMO_NOW_NO_SCRIPT,
    PROMO_NOW_NOT_ENABLED, PromoNowOutcome, PromoTickReport, RoomState, promo_next_in, promo_now,
    promo_now_response, promo_tick,
};
pub use script::{
    HUB_SCRIPT_BYTES, HUB_SCRIPT_MAX_LEN, HubLine, HubProblem, SAMPLE_REPLY_SCRIPT, TestResult,
    TestRow, fill_reply, is_script_reply, match_script, parse_reply_script, pick_reply,
    test_script,
};
pub use text::{MAX_KEYWORD_LEN, REPLY_MAX_RUNES, has_visible_rune, is_echo, truncate};
