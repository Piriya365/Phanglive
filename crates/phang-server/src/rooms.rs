//! Live rooms (features.go): chat, keyword/script/AI replies, product pins, viewers and sales,
//! the endpoints the live helper window polls, and the screens' room endpoints.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use phang_replyhub::{RoomState, fill_reply, is_ext_id, is_script_reply, match_script, pick_reply};
use rusqlite::params;
use tokio_util::sync::CancellationToken;

use crate::api::misc::{is_rule_response, match_rule};
use crate::api::net::{AiInput, REPLY_MAX_RUNES};
use crate::app::{App, Req, lock};
use crate::gojson::{self, Fields, J};
use crate::model::{Account, Rule};
use crate::resp::{self, Resp};
use crate::text::{go_lower, is_digits_id, is_echo, truncate};

const KEYWORD_JITTER_MS: u64 = 7000;
const AI_ROUND: Duration = Duration::from_secs(15);
const AI_GAP_MIN_SECONDS: u64 = 5;
const AI_GAP_MAX_SECONDS: u64 = 8;
const AI_TOPIC_COOLDOWN: Duration = Duration::from_secs(180);
const GMV_POLL_SECONDS: i64 = 5;
const KEYWORD_SAME_USER_GAP: Duration = Duration::from_secs(60);
/// Chat lines a room keeps (customers' comments and the shop's replies). Go kept 300; this build
/// keeps the whole live (well past any real one) so the comments download is complete, and the
/// screens still get only the last 150.
const CHAT_KEEP: usize = 20_000;
const ROOM_LOOKUP: Duration = Duration::from_secs(15);

/// Go `chatMsg`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatMsg {
    pub id: String,
    pub user: String,
    pub unique_id: String,
    pub text: String,
    pub at: String,
    pub kind: String,
    pub source: String,
    pub status: String,
    pub note: String,
}

impl ChatMsg {
    pub fn to_json(&self) -> J {
        let mut j = J::obj([("id", J::str(&self.id)), ("user", J::str(&self.user))]);
        if !self.unique_id.is_empty() {
            j.push("uniqueId", J::str(&self.unique_id));
        }
        j.push("text", J::str(&self.text));
        j.push("at", J::str(&self.at));
        j.push("kind", J::str(&self.kind));
        for (k, v) in [
            ("source", &self.source),
            ("status", &self.status),
            ("note", &self.note),
        ] {
            if !v.is_empty() {
                j.push(k, J::str(v));
            }
        }
        j
    }

    fn decode(v: &J, err: &mut bool) -> ChatMsg {
        let mut m = ChatMsg::default();
        let names = [
            "id", "user", "uniqueId", "text", "at", "kind", "source", "status", "note",
        ];
        for (i, val) in Fields::of(v, &names, err).items {
            let slot = match i {
                0 => &mut m.id,
                1 => &mut m.user,
                2 => &mut m.unique_id,
                3 => &mut m.text,
                4 => &mut m.at,
                5 => &mut m.kind,
                6 => &mut m.source,
                7 => &mut m.status,
                _ => &mut m.note,
            };
            gojson::set_str(val, slot, err);
        }
        m
    }
}

fn out_item_json(o: &phang_replyhub::OutItem) -> J {
    let mut j = J::obj([("id", J::str(&o.id)), ("kind", J::str(&o.kind))]);
    for (k, v) in [
        ("text", &o.text),
        ("productId", &o.product_id),
        ("source", &o.source),
    ] {
        if !v.is_empty() {
            j.push(k, J::str(v));
        }
    }
    j
}

/// Go `liveRoom` (the fields behind `rm.mu`).
#[derive(Debug, Default)]
pub struct RoomInner {
    /// session id, account id, outbox, sent texts, keeper/hub seen, script picks, announcements.
    pub hub: RoomState,
    pub playlist_id: String,
    pub handle: String,
    pub nick: String,
    pub room_id: String,
    pub viewers: i64,
    pub total_users: i64,
    pub peak_viewers: i64,
    pub gmv: f64,
    pub gmv_text: String,
    pub gmv_at: String,
    pub pinned: String,
    pub ai_status: String,
    pub keeper_seen_at: Option<DateTime<Utc>>,
    pub hub_seen_at: Option<DateTime<Utc>>,
    pub chat: Vec<ChatMsg>,
    pub(crate) seen: HashSet<String>,
    pub(crate) rule_last: HashMap<String, Instant>,
    pub(crate) ai_buffer: Vec<ChatMsg>,
    pub(crate) ai_topics: HashMap<String, Instant>,
    pub chat_count: i64,
    pub replies_ok: i64,
    pub replies_fail: i64,
    pub hub_note: String,
}

impl RoomInner {
    pub fn mark_keeper_seen(&mut self) {
        self.hub.keeper_seen = Some(Instant::now());
        self.keeper_seen_at = Some(Utc::now());
    }

    fn mark_hub_seen(&mut self) {
        self.hub.hub_seen = Some(Instant::now());
        self.hub_seen_at = Some(Utc::now());
    }

    /// Go `addChat`.
    pub fn add_chat(&mut self, m: ChatMsg) {
        self.chat.push(m);
        if self.chat.len() > CHAT_KEEP {
            let cut = self.chat.len() - CHAT_KEEP;
            self.chat.drain(..cut);
        }
    }

    /// Go `setStatus`.
    fn set_status(&mut self, id: &str, status: &str, note: &str) {
        let n = self.chat.len();
        for i in (n.saturating_sub(CHAT_KEEP)..n).rev() {
            if self.chat[i].id == id {
                self.chat[i].status = status.to_string();
                if !note.is_empty() {
                    self.chat[i].note = note.to_string();
                }
                return;
            }
        }
    }

    /// Go `enqueueReply`: queue it and add the shop's chat line; returns the item id.
    pub fn enqueue_reply(&mut self, text: &str, source: &str) -> String {
        let item = self.hub.enqueue_reply(text, source).clone();
        self.add_reply_line(&item);
        item.id
    }

    /// The chat line Go's `enqueueReply` adds for a queued reply.
    pub fn add_reply_line(&mut self, item: &phang_replyhub::OutItem) {
        self.add_chat(ChatMsg {
            id: item.id.clone(),
            user: "ร้าน".into(),
            text: item.text.clone(),
            at: phang_core::now_iso(),
            kind: "reply".into(),
            source: item.source.clone(),
            status: "queued".into(),
            ..ChatMsg::default()
        });
    }

    /// Go `isOwn`.
    fn is_own(&self, m: &ChatMsg) -> bool {
        if !self.handle.is_empty() && m.unique_id.to_lowercase() == self.handle.to_lowercase() {
            return true;
        }
        let t = go_lower(m.text.trim());
        self.hub.sent_texts.iter().any(|s| is_echo(&t, s))
    }
}

/// A live room.
#[derive(Debug)]
pub struct Room {
    st: Mutex<RoomInner>,
    pub stop: CancellationToken,
}

impl Room {
    pub fn new(inner: RoomInner) -> Arc<Room> {
        Arc::new(Room {
            st: Mutex::new(inner),
            stop: CancellationToken::new(),
        })
    }

    pub fn lock(&self) -> MutexGuard<'_, RoomInner> {
        lock(&self.st)
    }
}

/// `strings.EqualFold` for the ASCII handles used here.
fn eq_fold(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn rfc3339(t: Option<DateTime<Utc>>) -> String {
    t.map_or(String::new(), phang_core::ids::format_iso)
}

impl App {
    /// Go `getRoom`.
    pub fn get_room(&self, sid: &str) -> Option<Arc<Room>> {
        lock(&self.rooms).get(sid).cloned()
    }

    /// All rooms (Go copies the map's values under the lock).
    pub fn room_list(&self) -> Vec<Arc<Room>> {
        lock(&self.rooms).values().cloned().collect()
    }

    /// Go `openRoom`.
    pub fn open_room(&self, sid: &str, a: &Account) {
        let rm = Room::new(RoomInner {
            hub: RoomState::new(sid, &a.id),
            playlist_id: a.playlist_id.clone(),
            handle: a.handle.clone(),
            nick: a.nickname.clone(),
            ..RoomInner::default()
        });
        lock(&self.rooms).insert(sid.to_string(), Arc::clone(&rm));
        let me = self.arc();
        self.rt.spawn(async move { me.room_loop(rm).await });
    }

    /// Go `closeRoom`: the counters and chat go to the live's history.
    pub fn close_room(&self, sid: &str) {
        let Some(rm) = lock(&self.rooms).remove(sid) else {
            return;
        };
        rm.stop.cancel();
        let st = rm.lock();
        let c = self.conn();
        let _ = c.execute(
            "UPDATE sessions SET chat_count=?, replies_sent=?, viewers_peak=?, gmv=? WHERE id=?",
            params![
                st.chat_count,
                st.replies_ok,
                st.peak_viewers,
                st.gmv_text,
                sid
            ],
        );
        if let Ok(tx) = c.unchecked_transaction() {
            for m in &st.chat {
                let _ = tx.execute(
                    "INSERT INTO session_chat(session_id,at,kind,user,text,source,status) VALUES(?,?,?,?,?,?,?)",
                    params![sid, m.at, m.kind, m.user, m.text, m.source, m.status],
                );
            }
            let _ = tx.commit();
        }
    }

    /// Go `enqueuePin`.
    pub fn enqueue_pin(&self, sid: &str, op: &str, product_id: &str) {
        let Some(rm) = self.get_room(sid) else {
            return;
        };
        if product_id.is_empty() {
            return;
        }
        rm.lock().hub.outbox.push(phang_replyhub::OutItem {
            id: format!("p{}", phang_core::new_id()),
            kind: op.to_string(),
            text: String::new(),
            product_id: product_id.to_string(),
            source: "schedule".into(),
        });
    }

    /// Go `setRoomID`.
    fn set_room_id(&self, rm: &Room, id: &str) {
        if !is_digits_id(id) {
            return;
        }
        let (changed, sid) = {
            let mut st = rm.lock();
            let changed = st.room_id != id;
            st.room_id = id.to_string();
            (changed, st.hub.session_id.clone())
        };
        if changed {
            self.logf(
                &sid,
                "info",
                "room",
                &format!("พบห้องไลฟ์ TikTok (room {id})"),
            );
        }
    }

    /// Go `roomLoop`.
    async fn room_loop(self: Arc<Self>, rm: Arc<Room>) {
        let start = tokio::time::Instant::now();
        let mut room_tick = tokio::time::interval_at(start + ROOM_LOOKUP, ROOM_LOOKUP);
        let mut ai_tick = tokio::time::interval_at(start + AI_ROUND, AI_ROUND);
        tokio::select! {
            _ = rm.stop.cancelled() => return,
            _ = self.lookup_room_id(&rm) => {}
        }
        loop {
            tokio::select! {
                _ = rm.stop.cancelled() => return,
                _ = room_tick.tick() => self.lookup_room_id(&rm).await,
                _ = ai_tick.tick() => self.ai_round(&rm).await,
            }
        }
    }

    /// Go `lookupRoomID`.
    async fn lookup_room_id(self: &Arc<Self>, rm: &Arc<Room>) {
        let (have, handle, acct) = {
            let st = rm.lock();
            (
                !st.room_id.is_empty(),
                st.handle.clone(),
                st.hub.account_id.clone(),
            )
        };
        if have || handle.is_empty() {
            return;
        }
        let pre = self
            .run(move |a| {
                let acc = a.load_account(&acct)?;
                Some((
                    a.vault.open(&acc.cookie_enc),
                    acc.user_agent,
                    a.options(&acct).proxy_url,
                ))
            })
            .await;
        let Some((cookie, ua, proxy)) = pre else {
            return;
        };
        let u = format!(
            "https://www.tiktok.com/api-live/user/room/?aid=1988&app_language=th-TH&sourceType=54&uniqueId={}",
            crate::api::net::query_escape(&handle)
        );
        let Ok((_, body)) = self.cookie.cookie_get(&u, &cookie, &ua, 0, &proxy).await else {
            return;
        };
        let Ok(doc) = gojson::parse_complete(&body) else {
            return;
        };
        let mut err = false;
        let mut room_id = String::new();
        for (_, d) in Fields::of(&doc, &["data"], &mut err).items {
            for (_, u) in Fields::of(d, &["user"], &mut err).items {
                for (_, r) in Fields::of(u, &["roomId"], &mut err).items {
                    gojson::set_str(r, &mut room_id, &mut err);
                }
            }
        }
        if !err && !room_id.is_empty() && room_id != "0" {
            let me = Arc::clone(self);
            let rm = Arc::clone(rm);
            self.run(move |_| me.set_room_id(&rm, &room_id)).await;
        }
    }

    /// Go `aiRound`.
    async fn ai_round(self: &Arc<Self>, rm: &Arc<Room>) {
        let acct = rm.lock().hub.account_id.clone();
        let acct2 = acct.clone();
        if !self.run(move |a| a.options(&acct2).ai_reply).await {
            return;
        }
        let (batch, pinned, recent, sid) = {
            let mut st = rm.lock();
            if st.ai_buffer.is_empty() {
                return;
            }
            let mut batch = std::mem::take(&mut st.ai_buffer);
            if batch.len() > 20 {
                batch.drain(..batch.len() - 20);
            }
            let recent: Vec<String> = st
                .ai_topics
                .iter()
                .filter(|(_, at)| at.elapsed() < AI_TOPIC_COOLDOWN)
                .map(|(t, _)| t.clone())
                .collect();
            st.ai_status = "กำลังถาม AI…".into();
            (batch, st.pinned.clone(), recent, st.hub.session_id.clone())
        };
        let msgs = batch
            .iter()
            .map(|m| AiInput {
                id: m.id.clone(),
                user: m.user.clone(),
                text: m.text.clone(),
            })
            .collect();
        let replies = self.ask_ai(acct, msgs, pinned, recent).await;
        let outcome: Result<Vec<crate::api::net::AiReply>, String> = {
            let mut st = rm.lock();
            match replies {
                Err(e) => {
                    st.ai_status = format!("AI ขัดข้อง: {e}");
                    Err(st.ai_status.clone())
                }
                Ok(replies) => {
                    st.ai_status = format!(
                        "รอบล่าสุด {} · ตอบ {}",
                        chrono::Local::now().format("%H:%M:%S"),
                        replies.len()
                    );
                    let mut todo = Vec::new();
                    for rp in replies {
                        let topic = go_lower(rp.topic.trim());
                        if !topic.is_empty()
                            && st
                                .ai_topics
                                .get(&topic)
                                .is_some_and(|at| at.elapsed() < AI_TOPIC_COOLDOWN)
                        {
                            continue;
                        }
                        if !topic.is_empty() {
                            st.ai_topics.insert(topic, Instant::now());
                        }
                        todo.push(rp);
                    }
                    Ok(todo)
                }
            }
        };
        let todo = match outcome {
            Ok(t) => t,
            Err(status) => {
                self.run(move |a| a.logf(&sid, "warn", "ai", &status)).await;
                return;
            }
        };
        for (i, rp) in todo.into_iter().enumerate() {
            if i > 0 {
                let gap = AI_GAP_MIN_SECONDS
                    + self.rand_intn(AI_GAP_MAX_SECONDS - AI_GAP_MIN_SECONDS + 1);
                tokio::select! {
                    _ = rm.stop.cancelled() => return,
                    _ = tokio::time::sleep(Duration::from_secs(gap)) => {}
                }
            }
            let mut st = rm.lock();
            st.enqueue_reply(&rp.reply, "ai");
            st.set_status(&rp.id, "answered", "AI");
        }
    }

    /// A keyword/script reply after Go's random 0–7 s delay, unless the live ends first.
    fn delayed_reply(&self, rm: &Arc<Room>, text: String, source: &'static str) {
        let delay = Duration::from_millis(self.rand_intn(KEYWORD_JITTER_MS + 1));
        let rm = Arc::clone(rm);
        self.rt.spawn(async move {
            tokio::select! {
                _ = rm.stop.cancelled() => {}
                _ = tokio::time::sleep(delay) => {
                    rm.lock().enqueue_reply(&text, source);
                }
            }
        });
    }

    // ---------------------------------------------------------------- helper window

    /// `?via=hub`: asked by a build that only runs the shared account's windows (the desktop app),
    /// so it says nothing about a window of the live's own account.
    pub fn h_keeper_state(&self, r: &Req) -> Resp {
        let from_hub = r.query("via") == "hub";
        self.sync_ext_rooms();
        let list = self.room_list();
        let mut out = Vec::new();
        let mut hub = Vec::new();
        for rm in list {
            let acct_id = rm.lock().hub.account_id.clone();
            let a = match self.load_account(&acct_id) {
                Some(a) => a,
                None if is_ext_id(&acct_id) => Account {
                    id: acct_id.clone(),
                    ..Account::default()
                },
                None => continue,
            };
            let (cfg, hub_acct) = self.hub_for(&acct_id);
            let hub_acct = hub_acct.filter(|h| h.id != acct_id);
            let via_hub = hub_acct.is_some();
            let mut handle = rm.lock().handle.clone();
            if handle.is_empty() {
                let h = cfg.handles.get(&acct_id).map_or("", |s| s.trim());
                handle = h.strip_prefix('@').unwrap_or(h).to_string();
            }
            let hub_proxy = hub_acct.as_ref().map(|h| self.options(&h.id).proxy_url);
            let own_proxy = if a.has_cookie() {
                self.options(&acct_id).proxy_url
            } else {
                String::new()
            };
            let mut st = rm.lock();
            if let Some(h) = &hub_acct {
                if handle.is_empty() {
                    st.hub_note = "ยังไม่รู้ชื่อ @ ของช่องนี้บน TikTok — ใส่ชื่อในหน้าตอบคอมเมนต์รวม".into();
                } else {
                    st.hub_note.clear();
                    hub.push(J::map([
                        ("sessionId", J::str(&st.hub.session_id)),
                        ("accountId", J::str(&acct_id)),
                        ("hubAccountId", J::str(&h.id)),
                        ("handle", J::str(&handle)),
                        ("hubHandle", J::str(&h.handle)),
                        ("proxyUrl", J::str(hub_proxy.clone().unwrap_or_default())),
                    ]));
                }
            } else {
                st.hub_note.clear();
            }
            if a.has_cookie() {
                if !from_hub {
                    st.mark_keeper_seen();
                }
                out.push(J::map([
                    ("accountId", J::str(&acct_id)),
                    ("sessionId", J::str(&st.hub.session_id)),
                    ("handle", J::str(&st.handle)),
                    ("roomId", J::str(&st.room_id)),
                    ("proxyUrl", J::str(own_proxy)),
                    ("gmvPollSeconds", J::int(GMV_POLL_SECONDS)),
                    ("readChat", J::Bool(!via_hub || handle.is_empty())),
                ]));
            }
        }
        resp::json(200, &J::map([("items", J::Arr(out)), ("hub", J::Arr(hub))]))
    }

    pub fn h_keeper_chat(&self, r: &Req) -> Resp {
        let bad = || resp::api_err(400, "INVALID_REQUEST", "bad body");
        let Ok(v) = r.json() else {
            return bad();
        };
        let mut err = false;
        let (mut sid, mut room_id, mut via) = (String::new(), String::new(), String::new());
        let mut messages: Vec<ChatMsg> = Vec::new();
        let mut viewers: Option<(i64, i64)> = None;
        let names = ["sessionId", "roomId", "via", "messages", "viewers"];
        for (i, val) in Fields::of(&v, &names, &mut err).items {
            match i {
                0 => gojson::set_str(val, &mut sid, &mut err),
                1 => gojson::set_str(val, &mut room_id, &mut err),
                2 => gojson::set_str(val, &mut via, &mut err),
                3 => match val {
                    J::Null => messages.clear(),
                    J::Arr(items) => {
                        messages = items.iter().map(|m| ChatMsg::decode(m, &mut err)).collect();
                    }
                    _ => err = true,
                },
                _ => match val {
                    J::Null => viewers = None,
                    _ => {
                        let mut cur = viewers.unwrap_or((0, 0));
                        for (k, f) in Fields::of(val, &["viewerCount", "totalUser"], &mut err).items
                        {
                            let slot = if k == 0 { &mut cur.0 } else { &mut cur.1 };
                            gojson::set_int(f, slot, &mut err);
                        }
                        viewers = Some(cur);
                    }
                },
            }
        }
        if err {
            return bad();
        }
        let Some(rm) = self.get_room(&sid) else {
            return resp::api_err(404, "SESSION_NOT_LIVE", "not live");
        };
        if !room_id.is_empty() {
            self.set_room_id(&rm, &room_id);
        }
        let (acct, playlist) = {
            let st = rm.lock();
            (st.hub.account_id.clone(), st.playlist_id.clone())
        };
        let opts = self.options(&acct);
        let rules: Vec<Rule> = if opts.keyword_reply {
            self.rules_for_live(&acct, &playlist)
        } else {
            Vec::new()
        };
        let (hub_cfg, hub_acct) = self.hub_for(&acct);
        let via_hub = hub_acct.is_some();
        let hub_handle = hub_acct
            .as_ref()
            .map_or(String::new(), |h| h.handle.clone());
        let say = hub_cfg.say(&acct);
        let script = if via_hub && !say.no_replies {
            self.hub_script(&acct, &say.script)
        } else {
            Vec::new()
        };
        let mut st = rm.lock();
        if via == "hub" {
            st.mark_hub_seen();
        } else {
            st.mark_keeper_seen();
        }
        if let Some((vc, tu)) = viewers {
            st.viewers = vc;
            st.total_users = tu;
            if st.viewers > st.peak_viewers {
                st.peak_viewers = st.viewers;
            }
        }
        for mut m in messages {
            m.text = truncate(m.text.trim(), 300);
            if m.id.is_empty() || m.text.is_empty() || st.seen.contains(&m.id) {
                continue;
            }
            st.seen.insert(m.id.clone());
            m.kind = "viewer".into();
            m.at = phang_core::now_iso();
            if st.is_own(&m) || is_rule_response(&rules, &m.text) {
                continue;
            }
            if via_hub
                && ((!hub_handle.is_empty() && eq_fold(&m.unique_id, &hub_handle))
                    || is_script_reply(&script, &m.text))
            {
                continue;
            }
            st.chat_count += 1;
            if let Some((hl, kw)) = match_script(&script, &m.text) {
                let key = format!("{}|script|{}", m.user, hl.line);
                if st
                    .rule_last
                    .get(&key)
                    .is_some_and(|t| t.elapsed() < KEYWORD_SAME_USER_GAP)
                {
                    m.status = "skipped".into();
                    m.note = "ตอบคนนี้ด้วยบรรทัดนี้ไปแล้ว".into();
                } else {
                    st.rule_last.insert(key, Instant::now());
                    m.status = "answered".into();
                    m.note = format!("สคริป “{kw}”");
                    let picked = {
                        let mut rng = lock(&self.rng);
                        pick_reply(hl, Some(&mut st.hub.hub_pick), &mut rng).to_string()
                    };
                    let text = fill_reply(&picked, &m.user, say.mention);
                    self.delayed_reply(&rm, text, "script");
                }
            } else if let Some(hit) = match_rule(&rules, &m.text) {
                let key = format!("{}|{}", m.user, hit.id);
                if st
                    .rule_last
                    .get(&key)
                    .is_some_and(|t| t.elapsed() < KEYWORD_SAME_USER_GAP)
                {
                    m.status = "skipped".into();
                    m.note = "ตอบคนนี้ด้วยกฎนี้ไปแล้ว".into();
                } else {
                    st.rule_last.insert(key, Instant::now());
                    m.status = "answered".into();
                    m.note = format!("คำค้น “{}”", hit.keyword);
                    self.delayed_reply(&rm, hit.response.clone(), "keyword");
                }
            } else if opts.ai_reply {
                m.status = "ai-queued".into();
                st.ai_buffer.push(m.clone());
            }
            st.add_chat(m);
        }
        resp::json(200, &J::map([("ok", J::Bool(true))]))
    }

    pub fn h_keeper_outbox(&self, r: &Req) -> Resp {
        let Some(rm) = self.get_room(&r.query("sessionId")) else {
            return resp::json(200, &J::map([("items", J::Arr(Vec::new()))]));
        };
        let from_hub = r.query("via") == "hub";
        let acct = rm.lock().hub.account_id.clone();
        let (cfg, hub_acct) = self.hub_for(&acct);
        let via_hub = hub_acct.is_some_and(|h| h.id != acct);
        let mut st = rm.lock();
        let mut items = Vec::new();
        if from_hub {
            if via_hub && let Some(i) = st.hub.outbox.iter().position(|it| it.kind == "reply") {
                let turn = {
                    let mut rng = lock(&self.rng);
                    lock(&self.pacer).take_turn(cfg.gap_seconds, Instant::now(), &mut rng)
                };
                if turn {
                    items.push(st.hub.outbox.remove(i));
                }
            }
        } else {
            let has_room = !st.room_id.is_empty();
            let mut keep = Vec::new();
            for it in std::mem::take(&mut st.hub.outbox) {
                if (via_hub && it.kind == "reply") || !has_room {
                    keep.push(it);
                } else {
                    items.push(it);
                }
            }
            st.hub.outbox = keep;
        }
        let room_id = st.room_id.clone();
        drop(st);
        resp::json(
            200,
            &J::map([
                ("items", J::Arr(items.iter().map(out_item_json).collect())),
                ("roomId", J::str(room_id)),
            ]),
        )
    }

    pub fn h_keeper_result(&self, r: &Req) -> Resp {
        let Ok(v) = r.json() else {
            return resp::api_err(400, "INVALID_REQUEST", "bad body");
        };
        let mut err = false;
        let (mut sid, mut id, mut kind, mut pid, mut ok, mut error) = (
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            false,
            String::new(),
        );
        let names = ["sessionId", "id", "kind", "productId", "ok", "error"];
        for (i, val) in Fields::of(&v, &names, &mut err).items {
            match i {
                0 => gojson::set_str(val, &mut sid, &mut err),
                1 => gojson::set_str(val, &mut id, &mut err),
                2 => gojson::set_str(val, &mut kind, &mut err),
                3 => gojson::set_str(val, &mut pid, &mut err),
                4 => gojson::set_bool(val, &mut ok, &mut err),
                _ => gojson::set_str(val, &mut error, &mut err),
            }
        }
        if err {
            return resp::api_err(400, "INVALID_REQUEST", "bad body");
        }
        let ok_body = || resp::json(200, &J::map([("ok", J::Bool(true))]));
        let Some(rm) = self.get_room(&sid) else {
            return ok_body();
        };
        {
            let mut st = rm.lock();
            match kind.as_str() {
                "reply" => {
                    if ok {
                        st.replies_ok += 1;
                        st.set_status(&id, "sent", "");
                    } else {
                        st.replies_fail += 1;
                        st.set_status(&id, "failed", &truncate(&error, 120));
                    }
                }
                "pin" | "unpin" if ok => {
                    if kind == "pin" {
                        st.pinned = pid.clone();
                    } else if st.pinned == pid {
                        st.pinned.clear();
                    }
                }
                _ => {}
            }
        }
        if kind == "pin" || kind == "unpin" {
            let verb = if kind == "pin" {
                "ปักหมุด"
            } else {
                "เลิกปัก"
            };
            if ok {
                self.logf(
                    &sid,
                    "pin",
                    "pin",
                    &format!("{verb}สินค้า {pid} บน TikTok แล้ว"),
                );
            } else {
                self.logf(
                    &sid,
                    "warn",
                    "pin",
                    &format!("{verb}สินค้า {pid} ไม่สำเร็จ: {}", truncate(&error, 120)),
                );
            }
        }
        ok_body()
    }

    pub fn h_keeper_gmv(&self, r: &Req) -> Resp {
        let Ok(v) = r.json() else {
            return resp::api_err(400, "INVALID_REQUEST", "bad body");
        };
        let mut err = false;
        let (mut sid, mut gmv, mut text) = (String::new(), 0.0f64, String::new());
        for (i, val) in Fields::of(&v, &["sessionId", "gmv", "text"], &mut err).items {
            match i {
                0 => gojson::set_str(val, &mut sid, &mut err),
                1 => gojson::set_float(val, &mut gmv, &mut err),
                _ => gojson::set_str(val, &mut text, &mut err),
            }
        }
        if err {
            return resp::api_err(400, "INVALID_REQUEST", "bad body");
        }
        if let Some(rm) = self.get_room(&sid) {
            let mut st = rm.lock();
            st.gmv = gmv;
            st.gmv_at = phang_core::now_iso();
            st.gmv_text = if text.is_empty() {
                format!("฿{gmv:.2}")
            } else {
                text
            };
        }
        resp::json(200, &J::map([("ok", J::Bool(true))]))
    }

    pub fn h_keeper_room(&self, r: &Req) -> Resp {
        let (mut sid, mut room_id) = (String::new(), String::new());
        if let Ok(v) = r.json() {
            let mut err = false;
            for (i, val) in Fields::of(&v, &["sessionId", "roomId"], &mut err).items {
                match i {
                    0 => gojson::set_str(val, &mut sid, &mut err),
                    _ => gojson::set_str(val, &mut room_id, &mut err),
                }
            }
        }
        if let Some(rm) = self.get_room(&sid) {
            self.set_room_id(&rm, &room_id);
        }
        resp::json(200, &J::map([("ok", J::Bool(true))]))
    }

    // ---------------------------------------------------------------- screens

    /// Every chat line of a live, for the comments download: from the open room while it runs,
    /// else what was saved when it ended. `startedAt` is the session's start when it has one.
    pub fn h_room_comments(&self, sid: &str) -> Resp {
        let started = crate::model::list_sessions(&self.conn(), "WHERE id=?", &[&sid])
            .first()
            .map(|s| s.started_at.clone())
            .unwrap_or_default();
        if let Some(rm) = self.get_room(sid) {
            let st = rm.lock();
            return resp::json(
                200,
                &J::map([
                    ("sessionId", J::str(sid)),
                    ("live", J::Bool(true)),
                    ("handle", J::str(&st.handle)),
                    ("nickname", J::str(&st.nick)),
                    ("startedAt", J::str(&started)),
                    (
                        "comments",
                        J::Arr(st.chat.iter().map(ChatMsg::to_json).collect()),
                    ),
                ]),
            );
        }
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
        if chat.is_empty() && started.is_empty() {
            return resp::api_err(404, "SESSION_NOT_FOUND", "ไม่พบไลฟ์นี้");
        }
        resp::json(
            200,
            &J::map([
                ("sessionId", J::str(sid)),
                ("live", J::Bool(false)),
                ("handle", J::str("")),
                ("nickname", J::str("")),
                ("startedAt", J::str(&started)),
                ("comments", J::Arr(chat)),
            ]),
        )
    }

    pub fn h_room_state(&self, sid: &str) -> Resp {
        let Some(rm) = self.get_room(sid) else {
            return resp::api_err(404, "SESSION_NOT_LIVE", "ไลฟ์นี้จบแล้ว");
        };
        let acct = rm.lock().hub.account_id.clone();
        let mut via = String::new();
        if let (_, Some(h)) = self.hub_for(&acct)
            && h.id != acct
        {
            via = if h.handle.is_empty() {
                h.display_name()
            } else {
                format!("@{}", h.handle)
            };
        }
        let st = rm.lock();
        let chat = &st.chat[st.chat.len().saturating_sub(150)..];
        resp::json(
            200,
            &J::map([
                ("sessionId", J::str(&st.hub.session_id)),
                ("roomId", J::str(&st.room_id)),
                ("viewers", J::int(st.viewers)),
                ("totalUsers", J::int(st.total_users)),
                ("peakViewers", J::int(st.peak_viewers)),
                ("gmv", J::float(st.gmv)),
                ("gmvText", J::str(&st.gmv_text)),
                ("gmvAt", J::str(&st.gmv_at)),
                ("pinned", J::str(&st.pinned)),
                ("aiStatus", J::str(&st.ai_status)),
                ("keeperSeen", J::str(rfc3339(st.keeper_seen_at))),
                ("chat", J::Arr(chat.iter().map(ChatMsg::to_json).collect())),
                ("chatCount", J::int(st.chat_count)),
                ("repliesSent", J::int(st.replies_ok)),
                ("repliesFailed", J::int(st.replies_fail)),
                ("pendingReplies", J::uint(st.hub.pending_replies())),
                ("replyVia", J::str(via)),
                ("hubSeen", J::str(rfc3339(st.hub_seen_at))),
                ("hubNote", J::str(&st.hub_note)),
            ]),
        )
    }

    pub fn h_room_reply(&self, r: &Req) -> Resp {
        let mut text = String::new();
        let ok = match r.json() {
            Ok(v) => {
                let mut err = false;
                for (_, val) in Fields::of(&v, &["text"], &mut err).items {
                    gojson::set_str(val, &mut text, &mut err);
                }
                !err
            }
            Err(_) => false,
        };
        if !ok || text.trim().is_empty() {
            return resp::api_err(400, "INVALID_REQUEST", "พิมพ์ข้อความก่อน");
        }
        let Some(rm) = self.get_room(r.p(0)) else {
            return resp::api_err(404, "SESSION_NOT_LIVE", "ไลฟ์นี้จบแล้ว");
        };
        let id = rm.lock().enqueue_reply(&text, "manual");
        resp::json(201, &J::map([("id", J::str(id))]))
    }

    pub fn h_room_pin(&self, r: &Req) -> Resp {
        let (mut pid, mut op) = (String::new(), String::new());
        let ok = match r.json() {
            Ok(v) => {
                let mut err = false;
                for (i, val) in Fields::of(&v, &["productId", "op"], &mut err).items {
                    match i {
                        0 => gojson::set_str(val, &mut pid, &mut err),
                        _ => gojson::set_str(val, &mut op, &mut err),
                    }
                }
                !err
            }
            Err(_) => false,
        };
        if !ok || !is_digits_id(&pid) || (op != "pin" && op != "unpin") {
            return resp::invalid_request();
        }
        if self.get_room(r.p(0)).is_none() {
            return resp::api_err(404, "SESSION_NOT_LIVE", "ไลฟ์นี้จบแล้ว");
        }
        self.enqueue_pin(r.p(0), &op, &pid);
        resp::json(202, &J::map([("queued", J::Bool(true))]))
    }
}

/// `REPLY_MAX_RUNES` is shared with the AI prompt; keep both in step with the reply hub.
const _: () = assert!(REPLY_MAX_RUNES == phang_replyhub::REPLY_MAX_RUNES);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_keeps_the_whole_live() {
        let mut st = RoomInner::default();
        for i in 0..1000 {
            st.add_chat(ChatMsg {
                id: format!("m{i}"),
                ..ChatMsg::default()
            });
        }
        assert_eq!(st.chat.len(), 1000);
        assert_eq!(st.chat[0].id, "m0");
        // Statuses still reach old lines.
        st.set_status("m3", "sent", "");
        assert_eq!(st.chat[3].status, "sent");
    }
}
