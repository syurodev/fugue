package apiclient

import (
	"regexp"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secrets"
)

const fug443Want = "https://h/{{url_secret}}/x"

const fug443Key = "AKIAIOSFODNN7EXAMPLE" // #nosec G101 -- documentation example key

var oracleHexEscapeRe = regexp.MustCompile("%[0-9A-Fa-f]{2}")

// oraclePathStart is independent of urlPathStart: it finds the authority by
// looking for "://" after a plain scheme, or a leading "//".
func oraclePathStart(raw string) int {
	rest := 0
	if strings.HasPrefix(raw, "//") {
		rest = 2
	} else if i := strings.Index(raw, "://"); i > 0 && strings.Trim(raw[:i], "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+.-") == "" {
		rest = i + 3
	}
	for ; rest < len(raw); rest++ {
		if raw[rest] == '/' || raw[rest] == '?' || raw[rest] == '#' {
			break
		}
	}
	return rest
}

func oracleDecode(p string) string {
	return oracleHexEscapeRe.ReplaceAllStringFunc(p, func(m string) string {
		v, err := strconv.ParseUint(m[1:], 16, 8)
		if err != nil {
			return m
		}
		return string([]byte{byte(v)})
	})
}

// assertNoEncodedURLSecret is the fuzz oracle for FUG-443: no path segment or
// fragment token of the final URL, taken outside valid templates and decoded
// once (leniently), may hold a secret shape.
func assertNoEncodedURLSecret(t *testing.T, rawURL string) {
	t.Helper()
	start := oraclePathStart(rawURL)
	for _, tok := range strings.FieldsFunc(rawURL[start:], func(r rune) bool { return strings.ContainsRune("/?&=#", r) }) {
		for _, p := range varRefValidRe.Split(tok, -1) {
			if dec := oracleDecode(p); dec != p && len(secrets.Find(dec)) > 0 {
				t.Fatalf("URL %q keeps an encoded secret in %q (decodes to %q)", rawURL, p, dec)
			}
		}
	}
}

func TestParseCurl_FUG443_EncodedURLSecrets(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name, in, wantURL string
		wantPending       int
	}{
		{"encoded path", "https://h/%41KIAIOSFODNN7EXAMPLE/x", fug443Want, 1},
		{"raw and encoded copy", "https://h/AKIAIOSFODNN7EXAMPLE/%41KIAIOSFODNN7EXAMPLE", "https://h/{{url_secret}}/{{url_secret_2}}", 2},
		{"encoded fragment", "https://h/x#%41KIAIOSFODNN7EXAMPLE", "https://h/x#{{url_secret}}", 1},
		{"partly encoded replaces whole segment", "https://h/pre-%41KIAIOSFODNN7EXAMPLE-post/x", fug443Want, 1},
		{"next to a template", "https://h/{{base}}%41KIAIOSFODNN7EXAMPLE/x", "https://h/{{base}}{{url_secret}}/x", 1},
		{"double slash inside the path", "https://h/a//%41KIAIOSFODNN7EXAMPLE", "https://h/a//{{url_secret}}", 1},
		{"double slash after a template", "{{base}}/a//%41KIAIOSFODNN7EXAMPLE", "{{base}}/a//{{url_secret}}", 1},
		{"double slash, no host", "/a//%41KIAIOSFODNN7EXAMPLE", "/a//{{url_secret}}", 1},
		{"double slash, bare host", "h.example.com/a//%41KIAIOSFODNN7EXAMPLE", "https://h.example.com/a//{{url_secret}}", 1},
		{"invalid template name does not shield", "https://h/{{%41KIAIOSFODNN7EXAMPLE}}/x", fug443Want, 1},
		{"spaced invalid template", "https://h/{{a %41KIAIOSFODNN7EXAMPLE}}/x", fug443Want, 1},
		{"padded invalid template", "https://h/{{ %41KIAIOSFODNN7EXAMPLE}}/x", fug443Want, 1},
		{"stray percent after", "https://h/%41KIAIOSFODNN7EXAMPLE%/x", fug443Want, 1},
		{"stray percent before", "https://h/%zz-%41KIAIOSFODNN7EXAMPLE/x", fug443Want, 1},
		{"truncated escape after", "https://h/%41KIAIOSFODNN7EXAMPLE%4/x", fug443Want, 1},
		{"double encoded is decoded once", "https://h/%2541KIAIOSFODNN7EXAMPLE/x", "https://h/%2541KIAIOSFODNN7EXAMPLE/x", 0},
		{"decodes to a template-looking string", "https://h/%7B%7Bx%7D%7D/y", "https://h/%7B%7Bx%7D%7D/y", 0},
		{"utf-8 encoding unchanged", "https://h/ti%E1%BA%BFng-vi%E1%BB%87t/%C4%91%C6%B0%E1%BB%9Dng?q=ti%E1%BA%BFng", "https://h/ti%E1%BA%BFng-vi%E1%BB%87t/%C4%91%C6%B0%E1%BB%9Dng", 0},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			res, err := ParseCurl("curl '" + tc.in + "'")
			if err != nil {
				t.Fatalf("ParseCurl: %v", err)
			}
			ht, _ := httpTargetOf(&res.Request)
			if ht.URL != tc.wantURL {
				t.Fatalf("URL %q, want %q", ht.URL, tc.wantURL)
			}
			if len(res.PendingSecrets) != tc.wantPending {
				t.Fatalf("pending count %d, want %d", len(res.PendingSecrets), tc.wantPending)
			}
			if strings.Contains(res.Request.Name, "%41KIA") || strings.Contains(res.Request.Name, fug443Key) {
				t.Fatalf("Name %q shows the key", res.Request.Name)
			}
			assertFuzzCurlInvariants(t, tc.in, &res)
		})
	}
}

// TestParseCurl_FUG443_EncodedQueryValue: the query is decoded by the splitter,
// so an encoded secret in a query value is replaced by extractQuery.
func TestParseCurl_FUG443_EncodedQueryValue(t *testing.T) {
	t.Parallel()
	res, err := ParseCurl("curl 'https://h/qv?a=%41KIAIOSFODNN7EXAMPLE&b=ok'")
	if err != nil {
		t.Fatalf("ParseCurl: %v", err)
	}
	ht, _ := httpTargetOf(&res.Request)
	if len(ht.Query) != 2 || ht.Query[0].Value != "{{a}}" || ht.Query[1].Value != "ok" || ht.URL != "https://h/qv" {
		t.Fatalf("query %+v url %q", ht.Query, ht.URL)
	}
	assertFuzzCurlInvariants(t, "q", &res)
}

func TestParseCurl_FUG443_TemplatesNeverDecoded(t *testing.T) {
	t.Parallel()
	const in = "{{base}}/%41KIAIOSFODNN7EXAMPLE/{{p%41}}/z"
	res, err := ParseCurl("curl '" + in + "'")
	if err != nil {
		t.Fatalf("ParseCurl: %v", err)
	}
	if ht, _ := httpTargetOf(&res.Request); ht.URL != "{{base}}/{{url_secret}}/{{p%41}}/z" {
		t.Fatalf("URL %q", ht.URL)
	}
}

// TestParseCurl_FUG443_EncodedQueryAndFormFlags: -G -d, --url-query and a form
// body keep their raw text, so the decoded form is searched too.
func TestParseCurl_FUG443_EncodedQueryAndFormFlags(t *testing.T) {
	t.Parallel()
	for _, cmd := range []string{
		"curl -G -d 'k=%41KIAIOSFODNN7EXAMPLE' https://h/p",
		"curl --url-query 'k=%41KIAIOSFODNN7EXAMPLE' https://h/p",
		"curl -d 'k=%41KIAIOSFODNN7EXAMPLE' https://h/p",
	} {
		res, err := ParseCurl(cmd)
		if err != nil {
			t.Fatalf("ParseCurl(%q): %v", cmd, err)
		}
		ht, _ := httpTargetOf(&res.Request)
		vals := make([]string, 0, 2)
		for _, kv := range append(append([]KeyValue{}, ht.Query...), ht.Body.formOrNil()...) {
			vals = append(vals, kv.Value)
		}
		if len(vals) != 1 || vals[0] != "{{k}}" || len(res.PendingSecrets) != 1 {
			t.Fatalf("%q: values %v pending count %d", cmd, vals, len(res.PendingSecrets))
		}
		assertFuzzCurlInvariants(t, cmd, &res)
	}
}

func (b *Body) formOrNil() []KeyValue {
	if b == nil {
		return nil
	}
	return b.Form
}

func TestLenientUnescape_FUG443(t *testing.T) {
	t.Parallel()
	for in, want := range map[string]string{"%41%": "A%", "%zz%41": "%zzA", "%4": "%4", "%+1": "%+1", "a%20b": "a b"} {
		if got := lenientUnescape(in); got != want {
			t.Errorf("lenientUnescape(%q) = %q, want %q", in, got, want)
		}
	}
}

func TestPassLeaksIntoUsername_FUG443(t *testing.T) {
	t.Parallel()
	if passLeaksIntoUsername("}{{y}}", "a", "}{{y") {
		t.Error("a torn template piece is not a leak")
	}
	if !passLeaksIntoUsername("x{{hunter22}}", "a", "hunter22") {
		t.Error("a template name holding the password is a leak")
	}
}

func TestRedactor_FUG443_DecodedVariant(t *testing.T) {
	t.Parallel()
	r := NewRedactor([]redact.Secret{redact.NewSecret("%73uper%73ecret1234")})
	if got := r.Redact("Location: /supersecret1234/x"); strings.Contains(got, "supersecret1234") {
		t.Fatalf("decoded form not redacted: %q", got)
	}
}
