package main

import (
	"strings"
	"testing"
	"time"
)

func TestSampleScriptParses(t *testing.T) {
	lines, probs := parseReplyScript(SampleReplyScript)
	if len(probs) != 0 {
		t.Fatalf("sample script has problems: %+v", probs)
	}
	if len(lines) < 5 {
		t.Fatalf("expected the sample lines, got %d", len(lines))
	}
}

func TestScriptFormats(t *testing.T) {
	lines, probs := parseReplyScript("# note\nราคา, กี่บาท => ดูในตะกร้าค่ะ | กดตะกร้าค่ะ\nส่งฟรี\tมีโค้ดค่ะ\nไม่มีคั่น\n= ตอบลอย")
	if len(lines) != 2 {
		t.Fatalf("want 2 lines, got %d (%+v)", len(lines), lines)
	}
	if len(lines[0].Keywords) != 2 || len(lines[0].Replies) != 2 {
		t.Fatalf("bad first line %+v", lines[0])
	}
	if len(probs) != 2 || probs[0].Line != 4 || probs[1].Line != 5 {
		t.Fatalf("want problems on lines 4 and 5, got %+v", probs)
	}
}

func TestMatchAndFill(t *testing.T) {
	lines, _ := parseReplyScript("ราคา = ราคาในตะกร้าค่ะ {name}\nสวัสดี = หวัดดีค่ะ")
	hl, kw := matchScript(lines, "  ตัวนี้ราคาเท่าไหร่คะ ")
	if hl == nil || kw != "ราคา" {
		t.Fatalf("no match")
	}
	if got := fillReply(pickReply(hl, map[int]int{}), "Nok", false); got != "ราคาในตะกร้าค่ะ Nok" {
		t.Fatalf("fill: %q", got)
	}
	if got := fillReply("หวัดดีค่ะ", "Nok", true); got != "@Nok หวัดดีค่ะ" {
		t.Fatalf("mention: %q", got)
	}
	if hl, _ := matchScript(lines, "ขอบคุณ"); hl != nil {
		t.Fatalf("unexpected match")
	}
	if !isScriptReply(lines, "ราคาในตะกร้าค่ะ Nok") || !isScriptReply(lines, "@x หวัดดีค่ะ") {
		t.Fatalf("own replies must be recognised")
	}
}

func TestPickReplyRotates(t *testing.T) {
	hl := &hubLine{Line: 1, Replies: []string{"a", "b", "c"}}
	last := map[int]int{}
	prev := ""
	for i := 0; i < 50; i++ {
		r := pickReply(hl, last)
		if r == prev {
			t.Fatalf("same reply twice in a row: %s", r)
		}
		prev = r
	}
}

func TestLongReplyRefused(t *testing.T) {
	_, probs := parseReplyScript("ราคา = " + strings.Repeat("ก", replyMaxRunes+1))
	if len(probs) == 0 {
		t.Fatal("a reply longer than a TikTok comment must be refused")
	}
}

func TestHubPacing(t *testing.T) {
	hubNextAt = hubNextAt.Add(0)
	if !hubTakeTurn(3) {
		t.Fatal("first turn must be allowed")
	}
	if hubTakeTurn(3) {
		t.Fatal("second turn inside the gap must wait")
	}
}

func TestPromoLines(t *testing.T) {
	lines, probs := parsePromoLines(SamplePromoLines)
	if len(probs) != 0 || len(lines) < 4 {
		t.Fatalf("sample promo: %d lines, problems %+v", len(lines), probs)
	}
	_, probs = parsePromoLines("กดตะกร้าเลยค่ะ\nซื้อแล้วค่ะ ของดีมาก\nได้รับของแล้ว ชอบมาก")
	if len(probs) != 2 || probs[0].Line != 2 || probs[1].Line != 3 {
		t.Fatalf("lines posing as a customer must be refused: %+v", probs)
	}
}

func TestPromoTimer(t *testing.T) {
	c := promoCfg{EveryMin: 10, EveryMax: 5}
	c.normalize()
	if c.EveryMin != promoDefaultMin || c.EveryMax != c.EveryMin {
		t.Fatalf("normalize: %+v", c)
	}
	// Older saves with random timing/order become "every N, top to bottom".
	c = promoCfg{EveryMin: 45, EveryMax: 300, Mode: "random", Order: "random"}
	c.normalize()
	if c.Mode != "fixed" || c.Order != "sequence" || c.EveryMin != 45 || c.EveryMax != 45 {
		t.Fatalf("normalize: %+v", c)
	}
	for i := 0; i < 20; i++ {
		if d := promoDelay(c).Seconds(); d != 45 {
			t.Fatalf("must wait exactly EveryMin, got %v", d)
		}
	}
}

func TestPostNextPromoInOrder(t *testing.T) {
	rm := &liveRoom{}
	lines := []string{"a", "b", "c"}
	c := promoCfg{EveryMin: 120}
	now := time.Now()
	got := []string{}
	for i := 0; i < 4; i++ {
		rm.postNextPromo(lines, c, now)
		got = append(got, rm.outbox[len(rm.outbox)-1].Text)
	}
	if strings.Join(got, "") != "abca" {
		t.Fatalf("order: %v", got)
	}
	if !rm.hasPendingPromo() || rm.promoNext.Sub(now) != 120*time.Second {
		t.Fatalf("pending/timer: %v %v", rm.hasPendingPromo(), rm.promoNext.Sub(now))
	}
}
