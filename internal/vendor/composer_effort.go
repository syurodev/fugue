package vendor

import "slices"

// The effort chip of a session's composer (vendor-runtime §7.2).

// Fixed chip texts.
const (
	readOnlyEffortTooltip = "Fixed for this session — this vendor cannot change effort mid-session"
	nextTurnEffortTooltip = "Applies from the next turn"
	effortTooltip         = "Reasoning effort"
	stoppedEffortTooltip  = "Resume the session to change effort"
)

// EffortChip is what the effort chip shows.
type EffortChip struct {
	Label string
	// Pending marks a level the vendor has not taken yet.
	Pending  bool
	ReadOnly bool
	Tooltip  string
}

// NewEffortChip builds the chip for the level in effect; a stopped session
// takes no change until it resumes.
func NewEffortChip(effort string, mode EffortSwitch, turnActive, stopped bool) EffortChip {
	chip := EffortChip{Label: effort, Tooltip: effortTooltip}
	levels := EffortLevels()
	if i := slices.IndexFunc(levels, func(l EffortLevel) bool { return l.ID == effort }); i >= 0 {
		chip.Label = levels[i].Label
	}
	switch {
	case stopped:
		chip.ReadOnly, chip.Tooltip = true, stoppedEffortTooltip
	case mode == "":
		chip.ReadOnly, chip.Tooltip = true, readOnlyEffortTooltip
	case turnActive:
		chip.Tooltip = nextTurnEffortTooltip
	}
	return chip
}

// EffortMenu is the menu of the offered levels, Auto first when the session
// can go back to it; empty when the model offers none.
func EffortMenu(offered []string, auto bool) []EffortLevel {
	if len(offered) == 0 {
		return nil
	}
	var out []EffortLevel
	for _, l := range EffortLevels() {
		if l.ID == "" && auto || slices.Contains(offered, l.ID) {
			out = append(out, l)
		}
	}
	return out
}
