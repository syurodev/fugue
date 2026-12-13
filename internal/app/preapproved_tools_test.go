package app

import (
	"slices"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/vendor"
)

// TestPreApprovedBridgeToolsAreAReviewedList is the golden list of FUG-232:
// the tools that may run without asking. Adding a tool here is a reviewed
// change; a new bridge tool asks by default. Memory tools never belong in it.
func TestPreApprovedBridgeToolsAreAReviewedList(t *testing.T) {
	t.Parallel()
	want := []string{
		"fugue_task_accept",
		"fugue_task_answer",
		"fugue_task_ask",
		"fugue_task_cancel",
		"fugue_task_done",
		"fugue_task_followup",
		"fugue_task_recover",
		"fugue_task_reject",
		"fugue_task_result",
		"fugue_task_retry",
		"fugue_task_send",
		"fugue_task_start",
		"fugue_task_status",
		"fugue_team_amend",
		"fugue_team_brief",
		"fugue_team_note",
		"fugue_team_propose",
		"fugue_team_read",
		"fugue_ui_list_screens",
		"fugue_ui_open",
		"fugue_ui_prefill",
	}
	tools := teamTaskTools(nil)
	tools = append(tools, teamProposeTool(nil), teamAmendTool(nil))
	tools = append(tools, memoryTools(nil, nil, nil)...)
	tools = append(tools, uiTools(nil, nil)...)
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
