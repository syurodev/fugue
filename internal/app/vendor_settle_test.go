package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	nestedCallID      = "toolu-nest-1"
	frameAgentToolUse = `{"type":"assistant","parent_tool_use_id":"toolu-ag-1","uuid":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","message":{"id":"msg-nest-tool","model":"m","role":"assistant","content":[{"type":"tool_use","id":"toolu-nest-1","name":"Grep","input":{"pattern":"x"}}]}}`
	agentTaskID       = "task-ag-1"
	frameAgentBadEdit = `{"type":"system","subtype":"task_progress","task_id":"task-ag-1","tool_use_id":"toolu-ag-1","usage":{"tool_uses":9,"duration_ms":99000}}`
)

func assertUnknown(t *testing.T, store *vendorstore.Store, session, item string) {
	t.Helper()
	stored, err := store.StoredItemMeta(t.Context(), session, item)
	if err != nil {
		t.Fatalf("read %s: %v", item, err)
	}
	if stored.Metadata.Status != vendorstore.ToolUnknown {
		t.Fatalf("%s status = %q, want unknown", item, stored.Metadata.Status)
	}
}

// runningSubagent starts a background subagent with one unanswered nested tool
// call, ends the lead's turn and waits until both are stored as not ended.
func runningSubagent(t *testing.T) *unsolicitedFixture {
	t.Helper()
	u := newUnsolicitedFixture(t)
	startSubagent(t, u)
	return u
}

func startSubagent(t *testing.T, u *unsolicitedFixture) {
	t.Helper()
	u.norm.BeginTurn(testFugueTurnID)
	mustSendActorInput(t, u.manager, "start a subagent")
	u.feed(t, frameAgentCall, frameAgentStarted, frameAgentReceipt, frameAgentToolUse, frameResumeResult)
	u.awaitIdle(t)
	awaitActor(t, func() bool {
		sub, subErr := u.f.store.StoredItemMeta(t.Context(), testActorSessionID, subagentItemID)
		call, callErr := u.f.store.StoredItemMeta(t.Context(), testActorSessionID, nestedCallID)
		return subErr == nil && callErr == nil && sub.Metadata.Status == vendorstore.ToolRunning &&
			call.Metadata.Status == vendorstore.ToolPending
	})
}

// assertLostRunsSettled checks the session stopped and nothing of the run
// still reads as running.
func assertLostRunsSettled(t *testing.T, u *unsolicitedFixture, state string) {
	t.Helper()
	awaitActor(t, func() bool { return u.manager.actor(testActorSessionID) == nil })
	snap, err := u.f.store.Snapshot(t.Context(), testActorSessionID)
	if err != nil {
		t.Fatal(err)
	}
	if snap.State != state {
		t.Fatalf("session state = %q, want %q", snap.State, state)
	}
	assertUnknown(t, u.f.store, testActorSessionID, subagentItemID)
	assertUnknown(t, u.f.store, testActorSessionID, nestedCallID)
}

// FUG-593: every way the vendor process goes settles what it left running.
func TestSubagentIsSettledWhenItsProcessGoes(t *testing.T) {
	t.Parallel()
	stops := []struct {
		name  string
		stop  func(t *testing.T, u *unsolicitedFixture)
		state string
	}{
		{"close", func(t *testing.T, u *unsolicitedFixture) {
			t.Helper()
			if err := u.manager.Close(t.Context(), testActorSessionID, vendor.CloseUserRequest); err != nil {
				t.Fatal(err)
			}
		}, vendorstore.StateClosed},
		{"detach", func(t *testing.T, u *unsolicitedFixture) {
			t.Helper()
			if err := u.manager.Detach(t.Context(), testActorSessionID); err != nil {
				t.Fatal(err)
			}
		}, vendorstore.StateDetached},
		{"host shutdown", func(t *testing.T, u *unsolicitedFixture) {
			t.Helper()
			mustCloseActorSessions(t, u.manager)
		}, vendorstore.StateClosed},
		{"process exit", func(_ *testing.T, u *unsolicitedFixture) {
			close(u.session.observations)
		}, vendorstore.StateClosed},
		{"actor failure", func(t *testing.T, u *unsolicitedFixture) {
			t.Helper()
			// A revision the store does not expect fails the actor.
			obs, err := u.norm.Normalize([]byte(frameAgentBadEdit))
			if err != nil || len(obs.Updates) != 1 {
				t.Fatalf("progress = %+v, %v", obs.Updates, err)
			}
			obs.Updates[0].After.Revision += 5
			u.session.observations <- obs
		}, vendorstore.StateClosed},
	}
	for _, tc := range stops {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			u := runningSubagent(t)
			tc.stop(t, u)
			assertLostRunsSettled(t, u, tc.state)
		})
	}
}

// FUG-593: a locked vault does not hold the settle back, and the settle reads
// and writes no content: what was stored is still there after the unlock.
func TestSubagentIsSettledWhileTheVaultIsLocked(t *testing.T) {
	t.Parallel()
	u := runningSubagent(t)
	before, err := u.f.store.StoredItemMeta(t.Context(), testActorSessionID, subagentItemID)
	if err != nil {
		t.Fatal(err)
	}
	u.f.vault.Lock()
	if err = u.manager.Close(t.Context(), testActorSessionID, vendor.CloseUserRequest); err != nil {
		t.Fatal(err)
	}
	assertLostRunsSettled(t, u, vendorstore.StateClosed)
	after, err := u.f.store.StoredItemMeta(t.Context(), testActorSessionID, subagentItemID)
	if err != nil {
		t.Fatal(err)
	}
	if after.PayloadID != before.PayloadID || after.RawPayloadID != before.RawPayloadID {
		t.Fatalf("payloads changed: %+v then %+v", before, after)
	}
	cheapvault.Unlock(t, u.f.vault)
	entry := u.subagentEntry(t)
	if len(entry.Content) == 0 || entry.Metadata.TaskID != agentTaskID {
		t.Fatalf("entry after unlock = %+v, want its content and task id", entry)
	}
}

// seedStuckRun stores what a build without the settle left behind: a subagent
// and a nested call still running in a session no process serves.
func seedStuckRun(t *testing.T, f *resumeFixture, state string) {
	t.Helper()
	seedDetachedSubagent(t, f)
	call := transcript.Item{
		ID: nestedCallID, SessionID: resumeClosedID, TurnID: testTurn, Kind: transcript.ToolCall,
		Metadata: transcript.ToolCallMetadata{ToolName: "Grep", Status: vendorstore.ToolRunning, TaskID: resumeRunItem},
		Content:  transcript.ToolCallContent{Title: "Grep"},
	}
	if err := f.service.RecordItem(t.Context(), resumeClosedID, 4, &call, nil); err != nil {
		t.Fatal(err)
	}
	if state != vendorstore.StateClosed {
		return
	}
	if _, err := f.store.Append(t.Context(), resumeClosedID, 5, &vendorstore.Event{
		Type: vendorstore.VendorSessionClosed, State: state, StopProof: vendorstore.StopProved,
	}); err != nil {
		t.Fatal(err)
	}
}

// FUG-593: a resume repairs a stuck row before the new process is heard, hands
// the adapter the settled item, and a SendMessage still reopens it.
func TestResumeSettlesAStuckSubagentThatCanStillBeReopened(t *testing.T) {
	t.Parallel()
	for _, state := range []string{vendorstore.StateDetached, vendorstore.StateClosed} {
		t.Run(state, func(t *testing.T) {
			t.Parallel()
			session := newActorTestSession()
			f := newResumeFixture(t, withTestAdapter(session))
			seedStuckRun(t, f, state)
			if err := f.resume(t.Context()); err != nil {
				t.Fatalf("Resume: %v", err)
			}
			defer mustCloseActorSessions(t, f.manager)
			assertUnknown(t, f.store, resumeClosedID, resumeRunItem)
			assertUnknown(t, f.store, resumeClosedID, nestedCallID)

			spec := <-f.started
			norm := claude.NewNormalizer(resumeClosedID)
			norm.SeedSubagents(spec.Subagents)
			norm.BeginTurn(resumeSecondTurn)
			session.turnID = resumeSecondTurn
			if err := f.manager.Send(t.Context(), resumeClosedID, vendor.Input{Text: "resume it", Origin: vendor.OriginUser}); err != nil {
				t.Fatal(err)
			}
			feedActor(t, norm, session, frameResumeCall, frameResumeStarted, frameResumeResult)
			awaitActor(t, func() bool {
				sub, err := f.store.StoredItemMeta(t.Context(), resumeClosedID, resumeRunItem)
				return err == nil && sub.Metadata.Status == vendorstore.ToolRunning && sub.Metadata.TaskID == agentTaskID
			})
			feedActor(t, norm, session, frameResumeDone)
			awaitActor(t, func() bool {
				sub, err := f.store.StoredItemMeta(t.Context(), resumeClosedID, resumeRunItem)
				return err == nil && sub.Metadata.Status == vendorstore.ToolSucceeded
			})
		})
	}
}

// FUG-593: closing a detached session that was left stuck settles it too.
func TestClosingADetachedSessionSettlesItsStuckSubagent(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	seedStuckRun(t, f, vendorstore.StateDetached)
	if err := f.manager.CloseByUser(t.Context(), resumeClosedID, vendor.CloseUserRequest); err != nil {
		t.Fatal(err)
	}
	assertUnknown(t, f.store, resumeClosedID, resumeRunItem)
	assertUnknown(t, f.store, resumeClosedID, nestedCallID)
	snap, err := f.store.Snapshot(t.Context(), resumeClosedID)
	if err != nil {
		t.Fatal(err)
	}
	if snap.State != vendorstore.StateClosed {
		t.Fatalf("state = %q, want closed", snap.State)
	}
}
