package app

import (
	"encoding/json"
	"testing"

	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	boardTestBadTool = "bad/tool name"
	boardTestTurn    = "board-turn"
	boardTestMCPTool = "mcp__docs__search"
)

// seedBoardMetrics records one usage item and three tool calls (one with an
// unsafe name) in the member task's session journal.
func seedBoardMetrics(t *testing.T, f *activeTeamFixture) {
	t.Helper()
	ctx := t.Context()
	sess, err := f.hp.vendorStore.Snapshot(ctx, f.memberBinding.SessionID)
	if err != nil {
		t.Fatalf("Snapshot: %v", err)
	}
	items := []*vendorstore.Item{
		{ID: "bu1", TurnID: boardTestTurn, Kind: vendorstore.KindUsage, Metadata: vendorstore.ItemMetadata{InputTokens: 11, OutputTokens: 4, CacheTokens: 2, Cost: 0.5}},
		{ID: "bc1", TurnID: boardTestTurn, Kind: vendorstore.KindToolCall, Metadata: vendorstore.ItemMetadata{Tool: toolLineTestName, Status: vendorstore.ToolSucceeded}},
		{ID: "bc2", TurnID: boardTestTurn, Kind: vendorstore.KindToolCall, Metadata: vendorstore.ItemMetadata{Tool: toolLineTestName, Status: vendorstore.ToolSucceeded}},
		{ID: "bc3", TurnID: boardTestTurn, Kind: vendorstore.KindToolCall, Metadata: vendorstore.ItemMetadata{Tool: boardTestBadTool, Status: vendorstore.ToolSucceeded}},
	}
	seq, err := f.hp.vendorStore.Append(ctx, sess.ID, sess.LastSequence, &vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: boardTestTurn, State: sess.State})
	if err != nil {
		t.Fatalf("append turn: %v", err)
	}
	for _, item := range items {
		if seq, err = f.hp.vendorStore.Append(ctx, sess.ID, seq, &vendorstore.Event{Type: vendorstore.TranscriptItemRecorded, TurnID: boardTestTurn, Item: item}); err != nil {
			t.Fatalf("append item %s: %v", item.ID, err)
		}
	}
}

func boardNode(t *testing.T, view *TeamView, taskID string) *TaskNodeView {
	t.Helper()
	for i := range view.Tasks {
		if view.Tasks[i].TaskID == taskID {
			return &view.Tasks[i]
		}
	}
	t.Fatalf("task %s not in the team view", taskID)
	return nil
}

// TestGetTeamServesBoardMetricsAndSealsNameWhenLocked covers INV-09 for the
// new fields: usage, tools and timing are metadata and survive a locked
// vault, while the name (derived from the goal) is sealed with it.
func TestGetTeamServesBoardMetricsAndSealsNameWhenLocked(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	seedBoardMetrics(t, f)
	ctx := t.Context()

	view, err := f.rt.tasksService.GetTeam(ctx, f.teamID, "")
	if err != nil {
		t.Fatalf("GetTeam: %v", err)
	}
	node := boardNode(t, &view, f.memberTaskID)
	if node.Name == "" {
		t.Fatal("unlocked task name is empty")
	}
	assertBoardMetrics(t, &view, node)

	f.hp.Vault().Lock()
	locked, err := f.rt.tasksService.GetTeam(ctx, f.teamID, "")
	if err != nil {
		t.Fatalf("GetTeam while locked: %v", err)
	}
	lockedNode := boardNode(t, &locked, f.memberTaskID)
	if !locked.VaultLocked || lockedNode.Name != "" || lockedNode.Goal != "" {
		t.Fatalf("sealed fields leaked while locked: name=%q goal=%q", lockedNode.Name, lockedNode.Goal)
	}
	assertBoardMetrics(t, &locked, lockedNode)
	if lockedNode.StartedAt != node.StartedAt || lockedNode.EndedAt != node.EndedAt {
		t.Fatalf("timing changed while locked: %d/%d vs %d/%d", lockedNode.StartedAt, lockedNode.EndedAt, node.StartedAt, node.EndedAt)
	}
}

func assertBoardMetrics(t *testing.T, view *TeamView, node *TaskNodeView) {
	t.Helper()
	wantUsage := UsageView{InputTokens: 11, OutputTokens: 4, CachedTokens: 2, CostMinor: 50, Currency: usageCurrency}
	if node.Usage != wantUsage {
		t.Fatalf("task usage = %+v, want %+v", node.Usage, wantUsage)
	}
	if view.TotalUsage != wantUsage {
		t.Fatalf("total usage = %+v, want %+v", view.TotalUsage, wantUsage)
	}
	if len(node.Tools) != 1 || node.Tools[0] != (ToolUsageView{Name: toolLineTestName, Kind: toolKindBuiltin, Calls: 2}) {
		t.Fatalf("tools = %+v, want Bash x2 and no unsafe name", node.Tools)
	}
	// Every named call counts, but only plain names are listed as spans.
	if node.ToolCallCount != 3 || len(node.ToolSpans) != 2 {
		t.Fatalf("tool calls = %d with spans %+v, want 3 calls and two listed spans", node.ToolCallCount, node.ToolSpans)
	}
	for i := range node.ToolSpans {
		span := node.ToolSpans[i]
		if span.Name != toolLineTestName || span.Kind != toolKindBuiltin || span.Status != vendorstore.ToolSucceeded || span.StartedAt <= 0 {
			t.Fatalf("span %d = %+v, want a succeeded Bash span with a start time", i, span)
		}
	}
}

// TestApproveWithEditsAssignsOnlyKnownAccounts runs EditSet.accounts through
// the decision path with the real account registry.
func TestApproveWithEditsAssignsOnlyKnownAccounts(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name    string
		account string
		wantErr bool
	}{
		{"known account of the role's vendor", "default", false},
		{"unknown account", "ghost", true},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			f := newTeamProposalFixture(t, "")
			if _, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, validTeamProposalArgs()); err != nil {
				t.Fatalf("Propose: %v", err)
			}
			edit, err := json.Marshal(teams.EditSet{
				Version:  teams.EditSetVersion,
				Accounts: []teams.AccountEdit{{Role: teamTestRole, Account: tc.account}},
			})
			if err != nil {
				t.Fatal(err)
			}
			ansErr := f.answerCard(t, "decide-accounts", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, string(edit))
			if (ansErr != nil) != tc.wantErr {
				t.Fatalf("approve with account %q: err = %v, wantErr %v", tc.account, ansErr, tc.wantErr)
			}
		})
	}
}

// TestHostWiresTheAccountsServiceIntoTheTeamReadModel guards the wiring order:
// the accounts service exists only after the team services are built, so the
// read model must receive the real one, not nil.
func TestHostWiresTheAccountsServiceIntoTheTeamReadModel(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	if f.hp.rt.accountsService == nil || f.hp.rt.tasksService.board.accounts != f.hp.rt.accountsService {
		t.Fatalf("read model accounts = %p, want the host's accounts service %p", f.hp.rt.tasksService.board.accounts, f.hp.rt.accountsService)
	}
}
