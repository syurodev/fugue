package app

import (
	"context"
	"slices"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// The reasoning effort of a running session (vendor-runtime §7.2). No path
// here restarts a process.

// VendorEffortSwitch is when a capability says an effort change applies.
type VendorEffortSwitch = vendor.EffortSwitch

// The effort switch kinds, as the Host API names them.
const (
	VendorEffortSwitchImmediate = vendor.EffortSwitchImmediate
	VendorEffortSwitchNextTurn  = vendor.EffortSwitchNextTurn
)

// SetVendorSessionEffort is one SetSessionEffort command; an empty Effort is
// the vendor's default (Auto).
type SetVendorSessionEffort struct{ CommandID, SessionID, Effort string }

// SetEffort changes the effort of a running vendor session. Only a local
// principal may. The value is checked against what the session's model offers
// before anything reaches the vendor, and only the level the vendor confirmed
// is recorded.
func (s *VendorService) SetEffort(ctx context.Context, principal string, cmd *SetVendorSessionEffort) (VendorSessionView, error) {
	if err := authorizeVendor(principal); err != nil {
		return VendorSessionView{}, err
	}
	if cmd.Effort != "" && !slices.Contains(vendor.CapabilityEfforts(true, nil), cmd.Effort) {
		return VendorSessionView{}, vendor.ErrInvalidEffort
	}
	info, err := s.store.Snapshot(ctx, cmd.SessionID)
	if err != nil {
		return VendorSessionView{}, publicVendorError(err)
	}
	adapter, err := s.adapterFor(info.Vendor)
	if err != nil {
		return VendorSessionView{}, err
	}
	caps := capabilityOf(adapter)
	if caps.EffortSwitch == "" {
		return VendorSessionView{}, vendor.ErrEffortSwitchUnsupported
	}
	canonical := []string{"set_effort", cmd.SessionID, cmd.Effort}
	return s.runForView(ctx, cmd.CommandID, canonical, VendorSwitchLimit, func(opCtx context.Context) (VendorSessionView, error) {
		if err := s.requireUnlocked(); err != nil {
			return VendorSessionView{}, err
		}
		if s.sessions.actor(cmd.SessionID) == nil {
			return VendorSessionView{}, publicVendorError(vendorstore.ErrSessionNotFound)
		}
		if cmd.Effort != "" && !slices.Contains(s.offeredEfforts(opCtx, &info, &caps, s.listedModels(principal)), cmd.Effort) {
			return VendorSessionView{}, vendor.ErrInvalidEffort
		}
		if err := s.sessions.SetEffort(opCtx, cmd.SessionID, cmd.Effort); err != nil {
			return VendorSessionView{}, publicVendorError(err)
		}
		s.sessions.activity.SetEffortNote(cmd.SessionID, "")
		return s.view(context.WithoutCancel(opCtx), cmd.SessionID)
	})
}

// SetEffort asks the session's actor to change the vendor's effort.
func (m *VendorSessions) SetEffort(ctx context.Context, sessionID, effort string) error {
	return m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpSetEffort, effort: effort},
	})
}

// autoEffortAvailable is false only when a live session says it cannot go
// back to the vendor's default.
func (m *VendorSessions) autoEffortAvailable(sessionID string) bool {
	if actor := m.actor(sessionID); actor != nil {
		if lister, ok := actor.session.(vendor.EffortLister); ok {
			return lister.AutoEffortAvailable()
		}
	}
	return true
}

// resetEffort goes back to Auto only while judged is still the recorded level,
// so it never overwrites a switch made meanwhile. It reports whether it did.
func (m *VendorSessions) resetEffort(ctx context.Context, sessionID, judged string) (bool, error) {
	var done bool
	err := m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpSetEffort, onlyFrom: &judged, resetOut: &done},
	})
	return done, err
}

// availableEfforts returns the levels a live session reports, nil otherwise.
func (m *VendorSessions) availableEfforts(sessionID string) []string {
	actor := m.actor(sessionID)
	if actor == nil {
		return nil
	}
	if lister, ok := actor.session.(vendor.EffortLister); ok {
		return lister.AvailableEfforts()
	}
	return nil
}

// runConditionalEffort skips a conditional change whose premise moved.
func (a *vendorSessionActor) runConditionalEffort(ctx context.Context, c *actorControl) error {
	if c.onlyFrom != nil && a.info.Effort != *c.onlyFrom {
		return nil
	}
	if err := a.runSetEffort(ctx, c.effort); err != nil {
		return err
	}
	if c.resetOut != nil {
		*c.resetOut = true
	}
	return nil
}

// runSetEffort runs on the actor: the vendor's switch, then the record.
func (a *vendorSessionActor) runSetEffort(ctx context.Context, effort string) error {
	switch a.state.Kind {
	case vendor.StateReady, vendor.StateRunning, vendor.StateAwaitingApproval, vendor.StateWaiting:
	case vendor.StateStarting, vendor.StateDetached, vendor.StateClosed:
		return errcode.New(errcode.VendorSessionState, "the session cannot change effort in its current state")
	}
	switcher, ok := a.session.(vendor.EffortSwitcher)
	if !ok {
		return vendor.ErrEffortSwitchUnsupported
	}
	applied, err := switcher.SetEffort(ctx, effort)
	if err != nil {
		return a.mapControlError(ctx, "vendor effort change failed", err)
	}
	if applied == a.info.Effort {
		return nil
	}
	state, waiting := stateToStore(a.state)
	if err := a.append(ctx, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: state, WaitingReason: waiting, Effort: &applied,
	}); err != nil {
		return err
	}
	a.info.Effort = applied
	a.manager.deps.Logger.InfoContext(ctx, "vendor session effort changed",
		"session_id", a.info.ID, "vendor", a.info.Vendor, "effort", applied)
	return nil
}

// modelSource reads a vendor account's model listing for the effort levels.
type modelSource func(ctx context.Context, vendorName, accountID string) (VendorModelsView, bool)

// modelListingWait bounds how long a switch waits for a listing that is not
// cached; without it the vendor judges the level itself.
const modelListingWait = time.Second

// listedModels reads the listing for principal, waiting shortly when none is
// cached.
func (s *VendorService) listedModels(principal string) modelSource {
	return func(ctx context.Context, vendorName, accountID string) (VendorModelsView, bool) {
		ctx, cancel := s.ops.boundedBy(ctx, modelListingWait)
		defer cancel()
		view, err := s.ListModels(ctx, principal, vendorName, accountID, false)
		return view, err == nil
	}
}

// cachedModels answers only from the cache, so a composer read never waits on
// a vendor CLI; a missing or stale entry starts a listing for the next read.
func (s *VendorService) cachedModels(ctx context.Context, vendorName, accountID string) (VendorModelsView, bool) {
	adapter, err := s.adapterFor(vendorName)
	if err != nil || s.models == nil {
		return VendorModelsView{}, false
	}
	home, err := s.homeFor(vendorName, accountID)
	if err != nil {
		return VendorModelsView{}, false
	}
	return s.models.peek(ctx, vendorName, accountID, adapter, home)
}

// offeredEfforts is the levels the session can take now: the live session's
// own list, else the vendor's levels narrowed by its model's listing.
func (s *VendorService) offeredEfforts(ctx context.Context, info *vendorstore.Session, caps *vendor.Capability, source modelSource) []string {
	if live := s.sessions.availableEfforts(info.ID); live != nil {
		return live
	}
	model := info.Model
	if current, ok := s.sessions.liveModel(info.ID); ok {
		model = current
	}
	return s.modelEfforts(ctx, info, caps, model, source)
}

func (s *VendorService) modelEfforts(ctx context.Context, info *vendorstore.Session, caps *vendor.Capability, model string, source modelSource) []string {
	var listing vendor.Listing
	if view, ok := source(ctx, info.Vendor, info.AccountID); ok {
		listing.UnavailableReason = view.UnavailableReason
		for i := range view.Models {
			m := &view.Models[i]
			listing.Models = append(listing.Models, vendor.Model{ID: m.ID, IsDefault: m.IsDefault, Efforts: m.Efforts, EffortsKnown: m.EffortsKnown})
		}
	}
	return vendor.EffortsForModel(vendor.CapabilityEfforts(caps.Effort, caps.EffortLevels), &listing, model)
}

// resetEffortForModel goes back to Auto when the new model does not offer the
// recorded level, and keeps the line the composer shows about it. The model
// switch already happened, so a failed reset is logged, not returned.
func (s *VendorService) resetEffortForModel(ctx context.Context, principal, sessionID, model string) {
	s.sessions.activity.SetEffortNote(sessionID, "")
	info, err := s.store.Snapshot(ctx, sessionID)
	if err != nil || info.Effort == "" {
		return
	}
	adapter, err := s.adapterFor(info.Vendor)
	if err != nil {
		return
	}
	caps := capabilityOf(adapter)
	if caps.EffortSwitch == "" {
		return
	}
	offered := s.modelEfforts(ctx, &info, &caps, model, s.listedModels(principal))
	note := vendor.EffortResetNote(info.Effort, model, offered)
	if note == "" {
		return
	}
	reset, err := s.sessions.resetEffort(ctx, sessionID, info.Effort)
	if err != nil {
		s.log().WarnContext(ctx, "resetting the effort after a model change failed",
			logFieldSessionID, sessionID, "code", errcode.CodeOf(err))
		return
	}
	if reset {
		s.sessions.activity.SetEffortNote(sessionID, note)
	}
}
