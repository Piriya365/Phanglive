//! Tests beyond the Go suite: settings patch validation, promoNow / promoTick decisions, line
//! order wrap-around, outside channels, and reading a config saved by the Go engine.

use std::time::{Duration, Instant};

use phang_replyhub::*;

const GOOD_SCRIPT: &str = "ราคา = ดูในตะกร้าค่ะ";
const GOOD_PROMO: &str = "กดตะกร้าสีส้มได้เลยค่ะ\nมีโค้ดส่งฟรีค่ะ";

fn exists(id: &str) -> bool {
    matches!(id, "acc1" | "acc2" | "hub")
}

fn patch(js: &str) -> HubPatch {
    HubPatch::from_json(js).expect("patch decodes")
}

fn err_of(current: &HubCfg, js: &str) -> ApiError {
    apply_patch(current, &patch(js), exists).expect_err("must be refused")
}

fn assert_err(e: &ApiError, code: &str, msg: &str) {
    assert_eq!(e.status, 400, "{e}");
    assert_eq!(e.code, code, "{e}");
    assert_eq!(e.message, msg, "{e}");
}

// ---------- patch validation ----------

#[test]
fn patch_bad_body_is_invalid_request() {
    for body in [
        "",
        "{",
        r#"{"enabled":"yes"}"#,
        r#"{"gapSeconds":6.5}"#,
        "[1]",
    ] {
        let e = HubPatch::from_json(body).expect_err(body);
        assert_err(&e, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง");
    }
    // Go's Decoder reads only the first value; a null body is an empty patch.
    assert_eq!(HubPatch::from_json("null").unwrap(), HubPatch::default());
    assert_eq!(
        HubPatch::from_json(r#"{"mention":true} trailing"#)
            .unwrap()
            .mention,
        Some(true)
    );
}

#[test]
fn patch_promo_errors() {
    let c = HubCfg::default();
    let long = "ก".repeat(HUB_SCRIPT_BYTES / 3 + 1); // 3 bytes per Thai rune
    let e = err_of(
        &c,
        &serde_json::json!({"promo": {"lines": long}}).to_string(),
    );
    assert_err(&e, "TOO_LONG", "สคริปคอมเมนต์ยาวเกินไป");

    let e = err_of(&c, r#"{"promo":{"lines":"กดตะกร้าเลยค่ะ\nซื้อแล้วค่ะ ของดีมาก"}}"#);
    assert_err(
        &e,
        "PROMO_PROBLEMS",
        "คอมเมนต์บรรทัด 2: “ซื้อแล้ว” เป็นคำพูดของลูกค้า — คอมเมนต์ต้องพูดในนามร้าน ระบบไม่โพสต์คอมเมนต์ที่แกล้งเป็นลูกค้า (TikTok ถือเป็นการปั่นยอด และอาจแบนบัญชี)",
    );

    let every = "ตั้งเวลาคอมเมนต์ได้ทุก 30–3600 วินาที (ค่าแรกต้องไม่มากกว่าค่าหลัง)";
    for js in [
        r#"{"promo":{"everyMin":29,"everyMax":60}}"#,
        r#"{"promo":{"everyMin":60,"everyMax":3601}}"#,
        r#"{"promo":{"everyMin":90,"everyMax":60}}"#,
        // Current Go behaviour: everyMax falls back to the stored one (= stored everyMin, 120).
        r#"{"promo":{"everyMin":200}}"#,
    ] {
        assert_err(&err_of(&c, js), "INVALID_EVERY", every);
    }
}

#[test]
fn patch_promo_ok_normalizes() {
    let c = HubCfg::default();
    let out = apply_patch(
        &c,
        &patch(
            r#"{"promo":{"enabled":true,"lines":"กดตะกร้าค่ะ","everyMin":45,"everyMax":300,"mode":"random","order":"random"}}"#,
        ),
        exists,
    )
    .unwrap();
    assert!(out.promo.enabled);
    assert_eq!(out.promo.lines, "กดตะกร้าค่ะ");
    assert_eq!((out.promo.every_min, out.promo.every_max), (45, 45));
    assert_eq!(
        (out.promo.mode.as_str(), out.promo.order.as_str()),
        ("fixed", "sequence")
    );
    // Lowering only everyMin is accepted (max falls back to the stored 120).
    let out = apply_patch(&c, &patch(r#"{"promo":{"everyMin":60}}"#), exists).unwrap();
    assert_eq!((out.promo.every_min, out.promo.every_max), (60, 60));
}

#[test]
fn patch_account_gap_handle_script_errors() {
    let c = HubCfg::default();
    assert_err(
        &err_of(&c, r#"{"accountId":"nope"}"#),
        "ACCOUNT_NOT_FOUND",
        "ไม่พบบัญชีนี้",
    );
    for g in [2, 121, -1] {
        assert_err(
            &err_of(&c, &format!(r#"{{"gapSeconds":{g}}}"#)),
            "INVALID_GAP",
            "เว้นระยะได้ 3–120 วินาที",
        );
    }
    assert_err(
        &err_of(&c, r#"{"handles":{"acc1":"@ร้านค้า"}}"#),
        "INVALID_HANDLE",
        "ชื่อ @ บน TikTok ใช้ได้เฉพาะ a-z 0-9 _ . (ไม่เกิน 30 ตัว)",
    );
    let long = "ก".repeat(HUB_SCRIPT_BYTES / 3 + 1);
    assert_err(
        &err_of(&c, &serde_json::json!({ "script": long }).to_string()),
        "TOO_LONG",
        "สคริปยาวเกินไป",
    );
    assert_err(
        &err_of(&c, r#"{"script":"ราคา = ดูในตะกร้าค่ะ\nไม่มีคั่น"}"#),
        "SCRIPT_PROBLEMS",
        "สคริปบรรทัด 2: ไม่พบเครื่องหมาย = คั่นระหว่างคำที่ลูกค้าพิมพ์กับคำตอบ",
    );
}

#[test]
fn patch_enable_requirements() {
    let c = HubCfg::default();
    assert_err(
        &err_of(&c, r#"{"enabled":true}"#),
        "NO_ACCOUNT",
        "เลือกบัญชีตอบกลางก่อน",
    );
    assert_err(
        &err_of(&c, r#"{"enabled":true,"accountId":"hub"}"#),
        "NO_CHANNELS",
        "เลือกอย่างน้อย 1 ช่องให้บัญชีนี้ตอบ",
    );
    // Nothing to post: allowed (watch only — comments recorded, snapshots taken).
    let js = serde_json::json!({"enabled": true, "accountId": "hub", "channels": ["acc1"]});
    assert!(apply_patch(&c, &patch(&js.to_string()), exists).is_ok());
    let js = serde_json::json!({"enabled": true, "accountId": "hub", "channels": ["acc1"],
        "script": GOOD_SCRIPT, "noReplies": true, "promo": {"lines": GOOD_PROMO}});
    assert!(apply_patch(&c, &patch(&js.to_string()), exists).is_ok());
    // Replies or announcements.
    let js = serde_json::json!({"enabled": true, "accountId": "hub", "channels": ["acc1"], "script": GOOD_SCRIPT});
    assert!(apply_patch(&c, &patch(&js.to_string()), exists).is_ok());
    let js = serde_json::json!({"enabled": true, "accountId": "hub", "channels": ["acc1"],
        "noReplies": true, "promo": {"enabled": true, "lines": GOOD_PROMO}});
    assert!(apply_patch(&c, &patch(&js.to_string()), exists).is_ok());
}

#[test]
fn patch_channels_and_handles() {
    let mut c = HubCfg::default();
    c.add_external_channel("ab12", "ร้านสาขา", "shop_two", "2026-12-01T00:00:00Z");
    c.handles.insert("acc2".into(), "old_name".into());
    let out = apply_patch(
        &c,
        &patch(
            r#"{"accountId":"  hub ","channels":["acc1","","acc1","ghost","x-ab12","x-none","acc2"],
                "handles":{"acc1":" @shop.one ","acc2":"","ghost":"ghost_h"},"gapSeconds":10,"mention":true,"noReplies":true}"#,
        ),
        exists,
    )
    .unwrap();
    assert_eq!(out.account_id, "hub");
    assert_eq!(out.channels, vec!["acc1", "x-ab12", "acc2"]);
    assert_eq!(
        out.handles.get("acc1").map(String::as_str),
        Some("shop.one")
    );
    assert!(!out.handles.contains_key("acc2"), "empty handle forgets it");
    assert!(
        !out.handles.contains_key("ghost"),
        "only accounts of this app"
    );
    assert_eq!(out.gap_seconds, 10);
    assert!(out.mention && out.no_replies);
    // An empty accountId clears it.
    let out = apply_patch(&out, &patch(r#"{"accountId":""}"#), exists).unwrap();
    assert_eq!(out.account_id, "");
}

// ---------- outside channels ----------

#[test]
fn add_and_remove_channels() {
    let c = HubCfg::default();
    let input = |kind: &str, name: &str, handle: &str, owned: bool| AddChannelInput {
        kind: kind.into(),
        name: name.into(),
        handle: handle.into(),
        owned,
    };
    let code = |r: Result<AddChannelPlan, ApiError>| r.unwrap_err().code;
    assert_eq!(
        code(plan_add_channel(&c, &input("app", "x", "bad name", false))),
        "INVALID_HANDLE"
    );
    assert_eq!(
        code(plan_add_channel(&c, &input("app", "  ", "", false))),
        "NO_NAME"
    );
    assert_eq!(
        code(plan_add_channel(&c, &input("external", "", "", true))),
        "NO_HANDLE"
    );
    let e = plan_add_channel(&c, &input("external", "", "shop_x", false)).unwrap_err();
    assert_eq!(
        e.message,
        "เพิ่มได้เฉพาะช่องของคุณเอง หรือช่องที่คุณเป็นผู้ดูแล (moderator) — ติ๊กยืนยันก่อน"
    );
    assert_eq!(
        code(plan_add_channel(&c, &input("other", "a", "", true))),
        "INVALID_KIND"
    );

    assert_eq!(
        plan_add_channel(&c, &input("external", "", "@shop_x", true)).unwrap(),
        AddChannelPlan::External {
            name: "@shop_x".into(),
            handle: "shop_x".into()
        }
    );
    assert_eq!(
        plan_add_channel(&c, &input("app", "ร้านใหม่", "@new_shop", false)).unwrap(),
        AddChannelPlan::App {
            name: "ร้านใหม่".into(),
            handle: "new_shop".into()
        }
    );

    let mut c = HubCfg::default();
    for i in 0..HUB_EXTRA_MAX {
        let id = c.add_external_channel(&format!("{i:02}"), "n", &format!("shop_{i}"), "t");
        assert!(is_ext_id(&id));
    }
    let e = plan_add_channel(&c, &input("external", "", "SHOP_3", true)).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        ("DUPLICATE", "เพิ่มช่อง @SHOP_3 ไว้แล้ว")
    );
    let e = plan_add_channel(&c, &input("external", "", "shop_new", true)).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        ("TOO_MANY", "เพิ่มช่องจากที่อื่นได้ไม่เกิน 20 ช่อง")
    );

    c.remove_external_channel("x-03").unwrap();
    assert!(c.extra("x-03").is_none() && !c.channels.iter().any(|x| x == "x-03"));
    let e = c.remove_external_channel("x-03").unwrap_err();
    assert_eq!(
        (e.status, e.code, e.message.as_str()),
        (404, "NOT_FOUND", "ไม่พบช่องนี้")
    );
    assert_eq!(
        c.remove_external_channel("acc1").unwrap_err().code,
        "NOT_FOUND"
    );

    let mut c = HubCfg::default();
    c.add_app_channel("acc9", "shop_nine");
    assert_eq!(c.channels, vec!["acc9"]);
    assert_eq!(c.handles.get("acc9").map(String::as_str), Some("shop_nine"));
}

// ---------- announcements ----------

fn on_cfg(lines: &str) -> HubCfg {
    let mut c = HubCfg {
        enabled: true,
        account_id: "hub".into(),
        channels: vec!["acc1".into(), "acc2".into()],
        promo: PromoCfg {
            enabled: true,
            lines: lines.into(),
            every_min: 60,
            ..PromoCfg::default()
        },
        ..HubCfg::default()
    };
    c.normalize();
    c
}

fn room(account: &str, hub_seen: Option<Instant>) -> RoomState {
    let mut r = RoomState::new(format!("s-{account}"), account);
    r.hub_seen = hub_seen;
    r
}

#[test]
fn promo_now_not_enabled_and_no_script() {
    let t0 = Instant::now();
    let mut c = on_cfg(GOOD_PROMO);
    c.enabled = false;
    let mut rooms = [room("acc1", Some(t0))];
    let r = promo_now(&c, rooms.iter_mut(), t0);
    assert_eq!(
        r.clone().unwrap_err(),
        "เปิดสวิตช์ “ผู้ช่วย” มุมขวาบนก่อน ผู้ช่วยจึงจะเข้าห้องไลฟ์ได้"
    );
    let e = promo_now_response(r).unwrap_err();
    assert_eq!((e.status, e.code), (409, "NOT_READY"));

    // Only refused or comment lines → no script.
    let c = on_cfg("# โน้ต\nซื้อแล้วค่ะ");
    let r = promo_now(&c, rooms.iter_mut(), t0);
    assert_eq!(r.unwrap_err(), "ยังไม่มีข้อความให้ส่ง เพิ่มข้อความใน “ตั้งค่าช่อง” ก่อน");
    assert!(rooms[0].outbox.is_empty());
}

#[test]
fn promo_now_works_with_timer_off_and_counts() {
    let t0 = Instant::now();
    let mut c = on_cfg(GOOD_PROMO);
    c.promo.enabled = false; // the button works whether or not the timer is on
    let now = t0 + Duration::from_secs(100);
    let mut waiting_room = room("acc2", Some(now - Duration::from_secs(5)));
    waiting_room.enqueue_reply("โปรเก่า", "promo");
    let mut rooms = [
        room("acc1", Some(now - Duration::from_secs(30))), // exactly 30 s: still on air
        waiting_room,
        room("acc1", Some(now - Duration::from_secs(31))), // stale page: not on air
        room("acc1", None),                                // page never came up
    ];
    rooms[2].promo_next = Some(now);
    let out = promo_now(&c, rooms.iter_mut(), now).unwrap();
    assert_eq!((out.sent, out.waiting), (1, 1));
    assert_eq!(out.posted, vec![0]);
    assert_eq!(rooms[0].outbox[0].text, "กดตะกร้าสีส้มได้เลยค่ะ");
    assert_eq!(rooms[0].outbox[0].source, "promo");
    assert_eq!(rooms[0].promo_next, Some(now + Duration::from_secs(60)));
    assert_eq!(rooms[1].outbox.len(), 1, "never stacks two");
    assert_eq!(rooms[2].promo_next, None, "off air stops counting");
    let body = serde_json::to_value(promo_now_response(Ok(out)).unwrap()).unwrap();
    assert_eq!(body, serde_json::json!({"sent": 1, "waiting": 1}));
}

#[test]
fn promo_now_nothing_on_air() {
    let t0 = Instant::now();
    let c = on_cfg(GOOD_PROMO);
    let mut rooms = [room("acc1", None)];
    let out = promo_now(&c, rooms.iter_mut(), t0).unwrap();
    assert_eq!((out.sent, out.waiting), (0, 0));
    let e = promo_now_response(Ok(out)).unwrap_err();
    assert_eq!((e.status, e.code), (409, "NO_LIVE"));
    assert_eq!(
        e.message,
        "ยังไม่มีช่องที่เลือกไว้กำลังไลฟ์ (หรือบัญชีคอมเมนต์ยังเข้าห้องไม่ได้)"
    );
    let empty: [RoomState; 0] = [];
    let mut empty = empty;
    let out = promo_now(&c, empty.iter_mut(), t0).unwrap();
    assert_eq!((out.sent, out.waiting), (0, 0));
}

#[test]
fn promo_own_channel_uses_its_own_page() {
    // The hub account announcing in its own live counts its own helper page, not hub_seen.
    let t0 = Instant::now();
    let c = on_cfg(GOOD_PROMO);
    let mut own = RoomState::new("s1", "hub");
    own.hub_seen = Some(t0); // ignored for the own channel
    let mut rooms = [own];
    assert_eq!(promo_now(&c, rooms.iter_mut(), t0).unwrap().sent, 0);
    rooms[0].keeper_seen = Some(t0);
    assert_eq!(promo_now(&c, rooms.iter_mut(), t0).unwrap().sent, 1);
}

#[test]
fn promo_tick_timer() {
    let t0 = Instant::now();
    let c = on_cfg(GOOD_PROMO);
    let mut rooms = [room("acc1", Some(t0))];

    // First tick on air: starts counting, posts nothing.
    let rep = promo_tick(&c, rooms.iter_mut(), t0);
    assert_eq!(rep.started, vec![0]);
    assert!(rep.posted.is_empty() && rooms[0].outbox.is_empty());
    assert_eq!(promo_next_in(rooms[0].promo_next, t0), 60);

    // Not yet due.
    let t = t0 + Duration::from_secs(59);
    rooms[0].hub_seen = Some(t);
    assert_eq!(
        promo_tick(&c, rooms.iter_mut(), t),
        PromoTickReport::default()
    );

    // Due: the first line goes out and the timer restarts.
    let t = t0 + Duration::from_secs(60);
    rooms[0].hub_seen = Some(t);
    assert_eq!(promo_tick(&c, rooms.iter_mut(), t).posted, vec![0]);
    assert_eq!(rooms[0].outbox.len(), 1);
    assert_eq!(rooms[0].promo_next, Some(t + Duration::from_secs(60)));

    // Due again, but the last one is still waiting in the outbox → skip.
    let t2 = t + Duration::from_secs(61);
    rooms[0].hub_seen = Some(t2);
    assert!(promo_tick(&c, rooms.iter_mut(), t2).posted.is_empty());
    assert_eq!(promo_next_in(rooms[0].promo_next, t2), 0);

    // Once sent, the next tick posts line 2.
    rooms[0].outbox.clear();
    assert_eq!(promo_tick(&c, rooms.iter_mut(), t2).posted, vec![0]);
    assert_eq!(rooms[0].outbox[0].text, "มีโค้ดส่งฟรีค่ะ");

    // Page gone for > 30 s: timer stops; when back on air it starts afresh.
    let t3 = t2 + Duration::from_secs(31);
    rooms[0].outbox.clear();
    promo_tick(&c, rooms.iter_mut(), t3);
    assert_eq!(rooms[0].promo_next, None);
    assert_eq!(promo_next_in(rooms[0].promo_next, t3), -1);
    rooms[0].hub_seen = Some(t3);
    assert_eq!(promo_tick(&c, rooms.iter_mut(), t3).started, vec![0]);
}

#[test]
fn promo_tick_does_nothing_when_off() {
    let t0 = Instant::now();
    for c in [
        {
            let mut c = on_cfg(GOOD_PROMO);
            c.enabled = false;
            c
        },
        {
            let mut c = on_cfg(GOOD_PROMO);
            c.promo.enabled = false;
            c
        },
        on_cfg("# ไม่มีบรรทัด"),
    ] {
        // Off: not even the stale-page reset happens (Go returns before promoRooms).
        let mut rooms = [room("acc1", None)];
        rooms[0].promo_next = Some(t0);
        assert_eq!(
            promo_tick(&c, rooms.iter_mut(), t0),
            PromoTickReport::default()
        );
        assert_eq!(rooms[0].promo_next, Some(t0));
    }
}

#[test]
fn promo_order_wraps_around() {
    let t0 = Instant::now();
    let lines: Vec<String> = ["1", "2", "3", "4", "5"].map(String::from).to_vec();
    let c = on_cfg("x");
    let mut rm = RoomState::default();
    let mut got = Vec::new();
    for i in 0..12 {
        rm.post_next_promo(&lines, &c.promo, t0).unwrap();
        got.push(rm.outbox.pop().unwrap().text);
        assert_eq!(rm.promo_last, i % 5);
    }
    assert_eq!(got.concat(), "123451234512");
    assert_eq!(rm.promo_count, 12);
    // A shorter script after an edit keeps counting from where it is.
    let short: Vec<String> = vec!["a".into(), "b".into()];
    rm.post_next_promo(&short, &c.promo, t0).unwrap();
    assert_eq!(rm.outbox.pop().unwrap().text, "a"); // 12 % 2
    assert!(rm.post_next_promo(&[], &c.promo, t0).is_none());
    assert_eq!(rm.promo_count, 13);
}

#[test]
fn enqueue_reply_cuts_and_remembers() {
    let mut rm = RoomState::default();
    let item = rm
        .enqueue_reply(&format!("  {}  ", "ก".repeat(200)), "hub")
        .clone();
    assert_eq!(item.kind, "reply");
    assert!(item.id.starts_with('r') && item.id.len() == 25);
    assert_eq!(item.text.chars().count(), REPLY_MAX_RUNES + 1);
    for i in 0..60 {
        rm.enqueue_reply(&format!("ABC {i}"), "hub");
    }
    assert_eq!(rm.sent_texts.len(), 50);
    assert_eq!(rm.sent_texts.last().unwrap(), "abc 59");
    assert_eq!(rm.pending_replies(), 61);
    assert!(!rm.has_pending_promo());
}

// ---------- config saved by the Go engine ----------

/// Produced by Go `json.Marshal(hubCfg{...})` (backend struct tags), checked with `go run`.
const GO_SAVED: &str = r#"{"enabled":true,"accountId":"a1b2","channels":["a1b2","x-9f8e"],"gapSeconds":8,"mention":true,"script":"ราคา, กี่บาท = ดูในตะกร้าค่ะ {name} | กดตะกร้าค่ะ\nสวัสดี = หวัดดีค่ะ","handles":{"a1b2":"shop.a","zz":"shop_z"},"extra":[{"id":"x-9f8e","name":"ร้านสาขา 2","handle":"shop_two","addedAt":"2026-12-01T03:04:05Z"}],"promo":{"enabled":true,"lines":"🔥 โปรพิเศษ กดตะกร้าสีส้มค่ะ\nมีโค้ดส่งฟรีค่ะ","everyMin":90,"everyMax":90,"mode":"fixed","order":"sequence"},"noReplies":false}"#;

#[test]
fn serde_round_trip_go_saved() {
    let c = HubCfg::from_stored(Some(GO_SAVED));
    assert!(c.enabled && c.mention && !c.no_replies);
    assert_eq!(c.account_id, "a1b2");
    assert_eq!(c.channels, vec!["a1b2", "x-9f8e"]);
    assert_eq!(c.gap_seconds, 8);
    assert_eq!(c.extra("x-9f8e").unwrap().name, "ร้านสาขา 2");
    assert_eq!(c.extra[0].added_at, "2026-12-01T03:04:05Z");
    assert_eq!(c.promo.every_min, 90);
    assert!(c.covers("x-9f8e") && !c.covers("other"));
    // Written back byte for byte like Go writes it.
    assert_eq!(c.to_stored(), GO_SAVED);
    assert_eq!(HubCfg::from_stored(Some(&c.to_stored())), c);
}

#[test]
fn serde_older_save_random_mode_normalizes() {
    let old = r#"{"enabled":false,"accountId":"","channels":null,"gapSeconds":500,"mention":false,"script":"","handles":null,"extra":null,"promo":{"enabled":true,"lines":"กดตะกร้าค่ะ","everyMin":45,"everyMax":300,"mode":"random","order":"random"}}"#;
    let c = HubCfg::from_stored(Some(old));
    assert_eq!(c.promo.mode, "fixed");
    assert_eq!(c.promo.order, "sequence");
    assert_eq!((c.promo.every_min, c.promo.every_max), (45, 45));
    assert_eq!(promo_delay(&c.promo), Duration::from_secs(45));
    assert_eq!(c.gap_seconds, HUB_GAP_DEFAULT, "out of range → default");
    assert!(c.channels.is_empty() && c.handles.is_empty() && c.extra.is_empty());
    assert!(!c.no_replies, "missing noReplies (older save) = false");
    let js: serde_json::Value = serde_json::from_str(&c.to_stored()).unwrap();
    assert_eq!(js["channels"], serde_json::json!([]));
    assert_eq!(js["handles"], serde_json::json!({}));
    assert_eq!(js["promo"]["mode"], "fixed");

    let c = HubCfg::from_stored(Some(r#"{"promo":{"everyMin":5000,"mode":"random"}}"#));
    assert_eq!(
        (c.promo.every_min, c.promo.every_max),
        (PROMO_DEFAULT_MIN, PROMO_DEFAULT_MIN)
    );
}

#[test]
fn serde_defaults_and_bad_saves() {
    let d = HubCfg::from_stored(None);
    assert_eq!(d, HubCfg::from_stored(Some("")));
    assert_eq!(d.gap_seconds, 6);
    assert_eq!((d.promo.every_min, d.promo.mode.as_str()), (120, "fixed"));
    assert_eq!(HubCfg::from_stored(Some("{not json")), d);
    assert_eq!(HubCfg::from_stored(Some("[]")), d);
    assert_eq!(HubCfg::from_stored(Some(r#"{"enabled":true} x"#)), d);
    // Like Go (checked with go run): a field of the wrong type is skipped, the rest is kept.
    let c = HubCfg::from_stored(Some(
        r#"{"enabled":"yes","accountId":"a1","gapSeconds":7,"channels":null,"promo":{"everyMin":"x","lines":"l"}}"#,
    ));
    assert!(!c.enabled);
    assert_eq!(c.account_id, "a1");
    assert_eq!(c.gap_seconds, 7);
    assert_eq!(c.promo.lines, "l");
    assert_eq!(c.promo.every_min, 120);
}

// ---------- the test box ----------

#[test]
fn test_script_box() {
    let mut rng = fastrand::Rng::with_seed(7);
    let res = test_script(
        "ราคา = ราคาในตะกร้าค่ะ {name}\nสวัสดี = หวัดดีค่ะ",
        "ราคาเท่าไหร่\n\nราคาในตะกร้าค่ะ ลูกค้า\nขอบคุณ\nสวัสดีจ้า",
        " ",
        true,
        Some("กดตะกร้าค่ะ\nได้ของแล้วค่ะ"),
        &mut rng,
    );
    assert_eq!(res.line_count, 2);
    assert_eq!(res.results.len(), 4);
    assert_eq!(res.results[0].reply.as_deref(), Some("ราคาในตะกร้าค่ะ ลูกค้า"));
    assert_eq!(res.results[0].line, Some(1));
    assert_eq!(
        res.results[1].skipped.as_deref(),
        Some("เป็นคำตอบของร้านเอง — ไม่ตอบซ้ำ")
    );
    assert_eq!(res.results[2].keyword, None);
    assert_eq!(res.results[3].reply.as_deref(), Some("@ลูกค้า หวัดดีค่ะ"));
    assert_eq!(res.promo_count, Some(1));
    assert_eq!(res.promo_problems.as_ref().unwrap()[0].line, 2);
    let js = serde_json::to_value(&res).unwrap();
    assert_eq!(js["results"][2], serde_json::json!({"comment": "ขอบคุณ"}));
    assert_eq!(js["lineCount"], 2);

    let many = "ราคา\n".repeat(80);
    assert_eq!(
        test_script("", &many, "", false, None, &mut rng)
            .results
            .len(),
        50
    );
}

#[test]
fn editing_an_outside_channel() {
    let mut c = HubCfg::default();
    let one = c.add_external_channel("01", "หนึ่ง", "shop_one", "t");
    let two = c.add_external_channel("02", "สอง", "shop_two", "t");
    let input = |name: &str, handle: &str, owned| AddChannelInput {
        name: name.into(),
        handle: handle.into(),
        owned,
        ..Default::default()
    };
    // A new name only: the same channel, nothing to confirm.
    c.edit_external_channel(&one, &input("ใหม่", "@Shop_One", false), "03")
        .unwrap();
    assert_eq!(
        (c.extra[0].id.as_str(), c.extra[0].name.as_str()),
        (one.as_str(), "ใหม่")
    );
    // Another @name: confirmed again, not one that is there already, and a new id in its place.
    for (i, code) in [
        (input("", "other", false), "NOT_OWNED"),
        (input("", "SHOP_TWO", true), "DUPLICATE"),
        (input("", "", true), "NO_HANDLE"),
    ] {
        assert_eq!(
            c.edit_external_channel(&one, &i, "03").unwrap_err().code,
            code
        );
    }
    c.edit_external_channel(&one, &input("", "@other", true), "03")
        .unwrap();
    assert_eq!(c.channels, ["x-03", two.as_str()]);
    assert_eq!(
        (c.extra[0].id.as_str(), c.extra[0].handle.as_str()),
        ("x-03", "other")
    );
    assert_eq!(
        c.edit_external_channel("acc1", &input("", "a1", true), "04")
            .unwrap_err()
            .code,
        "NOT_FOUND"
    );
}

#[test]
fn channel_pictures_follow_the_channel() {
    let mut c = HubCfg::default();
    let id = c.add_external_channel("1", "ร้าน", "shop_one", "");
    let patch = |v: serde_json::Value| HubPatch::from_json(&v.to_string()).unwrap();
    let p =
        patch(serde_json::json!({"icons": {id.clone(): "shirt", "ghost": "box", "acc1": "<b>"}}));
    let c2 = apply_patch(&c, &p, |x| x == "acc1").unwrap();
    assert_eq!(
        c2.icons.len(),
        1,
        "unknown channels and odd names are dropped"
    );
    assert_eq!(
        HubCfg::from_stored(Some(&c2.to_stored())).icons[&id],
        "shirt"
    );
    assert!(
        !c.to_stored().contains("icons"),
        "nothing picked: saved as before"
    );

    let mut c3 = c2.clone();
    let input = AddChannelInput {
        handle: "shop_two".into(),
        owned: true,
        ..Default::default()
    };
    c3.edit_external_channel(&id, &input, "2").unwrap();
    assert_eq!(
        c3.icons["x-2"], "shirt",
        "kept when the channel gets another @name"
    );
    c3.remove_external_channel("x-2").unwrap();
    assert!(c3.icons.is_empty());
    let none = apply_patch(&c2, &patch(serde_json::json!({"icons": {id: ""}})), |_| {
        false
    })
    .unwrap();
    assert!(none.icons.is_empty());
}

#[test]
fn order_and_stars_follow_the_channel() {
    let mut c = HubCfg::default();
    let a = c.add_external_channel("1", "ก", "shop_one", "");
    let b = c.add_external_channel("2", "ข", "shop_two", "");
    assert!(
        !c.to_stored().contains("order\":["),
        "nothing set: saved as before"
    );
    let p = HubPatch::from_json(
        &serde_json::json!({"order": [b, a, "ghost", b], "stars": [a, "ghost"]}).to_string(),
    )
    .unwrap();
    let mut c = apply_patch(&c, &p, |x| x == "acc1").unwrap();
    assert_eq!(c.order, [b.clone(), a.clone()]);
    assert_eq!(c.stars.join(","), a);
    assert_eq!(HubCfg::from_stored(Some(&c.to_stored())), c);
    let mut ids = vec!["acc1".to_string(), b.clone(), a.clone()];
    ids.sort_by_key(|id| c.rank(id));
    assert_eq!(ids, [a.clone(), b.clone(), "acc1".into()]);

    let input = AddChannelInput {
        handle: "shop_three".into(),
        owned: true,
        ..Default::default()
    };
    c.edit_external_channel(&a, &input, "9").unwrap();
    assert_eq!((c.order[1].as_str(), c.stars[0].as_str()), ("x-9", "x-9"));
    c.remove_external_channel("x-9").unwrap();
    assert_eq!(c.order, [b]);
    assert!(c.stars.is_empty());
}

#[test]
fn each_channel_says_its_own() {
    let t0 = Instant::now();
    let mut c = on_cfg("ของทุกช่อง");
    c.script = "ราคา = ดูในตะกร้าค่ะ".into();
    let here = |x: &str| x == "acc1" || x == "acc2";
    let patch = |v: serde_json::Value| HubPatch::from_json(&v.to_string()).unwrap();

    // Changing one channel leaves the other with what was set for all of them.
    let p = patch(serde_json::json!({"for": ["acc1"], "promo": {"lines": "ของช่องหนึ่ง"}}));
    let mut c = apply_patch(&c, &p, here).unwrap();
    assert_eq!(c.say("acc1").promo.lines, "ของช่องหนึ่ง");
    assert_eq!(c.say("acc1").script, "ราคา = ดูในตะกร้าค่ะ");
    assert!(c.say("acc1").promo.enabled);
    assert_eq!(c.say("acc2").promo.lines, "ของทุกช่อง");
    assert_eq!(HubCfg::from_stored(Some(&c.to_stored())), c);

    let mut rooms = [room("acc1", Some(t0)), room("acc2", Some(t0))];
    assert_eq!(promo_now(&c, rooms.iter_mut(), t0).unwrap().sent, 2);
    assert_eq!(rooms[0].outbox[0].text, "ของช่องหนึ่ง");
    assert_eq!(rooms[1].outbox[0].text, "ของทุกช่อง");

    // The timer of one channel can be off while the other's runs, each at its own pace.
    let p = patch(serde_json::json!({"for": ["acc1"], "promo": {"enabled": false}}));
    let off = apply_patch(&c, &p, here).unwrap();
    let mut rooms = [room("acc1", Some(t0)), room("acc2", Some(t0))];
    assert_eq!(promo_tick(&off, rooms.iter_mut(), t0).started, vec![1]);

    // A bad line or an unknown channel changes nothing; several channels can get the same.
    let p = patch(serde_json::json!({"for": ["acc1", "acc2"], "promo": {"lines": "ซื้อแล้วค่ะ"}}));
    assert_eq!(
        apply_patch(&c, &p, here).unwrap_err().code,
        "PROMO_PROBLEMS"
    );
    let p = patch(serde_json::json!({"for": ["ghost"], "mention": true}));
    assert_eq!(apply_patch(&c, &p, here).unwrap_err().status, 404);
    let p = patch(serde_json::json!({"for": ["acc1", "acc2"], "mention": true}));
    let both = apply_patch(&c, &p, here).unwrap();
    assert!(both.say("acc1").mention && both.say("acc2").mention);

    // A new channel is silent, and its own words move with it to another @name.
    let a = c.add_external_channel("1", "ก", "shop_one", "");
    assert_eq!(c.say(&a), Say::default());
    let p = patch(serde_json::json!({"for": [a], "script": "ส่ง = ส่งทุกวันค่ะ"}));
    let mut c = apply_patch(&c, &p, here).unwrap();
    let input = AddChannelInput {
        handle: "shop_two".into(),
        owned: true,
        ..Default::default()
    };
    c.edit_external_channel(&a, &input, "9").unwrap();
    assert_eq!(c.say("x-9").script, "ส่ง = ส่งทุกวันค่ะ");
    c.remove_external_channel("x-9").unwrap();
    assert!(!c.own.contains_key("x-9") && !c.own.contains_key(&a));
}
