package app

import (
	"fmt"
	"testing"

	"github.com/syurodev/fugue/internal/vendorstore"
)

const toolLineTestName = "Bash"

func toolCallLines(t *testing.T, f *activeTeamFixture) []vendorstore.TeamChannelMessage {
	t.Helper()
	rows, err := f.hp.vendorStore.TeamChannelMessages(t.Context(), f.teamID, vendorstore.TeamChannelPageQuery{Limit: 500})
	if err != nil {
		t.Fatalf("TeamChannelMessages: %v", err)
	}
	var out []vendorstore.TeamChannelMessage
	for i := range rows {
		if rows[i].Kind == vendorstore.ChannelKindToolCall {
			out = append(out, rows[i])
		}
	}
	return out
}

func TestObserveToolCallProjectsToolCallLine(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	ctx := t.Context()
	tasks := f.rt.teamTasks

	tasks.ObserveToolCall(ctx, f.memberBinding.SessionID, toolLineTestName)
	tasks.ObserveToolCall(ctx, f.memberBinding.SessionID, "/etc/passwd -rf")
	tasks.ObserveToolCall(ctx, "not-a-team-session", toolLineTestName)
	lines := toolCallLines(t, f)
	if len(lines) != 1 || lines[0].SenderTaskID != f.memberTaskID {
		t.Fatalf("tool_call lines = %+v, want one from the member task", lines)
	}
	page, err := f.rt.tasksService.PageChannel(ctx, f.teamID, f.memberTaskID, 0, 0, 0)
	if err != nil {
		t.Fatalf("PageChannel: %v", err)
	}
	found := false
	for i := range page {
		if page[i].Kind == vendorstore.ChannelKindToolCall && page[i].Content == toolLineTestName {
			found = true
		}
	}
	if !found {
		t.Fatalf("thread page = %+v, want a tool_call line with the tool name", page)
	}

	f.hp.Vault().Lock()
	tasks.ObserveToolCall(ctx, f.memberBinding.SessionID, "Read")
	if got := len(toolCallLines(t, f)); got != 1 {
		t.Fatalf("tool_call lines after a locked-vault call = %d, want 1 (fail closed)", got)
	}
}

func TestToolLineBudgetCountsOnlyAppendedLinesAndIsBounded(t *testing.T) {
	t.Parallel()
	var s teamTaskService
	for range maxToolLinesPerTask {
		if !s.toolLineAvailable("a") {
			t.Fatal("budget refused before the cap")
		}
		s.countToolLine("a")
	}
	if s.toolLineAvailable("a") {
		t.Fatal("budget allowed a line past the cap")
	}
	if !s.toolLineAvailable("b") {
		t.Fatal("the cap leaked across tasks")
	}
	// Checking the budget alone never spends it (a failed append is free).
	for range 3 {
		s.toolLineAvailable("b")
	}
	if s.toolLines["b"] != 0 {
		t.Fatalf("an availability check spent budget: %d", s.toolLines["b"])
	}
	s.dropToolLines("a")
	if !s.toolLineAvailable("a") {
		t.Fatal("dropToolLines did not forget the ended task")
	}
	for i := range maxTrackedToolTasks + 5 {
		s.countToolLine(fmt.Sprintf("t%d", i))
	}
	if len(s.toolLines) > maxTrackedToolTasks {
		t.Fatalf("tracked tasks = %d, want at most %d", len(s.toolLines), maxTrackedToolTasks)
	}
}
