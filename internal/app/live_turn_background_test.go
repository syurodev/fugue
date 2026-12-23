package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/vendorstore"
)

// FUG-592: the line shows only for a ready session with subagents running; a
// turn has its own line and a stopped session has none left, whatever count was
// last seen.
func TestBackgroundAgentsLabelShowsOnlyBetweenTurns(t *testing.T) {
	t.Parallel()
	tests := []struct {
		state  string
		agents int
		want   string
	}{
		{vendorstore.StateReady, 0, ""},
		{vendorstore.StateReady, 1, "1 subagent running in the background"},
		{vendorstore.StateReady, 2, "2 subagents running in the background"},
		{vendorstore.StateReady, 500, "99+ subagents running in the background"},
		{vendorstore.StateRunning, 2, ""},
		{vendorstore.StateAwaitingApproval, 2, ""},
		{vendorstore.StateDetached, 2, ""},
		{vendorstore.StateClosed, 2, ""},
	}
	for _, tt := range tests {
		if got := BackgroundAgentsLabel(tt.state, tt.agents); got != tt.want {
			t.Errorf("BackgroundAgentsLabel(%s, %d) = %q, want %q", tt.state, tt.agents, got, tt.want)
		}
	}
}
