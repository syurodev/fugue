package app

import (
	"context"
	"errors"
	"slices"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// The mode switch kinds a capability reports, as the Host API names them.
const (
	VendorModeSwitchImmediate = string(vendor.ModeSwitchImmediate)
	VendorModeSwitchNextTurn  = string(vendor.ModeSwitchNextTurn)
)

// VendorModeInfo describes one allowlisted mode for display.
type VendorModeInfo = vendor.ModeInfo

// SetVendorSessionMode is one SetSessionMode command (host-api §5.1).
type SetVendorSessionMode struct{ CommandID, SessionID, Mode string }

// modeCapabilityOf returns the permission mode contract an adapter declares.
// An adapter without a static capability offers no modes.
func modeCapabilityOf(ad vendor.Adapter) vendor.ModeCapability {
	if direct, ok := ad.(interface{ Capability() vendor.Capability }); ok {
		return direct.Capability().Mode
	}
	return vendor.ModeCapability{}
}

// SetMode changes the permission mode of a running vendor session. Only a
// local principal may: a model or a tool acts through the session principal
// and never reaches this call (ask-plan AP-04). The mode is checked against the
// vendor's allowlist before anything is sent, the vendor's own switch runs, and
// the mode is recorded only on the vendor's answer. A vendor that cannot switch
// a running session fails with vendor.mode_unsupported.
func (s *VendorService) SetMode(ctx context.Context, principal string, cmd *SetVendorSessionMode) (VendorSessionView, error) {
	if err := authorizeVendor(principal); err != nil {
		return VendorSessionView{}, err
	}
	info, err := s.store.Snapshot(ctx, cmd.SessionID)
	if err != nil {
		return VendorSessionView{}, publicVendorError(err)
	}
	adapter, err := s.adapterFor(info.Vendor)
	if err != nil {
		return VendorSessionView{}, err
	}
	caps := modeCapabilityOf(adapter)
	if cmd.Mode == "" || !slices.Contains(caps.Modes, cmd.Mode) {
		return VendorSessionView{}, vendor.ErrInvalidMode
	}
	if caps.Switch == "" {
		return VendorSessionView{}, vendor.ErrModeSwitchUnsupported
	}
	canonical := []string{"set_mode", cmd.SessionID, cmd.Mode}
	return s.runForView(ctx, cmd.CommandID, canonical, VendorUnaryLimit, func(opCtx context.Context) (VendorSessionView, error) {
		if err := s.requireUnlocked(); err != nil {
			return VendorSessionView{}, err
		}
		res, err := s.sessions.SetMode(opCtx, cmd.SessionID, cmd.Mode)
		if err != nil {
			return VendorSessionView{}, publicVendorError(err)
		}
		view, err := s.view(context.WithoutCancel(opCtx), cmd.SessionID)
		if err != nil {
			return VendorSessionView{}, err
		}
		if !res.Applied {
			view.PendingPermissionMode = cmd.Mode
		}
		return view, nil
	})
}

// SetMode asks the session's actor to switch the vendor's mode.
func (m *VendorSessions) SetMode(ctx context.Context, sessionID, mode string) (vendor.ModeResult, error) {
	var out vendor.ModeResult
	if err := m.call(ctx, sessionID, &actorCommand{kind: commandSetMode, mode: mode, modeOut: &out}); err != nil {
		return vendor.ModeResult{}, err
	}
	return out, nil
}

// reportedMode reads the mode a session reports as in effect; empty when the
// vendor reports none.
func reportedMode(s vendor.Session) string {
	if r, ok := s.(vendor.ModeReporter); ok {
		return r.PermissionMode()
	}
	return ""
}

// adoptReportedMode records on info the mode a started session reports.
func adoptReportedMode(info *vendorstore.Session, s vendor.Session) {
	if mode := reportedMode(s); mode != "" {
		info.PermissionMode = mode
	}
}

// adoptDroppedEffort records Auto when the resumed session could not take the
// recorded effort.
func adoptDroppedEffort(info *vendorstore.Session, s vendor.Session) {
	if d, ok := s.(vendor.EffortDropper); ok && d.EffortDropped() {
		info.Effort = ""
	}
}

// restorableMode returns the stored mode only when it is on the vendor's
// allowlist: a policy the user set outside Fugue is reported but never sent
// back to the vendor.
func (m *VendorSessions) restorableMode(vendorName, stored string) string {
	adapter, err := m.adapterFor(vendorName)
	if err != nil || stored == "" || !slices.Contains(modeCapabilityOf(adapter).Modes, stored) {
		return ""
	}
	return stored
}

// setPermissionMode runs on the actor: the vendor's switch, then the record.
func (a *vendorSessionActor) setPermissionMode(ctx context.Context, mode string, out *vendor.ModeResult) error {
	if a.detaching {
		return vendor.ErrSessionClosed
	}
	switcher, ok := a.session.(vendor.ModeSwitcher)
	if !ok {
		return vendor.ErrModeSwitchUnsupported
	}
	res, err := switcher.SetPermissionMode(ctx, mode)
	if err != nil {
		a.logError(ctx, "vendor permission mode change failed", err)
		if errors.Is(err, vendor.ErrSessionClosed) {
			return vendor.ErrSessionClosed
		}
		return safeActorError(err)
	}
	*out = res
	return a.syncPermissionMode(ctx)
}

// syncPermissionMode records the mode the vendor reports when it differs from
// the recorded one. It is the only writer of the mode, so the record follows
// what the vendor confirmed and nothing else.
func (a *vendorSessionActor) syncPermissionMode(ctx context.Context) error {
	mode := reportedMode(a.session)
	if mode == "" || mode == a.info.PermissionMode {
		return nil
	}
	state, waiting := stateToStore(a.state)
	if err := a.append(ctx, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: state, WaitingReason: waiting, PermissionMode: mode,
	}); err != nil {
		return err
	}
	a.info.PermissionMode = mode
	a.manager.deps.Logger.InfoContext(ctx, "vendor session permission mode changed",
		"session_id", a.info.ID, "vendor", a.info.Vendor, "permission_mode", mode)
	return nil
}

// syncAfter records a mode the vendor applied during a successful command:
// a vendor that takes the mode as a turn override confirms it with the turn.
func (a *vendorSessionActor) syncAfter(ctx context.Context, err error) error {
	if err != nil {
		return err
	}
	return a.syncPermissionMode(ctx)
}

// availablePermissionModes returns the modes a live session offers when its
// vendor lists them per session, and nil otherwise.
func (m *VendorSessions) availablePermissionModes(sessionID string) []string {
	actor := m.actor(sessionID)
	if actor == nil {
		return nil
	}
	if lister, ok := actor.session.(vendor.ModeLister); ok {
		return lister.AvailablePermissionModes()
	}
	return nil
}
