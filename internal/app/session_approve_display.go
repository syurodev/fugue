package app

import (
	"encoding/json"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/interaction"
)

// approveMaxToolNameBytes bounds the vendor's tool name, which is shown as a
// badge in the approval header and so must not crowd out or spoof the card.
const approveMaxToolNameBytes = 128

// approveDisplayInput picks the part of a relayed tool input a person reads in
// the approval header: the shell command or the file path. It is display only
// (vendor-runtime VR-05): the verbatim input stays in Detail and is what an
// allow returns to the vendor. Keys match exactly, as the desktop preview does,
// so the header and the card never disagree about which field is shown. Anything
// that is not an object with one of those string fields falls back to the
// compact input unchanged.
func approveDisplayInput(compactInput string) string {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal([]byte(compactInput), &fields); err != nil {
		return compactInput
	}
	for _, key := range []string{"command", "file_path"} {
		var text string
		if json.Unmarshal(fields[key], &text) == nil && strings.TrimSpace(text) != "" {
			return text
		}
	}
	return compactInput
}

// displaySafeToolName reports whether a vendor tool name can be shown as a
// header badge: bounded, and free of control and bidirectional formatting
// characters that could reorder or hide the text around it.
func displaySafeToolName(name string) bool {
	if len(name) > approveMaxToolNameBytes {
		return false
	}
	for _, r := range name {
		if unicode.IsControl(r) || isBidiControl(r) {
			return false
		}
	}
	return true
}

func isBidiControl(r rune) bool {
	switch {
	case r == 0x061C, r == 0x200E, r == 0x200F:
		return true
	case r >= 0x202A && r <= 0x202E:
		return true
	case r >= 0x2066 && r <= 0x2069:
		return true
	default:
		return false
	}
}

func formatApproveSummary(toolName, compactInput string) string {
	raw := toolName + ": " + compactInput
	if len(raw) <= interaction.MaxSummaryBytes {
		return raw
	}
	const marker = "… [truncated, full input in detail]"
	limit := interaction.MaxSummaryBytes - len(marker)
	cut := limit
	for cut > 0 && !utf8.RuneStart(raw[cut]) {
		cut--
	}
	return raw[:cut] + marker
}
