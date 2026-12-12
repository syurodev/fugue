package vendor

import (
	"strings"
	"testing"
	"unicode"
	"unicode/utf8"
)

func TestSanitizeDescription(t *testing.T) {
	t.Parallel()
	exact := strings.Repeat("a", MaxDescriptionRunes)
	cut := strings.Repeat("a", MaxDescriptionRunes-1) + "…"
	tests := []struct {
		name string
		in   string
		want string
	}{
		{"plain", "(Preview & Quota Heavy) Run a swarm", "(Preview & Quota Heavy) Run a swarm"},
		{"no text", "", ""},
		{"only whitespace and controls", " \n\t\x00\x07\u200b ", ""},
		{"newlines and tabs become one line", "fix\nthe\r\n\tbug", "fix the bug"},
		{"unicode line separators collapse", "a\u2028b\u2029c\u0085d", "a b c d"},
		{"runs of spaces collapse and ends trim", "  a   b  ", "a b"},
		{"control characters drop", "a\x00b\x1bc\x7fd\u009be", "abcde"},
		{"right-to-left override drops", "safe\u202egnp.exe", "safegnp.exe"},
		{"bidi isolates and marks drop", "a\u2066b\u2067c\u2068d\u2069e\u200ff\u200eg", "abcdefg"},
		{"zero width and byte order mark drop", "a\u200bb\u200dc\ufeffd", "abcd"},
		{"invalid utf-8 drops", "bad\xff\xfebytes", "badbytes"},
		{"markdown and html stay text", "# **bold** [x](y) <b>z</b>", "# **bold** [x](y) <b>z</b>"},
		{"exactly at the cap is kept", exact, exact},
		{"one over the cap is cut", exact + "b", cut},
		{"multibyte runes count as one", strings.Repeat("é", MaxDescriptionRunes+5), strings.Repeat("é", MaxDescriptionRunes-1) + "…"},
		{"a space where the cut falls does not precede the ellipsis", strings.Repeat("a", MaxDescriptionRunes-2) + " bcd", strings.Repeat("a", MaxDescriptionRunes-2) + "…"},
		{"trailing whitespace after the cap is not a cut", exact + " \n ", exact},
		{"huge input is cut", strings.Repeat("word ", 200000), strings.TrimRight(string([]rune(strings.Repeat("word ", 200000))[:MaxDescriptionRunes-1]), " ") + "…"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			got := SanitizeDescription(tt.in)
			if got != tt.want {
				t.Fatalf("SanitizeDescription() = %q, want %q", got, tt.want)
			}
			if utf8.RuneCountInString(got) > MaxDescriptionRunes || !utf8.ValidString(got) || strings.ContainsAny(got, "\n\r\t") {
				t.Fatalf("result %q breaks the one-line, valid, capped contract", got)
			}
		})
	}
}

// forbiddenRune reports a rune the cleaned text must never contain.
func forbiddenRune(r rune) bool {
	return unicode.IsControl(r) || unicode.Is(unicode.Cf, r) || (unicode.IsSpace(r) && r != ' ')
}

func FuzzSanitizeDescription(f *testing.F) {
	for _, seed := range []string{"", "a\nb", "\u202e", "\xff", strings.Repeat("é", 300)} {
		f.Add(seed)
	}
	f.Fuzz(func(t *testing.T, in string) {
		got := SanitizeDescription(in)
		if utf8.RuneCountInString(got) > MaxDescriptionRunes || !utf8.ValidString(got) || got != strings.TrimSpace(got) {
			t.Fatalf("SanitizeDescription(%q) = %q breaks the contract", in, got)
		}
		if i := strings.IndexFunc(got, forbiddenRune); i >= 0 {
			t.Fatalf("SanitizeDescription(%q) = %q kept a control, format or non-space whitespace rune", in, got)
		}
		if again := SanitizeDescription(got); again != got {
			t.Fatalf("not idempotent: %q then %q", got, again)
		}
	})
}
