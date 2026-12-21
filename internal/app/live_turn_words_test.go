package app

import "testing"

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
