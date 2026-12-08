//! Per-account options and the overlay image (features.go).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::params;

use crate::app::{App, Req};
use crate::gojson::{self, Fields, J};
use crate::media::OverlayOpt;
use crate::model::sql_err;
use crate::resp::{self, Resp};
use crate::servefile;
use crate::text::rune_count;

/// Go `accountOptions`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AccountOptions {
    pub proxy_url: String,
    pub keyword_reply: bool,
    pub ai_reply: bool,
    pub ai_notes: String,
    pub ai_banned: String,
    pub auto_pin: bool,
    pub silence_stop: bool,
    pub overlay: OverlayOpt,
}

const OPT_FIELDS: [&str; 8] = [
    "proxyUrl",
    "keywordReply",
    "aiReply",
    "aiNotes",
    "aiBanned",
    "autoPin",
    "silenceStop",
    "overlay",
];

/// Go `proxyRe` (`\s` and `\d` are ASCII in RE2).
static PROXY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(https?|socks5h?)://[^\t\n\x0C\r /]+(:[0-9]+)?/?$").expect("proxy regex")
});

impl AccountOptions {
    /// Go `defaultOptions`.
    pub fn defaults() -> AccountOptions {
        AccountOptions {
            keyword_reply: true,
            auto_pin: true,
            silence_stop: true,
            overlay: OverlayOpt {
                path: String::new(),
                pos: "tr".into(),
                scale: 20,
                opacity: 100,
            },
            ..AccountOptions::default()
        }
    }

    pub fn to_json(&self) -> J {
        J::obj([
            ("proxyUrl", J::str(&self.proxy_url)),
            ("keywordReply", J::Bool(self.keyword_reply)),
            ("aiReply", J::Bool(self.ai_reply)),
            ("aiNotes", J::str(&self.ai_notes)),
            ("aiBanned", J::str(&self.ai_banned)),
            ("autoPin", J::Bool(self.auto_pin)),
            ("silenceStop", J::Bool(self.silence_stop)),
            ("overlay", overlay_json(&self.overlay)),
        ])
    }

    /// Go `json.Unmarshal` into this value (fields not in `v` keep their value).
    pub fn decode(&mut self, v: &J, err: &mut bool) {
        for (i, val) in Fields::of(v, &OPT_FIELDS, err).items {
            match i {
                0 => gojson::set_str(val, &mut self.proxy_url, err),
                1 => gojson::set_bool(val, &mut self.keyword_reply, err),
                2 => gojson::set_bool(val, &mut self.ai_reply, err),
                3 => gojson::set_str(val, &mut self.ai_notes, err),
                4 => gojson::set_str(val, &mut self.ai_banned, err),
                5 => gojson::set_bool(val, &mut self.auto_pin, err),
                6 => gojson::set_bool(val, &mut self.silence_stop, err),
                _ => decode_overlay(val, &mut self.overlay, err),
            }
        }
    }
}

pub fn overlay_json(o: &OverlayOpt) -> J {
    J::obj([
        ("path", J::str(&o.path)),
        ("pos", J::str(&o.pos)),
        ("scale", J::int(o.scale)),
        ("opacity", J::int(o.opacity)),
    ])
}

fn decode_overlay(v: &J, o: &mut OverlayOpt, err: &mut bool) {
    for (i, val) in Fields::of(v, &["path", "pos", "scale", "opacity"], err).items {
        match i {
            0 => gojson::set_str(val, &mut o.path, err),
            1 => gojson::set_str(val, &mut o.pos, err),
            2 => gojson::set_int(val, &mut o.scale, err),
            _ => gojson::set_int(val, &mut o.opacity, err),
        }
    }
}

/// `copyFile`: open, create, copy (a failed copy leaves the new file behind, like Go).
pub fn copy_file(src: &str, dst: &str) -> std::io::Result<()> {
    let mut i = std::fs::File::open(src)?;
    let mut o = std::fs::File::create(dst)?;
    std::io::copy(&mut i, &mut o)?;
    Ok(())
}

impl App {
    /// Go `options(accountID)`.
    pub fn options(&self, account_id: &str) -> AccountOptions {
        let mut o = AccountOptions::defaults();
        let js: Option<String> = self
            .conn()
            .query_row(
                "SELECT json FROM account_options WHERE account_id=?",
                [account_id],
                |r| r.get(0),
            )
            .ok();
        if let Some(js) = js
            && let Ok(v) = gojson::parse_complete(js.as_bytes())
        {
            let mut err = false;
            o.decode(&v, &mut err);
        }
        o
    }

    /// Go `saveOptions`.
    pub fn save_options(&self, account_id: &str, o: &AccountOptions) -> rusqlite::Result<usize> {
        self.conn().execute(
            "INSERT INTO account_options(account_id,json) VALUES(?,?) ON CONFLICT(account_id) DO UPDATE SET json=excluded.json",
            params![account_id, gojson::marshal(&o.to_json())],
        )
    }

    pub fn h_get_options(&self, id: &str) -> Resp {
        resp::json(200, &self.options(id).to_json())
    }

    pub fn h_put_options(&self, r: &Req) -> Resp {
        let id = r.p(0);
        if self.load_account(id).is_none() {
            return resp::api_err(404, "ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้");
        }
        let o = self.options(id);
        // `var in map[string]json.RawMessage`
        let input: BTreeMap<String, J> = match r.json() {
            Ok(J::Null) => BTreeMap::new(),
            Ok(J::Obj(pairs)) => pairs.into_iter().collect(),
            _ => return resp::invalid_request(),
        };
        // Current options as a map, input keys (except "overlay") on top, re-encoded with sorted
        // keys and decoded into a zero value.
        let mut merged: BTreeMap<String, J> = match o.to_json() {
            J::Obj(p) => p.into_iter().collect(),
            _ => BTreeMap::new(),
        };
        for (k, v) in &input {
            if k != "overlay" {
                merged.insert(k.clone(), v.clone());
            }
        }
        let mut next = AccountOptions::default();
        let mut err = false;
        next.decode(&J::Obj(merged.into_iter().collect()), &mut err);
        if err {
            return resp::invalid_request();
        }
        next.overlay = o.overlay.clone();
        if let Some(ov) = input.get("overlay") {
            let mut x = OverlayOpt::default();
            let mut e = false;
            decode_overlay(ov, &mut x, &mut e);
            if !e {
                if !x.pos.is_empty() {
                    next.overlay.pos = x.pos;
                }
                if (5..=100).contains(&x.scale) {
                    next.overlay.scale = x.scale;
                }
                if (10..=100).contains(&x.opacity) {
                    next.overlay.opacity = x.opacity;
                }
            }
        }
        next.proxy_url = next.proxy_url.trim().to_string();
        if !next.proxy_url.is_empty() && !PROXY_RE.is_match(&next.proxy_url) {
            return resp::api_err(
                400,
                "INVALID_PROXY",
                "Proxy ต้องอยู่ในรูป http://host:port หรือ socks5://host:port (ใส่ user:pass@ ได้)",
            );
        }
        if rune_count(&next.ai_notes) > 4000 || rune_count(&next.ai_banned) > 1000 {
            return resp::api_err(400, "TOO_LONG", "ข้อความยาวเกินไป");
        }
        if let Err(e) = self.save_options(id, &next) {
            return resp::api_err(500, "DB", &sql_err(&e));
        }
        self.audit("account.options", id, "");
        resp::json(200, &next.to_json())
    }

    pub fn h_set_overlay(&self, r: &Req) -> Resp {
        let id = r.p(0);
        let Ok(v) = r.json() else {
            return resp::invalid_request();
        };
        let mut err = false;
        let mut path = String::new();
        for (_, val) in Fields::of(&v, &["path"], &mut err).items {
            gojson::set_str(val, &mut path, &mut err);
        }
        if err {
            return resp::invalid_request();
        }
        let ext = crate::text::go_lower(crate::gopath::ext(&path));
        if !matches!(ext.as_str(), ".png" | ".jpg" | ".jpeg" | ".webp") {
            return resp::api_err(400, "BAD_IMAGE", "รองรับรูป .png .jpg .webp");
        }
        let dir = self.data_path(&["overlays"]);
        let _ = std::fs::create_dir_all(&dir);
        let dst = crate::gopath::join(&[
            &dir,
            &format!("{id}-{}{ext}", chrono::Utc::now().timestamp()),
        ]);
        if copy_file(&path, &dst).is_err() {
            return resp::api_err(400, "COPY_FAILED", "คัดลอกรูปไม่สำเร็จ");
        }
        let mut o = self.options(id);
        if !o.overlay.path.is_empty() {
            let _ = std::fs::remove_file(&o.overlay.path);
        }
        o.overlay.path = dst;
        let _ = self.save_options(id, &o);
        self.audit("overlay.set", id, &crate::gopath::base(&path));
        resp::json(200, &o.to_json())
    }

    pub fn h_clear_overlay(&self, id: &str) -> Resp {
        let mut o = self.options(id);
        if !o.overlay.path.is_empty() {
            let _ = std::fs::remove_file(&o.overlay.path);
        }
        o.overlay.path = String::new();
        let _ = self.save_options(id, &o);
        resp::json(200, &o.to_json())
    }

    pub fn h_overlay_image(&self, r: &Req) -> Resp {
        let o = self.options(r.p(0));
        if o.overlay.path.is_empty() {
            return resp::not_found();
        }
        servefile::serve_file(r, &o.overlay.path, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_pattern() {
        assert!(PROXY_RE.is_match("http://127.0.0.1:8080"));
        assert!(PROXY_RE.is_match("socks5h://user:pass@host:1080/"));
        assert!(!PROXY_RE.is_match("ftp://host"));
        assert!(!PROXY_RE.is_match("http://host/path"));
        assert!(!PROXY_RE.is_match("http://ho st"));
        // Not ASCII white space in Go's \s: allowed in the host part.
        assert!(PROXY_RE.is_match("http://ho\u{a0}st"));
    }
}
