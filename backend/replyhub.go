package main

// Shared reply account ("ตอบคอมเมนต์รวม"): one TikTok account signed in to this app answers
// viewer comments in several of the seller's own lives that are airing from this app. Each chosen
// live is opened as a viewer page of that live in the shared account's private browser storage;
// chat is read from the page's own chat frames and replies are typed into the page's comment box,
// one at a time with a gap across every live, so the single account never floods.
//
// Replies come from a reply script the seller pastes or loads (keywords → one of several replies).
// Only lives started from this app can be chosen — never other people's lives.

import (
	"encoding/json"
	"fmt"
	"math/rand"
	"net/http"
	"regexp"
	"strings"
	"sync"
	"time"
	"unicode/utf8"
)

const (
	hubGapDefault   = 6   // estimated: seconds between two comments from the shared account (any live)
	hubGapMin       = 3   // estimated
	hubGapMax       = 120 // estimated
	hubGapJitterMs  = 2000
	hubScriptMaxLen = 300 // lines kept in a script
	hubScriptBytes  = 200 * 1024
)

type hubCfg struct {
	Enabled    bool     `json:"enabled"`
	AccountID  string   `json:"accountId"`
	Channels   []string `json:"channels"`
	GapSeconds int      `json:"gapSeconds"`
	Mention    bool     `json:"mention"`
	Script     string   `json:"script"`
	// Handles: the TikTok @name of a chosen live whose account in this app doesn't know it yet
	// (accounts without a TikTok sign-in). Needed to open that live's page.
	Handles map[string]string `json:"handles"`
	// Extra: the seller's own channels that go live from somewhere else (TikTok LIVE Studio, a
	// phone...), added by @name. The shared account keeps that live's page open while enabled.
	Extra []hubExtra `json:"extra"`
	// Promo: timed shop announcements (see promo.go). NoReplies turns off answering comments
	// from the reply script, for sellers who only want the announcements.
	Promo     promoCfg `json:"promo"`
	NoReplies bool     `json:"noReplies"`
}

type hubExtra struct {
	ID      string `json:"id"`
	Name    string `json:"name"`
	Handle  string `json:"handle"`
	AddedAt string `json:"addedAt"`
}

const extPrefix = "x-"

func isExtID(id string) bool { return strings.HasPrefix(id, extPrefix) }

func (c hubCfg) extra(id string) *hubExtra {
	for i := range c.Extra {
		if c.Extra[i].ID == id {
			return &c.Extra[i]
		}
	}
	return nil
}

type hubLine struct {
	Line     int      `json:"line"`
	Keywords []string `json:"keywords"`
	Replies  []string `json:"replies"`
}

type hubProblem struct {
	Line    int    `json:"line"`
	Message string `json:"message"`
}

// SampleReplyScript is shown in the app so the seller can try the system before writing their own.
const SampleReplyScript = `# สคริปตัวอย่าง — แก้หรือวางสคริปของคุณแทนได้
# รูปแบบ: คำที่ลูกค้าพิมพ์ (คั่นด้วย ,) = คำตอบ (มีหลายแบบให้คั่นด้วย |)
# ใส่ {name} ในคำตอบ = ชื่อคนที่คอมเมนต์
ราคา, เท่าไหร่, กี่บาท = ราคาอยู่ในตะกร้าสีส้มเลยค่ะ {name} | กดตะกร้าด้านล่างดูราคาได้เลยค่ะ
สั่งยังไง, สั่งซื้อ, สั่งได้ไหม = กดตะกร้าสีส้ม เลือกสินค้า แล้วกดซื้อได้เลยค่ะ | สั่งผ่านตะกร้าในไลฟ์ได้เลยค่ะ {name}
ส่งฟรี, ค่าส่ง = ดูโค้ดส่งฟรีในตะกร้าได้เลยค่ะ | มีโค้ดส่งฟรีในตะกร้าค่ะ
ปลายทาง, cod = เก็บเงินปลายทางได้ค่ะ {name}
ไซส์, size, ขนาด = รายละเอียดไซส์อยู่ในหน้าสินค้าในตะกร้าค่ะ
ของแท้, แท้ไหม = ของแท้ 100% ค่ะ มีรับประกันค่ะ
สวัสดี, หวัดดี = สวัสดีค่ะ {name} ยินดีต้อนรับค่ะ | หวัดดีค่ะ {name} ฝากกดติดตามด้วยนะคะ`

// parseReplyScript reads "keywords = reply | reply" lines (or keyword<TAB>reply, as copied from a
// spreadsheet). Blank lines and lines starting with # are skipped.
func parseReplyScript(text string) ([]hubLine, []hubProblem) {
	lines := []hubLine{}
	probs := []hubProblem{}
	for i, raw := range strings.Split(strings.ReplaceAll(text, "\r\n", "\n"), "\n") {
		n := i + 1
		t := strings.TrimSpace(raw)
		if t == "" || strings.HasPrefix(t, "#") {
			continue
		}
		var left, right string
		switch {
		case strings.Contains(t, "=>"):
			left, right, _ = strings.Cut(t, "=>")
		case strings.Contains(t, "="):
			left, right, _ = strings.Cut(t, "=")
		case strings.Contains(raw, "\t"):
			left, right, _ = strings.Cut(strings.TrimSpace(raw), "\t")
		default:
			probs = append(probs, hubProblem{n, "ไม่พบเครื่องหมาย = คั่นระหว่างคำที่ลูกค้าพิมพ์กับคำตอบ"})
			continue
		}
		hl := hubLine{Line: n}
		for _, k := range strings.FieldsFunc(left, func(r rune) bool { return r == ',' || r == '，' || r == '、' }) {
			k = strings.TrimSpace(strings.Trim(strings.TrimSpace(k), `"'“”`))
			if !hasVisibleRune(k) {
				continue
			}
			if utf8.RuneCountInString(k) > maxKeywordLen {
				probs = append(probs, hubProblem{n, fmt.Sprintf("คำ “%s” ยาวเกิน %d ตัวอักษร", truncate(k, 20), maxKeywordLen)})
				continue
			}
			hl.Keywords = append(hl.Keywords, k)
		}
		for _, rp := range strings.Split(right, "|") {
			rp = strings.TrimSpace(rp)
			if !hasVisibleRune(rp) {
				continue
			}
			if utf8.RuneCountInString(rp) > replyMaxRunes {
				probs = append(probs, hubProblem{n, fmt.Sprintf("คำตอบยาวเกิน %d ตัวอักษร (TikTok ตัดคอมเมนต์ยาว)", replyMaxRunes)})
				continue
			}
			hl.Replies = append(hl.Replies, rp)
		}
		if len(hl.Keywords) == 0 {
			probs = append(probs, hubProblem{n, "ยังไม่มีคำที่ลูกค้าพิมพ์ (ด้านซ้ายของ =)"})
			continue
		}
		if len(hl.Replies) == 0 {
			probs = append(probs, hubProblem{n, "ยังไม่มีคำตอบ (ด้านขวาของ =)"})
			continue
		}
		if len(lines) >= hubScriptMaxLen {
			probs = append(probs, hubProblem{n, fmt.Sprintf("สคริปยาวได้ไม่เกิน %d บรรทัด", hubScriptMaxLen)})
			break
		}
		lines = append(lines, hl)
	}
	return lines, probs
}

// matchScript: the comment is lowercased and trimmed; the first line with a keyword inside it wins.
func matchScript(lines []hubLine, msg string) (*hubLine, string) {
	m := strings.ToLower(strings.TrimSpace(msg))
	if m == "" {
		return nil, ""
	}
	for i := range lines {
		for _, k := range lines[i].Keywords {
			if strings.Contains(m, strings.ToLower(k)) {
				return &lines[i], k
			}
		}
	}
	return nil, ""
}

// isScriptReply: a comment that is one of the script's own replies (our echo) is never answered.
func isScriptReply(lines []hubLine, msg string) bool {
	m := strings.ToLower(strings.TrimSpace(msg))
	for _, l := range lines {
		for _, rp := range l.Replies {
			r := strings.ToLower(strings.TrimSpace(rp))
			if strings.Contains(r, "{name}") {
				head, tail, _ := strings.Cut(r, "{name}")
				head, tail = strings.TrimSpace(head), strings.TrimSpace(tail)
				if (head != "" || tail != "") && strings.HasPrefix(m, head) && strings.HasSuffix(m, tail) {
					return true
				}
				continue
			}
			if isEcho(m, r) {
				return true
			}
		}
	}
	return false
}

func fillReply(reply, name string, mention bool) string {
	name = strings.TrimSpace(name)
	out := strings.ReplaceAll(reply, "{name}", name)
	out = strings.Join(strings.Fields(out), " ")
	if mention && name != "" && !strings.Contains(reply, "{name}") {
		out = "@" + name + " " + out
	}
	return truncate(out, replyMaxRunes)
}

// pickReply chooses one of the line's replies at random, avoiding the one this live used last.
func pickReply(hl *hubLine, last map[int]int) string {
	idx := 0
	if len(hl.Replies) > 1 {
		prev, had := last[hl.Line]
		idx = rand.Intn(len(hl.Replies))
		if had && idx == prev {
			idx = (idx + 1 + rand.Intn(len(hl.Replies)-1)) % len(hl.Replies)
		}
	}
	if last != nil {
		last[hl.Line] = idx
	}
	return hl.Replies[idx]
}

// ---------- settings ----------

var handleRe = regexp.MustCompile(`^[A-Za-z0-9_.]{2,30}$`)

var (
	hubCacheMu   sync.Mutex
	hubCacheText string
	hubCacheLine []hubLine
)

func (s *server) hubConfig() hubCfg {
	c := hubCfg{GapSeconds: hubGapDefault, Channels: []string{}}
	if js := s.getSetting("reply_hub"); js != "" {
		_ = json.Unmarshal([]byte(js), &c)
	}
	if c.Channels == nil {
		c.Channels = []string{}
	}
	if c.Handles == nil {
		c.Handles = map[string]string{}
	}
	if c.Extra == nil {
		c.Extra = []hubExtra{}
	}
	c.Promo.normalize()
	if c.GapSeconds < hubGapMin || c.GapSeconds > hubGapMax {
		c.GapSeconds = hubGapDefault
	}
	return c
}

func (s *server) hubScript() []hubLine {
	c := s.hubConfig()
	hubCacheMu.Lock()
	defer hubCacheMu.Unlock()
	if c.Script != hubCacheText || hubCacheLine == nil {
		hubCacheLine, _ = parseReplyScript(c.Script)
		hubCacheText = c.Script
	}
	return hubCacheLine
}

// hubFor says whether the shared reply account answers in this account's lives, and which
// account that is. The shared account must be signed in to TikTok.
func (s *server) hubFor(accountID string) (hubCfg, *account, bool) {
	c := s.hubConfig()
	if !c.Enabled || c.AccountID == "" {
		return c, nil, false
	}
	in := false
	for _, ch := range c.Channels {
		if ch == accountID {
			in = true
		}
	}
	if !in {
		return c, nil, false
	}
	a, err := s.loadAccount(c.AccountID)
	if err != nil || !a.HasCookie {
		return c, nil, false
	}
	return c, a, true
}

func (s *server) hubView() map[string]any {
	c := s.hubConfig()
	lines, probs := parseReplyScript(c.Script)
	promoLines, promoProbs := parsePromoLines(c.Promo.Lines)
	hubAcct := map[string]any(nil)
	if c.AccountID != "" {
		if a, err := s.loadAccount(c.AccountID); err == nil {
			hubAcct = map[string]any{"id": a.ID, "name": a.Name, "handle": a.Handle, "nickname": a.Nickname, "hasCookie": a.HasCookie, "cookieStatus": a.CookieStatus}
		}
	}
	// What each chosen live is doing right now.
	live := []map[string]any{}
	roomsMu.Lock()
	list := make([]*liveRoom, 0, len(rooms))
	for _, rm := range rooms {
		list = append(list, rm)
	}
	roomsMu.Unlock()
	for _, rm := range list {
		_, _, on := s.hubFor(rm.AccountID)
		if !on {
			continue
		}
		rm.mu.Lock()
		seen := ""
		if !rm.HubSeen.IsZero() {
			seen = rm.HubSeen.UTC().Format(time.RFC3339)
		}
		pending := 0
		for _, o := range rm.outbox {
			if o.Kind == "reply" {
				pending++
			}
		}
		handle, nick := rm.Handle, rm.Nick
		if handle == "" {
			handle = c.Handles[rm.AccountID]
		}
		if a, err := s.loadAccount(rm.AccountID); err == nil {
			nick = a.displayName()
		}
		live = append(live, map[string]any{"external": isExtID(rm.AccountID), "accountId": rm.AccountID, "sessionId": rm.SessionID, "handle": handle, "nickname": nick,
			"chatCount": rm.chatCount, "repliesSent": rm.repliesOK, "repliesFailed": rm.repliesFail, "pending": pending,
			"hubSeen": seen, "hubNote": rm.HubNote, "promoCount": rm.promoCount, "promoNextIn": promoNextIn(rm.promoNext)})
		rm.mu.Unlock()
	}
	// Every chosen channel whose TikTok @name is known, for the live monitor.
	monitor := []map[string]any{}
	liveSet := map[string]bool{}
	for _, l := range live {
		if seen, _ := l["hubSeen"].(string); seen != "" {
			liveSet[l["accountId"].(string)] = true
		}
	}
	for _, id := range c.Channels {
		name, handle, ext := "", "", isExtID(id)
		if ext {
			if x := c.extra(id); x != nil {
				name, handle = x.Name, x.Handle
			}
		} else if a, err := s.loadAccount(id); err == nil {
			name, handle = a.displayName(), a.Handle
			if handle == "" {
				handle = c.Handles[id]
			}
			if s.mgr.isLive(id) {
				liveSet[id] = true
			}
		}
		if handle != "" {
			monitor = append(monitor, map[string]any{"id": id, "name": name, "handle": handle, "external": ext, "live": liveSet[id]})
		}
	}
	return map[string]any{"monitor": monitor, "enabled": c.Enabled, "accountId": c.AccountID, "account": hubAcct, "channels": c.Channels,
		"gapSeconds": c.GapSeconds, "mention": c.Mention, "script": c.Script, "lines": lines, "problems": probs,
		"promo": c.Promo, "promoLines": promoLines, "promoProblems": promoProbs, "promoSample": SamplePromoLines, "noReplies": c.NoReplies,
		"promoMinFloor": promoEveryMinFloor, "promoMaxCeil": promoEveryMaxCeil,
		"sample": SampleReplyScript, "handles": c.Handles, "extra": c.Extra, "live": live, "gapMin": hubGapMin, "gapMax": hubGapMax}
}

func (s *server) hGetHub(w http.ResponseWriter, r *http.Request) {
	writeJSON(w, 200, s.hubView())
}

func (s *server) hPutHub(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Enabled    *bool             `json:"enabled"`
		AccountID  *string           `json:"accountId"`
		Channels   *[]string         `json:"channels"`
		GapSeconds *int              `json:"gapSeconds"`
		Mention    *bool             `json:"mention"`
		Script     *string           `json:"script"`
		Handles    map[string]string `json:"handles"`
		NoReplies  *bool             `json:"noReplies"`
		Promo      *struct {
			Enabled  *bool   `json:"enabled"`
			Lines    *string `json:"lines"`
			EveryMin *int    `json:"everyMin"`
			EveryMax *int    `json:"everyMax"`
			Mode     *string `json:"mode"`
			Order    *string `json:"order"`
		} `json:"promo"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	c := s.hubConfig()
	if in.NoReplies != nil {
		c.NoReplies = *in.NoReplies
	}
	if p := in.Promo; p != nil {
		if p.Lines != nil {
			if len(*p.Lines) > hubScriptBytes {
				apiErr(w, 400, "TOO_LONG", "สคริปคอมเมนต์ยาวเกินไป")
				return
			}
			if _, probs := parsePromoLines(*p.Lines); len(probs) > 0 {
				apiErr(w, 400, "PROMO_PROBLEMS", fmt.Sprintf("คอมเมนต์บรรทัด %d: %s", probs[0].Line, probs[0].Message))
				return
			}
			c.Promo.Lines = *p.Lines
		}
		mn, mx := c.Promo.EveryMin, c.Promo.EveryMax
		if p.EveryMin != nil {
			mn = *p.EveryMin
		}
		if p.EveryMax != nil {
			mx = *p.EveryMax
		}
		if mn < promoEveryMinFloor || mx > promoEveryMaxCeil || mx < mn {
			apiErr(w, 400, "INVALID_EVERY", fmt.Sprintf("ตั้งเวลาคอมเมนต์ได้ทุก %d–%d วินาที (ค่าแรกต้องไม่มากกว่าค่าหลัง)", promoEveryMinFloor, promoEveryMaxCeil))
			return
		}
		c.Promo.EveryMin, c.Promo.EveryMax = mn, mx
		if p.Mode != nil {
			c.Promo.Mode = *p.Mode
		}
		if p.Order != nil {
			c.Promo.Order = *p.Order
		}
		c.Promo.normalize()
		if p.Enabled != nil {
			c.Promo.Enabled = *p.Enabled
		}
	}
	if in.AccountID != nil {
		id := strings.TrimSpace(*in.AccountID)
		if id != "" {
			if _, err := s.loadAccount(id); err != nil {
				apiErr(w, 400, "ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้")
				return
			}
		}
		c.AccountID = id
	}
	if in.Channels != nil {
		seen := map[string]bool{}
		out := []string{}
		for _, id := range *in.Channels {
			if id == "" || seen[id] {
				continue
			}
			if isExtID(id) {
				if c.extra(id) == nil {
					continue
				}
			} else if _, err := s.loadAccount(id); err != nil {
				continue // only accounts of this app, or channels added on this screen
			}
			seen[id] = true
			out = append(out, id)
		}
		c.Channels = out
	}
	if in.GapSeconds != nil {
		if *in.GapSeconds < hubGapMin || *in.GapSeconds > hubGapMax {
			apiErr(w, 400, "INVALID_GAP", fmt.Sprintf("เว้นระยะได้ %d–%d วินาที", hubGapMin, hubGapMax))
			return
		}
		c.GapSeconds = *in.GapSeconds
	}
	for id, h := range in.Handles {
		h = strings.TrimPrefix(strings.TrimSpace(h), "@")
		if h == "" {
			delete(c.Handles, id)
			continue
		}
		if !handleRe.MatchString(h) {
			apiErr(w, 400, "INVALID_HANDLE", "ชื่อ @ บน TikTok ใช้ได้เฉพาะ a-z 0-9 _ . (ไม่เกิน 30 ตัว)")
			return
		}
		if _, err := s.loadAccount(id); err == nil {
			c.Handles[id] = h
		}
	}
	if in.Mention != nil {
		c.Mention = *in.Mention
	}
	if in.Script != nil {
		if len(*in.Script) > hubScriptBytes {
			apiErr(w, 400, "TOO_LONG", "สคริปยาวเกินไป")
			return
		}
		if _, probs := parseReplyScript(*in.Script); len(probs) > 0 {
			apiErr(w, 400, "SCRIPT_PROBLEMS", fmt.Sprintf("สคริปบรรทัด %d: %s", probs[0].Line, probs[0].Message))
			return
		}
		c.Script = *in.Script
	}
	if in.Enabled != nil {
		c.Enabled = *in.Enabled
	}
	if c.Enabled {
		switch {
		case c.AccountID == "":
			apiErr(w, 400, "NO_ACCOUNT", "เลือกบัญชีตอบกลางก่อน")
			return
		case len(c.Channels) == 0:
			apiErr(w, 400, "NO_CHANNELS", "เลือกอย่างน้อย 1 ช่องให้บัญชีนี้ตอบ")
			return
		}
		lines, _ := parseReplyScript(c.Script)
		promo, _ := parsePromoLines(c.Promo.Lines)
		replies := !c.NoReplies && len(lines) > 0
		promos := c.Promo.Enabled && len(promo) > 0
		if !replies && !promos {
			apiErr(w, 400, "NOTHING_TO_POST", "เปิดประกาศโปร (ใส่ข้อความอย่างน้อย 1 บรรทัด) หรือเปิดตอบคอมเมนต์ตามสคริปก่อน")
			return
		}
	}
	if err := s.saveHub(c); err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	s.audit("replyhub.update", "", fmt.Sprintf("%d ช่อง", len(c.Channels)))
	writeJSON(w, 200, s.hubView())
}

func (s *server) saveHub(c hubCfg) error {
	b, _ := json.Marshal(c)
	if err := s.setSetting("reply_hub", string(b)); err != nil {
		return err
	}
	s.syncExtRooms()
	return nil
}

// hAddHubChannel adds a channel for the shared account to answer in:
//   - kind "app": a new live account in this app (it is then set up on the accounts screen);
//   - kind "external": the seller's own channel that goes live elsewhere, by its @name. The seller
//     must confirm it is their channel (or one they moderate) — the shared account never comments
//     in other people's lives.
func (s *server) hAddHubChannel(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Kind   string `json:"kind"`
		Name   string `json:"name"`
		Handle string `json:"handle"`
		Owned  bool   `json:"owned"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	name := truncate(strings.TrimSpace(in.Name), 60)
	handle := strings.TrimPrefix(strings.TrimSpace(in.Handle), "@")
	if handle != "" && !handleRe.MatchString(handle) {
		apiErr(w, 400, "INVALID_HANDLE", "ชื่อ @ บน TikTok ใช้ได้เฉพาะ a-z 0-9 _ . (ไม่เกิน 30 ตัว)")
		return
	}
	c := s.hubConfig()
	var id string
	switch in.Kind {
	case "app":
		if name == "" {
			apiErr(w, 400, "NO_NAME", "ตั้งชื่อช่องก่อน")
			return
		}
		id = newID()
		if _, err := s.db.Exec(`INSERT INTO accounts(id,name,created_at) VALUES(?,?,?)`, id, name, nowISO()); err != nil {
			apiErr(w, 500, "DB", err.Error())
			return
		}
		s.audit("account.create", id, "จากหน้าตอบคอมเมนต์รวม")
		if handle != "" {
			c.Handles[id] = handle
		}
	case "external":
		if handle == "" {
			apiErr(w, 400, "NO_HANDLE", "ใส่ชื่อ @ ของช่องบน TikTok")
			return
		}
		if !in.Owned {
			apiErr(w, 400, "NOT_OWNED", "เพิ่มได้เฉพาะช่องของคุณเอง หรือช่องที่คุณเป็นผู้ดูแล (moderator) — ติ๊กยืนยันก่อน")
			return
		}
		for _, x := range c.Extra {
			if strings.EqualFold(x.Handle, handle) {
				apiErr(w, 400, "DUPLICATE", "เพิ่มช่อง @"+handle+" ไว้แล้ว")
				return
			}
		}
		if len(c.Extra) >= 20 {
			apiErr(w, 400, "TOO_MANY", "เพิ่มช่องจากที่อื่นได้ไม่เกิน 20 ช่อง")
			return
		}
		if name == "" {
			name = "@" + handle
		}
		id = extPrefix + newID()
		c.Extra = append(c.Extra, hubExtra{ID: id, Name: name, Handle: handle, AddedAt: nowISO()})
	default:
		apiErr(w, 400, "INVALID_KIND", "เลือกประเภทช่อง")
		return
	}
	c.Channels = append(c.Channels, id)
	if err := s.saveHub(c); err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	s.audit("replyhub.channel.add", "", name)
	writeJSON(w, 201, s.hubView())
}

func (s *server) hRemoveHubChannel(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("cid")
	c := s.hubConfig()
	if !isExtID(id) || c.extra(id) == nil {
		apiErr(w, 404, "NOT_FOUND", "ไม่พบช่องนี้")
		return
	}
	extra := []hubExtra{}
	for _, x := range c.Extra {
		if x.ID != id {
			extra = append(extra, x)
		}
	}
	c.Extra = extra
	chans := []string{}
	for _, ch := range c.Channels {
		if ch != id {
			chans = append(chans, ch)
		}
	}
	c.Channels = chans
	if err := s.saveHub(c); err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	writeJSON(w, 200, s.hubView())
}

// syncExtRooms keeps one room per added outside channel while the shared account answers there,
// so its chat and replies go through the same room code as lives started from this app.
func (s *server) syncExtRooms() {
	c := s.hubConfig()
	want := map[string]hubExtra{}
	for _, x := range c.Extra {
		if _, _, on := s.hubFor(x.ID); on {
			want[x.ID] = x
		}
	}
	roomsMu.Lock()
	var gone []*liveRoom
	for sid, rm := range rooms {
		if isExtID(sid) {
			if x, ok := want[sid]; !ok || !strings.EqualFold(x.Handle, rm.Handle) {
				gone = append(gone, rm)
				delete(rooms, sid)
			}
		}
	}
	for id, x := range want {
		if rooms[id] == nil {
			rooms[id] = &liveRoom{SessionID: id, AccountID: id, Handle: x.Handle, Nick: x.Name,
				seen: map[string]bool{}, ruleLast: map[string]time.Time{}, aiTopics: map[string]time.Time{}, hubPick: map[int]int{}, stop: make(chan struct{})}
		}
	}
	roomsMu.Unlock()
	for _, rm := range gone {
		close(rm.stop)
	}
}

// hTestHub runs comments through a script without sending anything: one comment per line.
func (s *server) hTestHub(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Script   *string `json:"script"`
		Comments string  `json:"comments"`
		Name     string  `json:"name"`
		Promo    *string `json:"promoLines"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	c := s.hubConfig()
	script := c.Script
	if in.Script != nil {
		script = *in.Script
	}
	lines, probs := parseReplyScript(script)
	name := strings.TrimSpace(in.Name)
	if name == "" {
		name = "ลูกค้า"
	}
	last := map[int]int{}
	out := []map[string]any{}
	for _, cm := range strings.Split(in.Comments, "\n") {
		cm = strings.TrimSpace(cm)
		if cm == "" {
			continue
		}
		row := map[string]any{"comment": cm}
		if isScriptReply(lines, cm) {
			row["skipped"] = "เป็นคำตอบของร้านเอง — ไม่ตอบซ้ำ"
		} else if hl, kw := matchScript(lines, cm); hl != nil {
			row["keyword"], row["line"] = kw, hl.Line
			row["reply"] = fillReply(pickReply(hl, last), name, c.Mention)
		}
		out = append(out, row)
		if len(out) >= 50 {
			break
		}
	}
	res := map[string]any{"results": out, "problems": probs, "lineCount": len(lines)}
	if in.Promo != nil {
		pl, pp := parsePromoLines(*in.Promo)
		res["promoProblems"], res["promoCount"] = pp, len(pl)
	}
	writeJSON(w, 200, res)
}

// ---------- pacing across every live ----------

var (
	hubPaceMu sync.Mutex
	hubNextAt time.Time
)

// hubTakeTurn: the shared account may send one comment now if its gap has passed.
func hubTakeTurn(gapSeconds int) bool {
	hubPaceMu.Lock()
	defer hubPaceMu.Unlock()
	now := time.Now()
	if now.Before(hubNextAt) {
		return false
	}
	hubNextAt = now.Add(time.Duration(gapSeconds)*time.Second + time.Duration(rand.Intn(hubGapJitterMs+1))*time.Millisecond)
	return true
}

func (s *server) replyHubRoutes(mux *http.ServeMux) {
	s.startPromoLoop()
	mux.HandleFunc("GET /api/reply-hub", s.hGetHub)
	mux.HandleFunc("PUT /api/reply-hub", s.hPutHub)
	mux.HandleFunc("POST /api/reply-hub/test", s.hTestHub)
	mux.HandleFunc("POST /api/reply-hub/channels", s.hAddHubChannel)
	mux.HandleFunc("DELETE /api/reply-hub/channels/{cid}", s.hRemoveHubChannel)
	mux.HandleFunc("POST /api/reply-hub/promo/now", s.hPromoNow)
}

func (s *server) hPromoNow(w http.ResponseWriter, r *http.Request) {
	sent, waiting, err := s.promoNow(time.Now())
	if err != nil {
		apiErr(w, 409, "NOT_READY", err.Error())
		return
	}
	if sent == 0 && waiting == 0 {
		apiErr(w, 409, "NO_LIVE", "ยังไม่มีช่องที่เลือกไว้กำลังไลฟ์ (หรือบัญชีคอมเมนต์ยังเข้าห้องไม่ได้)")
		return
	}
	writeJSON(w, 200, map[string]int{"sent": sent, "waiting": waiting})
}

func promoNextIn(t time.Time) int {
	if t.IsZero() {
		return -1
	}
	d := int(time.Until(t).Seconds())
	if d < 0 {
		d = 0
	}
	return d
}
