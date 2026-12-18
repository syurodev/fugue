package vendor

import "strings"

// The slash menu's rules: which commands it lists in what order, and why a row
// cannot be picked. Command names are the vendor's untrusted text, compared and
// carried as plain strings only. Finding the `/word` under the caret and
// editing the prompt stay in the client.

// Slash menu groups.
const (
	CommandGroupVendor = "vendor"
	CommandGroupFugue  = "fugue"
)

// Group labels and the reasons a Fugue row is disabled. The host's owner field
// is a spec item ID, which means nothing to a user, so it never reaches the
// menu.
const (
	commandLabelVendor = "Commands"
	commandLabelFugue  = "Fugue"
	reasonDraft        = "Needs a running session"
	reasonNotReady     = "Not available yet"
	reasonMidPrompt    = "Only at the start of the prompt"
)

// Notes above a draft's menu.
const (
	NoteFromLastSession = "from last session"
	NoteNoList          = "Commands load after the first send"
)

// FugueCommandEntry is one host command of the registry.
type FugueCommandEntry struct {
	Name      string
	Available bool
}

// CommandMenuOptions says where the menu opens.
type CommandMenuOptions struct {
	// Draft is a draft pane: it has no session, so the host's own commands
	// cannot run there.
	Draft bool
	// MidPrompt is a slash word that is not at the start of the prompt, where
	// the host's own commands cannot run.
	MidPrompt bool
}

// CommandRow is one row of the menu.
type CommandRow struct {
	// Key is stable inside one menu.
	Key   string
	Group string
	// Name has no leading slash.
	Name string
	// Description is plain text; empty for the Fugue group.
	Description string
	Disabled    bool
	// Reason says why a disabled row cannot be picked; empty otherwise.
	Reason string
}

// CommandMenuGroup is one non-empty group, in menu order.
type CommandMenuGroup struct {
	ID    string
	Label string
	Rows  []CommandRow
}

// CommandMenu is the menu for the typed text.
type CommandMenu struct {
	// Note is a line above the groups that is not a row; empty for none.
	Note   string
	Groups []CommandMenuGroup
	// Show is false when there is nothing to draw: no rows, and no draft note.
	Show bool
}

// BareCommandName drops the slash a command may carry.
func BareCommandName(name string) string { return strings.TrimPrefix(name, "/") }

// BuildCommandMenu lists the vendor's group, then the Fugue group; an empty
// group is left out. A nil list means none was seen: a draft then says that the
// list loads after the first send, and any other pane shows nothing. A draft
// with a list names where it came from.
func BuildCommandMenu(vendorCmds []SlashCommand, fugueCmds []FugueCommandEntry, haveList bool, query string, o CommandMenuOptions) CommandMenu {
	if !haveList {
		m := CommandMenu{Show: o.Draft}
		if o.Draft {
			m.Note = NoteNoList
		}
		return m
	}
	var groups []CommandMenuGroup
	var vendorRows []CommandRow
	for _, c := range rankNames(vendorCmds, func(c SlashCommand) string { return BareCommandName(c.Name) }, query) {
		name := BareCommandName(c.Name)
		vendorRows = append(vendorRows, CommandRow{Key: "vendor:" + name, Group: CommandGroupVendor, Name: name, Description: c.Description})
	}
	if len(vendorRows) > 0 {
		groups = append(groups, CommandMenuGroup{ID: CommandGroupVendor, Label: commandLabelVendor, Rows: vendorRows})
	}
	var fugueRows []CommandRow
	for _, c := range rankNames(fugueCmds, func(c FugueCommandEntry) string { return BareCommandName(c.Name) }, query) {
		name := BareCommandName(c.Name)
		row := CommandRow{Key: "fugue:" + name, Group: CommandGroupFugue, Name: name}
		if row.Disabled = o.Draft || o.MidPrompt || !c.Available; row.Disabled {
			row.Reason = disabledReason(o, c.Available)
		}
		fugueRows = append(fugueRows, row)
	}
	if len(fugueRows) > 0 {
		groups = append(groups, CommandMenuGroup{ID: CommandGroupFugue, Label: commandLabelFugue, Rows: fugueRows})
	}
	m := CommandMenu{Groups: groups, Show: len(groups) > 0}
	if o.Draft {
		m.Note = NoteFromLastSession
	}
	return m
}

func disabledReason(o CommandMenuOptions, available bool) string {
	switch {
	case o.Draft:
		return reasonDraft
	case o.MidPrompt:
		return reasonMidPrompt
	case !available:
		return reasonNotReady
	}
	return ""
}

// rankNames puts names that start with the query first, then names that
// contain it, keeping the vendor's order inside each tier.
func rankNames[T any](items []T, nameOf func(T) string, query string) []T {
	needle := strings.ToLower(query)
	var starts, contains []T
	for _, item := range items {
		name := strings.ToLower(nameOf(item))
		switch {
		case strings.HasPrefix(name, needle):
			starts = append(starts, item)
		case strings.Contains(name, needle):
			contains = append(contains, item)
		}
	}
	return append(starts, contains...)
}
