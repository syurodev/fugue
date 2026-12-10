package app

// The stop proof recorded for a natural vendor exit (FUG-195). Owner:
// application layer tests. Allowed callers: none outside this package.

import (
	"context"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// TestRecordedExitProofUpgradesOnlyTreeConfirmedVendorExits pins the upgrade:
// a natural exit whose Close verified the tree empty records proved so the
// session can resume without a host restart; unverified outcomes, Close errors
// and requested stops keep unknown and fail closed.
func TestRecordedExitProofUpgradesOnlyTreeConfirmedVendorExits(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name     string
		reason   vendor.CloseReason
		proof    process.StopProof
		closeErr error
		want     process.StopProofStatus
	}{
		{name: "tree confirmed on macOS", reason: vendor.CloseVendorExit, proof: process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonGroupEmpty}, want: process.StopProofProved},
		{name: "uncontained linux scope", reason: vendor.CloseVendorExit, proof: process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonScopeUnavailable}, want: process.StopProofProved},
		{name: "unverified scope", reason: vendor.CloseVendorExit, proof: process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonScopeUnverified}, want: process.StopProofProved},
		{name: "already proved stays proved", reason: vendor.CloseVendorExit, proof: process.StopProof{Status: process.StopProofProved, Reason: process.ReasonCgroupEmpty}, want: process.StopProofProved},
		{name: "surviving group stays unknown", reason: vendor.CloseVendorExit, proof: process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonGroupNotEmpty}, want: process.StopProofUnknown},
		{name: "kill failure stays unknown", reason: vendor.CloseVendorExit, proof: process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonKillFailed}, want: process.StopProofUnknown},
		{name: "held pipe stays unknown", reason: vendor.CloseVendorExit, proof: process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonPipeHeldOpen}, want: process.StopProofUnknown},
		{name: "canceled escalation stays unknown", reason: vendor.CloseVendorExit, proof: process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonContextCanceled}, want: process.StopProofUnknown},
		{name: "empty proof is not upgraded", reason: vendor.CloseVendorExit, proof: process.StopProof{}, want: process.StopProofStatus("")},
		{name: "close error stays unknown", reason: vendor.CloseVendorExit, proof: process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonGroupEmpty}, closeErr: errInjectedAppendFailure, want: process.StopProofUnknown},
		{name: "requested host stop with confirmed tree upgrades to proved", reason: vendor.CloseHostStop, proof: process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonGroupEmpty}, want: process.StopProofProved},
		{name: "user close with confirmed tree upgrades to proved", reason: vendor.CloseUserRequest, proof: process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonGroupEmpty}, want: process.StopProofProved},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := recordedExitProof(tc.reason, tc.proof, tc.closeErr)
			if got.Status != tc.want {
				t.Fatalf("recordedExitProof(%s, %+v, %v).Status = %v, want %v", tc.reason, tc.proof, tc.closeErr, got.Status, tc.want)
			}
			if got.Reason != tc.proof.Reason {
				t.Fatalf("recordedExitProof rewrote the reason: got %q, want %q", got.Reason, tc.proof.Reason)
			}
		})
	}
}

// TestVendorExitWithSurvivingGroupRecordsUnknownAndRefusesResume is the
// fail-closed counterpart of the FUG-195 fix: a natural exit whose stop could
// not verify the tree empty (surviving process group) records unknown, and the
// resume gate refuses the session instead of offering Resume.
func TestVendorExitWithSurvivingGroupRecordsUnknownAndRefusesResume(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	f := newEmptySessionsFixture(t)
	sessID := "exit-unproved"
	sess := newEdgeSession(sessID, process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonGroupNotEmpty}, nil, nil)
	ad := &edgeAdapter{sessions: map[string]*edgeSession{sessID: sess}}
	m := mustNewVendorSessions(t, ctx, &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapter: ad,
		Vault: f.vault, Clock: f.clock, IDs: ids.NewSequence("exit-unproved-"),
	})
	startPDSession(t, m, sessID, VendorClaude, vendorstore.RoleMember, "", "", pdResumeHandle)

	close(sess.observations)

	snap := spinExitSnapshot(ctx, t, f, sessID, vendorstore.StopUnknown)
	if snap.CloseReason != string(vendor.CloseVendorExit) {
		t.Fatalf("close reason = %q, want vendor_exit", snap.CloseReason)
	}
	if code := m.ResumeBlock(ctx, &snap); code != resumeBlockStopUnproved {
		t.Fatalf("resume block = %q, want %q", code, resumeBlockStopUnproved)
	}
	if resErr := m.Resume(ctx, sessID, &vendor.StartSpec{SessionID: sessID}); errcode.CodeOf(resErr) != errcode.VendorSessionState {
		t.Fatalf("Resume error = %v, want vendor.session_state", resErr)
	}
	mustCloseActorSessions(t, m)
}

// TestVendorExitWithConfirmedTreeRecordsProvedAndResumes drives the FUG-195
// upgrade through a natural exit whose Close verified the tree empty, as the
// real Stop reports on a reaped process outside a cgroup: the exit records
// proved and the resume gate offers Resume without a host restart.
func TestVendorExitWithConfirmedTreeRecordsProvedAndResumes(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	f := newEmptySessionsFixture(t)
	sessID := "exit-proved"
	// group_empty is the proof the real Stop records on macOS and uncontained
	// Linux when the leader was reaped and the group and tracker are empty.
	sess := newEdgeSession(sessID, process.StopProof{Status: process.StopProofUnknown, Reason: process.ReasonGroupEmpty}, nil, nil)
	ad := &edgeAdapter{sessions: map[string]*edgeSession{sessID: sess}}
	m := mustNewVendorSessions(t, ctx, &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapter: ad,
		Vault: f.vault, Clock: f.clock, IDs: ids.NewSequence("exit-proved-"),
	})
	startPDSession(t, m, sessID, VendorClaude, vendorstore.RoleMember, "", "", pdResumeHandle)

	close(sess.observations)

	snap := spinExitSnapshot(ctx, t, f, sessID, vendorstore.StopProved)
	if snap.CloseReason != string(vendor.CloseVendorExit) {
		t.Fatalf("close reason = %q, want vendor_exit", snap.CloseReason)
	}
	if code := m.ResumeBlock(ctx, &snap); code != "" {
		t.Fatalf("resume block = %q, want none", code)
	}
	mustCloseActorSessions(t, m)
}

func TestReapLeftoverVendorProcessesProvesClosedUnproved(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	f := newEmptySessionsFixture(t)
	sessID := "closed-unknown-startup"
	if err := f.store.CreateSession(ctx, &vendorstore.Session{
		ID:                sessID,
		Vendor:            VendorClaude,
		AccountID:         vendorDefaultAccount,
		Role:              string(vendorstore.RoleLead),
		State:             vendorstore.StateClosed,
		StopProof:         vendorstore.StopUnknown,
		CloseReason:       string(vendor.CloseHostStop),
		ResumeHandle:      pdResumeHandle,
		ProcessPID:        999999,
		ProcessStartToken: "1796877318.451407",
	}); err != nil {
		t.Fatal(err)
	}
	identities, err := f.store.Recover(ctx)
	if err != nil {
		t.Fatalf("Recover: %v", err)
	}
	reapLeftoverVendorProcesses(ctx, f.store, identities, &HostDeps{Clock: f.clock})

	snap, err := f.store.Snapshot(ctx, sessID)
	if err != nil {
		t.Fatalf("Snapshot: %v", err)
	}
	if snap.StopProof != vendorstore.StopProved {
		t.Fatalf("stop_proof = %q, want %q", snap.StopProof, vendorstore.StopProved)
	}
	m := mustNewVendorSessions(t, ctx, &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapter: &edgeAdapter{},
		Vault: f.vault, Clock: f.clock, IDs: ids.NewSequence("reconcile-"),
	})
	if code := m.ResumeBlock(ctx, &snap); code != "" {
		t.Fatalf("resume block = %q, want none", code)
	}
	mustCloseActorSessions(t, m)
}

func spinExitSnapshot(ctx context.Context, t *testing.T, f *transcriptFixture, sessID, wantProof string) vendorstore.Session {
	t.Helper()
	var snap vendorstore.Session
	testutil.Spin(t, "session closed with stop proof "+wantProof, func() bool {
		s, err := f.store.Snapshot(ctx, sessID)
		if err != nil {
			return false
		}
		snap = s
		return s.State == vendorstore.StateClosed && s.StopProof == wantProof
	})
	return snap
}
