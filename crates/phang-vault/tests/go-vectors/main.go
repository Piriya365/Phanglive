// Cross-language vectors for crates/phang-vault (test-only helper, not part of the app).
//
// openVault / seal / open below are copied VERBATIM from backend/cookie.go (lines 54-102) so the
// Rust test checks the real Go algorithm. Only the data dir is a temp dir the Rust test makes.
//
//	go run . -dir <tmp> encrypt            → JSON [{"name","plain","enc"}] for the fixed plaintexts
//	go run . -dir <tmp> decrypt < in.json  → in: JSON ["enc", ...], out: JSON ["plain", ...]
//	go run . cookie < cases.json           → runs the cookie.go functions copied in cookiefns.go
package main

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

// ---- copied from backend/cookie.go ----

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

// ---- end of copy ----

type vector struct {
	Name  string `json:"name"`
	Plain string `json:"plain"`
	Enc   string `json:"enc"`
}

// Fake test values only (never a real cookie / key).
func plaintexts() []vector {
	return []vector{
		{Name: "ascii", Plain: "sessionid=fake-session-0001; tt_csrf_token=fake-csrf"},
		{Name: "thai", Plain: "คีย์สตรีมทดสอบ ผังไลฟ์ ๑๒๓"},
		{Name: "empty", Plain: ""},
		{Name: "long", Plain: strings.Repeat("multi_sids=7000000000000000001%3Afakesid|ทดสอบ;", 200)},
		{Name: "one-byte", Plain: "x"},
	}
}

func main() {
	dir := flag.String("dir", "", "data dir that holds vault.key")
	flag.Parse()
	if flag.NArg() == 1 && flag.Arg(0) == "cookie" {
		runCookieCases()
		return
	}
	if *dir == "" || flag.NArg() != 1 {
		fmt.Fprintln(os.Stderr, "usage: go run . -dir <tmp> encrypt|decrypt")
		os.Exit(2)
	}
	// Refuse to create a key: the Rust test always writes vault.key first. (openVault would
	// silently create one, which would hide a test bug.)
	if st, err := os.Stat(filepath.Join(*dir, "vault.key")); err != nil || st.Size() != 32 {
		fmt.Fprintln(os.Stderr, "vault.key missing or not 32 bytes in", *dir)
		os.Exit(2)
	}
	v, err := openVault(*dir)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	enc := json.NewEncoder(os.Stdout)
	switch flag.Arg(0) {
	case "encrypt":
		out := plaintexts()
		for i := range out {
			out[i].Enc = v.seal(out[i].Plain)
		}
		_ = enc.Encode(out)
	case "decrypt":
		var in []string
		if err := json.NewDecoder(os.Stdin).Decode(&in); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		out := make([]string, len(in))
		for i, s := range in {
			out[i] = v.open(s)
		}
		_ = enc.Encode(out)
	default:
		os.Exit(2)
	}
}

// cookieCase is one row of tests/fixtures/cookie_cases.json ("want" is ignored here).
type cookieCase struct {
	Fn        string `json:"fn"`
	In        string `json:"in"`
	Status    int    `json:"status"`
	LoggedOut bool   `json:"loggedOut"`
	Body      string `json:"body"`
	BodyB64   string `json:"bodyB64"`
}

func runCookieCases() {
	var doc struct {
		Cases []struct {
			Case cookieCase `json:"case"`
		} `json:"cases"`
	}
	if err := json.NewDecoder(os.Stdin).Decode(&doc); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	out := make([]any, 0, len(doc.Cases))
	for _, row := range doc.Cases {
		c := row.Case
		body := []byte(c.Body)
		if c.BodyB64 != "" {
			body, _ = base64.StdEncoding.DecodeString(c.BodyB64)
		}
		switch c.Fn {
		case "extract":
			out = append(out, extractCookieHeader(c.In))
		case "normalize":
			out = append(out, normalizeCookie(parseCookieHeader(extractCookieHeader(c.In))))
		case "uid":
			out = append(out, uidFromCookie(parseCookieHeader(c.In)))
		case "inspect":
			out = append(out, inspectCookie(c.In))
		case "judge":
			p, v := judgeProfile(&apiResult{Status: c.Status, LoggedOut: c.LoggedOut}, body)
			out = append(out, map[string]any{"profile": p, "verdict": v})
		case "accountInfo":
			out = append(out, profileFromAccountInfo(body))
		default:
			out = append(out, "unknown fn "+c.Fn)
		}
	}
	_ = json.NewEncoder(os.Stdout).Encode(out)
}
