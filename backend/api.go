package main

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"
)

const (
	maxKeywordLen  = 64  // QATab.tsx MAX_KEYWORD
	maxResponseLen = 500 // QATab.tsx MAX_RESPONSE
	maxPlaylistLen = 200 // CreatePlaylistDialog.tsx MAX_NAME
	maxCueSeconds  = 86400
	echoMinWeight  = 298 // keywordreply.isEcho @0x100ee7990 (cmp #0x12a)
)

type account struct {
	ID                 string `json:"id"`
	Name               string `json:"name"`
	Nickname           string `json:"nickname"`
	Handle             string `json:"handle"`
	UID                string `json:"uid"`
	HasCookie          bool   `json:"hasCookie"`
	CookieStatus       string `json:"cookieStatus"`
	VerifiedAt         string `json:"verifiedAt"`
	RTMPURL            string `json:"rtmpUrl"`
	HasStreamKey       bool   `json:"hasStreamKey"`
	Title              string `json:"title"`
	PlaylistID         string `json:"playlistId"`
	EncodeMode         string `json:"encodeMode"`
	TargetMode         string `json:"targetMode"`
	AutoStopSeconds    *int64 `json:"autoStopSeconds"`
	AutoRestartSeconds *int64 `json:"autoRestartSeconds"`
	CreatedAt          string `json:"createdAt"`
	cookieEnc          string
	streamKeyEnc       string
	userAgent          string
}

func (a *account) displayName() string {
	for _, s := range []string{a.Name, a.Nickname, a.Handle} {
		if s != "" {
			return s
		}
	}
	return "บัญชีไม่มีชื่อ"
}

const accountCols = `id,name,nickname,handle,uid,cookie_enc,cookie_status,verified_at,rtmp_url,stream_key_enc,title,playlist_id,encode_mode,target_mode,auto_stop_seconds,auto_restart_seconds,created_at,user_agent`

func scanAccount(r interface{ Scan(...any) error }) (*account, error) {
	var a account
	var stop, restart sql.NullInt64
	if err := r.Scan(&a.ID, &a.Name, &a.Nickname, &a.Handle, &a.UID, &a.cookieEnc, &a.CookieStatus, &a.VerifiedAt,
		&a.RTMPURL, &a.streamKeyEnc, &a.Title, &a.PlaylistID, &a.EncodeMode, &a.TargetMode, &stop, &restart, &a.CreatedAt, &a.userAgent); err != nil {
		return nil, err
	}
	a.AutoStopSeconds, a.AutoRestartSeconds = nullInt(stop), nullInt(restart)
	a.HasCookie, a.HasStreamKey = a.cookieEnc != "", a.streamKeyEnc != ""
	return &a, nil
}

func (s *server) loadAccount(id string) (*account, error) {
	return scanAccount(s.db.QueryRow(`SELECT `+accountCols+` FROM accounts WHERE id=?`, id))
}

func (s *server) loadClips(playlistID string) ([]clip, string, error) {
	var name string
	if err := s.db.QueryRow(`SELECT name FROM playlists WHERE id=?`, playlistID).Scan(&name); err != nil {
		return nil, "", err
	}
	rows, err := s.db.Query(`SELECT i.id, v.id, v.filename, v.path, v.duration_sec FROM playlist_items i JOIN videos v ON v.id=i.video_id WHERE i.playlist_id=? ORDER BY i.position`, playlistID)
	if err != nil {
		return nil, "", err
	}
	defer rows.Close()
	var out []clip
	for rows.Next() {
		var c clip
		if err := rows.Scan(&c.ItemID, &c.VideoID, &c.Name, &c.Path, &c.Duration); err != nil {
			return nil, "", err
		}
		out = append(out, c)
	}
	rows.Close()
	for i := range out {
		out[i].Cues, _ = s.loadCues(out[i].ItemID)
	}
	return out, name, nil
}

// clipFormatWarning: in pass-through mode every clip must share size and codecs.
func (s *server) clipFormatWarning(clips []clip) string {
	formats := map[string]bool{}
	for _, c := range clips {
		var w, h int
		var vc, ac string
		if s.db.QueryRow(`SELECT width,height,vcodec,acodec FROM videos WHERE id=?`, c.VideoID).Scan(&w, &h, &vc, &ac) == nil {
			formats[fmt.Sprintf("%dx%d %s %s", w, h, vc, ac)] = true
		}
	}
	if len(formats) > 1 {
		return "คลิปในเพลย์ลิสต์มีขนาด/รูปแบบต่างกัน — โหมดส่งต่อไฟล์ตรงอาจภาพค้างตอนเปลี่ยนคลิป แนะนำกด “เตรียมคลิป” ในคลังวิดีโอ หรือเปลี่ยนเป็นเข้ารหัสใหม่"
	}
	return ""
}

func (s *server) loadCues(itemID string) ([]pinCue, error) {
	rows, err := s.db.Query(`SELECT id,product,offset_seconds,duration_seconds,product_id FROM pin_cues WHERE item_id=? ORDER BY offset_seconds`, itemID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []pinCue{}
	for rows.Next() {
		var c pinCue
		if err := rows.Scan(&c.ID, &c.Product, &c.OffsetSeconds, &c.DurationSeconds, &c.ProductID); err != nil {
			return nil, err
		}
		out = append(out, c)
	}
	return out, nil
}

func (s *server) getSetting(k string) string {
	var v string
	_ = s.db.QueryRow(`SELECT value FROM settings WHERE key=?`, k).Scan(&v)
	return v
}

func (s *server) setSetting(k, v string) error {
	_, err := s.db.Exec(`INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value`, k, v)
	return err
}

// ---------- helpers ----------

func writeJSON(w http.ResponseWriter, code int, v any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(code)
	_ = json.NewEncoder(w).Encode(v)
}

func apiErr(w http.ResponseWriter, code int, errCode, msg string) {
	writeJSON(w, code, map[string]any{"error": map[string]string{"code": errCode, "message": msg}})
}

func readBody(r *http.Request, v any) error {
	return json.NewDecoder(io.LimitReader(r.Body, 1<<20)).Decode(v)
}

func (s *server) routes(mux *http.ServeMux) {
	mux.HandleFunc("GET /api/health", func(w http.ResponseWriter, r *http.Request) {
		writeJSON(w, 200, map[string]any{"ok": true, "version": appVersion})
	})
	mux.HandleFunc("GET /api/system", s.hSystem)
	mux.HandleFunc("PUT /api/settings", s.hPutSettings)

	mux.HandleFunc("GET /api/accounts", s.hListAccounts)
	mux.HandleFunc("POST /api/accounts", s.hCreateAccount)
	mux.HandleFunc("GET /api/accounts/{id}", s.hGetAccount)
	mux.HandleFunc("PUT /api/accounts/{id}", s.hUpdateAccount)
	mux.HandleFunc("DELETE /api/accounts/{id}", s.hDeleteAccount)
	mux.HandleFunc("POST /api/accounts/{id}/cookie", s.hSetCookie)
	mux.HandleFunc("DELETE /api/accounts/{id}/cookie", s.hClearCookie)
	mux.HandleFunc("POST /api/accounts/{id}/verify", s.hVerify)
	mux.HandleFunc("POST /api/accounts/{id}/api-call", s.hAPICall)
	mux.HandleFunc("GET /api/accounts/{id}/keyword-rules", s.hListRules)
	mux.HandleFunc("POST /api/accounts/{id}/keyword-rules", s.hCreateRule)
	mux.HandleFunc("PUT /api/keyword-rules/{rid}", s.hUpdateRule)
	mux.HandleFunc("DELETE /api/keyword-rules/{rid}", s.hDeleteRule)
	mux.HandleFunc("POST /api/accounts/{id}/keyword-test", s.hTestRules)
	mux.HandleFunc("POST /api/accounts/{id}/live", s.hStartLive)
	mux.HandleFunc("DELETE /api/accounts/{id}/live", s.hStopLive)
	mux.HandleFunc("GET /api/live", s.hLiveAll)

	mux.HandleFunc("GET /api/sessions", s.hSessions)
	mux.HandleFunc("GET /api/sessions/summary", s.hSessionSummary)
	mux.HandleFunc("GET /api/sessions/{sid}", s.hSession)

	mux.HandleFunc("GET /api/videos", s.hListVideos)
	mux.HandleFunc("POST /api/videos/import", s.hImportVideos)
	mux.HandleFunc("DELETE /api/videos/{vid}", s.hDeleteVideo)
	mux.HandleFunc("GET /api/videos/{vid}/thumb", s.hThumb)
	mux.HandleFunc("GET /api/videos/{vid}/file", s.hVideoFile)

	mux.HandleFunc("GET /api/playlists", s.hListPlaylists)
	mux.HandleFunc("POST /api/playlists", s.hCreatePlaylist)
	mux.HandleFunc("PUT /api/playlists/{pid}", s.hRenamePlaylist)
	mux.HandleFunc("DELETE /api/playlists/{pid}", s.hDeletePlaylist)
	mux.HandleFunc("POST /api/playlists/{pid}/items", s.hAddItems)
	mux.HandleFunc("PUT /api/playlists/{pid}/order", s.hReorder)
	mux.HandleFunc("DELETE /api/playlist-items/{iid}", s.hRemoveItem)
	mux.HandleFunc("PUT /api/playlist-items/{iid}/pin-cues", s.hPutCues)
	s.featureRoutes(mux)
}

// ---------- system ----------

func (s *server) hSystem(w http.ResponseWriter, r *http.Request) {
	ff := s.ffmpeg()
	writeJSON(w, 200, map[string]any{
		"version": appVersion, "dataDir": s.dataDir, "ffmpeg": ff, "ffmpegFound": ff != "",
		"ffprobe": s.ffprobe(), "ffmpegPath": s.getSetting("ffmpeg_path"),
		"liveCount": s.mgr.activeCount(),
	})
}

func (s *server) hPutSettings(w http.ResponseWriter, r *http.Request) {
	var in map[string]string
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	for k, v := range in {
		if k != "ffmpeg_path" {
			continue
		}
		_ = s.setSetting(k, strings.TrimSpace(v))
	}
	s.hSystem(w, r)
}

// ---------- accounts ----------

type accountView struct {
	*account
	Live         *liveStatus `json:"live"`
	NextRestart  string      `json:"nextRestartAt"`
	ClipCount    int         `json:"clipCount"`
	PlaylistName string      `json:"playlistName"`
}

func (s *server) view(a *account) accountView {
	st, nr := s.mgr.Status(a.ID)
	v := accountView{account: a, Live: st, NextRestart: nr}
	if a.PlaylistID != "" {
		_ = s.db.QueryRow(`SELECT p.name, (SELECT COUNT(*) FROM playlist_items i WHERE i.playlist_id=p.id) FROM playlists p WHERE p.id=?`, a.PlaylistID).Scan(&v.PlaylistName, &v.ClipCount)
	}
	return v
}

func (s *server) hListAccounts(w http.ResponseWriter, r *http.Request) {
	rows, err := s.db.Query(`SELECT ` + accountCols + ` FROM accounts ORDER BY created_at`)
	if err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	var list []*account
	for rows.Next() {
		a, err := scanAccount(rows)
		if err == nil {
			list = append(list, a)
		}
	}
	rows.Close()
	out := []accountView{}
	for _, a := range list {
		out = append(out, s.view(a))
	}
	writeJSON(w, 200, map[string]any{"items": out})
}

func (s *server) hGetAccount(w http.ResponseWriter, r *http.Request) {
	a, err := s.loadAccount(r.PathValue("id"))
	if err != nil {
		apiErr(w, 404, "ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้")
		return
	}
	writeJSON(w, 200, s.view(a))
}

func (s *server) hCreateAccount(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Name string `json:"name"`
	}
	_ = readBody(r, &in)
	id := newID()
	if _, err := s.db.Exec(`INSERT INTO accounts(id,name,created_at) VALUES(?,?,?)`, id, strings.TrimSpace(in.Name), nowISO()); err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	a, _ := s.loadAccount(id)
	s.audit("account.create", id, "")
	writeJSON(w, 201, s.view(a))
}

func (s *server) hUpdateAccount(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	a, err := s.loadAccount(id)
	if err != nil {
		apiErr(w, 404, "ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้")
		return
	}
	var in struct {
		Name               *string `json:"name"`
		Title              *string `json:"title"`
		RTMPURL            *string `json:"rtmpUrl"`
		StreamKey          *string `json:"streamKey"`
		PlaylistID         *string `json:"playlistId"`
		EncodeMode         *string `json:"encodeMode"`
		TargetMode         *string `json:"targetMode"`
		AutoStopSeconds    *int64  `json:"autoStopSeconds"`
		AutoRestartSeconds *int64  `json:"autoRestartSeconds"`
		ClearAutoStop      bool    `json:"clearAutoStop"`
		ClearAutoRestart   bool    `json:"clearAutoRestart"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	if in.Name != nil {
		a.Name = strings.TrimSpace(*in.Name)
	}
	if in.Title != nil {
		a.Title = strings.TrimSpace(*in.Title)
	}
	if in.RTMPURL != nil {
		u := strings.TrimSpace(*in.RTMPURL)
		if u != "" && !strings.HasPrefix(u, "rtmp://") && !strings.HasPrefix(u, "rtmps://") {
			apiErr(w, 400, "INVALID_RTMP", "Server URL ต้องขึ้นต้นด้วย rtmp:// หรือ rtmps://")
			return
		}
		a.RTMPURL = u
	}
	if in.StreamKey != nil {
		a.streamKeyEnc = s.vault.seal(strings.TrimSpace(*in.StreamKey))
	}
	if in.PlaylistID != nil {
		a.PlaylistID = *in.PlaylistID
	}
	if in.EncodeMode != nil && (*in.EncodeMode == "copy" || *in.EncodeMode == "encode") {
		a.EncodeMode = *in.EncodeMode
	}
	if in.TargetMode != nil && (*in.TargetMode == "rtmp" || *in.TargetMode == "test") {
		a.TargetMode = *in.TargetMode
	}
	if in.ClearAutoStop {
		a.AutoStopSeconds = nil
	} else if in.AutoStopSeconds != nil {
		if *in.AutoStopSeconds < autoStopMinSeconds || *in.AutoStopSeconds > autoMaxSeconds {
			apiErr(w, 400, "INVALID_LIVE_SETTINGS", "เวลาปิดไลฟ์อัตโนมัติต้องอยู่ระหว่าง 1 นาที ถึง 24 ชม.")
			return
		}
		a.AutoStopSeconds = in.AutoStopSeconds
	}
	if in.ClearAutoRestart {
		a.AutoRestartSeconds = nil
	} else if in.AutoRestartSeconds != nil {
		if *in.AutoRestartSeconds < autoRestartMinSeconds || *in.AutoRestartSeconds > autoMaxSeconds {
			apiErr(w, 400, "INVALID_LIVE_SETTINGS", "เวลาพักก่อนเปิดรอบใหม่ต้องอยู่ระหว่าง 30 วินาที ถึง 24 ชม.")
			return
		}
		a.AutoRestartSeconds = in.AutoRestartSeconds
	}
	var stop, restart any
	if a.AutoStopSeconds != nil {
		stop = *a.AutoStopSeconds
	}
	if a.AutoRestartSeconds != nil {
		restart = *a.AutoRestartSeconds
	}
	_, err = s.db.Exec(`UPDATE accounts SET name=?,title=?,rtmp_url=?,stream_key_enc=?,playlist_id=?,encode_mode=?,target_mode=?,auto_stop_seconds=?,auto_restart_seconds=? WHERE id=?`,
		a.Name, a.Title, a.RTMPURL, a.streamKeyEnc, a.PlaylistID, a.EncodeMode, a.TargetMode, stop, restart, id)
	if err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	a, _ = s.loadAccount(id)
	s.audit("account.update", id, "")
	writeJSON(w, 200, s.view(a))
}

func (s *server) hDeleteAccount(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	_ = s.mgr.Stop(id)
	s.audit("account.delete", id, "")
	_, _ = s.db.Exec(`DELETE FROM accounts WHERE id=?`, id)
	w.WriteHeader(204)
}

func (s *server) hSetCookie(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	if _, err := s.loadAccount(id); err != nil {
		apiErr(w, 404, "ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้")
		return
	}
	var in struct {
		Cookie    string `json:"cookie"`
		Verify    bool   `json:"verify"`
		UserAgent string `json:"userAgent"`
		Handle    string `json:"handle"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	header := extractCookieHeader(in.Cookie)
	m := parseCookieHeader(header)
	if len(m) == 0 {
		apiErr(w, 400, "INVALID_COOKIE", "อ่าน cookie ไม่ได้ — วางค่า Cookie หรือคำสั่ง cURL ที่คัดลอกจากเบราว์เซอร์")
		return
	}
	if m["sessionid"] == "" {
		apiErr(w, 400, "COOKIE_NOT_LOGGED_IN", "cookie นี้ไม่มี sessionid แปลว่ายังไม่ได้เข้าสู่ระบบ TikTok")
		return
	}
	norm := normalizeCookie(m)
	uid := uidFromCookie(m)
	ua := strings.TrimSpace(in.UserAgent)
	if len(ua) > 400 {
		ua = ua[:400]
	}
	_, err := s.db.Exec(`UPDATE accounts SET cookie_enc=?, cookie_status='unknown', uid=?, user_agent=? WHERE id=?`, s.vault.seal(norm), uid, ua, id)
	if h := strings.TrimPrefix(strings.TrimSpace(in.Handle), "@"); err == nil && h != "" && len(h) <= 30 {
		_, _ = s.db.Exec(`UPDATE accounts SET handle=? WHERE id=?`, h, id)
	}
	if err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	s.audit("tiktok.cookie.set", id, "")
	if in.Verify {
		s.hVerify(w, r)
		return
	}
	a, _ := s.loadAccount(id)
	writeJSON(w, 200, map[string]any{"account": s.view(a), "check": inspectCookie(norm)})
}

func (s *server) hClearCookie(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	_, _ = s.db.Exec(`UPDATE accounts SET cookie_enc='', cookie_status='none', verified_at='' WHERE id=?`, id)
	s.audit("tiktok.cookie.clear", id, "")
	a, err := s.loadAccount(id)
	if err != nil {
		apiErr(w, 404, "ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้")
		return
	}
	writeJSON(w, 200, s.view(a))
}

func (s *server) hVerify(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	a, err := s.loadAccount(id)
	if err != nil {
		apiErr(w, 404, "ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้")
		return
	}
	cookie := s.vault.open(a.cookieEnc)
	if cookie == "" {
		apiErr(w, 400, "NO_COOKIE", "บัญชีนี้ยังไม่ได้เชื่อมต่อ TikTok")
		return
	}
	p, res, status, err := fetchProfile(cookie, a.userAgent, s.options(a.ID).ProxyURL)
	if err != nil {
		apiErr(w, 502, "NETWORK", "ติดต่อ TikTok ไม่ได้: "+err.Error())
		return
	}
	switch status {
	case "ok":
		nick, handle, uid := p.Nickname, p.Handle, p.UID
		if uid == "" {
			uid = a.UID
		}
		if handle == "" {
			handle = a.Handle
		}
		if nick == "" {
			nick = a.Nickname
		}
		_, _ = s.db.Exec(`UPDATE accounts SET cookie_status='ok', verified_at=?, nickname=?, handle=?, uid=? WHERE id=?`, nowISO(), nick, handle, uid, id)
	case "expired":
		_, _ = s.db.Exec(`UPDATE accounts SET cookie_status='expired', verified_at=? WHERE id=?`, nowISO(), id)
	default:
		_, _ = s.db.Exec(`UPDATE accounts SET cookie_status='unknown', verified_at=? WHERE id=?`, nowISO(), id)
	}
	a, _ = s.loadAccount(id)
	writeJSON(w, 200, map[string]any{"account": s.view(a), "status": status, "profile": p, "http": res, "check": inspectCookie(cookie)})
}

// hAPICall: GET any https://*.tiktok.com address with the account's own cookie and show the answer.
func (s *server) hAPICall(w http.ResponseWriter, r *http.Request) {
	a, err := s.loadAccount(r.PathValue("id"))
	if err != nil {
		apiErr(w, 404, "ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้")
		return
	}
	var in struct {
		URL        string `json:"url"`
		WithCookie *bool  `json:"withCookie"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	cookie := ""
	if in.WithCookie == nil || *in.WithCookie {
		cookie = s.vault.open(a.cookieEnc)
		if cookie == "" {
			apiErr(w, 400, "NO_COOKIE", "บัญชีนี้ยังไม่ได้เชื่อมต่อ TikTok")
			return
		}
	}
	res, _, err := cookieGET(strings.TrimSpace(in.URL), cookie, a.userAgent, 20000, s.options(a.ID).ProxyURL)
	if err != nil {
		apiErr(w, 400, "API_CALL_FAILED", err.Error())
		return
	}
	writeJSON(w, 200, res)
}

// ---------- keyword rules ----------

type rule struct {
	ID        string `json:"id"`
	Keyword   string `json:"keyword"`
	Response  string `json:"response"`
	MatchType string `json:"matchType"`
	Enabled   bool   `json:"enabled"`
}

func (s *server) rules(accountID string) []rule {
	rows, err := s.db.Query(`SELECT id,keyword,response,match_type,enabled FROM keyword_rules WHERE account_id=? ORDER BY created_at`, accountID)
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

func validateRule(x *rule) string {
	x.Keyword, x.Response = strings.TrimSpace(x.Keyword), strings.TrimSpace(x.Response)
	if x.MatchType == "" {
		x.MatchType = "contains"
	}
	switch {
	case !hasVisibleRune(x.Keyword) || !hasVisibleRune(x.Response):
		return "ต้องใส่ทั้งคำค้นและข้อความตอบ"
	case utf8.RuneCountInString(x.Keyword) > maxKeywordLen:
		return fmt.Sprintf("คำค้นยาวได้ไม่เกิน %d ตัวอักษร", maxKeywordLen)
	case utf8.RuneCountInString(x.Response) > maxResponseLen:
		return fmt.Sprintf("ข้อความตอบยาวได้ไม่เกิน %d ตัวอักษร", maxResponseLen)
	case x.MatchType != "contains" && x.MatchType != "exact":
		return "รูปแบบการจับคำไม่ถูกต้อง"
	}
	return ""
}

// hasVisibleRune: after trimming, the text must hold at least one printable, non-space rune
// (keywordrules.hasVisibleRune @0x100ee6ef0).
func hasVisibleRune(t string) bool {
	for _, r := range t {
		if unicode.IsPrint(r) && !unicode.IsSpace(r) {
			return true
		}
	}
	return false
}

func (s *server) hListRules(w http.ResponseWriter, r *http.Request) {
	writeJSON(w, 200, map[string]any{"items": s.rules(r.PathValue("id"))})
}

func (s *server) hCreateRule(w http.ResponseWriter, r *http.Request) {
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
	if _, err := s.db.Exec(`INSERT INTO keyword_rules(id,account_id,keyword,response,match_type,enabled,created_at) VALUES(?,?,?,?,?,1,?)`,
		x.ID, r.PathValue("id"), x.Keyword, x.Response, x.MatchType, nowISO()); err != nil {
		apiErr(w, 400, "DB", err.Error())
		return
	}
	writeJSON(w, 201, x)
}

func (s *server) hUpdateRule(w http.ResponseWriter, r *http.Request) {
	var x rule
	if err := readBody(r, &x); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	if msg := validateRule(&x); msg != "" {
		apiErr(w, 400, "INVALID_RULE", msg)
		return
	}
	en := 0
	if x.Enabled {
		en = 1
	}
	_, _ = s.db.Exec(`UPDATE keyword_rules SET keyword=?,response=?,match_type=?,enabled=? WHERE id=?`, x.Keyword, x.Response, x.MatchType, en, r.PathValue("rid"))
	_, _ = s.db.Exec(`UPDATE playlist_keyword_rules SET keyword=?,response=?,match_type=?,enabled=? WHERE id=?`, x.Keyword, x.Response, x.MatchType, en, r.PathValue("rid"))
	x.ID = r.PathValue("rid")
	writeJSON(w, 200, x)
}

func (s *server) hDeleteRule(w http.ResponseWriter, r *http.Request) {
	_, _ = s.db.Exec(`DELETE FROM keyword_rules WHERE id=?`, r.PathValue("rid"))
	_, _ = s.db.Exec(`DELETE FROM playlist_keyword_rules WHERE id=?`, r.PathValue("rid"))
	w.WriteHeader(204)
}

// matchRule mirrors keywordreply.match @0x100ee75d0: the message is lowercased and trimmed (empty
// never matches); rules run in order and the first enabled one wins; "exact" = equal, "contains"
// = substring, any other mode is skipped. A message that is an echo of a rule's own reply
// (keywordreply.isEcho @0x100ee7990) is never answered, so the shop can't reply to itself.
func matchRule(rules []rule, msg string) *rule {
	m := strings.ToLower(strings.TrimSpace(msg))
	if m == "" {
		return nil
	}
	var hit *rule
	for i := range rules {
		x := &rules[i]
		if !x.Enabled {
			continue
		}
		k := strings.ToLower(strings.TrimSpace(x.Keyword))
		if k == "" {
			continue
		}
		ok := false
		switch x.MatchType {
		case "exact":
			ok = m == k
		case "contains":
			ok = strings.Contains(m, k)
		}
		if isEcho(m, strings.ToLower(strings.TrimSpace(x.Response))) {
			return nil
		}
		if ok && hit == nil {
			hit = x
		}
	}
	return hit
}

// isEcho: the message equals a reply, is "@someone <reply>", or is a long reply that chat cut
// short with "…" (only for messages weighing ≥ 298, counting 1 per ASCII byte and 2 per other rune).
func isEcho(msg, reply string) bool {
	if reply == "" {
		return false
	}
	if msg == reply {
		return true
	}
	if strings.HasSuffix(msg, reply) {
		head := strings.TrimSpace(strings.TrimSuffix(msg, reply))
		if strings.HasPrefix(head, "@") && !strings.ContainsAny(head, " \t") {
			return true
		}
	}
	weight := 0
	for _, r := range msg {
		if r < 0x80 {
			weight++
		} else {
			weight += 2
		}
	}
	if weight < echoMinWeight {
		return false
	}
	stem := strings.TrimSpace(msg)
	if i := strings.Index(stem, " "); strings.HasPrefix(stem, "@") && i > 0 {
		stem = strings.TrimSpace(stem[i+1:])
	}
	stem = strings.TrimSpace(strings.TrimSuffix(stem, "…"))
	return stem != "" && strings.HasPrefix(reply, stem)
}

func (s *server) hTestRules(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Message string `json:"message"`
	}
	_ = readBody(r, &in)
	writeJSON(w, 200, map[string]any{"match": matchRule(s.rules(r.PathValue("id")), in.Message)})
}

// ---------- live ----------

func (s *server) hStartLive(w http.ResponseWriter, r *http.Request) {
	ls, warnings, err := s.mgr.Start(r.PathValue("id"), true)
	if err != nil {
		var se *startError
		if errors.As(err, &se) {
			apiErr(w, 400, se.Code, se.Message)
			return
		}
		apiErr(w, 500, "START_FAILED", err.Error())
		return
	}
	writeJSON(w, 201, map[string]any{"sessionId": ls.ID, "warnings": warnings})
}

func (s *server) hStopLive(w http.ResponseWriter, r *http.Request) {
	if err := s.mgr.Stop(r.PathValue("id")); err != nil {
		apiErr(w, 409, "NOT_LIVE", "บัญชีนี้ไม่ได้ไลฟ์อยู่")
		return
	}
	w.WriteHeader(204)
}

func (s *server) hLiveAll(w http.ResponseWriter, r *http.Request) {
	s.mgr.mu.Lock()
	ids := make([]string, 0, len(s.mgr.live))
	for id := range s.mgr.live {
		ids = append(ids, id)
	}
	s.mgr.mu.Unlock()
	out := []*liveStatus{}
	for _, id := range ids {
		if st, _ := s.mgr.Status(id); st != nil {
			out = append(out, st)
		}
	}
	writeJSON(w, 200, map[string]any{"items": out})
}

// ---------- sessions (history) ----------

type sessionRow struct {
	ID           string  `json:"id"`
	AccountID    string  `json:"accountId"`
	AccountName  string  `json:"accountName"`
	PlaylistName string  `json:"playlistName"`
	State        string  `json:"state"`
	StartedAt    string  `json:"startedAt"`
	EndedAt      string  `json:"endedAt"`
	EndReason    string  `json:"endReason"`
	ClipsPlayed  int     `json:"clipsPlayed"`
	PinsFired    int     `json:"pinsFired"`
	Seconds      float64 `json:"seconds"`
	ChatCount    int     `json:"chatCount"`
	RepliesSent  int     `json:"repliesSent"`
	ViewersPeak  int     `json:"viewersPeak"`
	GMV          string  `json:"gmv"`
}

func sessionSeconds(start, end string) float64 {
	t0, err := time.Parse(time.RFC3339, start)
	if err != nil {
		return 0
	}
	t1 := time.Now()
	if end != "" {
		if t, err := time.Parse(time.RFC3339, end); err == nil {
			t1 = t
		}
	}
	return t1.Sub(t0).Seconds()
}

func (s *server) listSessions(where string, args ...any) []sessionRow {
	rows, err := s.db.Query(`SELECT id,account_id,account_name,playlist_name,state,started_at,ended_at,end_reason,clips_played,pins_fired,chat_count,replies_sent,viewers_peak,gmv FROM sessions `+where+` ORDER BY started_at DESC LIMIT 500`, args...)
	out := []sessionRow{}
	if err != nil {
		return out
	}
	defer rows.Close()
	for rows.Next() {
		var x sessionRow
		if rows.Scan(&x.ID, &x.AccountID, &x.AccountName, &x.PlaylistName, &x.State, &x.StartedAt, &x.EndedAt, &x.EndReason, &x.ClipsPlayed, &x.PinsFired, &x.ChatCount, &x.RepliesSent, &x.ViewersPeak, &x.GMV) == nil {
			x.Seconds = sessionSeconds(x.StartedAt, x.EndedAt)
			out = append(out, x)
		}
	}
	return out
}

func (s *server) hSessions(w http.ResponseWriter, r *http.Request) {
	if acc := r.URL.Query().Get("account"); acc != "" {
		writeJSON(w, 200, map[string]any{"items": s.listSessions(`WHERE account_id=?`, acc)})
		return
	}
	writeJSON(w, 200, map[string]any{"items": s.listSessions("")})
}

func (s *server) hSessionSummary(w http.ResponseWriter, r *http.Request) {
	days := 7
	if r.URL.Query().Get("days") == "30" {
		days = 30
	}
	since := time.Now().AddDate(0, 0, -days).UTC().Format(time.RFC3339)
	list := s.listSessions(`WHERE started_at>=?`, since)
	total, errs, clips, pins := 0.0, 0, 0, 0
	perDay := map[string]float64{}
	for _, x := range list {
		total += x.Seconds
		clips += x.ClipsPlayed
		pins += x.PinsFired
		if x.State == "error" {
			errs++
		}
		if t, err := time.Parse(time.RFC3339, x.StartedAt); err == nil {
			perDay[t.Local().Format("2006-01-02")] += x.Seconds
		}
	}
	type day struct {
		Date    string  `json:"date"`
		Seconds float64 `json:"seconds"`
	}
	var series []day
	for i := days - 1; i >= 0; i-- {
		d := time.Now().AddDate(0, 0, -i).Format("2006-01-02")
		series = append(series, day{d, perDay[d]})
	}
	sort.Slice(series, func(i, j int) bool { return series[i].Date < series[j].Date })
	writeJSON(w, 200, map[string]any{"days": days, "sessions": len(list), "seconds": total, "errors": errs, "clips": clips, "pins": pins, "series": series})
}

func (s *server) hSession(w http.ResponseWriter, r *http.Request) {
	sid := r.PathValue("sid")
	list := s.listSessions(`WHERE id=?`, sid)
	if len(list) == 0 {
		apiErr(w, 404, "SESSION_NOT_FOUND", "ไม่พบไลฟ์นี้")
		return
	}
	rows, err := s.db.Query(`SELECT at,level,stage,message FROM session_logs WHERE session_id=? ORDER BY id`, sid)
	type logRow struct {
		At, Level, Stage, Message string
	}
	logs := []map[string]string{}
	if err == nil {
		defer rows.Close()
		for rows.Next() {
			var l logRow
			if rows.Scan(&l.At, &l.Level, &l.Stage, &l.Message) == nil {
				logs = append(logs, map[string]string{"at": l.At, "level": l.Level, "stage": l.Stage, "message": l.Message})
			}
		}
	}
	chat := []map[string]string{}
	if rows2, err := s.db.Query(`SELECT at,kind,user,text,source,status FROM session_chat WHERE session_id=? ORDER BY id`, sid); err == nil {
		for rows2.Next() {
			var at, kind, user, text, source, status string
			if rows2.Scan(&at, &kind, &user, &text, &source, &status) == nil {
				chat = append(chat, map[string]string{"at": at, "kind": kind, "user": user, "text": text, "source": source, "status": status})
			}
		}
		rows2.Close()
	}
	writeJSON(w, 200, map[string]any{"session": list[0], "logs": logs, "chat": chat})
}

// ---------- videos ----------

type video struct {
	ID        string  `json:"id"`
	Filename  string  `json:"filename"`
	Path      string  `json:"path"`
	SizeBytes int64   `json:"sizeBytes"`
	Duration  float64 `json:"duration"`
	Width     int     `json:"width"`
	Height    int     `json:"height"`
	VCodec    string  `json:"vcodec"`
	ACodec    string  `json:"acodec"`
	HasThumb  bool    `json:"hasThumb"`
	Missing   bool    `json:"missing"`
	UsedIn    int     `json:"usedIn"`
	CreatedAt string  `json:"createdAt"`
	Prepare   string  `json:"prepareState"`
	PrepErr   string  `json:"prepareError"`
	thumb     string
}

func (s *server) hListVideos(w http.ResponseWriter, r *http.Request) {
	rows, err := s.db.Query(`SELECT v.id,v.filename,v.path,v.size_bytes,v.duration_sec,v.width,v.height,v.vcodec,v.acodec,v.thumb_path,v.created_at,v.prepare_state,v.prepare_error,
	 (SELECT COUNT(DISTINCT playlist_id) FROM playlist_items i WHERE i.video_id=v.id) FROM videos v ORDER BY v.created_at DESC`)
	if err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	defer rows.Close()
	out := []video{}
	var total int64
	for rows.Next() {
		var v video
		if rows.Scan(&v.ID, &v.Filename, &v.Path, &v.SizeBytes, &v.Duration, &v.Width, &v.Height, &v.VCodec, &v.ACodec, &v.thumb, &v.CreatedAt, &v.Prepare, &v.PrepErr, &v.UsedIn) == nil {
			v.HasThumb = v.thumb != ""
			if _, err := os.Stat(v.Path); err != nil {
				v.Missing = true
			}
			total += v.SizeBytes
			out = append(out, v)
		}
	}
	writeJSON(w, 200, map[string]any{"items": out, "totalBytes": total})
}

func (s *server) hImportVideos(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Paths []string `json:"paths"`
		Copy  bool     `json:"copy"`
	}
	if err := readBody(r, &in); err != nil || len(in.Paths) == 0 {
		apiErr(w, 400, "INVALID_REQUEST", "ยังไม่ได้เลือกไฟล์")
		return
	}
	type result struct {
		Path  string `json:"path"`
		ID    string `json:"id,omitempty"`
		Error string `json:"error,omitempty"`
	}
	var results []result
	libDir := filepath.Join(s.dataDir, "library")
	thumbDir := filepath.Join(s.dataDir, "thumbs")
	_ = os.MkdirAll(libDir, 0o755)
	_ = os.MkdirAll(thumbDir, 0o755)
	for _, p := range in.Paths {
		res := result{Path: p}
		st, err := os.Stat(p)
		ext := strings.ToLower(filepath.Ext(p))
		switch {
		case err != nil || st.IsDir():
			res.Error = "ไม่พบไฟล์"
		case !allowedVideoExt[ext]:
			res.Error = "รองรับเฉพาะไฟล์ .mp4 เท่านั้น"
		case len(normalizeVideoFilename(filepath.Base(p))) > maxFilenameBytes:
			res.Error = fmt.Sprintf("ชื่อไฟล์ยาวเกิน %d ตัวอักษร", maxFilenameBytes)
		default:
			id := newID()
			name := normalizeVideoFilename(filepath.Base(p))
			dst := p
			if in.Copy {
				dst = filepath.Join(libDir, id+"-"+name)
				if err := copyFile(p, dst); err != nil {
					res.Error = "คัดลอกไฟล์ไม่สำเร็จ"
					break
				}
			}
			pr, err := s.probeVideo(dst)
			if err != nil || pr.VCodec == "" {
				res.Error = "อ่านไฟล์วิดีโอนี้ไม่ได้"
				if in.Copy {
					_ = os.Remove(dst)
				}
				break
			}
			thumb := filepath.Join(thumbDir, id+".jpg")
			if s.makeThumb(dst, thumb, pr.Duration) != nil {
				thumb = ""
			}
			_, err = s.db.Exec(`INSERT INTO videos(id,filename,path,size_bytes,duration_sec,width,height,vcodec,acodec,thumb_path,created_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)`,
				id, name, dst, st.Size(), pr.Duration, pr.Width, pr.Height, pr.VCodec, pr.ACodec, thumb, nowISO())
			if err != nil {
				res.Error = err.Error()
				break
			}
			res.ID = id
		}
		results = append(results, res)
	}
	writeJSON(w, 200, map[string]any{"results": results})
}

func copyFile(src, dst string) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.Create(dst)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		return err
	}
	return out.Close()
}

func (s *server) hDeleteVideo(w http.ResponseWriter, r *http.Request) {
	vid := r.PathValue("vid")
	var path, thumb string
	if err := s.db.QueryRow(`SELECT path,thumb_path FROM videos WHERE id=?`, vid).Scan(&path, &thumb); err != nil {
		apiErr(w, 404, "VIDEO_NOT_FOUND", "ไม่พบวิดีโอ")
		return
	}
	s.mgr.mu.Lock()
	for _, ls := range s.mgr.live {
		for _, c := range ls.Clips {
			if c.VideoID == vid {
				s.mgr.mu.Unlock()
				apiErr(w, 409, "VIDEO_AIRING", "คลิปนี้กำลังออกอากาศอยู่ ปิดไลฟ์ก่อนแล้วค่อยลบ")
				return
			}
		}
	}
	s.mgr.mu.Unlock()
	_, _ = s.db.Exec(`DELETE FROM videos WHERE id=?`, vid)
	if strings.HasPrefix(path, filepath.Join(s.dataDir, "library")) {
		_ = os.Remove(path)
	}
	if thumb != "" {
		_ = os.Remove(thumb)
	}
	w.WriteHeader(204)
}

func (s *server) hThumb(w http.ResponseWriter, r *http.Request) {
	var thumb string
	if s.db.QueryRow(`SELECT thumb_path FROM videos WHERE id=?`, r.PathValue("vid")).Scan(&thumb) != nil || thumb == "" {
		http.NotFound(w, r)
		return
	}
	w.Header().Set("Cache-Control", "max-age=86400")
	http.ServeFile(w, r, thumb)
}

func (s *server) hVideoFile(w http.ResponseWriter, r *http.Request) {
	var path string
	if s.db.QueryRow(`SELECT path FROM videos WHERE id=?`, r.PathValue("vid")).Scan(&path) != nil {
		http.NotFound(w, r)
		return
	}
	http.ServeFile(w, r, path)
}

// ---------- playlists ----------

type playlistItem struct {
	ID       string   `json:"id"`
	VideoID  string   `json:"videoId"`
	Filename string   `json:"filename"`
	Duration float64  `json:"duration"`
	HasThumb bool     `json:"hasThumb"`
	Cues     []pinCue `json:"cues"`
}

type playlist struct {
	ID        string         `json:"id"`
	Name      string         `json:"name"`
	CreatedAt string         `json:"createdAt"`
	Items     []playlistItem `json:"items"`
	Duration  float64        `json:"duration"`
	UsedBy    []string       `json:"usedBy"`
}

func (s *server) hListPlaylists(w http.ResponseWriter, r *http.Request) {
	rows, err := s.db.Query(`SELECT id,name,created_at FROM playlists ORDER BY created_at`)
	if err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	var list []playlist
	for rows.Next() {
		var p playlist
		if rows.Scan(&p.ID, &p.Name, &p.CreatedAt) == nil {
			list = append(list, p)
		}
	}
	rows.Close()
	for i := range list {
		p := &list[i]
		p.Items = []playlistItem{}
		p.UsedBy = []string{}
		ir, err := s.db.Query(`SELECT i.id,v.id,v.filename,v.duration_sec,v.thumb_path FROM playlist_items i JOIN videos v ON v.id=i.video_id WHERE i.playlist_id=? ORDER BY i.position`, p.ID)
		if err == nil {
			for ir.Next() {
				var it playlistItem
				var thumb string
				if ir.Scan(&it.ID, &it.VideoID, &it.Filename, &it.Duration, &thumb) == nil {
					it.HasThumb = thumb != ""
					p.Items = append(p.Items, it)
					p.Duration += it.Duration
				}
			}
			ir.Close()
		}
		for j := range p.Items {
			p.Items[j].Cues, _ = s.loadCues(p.Items[j].ID)
		}
		ar, err := s.db.Query(`SELECT CASE WHEN name<>'' THEN name WHEN nickname<>'' THEN nickname ELSE handle END FROM accounts WHERE playlist_id=?`, p.ID)
		if err == nil {
			for ar.Next() {
				var n string
				if ar.Scan(&n) == nil {
					p.UsedBy = append(p.UsedBy, n)
				}
			}
			ar.Close()
		}
	}
	if list == nil {
		list = []playlist{}
	}
	writeJSON(w, 200, map[string]any{"items": list})
}

func (s *server) hCreatePlaylist(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Name string `json:"name"`
	}
	_ = readBody(r, &in)
	name := strings.TrimSpace(in.Name)
	if name == "" || utf8.RuneCountInString(name) > maxPlaylistLen {
		apiErr(w, 400, "INVALID_NAME", fmt.Sprintf("ชื่อเพลย์ลิสต์ต้องมี 1–%d ตัวอักษร", maxPlaylistLen))
		return
	}
	id := newID()
	_, _ = s.db.Exec(`INSERT INTO playlists(id,name,created_at) VALUES(?,?,?)`, id, name, nowISO())
	s.audit("playlist.create", "", name)
	writeJSON(w, 201, map[string]string{"id": id, "name": name})
}

func (s *server) hRenamePlaylist(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Name string `json:"name"`
	}
	_ = readBody(r, &in)
	name := strings.TrimSpace(in.Name)
	if name == "" || utf8.RuneCountInString(name) > maxPlaylistLen {
		apiErr(w, 400, "INVALID_NAME", fmt.Sprintf("ชื่อเพลย์ลิสต์ต้องมี 1–%d ตัวอักษร", maxPlaylistLen))
		return
	}
	_, _ = s.db.Exec(`UPDATE playlists SET name=? WHERE id=?`, name, r.PathValue("pid"))
	writeJSON(w, 200, map[string]string{"id": r.PathValue("pid"), "name": name})
}

func (s *server) playlistAiring(pid string) bool {
	s.mgr.mu.Lock()
	defer s.mgr.mu.Unlock()
	for _, ls := range s.mgr.live {
		if len(ls.Clips) > 0 {
			var cur string
			_ = s.db.QueryRow(`SELECT playlist_id FROM sessions WHERE id=?`, ls.ID).Scan(&cur)
			if cur == pid {
				return true
			}
		}
	}
	return false
}

func (s *server) hDeletePlaylist(w http.ResponseWriter, r *http.Request) {
	pid := r.PathValue("pid")
	if s.playlistAiring(pid) {
		apiErr(w, 409, "PLAYLIST_IN_USE", "เพลย์ลิสต์นี้กำลังไลฟ์อยู่ ปิดไลฟ์ก่อนแล้วค่อยลบ")
		return
	}
	_, _ = s.db.Exec(`DELETE FROM playlists WHERE id=?`, pid)
	s.audit("playlist.delete", "", pid)
	_, _ = s.db.Exec(`UPDATE accounts SET playlist_id='' WHERE playlist_id=?`, pid)
	w.WriteHeader(204)
}

func (s *server) hAddItems(w http.ResponseWriter, r *http.Request) {
	pid := r.PathValue("pid")
	var in struct {
		VideoIDs []string `json:"videoIds"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	var maxPos int
	_ = s.db.QueryRow(`SELECT COALESCE(MAX(position),0) FROM playlist_items WHERE playlist_id=?`, pid).Scan(&maxPos)
	for _, v := range in.VideoIDs {
		maxPos++
		if _, err := s.db.Exec(`INSERT INTO playlist_items(id,playlist_id,video_id,position) VALUES(?,?,?,?)`, newID(), pid, v, maxPos); err != nil {
			apiErr(w, 400, "DB", err.Error())
			return
		}
	}
	w.WriteHeader(204)
}

func (s *server) hReorder(w http.ResponseWriter, r *http.Request) {
	var in struct {
		ItemIDs []string `json:"itemIds"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	for i, id := range in.ItemIDs {
		_, _ = s.db.Exec(`UPDATE playlist_items SET position=? WHERE id=? AND playlist_id=?`, i+1, id, r.PathValue("pid"))
	}
	w.WriteHeader(204)
}

func (s *server) hRemoveItem(w http.ResponseWriter, r *http.Request) {
	_, _ = s.db.Exec(`DELETE FROM playlist_items WHERE id=?`, r.PathValue("iid"))
	w.WriteHeader(204)
}

func (s *server) hPutCues(w http.ResponseWriter, r *http.Request) {
	iid := r.PathValue("iid")
	var in struct {
		Cues []pinCue `json:"cues"`
	}
	if err := readBody(r, &in); err != nil {
		apiErr(w, 400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
		return
	}
	// pincue.validateCues @0x100ef2c60: product required, offset ≥ 0, duration ≥ 0, one cue per
	// product per clip; stored sorted by offset. (The 24 h ceiling is the editor's, PinCueEditor.tsx.)
	var clipLen float64
	_ = s.db.QueryRow(`SELECT v.duration_sec FROM playlist_items i JOIN videos v ON v.id=i.video_id WHERE i.id=?`, iid).Scan(&clipLen)
	for _, c := range in.Cues {
		if clipLen > 0 && float64(c.OffsetSeconds) >= clipLen {
			apiErr(w, 400, "CUE_PAST_CLIP_END", fmt.Sprintf("เวลา %d:%02d เลยความยาวคลิป — ตั้งได้ไม่เกินก่อนคลิปจบ", c.OffsetSeconds/60, c.OffsetSeconds%60))
			return
		}
	}
	seen := map[string]bool{}
	for _, c := range in.Cues {
		name := strings.TrimSpace(c.Product)
		if name == "" || c.OffsetSeconds < 0 || c.OffsetSeconds > maxCueSeconds || c.DurationSeconds < 0 || c.DurationSeconds > maxCueSeconds {
			apiErr(w, 400, "INVALID_CUE", "เวลาหรือชื่อสินค้าไม่ถูกต้อง")
			return
		}
		if seen[strings.ToLower(name)] {
			apiErr(w, 400, "DUPLICATE_PRODUCT", "สินค้า \""+name+"\" ซ้ำในคลิปเดียวกัน — ใส่ได้ครั้งเดียวต่อคลิป")
			return
		}
		seen[strings.ToLower(name)] = true
	}
	tx, err := s.db.Begin()
	if err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	_, _ = tx.Exec(`DELETE FROM pin_cues WHERE item_id=?`, iid)
	for _, c := range in.Cues {
		_, _ = tx.Exec(`INSERT INTO pin_cues(id,item_id,product,offset_seconds,duration_seconds,product_id) VALUES(?,?,?,?,?,?)`, newID(), iid, strings.TrimSpace(c.Product), c.OffsetSeconds, c.DurationSeconds, strings.TrimSpace(c.ProductID))
	}
	if err := tx.Commit(); err != nil {
		apiErr(w, 500, "DB", err.Error())
		return
	}
	cues, _ := s.loadCues(iid)
	writeJSON(w, 200, map[string]any{"cues": cues})
}
