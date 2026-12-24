package app

import (
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// A unit no host made: the reap refuses it on every platform.
const unreapableUnit = "unreapable.scope"

// Crash recovery leaves a detached session with no stop proof, so the failed
// reap of its process has to reach the resume block through the host.
func TestHostStartHoldsBackASessionItCouldNotReap(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	dir := t.TempDir()
	clk := clock.NewFake(time.Date(2026, 12, 24, 12, 0, 0, 0, time.UTC))
	seedCheapVaultDataDir(t, dir)
	first, err := StartHost(ctx, testHostDeps(t, dir, clk, newScriptedTransport()))
	if err != nil {
		t.Fatalf("StartHost 1: %v", err)
	}
	unlockCheapVault(t, first)
	for id, unit := range map[string]string{"sess-held": unreapableUnit, "sess-free": ""} {
		if err = first.vendorStore.CreateSession(ctx, &vendorstore.Session{
			ID: id, Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole,
			State: vendorstore.StateReady, ResumeHandle: testResumeHandleUUID,
			ProcessPID: 999999, ProcessStartToken: "boot-earlier:500", ProcessScopeUnit: unit,
		}); err != nil {
			t.Fatal(err)
		}
	}
	if err = first.Close(); err != nil {
		t.Fatalf("Close 1: %v", err)
	}
	second, err := StartHost(ctx, testHostDeps(t, dir, clk, newScriptedTransport()))
	if err != nil {
		t.Fatalf("StartHost 2: %v", err)
	}
	t.Cleanup(func() {
		if closeErr := second.Close(); closeErr != nil {
			t.Errorf("Close 2: %v", closeErr)
		}
	})
	for id, want := range map[string]string{"sess-held": resumeBlockStopUnproved, "sess-free": ""} {
		info, snapErr := second.vendorStore.Snapshot(ctx, id)
		if snapErr != nil || info.State != vendorstore.StateDetached {
			t.Fatalf("%s = %+v, %v; want detached", id, info, snapErr)
		}
		if code := second.rt.vendors.sessions.ResumeBlock(ctx, &info); code != want {
			t.Errorf("%s resume block = %q, want %q", id, code, want)
		}
	}
}

// A task whose last process may still run gets neither a resume nor a second
// agent in its worktree.
func TestTaskRecoveryRefusesAnUnprovedProcess(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	f := newActiveTeamFixture(t, nil)
	setup := setupRecoveryDecisionsFixture(t, f)
	f.rt.vendors.sessions.holdUnreaped([]string{setup.sDetached})
	_, err := f.rt.teamTasks.Recover(ctx, f.leadBinding.SessionID, setup.tDetached, recoveryDecisionResume, "continue")
	if errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("resume of a held session = %v, want FailedPrecondition", err)
	}
	rec, tasks, err := f.hp.vendorStore.TeamSnapshot(ctx, f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	for i := range tasks {
		if tasks[i].TaskID == setup.tDetached && (tasks[i].State != vendorstore.TaskStateUnknown || tasks[i].SessionID != setup.sDetached) {
			t.Fatalf("task = %+v, want still unknown on its old session", tasks[i])
		}
	}
	// A held detached session passes for a resumable one, so answering would
	// set the task running on a session that cannot resume.
	held := vendorstore.TaskRecord{TaskID: setup.tDetached, SessionID: setup.sDetached}
	if _, _, prepErr := f.rt.teamTasks.ensureAnswerTaskSession(ctx, &rec, &held, tasks); errcode.CodeOf(prepErr) != errcode.FailedPrecondition {
		t.Fatalf("answer for a held session = %v, want refused", prepErr)
	}
	// The answer path would respawn over a closed session with an unknown stop.
	const closed = "sess-closed-unproved"
	if err = f.hp.vendorStore.CreateSession(ctx, &vendorstore.Session{
		ID: closed, Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole,
		State: vendorstore.StateClosed, StopProof: vendorstore.StopUnknown,
	}); err != nil {
		t.Fatal(err)
	}
	task := vendorstore.TaskRecord{TaskID: setup.tDetached, SessionID: closed}
	if _, spawned, prepErr := f.rt.teamTasks.ensureAnswerTaskSession(ctx, &rec, &task, tasks); spawned || errcode.CodeOf(prepErr) != errcode.FailedPrecondition {
		t.Fatalf("answer respawn = %v, %v; want refused", spawned, prepErr)
	}
}

func (f *fakeTaskSessions) StopUnproved(info *vendorstore.Session) bool {
	return info.StopProof == vendorstore.StopUnknown
}
