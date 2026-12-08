// Copied VERBATIM from backend/cookie.go (lines 42-44, 104-218, 254-262, 320-444, 474-491) by
// `sed -n` so the Rust table tests can be checked against the real Go functions.
// Do not edit by hand: re-copy from cookie.go when it changes.
package main

import (
	"encoding/json"
	"fmt"
	"net/url"
	"regexp"
	"sort"
	"strings"
)

// authFailureMarkers: words that mark a JSON answer as "not logged in"
// (accounts.looksLikeAuthFailure @0x100707750, slice @0x1028db760).
var authFailureMarkers = []string{"login", "log in", "logged in", "session", "expired", "not authorized", "unauthorized", "token"}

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

type apiResult struct {
	Status      int    `json:"status"`
	FinalURL    string `json:"finalUrl"`
	ContentType string `json:"contentType"`
	LoggedOut   bool   `json:"loggedOut"`
	Body        string `json:"body"`
	Truncated   bool   `json:"truncated"`
	ElapsedMs   int64  `json:"elapsedMs"`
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
