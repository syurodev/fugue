package apiclient

import (
	"errors"
	"regexp"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/redact"
)

var (
	errEcho      = errors.New("upstream failed while sending bearer-secret-value-123456")
	errEchoShort = errors.New("upstream echoed xyz and ab12c34 and xyzz9")
)

func TestAPIE05RedactorMasksSecrets(t *testing.T) {
	t.Parallel()
	const secretVal = "bearer-secret-value-123456"
	red := NewRedactor([]redact.Secret{redact.NewSecret(secretVal)})

	if got := red.Redact("https://api.example.com?token=" + secretVal); strings.Contains(got, secretVal) {
		t.Fatalf("URL leaked secret")
	}
	if got := red.Redact(`{"echo":"` + secretVal + `"}`); strings.Contains(got, secretVal) {
		t.Fatalf("body leaked secret")
	}
	hdrs := red.RedactHeaders([]KeyValue{
		{Key: testHeaderAuth, Value: "Bearer " + secretVal},
		{Key: "X-Echo", Value: secretVal},
	})
	for _, h := range hdrs {
		if strings.Contains(h.Value, secretVal) {
			t.Fatalf("header %s leaked secret", h.Key)
		}
	}
	if got := red.RedactError(errEcho); strings.Contains(got, secretVal) {
		t.Fatalf("error leaked secret")
	}
}

func TestAPIE05RedactorMasksShortAndNestedSecrets(t *testing.T) {
	t.Parallel()
	short3 := "xyz"
	short7 := "ab12c34"
	sup := "xyzz9"
	red := NewRedactor([]redact.Secret{
		redact.NewSecret(short3),
		redact.NewSecret(short7),
		redact.NewSecret(sup),
	})

	samples := []string{
		"https://api.example.com?a=" + short3 + "&b=" + short7 + "&c=" + sup,
		`{"s3":"` + short3 + `","s7":"` + short7 + `","sup":"` + sup + `"}`,
		red.RedactError(errEchoShort),
	}
	for _, sample := range samples {
		got := red.Redact(sample)
		for _, sec := range []string{short3, short7, sup} {
			if strings.Contains(got, sec) {
				t.Fatalf("redacted output still contained a secret")
			}
		}
	}
	hdrs := red.RedactHeaders([]KeyValue{
		{Key: "X-Echo-3", Value: "val=" + short3},
		{Key: "X-Echo-7", Value: "val=" + short7},
		{Key: "X-Echo-Sup", Value: "val=" + sup},
	})
	for _, h := range hdrs {
		for _, sec := range []string{short3, short7, sup} {
			if strings.Contains(h.Value, sec) {
				t.Fatalf("header %s still contained a secret", h.Key)
			}
		}
	}
}

func FuzzAPIE05VariableSubstitution(f *testing.F) {
	f.Add("https://example.com/{{token}}/{{other}}", "super-secret-fuzz-token")
	f.Add("{{token}}{{token}}", "abcdef1234567890")
	f.Add("https://example.com?k={{token}}", "abc")
	f.Add("header={{token}}", "1234567")
	f.Add("no vars here", "z9")
	f.Add("token={{A}}", "d")
	f.Add("token=00A0", "d")
	f.Fuzz(func(t *testing.T, input, secret string) {
		if secret == "" || strings.ContainsAny(secret, "{}") {
			return
		}
		red := NewRedactor([]redact.Secret{redact.NewSecret(secret)})
		out, err := substitute(input, func(name string) (string, error) {
			if name == testVarToken {
				return secret, nil
			}
			return "val-" + name, nil
		})
		if err != nil {
			return
		}
		assertMasked(t, out, red.Redact(out), secret)
	})
}

var secretMarkerRe = regexp.MustCompile(`\[secret:[a-z_-]+\]`)

func assertMasked(t *testing.T, raw, masked, secret string) {
	t.Helper()
	const vaultMarker = "[secret:vault]"
	if strings.Contains(vaultMarker, secret) {
		if strings.Contains(raw, secret) && !strings.Contains(masked, vaultMarker) {
			t.Fatalf("redactor failed to emit mask marker for short secret overlapping marker text")
		}
		return
	}
	// Mask words such as "assigned" can contain a one-letter secret; blank
	// the markers with a sentinel that cannot join letters into a match.
	sentinel := "\x00"
	for _, c := range []string{"\x00", "\x01", "\x02"} {
		if !strings.Contains(secret, c) {
			sentinel = c
			break
		}
	}
	masked = secretMarkerRe.ReplaceAllString(masked, sentinel)
	if strings.Contains(masked, secret) {
		t.Fatalf("redactor left secret unmasked in substituted output")
	}
}
