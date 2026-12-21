package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/vendor"
)

// FUG-548: Stop and Background are offered only by a vendor that can control a task, on a session that is live.
func TestComposerOffersTaskControlOnlyToACapableLiveSession(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name    string
		capable bool
		state   string
		want    bool
	}{
		{"capable and live", true, string(SessionStatusRunning), true},
		{"capable and ready", true, cmpReady, true},
		{"not capable", false, string(SessionStatusRunning), false},
		{"capable but closed", true, cmpClosed, false},
		{"capable but detached", true, "detached", false},
	}
	for _, tt := range tests {
		v := stoppedView(func(v *VendorSessionView) { v.State = tt.state })
		got := composerStateOf(v, nil, vendor.ModeCapability{})
		got.fillEnter(v, false)
		got.fillTaskControl(tt.capable)
		s := got.Session
		if s.BackgroundTaskControl != tt.want {
			t.Errorf("%s: background_task_control = %v, want %v (stopped %v)", tt.name, s.BackgroundTaskControl, tt.want, got.Stopped)
		}
		if labels := s.TaskBackgroundLabel != "" && s.TaskStopLabel != ""; labels != tt.want {
			t.Errorf("%s: labels %q/%q, want present = %v", tt.name, s.TaskBackgroundLabel, s.TaskStopLabel, tt.want)
		}
	}
}
