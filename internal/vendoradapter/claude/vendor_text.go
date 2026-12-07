package claude

// The text of a system/informational or system/notification frame is shown in
// the transcript as the vendor wrote it, so it is cleaned first: it is
// untrusted data, rendered as plain text only, never as markdown or HTML.

import (
	"strings"
	"unicode"
	"unicode/utf8"
)

const maxVendorTextBytes = 2048

// sanitizeVendorText drops control and format characters (bidi overrides
// included) except newlines, collapses runs of blank lines, trims the ends
// and cuts the result at about 2 KiB with an ellipsis. An empty result means
// the caller falls back to its fixed sentence.
func sanitizeVendorText(raw string) string {
	var b strings.Builder
	newlines := 0
	for _, r := range raw {
		if r == '\n' {
			newlines++
			if newlines <= 2 {
				b.WriteRune(r)
			}
			continue
		}
		if r == '\t' {
			r = ' '
		}
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			continue
		}
		newlines = 0
		b.WriteRune(r)
	}
	return capVendorText(strings.TrimSpace(b.String()))
}

func capVendorText(text string) string {
	if len(text) <= maxVendorTextBytes {
		return text
	}
	cut := maxVendorTextBytes
	for cut > 0 && !utf8.RuneStart(text[cut]) {
		cut--
	}
	return strings.TrimSpace(text[:cut]) + "…"
}
