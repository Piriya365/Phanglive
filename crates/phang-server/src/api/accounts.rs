//! Accounts, cookie, verify, api-call, system and settings (api.go).

use std::sync::Arc;

use phang_vault::{
    extract_cookie_header, inspect_cookie, normalize_cookie, parse_cookie_header, uid_from_cookie,
};
use rusqlite::params;

use crate::app::{App, Req};
use crate::gojson::{self, Fields, J, from_serde};
use crate::model::{ACCOUNT_COLS, Account, sql_err};
use crate::resp::{self, Resp};
use phang_media::consts::{AUTO_MAX_SECONDS, AUTO_RESTART_MIN_SECONDS, AUTO_STOP_MIN_SECONDS};

const MSG_NOT_FOUND: &str = "ไม่พบบัญชีนี้";

fn account_not_found() -> Resp {
    resp::api_err(404, "ACCOUNT_NOT_FOUND", MSG_NOT_FOUND)
}

impl App {
    /// Go `view(a)`: the account plus live status, next auto restart, playlist name and size.
    pub fn view(&self, a: &Account) -> J {
        let (live, next_restart) = self.live_status(&a.id);
        let mut playlist_name = String::new();
        let mut clip_count: i64 = 0;
        if !a.playlist_id.is_empty() {
            let row = self.conn().query_row(
                "SELECT p.name, (SELECT COUNT(*) FROM playlist_items i WHERE i.playlist_id=p.id) FROM playlists p WHERE p.id=?",
                [&a.playlist_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            );
            if let Ok((n, c)) = row {
                playlist_name = n;
                clip_count = c;
            }
        }
        let mut f = a.json_fields();
        f.push(("live".into(), live.unwrap_or(J::Null)));
        f.push(("nextRestartAt".into(), J::str(next_restart)));
        f.push(("clipCount".into(), J::int(clip_count)));
        f.push(("playlistName".into(), J::str(playlist_name)));
        J::Obj(f)
    }

    pub fn h_system(&self) -> Resp {
        let ff = self.ffmpeg();
        resp::json(
            200,
            &J::map([
                ("version", J::str(phang_core::cli::APP_VERSION)),
                ("dataDir", J::str(&self.data_dir)),
                ("ffmpegFound", J::Bool(!ff.is_empty())),
                ("ffmpeg", J::str(ff)),
                ("ffprobe", J::str(self.ffprobe())),
                ("ffmpegPath", J::str(self.get_setting("ffmpeg_path"))),
                ("liveCount", J::uint(self.media.active_count())),
                ("festive", J::Bool(self.get_setting("festive") != "off")),
            ]),
        )
    }

    pub fn h_put_settings(&self, r: &Req) -> Resp {
        let Ok(v) = r.json() else {
            return resp::invalid_request();
        };
        let mut err = false;
        let mut m: Option<Vec<(String, String)>> = None;
        gojson::set_map_str(&v, &mut m, &mut err);
        if err {
            return resp::invalid_request();
        }
        for (k, val) in m.unwrap_or_default() {
            if k != "ffmpeg_path" && k != "festive" {
                continue;
            }
            let _ = self.set_setting(&k, val.trim());
        }
        self.h_system()
    }

    pub fn h_list_accounts(&self) -> Resp {
        let list: Vec<Account> = {
            let c = self.conn();
            let mut st = match c.prepare(&format!(
                "SELECT {ACCOUNT_COLS} FROM accounts ORDER BY created_at"
            )) {
                Ok(s) => s,
                Err(e) => return resp::api_err(500, "DB", &sql_err(&e)),
            };
            let rows = match st.query_map([], Account::from_row) {
                Ok(r) => r,
                Err(e) => return resp::api_err(500, "DB", &sql_err(&e)),
            };
            rows.filter_map(Result::ok).collect()
        };
        let items: Vec<J> = list.iter().map(|a| self.view(a)).collect();
        resp::json(200, &J::map([("items", J::Arr(items))]))
    }

    pub fn h_get_account(&self, id: &str) -> Resp {
        match self.load_account(id) {
            Some(a) => resp::json(200, &self.view(&a)),
            None => account_not_found(),
        }
    }

    pub fn h_create_account(&self, r: &Req) -> Resp {
        let mut name = String::new();
        if let Ok(v) = r.json() {
            let mut err = false;
            for (_, val) in Fields::of(&v, &["name"], &mut err).items {
                gojson::set_str(val, &mut name, &mut err);
            }
        }
        let id = phang_core::new_id();
        if let Err(e) = self.conn().execute(
            "INSERT INTO accounts(id,name,created_at) VALUES(?,?,?)",
            params![id, name.trim(), phang_core::now_iso()],
        ) {
            return resp::api_err(500, "DB", &sql_err(&e));
        }
        let a = self.load_account(&id).unwrap_or_default();
        self.audit("account.create", &id, "");
        resp::json(201, &self.view(&a))
    }

    pub fn h_update_account(&self, r: &Req) -> Resp {
        let id = r.p(0);
        let Some(mut a) = self.load_account(id) else {
            return account_not_found();
        };
        let Ok(v) = r.json() else {
            return resp::invalid_request();
        };
        let mut err = false;
        let (mut name, mut title, mut rtmp, mut key, mut pl, mut enc, mut tgt) =
            (None, None, None, None, None, None, None);
        let (mut stop, mut restart) = (None, None);
        let (mut clear_stop, mut clear_restart) = (false, false);
        let names = [
            "name",
            "title",
            "rtmpUrl",
            "streamKey",
            "playlistId",
            "encodeMode",
            "targetMode",
            "autoStopSeconds",
            "autoRestartSeconds",
            "clearAutoStop",
            "clearAutoRestart",
        ];
        for (i, val) in Fields::of(&v, &names, &mut err).items {
            match i {
                0 => gojson::set_opt_str(val, &mut name, &mut err),
                1 => gojson::set_opt_str(val, &mut title, &mut err),
                2 => gojson::set_opt_str(val, &mut rtmp, &mut err),
                3 => gojson::set_opt_str(val, &mut key, &mut err),
                4 => gojson::set_opt_str(val, &mut pl, &mut err),
                5 => gojson::set_opt_str(val, &mut enc, &mut err),
                6 => gojson::set_opt_str(val, &mut tgt, &mut err),
                7 => gojson::set_opt_int(val, &mut stop, &mut err),
                8 => gojson::set_opt_int(val, &mut restart, &mut err),
                9 => gojson::set_bool(val, &mut clear_stop, &mut err),
                _ => gojson::set_bool(val, &mut clear_restart, &mut err),
            }
        }
        if err {
            return resp::invalid_request();
        }
        if let Some(n) = name {
            a.name = n.trim().to_string();
        }
        if let Some(t) = title {
            a.title = t.trim().to_string();
        }
        if let Some(u) = rtmp {
            let u = u.trim();
            if !u.is_empty() && !u.starts_with("rtmp://") && !u.starts_with("rtmps://") {
                return resp::api_err(
                    400,
                    "INVALID_RTMP",
                    "Server URL ต้องขึ้นต้นด้วย rtmp:// หรือ rtmps://",
                );
            }
            a.rtmp_url = u.to_string();
        }
        if let Some(k) = key {
            a.stream_key_enc = self.vault.seal(k.trim());
        }
        if let Some(p) = pl {
            a.playlist_id = p;
        }
        if let Some(e) = enc
            && (e == "copy" || e == "encode")
        {
            a.encode_mode = e;
        }
        if let Some(t) = tgt
            && (t == "rtmp" || t == "test")
        {
            a.target_mode = t;
        }
        if clear_stop {
            a.auto_stop_seconds = None;
        } else if let Some(s) = stop {
            if !(AUTO_STOP_MIN_SECONDS..=AUTO_MAX_SECONDS).contains(&s) {
                return resp::api_err(
                    400,
                    "INVALID_LIVE_SETTINGS",
                    "เวลาปิดไลฟ์อัตโนมัติต้องอยู่ระหว่าง 1 นาที ถึง 24 ชม.",
                );
            }
            a.auto_stop_seconds = Some(s);
        }
        if clear_restart {
            a.auto_restart_seconds = None;
        } else if let Some(s) = restart {
            if !(AUTO_RESTART_MIN_SECONDS..=AUTO_MAX_SECONDS).contains(&s) {
                return resp::api_err(
                    400,
                    "INVALID_LIVE_SETTINGS",
                    "เวลาพักก่อนเปิดรอบใหม่ต้องอยู่ระหว่าง 30 วินาที ถึง 24 ชม.",
                );
            }
            a.auto_restart_seconds = Some(s);
        }
        if let Err(e) = self.conn().execute(
            "UPDATE accounts SET name=?,title=?,rtmp_url=?,stream_key_enc=?,playlist_id=?,encode_mode=?,target_mode=?,auto_stop_seconds=?,auto_restart_seconds=? WHERE id=?",
            params![
                a.name,
                a.title,
                a.rtmp_url,
                a.stream_key_enc,
                a.playlist_id,
                a.encode_mode,
                a.target_mode,
                a.auto_stop_seconds,
                a.auto_restart_seconds,
                id
            ],
        ) {
            return resp::api_err(500, "DB", &sql_err(&e));
        }
        let a = self.load_account(id).unwrap_or_default();
        self.audit("account.update", id, "");
        resp::json(200, &self.view(&a))
    }

    pub fn h_delete_account(&self, id: &str) -> Resp {
        let _ = self.media.stop(id);
        self.audit("account.delete", id, "");
        let _ = self.conn().execute("DELETE FROM accounts WHERE id=?", [id]);
        resp::empty(204)
    }

    /// The part of `hSetCookie` before an optional verify. `Ok(true)` = verify next.
    fn set_cookie_sync(&self, r: &Req) -> Result<bool, Resp> {
        let id = r.p(0);
        if self.load_account(id).is_none() {
            return Err(account_not_found());
        }
        let Ok(v) = r.json() else {
            return Err(resp::invalid_request());
        };
        let mut err = false;
        let (mut cookie, mut verify, mut ua, mut handle) =
            (String::new(), false, String::new(), String::new());
        for (i, val) in Fields::of(&v, &["cookie", "verify", "userAgent", "handle"], &mut err).items
        {
            match i {
                0 => gojson::set_str(val, &mut cookie, &mut err),
                1 => gojson::set_bool(val, &mut verify, &mut err),
                2 => gojson::set_str(val, &mut ua, &mut err),
                _ => gojson::set_str(val, &mut handle, &mut err),
            }
        }
        if err {
            return Err(resp::invalid_request());
        }
        let header = extract_cookie_header(&cookie);
        let m = parse_cookie_header(&header);
        if m.is_empty() {
            return Err(resp::api_err(
                400,
                "INVALID_COOKIE",
                "อ่าน cookie ไม่ได้ — วางค่า Cookie หรือคำสั่ง cURL ที่คัดลอกจากเบราว์เซอร์",
            ));
        }
        if m.get("sessionid").is_none_or(|s| s.is_empty()) {
            return Err(resp::api_err(
                400,
                "COOKIE_NOT_LOGGED_IN",
                "cookie นี้ไม่มี sessionid แปลว่ายังไม่ได้เข้าสู่ระบบ TikTok",
            ));
        }
        let norm = normalize_cookie(&m);
        let uid = uid_from_cookie(&m);
        let mut ua = ua.trim().to_string();
        if ua.len() > 400 {
            let mut cut = 400;
            while !ua.is_char_boundary(cut) {
                cut -= 1;
            }
            ua.truncate(cut);
        }
        let res = self.conn().execute(
            "UPDATE accounts SET cookie_enc=?, cookie_status='unknown', uid=?, user_agent=? WHERE id=?",
            params![self.vault.seal(&norm), uid, ua, id],
        );
        let h = handle.trim();
        let h = h.strip_prefix('@').unwrap_or(h);
        if res.is_ok() && !h.is_empty() && h.len() <= 30 {
            let _ = self
                .conn()
                .execute("UPDATE accounts SET handle=? WHERE id=?", params![h, id]);
        }
        if let Err(e) = res {
            return Err(resp::api_err(500, "DB", &sql_err(&e)));
        }
        self.audit("tiktok.cookie.set", id, "");
        if verify {
            return Ok(true);
        }
        let a = self.load_account(id).unwrap_or_default();
        Err(resp::json(
            200,
            &J::map([
                ("account", self.view(&a)),
                ("check", from_serde(&inspect_cookie(&norm))),
            ]),
        ))
    }

    pub async fn h_set_cookie(self: Arc<Self>, r: Req) -> Resp {
        let id = r.p(0).to_string();
        match self.run(move |a| a.set_cookie_sync(&r)).await {
            Ok(true) => self.h_verify(id).await,
            Ok(false) => resp::empty(200),
            Err(resp) => resp,
        }
    }

    pub fn h_clear_cookie(&self, id: &str) -> Resp {
        let _ = self.conn().execute(
            "UPDATE accounts SET cookie_enc='', cookie_status='none', verified_at='' WHERE id=?",
            [id],
        );
        self.audit("tiktok.cookie.clear", id, "");
        match self.load_account(id) {
            Some(a) => resp::json(200, &self.view(&a)),
            None => account_not_found(),
        }
    }

    pub async fn h_verify(self: Arc<Self>, id: String) -> Resp {
        let id2 = id.clone();
        let pre = self
            .run(move |a| {
                let acc = a.load_account(&id2)?;
                let cookie = a.vault.open(&acc.cookie_enc);
                let proxy = a.options(&id2).proxy_url;
                Some((acc, cookie, proxy))
            })
            .await;
        let Some((acc, cookie, proxy)) = pre else {
            return account_not_found();
        };
        if cookie.is_empty() {
            return resp::api_err(400, "NO_COOKIE", "บัญชีนี้ยังไม่ได้เชื่อมต่อ TikTok");
        }
        let check = match self
            .cookie
            .fetch_profile(&cookie, &acc.user_agent, &proxy)
            .await
        {
            Ok(c) => c,
            Err(e) => {
                return resp::api_err(
                    502,
                    "NETWORK",
                    &format!(
                        "ติดต่อ TikTok ไม่ได้: {}",
                        crate::goclient::vault_error_text(&e)
                    ),
                );
            }
        };
        self.run(move |a| {
            let status = check.verdict.as_str();
            let now = phang_core::now_iso();
            match status {
                "ok" => {
                    let p = check.profile.clone().unwrap_or_default();
                    let uid = if p.uid.is_empty() { acc.uid.clone() } else { p.uid };
                    let handle = if p.handle.is_empty() {
                        acc.handle.clone()
                    } else {
                        p.handle
                    };
                    let nick = if p.nickname.is_empty() {
                        acc.nickname.clone()
                    } else {
                        p.nickname
                    };
                    let _ = a.conn().execute(
                        "UPDATE accounts SET cookie_status='ok', verified_at=?, nickname=?, handle=?, uid=? WHERE id=?",
                        params![now, nick, handle, uid, id],
                    );
                }
                "expired" => {
                    let _ = a.conn().execute(
                        "UPDATE accounts SET cookie_status='expired', verified_at=? WHERE id=?",
                        params![now, id],
                    );
                }
                _ => {
                    let _ = a.conn().execute(
                        "UPDATE accounts SET cookie_status='unknown', verified_at=? WHERE id=?",
                        params![now, id],
                    );
                }
            }
            let acc = a.load_account(&id).unwrap_or_default();
            resp::json(
                200,
                &J::map([
                    ("account", a.view(&acc)),
                    ("status", J::str(status)),
                    (
                        "profile",
                        check.profile.as_ref().map_or(J::Null, from_serde),
                    ),
                    ("http", from_serde(&check.http)),
                    ("check", from_serde(&inspect_cookie(&cookie))),
                ]),
            )
        })
        .await
    }

    pub async fn h_api_call(self: Arc<Self>, r: Req) -> Resp {
        let id = r.p(0).to_string();
        let pre = self
            .run(move |a| -> Result<(String, String, String, String), Resp> {
                let acc = a.load_account(&id).ok_or_else(account_not_found)?;
                let v = r.json().map_err(|_| resp::invalid_request())?;
                let mut err = false;
                let mut url = String::new();
                let mut with_cookie: Option<bool> = None;
                for (i, val) in Fields::of(&v, &["url", "withCookie"], &mut err).items {
                    match i {
                        0 => gojson::set_str(val, &mut url, &mut err),
                        _ => gojson::set_opt_bool(val, &mut with_cookie, &mut err),
                    }
                }
                if err {
                    return Err(resp::invalid_request());
                }
                let mut cookie = String::new();
                if with_cookie.unwrap_or(true) {
                    cookie = a.vault.open(&acc.cookie_enc);
                    if cookie.is_empty() {
                        return Err(resp::api_err(400, "NO_COOKIE", "บัญชีนี้ยังไม่ได้เชื่อมต่อ TikTok"));
                    }
                }
                Ok((url, cookie, acc.user_agent, a.options(&id).proxy_url))
            })
            .await;
        let (url, cookie, ua, proxy) = match pre {
            Ok(x) => x,
            Err(r) => return r,
        };
        match self
            .cookie
            .cookie_get(url.trim(), &cookie, &ua, 20000, &proxy)
            .await
        {
            Ok((res, _)) => resp::json(200, &from_serde(&res)),
            Err(e) => resp::api_err(
                400,
                "API_CALL_FAILED",
                &crate::goclient::vault_error_text(&e),
            ),
        }
    }
}
