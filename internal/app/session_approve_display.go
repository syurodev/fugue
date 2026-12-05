package app

import (
	"encoding/json"
	"strings"
)

// approveDisplayInput picks the part of a relayed tool input a person reads in
// the approval header: the shell command or the file path. It is display only
// (vendor-runtime VR-05): the verbatim input stays in Detail and is what an
// allow returns to the vendor. Anything that is not an object with one of
// those string fields falls back to the compact input unchanged.
func approveDisplayInput(compactInput string) string {
	var fields struct {
		Command  json.RawMessage `json:"command"`
		FilePath json.RawMessage `json:"file_path"`
	}
	if err := json.Unmarshal([]byte(compactInput), &fields); err != nil {
		return compactInput
	}
	for _, raw := range []json.RawMessage{fields.Command, fields.FilePath} {
		var text string
		if json.Unmarshal(raw, &text) == nil && strings.TrimSpace(text) != "" {
			return text
		}
	}
	return compactInput
}
