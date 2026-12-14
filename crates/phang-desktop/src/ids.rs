//! Validation, labels, URLs and per-account browser profiles.

use url::Url;
use uuid::Uuid;

/// Fixed namespace for the per-account profile ids (UUIDv5). Never change it: the id is where an
/// account's TikTok login is stored.
const PROFILE_NAMESPACE: Uuid = Uuid::from_u128(0x6f1c_2a9e_4b7d_5c3a_9e21_d4f0_8a6b_17c5);

/// The browser profile for an Electron partition key: `persist:tt-<key>` → UUIDv5("tt-<key>").
/// Keys are account ids, or `monitor` (the monitor panel when there is no shared account).
pub fn profile_id(key: &str) -> [u8; 16] {
    Uuid::new_v5(&PROFILE_NAMESPACE, format!("tt-{key}").as_bytes()).into_bytes()
}

/// main.js `ACCOUNT_ID_RE = /^[a-f0-9]{24}$/`.
pub fn is_account_id(s: &str) -> bool {
    s.len() == 24
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// main.js showReplyHub: `/^[\w-]{1,64}$/`.
pub fn is_session_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// monitor.js `HANDLE_RE = /^[A-Za-z0-9_.]{2,30}$/`.
pub fn is_handle(s: &str) -> bool {
    (2..=30).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

pub const HUB_PREFIX: &str = "hub-";

/// Hub window label for a live: `hub-<n>-<session id>` (session ids are `[\w-]`, which Tauri
/// labels accept). `n` makes each window's label new, so a window being destroyed never blocks
/// its replacement.
pub fn hub_label(session_id: &str, n: u64) -> Option<String> {
    is_session_id(session_id).then(|| format!("{HUB_PREFIX}{n}-{session_id}"))
}

/// JavaScript `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `'https://www.tiktok.com/@' + encodeURIComponent(handle) + '/live'`.
pub fn live_url(handle: &str) -> Option<Url> {
    Url::parse(&format!(
        "https://www.tiktok.com/@{}/live",
        encode_uri_component(handle)
    ))
    .ok()
}

/// The page is still `tiktok.com/@<handle>/live` (any query; case and a trailing `/` ignored).
/// TikTok may take a page whose channel is not live somewhere else, such as another channel's
/// live: then nothing on it belongs to this channel.
pub fn is_channel_live_page(url: &Url, handle: &str) -> bool {
    let want = format!("/@{}/live", handle.trim_start_matches('@'));
    is_tiktok_url(url) && url.path().trim_end_matches('/').eq_ignore_ascii_case(&want)
}

/// monitor.js guard: `/^https:\/\/([a-z0-9-]+\.)*tiktok\.com\//i`.
pub fn is_tiktok_url(url: &Url) -> bool {
    if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty() {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    let sub = if host == "tiktok.com" {
        ""
    } else if let Some(s) = host.strip_suffix(".tiktok.com") {
        s
    } else {
        return false;
    };
    sub.split('.').all(|l| {
        sub.is_empty()
            || (!l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    })
}

/// openExternal: only http/https links leave the app.
pub fn external_url(s: &str) -> Option<Url> {
    let u = Url::parse(s).ok()?;
    matches!(u.scheme(), "http" | "https").then_some(u)
}

/// An account's proxy as a webview proxy: Tauri takes `http://` and `socks5://` only.
pub fn webview_proxy(s: &str) -> Option<Url> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let u = Url::parse(s).ok()?;
    matches!(u.scheme(), "http" | "socks5").then_some(u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_ids_are_stable_and_distinct() {
        let a = profile_id("0123456789abcdef01234567");
        assert_eq!(a, profile_id("0123456789abcdef01234567"));
        assert_ne!(a, profile_id("0123456789abcdef01234568"));
        assert_ne!(a, profile_id("monitor"));
        let u = Uuid::from_bytes(a);
        assert_eq!(u.get_version_num(), 5);
    }

    #[test]
    fn validators() {
        assert!(is_account_id("0123456789abcdef01234567"));
        assert!(!is_account_id("0123456789ABCDEF01234567"));
        assert!(!is_account_id("0123456789abcdef0123456"));
        assert!(is_session_id("s_1-a"));
        assert!(!is_session_id(""));
        assert!(!is_session_id("a/b"));
        assert!(!is_session_id(&"a".repeat(65)));
        assert!(is_handle("shop.th_1"));
        assert!(!is_handle("a"));
        assert!(!is_handle("@shop"));
        assert!(!is_handle("ร้าน"));
    }

    #[test]
    fn labels() {
        assert_eq!(hub_label("abc-1", 7).as_deref(), Some("hub-7-abc-1"));
        assert_eq!(hub_label("a b", 1), None);
    }

    #[test]
    fn urls() {
        assert_eq!(
            live_url("shop.th").unwrap().as_str(),
            "https://www.tiktok.com/@shop.th/live"
        );
        assert_eq!(
            live_url("a b").unwrap().as_str(),
            "https://www.tiktok.com/@a%20b/live"
        );
        assert_eq!(encode_uri_component("ก@/?"), "%E0%B8%81%40%2F%3F");
        let t = |s: &str| is_tiktok_url(&Url::parse(s).unwrap());
        assert!(t("https://www.tiktok.com/@x/live"));
        assert!(t("https://tiktok.com/"));
        assert!(t("https://m.WWW.tiktok.com/x"));
        assert!(!t("http://www.tiktok.com/"));
        assert!(!t("https://www.tiktok.com.evil.com/"));
        assert!(!t("https://eviltiktok.com/"));
        assert!(!t("https://www.tiktok.com:444/"));
        assert!(external_url("https://a.b/c").is_some());
        assert!(external_url("http://a.b/").is_some());
        assert!(external_url("file:///etc/passwd").is_none());
        assert!(external_url("javascript:alert(1)").is_none());
        assert!(webview_proxy("socks5://u:p@1.2.3.4:1080").is_some());
        assert!(webview_proxy("http://1.2.3.4:8080").is_some());
        assert!(webview_proxy("https://1.2.3.4:8080").is_none());
        assert!(webview_proxy("  ").is_none());
    }

    #[test]
    fn channel_live_page() {
        let ok = |u: &str, h: &str| is_channel_live_page(&Url::parse(u).unwrap(), h);
        assert!(ok("https://www.tiktok.com/@shop.th/live", "shop.th"));
        assert!(ok(
            "https://www.tiktok.com/@Shop.TH/live/?enter_from=x",
            "@shop.th"
        ));
        assert!(!ok("https://www.tiktok.com/@other/live", "shop.th"));
        assert!(!ok("https://www.tiktok.com/@shop.th", "shop.th"));
        assert!(!ok("https://www.tiktok.com/live", "shop.th"));
        assert!(!ok("https://www.tiktok.com/@shop.th/live/extra", "shop.th"));
        assert!(!ok("https://www.tiktok.com/@shop.thx/live", "shop.th"));
        assert!(!ok("https://evil.com/@shop.th/live", "shop.th"));
        assert!(!ok("http://www.tiktok.com/@shop.th/live", "shop.th"));
    }
}
