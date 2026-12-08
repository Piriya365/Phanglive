//! ผังไลฟ์ M2: port of `backend/cookie.go`.
//!
//! * [`vault`]: local encryption of secrets (cookie, stream key, settings tokens). Byte-compatible
//!   with the Go vault in both directions.
//! * [`cookie`]: reading a Cookie header out of what the person pasted, and what it says.
//! * [`profile`]: deciding whether a TikTok answer means "logged in", "expired" or "unknown".
//! * [`http`]: `cookieGET`, a GET that carries the seller's cookie to `https://*.tiktok.com` only.
//! * [`gohttp`]: the HTTP client underneath, with Go's transport habits (proxies, error texts).
//!
//! Behaviour differences from Go are listed in this crate's `README.md`.

pub mod cookie;
mod gocompat;
pub mod gohttp;
pub mod http;
pub mod profile;
pub mod vault;

pub use cookie::{
    CookieCheck, extract_cookie_header, inspect_cookie, normalize_cookie, parse_cookie_header,
    uid_from_cookie,
};
pub use http::{
    ACCOUNT_INFO_URL, ApiResult, BROWSER_UA, CookieClient, CookieGetError, PROFILE_URL,
    ProfileCheck, allowed_host,
};
pub use profile::{ProfileInfo, Verdict, judge_profile, profile_from_account_info};
pub use vault::{KEY_FILE, Vault, VaultError};
