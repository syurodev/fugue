package app

import (
	"slices"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/vendor"
)

// TestPreApprovedBridgeToolsAreAReviewedList is the golden list of FUG-232:
// the tools that may run without asking. Adding a tool here is a reviewed
// change; a new bridge tool asks by default. Only coordination tools that
// cannot change code, data or the outside world belong in it.
func TestPreApprovedBridgeToolsAreAReviewedList(t *testing.T) {
	t.Parallel()
	want := []string{
		"fugue_task_ask",
		"fugue_task_done",
		"fugue_task_result",
		"fugue_task_status",
		"fugue_team_brief",
		"fugue_team_note",
		"fugue_team_read",
	}
	tools := teamTaskTools(nil)
	tools = append(tools, teamProposeTool(nil), teamAmendTool(nil))
	tools = append(tools, memoryTools(nil, nil, nil)...)
	svc := newSessionToolService(nil, tools, nil, nil, nil, nil, nil)
	got := svc.PreApprovedNames()
	if diff := cmp.Diff(want, got); diff != "" {
		t.Errorf("pre-approved bridge tools (-want +got):\n%s", diff)
	}
	if !slices.IsSorted(got) {
		t.Errorf("names = %v, want them sorted", got)
	}
	if bridge := bridgeWithPreApproved(vendor.Bridge{Binary: "/bin/fugue", Socket: "/run/fugue.sock"}, svc); !slices.Equal(bridge.PreApproved, want) {
		t.Errorf("session bridge = %v, want %v", bridge.PreApproved, want)
	}
}
