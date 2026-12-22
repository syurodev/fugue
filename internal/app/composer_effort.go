package app

import (
	"context"

	"github.com/syurodev/fugue/internal/vendor"
)

// What a session's composer offers that depends on the vendor's capability:
// the effort menu and chip (vendor-runtime §7.2), steering and task control.

func effortOptionViews(levels []vendor.EffortLevel) []EffortOptionView {
	out := make([]EffortOptionView, 0, len(levels))
	for _, l := range levels {
		out = append(out, EffortOptionView{ID: l.ID, Label: l.Label})
	}
	return out
}

func (s *VendorService) fillSessionEffort(ctx context.Context, out *ComposerStateView, sessionID string, caps *vendor.Capability) error {
	if !caps.Effort {
		return nil
	}
	info, err := s.store.Snapshot(ctx, sessionID)
	if err != nil {
		return publicVendorError(err)
	}
	menu := vendor.EffortMenu(s.offeredEfforts(ctx, &info, caps, s.cachedModels), s.sessions.autoEffortAvailable(sessionID))
	if menu == nil {
		return nil
	}
	turnActive := false
	switch vendor.SessionState(info.State) {
	case vendor.StateRunning, vendor.StateAwaitingApproval, vendor.StateWaiting:
		turnActive = true
	case vendor.StateStarting, vendor.StateReady, vendor.StateDetached, vendor.StateClosed:
	}
	chip := vendor.NewEffortChip(info.Effort, caps.EffortSwitch, turnActive, out.Stopped)
	out.EffortOptions, out.EffortChip = effortOptionViews(menu), &chip
	out.EffortResetNote = s.sessions.activity.EffortNote(sessionID)
	return nil
}

// steerCapable reads the vendor's capability.steer; a vendor with no adapter
// cannot steer.
func (s *VendorService) steerCapable(vendorName string) bool {
	adapter, err := s.adapterFor(vendorName)
	return err == nil && capabilityOf(adapter).Steer
}

// taskControlCapable reads the vendor's capability.background_task_control; a vendor with no adapter cannot
// control a task.
func (s *VendorService) taskControlCapable(vendorName string) bool {
	adapter, err := s.adapterFor(vendorName)
	return err == nil && capabilityOf(adapter).BackgroundTaskControl
}

// fillTaskControl offers Stop and Background only on a session that is live: a stopped one has no task left to
// control, whatever the vendor can do.
func (v *ComposerStateView) fillTaskControl(capable bool) {
	if !capable || v.Stopped {
		return
	}
	v.Session.BackgroundTaskControl = true
	v.Session.TaskBackgroundLabel, v.Session.TaskStopLabel = taskBackgroundLabel, taskStopLabel
}
