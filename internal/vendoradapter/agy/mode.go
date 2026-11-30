package agy

import (
	"context"
	"fmt"
	"slices"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// The permission mode of an agy session (vendor-runtime §7): an ACP mode id.
// session/new and session/load report the current mode and the modes the
// account offers; session/set_mode changes it. The host allowlist is the
// intersection with what agy advertises: a mode the account does not offer is
// never sent, and agy's own --mode and dangerously-skip-permissions flags stay
// on the §8 denylist.
const modeSwitchTimeout = 5 * time.Second

func permissionModes() []string { return []string{"default", "accept-edits", "plan", "auto"} }

func modeCapability() vendor.ModeCapability {
	return vendor.ModeCapability{
		Modes: permissionModes(),
		Info: []vendor.ModeInfo{
			{ID: "default", Label: "Default"},
			{ID: "accept-edits", Label: "Accept edits"},
			{ID: "plan", Label: "Plan"},
			{ID: "auto", Label: "Auto", AutoApproves: true},
		},
		Switch: vendor.ModeSwitchImmediate,
	}
}

func validateMode(mode string) error {
	if err := vendor.ValidateMode(modeCapability(), mode); err != nil {
		return fmt.Errorf("agy permission mode: %w", err)
	}
	return nil
}

var (
	_ vendor.ModeSwitcher = (*Session)(nil)
	_ vendor.ModeReporter = (*Session)(nil)
)

// PermissionMode returns the mode agy reports as in effect.
func (s *Session) PermissionMode() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.modes == nil {
		return ""
	}
	return s.modes.CurrentModeID
}

var _ vendor.ModeLister = (*Session)(nil)

// AvailablePermissionModes returns the allowlisted modes agy advertised for
// this session, in allowlist order: the host never offers a mode the account
// does not have.
func (s *Session) AvailablePermissionModes() []string {
	var out []string
	for _, mode := range permissionModes() {
		if s.advertisesMode(mode) {
			out = append(out, mode)
		}
	}
	return out
}

func (s *Session) advertisesMode(mode string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.modes == nil {
		return false
	}
	return slices.ContainsFunc(s.modes.AvailableModes, func(m SessionMode) bool { return m.ID == mode })
}

// applyProfileMode sets the start or resume mode when it differs from the one
// the vendor reported; a failure ends the start.
func (s *Session) applyProfileMode(ctx context.Context, mode string) error {
	if mode == "" || s.PermissionMode() == mode {
		return nil
	}
	if _, err := s.SetPermissionMode(ctx, mode); err != nil {
		s.cleanupStartup(ctx)
		return err
	}
	return nil
}

// SetPermissionMode sends session/set_mode and records the mode on agy's
// success answer. A refusal leaves the previous mode, and the vendor's error
// text never leaves the adapter.
func (s *Session) SetPermissionMode(ctx context.Context, mode string) (vendor.ModeResult, error) {
	if mode == "" {
		return vendor.ModeResult{}, vendor.ErrInvalidMode
	}
	if err := validateMode(mode); err != nil {
		return vendor.ModeResult{}, err
	}
	if !s.advertisesMode(mode) {
		return vendor.ModeResult{}, errcode.New(errcode.FailedPrecondition, "agy does not offer this permission mode for the session")
	}
	s.mu.Lock()
	closed := s.state == stateClosed
	acpSID := s.acpSessionID
	s.mu.Unlock()
	if closed {
		return vendor.ModeResult{}, s.closedErr()
	}
	ch, cid, raw, err := s.prepareRPC(MethodSessionSetMode, SessionSetModeParams{SessionID: acpSID, ModeID: mode})
	if err != nil {
		return vendor.ModeResult{}, err
	}
	defer s.removePendingRPC(cid)
	if writeErr := s.writeRawLine(ctx, raw); writeErr != nil {
		return vendor.ModeResult{}, writeErr
	}
	timer := s.clock.NewTimer(modeSwitchTimeout)
	defer timer.Stop()
	select {
	case frame := <-ch:
		if frame.Error != nil {
			return vendor.ModeResult{}, errcode.New(errcode.FailedPrecondition, "agy refused the permission mode change")
		}
		s.mu.Lock()
		s.modes.CurrentModeID = mode
		s.mu.Unlock()
		return vendor.ModeResult{Mode: mode, Applied: true}, nil
	case <-timer.C():
		return vendor.ModeResult{}, errcode.New(errcode.DeadlineExceeded, "agy did not answer the permission mode change")
	case <-s.closeNotify:
		return vendor.ModeResult{}, s.closedErr()
	case <-ctx.Done():
		return vendor.ModeResult{}, errcode.Wrap(errcode.Canceled, "permission mode change canceled", ctx.Err())
	}
}

// requireNative refuses attachments this vendor cannot take natively.
func requireNative(atts []vendor.Attachment) error {
	capab := Capability()
	if err := vendor.RequireNative(atts, &capab); err != nil {
		return fmt.Errorf("check attachments: %w", err)
	}
	return nil
}
