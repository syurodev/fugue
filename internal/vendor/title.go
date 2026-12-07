package vendor

import (
	"strings"
	"unicode"
)

// MaxTitleRunes is the longest session title the host keeps; the desktop
// shortens the display with CSS, so the cap only bounds what is stored.
const MaxTitleRunes = 256

// titleEllipsis ends a title that was cut.
const titleEllipsis = '…'

// SanitizeTitle turns a vendor-supplied session title into plain text on one
// line: whitespace (newlines and tabs included) collapses to single spaces,
// other control characters drop out, the ends are trimmed, and a title longer
// than MaxTitleRunes is cut so the result ends in an ellipsis. An empty result
// means the session has no title. The scan stops once the cap is passed, so a
// title that is a whole prompt costs a bounded amount of work.
func SanitizeTitle(raw string) string {
	var b strings.Builder
	runes := 0
	pendingSpace := false
	for _, r := range raw {
		if unicode.IsSpace(r) {
			pendingSpace = runes > 0
			continue
		}
		if unicode.IsControl(r) {
			continue
		}
		if pendingSpace {
			b.WriteRune(' ')
			runes++
			pendingSpace = false
		}
		if runes >= MaxTitleRunes {
			return cutTitle(b.String())
		}
		b.WriteRune(r)
		runes++
	}
	return b.String()
}

// cutTitle shortens a title that already holds MaxTitleRunes runes to
// MaxTitleRunes-1 runes plus the ellipsis.
func cutTitle(full string) string {
	kept := []rune(full)[:MaxTitleRunes-1]
	return string(append(kept, titleEllipsis))
}
