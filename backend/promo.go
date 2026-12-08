package main

// Timed shop announcements ("คอมเมนต์ประกาศโปร"): while a chosen live is on air, the shared account
// posts the seller's own promotion lines (offers, free-shipping codes, "tap the orange basket"…)
// every few minutes, one line at a time, never the same line twice in a row, spaced with the
// same gap across every live as the replies.
//
// Announcements speak as the shop. Lines that pose as a customer — "I bought it", "got mine",
// "used it, works great", reviews — are refused: fake buyer comments mislead viewers and are
// against TikTok's rules on fake engagement, which can get the account and the channel banned.

import (
	"fmt"
	"strings"
	"sync"
	"time"
	"unicode/utf8"
)

const (
	promoMaxLines      = 100
	promoEveryMinFloor = 30   // estimated: never more often than every 30 s per live (one account, spam limits)
	promoEveryMaxCeil  = 3600 // one hour
	promoDefaultMin    = 120
	promoDefaultMax    = 240
	promoActiveWindow  = 30 * time.Second // the live's page must have reported in this recently
)

type promoCfg struct {
	Enabled  bool   `json:"enabled"`
	Lines    string `json:"lines"`
	EveryMin int    `json:"everyMin"` // seconds
	EveryMax int    `json:"everyMax"` // seconds
	Mode     string `json:"mode"`     // "random": a random wait between EveryMin and EveryMax; "fixed": every EveryMin
	Order    string `json:"order"`    // "random": any line (not the last one again); "sequence": top to bottom, then again
}

// SamplePromoLines are shop announcements to start from.
const SamplePromoLines = `🔥 โปรพิเศษเฉพาะในไลฟ์นี้ กดตะกร้าสีส้มด้านล่างได้เลยค่ะ
มีโค้ดส่งฟรีในตะกร้านะคะ ใช้ได้ถึงจบไลฟ์ค่ะ
ของมีจำนวนจำกัด สนใจกดตะกร้าสีส้มไว้ก่อนได้เลยค่ะ
สงสัยตัวไหน พิมพ์ถามในแชทได้เลยค่ะ แอดมินตอบให้ค่ะ
ฝากกดติดตามร้านไว้ จะได้ไม่พลาดโปรไลฟ์หน้านะคะ
เก็บเงินปลายทางได้ทุกชิ้นค่ะ กดสั่งในตะกร้าได้เลย`

// Phrases a customer would say about their own purchase or use — not something a shop announces.
var fakeBuyerPhrases = []string{
	"ซื้อแล้ว", "สั่งแล้ว", "สั่งไปแล้ว", "ซื้อไปแล้ว", "ได้รับของแล้ว", "ได้ของแล้ว", "ของถึงแล้ว", "ได้รับแล้ว",
	"ใช้แล้วดี", "ใช้แล้วชอบ", "ลองแล้ว", "ใช้มาแล้ว", "ซื้อซ้ำ", "กลับมาซื้อ", "รีวิว", "ป้ายยา", "ตำแล้ว", "จัดไป 2", "cf แล้ว", "cfแล้ว",
	"just bought", "i bought", "i ordered", "got mine", "received mine", "my order", "review",
}

func looksLikeFakeBuyer(line string) string {
	l := strings.ToLower(line)
	for _, p := range fakeBuyerPhrases {
		if strings.Contains(l, p) {
			return p
		}
	}
	return ""
}

func parsePromoLines(text string) ([]string, []hubProblem) {
	out := []string{}
	probs := []hubProblem{}
	for i, raw := range strings.Split(strings.ReplaceAll(text, "\r\n", "\n"), "\n") {
		n := i + 1
		t := strings.Join(strings.Fields(raw), " ")
		if t == "" || strings.HasPrefix(t, "#") {
			continue
		}
		switch {
		case !hasVisibleRune(t):
			continue
		case utf8.RuneCountInString(t) > replyMaxRunes:
			probs = append(probs, hubProblem{n, fmt.Sprintf("ยาวเกิน %d ตัวอักษร (TikTok ตัดคอมเมนต์ยาว)", replyMaxRunes)})
			continue
		}
		if p := looksLikeFakeBuyer(t); p != "" {
			probs = append(probs, hubProblem{n, "“" + p + "” เป็นคำพูดของลูกค้า — คอมเมนต์ต้องพูดในนามร้าน ระบบไม่โพสต์คอมเมนต์ที่แกล้งเป็นลูกค้า (TikTok ถือเป็นการปั่นยอด และอาจแบนบัญชี)"})
			continue
		}
		if len(out) >= promoMaxLines {
			probs = append(probs, hubProblem{n, fmt.Sprintf("ใส่ได้ไม่เกิน %d บรรทัด", promoMaxLines)})
			break
		}
		out = append(out, t)
	}
	return out, probs
}

func (c *promoCfg) normalize() {
	// One way only: every EveryMin seconds, script lines top to bottom. Mode/Order stay in the
	// stored JSON for older saves but are always fixed/sequence now.
	c.Mode = "fixed"
	c.Order = "sequence"
	if c.EveryMin < promoEveryMinFloor || c.EveryMin > promoEveryMaxCeil {
		c.EveryMin = promoDefaultMin
	}
	c.EveryMax = c.EveryMin
}

func promoDelay(c promoCfg) time.Duration {
	return time.Duration(c.EveryMin) * time.Second
}

// ---------- the timer ----------

var promoOnce sync.Once

func (s *server) startPromoLoop() {
	promoOnce.Do(func() {
		go func() {
			t := time.NewTicker(5 * time.Second)
			defer t.Stop()
			for range t.C {
				s.promoTick(time.Now())
			}
		}()
	})
}

// promoRooms lists the chosen lives whose page is up now (on air), with the shared account.
func (s *server) promoRooms(now time.Time) []*liveRoom {
	roomsMu.Lock()
	list := make([]*liveRoom, 0, len(rooms))
	for _, rm := range rooms {
		list = append(list, rm)
	}
	roomsMu.Unlock()
	out := list[:0]
	for _, rm := range list {
		_, hubAcct, on := s.hubFor(rm.AccountID)
		if !on {
			continue
		}
		own := hubAcct.ID == rm.AccountID // the shop's own account announces through its own page
		rm.mu.Lock()
		seen := rm.HubSeen
		if own {
			seen = rm.KeeperSeen
		}
		if now.Sub(seen) > promoActiveWindow {
			rm.promoNext = time.Time{} // not on air (or page not up): start counting once it is
			rm.mu.Unlock()
			continue
		}
		rm.mu.Unlock()
		out = append(out, rm)
	}
	return out
}

// postNextPromo queues the next script line (top to bottom, then again) and restarts the timer.
// Caller holds rm.mu.
func (rm *liveRoom) postNextPromo(lines []string, c promoCfg, now time.Time) {
	idx := rm.promoCount % len(lines)
	rm.promoLast = idx
	rm.enqueueReply(lines[idx], "promo")
	rm.promoCount++
	rm.promoNext = now.Add(promoDelay(c))
}

// promoTick posts the next announcement in every chosen live whose page is up and whose time came.
func (s *server) promoTick(now time.Time) {
	c := s.hubConfig()
	if !c.Enabled || !c.Promo.Enabled {
		return
	}
	lines, _ := parsePromoLines(c.Promo.Lines)
	if len(lines) == 0 {
		return
	}
	for _, rm := range s.promoRooms(now) {
		rm.mu.Lock()
		switch {
		case rm.promoNext.IsZero():
			rm.promoNext = now.Add(promoDelay(c.Promo))
		case !now.Before(rm.promoNext) && !rm.hasPendingPromo():
			rm.postNextPromo(lines, c.Promo, now)
		}
		rm.mu.Unlock()
	}
}

// promoNow posts the next script line right away in every chosen live that is on air (the
// "ส่งทันที" button). It works whether or not the timer is switched on; a live that still has an
// announcement waiting to go out is skipped so one press never stacks two. Returns how many
// lives got a line, and how many were skipped for that reason.
func (s *server) promoNow(now time.Time) (sent, waiting int, err error) {
	c := s.hubConfig()
	if !c.Enabled {
		return 0, 0, fmt.Errorf("กด “เปิดใช้” มุมขวาบนก่อน บัญชีคอมเมนต์จึงจะเข้าห้องไลฟ์ได้")
	}
	lines, _ := parsePromoLines(c.Promo.Lines)
	if len(lines) == 0 {
		return 0, 0, fmt.Errorf("ยังไม่มีสคริปคอมเมนต์ — ใส่ข้อความในกล่อง 1 แล้วกดบันทึกสคริป")
	}
	for _, rm := range s.promoRooms(now) {
		rm.mu.Lock()
		if rm.hasPendingPromo() {
			waiting++
		} else {
			rm.postNextPromo(lines, c.Promo, now)
			sent++
		}
		rm.mu.Unlock()
	}
	return sent, waiting, nil
}

func (rm *liveRoom) hasPendingPromo() bool {
	for _, o := range rm.outbox {
		if o.Source == "promo" {
			return true
		}
	}
	return false
}
