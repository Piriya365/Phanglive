//! Hub settings (`hubCfg`, stored as JSON in setting "reply_hub") and the pure parts of the
//! settings handlers: `hubConfig` (load + defaults), `hPutHub` (patch + validation),
//! `hAddHubChannel` / `hRemoveHubChannel` (outside channels).
//!
//! Anything that needs the database (does this account exist? create an account) is passed in by
//! the caller; nothing here touches storage or TikTok.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::promo::{PROMO_EVERY_MAX_CEIL, PROMO_EVERY_MIN_FLOOR, PromoCfg, parse_promo_lines};
use crate::script::{HUB_SCRIPT_BYTES, parse_reply_script};
use crate::text::{is_valid_handle, truncate};

/// `hubGapDefault`: seconds between two comments from the shared account (any live), estimated.
pub const HUB_GAP_DEFAULT: i64 = 6;
/// `hubGapMin` (estimated).
pub const HUB_GAP_MIN: i64 = 3;
/// `hubGapMax` (estimated).
pub const HUB_GAP_MAX: i64 = 120;
/// `extPrefix`: ids of outside channels (lives that air from somewhere else).
pub const EXT_PREFIX: &str = "x-";
/// Most outside channels the seller can add.
pub const HUB_EXTRA_MAX: usize = 20;

/// `isExtID`.
pub fn is_ext_id(id: &str) -> bool {
    id.starts_with(EXT_PREFIX)
}

/// Go `json.Unmarshal` into an existing value skips a field whose JSON is `null` or of the wrong
/// type and keeps decoding the rest. This mirrors that per field: anything that doesn't fit gives
/// the field's zero value (the defaults that differ from zero are restored by `normalize`).
pub(crate) fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

/// A request field Go decodes into a plain value: `null` leaves it zero, a wrong type is an error.
fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// `apiErr(w, status, code, message)` as a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    fn bad(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(400, code, message)
    }

    /// The JSON body Go writes: `{"error":{"code":…,"message":…}}`.
    pub fn body(&self) -> serde_json::Value {
        serde_json::json!({"error": {"code": self.code, "message": self.message}})
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}: {}", self.status, self.code, self.message)
    }
}

impl std::error::Error for ApiError {}

/// `INVALID_REQUEST` for a body that is not the expected JSON.
pub fn invalid_request() -> ApiError {
    ApiError::bad("INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
}

const MSG_INVALID_HANDLE: &str = "ชื่อ @ บน TikTok ใช้ได้เฉพาะ a-z 0-9 _ . (ไม่เกิน 30 ตัว)";

/// `hubExtra`: the seller's own channel that goes live from somewhere else, added by @name.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HubExtra {
    #[serde(default, deserialize_with = "lenient")]
    pub id: String,
    #[serde(default, deserialize_with = "lenient")]
    pub name: String,
    #[serde(default, deserialize_with = "lenient")]
    pub handle: String,
    #[serde(rename = "addedAt", default, deserialize_with = "lenient")]
    pub added_at: String,
}

/// What the shop says in the lives of one channel: the timed messages and the answers to words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Say {
    #[serde(default, deserialize_with = "lenient")]
    pub promo: PromoCfg,
    #[serde(default, deserialize_with = "lenient")]
    pub script: String,
    #[serde(default, deserialize_with = "lenient")]
    pub mention: bool,
    #[serde(rename = "noReplies", default, deserialize_with = "lenient")]
    pub no_replies: bool,
}

impl Default for Say {
    /// Says nothing.
    fn default() -> Self {
        let mut promo = PromoCfg::default();
        promo.normalize();
        Self {
            promo,
            script: String::new(),
            mention: false,
            no_replies: false,
        }
    }
}

/// `hubCfg`. Field names and order follow the Go JSON tags, so a saved setting reads the same in
/// both engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubCfg {
    #[serde(default, deserialize_with = "lenient")]
    pub enabled: bool,
    #[serde(rename = "accountId", default, deserialize_with = "lenient")]
    pub account_id: String,
    #[serde(default, deserialize_with = "lenient")]
    pub channels: Vec<String>,
    #[serde(rename = "gapSeconds", default, deserialize_with = "lenient")]
    pub gap_seconds: i64,
    #[serde(default, deserialize_with = "lenient")]
    pub mention: bool,
    #[serde(default, deserialize_with = "lenient")]
    pub script: String,
    /// TikTok @name of a chosen live whose account in this app doesn't know it yet.
    /// A sorted map, so it is written in the same key order as Go's `encoding/json`.
    #[serde(default, deserialize_with = "lenient")]
    pub handles: BTreeMap<String, String>,
    /// The seller's own channels that go live from somewhere else.
    #[serde(default, deserialize_with = "lenient")]
    pub extra: Vec<HubExtra>,
    #[serde(default, deserialize_with = "lenient")]
    pub promo: PromoCfg,
    /// Turns off answering comments from the script (announcements only).
    #[serde(rename = "noReplies", default, deserialize_with = "lenient")]
    pub no_replies: bool,
    /// Channel id → name of the picture the seller picked for it (drawn by the UI).
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub icons: BTreeMap<String, String>,
    /// Channel ids in the order the seller put them; channels not in it come after.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub order: Vec<String>,
    /// Channel ids the seller gave a star: shown before the others.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub stars: Vec<String>,
    /// Channel id → what is said there. A channel not in it still says what was set for every
    /// channel together (`promo`, `script`, `mention`, `no_replies` above), as it was before each
    /// channel had its own.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub own: BTreeMap<String, Say>,
}

impl Default for HubCfg {
    /// The `hubConfig` starting value before the stored JSON is read, already normalized.
    fn default() -> Self {
        let mut c = Self {
            enabled: false,
            account_id: String::new(),
            channels: Vec::new(),
            gap_seconds: HUB_GAP_DEFAULT,
            mention: false,
            script: String::new(),
            handles: BTreeMap::new(),
            extra: Vec::new(),
            promo: PromoCfg::default(),
            no_replies: false,
            icons: BTreeMap::new(),
            order: Vec::new(),
            stars: Vec::new(),
            own: BTreeMap::new(),
        };
        c.normalize();
        c
    }
}

impl HubCfg {
    /// `hubConfig`: reads the stored setting ("" or `None` = never saved). Unreadable JSON gives
    /// the defaults, like Go ignoring the Unmarshal error. Always normalized.
    pub fn from_stored(js: Option<&str>) -> Self {
        let js = js.unwrap_or("");
        if js.is_empty() {
            return Self::default();
        }
        let mut c = match serde_json::from_str::<serde_json::Value>(js) {
            Ok(v) if v.is_object() => serde_json::from_value(v).unwrap_or_default(),
            _ => Self::default(),
        };
        c.normalize();
        c
    }

    /// The JSON Go's `saveHub` stores.
    pub fn to_stored(&self) -> String {
        serde_json::to_string(self).expect("hub config serializes")
    }

    /// The defaults `hubConfig` applies after reading: announcements fixed/sequence with a valid
    /// interval, and a gap inside 3..=120 s (else 6 s).
    pub fn normalize(&mut self) {
        self.promo.normalize();
        for s in self.own.values_mut() {
            s.promo.normalize();
        }
        if self.gap_seconds < HUB_GAP_MIN || self.gap_seconds > HUB_GAP_MAX {
            self.gap_seconds = HUB_GAP_DEFAULT;
        }
    }

    /// `hubCfg.extra`: the outside channel with this id.
    pub fn extra(&self, id: &str) -> Option<&HubExtra> {
        self.extra.iter().find(|x| x.id == id)
    }

    /// What was set for every channel together.
    fn shared(&self) -> Say {
        Say {
            promo: self.promo.clone(),
            script: self.script.clone(),
            mention: self.mention,
            no_replies: self.no_replies,
        }
    }

    /// What is said in the lives of this channel.
    pub fn say(&self, id: &str) -> Say {
        self.own.get(id).cloned().unwrap_or_else(|| self.shared())
    }

    /// A new channel says nothing until the seller decides so.
    fn start_silent(&mut self, id: &str) {
        if !self.promo.lines.is_empty() || !self.script.is_empty() {
            self.own.insert(id.to_string(), Say::default());
        }
    }

    /// Sorts channels as the seller sees them: stars first, then their order, then the rest.
    pub fn rank(&self, id: &str) -> (bool, usize) {
        let at = self.order.iter().position(|x| x == id);
        (
            !self.stars.iter().any(|x| x == id),
            at.unwrap_or(usize::MAX),
        )
    }

    /// The config part of `hubFor`: the hub is on, has an account, and this channel is chosen.
    /// The server must also check that the hub account exists and is signed in to TikTok
    /// (`HasCookie`) before treating the channel as covered.
    pub fn covers(&self, account_id: &str) -> bool {
        self.enabled && !self.account_id.is_empty() && self.channels.iter().any(|c| c == account_id)
    }
}

/// The `promo` part of the `PUT /api/reply-hub` body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PromoPatch {
    pub enabled: Option<bool>,
    pub lines: Option<String>,
    #[serde(rename = "everyMin")]
    pub every_min: Option<i64>,
    #[serde(rename = "everyMax")]
    pub every_max: Option<i64>,
    pub mode: Option<String>,
    pub order: Option<String>,
}

/// The `PUT /api/reply-hub` body: every field optional; absent or null = unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct HubPatch {
    pub enabled: Option<bool>,
    #[serde(rename = "accountId")]
    pub account_id: Option<String>,
    pub channels: Option<Vec<String>>,
    #[serde(rename = "gapSeconds")]
    pub gap_seconds: Option<i64>,
    pub mention: Option<bool>,
    pub script: Option<String>,
    /// Channel id → TikTok @name ("" or null = forget it).
    pub handles: Option<BTreeMap<String, Option<String>>>,
    #[serde(rename = "noReplies")]
    pub no_replies: Option<bool>,
    pub promo: Option<PromoPatch>,
    /// Channel id → picture name ("" or null = none).
    pub icons: Option<BTreeMap<String, Option<String>>>,
    /// The whole list of channel ids, in order.
    pub order: Option<Vec<String>>,
    /// The whole list of channels with a star.
    pub stars: Option<Vec<String>>,
    /// The channels that `promo`, `script`, `mention` and `noReplies` are for; absent = every
    /// channel without its own.
    #[serde(rename = "for")]
    pub only: Option<Vec<String>>,
}

impl HubPatch {
    /// Applies the parts about what is said. The first problem stops it.
    fn change_replies(&self, c: &mut Say) -> Result<(), ApiError> {
        if let Some(m) = self.mention {
            c.mention = m;
        }
        if let Some(script) = &self.script {
            if script.len() > HUB_SCRIPT_BYTES {
                return Err(ApiError::bad("TOO_LONG", "สคริปยาวเกินไป"));
            }
            let (_, probs) = parse_reply_script(script);
            if let Some(first) = probs.first() {
                return Err(ApiError::bad(
                    "SCRIPT_PROBLEMS",
                    format!("สคริปบรรทัด {}: {}", first.line, first.message),
                ));
            }
            c.script.clone_from(script);
        }
        Ok(())
    }

    fn change_promo(&self, c: &mut Say) -> Result<(), ApiError> {
        if let Some(v) = self.no_replies {
            c.no_replies = v;
        }
        if let Some(p) = &self.promo {
            if let Some(lines) = &p.lines {
                if lines.len() > HUB_SCRIPT_BYTES {
                    return Err(ApiError::bad("TOO_LONG", "สคริปคอมเมนต์ยาวเกินไป"));
                }
                let (_, probs) = parse_promo_lines(lines);
                if let Some(first) = probs.first() {
                    return Err(ApiError::bad(
                        "PROMO_PROBLEMS",
                        format!("คอมเมนต์บรรทัด {}: {}", first.line, first.message),
                    ));
                }
                c.promo.lines = lines.clone();
            }
            // Current behaviour kept from Go: a missing everyMax falls back to the stored one, which
            // after normalize equals the stored everyMin, so raising only everyMin is refused.
            let mn = p.every_min.unwrap_or(c.promo.every_min);
            let mx = p.every_max.unwrap_or(c.promo.every_max);
            if mn < PROMO_EVERY_MIN_FLOOR || mx > PROMO_EVERY_MAX_CEIL || mx < mn {
                return Err(ApiError::bad(
                    "INVALID_EVERY",
                    format!(
                        "ตั้งเวลาคอมเมนต์ได้ทุก {PROMO_EVERY_MIN_FLOOR}–{PROMO_EVERY_MAX_CEIL} วินาที (ค่าแรกต้องไม่มากกว่าค่าหลัง)"
                    ),
                ));
            }
            c.promo.every_min = mn;
            c.promo.every_max = mx;
            if let Some(m) = &p.mode {
                c.promo.mode = m.clone();
            }
            if let Some(o) = &p.order {
                c.promo.order = o.clone();
            }
            c.promo.normalize();
            if let Some(e) = p.enabled {
                c.promo.enabled = e;
            }
        }
        Ok(())
    }
}

/// Reads the first JSON value of a request body like Go's `json.NewDecoder(r).Decode` (a body of
/// `null` = an empty patch; duplicate keys: the last one wins). Anything else → INVALID_REQUEST.
fn decode_body<T: DeserializeOwned + Default>(body: &str) -> Result<T, ApiError> {
    let v = serde_json::Deserializer::from_str(body)
        .into_iter::<serde_json::Value>()
        .next()
        .ok_or_else(invalid_request)?
        .map_err(|_| invalid_request())?;
    if v.is_null() {
        return Ok(T::default());
    }
    serde_json::from_value(v).map_err(|_| invalid_request())
}

impl HubPatch {
    /// Decodes a request body (INVALID_REQUEST "ข้อมูลไม่ถูกต้อง" when it doesn't fit).
    pub fn from_json(body: &str) -> Result<Self, ApiError> {
        decode_body(body)
    }
}

/// `hPutHub` without HTTP or storage: applies `patch` to the current (normalized) config and
/// returns the config to save, or the first error in Go's order. `account_exists` answers "is
/// this an account of this app?" (Go `loadAccount(id) == nil`).
pub fn apply_patch(
    current: &HubCfg,
    patch: &HubPatch,
    account_exists: impl Fn(&str) -> bool,
) -> Result<HubCfg, ApiError> {
    let mut c = current.clone();
    let mut says: Vec<(Option<&String>, Say)> = match &patch.only {
        None => vec![(None, c.shared())],
        Some(ids) => ids
            .iter()
            .filter(|id| c.extra(id).is_some() || account_exists(id))
            .map(|id| (Some(id), c.say(id)))
            .collect(),
    };
    if says.is_empty() {
        return Err(ApiError::new(404, "NOT_FOUND", "ไม่พบช่องนี้"));
    }
    for (_, say) in &mut says {
        patch.change_promo(say)?;
    }
    if let Some(id) = &patch.account_id {
        let id = id.trim();
        if !id.is_empty() && !account_exists(id) {
            return Err(ApiError::bad("ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้"));
        }
        c.account_id = id.to_string();
    }
    if let Some(chans) = &patch.channels {
        let mut out: Vec<String> = Vec::new();
        for id in chans {
            if id.is_empty() || out.contains(id) {
                continue;
            }
            let known = if is_ext_id(id) {
                c.extra(id).is_some()
            } else {
                account_exists(id) // only accounts of this app, or channels added on this screen
            };
            if known {
                out.push(id.clone());
            }
        }
        c.channels = out;
    }
    if let Some(g) = patch.gap_seconds {
        if !(HUB_GAP_MIN..=HUB_GAP_MAX).contains(&g) {
            return Err(ApiError::bad(
                "INVALID_GAP",
                format!("เว้นระยะได้ {HUB_GAP_MIN}–{HUB_GAP_MAX} วินาที"),
            ));
        }
        c.gap_seconds = g;
    }
    if let Some(handles) = &patch.handles {
        for (id, h) in handles {
            let h = h.as_deref().unwrap_or("").trim();
            let h = h.strip_prefix('@').unwrap_or(h);
            if h.is_empty() {
                c.handles.remove(id);
                continue;
            }
            if !is_valid_handle(h) {
                return Err(ApiError::bad("INVALID_HANDLE", MSG_INVALID_HANDLE));
            }
            if account_exists(id) {
                c.handles.insert(id.clone(), h.to_string());
            }
        }
    }
    if let Some(icons) = &patch.icons {
        for (id, name) in icons {
            let name = name.as_deref().unwrap_or("").trim();
            let simple = name.len() <= 20 && name.bytes().all(|b| b.is_ascii_lowercase());
            if name.is_empty() {
                c.icons.remove(id);
            } else if simple && (c.extra(id).is_some() || account_exists(id)) {
                c.icons.insert(id.clone(), name.to_string());
            }
        }
    }
    let known_ids = |c: &HubCfg, ids: &[String]| {
        let mut out: Vec<String> = Vec::new();
        for id in ids {
            if !out.contains(id) && (c.extra(id).is_some() || account_exists(id)) {
                out.push(id.clone());
            }
        }
        out
    };
    if let Some(ids) = &patch.order {
        c.order = known_ids(&c, ids);
    }
    if let Some(ids) = &patch.stars {
        c.stars = known_ids(&c, ids);
    }
    for (id, mut say) in says {
        patch.change_replies(&mut say)?;
        match id {
            Some(id) => {
                c.own.insert(id.clone(), say);
            }
            None => {
                c.promo = say.promo;
                c.script = say.script;
                c.mention = say.mention;
                c.no_replies = say.no_replies;
            }
        }
    }
    if let Some(e) = patch.enabled {
        c.enabled = e;
    }
    if c.enabled {
        if c.account_id.is_empty() {
            return Err(ApiError::bad("NO_ACCOUNT", "เลือกบัญชีตอบกลางก่อน"));
        }
        if c.channels.is_empty() {
            return Err(ApiError::bad("NO_CHANNELS", "เลือกอย่างน้อย 1 ช่องให้บัญชีนี้ตอบ"));
        }
        // Nothing to post is allowed (Go refused it with NOTHING_TO_POST): the shared account
        // then only watches, so the desktop app records the comments and takes snapshots.
    }
    Ok(c)
}

/// The `POST /api/reply-hub/channels` body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct AddChannelInput {
    #[serde(default, deserialize_with = "null_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub handle: String,
    #[serde(default, deserialize_with = "null_default")]
    pub owned: bool,
}

impl AddChannelInput {
    /// Decodes a request body (INVALID_REQUEST when it doesn't fit).
    pub fn from_json(body: &str) -> Result<Self, ApiError> {
        decode_body(body)
    }
}

/// What the server does next for a valid `AddChannelInput`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddChannelPlan {
    /// Create a new live account in this app named `name` (Go inserts into `accounts` and audits
    /// "account.create"), then call [`HubCfg::add_app_channel`] with its id and `handle`.
    App { name: String, handle: String },
    /// Call [`HubCfg::add_external_channel`].
    External { name: String, handle: String },
}

/// `hAddHubChannel` validation, in Go's order. Kind "app" = a new live account of this app;
/// kind "external" = the seller's own channel (or one they moderate) that airs elsewhere — the
/// seller must confirm `owned`, the shared account never comments in other people's lives.
pub fn plan_add_channel(cfg: &HubCfg, input: &AddChannelInput) -> Result<AddChannelPlan, ApiError> {
    let name = truncate(input.name.trim(), 60);
    let handle = input.handle.trim();
    let handle = handle.strip_prefix('@').unwrap_or(handle).to_string();
    if !handle.is_empty() && !is_valid_handle(&handle) {
        return Err(ApiError::bad("INVALID_HANDLE", MSG_INVALID_HANDLE));
    }
    match input.kind.as_str() {
        "app" => {
            if name.is_empty() {
                return Err(ApiError::bad("NO_NAME", "ตั้งชื่อช่องก่อน"));
            }
            Ok(AddChannelPlan::App { name, handle })
        }
        "external" => {
            if handle.is_empty() {
                return Err(ApiError::bad("NO_HANDLE", "ใส่ชื่อ @ ของช่องบน TikTok"));
            }
            if !input.owned {
                return Err(ApiError::bad(
                    "NOT_OWNED",
                    "เพิ่มได้เฉพาะช่องของคุณเอง หรือช่องที่คุณเป็นผู้ดูแล (moderator) — ติ๊กยืนยันก่อน",
                ));
            }
            // Handles passed `is_valid_handle` (ASCII), so Go's EqualFold is an ASCII compare.
            if cfg
                .extra
                .iter()
                .any(|x| x.handle.eq_ignore_ascii_case(&handle))
            {
                return Err(ApiError::bad(
                    "DUPLICATE",
                    format!("เพิ่มช่อง @{handle} ไว้แล้ว"),
                ));
            }
            if cfg.extra.len() >= HUB_EXTRA_MAX {
                return Err(ApiError::bad(
                    "TOO_MANY",
                    format!("เพิ่มช่องจากที่อื่นได้ไม่เกิน {HUB_EXTRA_MAX} ช่อง"),
                ));
            }
            let name = if name.is_empty() {
                format!("@{handle}")
            } else {
                name
            };
            Ok(AddChannelPlan::External { name, handle })
        }
        _ => Err(ApiError::bad("INVALID_KIND", "เลือกประเภทช่อง")),
    }
}

impl HubCfg {
    /// After the server created the new app account `id`: remember its @name (if given) and
    /// choose it.
    pub fn add_app_channel(&mut self, id: &str, handle: &str) {
        if !handle.is_empty() {
            self.handles.insert(id.to_string(), handle.to_string());
        }
        self.start_silent(id);
        self.channels.push(id.to_string());
    }

    /// Adds an outside channel with id `"x-" + new_id` (Go `extPrefix + newID()`), chooses it and
    /// returns the id. `added_at` is the RFC 3339 UTC time (Go `nowISO()`).
    pub fn add_external_channel(
        &mut self,
        new_id: &str,
        name: &str,
        handle: &str,
        added_at: &str,
    ) -> String {
        let id = format!("{EXT_PREFIX}{new_id}");
        self.extra.push(HubExtra {
            id: id.clone(),
            name: name.to_string(),
            handle: handle.to_string(),
            added_at: added_at.to_string(),
        });
        self.start_silent(&id);
        self.channels.push(id.clone());
        id
    }

    /// Renames an outside channel or gives it another @name, by the rules for adding one (another
    /// @name is another channel: it has to be confirmed as the seller's own again). It then also
    /// gets a new id, so that whatever runs for the old one stops as if it had been removed.
    pub fn edit_external_channel(
        &mut self,
        id: &str,
        input: &AddChannelInput,
        new_id: &str,
    ) -> Result<(), ApiError> {
        let Some(at) = self.extra.iter().position(|x| is_ext_id(id) && x.id == id) else {
            return Err(ApiError::new(404, "NOT_FOUND", "ไม่พบช่องนี้"));
        };
        let typed = input.handle.trim();
        let same = typed
            .strip_prefix('@')
            .unwrap_or(typed)
            .eq_ignore_ascii_case(&self.extra[at].handle);
        let mut others = self.clone();
        others.extra.remove(at);
        let input = AddChannelInput {
            kind: "external".into(),
            owned: input.owned || same,
            ..input.clone()
        };
        let (AddChannelPlan::App { name, handle } | AddChannelPlan::External { name, handle }) =
            plan_add_channel(&others, &input)?;
        if !same {
            let fresh = format!("{EXT_PREFIX}{new_id}");
            let lists = [&mut self.channels, &mut self.order, &mut self.stars];
            for c in lists.into_iter().flatten().filter(|c| *c == id) {
                c.clone_from(&fresh);
            }
            if let Some(icon) = self.icons.remove(id) {
                self.icons.insert(fresh.clone(), icon);
            }
            if let Some(say) = self.own.remove(id) {
                self.own.insert(fresh.clone(), say);
            }
            self.extra[at].id = fresh;
        }
        self.extra[at].name = name;
        self.extra[at].handle = handle;
        Ok(())
    }

    /// `hRemoveHubChannel`: removes an outside channel and un-chooses it; 404 NOT_FOUND for an id
    /// that is not an added outside channel.
    pub fn remove_external_channel(&mut self, id: &str) -> Result<(), ApiError> {
        if !is_ext_id(id) || self.extra(id).is_none() {
            return Err(ApiError::new(404, "NOT_FOUND", "ไม่พบช่องนี้"));
        }
        self.extra.retain(|x| x.id != id);
        for list in [&mut self.channels, &mut self.order, &mut self.stars] {
            list.retain(|c| c != id);
        }
        self.icons.remove(id);
        self.own.remove(id);
        Ok(())
    }
}
