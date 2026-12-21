package app

import (
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"
)

// maxActivityLabel is the most characters a label holds, its ellipsis included.
const maxActivityLabel = 64

// ActivityLabel words the activity of a running turn for the line at the tail
// of the transcript: "queued" reads "Queued…", "requesting" "Requesting…" and
// a vendor status such as "tool_use" "Tool use…". Empty for no activity; a long
// status is cut so the whole label, ellipsis included, is at most 64 characters.
func ActivityLabel(activity string) string {
	name := strings.ReplaceAll(strings.TrimSpace(activity), "_", " ")
	if name == "" {
		return ""
	}
	first, size := utf8.DecodeRuneInString(name)
	label := []rune(string(unicode.ToUpper(first)) + name[size:])
	if len(label) >= maxActivityLabel {
		label = label[:maxActivityLabel-1]
	}
	return string(label) + "…"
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
