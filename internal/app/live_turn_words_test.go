package app

import (
	"strings"
	"testing"
	"unicode/utf8"
)

func TestActivityLabelWordsTheLiveTurn(t *testing.T) {
	t.Parallel()
	for activity, want := range map[string]string{
		"":           "",
		"  ":         "",
		"queued":     "Queued…",
		"requesting": "Requesting…",
		"tool_use":   "Tool use…",
		"éclair":     "Éclair…",
	} {
		if got := ActivityLabel(activity); got != want {
			t.Errorf("ActivityLabel(%q) = %q, want %q", activity, got, want)
		}
	}
}

func TestActivityLabelIsCappedAt64Characters(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("é", 200)
	got := ActivityLabel(long)
	if n := utf8.RuneCountInString(got); n != 64 || !strings.HasSuffix(got, "…") {
		t.Errorf("ActivityLabel(long) has %d characters and ends %q, want 64 ending with an ellipsis", n, got[len(got)-3:])
	}
	if got := ActivityLabel(strings.Repeat("a", 62)); utf8.RuneCountInString(got) != 63 {
		t.Errorf("a 62 character status must keep all its characters, got %d", utf8.RuneCountInString(got))
	}
}

func TestThinkingTokensLabelGroupsDigits(t *testing.T) {
	t.Parallel()
	for tokens, want := range map[int64]string{
		-5:      "",
		0:       "",
		1:       "1 thinking token",
		12:      "12 thinking tokens",
		999:     "999 thinking tokens",
		1000:    "1,000 thinking tokens",
		1234567: "1,234,567 thinking tokens",
	} {
		if got := ThinkingTokensLabel(tokens); got != want {
			t.Errorf("ThinkingTokensLabel(%d) = %q, want %q", tokens, got, want)
		}
	}
}
