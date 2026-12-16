//! The shared reply account ("ตอบคอมเมนต์รวม", replyhub.go) and the timed shop announcements
//! (promo.go): config, the six `/api/reply-hub` routes, outside-channel rooms, the 5 s timer.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use phang_replyhub::config::{HUB_GAP_MAX, HUB_GAP_MIN};
use phang_replyhub::promo::{PROMO_EVERY_MAX_CEIL, PROMO_EVERY_MIN_FLOOR};
use phang_replyhub::{
    AddChannelInput, AddChannelPlan, ApiError, HubCfg, HubLine, HubPatch, RoomState,
    SAMPLE_PROMO_LINES, SAMPLE_REPLY_SCRIPT, Say, apply_patch, is_ext_id, parse_promo_lines,
    parse_reply_script, plan_add_channel, promo_next_in, promo_now, promo_now_response, promo_tick,
    test_script,
};
use rusqlite::params;

use crate::app::{App, Req, lock};
use crate::gojson::{self, Fields, J, from_serde};
use crate::model::{Account, sql_err};
use crate::resp::{self, Resp};
use crate::rooms::{Room, RoomInner};

/// `promoLoop` tick.
pub const PROMO_TICK: Duration = Duration::from_secs(5);

fn api_error(e: &ApiError) -> Resp {
    resp::api_err(e.status, e.code, &e.message)
}

/// An optional `map[string]string` of the patch.
fn set_opt_map(val: &J, out: &mut Option<BTreeMap<String, Option<String>>>, err: &mut bool) {
    let mut m: Option<Vec<(String, String)>> = out.take().map(|h| {
        h.into_iter()
            .map(|(k, v)| (k, v.unwrap_or_default()))
            .collect()
    });
    gojson::set_map_str(val, &mut m, err);
    *out = m.map(|m| m.into_iter().map(|(k, v)| (k, Some(v))).collect());
}

/// Decode `PUT /api/reply-hub` like Go (keys match case-insensitively; a wrong type = 400).
fn decode_patch(v: &J) -> Option<HubPatch> {
    let mut err = false;
    let mut p = HubPatch::default();
    let names = [
        "enabled",
        "accountId",
        "channels",
        "gapSeconds",
        "mention",
        "script",
        "handles",
        "noReplies",
        "promo",
        "icons",
        "order",
        "stars",
        "for",
    ];
    for (i, val) in Fields::of(v, &names, &mut err).items {
        match i {
            0 => gojson::set_opt_bool(val, &mut p.enabled, &mut err),
            1 => gojson::set_opt_str(val, &mut p.account_id, &mut err),
            2 => gojson::set_opt_vec_str(val, &mut p.channels, &mut err),
            3 => gojson::set_opt_int(val, &mut p.gap_seconds, &mut err),
            4 => gojson::set_opt_bool(val, &mut p.mention, &mut err),
            5 => gojson::set_opt_str(val, &mut p.script, &mut err),
            6 => set_opt_map(val, &mut p.handles, &mut err),
            7 => gojson::set_opt_bool(val, &mut p.no_replies, &mut err),
            9 => set_opt_map(val, &mut p.icons, &mut err),
            10 => gojson::set_opt_vec_str(val, &mut p.order, &mut err),
            11 => gojson::set_opt_vec_str(val, &mut p.stars, &mut err),
            12 => gojson::set_opt_vec_str(val, &mut p.only, &mut err),
            _ => match val {
                J::Null => p.promo = None,
                J::Obj(_) => {
                    let mut pp = p.promo.take().unwrap_or_default();
                    let pn = ["enabled", "lines", "everyMin", "everyMax", "mode", "order"];
                    for (k, f) in Fields::of(val, &pn, &mut err).items {
                        match k {
                            0 => gojson::set_opt_bool(f, &mut pp.enabled, &mut err),
                            1 => gojson::set_opt_str(f, &mut pp.lines, &mut err),
                            2 => gojson::set_opt_int(f, &mut pp.every_min, &mut err),
                            3 => gojson::set_opt_int(f, &mut pp.every_max, &mut err),
                            4 => gojson::set_opt_str(f, &mut pp.mode, &mut err),
                            _ => gojson::set_opt_str(f, &mut pp.order, &mut err),
                        }
                    }
                    p.promo = Some(pp);
                }
                _ => err = true,
            },
        }
    }
    (!err).then_some(p)
}

/// What is said in a channel, with the usable lines and what is wrong with the others.
fn say_view(say: &Say) -> J {
    let (lines, probs) = parse_reply_script(&say.script);
    let (promo_lines, promo_probs) = parse_promo_lines(&say.promo.lines);
    J::map([
        ("promo", from_serde(&say.promo)),
        ("promoLines", J::strs(promo_lines)),
        ("promoProblems", from_serde(&promo_probs)),
        ("script", J::str(&say.script)),
        ("lines", from_serde(&lines)),
        ("problems", from_serde(&probs)),
        ("mention", J::Bool(say.mention)),
        ("noReplies", J::Bool(say.no_replies)),
    ])
}

impl App {
    /// Go `hubConfig()`.
    pub fn hub_config(&self) -> HubCfg {
        let js = self.get_setting("reply_hub");
        HubCfg::from_stored(Some(&js))
    }

    /// A channel's parsed answers, kept until their text changes.
    pub fn hub_script(&self, channel: &str, script: &str) -> Vec<HubLine> {
        let mut cache = lock(&self.hub_cache);
        match cache.get(channel) {
            Some((text, lines)) if text == script => lines.clone(),
            _ => {
                let (lines, _) = parse_reply_script(script);
                cache.insert(channel.to_string(), (script.to_string(), lines.clone()));
                lines
            }
        }
    }

    /// Go `hubFor(accountID)`: the config and, when the shared account answers in this
    /// channel's lives, that account (signed in to TikTok).
    pub fn hub_for(&self, account_id: &str) -> (HubCfg, Option<Account>) {
        let c = self.hub_config();
        if !c.covers(account_id) {
            return (c, None);
        }
        let a = self.load_account(&c.account_id).filter(Account::has_cookie);
        (c, a)
    }

    /// Go `saveHub`.
    fn save_hub(&self, c: &HubCfg) -> rusqlite::Result<()> {
        let stored = gojson::parse_complete(c.to_stored().as_bytes())
            .map_or_else(|_| c.to_stored(), |j| gojson::marshal(&j));
        self.set_setting("reply_hub", &stored)?;
        self.sync_ext_rooms();
        Ok(())
    }

    /// Go `syncExtRooms`: one room per outside channel the shared account answers in.
    pub fn sync_ext_rooms(&self) {
        let c = self.hub_config();
        let mut want: BTreeMap<String, phang_replyhub::HubExtra> = BTreeMap::new();
        for x in &c.extra {
            if self.hub_for(&x.id).1.is_some() {
                want.insert(x.id.clone(), x.clone());
            }
        }
        let mut gone: Vec<Arc<Room>> = Vec::new();
        {
            let mut rooms = lock(&self.rooms);
            let ext: Vec<String> = rooms.keys().filter(|k| is_ext_id(k)).cloned().collect();
            for sid in ext {
                let keep = match (want.get(&sid), rooms.get(&sid)) {
                    (Some(x), Some(rm)) => {
                        x.handle.to_lowercase() == rm.lock().handle.to_lowercase()
                    }
                    _ => false,
                };
                if !keep && let Some(rm) = rooms.remove(&sid) {
                    gone.push(rm);
                }
            }
            for (id, x) in &want {
                if !rooms.contains_key(id) {
                    let rm = Room::new(RoomInner {
                        hub: RoomState::new(id.as_str(), id.as_str()),
                        handle: x.handle.clone(),
                        nick: x.name.clone(),
                        ..RoomInner::default()
                    });
                    rooms.insert(id.clone(), rm);
                }
            }
        }
        for rm in gone {
            rm.stop.cancel();
        }
    }

    /// Go `hubView()`.
    pub fn hub_view(&self) -> J {
        let c = self.hub_config();
        let mut hub_acct = J::Null;
        if !c.account_id.is_empty()
            && let Some(a) = self.load_account(&c.account_id)
        {
            hub_acct = J::map([
                ("id", J::str(&a.id)),
                ("name", J::str(&a.name)),
                ("handle", J::str(&a.handle)),
                ("nickname", J::str(&a.nickname)),
                ("hasCookie", J::Bool(a.has_cookie())),
                ("cookieStatus", J::str(&a.cookie_status)),
            ]);
        }
        let now = Instant::now();
        let mut live: Vec<J> = Vec::new();
        let mut live_set: std::collections::HashSet<String> = Default::default();
        for rm in self.room_list() {
            let acct = rm.lock().hub.account_id.clone();
            if self.hub_for(&acct).1.is_none() {
                continue;
            }
            let acc = self.load_account(&acct);
            let st = rm.lock();
            let seen = st
                .hub_seen_at
                .map_or(String::new(), phang_core::ids::format_iso);
            let mut handle = st.handle.clone();
            if handle.is_empty() {
                handle = c.handles.get(&acct).cloned().unwrap_or_default();
            }
            let nick = acc.map_or(st.nick.clone(), |a| a.display_name());
            if !seen.is_empty() {
                live_set.insert(acct.clone());
            }
            live.push(J::map([
                ("external", J::Bool(is_ext_id(&acct))),
                ("accountId", J::str(&acct)),
                ("sessionId", J::str(&st.hub.session_id)),
                ("handle", J::str(handle)),
                ("nickname", J::str(nick)),
                ("chatCount", J::int(st.chat_count)),
                ("repliesSent", J::int(st.replies_ok)),
                ("repliesFailed", J::int(st.replies_fail)),
                ("pending", J::uint(st.hub.pending_replies())),
                ("hubSeen", J::str(seen)),
                ("hubNote", J::str(&st.hub_note)),
                ("promoCount", J::uint(st.hub.promo_count)),
                ("promoNextIn", J::int(promo_next_in(st.hub.promo_next, now))),
            ]));
        }
        let mut monitor = Vec::new();
        let mut chosen: Vec<&String> = c.channels.iter().collect();
        chosen.sort_by_key(|id| c.rank(id));
        for id in chosen {
            let ext = is_ext_id(id);
            let (mut name, mut handle) = (String::new(), String::new());
            if ext {
                if let Some(x) = c.extra(id) {
                    name = x.name.clone();
                    handle = x.handle.clone();
                }
            } else if let Some(a) = self.load_account(id) {
                name = a.display_name();
                handle = a.handle.clone();
                if handle.is_empty() {
                    handle = c.handles.get(id).cloned().unwrap_or_default();
                }
                if self.media.is_live(id) {
                    live_set.insert(id.clone());
                }
            }
            if !handle.is_empty() {
                monitor.push(J::map([
                    ("id", J::str(id)),
                    ("name", J::str(name)),
                    ("handle", J::str(handle)),
                    ("external", J::Bool(ext)),
                    ("live", J::Bool(live_set.contains(id))),
                ]));
            }
        }
        // Every channel of the seller: what is said there, and its @name for watching it.
        let mut says = Vec::new();
        let mut known = Vec::new();
        let accounts = self.account_ids();
        for id in accounts.iter().chain(c.extra.iter().map(|x| &x.id)) {
            says.push((id.clone(), say_view(&c.say(id))));
            let (name, mut handle) = match (c.extra(id), self.load_account(id)) {
                (Some(x), _) => (x.name.clone(), x.handle.clone()),
                (_, Some(a)) => (a.display_name(), a.handle.clone()),
                _ => continue,
            };
            if handle.is_empty() {
                handle = c.handles.get(id).cloned().unwrap_or_default();
            }
            if !handle.is_empty() {
                known.push(J::map([("name", J::str(name)), ("handle", J::str(handle))]));
            }
        }
        J::map([
            ("monitor", J::Arr(monitor)),
            ("known", J::Arr(known)),
            ("says", J::map(says)),
            ("enabled", J::Bool(c.enabled)),
            ("accountId", J::str(&c.account_id)),
            ("account", hub_acct),
            ("channels", J::strs(c.channels.clone())),
            ("gapSeconds", J::int(c.gap_seconds)),
            ("promoSample", J::str(SAMPLE_PROMO_LINES)),
            ("promoMinFloor", J::int(PROMO_EVERY_MIN_FLOOR)),
            ("promoMaxCeil", J::int(PROMO_EVERY_MAX_CEIL)),
            ("sample", J::str(SAMPLE_REPLY_SCRIPT)),
            (
                "handles",
                J::map(c.handles.iter().map(|(k, v)| (k.clone(), J::str(v)))),
            ),
            (
                "icons",
                J::map(c.icons.iter().map(|(k, v)| (k.clone(), J::str(v)))),
            ),
            ("order", J::Arr(c.order.iter().map(J::str).collect())),
            ("stars", J::Arr(c.stars.iter().map(J::str).collect())),
            ("extra", from_serde(&c.extra)),
            ("live", J::Arr(live)),
            ("gapMin", J::int(HUB_GAP_MIN)),
            ("gapMax", J::int(HUB_GAP_MAX)),
        ])
    }

    fn account_ids(&self) -> Vec<String> {
        let conn = self.conn();
        conn.prepare("SELECT id FROM accounts ORDER BY created_at")
            .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default()
    }

    pub fn h_get_hub(&self) -> Resp {
        resp::json(200, &self.hub_view())
    }

    pub fn h_put_hub(&self, r: &Req) -> Resp {
        let Some(patch) = r.json().ok().as_ref().and_then(decode_patch) else {
            return resp::invalid_request();
        };
        let cur = self.hub_config();
        let next = match apply_patch(&cur, &patch, |id| self.load_account(id).is_some()) {
            Ok(c) => c,
            Err(e) => return api_error(&e),
        };
        if let Err(e) = self.save_hub(&next) {
            return resp::api_err(500, "DB", &sql_err(&e));
        }
        self.audit(
            "replyhub.update",
            "",
            &format!("{} ช่อง", next.channels.len()),
        );
        resp::json(200, &self.hub_view())
    }

    /// The body of a request that adds or edits a channel.
    fn channel_input(r: &Req) -> Option<AddChannelInput> {
        let v = r.json().ok()?;
        let mut err = false;
        let mut input = AddChannelInput::default();
        for (i, val) in Fields::of(&v, &["kind", "name", "handle", "owned"], &mut err).items {
            match i {
                0 => gojson::set_str(val, &mut input.kind, &mut err),
                1 => gojson::set_str(val, &mut input.name, &mut err),
                2 => gojson::set_str(val, &mut input.handle, &mut err),
                _ => gojson::set_bool(val, &mut input.owned, &mut err),
            }
        }
        (!err).then_some(input)
    }

    pub fn h_add_hub_channel(&self, r: &Req) -> Resp {
        let Some(input) = Self::channel_input(r) else {
            return resp::invalid_request();
        };
        let mut c = self.hub_config();
        let name = match plan_add_channel(&c, &input) {
            Err(e) => return api_error(&e),
            Ok(AddChannelPlan::App { name, handle }) => {
                let id = phang_core::new_id();
                if let Err(e) = self.conn().execute(
                    "INSERT INTO accounts(id,name,created_at) VALUES(?,?,?)",
                    params![id, name, phang_core::now_iso()],
                ) {
                    return resp::api_err(500, "DB", &sql_err(&e));
                }
                self.audit("account.create", &id, "จากหน้าตอบคอมเมนต์รวม");
                c.add_app_channel(&id, &handle);
                name
            }
            Ok(AddChannelPlan::External { name, handle }) => {
                c.add_external_channel(
                    &phang_core::new_id(),
                    &name,
                    &handle,
                    &phang_core::now_iso(),
                );
                name
            }
        };
        if let Err(e) = self.save_hub(&c) {
            return resp::api_err(500, "DB", &sql_err(&e));
        }
        self.audit("replyhub.channel.add", "", &name);
        resp::json(201, &self.hub_view())
    }

    /// New in the Rust engine: the Go one could only remove and add again.
    pub fn h_edit_hub_channel(&self, r: &Req) -> Resp {
        let Some(input) = Self::channel_input(r) else {
            return resp::invalid_request();
        };
        let mut c = self.hub_config();
        if let Err(e) = c.edit_external_channel(r.p(0), &input, &phang_core::new_id()) {
            return api_error(&e);
        }
        if let Err(e) = self.save_hub(&c) {
            return resp::api_err(500, "DB", &sql_err(&e));
        }
        self.audit("replyhub.channel.edit", r.p(0), &input.handle);
        resp::json(200, &self.hub_view())
    }

    pub fn h_remove_hub_channel(&self, id: &str) -> Resp {
        let mut c = self.hub_config();
        if let Err(e) = c.remove_external_channel(id) {
            return api_error(&e);
        }
        if let Err(e) = self.save_hub(&c) {
            return resp::api_err(500, "DB", &sql_err(&e));
        }
        resp::json(200, &self.hub_view())
    }

    pub fn h_test_hub(&self, r: &Req) -> Resp {
        let Ok(v) = r.json() else {
            return resp::invalid_request();
        };
        let mut err = false;
        let (mut script, mut comments, mut name, mut promo) =
            (None, String::new(), String::new(), None);
        let mut channel = String::new();
        let names = ["script", "comments", "name", "promoLines", "channel"];
        for (i, val) in Fields::of(&v, &names, &mut err).items {
            match i {
                0 => gojson::set_opt_str(val, &mut script, &mut err),
                1 => gojson::set_str(val, &mut comments, &mut err),
                2 => gojson::set_str(val, &mut name, &mut err),
                3 => gojson::set_opt_str(val, &mut promo, &mut err),
                _ => gojson::set_str(val, &mut channel, &mut err),
            }
        }
        if err {
            return resp::invalid_request();
        }
        let say = self.hub_config().say(&channel);
        let script = script.unwrap_or(say.script);
        let res = {
            let mut rng = lock(&self.rng);
            test_script(
                &script,
                &comments,
                &name,
                say.mention,
                promo.as_deref(),
                &mut rng,
            )
        };
        let rows: Vec<J> = res
            .results
            .iter()
            .map(|row| from_serde(row).sorted())
            .collect();
        let mut out = vec![
            ("results".to_string(), J::Arr(rows)),
            ("problems".to_string(), from_serde(&res.problems)),
            ("lineCount".to_string(), J::uint(res.line_count)),
        ];
        if let (Some(pp), Some(pc)) = (&res.promo_problems, res.promo_count) {
            out.push(("promoProblems".to_string(), from_serde(pp)));
            out.push(("promoCount".to_string(), J::uint(pc)));
        }
        resp::json(200, &J::map(out))
    }

    /// The rooms the shared account covers, locked, in a stable order (Go `promoRooms` input).
    fn covered_rooms(&self) -> (HubCfg, Vec<Arc<Room>>) {
        let cfg = self.hub_config();
        let mut list = self.room_list();
        list.sort_by_key(|r| r.lock().hub.session_id.clone());
        let list = list
            .into_iter()
            .filter(|rm| {
                let acct = rm.lock().hub.account_id.clone();
                self.hub_for(&acct).1.is_some()
            })
            .collect();
        (cfg, list)
    }

    /// Go `promoTick` (every 5 s).
    pub fn promo_tick(&self) {
        let (cfg, rooms) = self.covered_rooms();
        let mut guards: Vec<_> = rooms.iter().map(|r| r.lock()).collect();
        let rep = promo_tick(&cfg, guards.iter_mut().map(|g| &mut g.hub), Instant::now());
        for i in rep.posted {
            add_last_reply_line(&mut guards[i]);
        }
    }

    /// Body `{"channel": id}` = only in that channel's live.
    pub fn h_promo_now(&self, r: &Req) -> Resp {
        let (cfg, mut rooms) = self.covered_rooms();
        if let Ok(v) = r.json() {
            let (mut channel, mut err) = (String::new(), false);
            for (_, val) in Fields::of(&v, &["channel"], &mut err).items {
                gojson::set_str(val, &mut channel, &mut err);
            }
            if err {
                return resp::invalid_request();
            }
            rooms.retain(|rm| channel.is_empty() || rm.lock().hub.account_id == channel);
        }
        let mut guards: Vec<_> = rooms.iter().map(|r| r.lock()).collect();
        let res = promo_now(&cfg, guards.iter_mut().map(|g| &mut g.hub), Instant::now());
        if let Ok(o) = &res {
            for &i in &o.posted {
                add_last_reply_line(&mut guards[i]);
            }
        }
        drop(guards);
        match promo_now_response(res) {
            Err(e) => api_error(&e),
            Ok(o) => resp::json(
                200,
                &J::map([("sent", J::uint(o.sent)), ("waiting", J::uint(o.waiting))]),
            ),
        }
    }

    /// Start the announcement timer (Go `startPromoLoop`: a ticker, first tick after 5 s).
    pub fn start_promo_loop(self: &Arc<Self>) {
        let me = Arc::clone(self);
        self.rt.spawn(async move {
            let mut t =
                tokio::time::interval_at(tokio::time::Instant::now() + PROMO_TICK, PROMO_TICK);
            loop {
                t.tick().await;
                let a = Arc::clone(&me);
                let _ = tokio::task::spawn_blocking(move || a.promo_tick()).await;
            }
        });
    }
}

/// The shop chat line for the reply a promo step just queued (last in the outbox).
fn add_last_reply_line(st: &mut RoomInner) {
    if let Some(item) = st.hub.outbox.last().cloned() {
        st.add_reply_line(&item);
    }
}
