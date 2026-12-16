package argocd

import (
	"net/http"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/redact"
)

func TestArgoRedactorMasksKnownValuesAndPatterns(t *testing.T) {
	t.Parallel()
	r := NewRedactor()
	r.Learn("p1", redact.NewSecret("opaque-token-value"), redact.NewSecret("pw"))
	jwt := "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhZG1pbiJ9.c2lnbmF0dXJl"
	cases := map[string]string{
		"known token":  "x opaque-token-value y",
		"jwt":          "token is " + jwt + " ok",
		"bearer":       "Authorization: Bearer abcdef0123456789",
		"aws":          "key AKIAABCDEFGHIJKLMNOP end",
		"pem":          "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAK\n-----END RSA PRIVATE KEY-----",
		"pem unclosed": "-----BEGIN PRIVATE KEY-----\nMIIBOgIBAAJBAK",
		"password":     `password=hunter2hunter2`,
		"json token":   `{"token":"zzzzzzzzzzzz"}`,
		"api key":      "api_key: abcdefgh12345678",
		"userinfo":     "https://alice:s3cretpass@git.example.com/repo.git",
	}
	for name, in := range cases {
		out := r.Redact(in)
		if out == in || !strings.Contains(out, redact.Mask) {
			t.Errorf("%s: %q was not masked: %q", name, in, out)
		}
		for _, leak := range []string{"opaque-token-value", jwt, "abcdef0123456789", "AKIAABCDEFGHIJKLMNOP", "MIIBOgIBAAJBAK", "hunter2hunter2", "zzzzzzzzzzzz", "abcdefgh12345678", "s3cretpass"} {
			if strings.Contains(out, leak) {
				t.Errorf("%s: output still holds %q", name, leak)
			}
		}
	}
	if got := r.Redact("nothing secret here"); got != "nothing secret here" {
		t.Errorf("plain text changed: %q", got)
	}
	r.Forget("p1")
	if got := r.Redact("opaque-token-value"); got != "opaque-token-value" || r.Known() != 0 {
		t.Errorf("Forget left %q known=%d", got, r.Known())
	}
}

func TestArgoStripSensitiveHeaders(t *testing.T) {
	t.Parallel()
	h := http.Header{}
	h.Set("Authorization", "Bearer x")
	h.Set("Cookie", "a=b")
	h.Add("Set-Cookie", "argocd.token=zzz")
	h.Set("Content-Type", "application/json")
	got := StripSensitiveHeaders(h)
	if len(got) != 1 || got.Get("Content-Type") == "" || h.Get("Authorization") == "" {
		t.Fatalf("got %v; the original must stay untouched", got)
	}
}
