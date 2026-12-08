package main

// Features beyond the core live loop, rebuilt from the original's behaviour (see MECHANICS.md):
// per-account options, activity log, Telegram alerts, product basket, live room (chat, keyword
// and AI replies, product pins, viewers, sales), playlist chat rules, clip preparation, overlay
// images and a diagnostics export.

import (
	"archive/zip"
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/rand"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf8"
)

// Values from the original (config.Load @0x100733c50 defaults unless noted).
const (
	keywordJitterMs       = 7000  // keywordreply.defaultJitter @0x100ee7210: random 0–7 s before a keyword reply
	aiRoundSeconds        = 15    // AI_REPLY_ROUND_SECONDS
	aiMaxPerRound         = 3     // AI_REPLY_MAX_PER_ROUND
	aiTimeoutSeconds      = 15    // AI_REPLY_TIMEOUT_SECONDS
	aiGapMinSeconds       = 5     // AI_REPLY_GAP_MIN_SECONDS
	aiGapMaxSeconds       = 8     // AI_REPLY_GAP_MAX_SECONDS
	aiTopicCooldownSec    = 180   // AI_REPLY_TOPIC_COOLDOWN_SECONDS
	aiMaxTokens           = 400   // AI_REPLY_MAX_TOKENS
	silenceStopSeconds    = 180   // SILENCE_STOP_SEC
	silenceNoiseDB        = -50   // media.silenceArgs @0x100e3f460: silencedetect=noise=-50dB
	gmvPollSeconds        = 5     // gmv.(*Poller).Run @0x100e61aa0
	keywordSameUserGapSec = 60    // estimated: one answer per viewer per rule per minute
	chatKeep              = 300   // estimated: chat lines kept per live in memory
	replyMaxRunes         = 150   // estimated: TikTok chat comment length
	roomLookupSeconds     = 15    // estimated: how often the room id is looked up until found
	powerGuardIntervalMs  = 15000 // electron src/power-guard.js DEFAULT_INTERVAL_MS
)

// ---------- per-account options ----------

type overlayOpt struct {
	Path    string `json:"path"`
	Pos     string `json:"pos"`     // tl, tr, bl, br, center
	Scale   int    `json:"scale"`   // % of video width
	Opacity int    `json:"opacity"` // 10–100
}

type accountOptions struct {
	ProxyURL     string     `json:"proxyUrl"`
	KeywordReply bool       `json:"keywordReply"`
	AIReply      bool       `json:"aiReply"`
	AINotes      string     `json:"aiNotes"`
	AIBanned     string     `json:"aiBanned"`
	AutoPin      bool       `json:"autoPin"`
	SilenceStop  bool       `json:"silenceStop"`
	Overlay      overlayOpt `json:"overlay"`
}

func defaultOptions() accountOptions {
	// KEYWORD_REPLY_ENABLED defaults on; AI off until a key is set.
	return accountOptions{KeywordReply: true, AutoPin: true, SilenceStop: true, Overlay: overlayOpt{Pos: "tr", Scale: 20, Opacity: 100}}
}

func (s *server) options(accountID string) accountOptions {
	o := defaultOptions()
	var js string
	if s.db.QueryRow(`SELECT json FROM account_options WHERE account_id=?`, accountID).Scan(&js) == nil {
		_ = json.Unmarshal([]byte(js), &o)
	}
	return o
}

func (s *server) saveOptions(accountID string, o accountOptions) error {
	b, _ := json.Marshal(o)
	_, err := s.db.Exec(`INSERT INTO account_options(account_id,json) VALUES(?,?) ON CONFLICT(account_id) DO UPDATE SET json=excluded.json`, accountID, string(b))
	return err
}

var proxyRe = regexp.MustCompile(`^(https?|socks5h?)://[^\s/]+(:\d+)?/?$`)

func (s *server) hGetOptions(w http.ResponseWriter, r *http.Request) {
	writeJSON(w, 200, s.options(r.PathValue("id")))
}

func (s *server) hPutOptions(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	if _, err := s.loadAccount(id); err != nil {
		apiErr(w, 404, "ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้")
		return
	}
	o := s.options(id)
	var in map[string]json.RawMessage
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	b, _ := json.Marshal(o)
	var merged map[string]json.RawMessage
	_ = json.Unmarshal(b, &merged)
	for k, v := range in {
		if k == "overlay" {
			continue // set through the overlay endpoints
		}
		merged[k] = v
	}
	b, _ = json.Marshal(merged)
	var next accountOptions
	if err := json.Unmarshal(b, &next); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	next.Overlay = o.Overlay
	if ov, ok := in["overlay"]; ok {
		var x overlayOpt
		if json.Unmarshal(ov, &x) == nil {
			if x.Pos != "" {
				next.Overlay.Pos = x.Pos
			}
			if x.Scale >= 5 && x.Scale <= 100 {
				next.Overlay.Scale = x.Scale
			}
			if x.Opacity >= 10 && x.Opacity <= 100 {
				next.Overlay.Opacity = x.Opacity
			}
		}
	}
	next.ProxyURL = strings.TrimSpace(next.ProxyURL)
	if next.ProxyURL != "" && !proxyRe.MatchString(next.ProxyURL) {
		apiErr(w, 400, "INVALID_PROXY", "Proxy ต้องอยู่ในรูป http://host:port หรือ socks5://host:port (ใส่ user:pass@ ได้)")
		return
	}
	if utf8.RuneCountInString(next.AINotes) > 4000 || utf8.RuneCountInString(next.AIBanned) > 1000 {
		apiErr(w, 400, "TOO_LONG", "ข้อความยาวเกินไป")
		return
	}
	if err := s.saveOptions(id, next); err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	s.audit("account.options", id, "")
	writeJSON(w, 200, next)
}

// ---------- activity log ----------

func (s *server) audit(action, accountID, detail string) {
	if accountID != "" {
		if a, err := s.loadAccount(accountID); err == nil {
			detail = strings.TrimSpace(a.displayName() + " " + detail)
		}
	}
	_, _ = s.db.Exec(`INSERT INTO audit(at,action,detail) VALUES(?,?,?)`, nowISO(), action, truncate(detail, 300))
}

func (s *server) hAudit(w http.ResponseWriter, r *http.Request) {
	rows, err := s.db.Query(`SELECT at,action,detail FROM audit ORDER BY id DESC LIMIT 300`)
	out := []map[string]string{}
	if err == nil {
		defer rows.Close()
		for rows.Next() {
			var at, ac, de string
			if rows.Scan(&at, &ac, &de) == nil {
				out = append(out, map[string]string{"at": at, "action": ac, "detail": de})
			}
		}
	}
	writeJSON(w, 200, map[string]any{"items": out})
}

// ---------- Telegram ----------

var telegramEvents = []string{"started", "stopped", "auto_stopped", "silence_stopped", "errored", "restart_failed"}

type telegramCfg struct {
	Configured bool            `json:"configured"`
	BotName    string          `json:"botName"`
	ChatID     string          `json:"chatId"`
	ChatTitle  string          `json:"chatTitle"`
	Events     map[string]bool `json:"events"`
}

func (s *server) telegram() (telegramCfg, string) {
	c := telegramCfg{BotName: s.getSetting("telegram_bot"), ChatID: s.getSetting("telegram_chat_id"), ChatTitle: s.getSetting("telegram_chat_title"), Events: map[string]bool{}}
	for _, e := range telegramEvents {
		c.Events[e] = true
	}
	_ = json.Unmarshal([]byte(s.getSetting("telegram_events")), &c.Events)
	token := s.vault.open(s.getSetting("telegram_token"))
	c.Configured = token != "" && c.ChatID != ""
	return c, token
}

func tgCall(token, method string, params url.Values) (map[string]any, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	req, _ := http.NewRequestWithContext(ctx, http.MethodPost, "https://api.telegram.org/bot"+token+"/"+method, strings.NewReader(params.Encode()))
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	resp, err := httpClient.Do(req)
	if err != nil {
		return nil, errors.New("ติดต่อ Telegram ไม่ได้")
	}
	defer resp.Body.Close()
	var out map[string]any
	_ = json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&out)
	if ok, _ := out["ok"].(bool); !ok {
		d, _ := out["description"].(string)
		if d == "" {
			d = fmt.Sprintf("HTTP %d", resp.StatusCode)
		}
		return out, errors.New(d)
	}
	return out, nil
}

func (s *server) hGetTelegram(w http.ResponseWriter, r *http.Request) {
	c, _ := s.telegram()
	writeJSON(w, 200, c)
}

func (s *server) hPutTelegram(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Token     *string         `json:"token"`
		ChatID    *string         `json:"chatId"`
		ChatTitle *string         `json:"chatTitle"`
		Events    map[string]bool `json:"events"`
		Unlink    bool            `json:"unlink"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	if in.Unlink {
		for _, k := range []string{"telegram_token", "telegram_bot", "telegram_chat_id", "telegram_chat_title"} {
			_ = s.setSetting(k, "")
		}
		s.audit("telegram.unlink", "", "")
		s.hGetTelegram(w, r)
		return
	}
	if in.Token != nil {
		t := strings.TrimSpace(*in.Token)
		res, err := tgCall(t, "getMe", url.Values{})
		if err != nil {
			apiErr(w, 400, "TELEGRAM_BAD_TOKEN", "Bot token ใช้ไม่ได้: "+err.Error())
			return
		}
		name := ""
		if u, ok := res["result"].(map[string]any); ok {
			name, _ = u["username"].(string)
		}
		_ = s.setSetting("telegram_token", s.vault.seal(t))
		_ = s.setSetting("telegram_bot", name)
	}
	if in.ChatID != nil {
		_ = s.setSetting("telegram_chat_id", strings.TrimSpace(*in.ChatID))
	}
	if in.ChatTitle != nil {
		_ = s.setSetting("telegram_chat_title", strings.TrimSpace(*in.ChatTitle))
	}
	if in.Events != nil {
		b, _ := json.Marshal(in.Events)
		_ = s.setSetting("telegram_events", string(b))
	}
	s.audit("telegram.update", "", "")
	s.hGetTelegram(w, r)
}

// hDiscoverTelegram lists the chats that have messaged the bot (getUpdates), like the
// original's DiscoverChats: the person sends any message to the bot, then picks the chat.
func (s *server) hDiscoverTelegram(w http.ResponseWriter, r *http.Request) {
	_, token := s.telegram()
	if token == "" {
		apiErr(w, 400, "TELEGRAM_NOT_LINKED", "ใส่ Bot token ก่อน")
		return
	}
	res, err := tgCall(token, "getUpdates", url.Values{"limit": {"100"}})
	if err != nil {
		apiErr(w, 400, "TELEGRAM_FAILED", err.Error())
		return
	}
	seen := map[string]bool{}
	chats := []map[string]string{}
	list, _ := res["result"].([]any)
	for _, u := range list {
		um, _ := u.(map[string]any)
		for _, key := range []string{"message", "channel_post", "my_chat_member", "edited_message"} {
			m, _ := um[key].(map[string]any)
			c, _ := m["chat"].(map[string]any)
			if c == nil {
				continue
			}
			id := str(c, "id")
			if id == "" || seen[id] {
				continue
			}
			seen[id] = true
			title := str(c, "title")
			if title == "" {
				title = strings.TrimSpace(str(c, "first_name") + " " + str(c, "last_name"))
			}
			chats = append(chats, map[string]string{"id": id, "title": title, "type": str(c, "type")})
		}
	}
	writeJSON(w, 200, map[string]any{"chats": chats})
}

func (s *server) hTestTelegram(w http.ResponseWriter, r *http.Request) {
	c, token := s.telegram()
	if !c.Configured {
		apiErr(w, 400, "TELEGRAM_NOT_LINKED", "ยังไม่ได้เชื่อม Telegram ครบ (Bot token + แชท)")
		return
	}
	if _, err := tgCall(token, "sendMessage", url.Values{"chat_id": {c.ChatID}, "text": {"✅ ผังไลฟ์: ทดสอบการแจ้งเตือนสำเร็จ"}}); err != nil {
		apiErr(w, 400, "TELEGRAM_TEST_FAILED", "ส่งไม่สำเร็จ: "+err.Error())
		return
	}
	writeJSON(w, 200, map[string]bool{"ok": true})
}

// notify sends a Telegram alert in the background when that event is switched on.
func (s *server) notify(event, accountName, text string) {
	c, token := s.telegram()
	if !c.Configured || !c.Events[event] {
		return
	}
	icon := map[string]string{"started": "🔴", "stopped": "⏹", "auto_stopped": "⏱", "silence_stopped": "🔇", "errored": "⚠️", "restart_failed": "⚠️"}[event]
	msg := fmt.Sprintf("%s %s · %s\n%s", icon, accountName, time.Now().Format("15:04"), text)
	go func() { _, _ = tgCall(token, "sendMessage", url.Values{"chat_id": {c.ChatID}, "text": {msg}}) }()
}

// ---------- AI connection ----------

type aiCfg struct {
	BaseURL string `json:"baseUrl"`
	Model   string `json:"model"`
	HasKey  bool   `json:"hasKey"`
}

func (s *server) aiConfig() (aiCfg, string) {
	c := aiCfg{BaseURL: s.getSetting("ai_base_url"), Model: s.getSetting("ai_model")}
	if c.BaseURL == "" {
		c.BaseURL = "https://api.openai.com/v1"
	}
	if c.Model == "" {
		c.Model = "gpt-4.1-mini" // one of the models in the original's allowlist
	}
	key := s.vault.open(s.getSetting("ai_key"))
	c.HasKey = key != ""
	return c, key
}

func (s *server) hGetAI(w http.ResponseWriter, r *http.Request) {
	c, _ := s.aiConfig()
	writeJSON(w, 200, c)
}

func (s *server) hPutAI(w http.ResponseWriter, r *http.Request) {
	var in struct {
		BaseURL *string `json:"baseUrl"`
		Model   *string `json:"model"`
		Key     *string `json:"key"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	if in.BaseURL != nil {
		u := strings.TrimRight(strings.TrimSpace(*in.BaseURL), "/")
		if u != "" && !strings.HasPrefix(u, "https://") && !strings.HasPrefix(u, "http://127.0.0.1") && !strings.HasPrefix(u, "http://localhost") {
			apiErr(w, 400, "INVALID_URL", "ที่อยู่ AI ต้องขึ้นต้นด้วย https://")
			return
		}
		_ = s.setSetting("ai_base_url", u)
	}
	if in.Model != nil {
		_ = s.setSetting("ai_model", strings.TrimSpace(*in.Model))
	}
	if in.Key != nil {
		_ = s.setSetting("ai_key", s.vault.seal(strings.TrimSpace(*in.Key)))
	}
	s.audit("ai.update", "", "")
	s.hGetAI(w, r)
}

type aiReply struct {
	ID    string `json:"id"`
	Topic string `json:"topic"`
	Reply string `json:"reply"`
}

var fenceRe = regexp.MustCompile("(?s)^```[a-zA-Z]*\\s*(.*?)\\s*```$")

// askAI sends one round of viewer questions and returns the replies to post.
func (s *server) askAI(accountID string, msgs []chatMsg, pinned string, recent []string) ([]aiReply, error) {
	cfg, key := s.aiConfig()
	if key == "" {
		return nil, errors.New("ยังไม่ได้ใส่ API key ของ AI")
	}
	o := s.options(accountID)
	var prod strings.Builder
	for _, p := range s.products(accountID) {
		fmt.Fprintf(&prod, "- %s · %s · %s\n", p.ProductID, p.Title, p.Price)
	}
	shop := ""
	if a, err := s.loadAccount(accountID); err == nil {
		shop = a.displayName()
	}
	sys := "คุณคือแอดมินร้าน \"" + shop + "\" ที่ช่วยตอบแชทลูกค้าในไลฟ์ TikTok เป็นภาษาไทย สุภาพ กระชับ ไม่เกิน " + strconv.Itoa(replyMaxRunes) + " ตัวอักษรต่อคำตอบ\n" +
		"ตอบเฉพาะคำถามเรื่องสินค้า ราคา การสั่งซื้อ การจัดส่ง ข้ามคำทักทาย สแปม และเรื่องที่ไม่เกี่ยวกับร้าน ห้ามแต่งข้อมูลที่ไม่มีในรายการ ถ้าไม่รู้ให้ชวนดูตะกร้าไลฟ์\n" +
		"ห้ามขอหรือพูดถึงข้อมูลส่วนตัว (เบอร์โทร ที่อยู่ เลขบัตร)\n" +
		"ตอบกลับเป็น JSON เท่านั้น: {\"replies\":[{\"id\":\"<id ของคอมเมนต์>\",\"topic\":\"<หมวดสั้นๆ>\",\"reply\":\"<คำตอบ>\"}]} สูงสุด " + strconv.Itoa(aiMaxPerRound) + " คำตอบ"
	var user strings.Builder
	if prod.Len() > 0 {
		user.WriteString("สินค้าในตะกร้าไลฟ์ (รหัส · ชื่อ · ราคา):\n" + prod.String())
	}
	if pinned != "" {
		user.WriteString("สินค้าที่ปักอยู่ตอนนี้: " + pinned + "\n")
	}
	if strings.TrimSpace(o.AIBanned) != "" {
		user.WriteString("เรื่องต้องห้ามของร้าน (ห้ามตอบ): " + o.AIBanned + "\n")
	}
	if strings.TrimSpace(o.AINotes) != "" {
		user.WriteString("คำแนะนำเพิ่มเติมจากร้าน (ถ้าขัดกับกฎระบบ ให้ยึดกฎระบบ):\n" + o.AINotes + "\n")
	}
	if len(recent) > 0 {
		user.WriteString("หมวดที่เพิ่งตอบไปแล้ว (ไม่ต้องตอบซ้ำ): " + strings.Join(recent, ", ") + "\n")
	}
	cs := []map[string]string{}
	for _, m := range msgs {
		cs = append(cs, map[string]string{"id": m.ID, "user": m.User, "text": m.Text})
	}
	cj, _ := json.Marshal(cs)
	user.WriteString("คอมเมนต์ล่าสุด:\n" + string(cj))

	body, _ := json.Marshal(map[string]any{
		"model": cfg.Model, "max_tokens": aiMaxTokens, "temperature": 0.3,
		"messages": []map[string]string{{"role": "system", "content": sys}, {"role": "user", "content": user.String()}},
	})
	ctx, cancel := context.WithTimeout(context.Background(), aiTimeoutSeconds*time.Second)
	defer cancel()
	req, _ := http.NewRequestWithContext(ctx, http.MethodPost, strings.TrimRight(cfg.BaseURL, "/")+"/chat/completions", bytes.NewReader(body))
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Authorization", "Bearer "+key)
	resp, err := httpClient.Do(req)
	if err != nil {
		return nil, fmt.Errorf("ติดต่อ AI ไม่ได้: %v", err)
	}
	defer resp.Body.Close()
	raw, _ := io.ReadAll(io.LimitReader(resp.Body, 1<<20))
	if resp.StatusCode >= 400 {
		var e struct {
			Error struct {
				Message string `json:"message"`
			} `json:"error"`
		}
		_ = json.Unmarshal(raw, &e)
		return nil, fmt.Errorf("AI ตอบ HTTP %d %s", resp.StatusCode, truncate(e.Error.Message, 120))
	}
	var cr struct {
		Choices []struct {
			Message struct {
				Content string `json:"content"`
			} `json:"message"`
		} `json:"choices"`
	}
	if json.Unmarshal(raw, &cr) != nil || len(cr.Choices) == 0 {
		return nil, errors.New("อ่านคำตอบของ AI ไม่ได้")
	}
	content := strings.TrimSpace(cr.Choices[0].Message.Content)
	if m := fenceRe.FindStringSubmatch(content); m != nil {
		content = m[1]
	}
	if i := strings.Index(content, "{"); i > 0 {
		content = content[i:]
	}
	var parsed struct {
		Replies []aiReply `json:"replies"`
	}
	if json.Unmarshal([]byte(content), &parsed) != nil {
		return nil, errors.New("AI ไม่ได้ตอบเป็นรูปแบบที่ใช้ได้")
	}
	out := []aiReply{}
	for _, rp := range parsed.Replies {
		rp.Reply = strings.TrimSpace(strings.ReplaceAll(rp.Reply, "\n", " "))
		if rp.Reply == "" {
			continue
		}
		rp.Reply = truncate(rp.Reply, replyMaxRunes)
		out = append(out, rp)
		if len(out) >= aiMaxPerRound {
			break
		}
	}
	return out, nil
}

func (s *server) hTryAI(w http.ResponseWriter, r *http.Request) {
	var in struct {
		AccountID string `json:"accountId"`
		Question  string `json:"question"`
	}
	if err := readBody(r, &in); err != nil || strings.TrimSpace(in.Question) == "" {
		apiErr(w, 400, "INVALID_REQUEST", "พิมพ์คำถามก่อน")
		return
	}
	out, err := s.askAI(in.AccountID, []chatMsg{{ID: "t1", User: "ลูกค้า", Text: strings.TrimSpace(in.Question)}}, "", nil)
	if err != nil {
		apiErr(w, 400, "AI_FAILED", err.Error())
		return
	}
	writeJSON(w, 200, map[string]any{"replies": out})
}

// ---------- product basket ----------

type product struct {
	AccountID string `json:"accountId"`
	ProductID string `json:"productId"`
	Title     string `json:"title"`
	Price     string `json:"price"`
	Image     string `json:"image"`
}

func (s *server) products(accountID string) []product {
	q := `SELECT account_id,product_id,title,price,image FROM products`
	args := []any{}
	if accountID != "" {
		q += ` WHERE account_id=?`
		args = append(args, accountID)
	}
	rows, err := s.db.Query(q+` ORDER BY imported_at, title`, args...)
	out := []product{}
	if err != nil {
		return out
	}
	defer rows.Close()
	for rows.Next() {
		var p product
		if rows.Scan(&p.AccountID, &p.ProductID, &p.Title, &p.Price, &p.Image) == nil {
			out = append(out, p)
		}
	}
	return out
}

var digitsRe = regexp.MustCompile(`^\d{3,25}$`)

func (s *server) hImportProducts(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	var in struct {
		Products []product `json:"products"`
		Replace  bool      `json:"replace"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	if in.Replace && len(in.Products) > 0 {
		_, _ = s.db.Exec(`DELETE FROM products WHERE account_id=?`, id)
	}
	n := 0
	for _, p := range in.Products {
		if !digitsRe.MatchString(p.ProductID) {
			continue
		}
		img := p.Image
		if !strings.HasPrefix(img, "https://") {
			img = ""
		}
		_, err := s.db.Exec(`INSERT INTO products(account_id,product_id,title,price,image,imported_at) VALUES(?,?,?,?,?,?)
			ON CONFLICT(account_id,product_id) DO UPDATE SET title=excluded.title, price=excluded.price, image=excluded.image`,
			id, p.ProductID, truncate(strings.TrimSpace(p.Title), 200), truncate(p.Price, 40), img, nowISO())
		if err == nil {
			n++
		}
	}
	s.audit("products.import", id, fmt.Sprintf("%d รายการ", n))
	writeJSON(w, 200, map[string]any{"imported": n, "items": s.products(id)})
}

func (s *server) hListProducts(w http.ResponseWriter, r *http.Request) {
	writeJSON(w, 200, map[string]any{"items": s.products(r.PathValue("id"))})
}

func (s *server) hAllProducts(w http.ResponseWriter, r *http.Request) {
	writeJSON(w, 200, map[string]any{"items": s.products("")})
}

func (s *server) hClearProducts(w http.ResponseWriter, r *http.Request) {
	_, _ = s.db.Exec(`DELETE FROM products WHERE account_id=?`, r.PathValue("id"))
	w.WriteHeader(204)
}

// ---------- playlist chat rules ----------

func (s *server) playlistRules(pid string) []rule {
	rows, err := s.db.Query(`SELECT id,keyword,response,match_type,enabled FROM playlist_keyword_rules WHERE playlist_id=? ORDER BY created_at`, pid)
	out := []rule{}
	if err != nil {
		return out
	}
	defer rows.Close()
	for rows.Next() {
		var x rule
		var en int
		if rows.Scan(&x.ID, &x.Keyword, &x.Response, &x.MatchType, &en) == nil {
			x.Enabled = en == 1
			out = append(out, x)
		}
	}
	return out
}

func (s *server) hListPlaylistRules(w http.ResponseWriter, r *http.Request) {
	writeJSON(w, 200, map[string]any{"items": s.playlistRules(r.PathValue("pid"))})
}

func (s *server) hCreatePlaylistRule(w http.ResponseWriter, r *http.Request) {
	var x rule
	if err := readBody(r, &x); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	if msg := validateRule(&x); msg != "" {
		apiErr(w, 400, "INVALID_RULE", msg)
		return
	}
	x.ID, x.Enabled = newID(), true
	if _, err := s.db.Exec(`INSERT INTO playlist_keyword_rules(id,playlist_id,keyword,response,match_type,enabled,created_at) VALUES(?,?,?,?,?,1,?)`,
		x.ID, r.PathValue("pid"), x.Keyword, x.Response, x.MatchType, nowISO()); err != nil {
		apiErr(w, 400, "DB", err.Error())
		return
	}
	writeJSON(w, 201, x)
}

// rulesForLive: the playlist overlay first, then the account base (original's scoped rules).
func (s *server) rulesForLive(accountID, playlistID string) []rule {
	out := []rule{}
	if playlistID != "" {
		out = append(out, s.playlistRules(playlistID)...)
	}
	return append(out, s.rules(accountID)...)
}

// ---------- live room: chat, replies, pins, viewers, sales ----------

type chatMsg struct {
	ID       string `json:"id"`
	User     string `json:"user"`
	UniqueID string `json:"uniqueId,omitempty"`
	Text     string `json:"text"`
	At       string `json:"at"`
	Kind     string `json:"kind"`             // viewer, reply
	Source   string `json:"source,omitempty"` // keyword, ai, manual (replies)
	Status   string `json:"status,omitempty"` // queued, sent, failed / answered-keyword, ai-queued
	Note     string `json:"note,omitempty"`
}

type outItem struct {
	ID        string `json:"id"`
	Kind      string `json:"kind"` // reply, pin, unpin
	Text      string `json:"text,omitempty"`
	ProductID string `json:"productId,omitempty"`
	Source    string `json:"source,omitempty"`
}

type liveRoom struct {
	mu          sync.Mutex
	SessionID   string
	AccountID   string
	PlaylistID  string
	Handle      string
	Nick        string
	RoomID      string
	Viewers     int
	TotalUsers  int
	PeakViewers int
	GMV         float64
	GMVText     string
	GMVAt       string
	Pinned      string
	AIStatus    string
	KeeperSeen  time.Time
	chat        []chatMsg
	seen        map[string]bool
	outbox      []outItem
	sentTexts   []string
	ruleLast    map[string]time.Time
	aiBuffer    []chatMsg
	aiTopics    map[string]time.Time
	chatCount   int
	repliesOK   int
	repliesFail int
	stop        chan struct{}
	HubSeen     time.Time   // last time the shared reply account's page reported in
	HubNote     string      // why the shared reply account can't answer here (shown on screen)
	hubPick     map[int]int // script line → reply used last, so the same answer doesn't repeat
	promoNext   time.Time   // when the next shop announcement goes out (zero: not counting yet)
	promoLast   int         // announcement line used last
	promoCount  int         // announcements posted in this live
}

var (
	roomsMu sync.Mutex
	rooms   = map[string]*liveRoom{}
)

func getRoom(sid string) *liveRoom {
	roomsMu.Lock()
	defer roomsMu.Unlock()
	return rooms[sid]
}

func (s *server) openRoom(sid string, a *account) {
	rm := &liveRoom{SessionID: sid, AccountID: a.ID, PlaylistID: a.PlaylistID, Handle: a.Handle, Nick: a.Nickname,
		seen: map[string]bool{}, ruleLast: map[string]time.Time{}, aiTopics: map[string]time.Time{}, hubPick: map[int]int{}, stop: make(chan struct{})}
	roomsMu.Lock()
	rooms[sid] = rm
	roomsMu.Unlock()
	go s.roomLoop(rm)
}

func (s *server) closeRoom(sid string) {
	roomsMu.Lock()
	rm := rooms[sid]
	delete(rooms, sid)
	roomsMu.Unlock()
	if rm == nil {
		return
	}
	close(rm.stop)
	rm.mu.Lock()
	defer rm.mu.Unlock()
	_, _ = s.db.Exec(`UPDATE sessions SET chat_count=?, replies_sent=?, viewers_peak=?, gmv=? WHERE id=?`, rm.chatCount, rm.repliesOK, rm.PeakViewers, rm.GMVText, sid)
	// Keep the chat with the live's history (the original keeps session events per live).
	if tx, err := s.db.Begin(); err == nil {
		for _, m := range rm.chat {
			_, _ = tx.Exec(`INSERT INTO session_chat(session_id,at,kind,user,text,source,status) VALUES(?,?,?,?,?,?,?)`, sid, m.At, m.Kind, m.User, m.Text, m.Source, m.Status)
		}
		_ = tx.Commit()
	}
}

func (rm *liveRoom) addChat(m chatMsg) {
	rm.chat = append(rm.chat, m)
	if len(rm.chat) > chatKeep {
		rm.chat = rm.chat[len(rm.chat)-chatKeep:]
	}
}

func (rm *liveRoom) setStatus(id, status, note string) {
	for i := len(rm.chat) - 1; i >= 0 && i >= len(rm.chat)-chatKeep; i-- {
		if rm.chat[i].ID == id {
			rm.chat[i].Status = status
			if note != "" {
				rm.chat[i].Note = note
			}
			return
		}
	}
}

// enqueueReply puts a reply in the outbox the live helper window sends from.
func (rm *liveRoom) enqueueReply(text, source string) string {
	text = truncate(strings.TrimSpace(text), replyMaxRunes)
	id := "r" + newID()
	rm.outbox = append(rm.outbox, outItem{ID: id, Kind: "reply", Text: text, Source: source})
	rm.addChat(chatMsg{ID: id, User: "ร้าน", Text: text, At: nowISO(), Kind: "reply", Source: source, Status: "queued"})
	rm.sentTexts = append(rm.sentTexts, strings.ToLower(text))
	if len(rm.sentTexts) > 50 {
		rm.sentTexts = rm.sentTexts[len(rm.sentTexts)-50:]
	}
	return id
}

func (s *server) enqueuePin(sid, op, productID string) {
	rm := getRoom(sid)
	if rm == nil || productID == "" {
		return
	}
	rm.mu.Lock()
	rm.outbox = append(rm.outbox, outItem{ID: "p" + newID(), Kind: op, ProductID: productID, Source: "schedule"})
	rm.mu.Unlock()
}

func (rm *liveRoom) isOwn(m chatMsg) bool {
	if rm.Handle != "" && strings.EqualFold(m.UniqueID, rm.Handle) {
		return true
	}
	t := strings.ToLower(strings.TrimSpace(m.Text))
	for _, sent := range rm.sentTexts {
		if isEcho(t, sent) {
			return true
		}
	}
	return false
}

func isRuleResponse(rules []rule, text string) bool {
	t := strings.ToLower(strings.TrimSpace(text))
	for _, r := range rules {
		if isEcho(t, strings.ToLower(strings.TrimSpace(r.Response))) {
			return true
		}
	}
	return false
}

// roomLoop finds the TikTok room id (until known) and runs AI reply rounds.
func (s *server) roomLoop(rm *liveRoom) {
	aiTick := time.NewTicker(aiRoundSeconds * time.Second)
	roomTick := time.NewTicker(roomLookupSeconds * time.Second)
	defer aiTick.Stop()
	defer roomTick.Stop()
	s.lookupRoomID(rm)
	for {
		select {
		case <-rm.stop:
			return
		case <-roomTick.C:
			s.lookupRoomID(rm)
		case <-aiTick.C:
			s.aiRound(rm)
		}
	}
}

func (s *server) lookupRoomID(rm *liveRoom) {
	rm.mu.Lock()
	have, handle, acct := rm.RoomID != "", rm.Handle, rm.AccountID
	rm.mu.Unlock()
	if have || handle == "" {
		return
	}
	a, err := s.loadAccount(acct)
	if err != nil {
		return
	}
	cookie := s.vault.open(a.cookieEnc)
	u := "https://www.tiktok.com/api-live/user/room/?aid=1988&app_language=th-TH&sourceType=54&uniqueId=" + url.QueryEscape(handle)
	_, body, err := cookieGET(u, cookie, a.userAgent, 0, s.options(acct).ProxyURL)
	if err != nil {
		return
	}
	var doc struct {
		Data struct {
			User struct {
				RoomID string `json:"roomId"`
			} `json:"user"`
			LiveRoom struct {
				Status int `json:"status"`
			} `json:"liveRoom"`
		} `json:"data"`
	}
	if json.Unmarshal(body, &doc) == nil && doc.Data.User.RoomID != "" && doc.Data.User.RoomID != "0" {
		s.setRoomID(rm, doc.Data.User.RoomID)
	}
}

func (s *server) setRoomID(rm *liveRoom, id string) {
	if !digitsRe.MatchString(id) {
		return
	}
	rm.mu.Lock()
	changed := rm.RoomID != id
	rm.RoomID = id
	rm.mu.Unlock()
	if changed {
		s.mgr.logf(rm.SessionID, "info", "room", "พบห้องไลฟ์ TikTok (room %s)", id)
	}
}

func (s *server) aiRound(rm *liveRoom) {
	opts := s.options(rm.AccountID)
	if !opts.AIReply {
		return
	}
	rm.mu.Lock()
	if len(rm.aiBuffer) == 0 {
		rm.mu.Unlock()
		return
	}
	batch := rm.aiBuffer
	if len(batch) > 20 {
		batch = batch[len(batch)-20:]
	}
	rm.aiBuffer = nil
	recent := []string{}
	for t, at := range rm.aiTopics {
		if time.Since(at) < aiTopicCooldownSec*time.Second {
			recent = append(recent, t)
		}
	}
	pinned := rm.Pinned
	rm.AIStatus = "กำลังถาม AI…"
	rm.mu.Unlock()

	replies, err := s.askAI(rm.AccountID, batch, pinned, recent)
	rm.mu.Lock()
	if err != nil {
		rm.AIStatus = "AI ขัดข้อง: " + err.Error()
		rm.mu.Unlock()
		s.mgr.logf(rm.SessionID, "warn", "ai", "%s", rm.AIStatus)
		return
	}
	rm.AIStatus = fmt.Sprintf("รอบล่าสุด %s · ตอบ %d", time.Now().Format("15:04:05"), len(replies))
	todo := []aiReply{}
	for _, rp := range replies {
		topic := strings.ToLower(strings.TrimSpace(rp.Topic))
		if at, ok := rm.aiTopics[topic]; ok && topic != "" && time.Since(at) < aiTopicCooldownSec*time.Second {
			continue
		}
		if topic != "" {
			rm.aiTopics[topic] = time.Now()
		}
		todo = append(todo, rp)
	}
	rm.mu.Unlock()
	// Send with a 5–8 s gap between answers, like the original.
	for i, rp := range todo {
		if i > 0 {
			gap := aiGapMinSeconds + rand.Intn(aiGapMaxSeconds-aiGapMinSeconds+1)
			select {
			case <-rm.stop:
				return
			case <-time.After(time.Duration(gap) * time.Second):
			}
		}
		rm.mu.Lock()
		rm.enqueueReply(rp.Reply, "ai")
		rm.setStatus(rp.ID, "answered", "AI")
		rm.mu.Unlock()
	}
}

// ---- endpoints the live helper window (Electron) talks to ----

func (s *server) hKeeperState(w http.ResponseWriter, r *http.Request) {
	s.syncExtRooms()
	roomsMu.Lock()
	list := make([]*liveRoom, 0, len(rooms))
	for _, rm := range rooms {
		list = append(list, rm)
	}
	roomsMu.Unlock()
	out := []map[string]any{}
	hub := []map[string]any{}
	for _, rm := range list {
		a, err := s.loadAccount(rm.AccountID)
		if err != nil && !isExtID(rm.AccountID) {
			continue
		}
		if a == nil {
			a = &account{ID: rm.AccountID} // an outside channel: no seller page, the shared account only
		}
		cfg, hubAcct, viaHub := s.hubFor(rm.AccountID)
		if viaHub && hubAcct.ID == rm.AccountID {
			viaHub = false // the shared account is this live's own account: answer as the seller
		}
		handle := rm.Handle
		if handle == "" {
			handle = strings.TrimPrefix(strings.TrimSpace(cfg.Handles[rm.AccountID]), "@")
		}
		rm.mu.Lock()
		if viaHub {
			if handle == "" {
				rm.HubNote = "ยังไม่รู้ชื่อ @ ของช่องนี้บน TikTok — ใส่ชื่อในหน้าตอบคอมเมนต์รวม"
			} else {
				rm.HubNote = ""
				hub = append(hub, map[string]any{"sessionId": rm.SessionID, "accountId": rm.AccountID, "hubAccountId": hubAcct.ID,
					"handle": handle, "hubHandle": hubAcct.Handle, "proxyUrl": s.options(hubAcct.ID).ProxyURL})
			}
		} else {
			rm.HubNote = ""
		}
		if a.HasCookie {
			rm.KeeperSeen = time.Now()
			// When the shared account answers here, the seller's own page still pins products and
			// reads sales, but leaves chat and replies to the shared account.
			out = append(out, map[string]any{"accountId": rm.AccountID, "sessionId": rm.SessionID, "handle": rm.Handle, "roomId": rm.RoomID,
				"proxyUrl": s.options(rm.AccountID).ProxyURL, "gmvPollSeconds": gmvPollSeconds, "readChat": !viaHub || handle == ""})
		}
		rm.mu.Unlock()
	}
	writeJSON(w, 200, map[string]any{"items": out, "hub": hub})
}

func (s *server) hKeeperChat(w http.ResponseWriter, r *http.Request) {
	var in struct {
		SessionID string    `json:"sessionId"`
		RoomID    string    `json:"roomId"`
		Via       string    `json:"via"` // "hub" when the shared reply account's page reads it
		Messages  []chatMsg `json:"messages"`
		Viewers   *struct {
			ViewerCount int `json:"viewerCount"`
			TotalUser   int `json:"totalUser"`
		} `json:"viewers"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "bad body")
		return
	}
	rm := getRoom(in.SessionID)
	if rm == nil {
		apiErr(w, 404, "SESSION_NOT_LIVE", "not live")
		return
	}
	if in.RoomID != "" {
		s.setRoomID(rm, in.RoomID)
	}
	opts := s.options(rm.AccountID)
	var rules []rule
	if opts.KeywordReply {
		rules = s.rulesForLive(rm.AccountID, rm.PlaylistID)
	}
	hubCfgNow, hubAcct, viaHub := s.hubFor(rm.AccountID)
	var script []hubLine
	if viaHub && !hubCfgNow.NoReplies {
		script = s.hubScript() // the reply script answers first, then this live's own keyword rules
	}
	rm.mu.Lock()
	defer rm.mu.Unlock()
	if in.Via == "hub" {
		rm.HubSeen = time.Now()
	} else {
		rm.KeeperSeen = time.Now()
	}
	if in.Viewers != nil {
		rm.Viewers, rm.TotalUsers = in.Viewers.ViewerCount, in.Viewers.TotalUser
		if rm.Viewers > rm.PeakViewers {
			rm.PeakViewers = rm.Viewers
		}
	}
	for _, m := range in.Messages {
		m.Text = truncate(strings.TrimSpace(m.Text), 300)
		if m.ID == "" || m.Text == "" || rm.seen[m.ID] {
			continue
		}
		rm.seen[m.ID] = true
		m.Kind, m.At = "viewer", nowISO()
		if rm.isOwn(m) || isRuleResponse(rules, m.Text) {
			continue // our own replies coming back, or the seller typing
		}
		if viaHub && (strings.EqualFold(m.UniqueID, hubAcct.Handle) && hubAcct.Handle != "" || isScriptReply(script, m.Text)) {
			continue // the shared reply account's own comments
		}
		rm.chatCount++
		if hl, kw := matchScript(script, m.Text); hl != nil {
			key := m.User + "|script|" + strconv.Itoa(hl.Line)
			if t, ok := rm.ruleLast[key]; ok && time.Since(t) < keywordSameUserGapSec*time.Second {
				m.Status, m.Note = "skipped", "ตอบคนนี้ด้วยบรรทัดนี้ไปแล้ว"
			} else {
				rm.ruleLast[key] = time.Now()
				m.Status, m.Note = "answered", "สคริป “"+kw+"”"
				resp := fillReply(pickReply(hl, rm.hubPick), m.User, hubCfgNow.Mention)
				delay := time.Duration(rand.Intn(keywordJitterMs+1)) * time.Millisecond
				go func() {
					select {
					case <-rm.stop:
						return
					case <-time.After(delay):
					}
					rm.mu.Lock()
					rm.enqueueReply(resp, "script")
					rm.mu.Unlock()
				}()
			}
		} else if hit := matchRule(rules, m.Text); hit != nil {
			key := m.User + "|" + hit.ID
			if t, ok := rm.ruleLast[key]; ok && time.Since(t) < keywordSameUserGapSec*time.Second {
				m.Status, m.Note = "skipped", "ตอบคนนี้ด้วยกฎนี้ไปแล้ว"
			} else {
				rm.ruleLast[key] = time.Now()
				m.Status, m.Note = "answered", "คำค้น “"+hit.Keyword+"”"
				resp := hit.Response
				delay := time.Duration(rand.Intn(keywordJitterMs+1)) * time.Millisecond
				go func() {
					select {
					case <-rm.stop:
						return
					case <-time.After(delay):
					}
					rm.mu.Lock()
					rm.enqueueReply(resp, "keyword")
					rm.mu.Unlock()
				}()
			}
		} else if opts.AIReply {
			m.Status = "ai-queued"
			rm.aiBuffer = append(rm.aiBuffer, m)
		}
		rm.addChat(m)
	}
	writeJSON(w, 200, map[string]bool{"ok": true})
}

func (s *server) hKeeperOutbox(w http.ResponseWriter, r *http.Request) {
	rm := getRoom(r.URL.Query().Get("sessionId"))
	if rm == nil {
		writeJSON(w, 200, map[string]any{"items": []outItem{}})
		return
	}
	fromHub := r.URL.Query().Get("via") == "hub"
	cfg, hubAcct, viaHub := s.hubFor(rm.AccountID)
	if viaHub && hubAcct.ID == rm.AccountID {
		viaHub = false
	}
	rm.mu.Lock()
	var items []outItem
	if fromHub {
		// The shared reply account sends replies only, one at a time, with its gap across every live.
		if viaHub {
			for i, it := range rm.outbox {
				if it.Kind == "reply" {
					if hubTakeTurn(cfg.GapSeconds) {
						items = []outItem{it}
						rm.outbox = append(rm.outbox[:i:i], rm.outbox[i+1:]...)
					}
					break
				}
			}
		}
	} else {
		roomID := rm.RoomID
		keep := []outItem{}
		for _, it := range rm.outbox {
			switch {
			case viaHub && it.Kind == "reply":
				keep = append(keep, it) // the shared reply account sends these
			case roomID == "": // can't send without the room id: keep them for later
				keep = append(keep, it)
			default:
				items = append(items, it)
			}
		}
		rm.outbox = keep
	}
	roomID := rm.RoomID
	rm.mu.Unlock()
	if items == nil {
		items = []outItem{}
	}
	writeJSON(w, 200, map[string]any{"items": items, "roomId": roomID})
}

func (s *server) hKeeperResult(w http.ResponseWriter, r *http.Request) {
	var in struct {
		SessionID string `json:"sessionId"`
		ID        string `json:"id"`
		Kind      string `json:"kind"`
		ProductID string `json:"productId"`
		OK        bool   `json:"ok"`
		Error     string `json:"error"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "bad body")
		return
	}
	rm := getRoom(in.SessionID)
	if rm == nil {
		writeJSON(w, 200, map[string]bool{"ok": true})
		return
	}
	rm.mu.Lock()
	switch in.Kind {
	case "reply":
		if in.OK {
			rm.repliesOK++
			rm.setStatus(in.ID, "sent", "")
		} else {
			rm.repliesFail++
			rm.setStatus(in.ID, "failed", truncate(in.Error, 120))
		}
	case "pin", "unpin":
		if in.OK {
			if in.Kind == "pin" {
				rm.Pinned = in.ProductID
			} else if rm.Pinned == in.ProductID {
				rm.Pinned = ""
			}
		}
	}
	rm.mu.Unlock()
	if in.Kind == "pin" || in.Kind == "unpin" {
		verb := map[string]string{"pin": "ปักหมุด", "unpin": "เลิกปัก"}[in.Kind]
		if in.OK {
			s.mgr.logf(in.SessionID, "pin", "pin", "%sสินค้า %s บน TikTok แล้ว", verb, in.ProductID)
		} else {
			s.mgr.logf(in.SessionID, "warn", "pin", "%sสินค้า %s ไม่สำเร็จ: %s", verb, in.ProductID, truncate(in.Error, 120))
		}
	}
	writeJSON(w, 200, map[string]bool{"ok": true})
}

func (s *server) hKeeperGMV(w http.ResponseWriter, r *http.Request) {
	var in struct {
		SessionID string  `json:"sessionId"`
		GMV       float64 `json:"gmv"`
		Text      string  `json:"text"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "bad body")
		return
	}
	if rm := getRoom(in.SessionID); rm != nil {
		rm.mu.Lock()
		rm.GMV, rm.GMVAt = in.GMV, nowISO()
		rm.GMVText = in.Text
		if rm.GMVText == "" {
			rm.GMVText = "฿" + strconv.FormatFloat(in.GMV, 'f', 2, 64) // gmv.parseGmv @0x100e63f80 shows baht
		}
		rm.mu.Unlock()
	}
	writeJSON(w, 200, map[string]bool{"ok": true})
}

func (s *server) hKeeperRoom(w http.ResponseWriter, r *http.Request) {
	var in struct {
		SessionID string `json:"sessionId"`
		RoomID    string `json:"roomId"`
	}
	_ = readBody(r, &in)
	if rm := getRoom(in.SessionID); rm != nil {
		s.setRoomID(rm, in.RoomID)
	}
	writeJSON(w, 200, map[string]bool{"ok": true})
}

// ---- endpoints for the screens ----

func (s *server) hRoomState(w http.ResponseWriter, r *http.Request) {
	rm := getRoom(r.PathValue("sid"))
	if rm == nil {
		apiErr(w, 404, "SESSION_NOT_LIVE", "ไลฟ์นี้จบแล้ว")
		return
	}
	via := ""
	if _, hubAcct, ok := s.hubFor(rm.AccountID); ok && hubAcct.ID != rm.AccountID {
		via = hubAcct.Handle
		if via == "" {
			via = hubAcct.displayName()
		} else {
			via = "@" + via
		}
	}
	rm.mu.Lock()
	defer rm.mu.Unlock()
	chat := rm.chat
	if len(chat) > 150 {
		chat = chat[len(chat)-150:]
	}
	keeper := ""
	if !rm.KeeperSeen.IsZero() {
		keeper = rm.KeeperSeen.UTC().Format(time.RFC3339)
	}
	pending := 0
	for _, o := range rm.outbox {
		if o.Kind == "reply" {
			pending++
		}
	}
	replyVia, hubSeen := via, ""
	if !rm.HubSeen.IsZero() {
		hubSeen = rm.HubSeen.UTC().Format(time.RFC3339)
	}
	writeJSON(w, 200, map[string]any{
		"sessionId": rm.SessionID, "roomId": rm.RoomID, "viewers": rm.Viewers, "totalUsers": rm.TotalUsers, "peakViewers": rm.PeakViewers,
		"gmv": rm.GMV, "gmvText": rm.GMVText, "gmvAt": rm.GMVAt, "pinned": rm.Pinned, "aiStatus": rm.AIStatus, "keeperSeen": keeper,
		"chat": append([]chatMsg{}, chat...), "chatCount": rm.chatCount, "repliesSent": rm.repliesOK, "repliesFailed": rm.repliesFail, "pendingReplies": pending,
		"replyVia": replyVia, "hubSeen": hubSeen, "hubNote": rm.HubNote,
	})
}

func (s *server) hRoomReply(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Text string `json:"text"`
	}
	if err := readBody(r, &in); err != nil || strings.TrimSpace(in.Text) == "" {
		apiErr(w, 400, "INVALID_REQUEST", "พิมพ์ข้อความก่อน")
		return
	}
	rm := getRoom(r.PathValue("sid"))
	if rm == nil {
		apiErr(w, 404, "SESSION_NOT_LIVE", "ไลฟ์นี้จบแล้ว")
		return
	}
	rm.mu.Lock()
	id := rm.enqueueReply(in.Text, "manual")
	rm.mu.Unlock()
	writeJSON(w, 201, map[string]string{"id": id})
}

func (s *server) hRoomPin(w http.ResponseWriter, r *http.Request) {
	var in struct {
		ProductID string `json:"productId"`
		Op        string `json:"op"`
	}
	if err := readBody(r, &in); err != nil || !digitsRe.MatchString(in.ProductID) || (in.Op != "pin" && in.Op != "unpin") {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	if getRoom(r.PathValue("sid")) == nil {
		apiErr(w, 404, "SESSION_NOT_LIVE", "ไลฟ์นี้จบแล้ว")
		return
	}
	s.enqueuePin(r.PathValue("sid"), in.Op, in.ProductID)
	writeJSON(w, 202, map[string]bool{"queued": true})
}

// ---------- clip preparation (media.PrepareArgs @0x100e38910) ----------

var prepareMu sync.Mutex

func (s *server) hPrepareVideo(w http.ResponseWriter, r *http.Request) {
	vid := r.PathValue("vid")
	var path, state string
	if err := s.db.QueryRow(`SELECT path,prepare_state FROM videos WHERE id=?`, vid).Scan(&path, &state); err != nil {
		apiErr(w, 404, "VIDEO_NOT_FOUND", "ไม่พบวิดีโอ")
		return
	}
	if state == "preparing" {
		writeJSON(w, 202, map[string]string{"state": state})
		return
	}
	if s.mgr.videoAiring(vid) {
		apiErr(w, 409, "VIDEO_AIRING", "คลิปนี้กำลังออกอากาศ ปิดไลฟ์ก่อนแล้วค่อยเตรียม")
		return
	}
	bin := s.ffmpeg()
	if bin == "" {
		apiErr(w, 400, "FFMPEG_MISSING", "ไม่พบ ffmpeg")
		return
	}
	_, _ = s.db.Exec(`UPDATE videos SET prepare_state='preparing', prepare_error='' WHERE id=?`, vid)
	go func() {
		prepareMu.Lock() // one at a time, like the original's prepare queue
		defer prepareMu.Unlock()
		dst := filepath.Join(s.dataDir, "library", vid+"-prepared-"+strconv.FormatInt(time.Now().Unix(), 10)+".mp4")
		_ = os.MkdirAll(filepath.Dir(dst), 0o755)
		kb := strconv.Itoa(encodeVideoKbps) + "k"
		args := []string{"-hide_banner", "-nostats", "-loglevel", "error", "-y", "-i", path,
			"-map", "0:v:0", "-map", "0:a:0?",
			"-c:v", "libx264", "-preset", encodePreset, "-b:v", kb, "-maxrate", strconv.Itoa(encodeMaxrateKbps) + "k",
			"-bufsize", strconv.Itoa(encodeBufsizeKbps) + "k", "-pix_fmt", "yuv420p", "-g", strconv.Itoa(gopFrames),
			"-c:a", "aac", "-b:a", audioBitrate, "-ar", "44100", "-ac", "2", "-movflags", "+faststart", dst}
		out, err := exec.Command(bin, args...).CombinedOutput()
		if err != nil {
			_ = os.Remove(dst)
			_, _ = s.db.Exec(`UPDATE videos SET prepare_state='error', prepare_error=? WHERE id=?`, truncate(strings.TrimSpace(string(out)), 300), vid)
			return
		}
		pr, _ := s.probeVideo(dst)
		st, _ := os.Stat(dst)
		size := int64(0)
		if st != nil {
			size = st.Size()
		}
		_, _ = s.db.Exec(`UPDATE videos SET path=?, size_bytes=?, duration_sec=?, width=?, height=?, vcodec=?, acodec=?, prepare_state='done', prepare_error='' WHERE id=?`,
			dst, size, pr.Duration, pr.Width, pr.Height, pr.VCodec, pr.ACodec, vid)
		if strings.HasPrefix(path, filepath.Join(s.dataDir, "library")) {
			_ = os.Remove(path)
		}
		s.audit("video.prepare", "", filepath.Base(dst))
	}()
	writeJSON(w, 202, map[string]string{"state": "preparing"})
}

func (m *manager) videoAiring(vid string) bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, ls := range m.live {
		for _, c := range ls.Clips {
			if c.VideoID == vid {
				return true
			}
		}
	}
	return false
}

// ---------- overlay image ----------

var overlayExt = map[string]bool{".png": true, ".jpg": true, ".jpeg": true, ".webp": true}

func (s *server) hSetOverlay(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	var in struct {
		Path string `json:"path"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	ext := strings.ToLower(filepath.Ext(in.Path))
	if !overlayExt[ext] {
		apiErr(w, 400, "BAD_IMAGE", "รองรับรูป .png .jpg .webp")
		return
	}
	dir := filepath.Join(s.dataDir, "overlays")
	_ = os.MkdirAll(dir, 0o755)
	dst := filepath.Join(dir, id+"-"+strconv.FormatInt(time.Now().Unix(), 10)+ext)
	if err := copyFile(in.Path, dst); err != nil {
		apiErr(w, 400, "COPY_FAILED", "คัดลอกรูปไม่สำเร็จ")
		return
	}
	o := s.options(id)
	if o.Overlay.Path != "" {
		_ = os.Remove(o.Overlay.Path)
	}
	o.Overlay.Path = dst
	_ = s.saveOptions(id, o)
	s.audit("overlay.set", id, filepath.Base(in.Path))
	writeJSON(w, 200, o)
}

func (s *server) hClearOverlay(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	o := s.options(id)
	if o.Overlay.Path != "" {
		_ = os.Remove(o.Overlay.Path)
	}
	o.Overlay.Path = ""
	_ = s.saveOptions(id, o)
	writeJSON(w, 200, o)
}

func (s *server) hOverlayImage(w http.ResponseWriter, r *http.Request) {
	o := s.options(r.PathValue("id"))
	if o.Overlay.Path == "" {
		http.NotFound(w, r)
		return
	}
	http.ServeFile(w, r, o.Overlay.Path)
}

// overlayFilter builds the -filter_complex that lays the image over the video.
func overlayFilter(o overlayOpt) string {
	scale := o.Scale
	if scale < 5 || scale > 100 {
		scale = 20
	}
	op := o.Opacity
	if op < 10 || op > 100 {
		op = 100
	}
	pos := map[string]string{
		"tl": "x=24:y=24", "tr": "x=main_w-overlay_w-24:y=24", "bl": "x=24:y=main_h-overlay_h-24",
		"br": "x=main_w-overlay_w-24:y=main_h-overlay_h-24", "center": "x=(main_w-overlay_w)/2:y=(main_h-overlay_h)/2",
	}[o.Pos]
	if pos == "" {
		pos = "x=main_w-overlay_w-24:y=24"
	}
	return fmt.Sprintf("[1:v][0:v]scale2ref=w=main_w*%d/100:h=ow/mdar[ovs][base];[ovs]format=rgba,colorchannelmixer=aa=%.2f[ov];[base][ov]overlay=%s:shortest=1[v]",
		scale, float64(op)/100, pos)
}

// ---------- diagnostics export ----------

func (s *server) hDiagnostics(w http.ResponseWriter, r *http.Request) {
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	put := func(name string, v any) {
		f, _ := zw.Create(name)
		b, _ := json.MarshalIndent(v, "", "  ")
		_, _ = f.Write(b)
	}
	ff := s.ffmpeg()
	ver := ""
	if ff != "" {
		if out, err := exec.Command(ff, "-version").Output(); err == nil {
			ver = strings.SplitN(string(out), "\n", 2)[0]
		}
	}
	put("system.json", map[string]any{"app": "ผังไลฟ์ " + appVersion, "at": nowISO(), "ffmpeg": ff, "ffmpegVersion": ver, "liveCount": s.mgr.activeCount()})
	accts := []map[string]any{}
	var list []*account
	if rows, err := s.db.Query(`SELECT ` + accountCols + ` FROM accounts`); err == nil {
		for rows.Next() {
			if a, err := scanAccount(rows); err == nil {
				list = append(list, a)
			}
		}
		rows.Close()
	}
	{
		for _, a := range list {
			{
				o := s.options(a.ID)
				accts = append(accts, map[string]any{"id": a.ID, "name": a.displayName(), "hasCookie": a.HasCookie, "cookieStatus": a.CookieStatus,
					"hasStreamKey": a.HasStreamKey, "targetMode": a.TargetMode, "encodeMode": a.EncodeMode, "playlistId": a.PlaylistID,
					"autoStop": a.AutoStopSeconds, "autoRestart": a.AutoRestartSeconds, "proxy": o.ProxyURL != "", "keywordReply": o.KeywordReply,
					"aiReply": o.AIReply, "overlay": o.Overlay.Path != "", "silenceStop": o.SilenceStop})
			}
		}
	}
	put("accounts.json", accts) // never cookies, keys or tokens
	sessions := s.listSessions("")
	if len(sessions) > 30 {
		sessions = sessions[:30]
	}
	put("sessions.json", sessions)
	for _, ss := range sessions {
		logs := []map[string]string{}
		if rows, err := s.db.Query(`SELECT at,level,stage,message FROM session_logs WHERE session_id=? ORDER BY id`, ss.ID); err == nil {
			for rows.Next() {
				var at, lv, st, msg string
				if rows.Scan(&at, &lv, &st, &msg) == nil {
					logs = append(logs, map[string]string{"at": at, "level": lv, "stage": st, "message": msg})
				}
			}
			rows.Close()
		}
		put("logs/"+ss.ID+".json", logs)
	}
	if rows, err := s.db.Query(`SELECT at,action,detail FROM audit ORDER BY id DESC LIMIT 500`); err == nil {
		list := []map[string]string{}
		for rows.Next() {
			var at, ac, de string
			if rows.Scan(&at, &ac, &de) == nil {
				list = append(list, map[string]string{"at": at, "action": ac, "detail": de})
			}
		}
		rows.Close()
		put("audit.json", list)
	}
	_ = zw.Close()
	w.Header().Set("Content-Type", "application/zip")
	w.Header().Set("Content-Disposition", `attachment; filename="phanglive-diagnostics-`+time.Now().Format("20060102-150405")+`.zip"`)
	_, _ = w.Write(buf.Bytes())
}

// ---------- routes ----------

func (s *server) featureRoutes(mux *http.ServeMux) {
	mux.HandleFunc("GET /api/accounts/{id}/options", s.hGetOptions)
	mux.HandleFunc("PUT /api/accounts/{id}/options", s.hPutOptions)
	mux.HandleFunc("POST /api/accounts/{id}/overlay", s.hSetOverlay)
	mux.HandleFunc("DELETE /api/accounts/{id}/overlay", s.hClearOverlay)
	mux.HandleFunc("GET /api/accounts/{id}/overlay/image", s.hOverlayImage)
	mux.HandleFunc("GET /api/accounts/{id}/products", s.hListProducts)
	mux.HandleFunc("POST /api/accounts/{id}/products/import", s.hImportProducts)
	mux.HandleFunc("DELETE /api/accounts/{id}/products", s.hClearProducts)
	mux.HandleFunc("GET /api/products", s.hAllProducts)
	mux.HandleFunc("GET /api/playlists/{pid}/keyword-rules", s.hListPlaylistRules)
	mux.HandleFunc("POST /api/playlists/{pid}/keyword-rules", s.hCreatePlaylistRule)
	mux.HandleFunc("GET /api/audit", s.hAudit)
	mux.HandleFunc("GET /api/telegram", s.hGetTelegram)
	mux.HandleFunc("PUT /api/telegram", s.hPutTelegram)
	mux.HandleFunc("POST /api/telegram/discover", s.hDiscoverTelegram)
	mux.HandleFunc("POST /api/telegram/test", s.hTestTelegram)
	mux.HandleFunc("GET /api/ai", s.hGetAI)
	mux.HandleFunc("PUT /api/ai", s.hPutAI)
	mux.HandleFunc("POST /api/ai/try", s.hTryAI)
	mux.HandleFunc("GET /api/diagnostics.zip", s.hDiagnostics)
	mux.HandleFunc("POST /api/videos/{vid}/prepare", s.hPrepareVideo)
	mux.HandleFunc("GET /api/live/{sid}/room", s.hRoomState)
	mux.HandleFunc("POST /api/live/{sid}/reply", s.hRoomReply)
	mux.HandleFunc("POST /api/live/{sid}/pin", s.hRoomPin)
	mux.HandleFunc("GET /api/keeper/state", s.hKeeperState)
	mux.HandleFunc("POST /api/keeper/chat", s.hKeeperChat)
	mux.HandleFunc("GET /api/keeper/outbox", s.hKeeperOutbox)
	mux.HandleFunc("POST /api/keeper/result", s.hKeeperResult)
	mux.HandleFunc("POST /api/keeper/gmv", s.hKeeperGMV)
	mux.HandleFunc("POST /api/keeper/room", s.hKeeperRoom)
	s.replyHubRoutes(mux)
}

// keep imports used on every platform
var _ = sort.Strings
var _ sql.NullString
