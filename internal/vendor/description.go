package vendor

import (
	"strings"
	"unicode"
)

// MaxDescriptionRunes is the longest slash command description the host
// keeps. The menu row shows one muted, truncated line and the full text only
// in a tooltip, so a sentence or two is the useful range: measured vendor
// descriptions run from about 25 runes (agy) to about 100 (claude built-ins),
// and 200 leaves room for a plugin author's full sentence. The cap also
// bounds the ListCommands response, whose vendor list holds at most 128 names.
const MaxDescriptionRunes = 200

// SlashCommand is one entry of a vendor's slash command list. Name is the
// command as the vendor spells it. Description is untrusted vendor text
// cleaned by SanitizeDescription (or a sentence Fugue wrote itself); it may be
// empty.
type SlashCommand struct {
	Name        string
	Description string
}

// SanitizeDescription turns vendor-supplied command text into plain text on
// one line: whitespace (newlines, tabs, line and paragraph separators)
// collapses to single spaces; control and format characters drop out, which
// removes bidi overrides and isolates that could reorder the neighbouring
// menu text; invalid UTF-8 drops out so the proto string stays valid; the
// ends are trimmed. A text longer than MaxDescriptionRunes is cut so the
// result ends in an ellipsis. An empty result means no description. The scan
// stops once the cap is passed, so hostile text costs bounded work. The text
// is never logged by callers.
func SanitizeDescription(raw string) string {
	var b strings.Builder
	runes := 0
	pendingSpace := false
	for _, r := range strings.ToValidUTF8(raw, "") {
		if unicode.IsSpace(r) {
			pendingSpace = runes > 0
			continue
		}
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			continue
		}
		if pendingSpace {
			b.WriteRune(' ')
			runes++
			pendingSpace = false
		}
		if runes >= MaxDescriptionRunes {
			kept := string([]rune(b.String())[:MaxDescriptionRunes-1])
			return strings.TrimRight(kept, " ") + "…"
		}
		b.WriteRune(r)
		runes++
	}
	return b.String()
}
