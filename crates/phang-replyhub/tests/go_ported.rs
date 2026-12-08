//! One-for-one ports of backend/replyhub_test.go (same inputs, same expectations).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use phang_replyhub::*;

/// TestSampleScriptParses
#[test]
fn test_sample_script_parses() {
    let (lines, probs) = parse_reply_script(SAMPLE_REPLY_SCRIPT);
    assert!(probs.is_empty(), "sample script has problems: {probs:?}");
    assert!(
        lines.len() >= 5,
        "expected the sample lines, got {}",
        lines.len()
    );
}

/// TestScriptFormats
#[test]
fn test_script_formats() {
    let (lines, probs) = parse_reply_script(
        "# note\nราคา, กี่บาท => ดูในตะกร้าค่ะ | กดตะกร้าค่ะ\nส่งฟรี\tมีโค้ดค่ะ\nไม่มีคั่น\n= ตอบลอย",
    );
    assert_eq!(lines.len(), 2, "want 2 lines, got {lines:?}");
    assert!(
        lines[0].keywords.len() == 2 && lines[0].replies.len() == 2,
        "bad first line {:?}",
        lines[0]
    );
    assert!(
        probs.len() == 2 && probs[0].line == 4 && probs[1].line == 5,
        "want problems on lines 4 and 5, got {probs:?}"
    );
}

/// TestMatchAndFill
#[test]
fn test_match_and_fill() {
    let (lines, _) = parse_reply_script("ราคา = ราคาในตะกร้าค่ะ {name}\nสวัสดี = หวัดดีค่ะ");
    let (hl, kw) = match_script(&lines, "  ตัวนี้ราคาเท่าไหร่คะ ").expect("no match");
    assert_eq!(kw, "ราคา", "no match");
    let mut rng = fastrand::Rng::with_seed(1);
    let mut last = HashMap::new();
    let got = fill_reply(pick_reply(hl, Some(&mut last), &mut rng), "Nok", false);
    assert_eq!(got, "ราคาในตะกร้าค่ะ Nok", "fill");
    assert_eq!(fill_reply("หวัดดีค่ะ", "Nok", true), "@Nok หวัดดีค่ะ", "mention");
    assert!(match_script(&lines, "ขอบคุณ").is_none(), "unexpected match");
    assert!(
        is_script_reply(&lines, "ราคาในตะกร้าค่ะ Nok") && is_script_reply(&lines, "@x หวัดดีค่ะ"),
        "own replies must be recognised"
    );
}

/// TestPickReplyRotates
#[test]
fn test_pick_reply_rotates() {
    let hl = HubLine {
        line: 1,
        keywords: vec![],
        replies: vec!["a".into(), "b".into(), "c".into()],
    };
    let mut last = HashMap::new();
    let mut rng = fastrand::Rng::new();
    let mut prev = String::new();
    for _ in 0..50 {
        let r = pick_reply(&hl, Some(&mut last), &mut rng).to_string();
        assert_ne!(r, prev, "same reply twice in a row: {r}");
        prev = r;
    }
}

/// TestLongReplyRefused
#[test]
fn test_long_reply_refused() {
    let (_, probs) = parse_reply_script(&format!("ราคา = {}", "ก".repeat(REPLY_MAX_RUNES + 1)));
    assert!(
        !probs.is_empty(),
        "a reply longer than a TikTok comment must be refused"
    );
}

/// TestHubPacing
#[test]
fn test_hub_pacing() {
    let mut pacer = HubPacer::default();
    let mut rng = fastrand::Rng::new();
    let now = Instant::now();
    assert!(
        pacer.take_turn(3, now, &mut rng),
        "first turn must be allowed"
    );
    assert!(
        !pacer.take_turn(3, now, &mut rng),
        "second turn inside the gap must wait"
    );
}

/// TestPromoLines
#[test]
fn test_promo_lines() {
    let (lines, probs) = parse_promo_lines(SAMPLE_PROMO_LINES);
    assert!(
        probs.is_empty() && lines.len() >= 4,
        "sample promo: {} lines, problems {probs:?}",
        lines.len()
    );
    let (_, probs) = parse_promo_lines("กดตะกร้าเลยค่ะ\nซื้อแล้วค่ะ ของดีมาก\nได้รับของแล้ว ชอบมาก");
    assert!(
        probs.len() == 2 && probs[0].line == 2 && probs[1].line == 3,
        "lines posing as a customer must be refused: {probs:?}"
    );
}

/// TestPromoTimer
#[test]
fn test_promo_timer() {
    let mut c = PromoCfg {
        every_min: 10,
        every_max: 5,
        ..PromoCfg::default()
    };
    c.normalize();
    assert!(
        c.every_min == PROMO_DEFAULT_MIN && c.every_max == c.every_min,
        "normalize: {c:?}"
    );
    // Older saves with random timing/order become "every N, top to bottom".
    let mut c = PromoCfg {
        every_min: 45,
        every_max: 300,
        mode: "random".into(),
        order: "random".into(),
        ..PromoCfg::default()
    };
    c.normalize();
    assert!(
        c.mode == "fixed" && c.order == "sequence" && c.every_min == 45 && c.every_max == 45,
        "normalize: {c:?}"
    );
    for _ in 0..20 {
        assert_eq!(
            promo_delay(&c),
            Duration::from_secs(45),
            "must wait exactly EveryMin"
        );
    }
}

/// TestPostNextPromoInOrder
#[test]
fn test_post_next_promo_in_order() {
    let mut rm = RoomState::default();
    let lines: Vec<String> = vec!["a".into(), "b".into(), "c".into()];
    let c = PromoCfg {
        every_min: 120,
        ..PromoCfg::default()
    };
    let now = Instant::now();
    let mut got = String::new();
    for _ in 0..4 {
        rm.post_next_promo(&lines, &c, now);
        got.push_str(&rm.outbox.last().unwrap().text);
    }
    assert_eq!(got, "abca", "order");
    assert!(
        rm.has_pending_promo() && rm.promo_next == Some(now + Duration::from_secs(120)),
        "pending/timer: {} {:?}",
        rm.has_pending_promo(),
        rm.promo_next
    );
}
