package main

// Cookie handling for a seller's own TikTok account.
//
// How it works (see MECHANICS.md "Cookie → API"):
//  1. The app gets a Cookie header: either the person logs in inside our window (Electron reads
//     the .tiktok.com cookies of that window's private session) or they paste a Cookie header /
//     a "Copy as cURL" command from their own browser.
//  2. We keep only name=value pairs, find the user id inside multi_sids by matching it to
//     sessionid, and store the header encrypted on this computer.
//  3. Any call to a tiktok.com web endpoint is a normal HTTPS request that carries that header
//     plus a browser-like User-Agent, exactly what the logged-in web page itself sends.

import (
	"compress/gzip"
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"
)

const browserUA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36"

// profileURL is the endpoint the original verifies a cookie with (string in rerun-desktop).
const profileURL = "https://www.tiktok.com/node-webapp/api/common-app-context"

// loginMarkers: a response or redirect landing on one of these means the cookie expired.
var loginMarkers = []string{"login", "passport", "signup", "/sso", "account/login"} // accounts.looksLikeLogin @0x100707690, slice @0x1028db740

// authFailureMarkers: words that mark a JSON answer as "not logged in"
// (accounts.looksLikeAuthFailure @0x100707750, slice @0x1028db760).
var authFailureMarkers = []string{"login", "log in", "logged in", "session", "expired", "not authorized", "unauthorized", "token"}

// replayDropHeaders: request headers the original strips before replaying the captured browser
// request (accounts.fetchProfile @0x100702cf0, slice @0x1028db720).
var replayDropHeaders = []string{"x-gorgon", "x-argus", "x-ladon", "x-khronos", "x-ss-stub", "content-length", "host"}

const profileTimeout = 15 * time.Second

// ---------- local encryption of secrets ----------

type vault struct{ aead cipher.AEAD }

func openVault(dir string) (*vault, error) {
	p := filepath.Join(dir, "vault.key")
	key, err := os.ReadFile(p)
	if err != nil || len(key) != 32 {
		key = make([]byte, 32)
		if _, err := rand.Read(key); err != nil {
			return nil, err
		}
		if err := os.WriteFile(p, key, 0o600); err != nil {
			return nil, err
		}
	}
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, err
	}
	g, err := cipher.NewGCM(block)
	if err != nil {
		return nil, err
	}
	return &vault{aead: g}, nil
}

func (v *vault) seal(plain string) string {
	if plain == "" {
		return ""
	}
	nonce := make([]byte, v.aead.NonceSize())
	_, _ = rand.Read(nonce)
	return base64.StdEncoding.EncodeToString(v.aead.Seal(nonce, nonce, []byte(plain), nil))
}

func (v *vault) open(enc string) string {
	if enc == "" {
		return ""
	}
	raw, err := base64.StdEncoding.DecodeString(enc)
	if err != nil || len(raw) < v.aead.NonceSize() {
		return ""
	}
	n := v.aead.NonceSize()
	out, err := v.aead.Open(nil, raw[:n], raw[n:], nil)
	if err != nil {
		return ""
	}
	return string(out)
}

// ---------- parsing ----------

var (
	curlHeaderRe = regexp.MustCompile(`(?is)(?:-H|--header)\s+(\$?'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*")`)
	curlCookieRe = regexp.MustCompile(`(?is)(?:-b|--cookie)\s+(\$?'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*")`)
)

func unquoteShell(s string) string {
	s = strings.TrimPrefix(s, "$")
	if len(s) >= 2 && (s[0] == '\'' || s[0] == '"') {
		s = s[1 : len(s)-1]
	}
	s = strings.ReplaceAll(s, `\'`, `'`)
	s = strings.ReplaceAll(s, `\"`, `"`)
	return s
}

// extractCookieHeader accepts a raw Cookie header ("a=b; c=d"), "Cookie: a=b", or a curl command
// and returns the bare cookie header value.
func extractCookieHeader(input string) string {
	in := strings.TrimSpace(input)
	if strings.HasPrefix(strings.ToLower(in), "curl ") {
		for _, m := range curlCookieRe.FindAllStringSubmatch(in, -1) {
			return strings.TrimSpace(unquoteShell(m[1]))
		}
		for _, m := range curlHeaderRe.FindAllStringSubmatch(in, -1) {
			h := unquoteShell(m[1])
			if i := strings.Index(h, ":"); i > 0 && strings.EqualFold(strings.TrimSpace(h[:i]), "cookie") {
				return strings.TrimSpace(h[i+1:])
			}
		}
		return ""
	}
	if i := strings.Index(in, ":"); i > 0 && strings.EqualFold(strings.TrimSpace(in[:i]), "cookie") {
		in = strings.TrimSpace(in[i+1:])
	}
	return in
}

func parseCookieHeader(h string) map[string]string {
	out := map[string]string{}
	for _, part := range strings.Split(h, ";") {
		part = strings.TrimSpace(part)
		k, v, ok := strings.Cut(part, "=")
		if !ok || strings.TrimSpace(k) == "" {
			continue
		}
		out[strings.TrimSpace(k)] = strings.TrimSpace(v)
	}
	return out
}

func normalizeCookie(m map[string]string) string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	parts := make([]string, 0, len(keys))
	for _, k := range keys {
		parts = append(parts, k+"="+m[k])
	}
	return strings.Join(parts, "; ")
}

// uidFromCookie: multi_sids holds "uid:sessionid" pairs separated by "|" (URL-encoded). The pair
// whose session id equals the sessionid cookie names the logged-in user (mirrors
// accounts.userIDFromCookie @0x100706ae0).
func uidFromCookie(m map[string]string) string {
	raw := m["multi_sids"]
	if raw == "" {
		return ""
	}
	dec, err := url.QueryUnescape(raw)
	if err != nil {
		dec = raw
	}
	sid := strings.TrimSpace(m["sessionid"])
	first := ""
	for _, pair := range strings.Split(dec, "|") {
		uid, s, ok := strings.Cut(strings.TrimSpace(pair), ":")
		if !ok || uid == "" {
			continue
		}
		if first == "" {
			first = uid
		}
		if sid != "" && strings.TrimSpace(s) == sid {
			return uid
		}
	}
	if sid == "" {
		return first
	}
	return ""
}

type cookieCheck struct {
	HasSession bool     `json:"hasSession"`
	UID        string   `json:"uid"`
	Names      int      `json:"cookieCount"`
	Missing    []string `json:"missing"`
}

func inspectCookie(h string) cookieCheck {
	m := parseCookieHeader(h)
	c := cookieCheck{Names: len(m), UID: uidFromCookie(m)}
	for _, need := range []string{"sessionid", "multi_sids", "tt_csrf_token"} {
		if m[need] == "" {
			c.Missing = append(c.Missing, need)
		}
	}
	c.HasSession = m["sessionid"] != ""
	return c
}

// ---------- calling tiktok.com with the cookie ----------

var httpClient = &http.Client{
	Timeout: profileTimeout, // accounts.fetchProfile @0x100702cf0 passes 15 s (0x37e11d600 ns)
	CheckRedirect: func(req *http.Request, via []*http.Request) error {
		if len(via) >= 5 {
			return errors.New("too many redirects")
		}
		return nil
	},
}

// clientFor returns the shared client, or one that goes through the account's proxy
// (http://, https:// or socks5://), the way the original's egress "api" mode proxies TikTok calls.
func clientFor(proxy string) *http.Client {
	proxy = strings.TrimSpace(proxy)
	if proxy == "" {
		return httpClient
	}
	pu, err := url.Parse(proxy)
	if err != nil || pu.Host == "" {
		return httpClient
	}
	return &http.Client{Timeout: httpClient.Timeout, CheckRedirect: httpClient.CheckRedirect,
		Transport: &http.Transport{Proxy: http.ProxyURL(pu)}}
}

// allowedHost keeps cookie-carrying requests on TikTok's own web hosts only, so the seller's
// cookie can never be sent anywhere else.
func allowedHost(u *url.URL) bool {
	h := strings.ToLower(u.Hostname())
	return u.Scheme == "https" && (h == "tiktok.com" || strings.HasSuffix(h, ".tiktok.com"))
}

type apiResult struct {
	Status      int    `json:"status"`
	FinalURL    string `json:"finalUrl"`
	ContentType string `json:"contentType"`
	LoggedOut   bool   `json:"loggedOut"`
	Body        string `json:"body"`
	Truncated   bool   `json:"truncated"`
	ElapsedMs   int64  `json:"elapsedMs"`
}

func cookieGET(rawURL, cookie, userAgent string, maxBody int, proxy string) (*apiResult, []byte, error) {
	u, err := url.Parse(rawURL)
	if err != nil || !allowedHost(u) {
		return nil, nil, fmt.Errorf("ใช้ได้เฉพาะที่อยู่ https://*.tiktok.com")
	}
	req, _ := http.NewRequest(http.MethodGet, u.String(), nil)
	if userAgent == "" {
		userAgent = browserUA
	}
	req.Header.Set("User-Agent", userAgent)
	req.Header.Set("Accept", "application/json, text/plain, */*")
	req.Header.Set("Accept-Language", "th-TH,th;q=0.9,en;q=0.8")
	req.Header.Set("Accept-Encoding", "gzip")
	req.Header.Set("Referer", "https://www.tiktok.com/")
	if cookie != "" {
		req.Header.Set("Cookie", cookie)
	}
	start := time.Now()
	resp, err := clientFor(proxy).Do(req)
	if err != nil {
		return nil, nil, err
	}
	defer resp.Body.Close()
	var r io.Reader = resp.Body
	if strings.EqualFold(resp.Header.Get("Content-Encoding"), "gzip") {
		if gz, err := gzip.NewReader(resp.Body); err == nil {
			r = gz
		}
	}
	body, _ := io.ReadAll(io.LimitReader(r, 4<<20))
	final := resp.Request.URL
	res := &apiResult{
		Status:      resp.StatusCode,
		FinalURL:    final.String(),
		ContentType: resp.Header.Get("Content-Type"),
		ElapsedMs:   time.Since(start).Milliseconds(),
	}
	// Only a REDIRECT onto a login page means the cookie expired; asking for a passport/account
	// address directly is not a bounce.
	if final.String() != u.String() {
		target := strings.ToLower(final.Host + final.Path)
		for _, m := range loginMarkers {
			if strings.Contains(target, m) {
				res.LoggedOut = true
			}
		}
	}
	text := string(body)
	if maxBody > 0 && len(text) > maxBody {
		text = text[:maxBody]
		res.Truncated = true
	}
	res.Body = text
	return res, body, nil
}

type profileInfo struct {
	UID      string `json:"uid"`
	Handle   string `json:"handle"`
	Nickname string `json:"nickname"`
	Avatar   string `json:"avatar"`
	SecUID   string `json:"secUid"`
}

// dig follows a path of object keys and returns the string found there ("" when missing).
func dig(v any, path ...string) string {
	for _, k := range path {
		m, ok := v.(map[string]any)
		if !ok {
			return ""
		}
		v = m[k]
	}
	switch t := v.(type) {
	case string:
		return t
	case float64:
		return fmt.Sprintf("%.0f", t)
	}
	return ""
}

func firstOf(doc any, paths ...[]string) string {
	for _, p := range paths {
		if v := dig(doc, p...); v != "" {
			return v
		}
	}
	return ""
}

func str(m map[string]any, k string) string { return dig(m, k) }

// extractProfile mirrors accounts.extractProfile @0x1007032d0: each field is looked up at
// user.X, data.user.X, then the snake_case spelling at the same two places.
func extractProfile(doc any) *profileInfo {
	p := &profileInfo{
		Handle:   firstOf(doc, []string{"user", "uniqueId"}, []string{"data", "user", "uniqueId"}, []string{"user", "unique_id"}, []string{"data", "user", "unique_id"}),
		Nickname: firstOf(doc, []string{"user", "nickName"}, []string{"data", "user", "nickName"}, []string{"user", "nickname"}, []string{"data", "user", "nickname"}),
		SecUID:   firstOf(doc, []string{"user", "secUid"}, []string{"data", "user", "secUid"}, []string{"user", "sec_uid"}, []string{"data", "user", "sec_uid"}),
		UID:      firstOf(doc, []string{"user", "uid"}, []string{"data", "user", "uid"}, []string{"user", "user_id"}, []string{"data", "user", "user_id"}),
	}
	for _, path := range [][]string{{"user", "avatarUri"}, {"data", "user", "avatarUri"}} {
		var v any = doc
		for _, k := range path {
			if m, ok := v.(map[string]any); ok {
				v = m[k]
			} else {
				v = nil
			}
		}
		if arr, ok := v.([]any); ok && len(arr) > 0 {
			p.Avatar, _ = arr[0].(string)
			break
		}
	}
	return p
}

// codeIsZero: the answer's statusCode / status_code / status must be 0 (number or "0").
func codeIsZero(m map[string]any) bool {
	for _, k := range []string{"statusCode", "status_code", "status"} {
		v, ok := m[k]
		if !ok {
			continue
		}
		switch t := v.(type) {
		case float64:
			return t == 0
		case string:
			return t == "0"
		}
		return false
	}
	return false
}

func looksLikeAuthFailure(m map[string]any) bool {
	var parts []string
	for _, k := range []string{"message", "prompts", "status_msg"} {
		if s, ok := m[k].(string); ok {
			parts = append(parts, s)
		}
	}
	text := strings.ToLower(strings.Join(parts, " "))
	if text == "" {
		return false
	}
	for _, w := range authFailureMarkers {
		if strings.Contains(text, w) {
			return true
		}
	}
	return false
}

// judgeProfile mirrors accounts.judgeProfile @0x100702fa0:
//
//	401/403 → expired · redirected onto a login page → expired · 200 with code 0 and a uniqueId → ok
//	· otherwise an auth-failure message → expired · anything else → unknown.
func judgeProfile(res *apiResult, body []byte) (*profileInfo, string) {
	if res.Status == 401 || res.Status == 403 || res.LoggedOut {
		return nil, "expired"
	}
	if res.Status != 200 {
		return nil, "unknown"
	}
	var m map[string]any
	if json.Unmarshal(body, &m) != nil {
		return nil, "unknown"
	}
	if codeIsZero(m) {
		if p := extractProfile(m); p.Handle != "" {
			return p, "ok"
		}
	}
	if looksLikeAuthFailure(m) {
		return nil, "expired"
	}
	return nil, "unknown"
}

// accountInfoURL is TikTok web's own "who am I" call; used when the app-context answer has no user.
const accountInfoURL = "https://www.tiktok.com/passport/web/account/info/?aid=1459&app_language=th-TH"

// fetchProfile: the original's check (judgeProfile on common-app-context). When that answer is
// unclear ("unknown" — TikTok returns 200 with no user and no message for a logged-out cookie),
// ผังไลฟ์ adds one more look at passport/web/account/info, which says session_expired plainly.
func fetchProfile(cookie, userAgent, proxy string) (*profileInfo, *apiResult, string, error) {
	res, body, err := cookieGET(profileURL, cookie, userAgent, 2000, proxy)
	if err != nil {
		return nil, nil, "", err
	}
	p, verdict := judgeProfile(res, body)
	if verdict != "unknown" {
		return p, res, verdict, nil
	}
	res2, body2, err2 := cookieGET(accountInfoURL, cookie, userAgent, 2000, proxy)
	if err2 != nil {
		return nil, res, "unknown", nil
	}
	if p2 := profileFromAccountInfo(body2); p2 != nil {
		return p2, res2, "ok", nil
	}
	if res2.LoggedOut || strings.Contains(string(body2), "session_expired") {
		return nil, res2, "expired", nil
	}
	return nil, res, "unknown", nil
}

// profileFromAccountInfo reads {"message":"success","data":{"user_id_str","username","screen_name"}}.
func profileFromAccountInfo(body []byte) *profileInfo {
	var doc struct {
		Message string         `json:"message"`
		Data    map[string]any `json:"data"`
	}
	if json.Unmarshal(body, &doc) != nil || doc.Data == nil || doc.Message != "success" {
		return nil
	}
	p := &profileInfo{UID: str(doc.Data, "user_id_str"), Handle: str(doc.Data, "username"), Nickname: str(doc.Data, "screen_name")}
	if p.UID == "" {
		p.UID = str(doc.Data, "user_id")
	}
	if p.UID == "" && p.Handle == "" {
		return nil
	}
	return p
}
