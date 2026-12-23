package app

import (
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/vendor"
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

// maxBackgroundAgentsWorded bounds the count the background line spells out.
const maxBackgroundAgentsWorded = 99

// BackgroundAgentsLabel words the subagents still running while no turn runs: "1 subagent running in the
// background". It is empty unless the session is ready with at least one: a running turn has its own line, and
// a stopped session has no subagent left, whatever count was last seen (FUG-592).
func BackgroundAgentsLabel(state string, agents int) string {
	switch {
	case state != string(vendor.StateReady) || agents <= 0:
		return ""
	case agents == 1:
		return "1 subagent running in the background"
	case agents > maxBackgroundAgentsWorded:
		return strconv.Itoa(maxBackgroundAgentsWorded) + "+ subagents running in the background"
	}
	return strconv.Itoa(agents) + " subagents running in the background"
}
