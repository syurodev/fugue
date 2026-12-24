package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// A session of an earlier boot, in a scope systemd has long removed: the state
// that stayed blocked over every restart. The boot id is the proof here, so the
// test does not depend on the machine having a user manager.
func TestStartupRecoveryUnblocksStuckSessions(t *testing.T) {
	t.Parallel()
	t.Run("closed with an unknown stop", func(t *testing.T) {
		t.Parallel()
		f := recoverStuckSession(t, vendorstore.StateClosed, vendorstore.StopUnknown)
		requireProvedAndResumable(t, f)
	})
	t.Run("left behind by a crash", func(t *testing.T) {
		t.Parallel()
		f := recoverStuckSession(t, vendorstore.StateDetached, "")
		// Closing it reaps again, and recorded an unknown stop before.
		if err := f.manager.CloseByUser(t.Context(), resumeClosedID, vendor.CloseUserRequest); err != nil {
			t.Fatalf("CloseByUser: %v", err)
		}
		requireProvedAndResumable(t, f)
	})
}

// recoverStuckSession stores a session of an earlier boot and runs startup
// recovery over it.
func recoverStuckSession(t *testing.T, state, proof string) *resumeFixture {
	t.Helper()
	ctx := t.Context()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	if err := f.store.CreateSession(ctx, &vendorstore.Session{
		ID: resumeClosedID, Vendor: testVendorName, AccountID: testAccountID, Role: testActorRole,
		State: state, StopProof: proof, ResumeHandle: testResumeHandleUUID,
		ProcessPID: 999999, ProcessStartToken: "boot-earlier:500",
		ProcessScopeUnit: "fugue-vendor-" + resumeClosedID + ".scope",
	}); err != nil {
		t.Fatal(err)
	}
	identities, err := f.store.Recover(ctx)
	if err != nil {
		t.Fatalf("Recover: %v", err)
	}
	reapLeftoverVendorProcesses(ctx, f.store, identities, &HostDeps{Clock: f.clock})
	return f
}

func requireProvedAndResumable(t *testing.T, f *resumeFixture) {
	t.Helper()
	snap, err := f.store.Snapshot(t.Context(), resumeClosedID)
	if err != nil || snap.StopProof != vendorstore.StopProved {
		t.Fatalf("session = %+v, %v; want a proved stop", snap, err)
	}
	if err = f.resume(t.Context()); err != nil {
		t.Fatalf("Resume: %v", err)
	}
	<-f.started
	mustCloseActorSessions(t, f.manager)
}
