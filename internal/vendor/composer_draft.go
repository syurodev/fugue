package vendor

import (
	"cmp"
	"slices"
	"strings"
)

// The draft composer's choices and the menus built from them: defaults from the
// workspace's latest session, the model menu's groups, the effort menu and the
// send guard from the workspace's roots. Every name and id in the lists is the
// vendor's text: shown, never acted on.

// DraftSession is what the host's session list says about one session, for the
// defaults and the recent models.
type DraftSession struct {
	Vendor      string
	WorkspaceID string
	RootName    string
	Model       string
	Effort      string
	UpdatedAt   string
}

// DraftChoice is what a draft starts a session with.
type DraftChoice struct {
	Vendor string
	// Model is empty for the vendor's default model.
	Model  string
	Effort string
	// PermissionMode is empty for the vendor's default mode.
	PermissionMode string
	WorkspaceID    string
	RootName       string
}

// MenuVendors lists the vendors of the model menu in display order.
func MenuVendors() []string { return []string{vendorClaude, vendorCodex, vendorAgy} }

// DisplayName is the display name of a vendor; an unknown vendor reads as its
// own id.
func DisplayName(name string) string {
	switch name {
	case vendorClaude:
		return "Claude"
	case vendorCodex:
		return "Codex"
	case vendorAgy:
		return "Antigravity"
	}
	return name
}

func newest(a, b *DraftSession) int { return cmp.Compare(b.UpdatedAt, a.UpdatedAt) }

// DefaultDraftChoice takes vendor, model, effort and root from the workspace's
// latest session; Claude and the vendor defaults when it has none. The root is
// the latest session's when it is still usable, else the first usable one.
func DefaultDraftChoice(workspaceID string, usableRoots []string, sessions []DraftSession) DraftChoice {
	var latest *DraftSession
	for i := range sessions {
		s := &sessions[i]
		if s.WorkspaceID != workspaceID || !slices.Contains(MenuVendors(), s.Vendor) {
			continue
		}
		if latest == nil || newest(s, latest) < 0 {
			latest = s
		}
	}
	rootName := ""
	if len(usableRoots) > 0 {
		rootName = usableRoots[0]
	}
	if latest == nil {
		return DraftChoice{Vendor: vendorClaude, WorkspaceID: workspaceID, RootName: rootName}
	}
	if slices.Contains(usableRoots, latest.RootName) {
		rootName = latest.RootName
	}
	return DraftChoice{Vendor: latest.Vendor, Model: latest.Model, Effort: latest.Effort, WorkspaceID: workspaceID, RootName: rootName}
}

// Hints of a blocked first send. The host refuses such a start with
// workspace.root_invalid or workspace.root_missing, so Send is blocked up front
// and the fix is named instead.
const (
	hintNoRoot   = "This workspace has no source folder. Add one in Workspace settings before starting a session."
	hintPickRoot = "The selected source folder is not part of this workspace. Pick one of its folders in the Workspace chip before starting a session."
)

// DraftSendGuard blocks the first send when the workspace has no usable root or
// the draft's root is not one of them. A workspace still unknown blocks
// nothing.
func DraftSendGuard(known bool, usableRoots []string, rootName string) (blocked bool, hint string) {
	switch {
	case !known:
		return false, ""
	case len(usableRoots) == 0:
		return true, hintNoRoot
	case !slices.Contains(usableRoots, rootName):
		return true, hintPickRoot
	}
	return false, ""
}

// MaxRecentModels bounds the recent models of one vendor and workspace.
const MaxRecentModels = 5

// RecentModels lists the models of the vendor the workspace used most
// recently, newest first, without repeats and without the default (empty).
func RecentModels(sessions []DraftSession, vendorName, workspaceID string) []string {
	sorted := slices.Clone(sessions)
	slices.SortStableFunc(sorted, func(a, b DraftSession) int { return newest(&a, &b) })
	var seen []string
	for i := range sorted {
		s := &sorted[i]
		if s.Vendor != vendorName || s.WorkspaceID != workspaceID || s.Model == "" || slices.Contains(seen, s.Model) {
			continue
		}
		if seen = append(seen, s.Model); len(seen) == MaxRecentModels {
			break
		}
	}
	return seen
}

// Listing is the answer of one model listing, as the menu reads it.
type Listing struct {
	Models []Model
	// UnavailableReason is empty when Models is the vendor's answer.
	UnavailableReason string
	Refreshing        bool
}

// The effort levels of Fugue's set.
const (
	effortLow    = "low"
	effortMedium = "medium"
	effortHigh   = "high"
	effortXHigh  = "xhigh"
	effortMax    = "max"
)

// EffortLevel is one entry of the effort menu.
type EffortLevel struct{ ID, Label string }

// EffortLevels are the levels a vendor can offer, in order, with their menu
// labels. An empty id is the vendor's default (Auto).
func EffortLevels() []EffortLevel {
	return []EffortLevel{
		{"", "Auto"}, {effortLow, "low"}, {effortMedium, "med"}, {effortHigh, "high"}, {effortXHigh, "xhigh"}, {effortMax, "max"},
	}
}

// CapabilityEfforts is the levels a vendor with effort accepts at start: its
// capability's own list, else every level. A vendor without effort has none.
func CapabilityEfforts(hasEffort bool, accepted []string) []string {
	if !hasEffort {
		return nil
	}
	if len(accepted) > 0 {
		return slices.Clone(accepted)
	}
	return []string{effortLow, effortMedium, effortHigh, effortXHigh, effortMax}
}

// EffortsForModel is the effort ids one model offers: the listing's own levels
// when it named them, else the vendor capability's base. The listing only
// narrows the capability (a vendor without effort offers none), and an empty
// model id reads the entry the vendor marks as its default.
func EffortsForModel(base []string, l *Listing, modelID string) []string {
	if len(base) == 0 {
		return base
	}
	var listed []Model
	if l != nil && l.UnavailableReason == "" {
		listed = l.Models
	}
	idx := slices.IndexFunc(listed, func(m Model) bool {
		if modelID == "" {
			return m.IsDefault
		}
		return m.ID == modelID
	})
	if idx < 0 || !listed[idx].EffortsKnown {
		return base
	}
	var out []string
	for _, id := range listed[idx].Efforts {
		if slices.Contains(base, id) {
			out = append(out, id)
		}
	}
	return out
}

// EffortResetNote is the hint after a model change reset the effort to Auto:
// the effort is set and the new model's levels do not include it. It is empty
// when the effort stays valid.
func EffortResetNote(effort, model string, offered []string) string {
	if effort == "" || slices.Contains(offered, effort) {
		return ""
	}
	if model == "" {
		model = "the vendor default"
	}
	return effort + " is not available for " + model + "; effort reset to the default."
}

// ModelChipLabel is `<model> · <effort>`: a vendor without effort names only the
// model, and an empty model reads `<Vendor> default`.
func ModelChipLabel(vendorName, model, effort string, hasEffort bool) (modelText, effortText string) {
	if model == "" {
		model = DisplayName(vendorName) + " default"
	}
	if !hasEffort {
		effort = ""
	}
	return model, effort
}

// MenuRow is one row of a model menu group.
type MenuRow struct {
	// Default is the row for the vendor's default model; its ID is empty.
	Default bool
	ID      string
	Label   string
	// Sub is the default model's name next to the Default row, when known.
	Sub     string
	Checked bool
}

// MenuGroup is one vendor's section of the model menu.
type MenuGroup struct {
	Vendor string
	Title  string
	// Reason dims the group with this text; empty for none. Nothing is
	// selectable in a blocked group.
	Reason string
	Rows   []MenuRow
	// More holds the rows past MenuGroupRows, for the "More models" submenu.
	More    []MenuRow
	Loading bool
}

// MenuGroupRows is how many rows a group shows before "More models".
const MenuGroupRows = 8

// MenuVendorInput is what the host knows about one vendor for the menu.
type MenuVendorInput struct {
	Vendor string
	// ProbeKnown says Probe carries an answer.
	ProbeKnown bool
	Outcome    string
	Login      string
	// HasEffort, Modes and ModeSwitch are the probed capability's effort flag
	// and permission mode contract.
	HasEffort bool
	// EffortLevels is the capability's accepted levels; empty means all.
	EffortLevels []string
	Modes        []ModeInfo
	ModeSwitch   ModeSwitch
	Listing      *Listing
	Loading      bool
}

const (
	reasonNotInstalled  = "Not installed"
	reasonSignedOut     = "Signed out"
	reasonCouldNotList  = "Could not list models"
	reasonCouldNotCheck = "Could not check"
	defaultAliasID      = "default"
)

func menuProbeReason(in *MenuVendorInput) string {
	switch {
	case !in.ProbeKnown:
		return ""
	case in.Outcome == "not_installed":
		return reasonNotInstalled
	case in.Outcome == "failed" || in.Outcome == "timed_out":
		return reasonCouldNotCheck
	case in.Login == string(LoginMissing):
		return reasonSignedOut
	}
	return ""
}

func menuListingReason(unavailable string) string {
	switch unavailable {
	case "not_installed":
		return reasonNotInstalled
	case "logged_out":
		return reasonSignedOut
	case "listing_unsupported":
		return "Model list not supported"
	case "timeout":
		return "Timed out"
	}
	return reasonCouldNotList
}

// BuildModelMenu builds the groups for a search text, filtered across every
// vendor without regard to case. A vendor that is not installed or signed out
// has nothing to pick; other reasons leave its Default row selectable.
func BuildModelMenu(inputs []MenuVendorInput, choice *DraftChoice, query string) []MenuGroup {
	q := strings.ToLower(strings.TrimSpace(query))
	groups := make([]MenuGroup, 0, len(inputs))
	for i := range inputs {
		groups = append(groups, buildMenuGroup(&inputs[i], choice, q))
	}
	return groups
}

func buildMenuGroup(in *MenuVendorInput, choice *DraftChoice, q string) MenuGroup {
	var l Listing
	if in.Listing != nil {
		l = *in.Listing
	}
	reason := menuProbeReason(in)
	if reason == "" && l.UnavailableReason != "" {
		reason = menuListingReason(l.UnavailableReason)
	}
	g := MenuGroup{Vendor: in.Vendor, Title: DisplayName(in.Vendor), Reason: reason, Loading: in.Loading || l.Refreshing}
	// Not installed or signed out leaves nothing to pick; other reasons leave the vendor usable.
	if reason != "" && reason != reasonCouldNotCheck && !listingLeavesVendorUsable(l.UnavailableReason) {
		return g
	}
	rows := menuRows(in.Vendor, choice, l.Models, q)
	if len(rows) > MenuGroupRows {
		g.Rows, g.More = rows[:MenuGroupRows], rows[MenuGroupRows:]
	} else {
		g.Rows = rows
	}
	return g
}

// listingLeavesVendorUsable is true for the reasons that keep the Default row
// selectable.
func listingLeavesVendorUsable(unavailable string) bool {
	return unavailable == "listing_unsupported" || unavailable == "timeout" || unavailable == "failed"
}

// isDefaultAlias marks the entry a vendor lists for its own "use the default
// model" choice: the Default row stands for it, so it is no model row and names
// no model. Codex marks a real model as default instead: that one stays
// pickable and is the Default row's note.
func isDefaultAlias(m *Model) bool { return m.IsDefault && m.ID == defaultAliasID }

func menuRows(vendorName string, choice *DraftChoice, listed []Model, q string) []MenuRow {
	current := func(id string) bool { return choice.Vendor == vendorName && choice.Model == id }
	var rows []MenuRow
	if q == "" {
		sub := ""
		for i := range listed {
			if listed[i].IsDefault && !isDefaultAlias(&listed[i]) {
				sub = listed[i].Label
				break
			}
		}
		rows = append(rows, MenuRow{Default: true, Label: "Default", Sub: sub, Checked: current("")})
	}
	for i := range listed {
		m := &listed[i]
		if !menuRowMatches(m, q) {
			continue
		}
		label := m.Label
		if label == "" {
			label = m.ID
		}
		rows = append(rows, MenuRow{ID: m.ID, Label: label, Checked: current(m.ID)})
	}
	return rows
}

func menuRowMatches(m *Model, q string) bool {
	if q == "" {
		return !isDefaultAlias(m)
	}
	return strings.Contains(strings.ToLower(m.ID), q) || strings.Contains(strings.ToLower(m.Label), q)
}
