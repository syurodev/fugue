package vendorstore

import (
	"testing"
)

func TestRecoverAndProveClosedStop(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	s, db := testStore(t)

	if err := s.CreateSession(ctx, &Session{
		ID:           "closed-unknown",
		Vendor:       journalTestVendor,
		AccountID:    "default",
		Role:         string(RoleLead),
		State:        StateClosed,
		StopProof:    StopUnknown,
		CloseReason:  "host_stop",
		ResumeHandle: "handle-1",
	}); err != nil {
		t.Fatal(err)
	}
	if err := s.CreateSession(ctx, &Session{
		ID:           "closed-proved",
		Vendor:       journalTestVendor,
		AccountID:    "default",
		Role:         string(RoleLead),
		State:        StateClosed,
		StopProof:    StopProved,
		CloseReason:  "user_request",
		ResumeHandle: "handle-2",
	}); err != nil {
		t.Fatal(err)
	}

	identities, err := s.Recover(ctx)
	if err != nil {
		t.Fatalf("Recover: %v", err)
	}
	if len(identities) != 1 || identities[0].SessionID != "closed-unknown" || !identities[0].ClosedUnproved {
		t.Fatalf("Recover identities = %+v, want single ClosedUnproved closed-unknown", identities)
	}

	if proveErr := s.ProveClosedStop(ctx, "closed-unknown"); proveErr != nil {
		t.Fatalf("ProveClosedStop: %v", proveErr)
	}
	snap, err := s.Snapshot(ctx, "closed-unknown")
	if err != nil {
		t.Fatalf("Snapshot: %v", err)
	}
	if snap.StopProof != StopProved {
		t.Fatalf("stop_proof = %q, want %q", snap.StopProof, StopProved)
	}

	// Trigger must still reject modifying other columns on a closed row alongside stop_proof.
	if _, execErr := db.ExecContext(ctx,
		`UPDATE vendor_sessions SET stop_proof='proved', close_reason='tampered' WHERE session_id='closed-unknown'`,
	); execErr == nil {
		t.Fatal("expected trigger to reject close_reason modification on closed session")
	}
}
