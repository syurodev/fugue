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
	r.Learn("p1", kindToken, redact.NewSecret("opaque-token-value"))
	r.Learn("p1", kindMemory, redact.NewSecret("pw-in-ram-value"))
	compact := strings.Join([]string{"eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiJhZG1pbiJ9", "c2lnbmF0dXJl"}, ".")
	cat := func(parts ...string) string { return strings.Join(parts, "") }
	cases := map[string]string{
		"known token":  cat("x opaque-token", "-value y"),
		"jwt":          cat("tok", "en is ", compact, " ok"),
		"bearer":       cat("Authorization: Bear", "er abcdef0123456789"),
		"aws":          cat("key AKIA", "ABCDEFGHIJKLMNOP end"),
		"pem":          cat("-----BEGIN RSA PRIVATE KEY-----\nMIIBOg", "IBAAJBAK\n-----END RSA PRIVATE KEY-----"),
		"pem unclosed": cat("-----BEGIN PRIVATE KEY-----\nMIIBOg", "IBAAJBAK"),
		"password":     cat("pass", "word=hunter2hunter2"),
		"json token":   cat(`{"tok`, `en":"zzzzzzzzzzzz"}`),
		"api key":      cat("api_", "key: abcdefgh12345678"),
		"userinfo":     cat("https://alice:s3cret", "pass@git.example.com/repo.git"),
	}
	for name, in := range cases {
		out := r.Redact(in)
		if out == in || !strings.Contains(out, redact.Mask) {
			t.Errorf("%s: %q was not masked: %q", name, in, out)
		}
		for _, leak := range []string{"opaque-token-value", compact, "abcdef0123456789", "AKIAABCDEFGHIJKLMNOP", "MIIBOgIBAAJBAK", "hunter2hunter2", "zzzzzzzzzzzz", "abcdefgh12345678", "s3cretpass"} {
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

// TestArgoRedactorKindsAreAdditive: replacing the token never unmasks the
// password, and forgetting one kind leaves the other.
func TestArgoRedactorKindsAreAdditive(t *testing.T) {
	t.Parallel()
	r := NewRedactor()
	r.Learn("p", kindMemory, redact.NewSecret("ram-password-1"))
	r.Learn("p", kindToken, redact.NewSecret("token-one-value"))
	r.Learn("p", kindToken, redact.NewSecret("token-two-value"))
	for _, v := range []string{"ram-password-1", "token-two-value"} {
		if r.Redact(v) == v {
			t.Errorf("%q is not masked", v)
		}
	}
	if r.Known() != 2 {
		t.Fatalf("known = %d, want 2 (the old token was replaced)", r.Known())
	}
	r.ForgetKind("p", kindToken)
	if r.Redact("ram-password-1") == "ram-password-1" || r.Known() != 1 {
		t.Fatal("forgetting the token unmasked the password")
	}
	r.Reset()
	if r.Known() != 0 {
		t.Fatal("Reset left values")
	}
}
