package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	frameAgentUse   = `{"type":"assistant","uuid":"a1111111-1111-4111-8111-111111111111","message":{"id":"msg-agent","model":"m","role":"assistant","content":[{"type":"tool_use","id":"toolu-agent-1","name":"Agent","input":{"subagent_type":"Explore","description":"look","run_in_background":true}}]}}`
	frameNestedAsst = `{"type":"assistant","parent_tool_use_id":"toolu-agent-1","uuid":"b2222222-2222-4222-8222-222222222222","message":{"id":"msg-nested","model":"m","role":"assistant","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"reading"},{"type":"tool_use","id":"toolu-edit-1","name":"Edit","input":{"file_path":"a.go","old_string":"a","new_string":"b"}}]}}`
	frameNestedEdit = `{"type":"user","parent_tool_use_id":"toolu-agent-1","uuid":"c3333333-3333-4333-8333-333333333333","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu-edit-1","content":"ok"}]}}`
	frameResultOK   = `{"type":"result","subtype":"success","is_error":false,"uuid":"r-9","usage":{}}`
)

// assertNestedItems waits for the four child items a nested assistant frame
// and an Edit result produce, each tagged with the owning subagent.
func (u *unsolicitedFixture) assertNestedItems(t *testing.T) {
	t.Helper()
	want := []string{vendorstore.KindReasoning, vendorstore.KindAssistantMessage, vendorstore.KindToolCall, vendorstore.KindFileChange}
	awaitActor(t, func() bool {
		items, err := u.f.store.Transcript(t.Context(), testActorSessionID, 0, 100)
		if err != nil {
			return false
		}
		tagged := map[string]bool{}
		for i := range items {
			if items[i].Metadata.TaskID == "toolu-agent-1" {
				tagged[items[i].Kind] = true
			}
		}
		for _, kind := range want {
			if !tagged[kind] {
				return false
			}
		}
		return true
	})
	if u.manager.actor(testActorSessionID) == nil {
		t.Fatal("actor stopped on a nested subagent frame")
	}
}

// A nested subagent frame stores its child items tagged with the owning
// subagent id and leaves the session running.
func TestNestedSubagentFramesPersistChildItemsInFugueTurn(t *testing.T) {
	t.Parallel()
	u := newUnsolicitedFixture(t)
	u.norm.BeginTurn(testFugueTurnID)
	mustSendActorInput(t, u.manager, "go")
	u.feed(t, frameAgentUse, frameNestedAsst, frameNestedEdit)
	u.assertNestedItems(t)
	mustCloseActorSessions(t, u.manager)
}

// A background subagent outlives the vendor turn that spawned it. Its late
// nested frame is stored under the closed turn and must not reopen it.
func TestNestedSubagentFrameAfterVendorTurnEndedDoesNotRestartTurn(t *testing.T) {
	t.Parallel()
	u := newUnsolicitedFixture(t)
	u.completeFugueTurn(t)
	u.feed(t, frameBgSystem, frameAgentUse, frameResultOK)
	// The session is already ready with no open turn after the fugue turn, so
	// awaitIdle alone can return before the actor sees these frames: wait for
	// the vendor turn to have started, then for it to have ended.
	awaitActor(t, func() bool { return u.vendorTurnStarts(t) == 1 })
	u.awaitIdle(t)
	started := u.vendorTurnStarts(t)
	if started != 1 {
		t.Fatalf("vendor turn starts before the late frame = %d, want 1", started)
	}
	u.feed(t, frameNestedAsst, frameNestedEdit)
	u.assertNestedItems(t)
	if got := u.vendorTurnStarts(t); got != started {
		t.Fatalf("vendor turn starts = %d, want %d: a closed turn was restarted", got, started)
	}
	mustCloseActorSessions(t, u.manager)
}

func (u *unsolicitedFixture) vendorTurnStarts(t *testing.T) int {
	t.Helper()
	events, err := u.f.store.EventsSince(t.Context(), testActorSessionID, 0, 500)
	if err != nil {
		t.Fatal(err)
	}
	n := 0
	for i := range events {
		if events[i].Type == vendorstore.VendorTurnStarted && events[i].TurnOrigin == vendorstore.TurnOriginVendor {
			n++
		}
	}
	return n
}
