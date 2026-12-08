//! Telegram alerts and the AI connection (features.go): the handlers that talk to the network.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;

use crate::app::{App, Req};
use crate::goclient;
use crate::gojson::{self, Fields, J};
use crate::resp::{self, Resp};
use crate::text::truncate;

pub const TELEGRAM_EVENTS: [&str; 6] = [
    "started",
    "stopped",
    "auto_stopped",
    "silence_stopped",
    "errored",
    "restart_failed",
];

const AI_MAX_PER_ROUND: usize = 3;
const AI_TIMEOUT: Duration = Duration::from_secs(15);
const AI_MAX_TOKENS: i64 = 400;
pub const REPLY_MAX_RUNES: usize = 150;

static FENCE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)^```[a-zA-Z]*[\t\n\x0C\r ]*(.*?)[\t\n\x0C\r ]*```$").expect("fence regex")
});

/// Go `telegramCfg` (+ the token).
#[derive(Debug, Clone)]
pub struct TelegramCfg {
    pub configured: bool,
    pub bot_name: String,
    pub chat_id: String,
    pub chat_title: String,
    pub events: Vec<(String, bool)>,
    pub token: String,
}

impl TelegramCfg {
    fn to_json(&self) -> J {
        J::obj([
            ("configured", J::Bool(self.configured)),
            ("botName", J::str(&self.bot_name)),
            ("chatId", J::str(&self.chat_id)),
            ("chatTitle", J::str(&self.chat_title)),
            (
                "events",
                J::map(self.events.iter().map(|(k, v)| (k.clone(), J::Bool(*v)))),
            ),
        ])
    }

    fn event_on(&self, e: &str) -> bool {
        self.events.iter().any(|(k, v)| k == e && *v)
    }
}

/// Go `url.Values.Encode` (keys sorted, `QueryEscape`).
fn form_encode(pairs: &[(&str, &str)]) -> String {
    let mut v: Vec<&(&str, &str)> = pairs.iter().collect();
    v.sort_by(|a, b| a.0.cmp(b.0));
    v.iter()
        .map(|(k, val)| format!("{}={}", query_escape(k), query_escape(val)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Go `url.QueryEscape`.
pub fn query_escape(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Go `tgCall`: the decoded answer, or the error text.
async fn tg_call(
    token: &str,
    method: &str,
    params: &[(&str, &str)],
) -> Result<serde_json::Value, (Option<serde_json::Value>, String)> {
    let url = format!("https://api.telegram.org/bot{token}/{method}");
    let res = goclient::request(
        "POST",
        &url,
        &[("Content-Type", "application/x-www-form-urlencoded")],
        form_encode(params).into_bytes(),
        Duration::from_secs(15),
        gojson::BODY_LIMIT,
    )
    .await
    .map_err(|_| (None, "ติดต่อ Telegram ไม่ได้".to_string()))?;
    let out: serde_json::Value = serde_json::Deserializer::from_slice(&res.body)
        .into_iter::<serde_json::Value>()
        .next()
        .and_then(Result::ok)
        .filter(serde_json::Value::is_object)
        .unwrap_or(serde_json::Value::Null);
    if out.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(out);
    }
    let mut d = out
        .get("description")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    if d.is_empty() {
        d = format!("HTTP {}", res.status);
    }
    Err((Some(out), d))
}

/// Go `str(m, k)` / `dig`.
fn dig(m: &serde_json::Value, k: &str) -> String {
    match m.get(k) {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Number(n)) => {
            let f = n.as_f64().unwrap_or(0.0);
            format!("{f:.0}")
        }
        _ => String::new(),
    }
}

/// One AI reply (Go `aiReply`).
#[derive(Debug, Clone, Default)]
pub struct AiReply {
    pub id: String,
    pub topic: String,
    pub reply: String,
}

/// A chat line given to the AI (`chatMsg` id/user/text).
#[derive(Debug, Clone, Default)]
pub struct AiInput {
    pub id: String,
    pub user: String,
    pub text: String,
}

impl App {
    /// Go `telegram()`.
    pub fn telegram(&self) -> TelegramCfg {
        let mut events: Vec<(String, bool)> = TELEGRAM_EVENTS
            .iter()
            .map(|e| (e.to_string(), true))
            .collect();
        let stored = self.get_setting("telegram_events");
        if let Ok(v) = gojson::parse_complete(stored.as_bytes()) {
            let mut m = Some(events.clone());
            let mut err = false;
            gojson::set_map_bool(&v, &mut m, &mut err);
            // A null document leaves the map as it was.
            if let Some(m) = m {
                events = m;
            }
        }
        let chat_id = self.get_setting("telegram_chat_id");
        let token = self.vault.open(&self.get_setting("telegram_token"));
        TelegramCfg {
            configured: !token.is_empty() && !chat_id.is_empty(),
            bot_name: self.get_setting("telegram_bot"),
            chat_id,
            chat_title: self.get_setting("telegram_chat_title"),
            events,
            token,
        }
    }

    pub fn h_get_telegram(&self) -> Resp {
        resp::json(200, &self.telegram().to_json())
    }

    pub async fn h_put_telegram(self: Arc<Self>, r: Req) -> Resp {
        struct In {
            token: Option<String>,
            chat_id: Option<String>,
            chat_title: Option<String>,
            events: Option<Vec<(String, bool)>>,
            unlink: bool,
        }
        let Ok(v) = r.json() else {
            return resp::invalid_request();
        };
        let mut err = false;
        let mut i = In {
            token: None,
            chat_id: None,
            chat_title: None,
            events: None,
            unlink: false,
        };
        let names = ["token", "chatId", "chatTitle", "events", "unlink"];
        for (k, val) in Fields::of(&v, &names, &mut err).items {
            match k {
                0 => gojson::set_opt_str(val, &mut i.token, &mut err),
                1 => gojson::set_opt_str(val, &mut i.chat_id, &mut err),
                2 => gojson::set_opt_str(val, &mut i.chat_title, &mut err),
                3 => gojson::set_map_bool(val, &mut i.events, &mut err),
                _ => gojson::set_bool(val, &mut i.unlink, &mut err),
            }
        }
        if err {
            return resp::invalid_request();
        }
        if i.unlink {
            return self
                .run(|a| {
                    for k in [
                        "telegram_token",
                        "telegram_bot",
                        "telegram_chat_id",
                        "telegram_chat_title",
                    ] {
                        let _ = a.set_setting(k, "");
                    }
                    a.audit("telegram.unlink", "", "");
                    a.h_get_telegram()
                })
                .await;
        }
        let mut bot: Option<(String, String)> = None;
        if let Some(t) = &i.token {
            let t = t.trim().to_string();
            match tg_call(&t, "getMe", &[]).await {
                Ok(res) => {
                    let name = res
                        .get("result")
                        .filter(|u| u.is_object())
                        .and_then(|u| u.get("username"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    bot = Some((t, name));
                }
                Err((_, e)) => {
                    return resp::api_err(
                        400,
                        "TELEGRAM_BAD_TOKEN",
                        &format!("Bot token ใช้ไม่ได้: {e}"),
                    );
                }
            }
        }
        self.run(move |a| {
            if let Some((t, name)) = bot {
                let _ = a.set_setting("telegram_token", &a.vault.seal(&t));
                let _ = a.set_setting("telegram_bot", &name);
            }
            if let Some(c) = &i.chat_id {
                let _ = a.set_setting("telegram_chat_id", c.trim());
            }
            if let Some(c) = &i.chat_title {
                let _ = a.set_setting("telegram_chat_title", c.trim());
            }
            if let Some(ev) = i.events {
                let j = J::map(ev.into_iter().map(|(k, v)| (k, J::Bool(v))));
                let _ = a.set_setting("telegram_events", &gojson::marshal(&j));
            }
            a.audit("telegram.update", "", "");
            a.h_get_telegram()
        })
        .await
    }

    pub async fn h_discover_telegram(self: Arc<Self>) -> Resp {
        let token = self.run(|a| a.telegram().token).await;
        if token.is_empty() {
            return resp::api_err(400, "TELEGRAM_NOT_LINKED", "ใส่ Bot token ก่อน");
        }
        let res = match tg_call(&token, "getUpdates", &[("limit", "100")]).await {
            Ok(r) => r,
            Err((_, e)) => return resp::api_err(400, "TELEGRAM_FAILED", &e),
        };
        let mut seen = std::collections::HashSet::new();
        let mut chats = Vec::new();
        if let Some(list) = res.get("result").and_then(serde_json::Value::as_array) {
            for u in list {
                for key in [
                    "message",
                    "channel_post",
                    "my_chat_member",
                    "edited_message",
                ] {
                    let Some(c) = u
                        .get(key)
                        .and_then(|m| m.get("chat"))
                        .filter(|c| c.is_object())
                    else {
                        continue;
                    };
                    let id = dig(c, "id");
                    if id.is_empty() || !seen.insert(id.clone()) {
                        continue;
                    }
                    let mut title = dig(c, "title");
                    if title.is_empty() {
                        title = format!("{} {}", dig(c, "first_name"), dig(c, "last_name"))
                            .trim()
                            .to_string();
                    }
                    chats.push(J::map([
                        ("id", J::str(id)),
                        ("title", J::str(title)),
                        ("type", J::str(dig(c, "type"))),
                    ]));
                }
            }
        }
        resp::json(200, &J::map([("chats", J::Arr(chats))]))
    }

    pub async fn h_test_telegram(self: Arc<Self>) -> Resp {
        let c = self.run(|a| a.telegram()).await;
        if !c.configured {
            return resp::api_err(
                400,
                "TELEGRAM_NOT_LINKED",
                "ยังไม่ได้เชื่อม Telegram ครบ (Bot token + แชท)",
            );
        }
        let params = [
            ("chat_id", c.chat_id.as_str()),
            ("text", "✅ ผังไลฟ์: ทดสอบการแจ้งเตือนสำเร็จ"),
        ];
        if let Err((_, e)) = tg_call(&c.token, "sendMessage", &params).await {
            return resp::api_err(400, "TELEGRAM_TEST_FAILED", &format!("ส่งไม่สำเร็จ: {e}"));
        }
        resp::json(200, &J::map([("ok", J::Bool(true))]))
    }

    /// Go `notify`: a Telegram alert in the background when that event is on.
    pub fn notify(&self, event: &str, account_name: &str, text: &str) {
        let c = self.telegram();
        if !c.configured || !c.event_on(event) {
            return;
        }
        let icon = match event {
            "started" => "🔴",
            "stopped" => "⏹",
            "auto_stopped" => "⏱",
            "silence_stopped" => "🔇",
            "errored" | "restart_failed" => "⚠️",
            _ => "",
        };
        let msg = format!(
            "{icon} {account_name} · {}\n{text}",
            chrono::Local::now().format("%H:%M")
        );
        self.rt.spawn(async move {
            let _ = tg_call(
                &c.token,
                "sendMessage",
                &[("chat_id", &c.chat_id), ("text", &msg)],
            )
            .await;
        });
    }

    // ---------------------------------------------------------------- AI

    /// Go `aiConfig()`: base URL, model, whether a key is set; and the key.
    pub fn ai_config(&self) -> ((String, String, bool), String) {
        let mut base = self.get_setting("ai_base_url");
        if base.is_empty() {
            base = "https://api.openai.com/v1".into();
        }
        let mut model = self.get_setting("ai_model");
        if model.is_empty() {
            model = "gpt-4.1-mini".into();
        }
        let key = self.vault.open(&self.get_setting("ai_key"));
        ((base, model, !key.is_empty()), key)
    }

    pub fn h_get_ai(&self) -> Resp {
        let ((base, model, has), _) = self.ai_config();
        resp::json(
            200,
            &J::obj([
                ("baseUrl", J::str(base)),
                ("model", J::str(model)),
                ("hasKey", J::Bool(has)),
            ]),
        )
    }

    pub fn h_put_ai(&self, r: &Req) -> Resp {
        let Ok(v) = r.json() else {
            return resp::invalid_request();
        };
        let mut err = false;
        let (mut base, mut model, mut key) = (None, None, None);
        for (i, val) in Fields::of(&v, &["baseUrl", "model", "key"], &mut err).items {
            match i {
                0 => gojson::set_opt_str(val, &mut base, &mut err),
                1 => gojson::set_opt_str(val, &mut model, &mut err),
                _ => gojson::set_opt_str(val, &mut key, &mut err),
            }
        }
        if err {
            return resp::invalid_request();
        }
        if let Some(u) = base {
            let u = u.trim().trim_end_matches('/').to_string();
            if !u.is_empty()
                && !u.starts_with("https://")
                && !u.starts_with("http://127.0.0.1")
                && !u.starts_with("http://localhost")
            {
                return resp::api_err(400, "INVALID_URL", "ที่อยู่ AI ต้องขึ้นต้นด้วย https://");
            }
            let _ = self.set_setting("ai_base_url", &u);
        }
        if let Some(m) = model {
            let _ = self.set_setting("ai_model", m.trim());
        }
        if let Some(k) = key {
            let _ = self.set_setting("ai_key", &self.vault.seal(k.trim()));
        }
        self.audit("ai.update", "", "");
        self.h_get_ai()
    }

    /// The database half of `askAI`: (url, key, request body) or the error text.
    pub fn ai_request(
        &self,
        account_id: &str,
        msgs: &[AiInput],
        pinned: &str,
        recent: &[String],
    ) -> Result<(String, String, Vec<u8>), String> {
        let ((base, model, _), key) = self.ai_config();
        if key.is_empty() {
            return Err("ยังไม่ได้ใส่ API key ของ AI".into());
        }
        let o = self.options(account_id);
        let mut prod = String::new();
        for p in crate::model::load_products(&self.conn(), account_id) {
            prod.push_str(&format!("- {} · {} · {}\n", p.product_id, p.title, p.price));
        }
        let shop = self
            .load_account(account_id)
            .map(|a| a.display_name())
            .unwrap_or_default();
        let sys = format!(
            "คุณคือแอดมินร้าน \"{shop}\" ที่ช่วยตอบแชทลูกค้าในไลฟ์ TikTok เป็นภาษาไทย สุภาพ กระชับ ไม่เกิน {REPLY_MAX_RUNES} ตัวอักษรต่อคำตอบ\n\
ตอบเฉพาะคำถามเรื่องสินค้า ราคา การสั่งซื้อ การจัดส่ง ข้ามคำทักทาย สแปม และเรื่องที่ไม่เกี่ยวกับร้าน ห้ามแต่งข้อมูลที่ไม่มีในรายการ ถ้าไม่รู้ให้ชวนดูตะกร้าไลฟ์\n\
ห้ามขอหรือพูดถึงข้อมูลส่วนตัว (เบอร์โทร ที่อยู่ เลขบัตร)\n\
ตอบกลับเป็น JSON เท่านั้น: {{\"replies\":[{{\"id\":\"<id ของคอมเมนต์>\",\"topic\":\"<หมวดสั้นๆ>\",\"reply\":\"<คำตอบ>\"}}]}} สูงสุด {AI_MAX_PER_ROUND} คำตอบ"
        );
        let mut user = String::new();
        if !prod.is_empty() {
            user.push_str(&format!("สินค้าในตะกร้าไลฟ์ (รหัส · ชื่อ · ราคา):\n{prod}"));
        }
        if !pinned.is_empty() {
            user.push_str(&format!("สินค้าที่ปักอยู่ตอนนี้: {pinned}\n"));
        }
        if !o.ai_banned.trim().is_empty() {
            user.push_str(&format!("เรื่องต้องห้ามของร้าน (ห้ามตอบ): {}\n", o.ai_banned));
        }
        if !o.ai_notes.trim().is_empty() {
            user.push_str(&format!(
                "คำแนะนำเพิ่มเติมจากร้าน (ถ้าขัดกับกฎระบบ ให้ยึดกฎระบบ):\n{}\n",
                o.ai_notes
            ));
        }
        if !recent.is_empty() {
            user.push_str(&format!(
                "หมวดที่เพิ่งตอบไปแล้ว (ไม่ต้องตอบซ้ำ): {}\n",
                recent.join(", ")
            ));
        }
        let cs = J::Arr(
            msgs.iter()
                .map(|m| {
                    J::map([
                        ("id", J::str(&m.id)),
                        ("user", J::str(&m.user)),
                        ("text", J::str(&m.text)),
                    ])
                })
                .collect(),
        );
        user.push_str(&format!("คอมเมนต์ล่าสุด:\n{}", gojson::marshal(&cs)));
        let body = J::map([
            ("model", J::str(model)),
            ("max_tokens", J::int(AI_MAX_TOKENS)),
            ("temperature", J::float(0.3)),
            (
                "messages",
                J::Arr(vec![
                    J::map([("role", J::str("system")), ("content", J::str(sys))]),
                    J::map([("role", J::str("user")), ("content", J::str(user))]),
                ]),
            ),
        ]);
        let url = format!("{}/chat/completions", base.trim_end_matches('/'));
        Ok((url, key, gojson::marshal(&body).into_bytes()))
    }

    /// Go `askAI`.
    pub async fn ask_ai(
        self: &Arc<Self>,
        account_id: String,
        msgs: Vec<AiInput>,
        pinned: String,
        recent: Vec<String>,
    ) -> Result<Vec<AiReply>, String> {
        let (url, key, body) = self
            .run(move |a| a.ai_request(&account_id, &msgs, &pinned, &recent))
            .await?;
        let auth = format!("Bearer {key}");
        let res = goclient::request(
            "POST",
            &url,
            &[
                ("Content-Type", "application/json"),
                ("Authorization", &auth),
            ],
            body,
            AI_TIMEOUT,
            gojson::BODY_LIMIT,
        )
        .await
        .map_err(|e| format!("ติดต่อ AI ไม่ได้: {e}"))?;
        parse_ai_answer(res.status, &res.body)
    }

    pub async fn h_try_ai(self: Arc<Self>, r: Req) -> Resp {
        let (mut account_id, mut question) = (String::new(), String::new());
        let ok = match r.json() {
            Ok(v) => {
                let mut err = false;
                for (i, val) in Fields::of(&v, &["accountId", "question"], &mut err).items {
                    match i {
                        0 => gojson::set_str(val, &mut account_id, &mut err),
                        _ => gojson::set_str(val, &mut question, &mut err),
                    }
                }
                !err
            }
            Err(_) => false,
        };
        if !ok || question.trim().is_empty() {
            return resp::api_err(400, "INVALID_REQUEST", "พิมพ์คำถามก่อน");
        }
        let msgs = vec![AiInput {
            id: "t1".into(),
            user: "ลูกค้า".into(),
            text: question.trim().to_string(),
        }];
        match self
            .ask_ai(account_id, msgs, String::new(), Vec::new())
            .await
        {
            Ok(out) => resp::json(
                200,
                &J::map([(
                    "replies",
                    J::Arr(
                        out.iter()
                            .map(|r| {
                                J::obj([
                                    ("id", J::str(&r.id)),
                                    ("topic", J::str(&r.topic)),
                                    ("reply", J::str(&r.reply)),
                                ])
                            })
                            .collect(),
                    ),
                )]),
            ),
            Err(e) => resp::api_err(400, "AI_FAILED", &e),
        }
    }
}

/// The answer half of `askAI`.
pub fn parse_ai_answer(status: u16, raw: &[u8]) -> Result<Vec<AiReply>, String> {
    if status >= 400 {
        let mut msg = String::new();
        if let Ok(v) = gojson::parse_complete(raw) {
            let mut err = false;
            for (_, e) in Fields::of(&v, &["error"], &mut err).items {
                for (_, m) in Fields::of(e, &["message"], &mut err).items {
                    gojson::set_str(m, &mut msg, &mut err);
                }
            }
        }
        return Err(format!("AI ตอบ HTTP {status} {}", truncate(&msg, 120)));
    }
    let bad = || "อ่านคำตอบของ AI ไม่ได้".to_string();
    let v = gojson::parse_complete(raw).map_err(|_| bad())?;
    let mut err = false;
    let mut contents: Vec<String> = Vec::new();
    for (_, ch) in Fields::of(&v, &["choices"], &mut err).items {
        match ch {
            J::Null => contents.clear(),
            J::Arr(items) => {
                contents.clear();
                for it in items {
                    let mut content = String::new();
                    for (_, m) in Fields::of(it, &["message"], &mut err).items {
                        for (_, c) in Fields::of(m, &["content"], &mut err).items {
                            gojson::set_str(c, &mut content, &mut err);
                        }
                    }
                    contents.push(content);
                }
            }
            _ => err = true,
        }
    }
    if err || contents.is_empty() {
        return Err(bad());
    }
    let mut content = contents[0].trim().to_string();
    if let Some(c) = FENCE_RE.captures(&content) {
        content = c.get(1).map_or("", |m| m.as_str()).to_string();
    }
    if let Some(i) = content.find('{')
        && i > 0
    {
        content = content[i..].to_string();
    }
    let not_usable = || "AI ไม่ได้ตอบเป็นรูปแบบที่ใช้ได้".to_string();
    let v = gojson::parse_complete(content.as_bytes()).map_err(|_| not_usable())?;
    let mut err = false;
    let mut replies: Vec<AiReply> = Vec::new();
    for (_, rs) in Fields::of(&v, &["replies"], &mut err).items {
        match rs {
            J::Null => replies.clear(),
            J::Arr(items) => {
                replies.clear();
                for it in items {
                    let mut r = AiReply::default();
                    for (k, f) in Fields::of(it, &["id", "topic", "reply"], &mut err).items {
                        let slot = match k {
                            0 => &mut r.id,
                            1 => &mut r.topic,
                            _ => &mut r.reply,
                        };
                        gojson::set_str(f, slot, &mut err);
                    }
                    replies.push(r);
                }
            }
            _ => err = true,
        }
    }
    if err {
        return Err(not_usable());
    }
    let mut out = Vec::new();
    for mut rp in replies {
        rp.reply = rp.reply.replace('\n', " ").trim().to_string();
        if rp.reply.is_empty() {
            continue;
        }
        rp.reply = truncate(&rp.reply, REPLY_MAX_RUNES);
        out.push(rp);
        if out.len() >= AI_MAX_PER_ROUND {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_answers() {
        let raw = br#"{"choices":[{"message":{"content":"```json\n{\"replies\":[{\"id\":\"t1\",\"topic\":\"price\",\"reply\":\"99 baht\"}]}\n```"}}]}"#;
        let out = parse_ai_answer(200, raw).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].reply, "99 baht");
        assert_eq!(
            parse_ai_answer(401, br#"{"error":{"message":"bad key"}}"#).unwrap_err(),
            "AI ตอบ HTTP 401 bad key"
        );
        assert_eq!(
            parse_ai_answer(200, b"{}").unwrap_err(),
            "อ่านคำตอบของ AI ไม่ได้"
        );
    }

    #[test]
    fn forms() {
        assert_eq!(
            form_encode(&[("text", "a b&c"), ("chat_id", "1")]),
            "chat_id=1&text=a+b%26c"
        );
    }
}
