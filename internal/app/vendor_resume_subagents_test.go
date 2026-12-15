package app

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// FUG-333: the spec of a resume carries the subagents the session stored, so
// the adapter can reopen one the lead resumes with SendMessage after a restart.
func TestResumeSpecCarriesTheStoredSubagents(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	f.seed(t, vendorstore.StateDetached, "", "", testResumeHandleUUID)
	if err := f.service.RegisterSession(resumeClosedID); err != nil {
		t.Fatal(err)
	}
	if _, err := f.store.Append(t.Context(), resumeClosedID, 1, &vendorstore.Event{
		Type: vendorstore.VendorTurnStarted, TurnID: testTurn, State: vendorstore.StateRunning,
	}); err != nil {
		t.Fatal(err)
	}
	item := subagentTestItem("sub-1", "task-1")
	item.SessionID = resumeClosedID
	if err := f.service.RecordItem(t.Context(), resumeClosedID, 2, &item, nil); err != nil {
		t.Fatal(err)
	}

	if _, err := f.store.Append(t.Context(), resumeClosedID, 3, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: vendorstore.StateDetached,
	}); err != nil {
		t.Fatal(err)
	}

	if err := f.resume(t.Context()); err != nil {
		t.Fatalf("Resume: %v", err)
	}
	spec := <-f.started
	if len(spec.Subagents) != 1 || spec.Subagents[0].ID != "sub-1" || spec.Subagents[0].Kind != transcript.Subagent {
		t.Fatalf("spec subagents = %+v, want the stored subagent", spec.Subagents)
	}
	mustCloseActorSessions(t, f.manager)
}

const (
	resumeSecondTurn   = "fugue-turn-2"
	frameResumeCall    = `{"type":"assistant","uuid":"88888888-8888-4888-8888-888888888888","message":{"id":"msg-sm-1","model":"m","role":"assistant","content":[{"type":"tool_use","id":"toolu-sm-1","name":"SendMessage","input":{}}]}}`
	frameResumeStarted = `{"type":"system","subtype":"task_started","task_id":"task-ag-1","tool_use_id":"toolu-sm-1","is_backgrounded":true}`
	frameResumeNested  = `{"type":"assistant","parent_tool_use_id":"toolu-ag-1","uuid":"99999999-9999-4999-8999-999999999999","message":{"id":"msg-nest-1","model":"m","role":"assistant","content":[{"type":"text","text":"nested work"}]}}`
	frameResumeResult  = `{"type":"result","subtype":"success","is_error":false,"uuid":"r-x","usage":{}}`
)

// feedActor hands each wire frame, normalized by norm, to the fake process.
func feedActor(t *testing.T, norm *claude.Normalizer, session *actorTestSession, frames ...string) {
	t.Helper()
	for _, frame := range frames {
		obs, err := norm.Normalize([]byte(frame))
		if err != nil {
			t.Fatal(err)
		}
		session.observations <- obs
	}
}

// FUG-333: the first run of the subagent was a vendor-origin turn (a background
// wake-up). After a restart the resumed run writes its children under that
// turn, whose row already exists: the new actor must not start it again, which
// the store refuses and which used to kill the session.
func TestResumedSubagentChildUnderAVendorTurnOfAnEarlierRun(t *testing.T) {
	t.Parallel()
	first, second := newActorTestSession(), newActorTestSession()
	f := newResumeFixture(t, func(started chan *vendor.StartSpec) vendor.Adapter {
		return &sequenceAdapter{sessions: []*actorTestSession{first, second}, started: started}
	})
	mustStartActorSession(t, f.manager)
	<-f.started
	first.observations <- claude.Observation{Init: &claude.Init{SessionID: testResumeHandleUUID}}
	norm := claude.NewNormalizer(testActorSessionID)
	norm.BeginTurn(testFugueTurnID)
	mustSendActorInput(t, f.manager, "first")
	feedActor(t, norm, first, frameResumeResult)
	// The lead wakes by itself and launches the subagent in a vendor turn.
	feedActor(t, norm, first, frameAgentCall, frameAgentStarted, frameAgentReceipt, frameAgentEnded, frameResumeResult)
	awaitActor(t, func() bool {
		item, err := f.store.StoredItemMeta(t.Context(), testActorSessionID, subagentItemID)
		return err == nil && item.Metadata.Status == vendorstore.ToolSucceeded && strings.HasPrefix(item.TurnID, "vendor-")
	})
	close(first.observations)
	awaitActor(t, func() bool {
		snap, err := f.store.Snapshot(t.Context(), testActorSessionID)
		return err == nil && snap.State == vendorstore.StateClosed && f.manager.actor(testActorSessionID) == nil
	})

	if err := f.manager.Resume(t.Context(), testActorSessionID, &vendor.StartSpec{SessionID: testActorSessionID}); err != nil {
		t.Fatalf("Resume: %v", err)
	}
	spec := <-f.started
	norm = claude.NewNormalizer(testActorSessionID)
	norm.SeedSubagents(spec.Subagents)
	norm.BeginTurn(resumeSecondTurn)
	second.turnID = resumeSecondTurn
	mustSendActorInput(t, f.manager, "resume it")
	feedActor(t, norm, second, frameResumeCall, frameResumeStarted, frameResumeResult, frameResumeNested)

	awaitActor(t, func() bool {
		items, err := f.store.Transcript(t.Context(), testActorSessionID, 0, 100)
		for i := range items {
			if err == nil && items[i].Kind == vendorstore.KindAssistantMessage && strings.HasPrefix(items[i].TurnID, "vendor-") {
				return true
			}
		}
		return false
	})
	if f.manager.actor(testActorSessionID) == nil {
		t.Fatal("the session actor stopped on the resumed subagent's first child")
	}
	mustCloseActorSessions(t, f.manager)
}
