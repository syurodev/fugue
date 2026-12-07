package vendor

import (
	"strings"
	"testing"
	"unicode/utf8"
)

func TestSanitizeTitle(t *testing.T) {
	t.Parallel()
	exact := strings.Repeat("a", MaxTitleRunes)
	tests := []struct {
		name string
		in   string
		want string
	}{
		{"plain", "Bloom filter false positives", "Bloom filter false positives"},
		{"empty string", "", ""},
		{"only whitespace and controls", " \n\t\x00\x07 ", ""},
		{"newlines and tabs collapse", "fix\nthe\r\n\tbug", "fix the bug"},
		{"runs of spaces collapse and ends trim", "  a   b  ", "a b"},
		{"control characters drop", "a\x00b\x1bc\u200bd", "abc\u200bd"},
		{"markdown stays text", "# **bold** [x](y)", "# **bold** [x](y)"},
		{"exactly at the cap is kept", exact, exact},
		{"one over the cap is cut", exact + "b", strings.Repeat("a", MaxTitleRunes-1) + "…"},
		{"trailing space after the cap is not a cut", exact + "   \n", exact},
		{"multibyte runes count as one", strings.Repeat("é", MaxTitleRunes+5), strings.Repeat("é", MaxTitleRunes-1) + "…"},
		{"huge input is cut", strings.Repeat("word ", 100000), cutOf(strings.Repeat("word ", 100000))},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			got := SanitizeTitle(tt.in)
			if got != tt.want {
				t.Fatalf("SanitizeTitle() = %q, want %q", got, tt.want)
			}
			if utf8.RuneCountInString(got) > MaxTitleRunes {
				t.Fatalf("result has %d runes, cap is %d", utf8.RuneCountInString(got), MaxTitleRunes)
			}
		})
	}
}

// cutOf is the expected cut of a long collapsed text, built the slow way.
func cutOf(text string) string {
	collapsed := strings.Join(strings.Fields(text), " ")
	return string([]rune(collapsed)[:MaxTitleRunes-1]) + "…"
}
