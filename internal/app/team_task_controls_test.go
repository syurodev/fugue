package app

// FUG-28 evidence: the Host API StopTask/RestartTask controls — every valid
// transition, every invalid-state refusal, command dedup and the CAS on the
// team revision.

import (
	"errors"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// taskControlsSetup names the seeded tasks the controls tests drive.
type taskControlsSetup struct {
	run, start, ask                        string
	stopped, failed, done, unknown, cancel string
	runSession                             string
}

const (
	testControlsStopCmd = "ctl-stop-1"
	testStopDedupCmd    = "ctl-dedup"
	testRestartDedupCmd = "ctl-re-dedup"
	testChecksPassed    = "passed"
	testUnknown         = "unknown"
	testFailureVendor   = "vendor_error"
	testFailureFlaky    = "flaky_vendor"
)

// states the refusal tables reuse; goconst keeps them named.
const (
	testStateDone      = planStepStatusDone
	testStateCancelled = LoginCancelled
)

// testRevision widens a team revision for the typed detail comparison; the
// host's own CurrentRevision does the same guarded widening.
func testRevision(n int64) uint64 {
	if n < 0 {
		return 0
	}
	return uint64(n)
}

// controlsTeamRevision is the team revision a caller would have read last.
func controlsTeamRevision(t *testing.T, store *vendorstore.Store, teamID string) int64 {
	t.Helper()
	rec, _, err := store.TeamSnapshot(t.Context(), teamID)
	if err != nil {
		t.Fatal(err)
	}
	return rec.LastSeq
}

// seedTaskControlsTasks amends eight member tasks onto the active team and
// drives each into the state its name says; the team stays under the §11
// default agent cap of 12 non-lead tasks (3 base + 8).
func seedTaskControlsTasks(t *testing.T, f *activeTeamFixture) taskControlsSetup {
	t.Helper()
	s := taskControlsSetup{
		run: "t-ctl-run", start: "t-ctl-start", ask: "t-ctl-ask", stopped: "t-ctl-stopped",
		failed: "t-ctl-failed", done: "t-ctl-done", unknown: "t-ctl-unknown", cancel: "t-ctl-cancel",
		runSession: "sess-ctl-run",
	}
	store := f.hp.vendorStore
	ctx := t.Context()
	if err := store.CreateSession(ctx, &vendorstore.Session{
		ID: s.runSession, Vendor: VendorClaude, AccountID: vendorDefaultAccount,
		Role: string(vendorstore.RoleMember), State: vendorstore.StateReady, ApprovalMode: vendorstore.ApprovalPlan,
		WorkspaceID: f.wsID, WorkspaceRoot: teamTestRootName, TeamID: f.teamID, TaskID: s.run,
	}); err != nil {
		t.Fatal(err)
	}
	amendControlsTasks(t, f, s.run, s.start, s.ask, s.stopped, s.failed, s.done, s.unknown, s.cancel)
	rec, _, err := store.TeamSnapshot(ctx, f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	appendTeamEventsSeq(t, store, f.teamID, rec.LastSeq, controlsTaskEvents(&s))
	return s
}

func amendControlsTasks(t *testing.T, f *activeTeamFixture, taskIDs ...string) {
	t.Helper()
	specBytes := mustMarshalJSON(t, teams.ProtectedTaskContent{Goal: "Controlled work."})
	added := make([]vendorstore.NewTaskInput, 0, len(taskIDs))
	for _, taskID := range taskIDs {
		added = append(added, vendorstore.NewTaskInput{
			TaskID: taskID, ParentTaskID: f.leadTaskID, HierarchyRole: vendorstore.RoleMember,
			CatalogRole: teamTestRole, Deliverable: vendorstore.DeliverableDiff,
			CreatedEventID: "cr-" + taskID, ProtectedSpec: specBytes,
		})
	}
	rec, _, err := f.hp.vendorStore.TeamSnapshot(t.Context(), f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = f.hp.vendorStore.AmendTeam(t.Context(), f.teamID, &vendorstore.TeamAmendInput{
		ExpectedSeq: rec.LastSeq, AmendEventID: "am-ctl-" + taskIDs[0], AmendPayload: []byte(`{"op":"add"}`),
		AddedTasks: added,
	}); err != nil {
		t.Fatal(err)
	}
}

// controlsTaskEvents drives the seeded tasks into their named states.
func controlsTaskEvents(s *taskControlsSetup) []vendorstore.AppendTeamEventInput {
	started := []string{s.run, s.ask, s.stopped, s.failed, s.done, s.unknown, s.cancel}
	evs := make([]vendorstore.AppendTeamEventInput, 0, 3+2*len(started))
	evs = append(evs, vendorstore.AppendTeamEventInput{EventID: "ev-a-start", TaskID: s.start, EventType: vendorstore.EventTaskAssigned})
	for _, id := range started {
		assign := vendorstore.AppendTeamEventInput{EventID: "ev-a-" + id, TaskID: id, EventType: vendorstore.EventTaskAssigned}
		if id == s.run {
			assign.SessionID = s.runSession
		}
		evs = append(evs,
			assign,
			vendorstore.AppendTeamEventInput{EventID: "ev-s-" + id, TaskID: id, EventType: vendorstore.EventTaskStarted},
		)
	}
	evs = append(evs,
		vendorstore.AppendTeamEventInput{EventID: "ev-q-ask", TaskID: s.ask, EventType: vendorstore.EventTaskQuestionAsked},
		vendorstore.AppendTeamEventInput{EventID: "ev-r-done", TaskID: s.done, EventType: vendorstore.EventTaskReported},
		vendorstore.AppendTeamEventInput{EventID: "ev-c-done", TaskID: s.done, EventType: vendorstore.EventTaskCheckCompleted, Outcome: testChecksPassed},
		vendorstore.AppendTeamEventInput{EventID: "ev-v-done", TaskID: s.done, EventType: vendorstore.EventTaskReviewed, Outcome: "complete_no_diff"},
		vendorstore.AppendTeamEventInput{EventID: "ev-e-stop", TaskID: s.stopped, EventType: vendorstore.EventTaskEnded, Outcome: string(vendorstore.TaskStateStopped), FailureCode: stopFailureCode},
		vendorstore.AppendTeamEventInput{EventID: "ev-e-fail", TaskID: s.failed, EventType: vendorstore.EventTaskEnded, Outcome: string(vendorstore.TaskStateFailed), FailureCode: testFailureVendor},
		vendorstore.AppendTeamEventInput{EventID: "ev-e-can", TaskID: s.cancel, EventType: vendorstore.EventTaskEnded, Outcome: string(vendorstore.TaskStateCancelled), FailureCode: cancelFailureCode},
		vendorstore.AppendTeamEventInput{EventID: "ev-u-unk", TaskID: s.unknown, EventType: vendorstore.EventTaskMarkedUnknown},
	)
	return evs
}

func TestStopTaskEndsActiveTasks(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	s := seedTaskControlsTasks(t, f)
	svc := f.rt.tasksService

	stopped, err := svc.StopTask(t.Context(), &TaskControlCommand{
		CommandID: testControlsStopCmd, TeamID: f.teamID, TaskID: s.run,
		ExpectedRevision: controlsTeamRevision(t, f.hp.vendorStore, f.teamID), Reason: "user asked",
	})
	if err != nil || stopped.State != string(vendorstore.TaskStateStopped) || stopped.FailureCode != stopFailureCode {
		t.Fatalf("StopTask(running) = (%+v, %v), want stopped with %q", stopped, err, stopFailureCode)
	}
	assertStopTaskStopsManagerSubtree(t, f)
	assertStopTaskStopsAskingAndStarting(t, f, &s)
	assertStopTaskClosesLeadSession(t, f)
}

// assertStopTaskClosesLeadSession stops the lead and proves the vendor session
// closes: the lead's session has a live process, so Close waits for it.
func assertStopTaskClosesLeadSession(t *testing.T, f *activeTeamFixture) {
	t.Helper()
	stopped, err := f.rt.tasksService.StopTask(t.Context(), &TaskControlCommand{
		CommandID: "ctl-stop-lead", TeamID: f.teamID, TaskID: f.leadTaskID,
		ExpectedRevision: controlsTeamRevision(t, f.hp.vendorStore, f.teamID),
	})
	if err != nil || stopped.State != string(vendorstore.TaskStateStopped) {
		t.Fatalf("StopTask(lead) = (%+v, %v), want stopped", stopped, err)
	}
	sess, sessErr := f.hp.vendorStore.Snapshot(t.Context(), f.session.ID)
	if sessErr != nil || sess.State != vendorstore.StateClosed {
		t.Fatalf("lead session after stop = (%+v, %v), want closed", sess, sessErr)
	}
}

func assertStopTaskStopsManagerSubtree(t *testing.T, f *activeTeamFixture) {
	t.Helper()
	stopped, err := f.rt.tasksService.StopTask(t.Context(), &TaskControlCommand{
		CommandID: "ctl-stop-mgr", TeamID: f.teamID, TaskID: f.managerTaskID,
		ExpectedRevision: controlsTeamRevision(t, f.hp.vendorStore, f.teamID),
	})
	if err != nil || stopped.State != string(vendorstore.TaskStateStopped) {
		t.Fatalf("StopTask(manager) = (%+v, %v), want stopped", stopped, err)
	}
	_, tasks, err := f.hp.vendorStore.TeamSnapshot(t.Context(), f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	mem, ok := findTask(tasks, f.memberTaskID)
	if !ok || mem.State != vendorstore.TaskStateCancelled {
		t.Fatalf("manager child after stop = (%+v, %v), want cancelled", mem, ok)
	}
}

func assertStopTaskStopsAskingAndStarting(t *testing.T, f *activeTeamFixture, s *taskControlsSetup) {
	t.Helper()
	for _, tc := range []struct{ name, taskID string }{
		{"asking", s.ask}, {"starting", s.start},
	} {
		stopped, err := f.rt.tasksService.StopTask(t.Context(), &TaskControlCommand{
			CommandID: "ctl-stop-" + tc.name, TeamID: f.teamID, TaskID: tc.taskID,
			ExpectedRevision: controlsTeamRevision(t, f.hp.vendorStore, f.teamID),
		})
		if err != nil || stopped.State != string(vendorstore.TaskStateStopped) {
			t.Fatalf("StopTask(%s) = (%+v, %v), want stopped", tc.name, stopped, err)
		}
	}
}

func TestStopTaskRefusesInvalidStatesAndStaleRevision(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	s := seedTaskControlsTasks(t, f)
	svc := f.rt.tasksService
	store := f.hp.vendorStore
	ctx := t.Context()

	for _, tc := range []struct{ name, taskID string }{
		{"queued", f.siblingTaskID}, {"done", s.done}, {"stopped", s.stopped}, {"cancelled", s.cancel},
	} {
		_, err := svc.StopTask(ctx, &TaskControlCommand{
			CommandID: "ctl-refuse-" + tc.name, TeamID: f.teamID, TaskID: tc.taskID,
			ExpectedRevision: controlsTeamRevision(t, store, f.teamID),
		})
		if errcode.CodeOf(err) != errcode.TasksTaskNotRunning {
			t.Fatalf("StopTask(%s) err code = %q, want %q (err=%v)", tc.name, errcode.CodeOf(err), errcode.TasksTaskNotRunning, err)
		}
	}
	if _, err := svc.StopTask(ctx, &TaskControlCommand{
		CommandID: "ctl-missing-team", TeamID: "missing-team", TaskID: s.run, ExpectedRevision: 1,
	}); errcode.CodeOf(err) != errcode.TasksTeamNotFound {
		t.Fatalf("StopTask on missing team code = %q", errcode.CodeOf(err))
	}
	if _, err := svc.StopTask(ctx, &TaskControlCommand{
		CommandID: "ctl-missing-task", TeamID: f.teamID, TaskID: "t-none", ExpectedRevision: 1,
	}); errcode.CodeOf(err) != errcode.TasksTaskNotFound {
		t.Fatalf("StopTask on missing task code = %q", errcode.CodeOf(err))
	}
	stale := controlsTeamRevision(t, store, f.teamID)
	rec, _, err := store.TeamSnapshot(ctx, f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	appendTeamEventsSeq(t, store, f.teamID, rec.LastSeq, []vendorstore.AppendTeamEventInput{
		{EventID: "ev-a-sib", TaskID: f.siblingTaskID, EventType: vendorstore.EventTaskAssigned},
	})
	_, conflictErr := svc.StopTask(ctx, &TaskControlCommand{
		CommandID: "ctl-stale", TeamID: f.teamID, TaskID: s.run, ExpectedRevision: stale,
	})
	if errcode.CodeOf(conflictErr) != errcode.TasksRevisionConflict {
		t.Fatalf("stale StopTask code = %q, want %q (err=%v)", errcode.CodeOf(conflictErr), errcode.TasksRevisionConflict, conflictErr)
	}
	var cr interface{ CurrentRevision() uint64 }
	if !errors.As(conflictErr, &cr) || cr.CurrentRevision() != testRevision(stale)+1 {
		t.Fatalf("stale StopTask detail = %v, want current revision %d", cr, stale+1)
	}
	if _, argErr := svc.StopTask(ctx, &TaskControlCommand{TeamID: f.teamID, TaskID: s.run, ExpectedRevision: 1}); errcode.CodeOf(argErr) != errcode.InvalidArgument {
		t.Fatalf("StopTask without command_id code = %q", errcode.CodeOf(argErr))
	}
	if _, argErr := svc.StopTask(ctx, &TaskControlCommand{CommandID: "ctl-norev", TeamID: f.teamID, TaskID: s.run}); errcode.CodeOf(argErr) != errcode.InvalidArgument {
		t.Fatalf("StopTask without expected_revision code = %q", errcode.CodeOf(argErr))
	}
}

func TestStopTaskDedupReplaysAndLocksVault(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	s := seedTaskControlsTasks(t, f)
	svc := f.rt.tasksService

	first, err := svc.StopTask(t.Context(), &TaskControlCommand{
		CommandID: testStopDedupCmd, TeamID: f.teamID, TaskID: s.run,
		ExpectedRevision: controlsTeamRevision(t, f.hp.vendorStore, f.teamID), Reason: "stop it",
	})
	if err != nil {
		t.Fatal(err)
	}
	seqAfter := controlsTeamRevision(t, f.hp.vendorStore, f.teamID)
	replayed, err := svc.StopTask(t.Context(), &TaskControlCommand{
		CommandID: testStopDedupCmd, TeamID: f.teamID, TaskID: s.run,
		ExpectedRevision: seqAfter, Reason: "stop it",
	})
	if err != nil || replayed.TaskID != first.TaskID || replayed.State != first.State {
		t.Fatalf("replayed StopTask = (%+v, %v), want (%+v, nil)", replayed, err, first)
	}
	if got := controlsTeamRevision(t, f.hp.vendorStore, f.teamID); got != seqAfter {
		t.Fatalf("replay moved the team revision %d -> %d", seqAfter, got)
	}
	if _, conflictErr := svc.StopTask(t.Context(), &TaskControlCommand{
		CommandID: testStopDedupCmd, TeamID: f.teamID, TaskID: s.run, ExpectedRevision: seqAfter, Reason: "different",
	}); errcode.CodeOf(conflictErr) != errcode.InvalidArgument {
		t.Fatalf("conflicting command_id code = %q, want invalid_argument", errcode.CodeOf(conflictErr))
	}
	f.hp.vault.Lock()
	if _, lockedErr := svc.StopTask(t.Context(), &TaskControlCommand{
		CommandID: "ctl-locked", TeamID: f.teamID, TaskID: s.start, ExpectedRevision: seqAfter,
	}); errcode.CodeOf(lockedErr) != errcode.Unavailable {
		t.Fatalf("StopTask while locked code = %q, want unavailable", errcode.CodeOf(lockedErr))
	}
}

// seedRestartChainTask amends one member task and stops it, so the restart
// tests have a fresh source attempt. Its amend payload also raises the team's
// §11 budget to 64 agents, so a whole manual restart chain fits under the
// ceiling while the test walks it.
func seedRestartChainTask(t *testing.T, f *activeTeamFixture) string {
	t.Helper()
	s := taskControlsSetup{stopped: "t-ctl-chain"}
	amendControlsTaskWithBudget(t, f, s.stopped)
	store := f.hp.vendorStore
	rec, _, err := store.TeamSnapshot(t.Context(), f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	appendTeamEventsSeq(t, store, f.teamID, rec.LastSeq, []vendorstore.AppendTeamEventInput{
		{EventID: "ev-a-chain", TaskID: s.stopped, EventType: vendorstore.EventTaskAssigned},
		{EventID: "ev-s-chain", TaskID: s.stopped, EventType: vendorstore.EventTaskStarted},
		{EventID: "ev-e-chain", TaskID: s.stopped, EventType: vendorstore.EventTaskEnded, Outcome: string(vendorstore.TaskStateStopped), FailureCode: stopFailureCode},
	})
	return s.stopped
}

// amendControlsTaskWithBudget adds one task and raises the team's §11 agent
// budget in the same amendment, so a long restart chain stays under the cap.
func amendControlsTaskWithBudget(t *testing.T, f *activeTeamFixture, taskID string) {
	t.Helper()
	specBytes := mustMarshalJSON(t, teams.ProtectedTaskContent{Goal: "Controlled work."})
	rec, _, err := f.hp.vendorStore.TeamSnapshot(t.Context(), f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = f.hp.vendorStore.AmendTeam(t.Context(), f.teamID, &vendorstore.TeamAmendInput{
		ExpectedSeq: rec.LastSeq, AmendEventID: "am-ctl-" + taskID,
		AmendPayload: []byte(`{"op":"add","budget":{"max_agents":64}}`),
		AddedTasks: []vendorstore.NewTaskInput{{
			TaskID: taskID, ParentTaskID: f.leadTaskID, HierarchyRole: vendorstore.RoleMember,
			CatalogRole: teamTestRole, Deliverable: vendorstore.DeliverableDiff,
			CreatedEventID: "cr-" + taskID, ProtectedSpec: specBytes,
		}},
	}); err != nil {
		t.Fatal(err)
	}
}

// failQueuedTask fails a queued attempt so the next restart supersedes it.
func failQueuedTask(t *testing.T, f *activeTeamFixture, taskID string) {
	t.Helper()
	rec, _, err := f.hp.vendorStore.TeamSnapshot(t.Context(), f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	appendTeamEventsSeq(t, f.hp.vendorStore, f.teamID, rec.LastSeq, []vendorstore.AppendTeamEventInput{
		{EventID: "ev-e2-" + taskID, TaskID: taskID, EventType: vendorstore.EventTaskEnded, Outcome: string(vendorstore.TaskStateFailed), FailureCode: testFailureFlaky},
	})
}

func assertRestartAttempt(t *testing.T, f *activeTeamFixture, taskID string, wantAttempt uint32) string {
	t.Helper()
	node, err := f.rt.tasksService.RestartTask(t.Context(), &TaskControlCommand{
		CommandID: "ctl-restart-" + taskID, TeamID: f.teamID, TaskID: taskID,
		ExpectedRevision: controlsTeamRevision(t, f.hp.vendorStore, f.teamID),
	})
	if err != nil || node.State != string(vendorstore.TaskStateQueued) {
		t.Fatalf("RestartTask(%s) = (%+v, %v), want queued", taskID, node, err)
	}
	if node.Attempt != wantAttempt || node.RetryOf != taskID {
		t.Fatalf("fresh attempt = (attempt %d, retry_of %q), want (attempt %d, retry_of %q)", node.Attempt, node.RetryOf, wantAttempt, taskID)
	}
	return node.TaskID
}

func TestRestartTaskQueuesAttemptsUpToTheCap(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	source := seedRestartChainTask(t, f)
	svc := f.rt.tasksService

	// A user restart is not bound by the automatic retry cap (MaxTaskRetries
	// = 2): the chain walks past attempts the automatic paths refuse, up to
	// the generous manual ceiling.
	current := assertRestartAttempt(t, f, source, 2)
	for attempt := uint32(3); attempt <= 1+vendorstore.MaxManualRestarts; attempt++ {
		failQueuedTask(t, f, current)
		current = assertRestartAttempt(t, f, current, attempt)
	}

	// The manual ceiling is still a ceiling: fail the last attempt (it is
	// queued) and the next restart refuses at the pre-check.
	failQueuedTask(t, f, current)
	_, capErr := svc.RestartTask(t.Context(), &TaskControlCommand{
		CommandID: "ctl-restart-cap", TeamID: f.teamID, TaskID: current,
		ExpectedRevision: controlsTeamRevision(t, f.hp.vendorStore, f.teamID),
	})
	if errcode.CodeOf(capErr) != errcode.FailedPrecondition {
		t.Fatalf("restart at the manual ceiling code = %q, want failed_precondition (err=%v)", errcode.CodeOf(capErr), capErr)
	}
	if _, srcErr := svc.RestartTask(t.Context(), &TaskControlCommand{
		CommandID: "ctl-restart-src", TeamID: f.teamID, TaskID: source,
		ExpectedRevision: controlsTeamRevision(t, f.hp.vendorStore, f.teamID),
	}); errcode.CodeOf(srcErr) != errcode.TasksTaskNotRestartable {
		t.Fatalf("restart of the already-retried source code = %q, want %q (err=%v)", errcode.CodeOf(srcErr), errcode.TasksTaskNotRestartable, srcErr)
	}
}

func TestRestartTaskRefusesInvalidStatesAndStaleRevision(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	s := seedTaskControlsTasks(t, f)
	svc := f.rt.tasksService
	store := f.hp.vendorStore
	ctx := t.Context()

	for _, tc := range []struct{ name, taskID string }{
		{"running", s.run}, {"unknown", s.unknown}, {"done", s.done}, {"cancelled", s.cancel},
	} {
		_, err := svc.RestartTask(ctx, &TaskControlCommand{
			CommandID: "ctl-re-refuse-" + tc.name, TeamID: f.teamID, TaskID: tc.taskID,
			ExpectedRevision: controlsTeamRevision(t, store, f.teamID),
		})
		if errcode.CodeOf(err) != errcode.TasksTaskNotRestartable {
			t.Fatalf("RestartTask(%s) code = %q, want %q (err=%v)", tc.name, errcode.CodeOf(err), errcode.TasksTaskNotRestartable, err)
		}
	}
	if _, err := svc.RestartTask(ctx, &TaskControlCommand{
		CommandID: "ctl-re-missing-team", TeamID: "missing-team", TaskID: s.failed, ExpectedRevision: 1,
	}); errcode.CodeOf(err) != errcode.TasksTeamNotFound {
		t.Fatalf("RestartTask on missing team code = %q", errcode.CodeOf(err))
	}
	stale := controlsTeamRevision(t, store, f.teamID)
	rec, _, err := store.TeamSnapshot(ctx, f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	appendTeamEventsSeq(t, store, f.teamID, rec.LastSeq, []vendorstore.AppendTeamEventInput{
		{EventID: "ev-a-sib2", TaskID: f.siblingTaskID, EventType: vendorstore.EventTaskAssigned},
	})
	_, conflictErr := svc.RestartTask(ctx, &TaskControlCommand{
		CommandID: "ctl-re-stale", TeamID: f.teamID, TaskID: s.failed, ExpectedRevision: stale,
	})
	if errcode.CodeOf(conflictErr) != errcode.TasksRevisionConflict {
		t.Fatalf("stale RestartTask code = %q, want %q (err=%v)", errcode.CodeOf(conflictErr), errcode.TasksRevisionConflict, conflictErr)
	}
	var cr interface{ CurrentRevision() uint64 }
	if !errors.As(conflictErr, &cr) || cr.CurrentRevision() != testRevision(stale)+1 {
		t.Fatalf("stale RestartTask detail = %v, want current revision %d", cr, stale+1)
	}
}

func TestRestartTaskDedupReplays(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	s := seedTaskControlsTasks(t, f)
	svc := f.rt.tasksService

	first, err := svc.RestartTask(t.Context(), &TaskControlCommand{
		CommandID: testRestartDedupCmd, TeamID: f.teamID, TaskID: s.failed,
		ExpectedRevision: controlsTeamRevision(t, f.hp.vendorStore, f.teamID), Reason: "try again",
	})
	if err != nil {
		t.Fatal(err)
	}
	seqAfter := controlsTeamRevision(t, f.hp.vendorStore, f.teamID)
	replayed, err := svc.RestartTask(t.Context(), &TaskControlCommand{
		CommandID: testRestartDedupCmd, TeamID: f.teamID, TaskID: s.failed,
		ExpectedRevision: seqAfter, Reason: "try again",
	})
	if err != nil || replayed.TaskID != first.TaskID || replayed.Attempt != first.Attempt {
		t.Fatalf("replayed RestartTask = (%+v, %v), want (%+v, nil)", replayed, err, first)
	}
	if got := controlsTeamRevision(t, f.hp.vendorStore, f.teamID); got != seqAfter {
		t.Fatalf("replay moved the team revision %d -> %d", seqAfter, got)
	}
	if _, conflictErr := svc.RestartTask(t.Context(), &TaskControlCommand{
		CommandID: testRestartDedupCmd, TeamID: f.teamID, TaskID: s.stopped, ExpectedRevision: seqAfter,
	}); errcode.CodeOf(conflictErr) != errcode.InvalidArgument {
		t.Fatalf("conflicting command_id code = %q, want invalid_argument", errcode.CodeOf(conflictErr))
	}
}
