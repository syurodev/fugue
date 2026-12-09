package app

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	subagentLastTool  = "Grep"
	subagentItemID    = "toolu-ag-1"
	receiptCanary     = "receipt-canary-5519"
	frameAgentCall    = `{"type":"assistant","uuid":"66666666-6666-4666-8666-666666666666","message":{"id":"msg-ag-1","model":"m","role":"assistant","content":[{"type":"tool_use","id":"toolu-ag-1","name":"Agent","input":{"description":"scan the repo","subagent_type":"general-purpose","run_in_background":true}}]}}`
	frameAgentStarted = `{"type":"system","subtype":"task_started","task_id":"task-ag-1","tool_use_id":"toolu-ag-1","is_backgrounded":true,"description":"scan the repo","task_type":"local_agent"}`
	frameAgentReceipt = `{"type":"user","uuid":"77777777-7777-4777-8777-777777777777","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu-ag-1","content":[{"type":"text","text":"Async agent launched successfully. agentId: ` + receiptCanary + `"}]}]}}`
	frameAgentWorking = `{"type":"system","subtype":"task_progress","task_id":"task-ag-1","tool_use_id":"toolu-ag-1","last_tool_name":"` + subagentLastTool + `","usage":{"tool_uses":3,"duration_ms":2500}}`
	frameAgentEnded   = `{"type":"system","subtype":"task_notification","task_id":"task-ag-1","tool_use_id":"toolu-ag-1","status":"completed","summary":"found two callers","usage":{"tool_uses":7,"duration_ms":93000}}`
)

func (u *unsolicitedFixture) subagentEntry(t *testing.T) TranscriptDetail {
	t.Helper()
	entry, err := u.f.service.TranscriptItem(t.Context(), testActorSessionID, subagentItemID)
	if err != nil {
		t.Fatalf("read the subagent item: %v", err)
	}
	return entry
}

func (u *unsolicitedFixture) awaitSubagent(t *testing.T, want func(*vendorstore.ItemMetadata) bool) {
	t.Helper()
	awaitActor(t, func() bool {
		entry, err := u.f.service.TranscriptItem(t.Context(), testActorSessionID, subagentItemID)
		return err == nil && want(&entry.Metadata)
	})
}

// A background subagent outlives its turn: its progress and its end revise the
// item of the earlier turn, the session shows it running in between, and a
// fresh read of the transcript returns the final state without the launch
// receipt.
func TestBackgroundSubagentEndingAfterItsTurnUpdatesTheStoredItem(t *testing.T) {
	t.Parallel()
	u := newUnsolicitedFixture(t)
	u.norm.BeginTurn(testFugueTurnID)
	mustSendActorInput(t, u.manager, "start a subagent")
	u.feed(t, frameAgentCall, frameAgentStarted, frameAgentReceipt, `{"type":"result","subtype":"success","is_error":false,"uuid":"r-1","usage":{}}`)
	u.awaitIdle(t)

	u.awaitSubagent(t, func(m *vendorstore.ItemMetadata) bool {
		return m.Status == vendorstore.ToolRunning && m.Background && m.TaskID == "task-ag-1"
	})
	awaitActor(t, func() bool { return u.manager.Activity(testActorSessionID).BackgroundAgents == 1 })

	u.feed(t, frameAgentWorking)
	u.awaitSubagent(t, func(m *vendorstore.ItemMetadata) bool { return m.StepCount == 3 && m.Tool == subagentLastTool })
	u.feed(t, frameAgentEnded)
	u.awaitSubagent(t, func(m *vendorstore.ItemMetadata) bool { return m.Status == vendorstore.ToolSucceeded })
	awaitActor(t, func() bool { return u.manager.Activity(testActorSessionID).BackgroundAgents == 0 })

	final := u.subagentEntry(t)
	if final.TurnID != testFugueTurnID || !final.Metadata.Background || final.Metadata.StepCount != 7 || final.Metadata.DurationMillis != 93000 {
		t.Fatalf("final entry = %+v, want the call's turn, background, 7 steps, 93 s", final.TranscriptEntry)
	}
	if !strings.Contains(string(final.Content), "found two callers") || strings.Contains(string(final.Content), receiptCanary) {
		t.Fatalf("final content = %s, want the summary and not the launch receipt", final.Content)
	}
	mustCloseActorSessions(t, u.manager)
}

func TestAutoDetachBlockedWhileBackgroundAgentsRun(t *testing.T) {
	t.Parallel()
	u := newUnsolicitedFixture(t)
	defer mustCloseActorSessions(t, u.manager)

	actor := &vendorSessionActor{
		manager: u.manager,
		info: vendorstore.Session{
			ID:           testActorSessionID,
			Vendor:       VendorClaude,
			Role:         string(vendorstore.RoleMember),
			ResumeHandle: "223e4567-e89b-12d3-a456-426614174000",
		},
		state:    vendor.State{Kind: vendor.StateReady},
		activity: vendor.Activity{BackgroundAgents: 1},
	}
	if actor.autoDetachEligible(t.Context()) {
		t.Fatal("autoDetachEligible = true while BackgroundAgents=1, want false")
	}
	actor.activity.BackgroundAgents = 0
	if !actor.autoDetachEligible(t.Context()) {
		t.Fatal("autoDetachEligible = false after BackgroundAgents=0, want true")
	}
}
