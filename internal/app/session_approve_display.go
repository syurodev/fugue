package app

import (
	"encoding/json"
	"strings"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/interaction"
)

// Display field keys of a relayed tool input, matched exactly.
const (
	displayKeyCommand  = "command"
	displayKeyFilePath = "file_path"
)

// displayInput is what pickDisplayInput found in a compact tool input.
type displayInput struct {
	// Object is set when the input is a JSON object.
	Object bool
	// Fields is the number of fields of that object.
	Fields int
	// Key and Value are the first of command, file_path holding a non-blank
	// string; Found is false when there is none.
	Key, Value string
	Found      bool
}

// pickDisplayInput picks the part of a relayed tool input a person reads: the
// shell command or the file path. It is the one rule the approval header and
// the approval card share, so they never disagree about which field is shown.
func pickDisplayInput(compactInput string) displayInput {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal([]byte(compactInput), &fields); err != nil || fields == nil {
		return displayInput{}
	}
	d := displayInput{Object: true, Fields: len(fields)}
	for _, key := range [...]string{displayKeyCommand, displayKeyFilePath} {
		var text string
		if json.Unmarshal(fields[key], &text) == nil && strings.TrimSpace(text) != "" {
			d.Key, d.Value, d.Found = key, text, true
			return d
		}
	}
	return d
}

// approveDisplayInput is the display text of a relayed tool input for the
// approval header. It is display only (vendor-runtime VR-05): the verbatim
// input stays in Detail and is what an allow returns to the vendor. Anything
// that is not an object with one of those string fields falls back to the
// compact input unchanged.
func approveDisplayInput(compactInput string) string {
	if d := pickDisplayInput(compactInput); d.Found {
		return d.Value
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
