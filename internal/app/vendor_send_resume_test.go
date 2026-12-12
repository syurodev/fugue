package app

import (
	"os"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

func (f *vendorServiceFixture) turnCount(t *testing.T, id string) int {
	t.Helper()
	turns, err := f.hp.vendorStore.SessionTurns(t.Context(), id)
	if err != nil {
		t.Fatal(err)
	}
	return len(turns)
}

// Send on a quiet stop resumes the vendor's conversation and sends the prompt
// once; the same command_id again does neither (FUG-214).
func TestSendOnHostStoppedSessionResumesAndSendsOnce(t *testing.T) {
	t.Parallel()
	f := newClosedServiceFixture(t)
	f.seedClosed(t, "send-resume", string(vendor.CloseHostStop), vendorstore.StopProved, seedResumeHandle)
	in := VendorInput{CommandID: "send-1", SessionID: "send-resume", Text: "carry on"}
	if err := f.svc.Send(t.Context(), testAppPrincipal, in); err != nil {
		t.Fatalf("Send on a stopped session: %v", err)
	}
	got := f.listed(t, "send-resume")
	if got.State == vendorstore.StateClosed || got.CloseReason != "" {
		t.Fatalf("session after Send = %q/%q, want it resumed", got.State, got.CloseReason)
	}
	if n := f.turnCount(t, "send-resume"); n != 1 {
		t.Fatalf("turns after Send = %d, want 1", n)
	}
	first, err := f.hp.vendorStore.Snapshot(t.Context(), "send-resume")
	if err != nil {
		t.Fatal(err)
	}
	if err = f.svc.Send(t.Context(), testAppPrincipal, in); err != nil {
		t.Fatalf("repeated Send: %v", err)
	}
	again, err := f.hp.vendorStore.Snapshot(t.Context(), "send-resume")
	if err != nil || again.ProcessPID != first.ProcessPID {
		t.Fatalf("repeated command_id spawned again: pid %d then %d, %v", first.ProcessPID, again.ProcessPID, err)
	}
	if n := f.turnCount(t, "send-resume"); n != 1 {
		t.Fatalf("turns after the repeated Send = %d, want 1", n)
	}
}

// A refused resume refuses the Send with a typed code, sends nothing and
// leaves the session stopped. Steer never resumes.
func TestSendOnStoppedSessionRefusalsSendNothing(t *testing.T) {
	t.Parallel()
	f := newClosedServiceFixture(t)
	f.seedClosed(t, "refuse-unproved", string(vendor.CloseHostStop), vendorstore.StopUnknown, seedResumeHandle)
	f.seedClosed(t, "refuse-no-id", string(vendor.CloseUserRequest), vendorstore.StopProved, "")
	f.seedClosed(t, "refuse-cwd", string(vendor.CloseUserRequest), vendorstore.StopProved, seedResumeHandle)
	f.seedClosed(t, "steer-stopped", string(vendor.CloseHostStop), vendorstore.StopProved, seedResumeHandle)
	ws, err := f.svc.workspaces.GetWorkspace(t.Context(), f.ws)
	if err != nil || len(ws.Roots) != 1 {
		t.Fatalf("GetWorkspace = %+v, %v", ws, err)
	}
	if err = os.RemoveAll(ws.Roots[0].Path); err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"refuse-unproved", "refuse-no-id", "refuse-cwd"} {
		err = f.svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: "s-" + id, SessionID: id, Text: "hi"})
		if err == nil {
			t.Fatalf("%s: Send succeeded on a session that cannot resume", id)
		}
		requireCode(t, err, errcode.VendorSessionState)
		if got := f.listed(t, id); got.State != vendorstore.StateClosed {
			t.Errorf("%s: a refused Send left state %q", id, got.State)
		}
		if n := f.turnCount(t, id); n != 0 {
			t.Errorf("%s: a refused Send recorded %d turns", id, n)
		}
	}
	err = f.svc.Steer(t.Context(), testAppPrincipal, VendorInput{CommandID: "steer-1", SessionID: "steer-stopped", Text: "hi"})
	requireCode(t, err, errcode.VendorSessionState)
	if got := f.listed(t, "steer-stopped"); got.State != vendorstore.StateClosed {
		t.Errorf("Steer resumed the session: state %q", got.State)
	}
}

// The list says a stopped session left its newest turn unknown, so the client
// can warn; a quiet stop does not.
func TestListReportsAStoppedSessionWhoseLastTurnIsUnknown(t *testing.T) {
	t.Parallel()
	f := newClosedServiceFixture(t)
	f.seedClosed(t, "quiet-stop", string(vendor.CloseHostStop), vendorstore.StopProved, seedResumeHandle)
	// A host restart while a turn runs detaches the session and settles the open turn unknown.
	st := f.hp.vendorStore
	if err := st.CreateSession(t.Context(), &vendorstore.Session{
		ID: "stopped-mid-turn", Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole,
		State: vendorstore.StateStarting, ResumeHandle: seedResumeHandle, WorkspaceID: f.ws, WorkspaceRoot: testRootName,
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.Append(t.Context(), "stopped-mid-turn", 1, &vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: "stopped-turn-1", TurnOrigin: vendorstore.TurnOriginFugue}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.Recover(t.Context()); err != nil {
		t.Fatal(err)
	}
	if f.listed(t, "quiet-stop").LastTurnUnknown {
		t.Error("a stop with no turn reports an unknown turn")
	}
	if !f.listed(t, "stopped-mid-turn").LastTurnUnknown {
		t.Error("a stop that left a turn unknown does not say so")
	}
}
