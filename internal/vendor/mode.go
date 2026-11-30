package vendor

import (
	"context"
	"slices"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// ModeSwitch says when a vendor applies a permission mode change on a running
// session (vendor-runtime §7). The empty value means the vendor cannot switch
// a running session: the mode is chosen at start and stays.
type ModeSwitch string

// Mode switch kinds.
const (
	// ModeSwitchImmediate: the vendor answers the switch request, so the host
	// records the mode on that answer.
	ModeSwitchImmediate ModeSwitch = "immediate"
	// ModeSwitchNextTurn: the vendor takes the mode as an override on its next
	// turn request; the host records it when the vendor accepts that turn.
	ModeSwitchNextTurn ModeSwitch = "next_turn"
)

// ModeInfo describes one allowlisted mode for display: the vendor's own name
// for it, and whether the vendor auto-approves actions in it, which the app
// shows with a warning.
type ModeInfo struct {
	ID           string
	Label        string
	AutoApproves bool
}

// ModeCapability is the permission mode contract of one vendor. Modes is the
// host allowlist in the vendor's own names: a mode outside it is never sent to
// the vendor and never listed, whatever the vendor itself offers. Info
// describes the same modes in the same order.
type ModeCapability struct {
	Modes  []string
	Info   []ModeInfo
	Switch ModeSwitch
}

// ErrInvalidMode reports a permission mode that is not on the vendor's
// allowlist. The value is never echoed.
var ErrInvalidMode = errcode.New(errcode.VendorInvalidMode, "the permission mode is not allowed for this vendor")

// ErrModeSwitchUnsupported reports a mid-session mode switch on a vendor that
// cannot do it.
var ErrModeSwitchUnsupported = errcode.New(errcode.VendorModeUnsupported, "the vendor cannot change the permission mode of a running session")

// ValidateMode accepts the empty mode (the vendor's own default stays) and any
// mode on the allowlist; everything else is refused before it can reach argv
// or a protocol message.
func ValidateMode(c ModeCapability, mode string) error {
	if mode == "" || slices.Contains(c.Modes, mode) {
		return nil
	}
	return ErrInvalidMode
}

// ModeResult is what a switch request achieved. Mode is the mode the vendor
// reports as in effect, which can differ from the one asked for. Applied is
// false when the vendor holds the request for its next turn: Mode is then the
// mode still in effect.
type ModeResult struct {
	Mode    string
	Applied bool
}

// ModeSwitcher is implemented by sessions that can change the permission mode
// of the running vendor session. Only a user command reaches it (ask-plan
// AP-04); the host validates the mode before the call and the adapter checks
// it again.
type ModeSwitcher interface {
	SetPermissionMode(ctx context.Context, mode string) (ModeResult, error)
}

// ModeReporter is implemented by sessions that know the permission mode the
// vendor reports as in effect: the answer at the handshake and after every
// confirmed switch. It is empty when the vendor did not report one.
type ModeReporter interface {
	PermissionMode() string
}

// ModeLister is implemented by sessions whose vendor offers a different set of
// modes per session: it returns the allowlisted modes the vendor advertised for
// this one. A session without it offers the whole allowlist.
type ModeLister interface {
	AvailablePermissionModes() []string
}
