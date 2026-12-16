package apiclient

import (
	"errors"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/redact"
)

var errEcho = errors.New("upstream failed while sending bearer-secret-value-123456")

func TestAPIE05RedactorMasksSecrets(t *testing.T) {
	t.Parallel()
	const secretVal = "bearer-secret-value-123456"
	red := NewRedactor([]redact.Secret{redact.NewSecret(secretVal)})

	// URL.
	if got := red.Redact("https://api.example.com?token=" + secretVal); strings.Contains(got, secretVal) {
		t.Fatalf("URL leaked secret: %q", got)
	}
	// Body.
	if got := red.Redact(`{"echo":"` + secretVal + `"}`); strings.Contains(got, secretVal) {
		t.Fatalf("body leaked secret: %q", got)
	}
	// Headers (both sensitive header name and echoed secret in non-sensitive header).
	hdrs := red.RedactHeaders([]KeyValue{
		{Key: "Authorization", Value: "Bearer " + secretVal},
		{Key: "X-Echo", Value: secretVal},
	})
	for _, h := range hdrs {
		if strings.Contains(h.Value, secretVal) {
			t.Fatalf("header %s leaked secret: %q", h.Key, h.Value)
		}
	}
	// Error text.
	if got := red.RedactError(errEcho); strings.Contains(got, secretVal) {
		t.Fatalf("error leaked secret: %q", got)
	}
}

func FuzzAPIE05VariableSubstitution(f *testing.F) {
	f.Add("https://example.com/{{token}}/{{other}}", "super-secret-fuzz-token")
	f.Add("{{token}}{{token}}", "abcdef1234567890")
	f.Add("no vars here", "secret-value-xyz")
	f.Fuzz(func(t *testing.T, input, secret string) {
		if len(secret) < 8 || strings.ContainsAny(secret, "{}") {
			return
		}
		red := NewRedactor([]redact.Secret{redact.NewSecret(secret)})
		out, err := substitute(input, func(name string) (string, error) {
			if name == "token" {
				return secret, nil
			}
			return "val-" + name, nil
		})
		if err != nil {
			return
		}
		masked := red.Redact(out)
		if strings.Contains(masked, secret) {
			t.Fatalf("redactor left secret unmasked in substituted output")
		}
	})
}
