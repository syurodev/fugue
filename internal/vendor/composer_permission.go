package vendor

import "slices"

// The permission chip of the composer: the modes a vendor lets the user pick,
// by the vendor's own names, and what the chip says about the one in effect.

// Fixed chip texts.
const (
	AutoApprovesTooltip = "Auto-approves actions; the vendor decides what still asks."
	ReadOnlyModeTooltip = "Fixed for this session — this vendor cannot change mode mid-session"
	permissionTooltip   = "Permission mode"
	permissionDefault   = "Vendor default"
)

// PermissionOptions are the vendor's own modes, cut to those the session offers
// when it lists them (agy); an empty list offers the whole allowlist.
func PermissionOptions(all []ModeInfo, available []string) []ModeInfo {
	if len(available) == 0 {
		return slices.Clone(all)
	}
	out := make([]ModeInfo, 0, len(all))
	for _, o := range all {
		if slices.Contains(available, o.ID) {
			out = append(out, o)
		}
	}
	return out
}

// PermissionChip is what the permission chip shows.
type PermissionChip struct {
	Label        string
	AutoApproves bool
	// Pending marks a requested mode the vendor has not confirmed: shown faint
	// with an ellipsis.
	Pending bool
	// ReadOnly is set after start where the vendor cannot switch mid-session.
	ReadOnly bool
	Tooltip  string
}

// NewPermissionChip builds the chip. effective is the mode the vendor reports
// in effect (live) or the draft's choice; pending is a requested mode not yet
// confirmed. A mode outside the options reads as its raw text.
func NewPermissionChip(all []ModeInfo, mode ModeSwitch, effective, pending string, started bool) PermissionChip {
	shown := effective
	if pending != "" {
		shown = pending
	}
	var option *ModeInfo
	for i := range all {
		if all[i].ID == shown {
			option = &all[i]
			break
		}
	}
	label := permissionDefault
	if shown != "" {
		label = shown
		if option != nil {
			label = option.Label
		}
	}
	autoApproves := option != nil && option.AutoApproves && shown != ""
	readOnly := started && mode == ""
	if pending != "" {
		label += "…"
	}
	tooltip := permissionTooltip
	switch {
	case readOnly:
		tooltip = ReadOnlyModeTooltip
	case autoApproves:
		tooltip = AutoApprovesTooltip
	}
	return PermissionChip{Label: label, AutoApproves: autoApproves, Pending: pending != "", ReadOnly: readOnly, Tooltip: tooltip}
}
