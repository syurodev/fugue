package app

import (
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"
)

// ActivityLabel words the activity of a running turn for the line at the tail
// of the transcript: "queued" reads "Queued…", "requesting" "Requesting…" and
// a vendor status such as "tool_use" "Tool use…". Empty for no activity.
func ActivityLabel(activity string) string {
	name := strings.ReplaceAll(strings.TrimSpace(activity), "_", " ")
	if name == "" {
		return ""
	}
	first, size := utf8.DecodeRuneInString(name)
	return string(unicode.ToUpper(first)) + name[size:] + "…"
}

// ThinkingTokensLabel words a thinking-token count: "1 thinking token",
// "1,234 thinking tokens". Empty while there are none.
func ThinkingTokensLabel(tokens int64) string {
	if tokens <= 0 {
		return ""
	}
	digits := strconv.FormatInt(tokens, 10)
	var grouped strings.Builder
	for i, digit := range digits {
		if i > 0 && (len(digits)-i)%3 == 0 {
			grouped.WriteByte(',')
		}
		grouped.WriteRune(digit)
	}
	noun := "thinking tokens"
	if tokens == 1 {
		noun = "thinking token"
	}
	return grouped.String() + " " + noun
}
