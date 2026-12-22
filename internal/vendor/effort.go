package vendor

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// EffortSwitch says when a vendor applies an effort change on a running
// session (vendor-runtime §7.2). Empty means the vendor cannot.
type EffortSwitch string

const (
	// EffortSwitchImmediate means the vendor confirms the new level on the request.
	EffortSwitchImmediate EffortSwitch = "immediate"
	// EffortSwitchNextTurn means the level can only travel with the next turn. No
	// adapter declares it yet.
	EffortSwitchNextTurn EffortSwitch = "next_turn"
)

// Fixed refusals. Neither carries the value asked for nor vendor text.
var (
	ErrInvalidEffort           = errcode.New(errcode.VendorInvalidEffort, "the reasoning effort is not one this model offers")
	ErrEffortSwitchUnsupported = errcode.New(errcode.VendorEffortUnsupported, "the vendor cannot change the reasoning effort of this running session")
)

// EffortSwitcher is implemented by sessions that can change the reasoning
// effort mid-session without restarting the process.
type EffortSwitcher interface {
	// SetEffort asks for effort, empty for the vendor's default, and returns
	// the level the vendor confirmed, which may differ from the one asked for.
	// An error means the previous level still holds.
	SetEffort(ctx context.Context, effort string) (string, error)
}

// EffortLister is implemented by sessions that report the levels the live
// session offers; nil means the session does not say.
type EffortLister interface {
	AvailableEfforts() []string
	// AutoEffortAvailable is false when the session cannot go back to the
	// vendor's default.
	AutoEffortAvailable() bool
}

// EffortDropper is implemented by sessions that can resume without the
// recorded effort when the vendor no longer offers it.
type EffortDropper interface {
	EffortDropped() bool
}
