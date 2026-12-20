package apiclient

import (
	"net/url"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/secrets"
)

const fug443Key = "AKIAIOSFODNN7EXAMPLE" // #nosec G101 -- documentation example key

// assertNoEncodedURLSecret is the fuzz oracle for FUG-443: no path segment or
// fragment token of the final URL, taken outside templates and decoded once,
// may hold a secret shape.
func assertNoEncodedURLSecret(t *testing.T, rawURL string) {
	t.Helper()
	start := urlPathStart(rawURL)
	for _, tok := range strings.FieldsFunc(rawURL[start:], func(r rune) bool { return strings.ContainsRune("/?&=#", r) }) {
		for _, p := range varRefSpanRe.Split(tok, -1) {
			dec, err := url.PathUnescape(p)
			if err != nil || dec == p {
				continue
			}
			if len(secrets.Find(dec)) > 0 {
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
		{"encoded path", "https://h/%41KIAIOSFODNN7EXAMPLE/x", "https://h/{{url_secret}}/x", 1},
		{"raw and encoded copy", "https://h/AKIAIOSFODNN7EXAMPLE/%41KIAIOSFODNN7EXAMPLE", "https://h/{{url_secret}}/{{url_secret_2}}", 2},
		{"encoded fragment", "https://h/x#%41KIAIOSFODNN7EXAMPLE", "https://h/x#{{url_secret}}", 1},
		{"partly encoded replaces whole segment", "https://h/pre-%41KIAIOSFODNN7EXAMPLE-post/x", "https://h/{{url_secret}}/x", 1},
		{"next to a template", "https://h/{{base}}%41KIAIOSFODNN7EXAMPLE/x", "https://h/{{base}}{{url_secret}}/x", 1},
		{"double encoded is decoded once", "https://h/%2541KIAIOSFODNN7EXAMPLE/x", "https://h/%2541KIAIOSFODNN7EXAMPLE/x", 0},
		{"invalid escape stays", "https://h/%zz%41KIAIOSFODNN7EXAMPLE/x", "https://h/%zz%41KIAIOSFODNN7EXAMPLE/x", 0},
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
				t.Fatalf("pending %v, want %d", res.PendingSecrets, tc.wantPending)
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
