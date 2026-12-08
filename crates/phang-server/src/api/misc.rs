//! Keyword rules, sessions, products, playlist rules, activity log, diagnostics export.

use rusqlite::params;

use crate::app::{App, Req};
use crate::gojson::{self, Fields, J, marshal_indent};
use crate::model::{
    ACCOUNT_COLS, Account, Product, Rule, list_sessions, load_products, load_rules, parse_rfc3339,
    sql_err,
};
use crate::resp::{self, Resp};
use crate::text::{go_lower, has_visible_rune, is_digits_id, is_echo, rune_count, truncate};

pub const MAX_KEYWORD_LEN: usize = 64;
pub const MAX_RESPONSE_LEN: usize = 500;

/// Decode a body into Go's `rule` struct.
fn decode_rule(v: &J, x: &mut Rule, err: &mut bool) {
    let names = ["id", "keyword", "response", "matchType", "enabled"];
    for (i, val) in Fields::of(v, &names, err).items {
        match i {
            0 => gojson::set_str(val, &mut x.id, err),
            1 => gojson::set_str(val, &mut x.keyword, err),
            2 => gojson::set_str(val, &mut x.response, err),
            3 => gojson::set_str(val, &mut x.match_type, err),
            _ => gojson::set_bool(val, &mut x.enabled, err),
        }
    }
}

fn read_rule(r: &Req) -> Option<Rule> {
    let v = r.json().ok()?;
    let mut x = Rule::default();
    let mut err = false;
    decode_rule(&v, &mut x, &mut err);
    (!err).then_some(x)
}

/// Go `validateRule`.
fn validate_rule(x: &mut Rule) -> String {
    x.keyword = x.keyword.trim().to_string();
    x.response = x.response.trim().to_string();
    if x.match_type.is_empty() {
        x.match_type = "contains".into();
    }
    if !has_visible_rune(&x.keyword) || !has_visible_rune(&x.response) {
        "ต้องใส่ทั้งคำค้นและข้อความตอบ".into()
    } else if rune_count(&x.keyword) > MAX_KEYWORD_LEN {
        format!("คำค้นยาวได้ไม่เกิน {MAX_KEYWORD_LEN} ตัวอักษร")
    } else if rune_count(&x.response) > MAX_RESPONSE_LEN {
        format!("ข้อความตอบยาวได้ไม่เกิน {MAX_RESPONSE_LEN} ตัวอักษร")
    } else if x.match_type != "contains" && x.match_type != "exact" {
        "รูปแบบการจับคำไม่ถูกต้อง".into()
    } else {
        String::new()
    }
}

/// Go `matchRule`.
pub fn match_rule<'a>(rules: &'a [Rule], msg: &str) -> Option<&'a Rule> {
    let m = go_lower(msg.trim());
    if m.is_empty() {
        return None;
    }
    let mut hit = None;
    for x in rules {
        if !x.enabled {
            continue;
        }
        let k = go_lower(x.keyword.trim());
        if k.is_empty() {
            continue;
        }
        let ok = match x.match_type.as_str() {
            "exact" => m == k,
            "contains" => m.contains(&k),
            _ => false,
        };
        if is_echo(&m, &go_lower(x.response.trim())) {
            return None;
        }
        if ok && hit.is_none() {
            hit = Some(x);
        }
    }
    hit
}

/// Go `isRuleResponse`.
pub fn is_rule_response(rules: &[Rule], text: &str) -> bool {
    let t = go_lower(text.trim());
    rules
        .iter()
        .any(|r| is_echo(&t, &go_lower(r.response.trim())))
}

fn rules_json(list: &[Rule]) -> J {
    J::map([("items", J::Arr(list.iter().map(Rule::to_json).collect()))])
}

impl App {
    /// Go `rules(accountID)`.
    pub fn rules(&self, account_id: &str) -> Vec<Rule> {
        load_rules(&self.conn(), "keyword_rules", "account_id", account_id)
    }

    /// Go `playlistRules(pid)`.
    pub fn playlist_rules(&self, pid: &str) -> Vec<Rule> {
        load_rules(&self.conn(), "playlist_keyword_rules", "playlist_id", pid)
    }

    /// Go `rulesForLive`.
    pub fn rules_for_live(&self, account_id: &str, playlist_id: &str) -> Vec<Rule> {
        let mut out = Vec::new();
        if !playlist_id.is_empty() {
            out.extend(self.playlist_rules(playlist_id));
        }
        out.extend(self.rules(account_id));
        out
    }

    pub fn h_list_rules(&self, id: &str) -> Resp {
        resp::json(200, &rules_json(&self.rules(id)))
    }

    fn create_rule(&self, r: &Req, table_sql: &str) -> Resp {
        let Some(mut x) = read_rule(r) else {
            return resp::invalid_request();
        };
        let msg = validate_rule(&mut x);
        if !msg.is_empty() {
            return resp::api_err(400, "INVALID_RULE", &msg);
        }
        x.id = phang_core::new_id();
        x.enabled = true;
        if let Err(e) = self.conn().execute(
            table_sql,
            params![
                x.id,
                r.p(0),
                x.keyword,
                x.response,
                x.match_type,
                phang_core::now_iso()
            ],
        ) {
            return resp::api_err(400, "DB", &sql_err(&e));
        }
        resp::json(201, &x.to_json())
    }

    pub fn h_create_rule(&self, r: &Req) -> Resp {
        self.create_rule(
            r,
            "INSERT INTO keyword_rules(id,account_id,keyword,response,match_type,enabled,created_at) VALUES(?,?,?,?,?,1,?)",
        )
    }

    pub fn h_create_playlist_rule(&self, r: &Req) -> Resp {
        self.create_rule(
            r,
            "INSERT INTO playlist_keyword_rules(id,playlist_id,keyword,response,match_type,enabled,created_at) VALUES(?,?,?,?,?,1,?)",
        )
    }

    pub fn h_update_rule(&self, r: &Req) -> Resp {
        let Some(mut x) = read_rule(r) else {
            return resp::invalid_request();
        };
        let msg = validate_rule(&mut x);
        if !msg.is_empty() {
            return resp::api_err(400, "INVALID_RULE", &msg);
        }
        let en = i64::from(x.enabled);
        let rid = r.p(0);
        {
            let c = self.conn();
            for t in ["keyword_rules", "playlist_keyword_rules"] {
                let _ = c.execute(
                    &format!(
                        "UPDATE {t} SET keyword=?,response=?,match_type=?,enabled=? WHERE id=?"
                    ),
                    params![x.keyword, x.response, x.match_type, en, rid],
                );
            }
        }
        x.id = rid.to_string();
        resp::json(200, &x.to_json())
    }

    pub fn h_delete_rule(&self, rid: &str) -> Resp {
        let c = self.conn();
        let _ = c.execute("DELETE FROM keyword_rules WHERE id=?", [rid]);
        let _ = c.execute("DELETE FROM playlist_keyword_rules WHERE id=?", [rid]);
        resp::empty(204)
    }

    pub fn h_test_rules(&self, r: &Req) -> Resp {
        let mut message = String::new();
        if let Ok(v) = r.json() {
            let mut err = false;
            for (_, val) in Fields::of(&v, &["message"], &mut err).items {
                gojson::set_str(val, &mut message, &mut err);
            }
        }
        let rules = self.rules(r.p(0));
        let m = match_rule(&rules, &message).map_or(J::Null, Rule::to_json);
        resp::json(200, &J::map([("match", m)]))
    }

    pub fn h_list_playlist_rules(&self, pid: &str) -> Resp {
        resp::json(200, &rules_json(&self.playlist_rules(pid)))
    }

    // ---------------------------------------------------------------- sessions

    pub fn h_sessions(&self, r: &Req) -> Resp {
        let acc = r.query("account");
        let list = if acc.is_empty() {
            list_sessions(&self.conn(), "", &[])
        } else {
            list_sessions(&self.conn(), "WHERE account_id=?", &[&acc])
        };
        resp::json(
            200,
            &J::map([("items", J::Arr(list.iter().map(|s| s.to_json()).collect()))]),
        )
    }

    pub fn h_session_summary(&self, r: &Req) -> Resp {
        let days: i64 = if r.query("days") == "30" { 30 } else { 7 };
        let now = chrono::Local::now();
        let since = now
            .checked_sub_days(chrono::Days::new(days as u64))
            .unwrap_or(now)
            .with_timezone(&chrono::Utc);
        let since = phang_core::ids::format_iso(since);
        let list = list_sessions(&self.conn(), "WHERE started_at>=?", &[&since]);
        let (mut total, mut errs, mut clips, mut pins) = (0.0f64, 0i64, 0i64, 0i64);
        let mut per_day: std::collections::HashMap<String, f64> = Default::default();
        for x in &list {
            total += x.seconds;
            clips += x.clips_played;
            pins += x.pins_fired;
            if x.state == "error" {
                errs += 1;
            }
            if let Some(t) = parse_rfc3339(&x.started_at) {
                let d = t
                    .with_timezone(&chrono::Local)
                    .format("%Y-%m-%d")
                    .to_string();
                *per_day.entry(d).or_insert(0.0) += x.seconds;
            }
        }
        let mut series = Vec::new();
        for i in (0..days).rev() {
            let d = now
                .checked_sub_days(chrono::Days::new(i as u64))
                .unwrap_or(now)
                .format("%Y-%m-%d")
                .to_string();
            let secs = per_day.get(&d).copied().unwrap_or(0.0);
            series.push((d, secs));
        }
        series.sort_by(|a, b| a.0.cmp(&b.0));
        let series = J::Arr(
            series
                .into_iter()
                .map(|(d, s)| J::obj([("date", J::str(d)), ("seconds", J::float(s))]))
                .collect(),
        );
        resp::json(
            200,
            &J::map([
                ("days", J::int(days)),
                ("sessions", J::uint(list.len())),
                ("seconds", J::float(total)),
                ("errors", J::int(errs)),
                ("clips", J::int(clips)),
                ("pins", J::int(pins)),
                ("series", series),
            ]),
        )
    }

    /// The `session_logs` rows of a live as Go's `map[string]string` list.
    fn session_logs(&self, sid: &str) -> Vec<J> {
        let c = self.conn();
        let Ok(mut st) = c.prepare(
            "SELECT at,level,stage,message FROM session_logs WHERE session_id=? ORDER BY id",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = st.query_map([sid], |r| {
            Ok(J::map([
                ("at", J::str(r.get::<_, String>(0)?)),
                ("level", J::str(r.get::<_, String>(1)?)),
                ("stage", J::str(r.get::<_, String>(2)?)),
                ("message", J::str(r.get::<_, String>(3)?)),
            ]))
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    pub fn h_session(&self, sid: &str) -> Resp {
        let list = list_sessions(&self.conn(), "WHERE id=?", &[&sid]);
        let Some(first) = list.first() else {
            return resp::api_err(404, "SESSION_NOT_FOUND", "ไม่พบไลฟ์นี้");
        };
        let logs = self.session_logs(sid);
        let mut chat = Vec::new();
        {
            let c = self.conn();
            if let Ok(mut st) = c.prepare(
                "SELECT at,kind,user,text,source,status FROM session_chat WHERE session_id=? ORDER BY id",
            ) && let Ok(rows) = st.query_map([sid], |r| {
                Ok(J::map([
                    ("at", J::str(r.get::<_, String>(0)?)),
                    ("kind", J::str(r.get::<_, String>(1)?)),
                    ("user", J::str(r.get::<_, String>(2)?)),
                    ("text", J::str(r.get::<_, String>(3)?)),
                    ("source", J::str(r.get::<_, String>(4)?)),
                    ("status", J::str(r.get::<_, String>(5)?)),
                ]))
            }) {
                chat = rows.filter_map(Result::ok).collect();
            }
        }
        resp::json(
            200,
            &J::map([
                ("session", first.to_json()),
                ("logs", J::Arr(logs)),
                ("chat", J::Arr(chat)),
            ]),
        )
    }

    // ---------------------------------------------------------------- products

    fn products_json(&self, account_id: &str) -> J {
        J::Arr(
            load_products(&self.conn(), account_id)
                .iter()
                .map(Product::to_json)
                .collect(),
        )
    }

    pub fn h_list_products(&self, id: &str) -> Resp {
        resp::json(200, &J::map([("items", self.products_json(id))]))
    }

    pub fn h_import_products(&self, r: &Req) -> Resp {
        let id = r.p(0);
        let Ok(v) = r.json() else {
            return resp::invalid_request();
        };
        let mut err = false;
        let mut products: Vec<Product> = Vec::new();
        let mut replace = false;
        for (i, val) in Fields::of(&v, &["products", "replace"], &mut err).items {
            if i == 1 {
                gojson::set_bool(val, &mut replace, &mut err);
                continue;
            }
            match val {
                J::Null => products.clear(),
                J::Arr(items) => {
                    products.clear();
                    for it in items {
                        let mut p = Product::default();
                        let names = ["accountId", "productId", "title", "price", "image"];
                        for (j, f) in Fields::of(it, &names, &mut err).items {
                            let slot = match j {
                                0 => &mut p.account_id,
                                1 => &mut p.product_id,
                                2 => &mut p.title,
                                3 => &mut p.price,
                                _ => &mut p.image,
                            };
                            gojson::set_str(f, slot, &mut err);
                        }
                        products.push(p);
                    }
                }
                _ => err = true,
            }
        }
        if err {
            return resp::invalid_request();
        }
        if replace && !products.is_empty() {
            let _ = self
                .conn()
                .execute("DELETE FROM products WHERE account_id=?", [id]);
        }
        let mut n = 0;
        for p in &products {
            if !is_digits_id(&p.product_id) {
                continue;
            }
            let img = if p.image.starts_with("https://") {
                p.image.as_str()
            } else {
                ""
            };
            let res = self.conn().execute(
                "INSERT INTO products(account_id,product_id,title,price,image,imported_at) VALUES(?,?,?,?,?,?)
			ON CONFLICT(account_id,product_id) DO UPDATE SET title=excluded.title, price=excluded.price, image=excluded.image",
                params![
                    id,
                    p.product_id,
                    truncate(p.title.trim(), 200),
                    truncate(&p.price, 40),
                    img,
                    phang_core::now_iso()
                ],
            );
            if res.is_ok() {
                n += 1;
            }
        }
        self.audit("products.import", id, &format!("{n} รายการ"));
        resp::json(
            200,
            &J::map([("imported", J::int(n)), ("items", self.products_json(id))]),
        )
    }

    pub fn h_clear_products(&self, id: &str) -> Resp {
        let _ = self
            .conn()
            .execute("DELETE FROM products WHERE account_id=?", [id]);
        resp::empty(204)
    }

    // ---------------------------------------------------------------- activity log

    fn audit_rows(&self, limit: u32) -> Vec<J> {
        match self.db.recent_audit(limit) {
            Ok(list) => list
                .into_iter()
                .map(|e| {
                    J::map([
                        ("at", J::str(e.at)),
                        ("action", J::str(e.action)),
                        ("detail", J::str(e.detail)),
                    ])
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn h_audit(&self) -> Resp {
        resp::json(200, &J::map([("items", J::Arr(self.audit_rows(300)))]))
    }

    // ---------------------------------------------------------------- diagnostics

    pub fn h_diagnostics(&self) -> Resp {
        let mut zip = crate::zip::ZipWriter::default();
        let ff = self.ffmpeg();
        let ver = if ff.is_empty() {
            String::new()
        } else {
            crate::media::ffmpeg_version(&ff)
        };
        zip.add(
            "system.json",
            marshal_indent(&J::map([
                (
                    "app",
                    J::str(format!("ผังไลฟ์ {}", phang_core::cli::APP_VERSION)),
                ),
                ("at", J::str(phang_core::now_iso())),
                ("ffmpeg", J::str(&ff)),
                ("ffmpegVersion", J::str(ver)),
                ("liveCount", J::uint(self.media.active_count())),
            ]))
            .as_bytes(),
        );
        let list: Vec<Account> = {
            let c = self.conn();
            match c.prepare(&format!("SELECT {ACCOUNT_COLS} FROM accounts")) {
                Ok(mut st) => match st.query_map([], Account::from_row) {
                    Ok(rows) => rows.filter_map(Result::ok).collect(),
                    Err(_) => Vec::new(),
                },
                Err(_) => Vec::new(),
            }
        };
        let mut accts = Vec::new();
        for a in &list {
            let o = self.options(&a.id);
            accts.push(J::map([
                ("id", J::str(&a.id)),
                ("name", J::str(a.display_name())),
                ("hasCookie", J::Bool(a.has_cookie())),
                ("cookieStatus", J::str(&a.cookie_status)),
                ("hasStreamKey", J::Bool(a.has_stream_key())),
                ("targetMode", J::str(&a.target_mode)),
                ("encodeMode", J::str(&a.encode_mode)),
                ("playlistId", J::str(&a.playlist_id)),
                ("autoStop", J::opt_int(a.auto_stop_seconds)),
                ("autoRestart", J::opt_int(a.auto_restart_seconds)),
                ("proxy", J::Bool(!o.proxy_url.is_empty())),
                ("keywordReply", J::Bool(o.keyword_reply)),
                ("aiReply", J::Bool(o.ai_reply)),
                ("overlay", J::Bool(!o.overlay.path.is_empty())),
                ("silenceStop", J::Bool(o.silence_stop)),
            ]));
        }
        zip.add("accounts.json", marshal_indent(&J::Arr(accts)).as_bytes());
        let mut sessions = list_sessions(&self.conn(), "", &[]);
        sessions.truncate(30);
        zip.add(
            "sessions.json",
            marshal_indent(&J::Arr(sessions.iter().map(|s| s.to_json()).collect())).as_bytes(),
        );
        for ss in &sessions {
            zip.add(
                &format!("logs/{}.json", ss.id),
                marshal_indent(&J::Arr(self.session_logs(&ss.id))).as_bytes(),
            );
        }
        if self.db.recent_audit(500).is_ok() {
            zip.add(
                "audit.json",
                marshal_indent(&J::Arr(self.audit_rows(500))).as_bytes(),
            );
        }
        let data = zip.finish();
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let mut out = Resp::new(axum::body::Body::from(data));
        let h = out.headers_mut();
        h.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("application/zip"),
        );
        if let Ok(v) = http::HeaderValue::from_str(&format!(
            "attachment; filename=\"phanglive-diagnostics-{stamp}.zip\""
        )) {
            h.insert(http::header::CONTENT_DISPOSITION, v);
        }
        out
    }
}
