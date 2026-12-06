package app

import (
	"encoding/json"
	"strings"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/interaction"
)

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
