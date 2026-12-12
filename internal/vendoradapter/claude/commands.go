package claude

// Slash command descriptions (FUG-173, vendor-runtime §9). `system/init` and
// `system/commands_changed` list command names only; the initialize control
// answer carries the description of each command (claude 2.1.346). The text is
// untrusted vendor data: it is cleaned by vendor.SanitizeDescription and never
// logged.

import (
	"encoding/json"
	"strings"

	"github.com/syurodev/fugue/internal/vendor"
)

// maxCommandEntries bounds how many entries of the initialize answer's list
// are read, so a hostile or huge list costs bounded work.
const maxCommandEntries = 1024

// rememberCommandDescriptions reads the descriptions out of the initialize
// answer's commands list and applies them to a list already recorded. A list
// of plain names (older builds) or of another shape carries no description and
// changes nothing.
func (n *Normalizer) rememberCommandDescriptions(raw json.RawMessage) {
	var entries []wireCommandEntry
	if len(raw) == 0 || json.Unmarshal(raw, &entries) != nil {
		return
	}
	descriptions := make(map[string]string, min(len(entries), maxCommandEntries))
	for i := range min(len(entries), maxCommandEntries) {
		name := strings.TrimPrefix(entries[i].Name, "/")
		text := entries[i].MenuDescription
		if strings.TrimSpace(text) == "" {
			text = entries[i].Description
		}
		if description := vendor.SanitizeDescription(text); name != "" && description != "" {
			descriptions[name] = description
		}
	}
	n.commandDescriptions = descriptions
	if n.init == nil {
		return
	}
	for i := range n.init.SlashCommands {
		if n.init.SlashCommands[i].Description == "" {
			n.init.SlashCommands[i].Description = descriptions[n.init.SlashCommands[i].Name]
		}
	}
}

// describeCommands removes the terminal-only commands from the vendor's own
// name list, preserving the vendor's order (vendor-runtime §9), and attaches
// the description the initialize answer gave each command, if any.
func (n *Normalizer) describeCommands(commands, terminal []string) []vendor.SlashCommand {
	hidden := make(map[string]bool, len(terminal))
	for _, name := range terminal {
		hidden[name] = true
	}
	out := make([]vendor.SlashCommand, 0, len(commands))
	for _, name := range commands {
		if !hidden[name] {
			out = append(out, vendor.SlashCommand{Name: name, Description: n.commandDescriptions[name]})
		}
	}
	return out
}
