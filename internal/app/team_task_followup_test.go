package app

import (
	"context"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/credentials"
	"github.com/syurodev/fugue/internal/gitops"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workspace"
)

const (
	fuTeamID  = "fu-team"
	fuTaskID  = "fu-team.m1"
	fuLeadSes = fuTeamID + "-lead-sess"

	// fuAccount is the second account the member runs on; fuWorkspaceID is the
	// workspace of the multi-account harness.
	fuAccount         = "work-2"
	fuWorkspaceID     = "ws-ma"
	fuOutcomeRevision = "revision"
)

// followUpHarness is a running team of the multi-account harness whose member
// ran on account work-2, reported and was accepted, so it is done with a closed
// session that holds a resume id.
type followUpHarness struct {
	*multiAcctHarness
	oldSession string
	oldTask    vendorstore.TaskRecord
}

func newFollowUpHarness(t *testing.T) *followUpHarness {
	t.Helper()
	ctx := t.Context()
	h := newMultiAccountHarness(t, &workspace.HostConfig{
		MultiAccountEnabled: true, MultiAccountTermsAccepted: true, AccountStrategy: string(credentials.StrategyOrder),
	})
	// The default account is limited, so the member starts on work-2.
	h.accounts.ObserveAccountQuota(VendorClaude, vendorDefaultAccount, &vendor.RateLimit{
		Windows: []vendor.Window{{Name: "5h", Utilization: 1.0, ResetsAt: h.f.clock.Now().Add(time.Hour)}},
	})
	setupMultiAccountTeam(t, ctx, h, fuTeamID, []string{fuTaskID})
	if err := h.disp.Dispatch(ctx, fuTeamID); err != nil {
		t.Fatalf("Dispatch: %v", err)
	}
	old := mustTeamTasks(t, ctx, h, fuTeamID)[1]
	if old.State != vendorstore.TaskStateRunning {
		t.Fatalf("member state = %s, want running", old.State)
	}
	waitIntroPersisted(t, ctx, h, old.SessionID)
	h.ad.session(old.SessionID).observations <- vendor.Observation{Init: &vendor.Init{SessionID: pdResumeHandle}}
	testutil.Spin(t, "resume id recorded", func() bool {
		snap, err := h.f.store.Snapshot(ctx, old.SessionID)
		return err == nil && snap.ResumeHandle == pdResumeHandle
	})
	return &followUpHarness{multiAcctHarness: h, oldSession: old.SessionID, oldTask: old}
}

// accept ends the task the way an accepted report-only task ends: reported,
// checked, reviewed done, then its session closed by the host.
func (h *followUpHarness) accept(t *testing.T, taskID string) {
	t.Helper()
	ctx := t.Context()
	task := mustTask(t, ctx, h, taskID)
	for i, ev := range []*vendorstore.AppendTeamEventInput{
		{EventType: vendorstore.EventTaskReported},
		{EventType: vendorstore.EventTaskCheckCompleted, Outcome: testChecksPassed},
		{EventType: vendorstore.EventTaskReviewed, Outcome: "complete_no_diff"},
	} {
		ev.TaskID, ev.EventID = taskID, taskID+"-accept-"+string(rune('a'+i))
		rec := h.teamRecord(t)
		if _, err := h.f.store.AppendTeamEvent(ctx, fuTeamID, rec.LastSeq, ev); err != nil {
			t.Fatalf("%s: %v", ev.EventType, err)
		}
	}
	h.tt.closeTaskSession(ctx, task.SessionID)
	if got := mustTask(t, ctx, h, taskID).State; got != vendorstore.TaskStateDone {
		t.Fatalf("task state = %s, want done", got)
	}
	if snap := mustSessionSnapshot(t, ctx, h.multiAcctHarness, task.SessionID); snap.State != vendorstore.StateClosed {
		t.Fatalf("session state = %s, want closed", snap.State)
	}
}

func mustTask(t *testing.T, ctx context.Context, h *followUpHarness, taskID string) vendorstore.TaskRecord {
	t.Helper()
	tasks := mustTeamTasks(t, ctx, h.multiAcctHarness, fuTeamID)
	for i := range tasks {
		if tasks[i].TaskID == taskID {
			return tasks[i]
		}
	}
	t.Fatalf("task %s not found", taskID)
	return vendorstore.TaskRecord{}
}

func (h *followUpHarness) oldWorktree(t *testing.T) string {
	t.Helper()
	dir, err := gitops.TaskWorktreePath(h.dataDir, repoIDFor(h.repoDir), gitTaskID(h.oldTask.TaskID))
	if err != nil {
		t.Fatal(err)
	}
	return dir
}

func runGit(t *testing.T, dir string, args ...string) string {
	t.Helper()
	cmd := exec.CommandContext(t.Context(), userGitBinary)
	cmd.Path = gitBinary(t)
	cmd.Args = append([]string{userGitBinary}, args...)
	cmd.Dir = dir
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("git %s: %v: %s", strings.Join(args, " "), err, out)
	}
	return strings.TrimSpace(string(out))
}

// integrateOldResult commits a result in the old worktree and moves the team
// branch (the delegator's branch) to it, as the integration of §9 does.
func (h *followUpHarness) integrateOldResult(t *testing.T) {
	t.Helper()
	wt := h.oldWorktree(t)
	writeTestFile(t, filepath.Join(wt, "result.txt"), "old result\n")
	runGit(t, wt, "add", "-A")
	runGit(t, wt, "commit", "--quiet", "-m", "old result")
	runGit(t, h.repoDir, "branch", "-f", "fugue/team/"+fuTeamID, "fugue/task/"+gitTaskID(h.oldTask.TaskID))
}

func followUpResult(t *testing.T, raw string) (id, mode, reason string) {
	t.Helper()
	var res struct {
		TaskID      string `json:"task_id"`
		Mode        string `json:"follow_up_mode"`
		FreshReason string `json:"fresh_reason"`
	}
	if err := json.Unmarshal([]byte(raw), &res); err != nil {
		t.Fatalf("tool result %q: %v", raw, err)
	}
	return res.TaskID, res.Mode, res.FreshReason
}

func requireStable(t *testing.T, err error, want errcode.Code) {
	t.Helper()
	if got := errcode.CodeOf(err); got != want {
		t.Fatalf("code = %q, want %q (err: %v)", got, want, err)
	}
}

// requireResumedTask checks the follow-up task and the old one after a resume.
func (h *followUpHarness) requireResumedTask(t *testing.T, newID string) {
	t.Helper()
	ctx := t.Context()
	task := mustTask(t, ctx, h, newID)
	old := mustTask(t, ctx, h, fuTaskID)
	if old.State != vendorstore.TaskStateDone {
		t.Fatalf("old task = %s, want done", old.State)
	}
	if task.State != vendorstore.TaskStateRunning || task.SessionID != h.oldSession || task.FollowUpOf != fuTaskID ||
		task.FollowUpMode != vendorstore.FollowUpResumed || task.WorktreePath != h.oldWorktree(t) || task.ParentTaskID != old.ParentTaskID {
		t.Fatalf("follow-up task = %+v, want running in %s, resumed, same parent", task, h.oldSession)
	}
}

// requireResumeSpec checks the vendor start of the resume: the stored resume
// id, in the old account home and the old directory, on the old account.
func (h *followUpHarness) requireResumeSpec(t *testing.T, specs []*vendor.StartSpec) {
	t.Helper()
	if len(specs) != 2 {
		t.Fatalf("vendor starts = %d, want 2 (first start and one resume)", len(specs))
	}
	resumed := specs[1]
	if resumed.SessionID != h.oldSession || resumed.ResumeSessionID != pdResumeHandle ||
		resumed.Home.ConfigDir != h.extraHome || resumed.Cwd != h.oldWorktree(t) {
		t.Fatalf("resume spec = (session %s, id %q, home %q, cwd %q), want (%s, %q, %q, %q)",
			resumed.SessionID, resumed.ResumeSessionID, resumed.Home.ConfigDir, resumed.Cwd, h.oldSession, pdResumeHandle, h.extraHome, h.oldWorktree(t))
	}
	if snap := mustSessionSnapshot(t, t.Context(), h.multiAcctHarness, h.oldSession); snap.AccountID != fuAccount {
		t.Fatalf("session account = %s, want work-2 (the account never changes)", snap.AccountID)
	}
}

// requireResumedBranch checks that the old directory is now on the follow-up's
// branch and carries the old result.
func (h *followUpHarness) requireResumedBranch(t *testing.T, newID string) {
	t.Helper()
	wt := h.oldWorktree(t)
	if branch := runGit(t, wt, "rev-parse", "--abbrev-ref", "HEAD"); branch != "fugue/task/"+gitTaskID(newID) {
		t.Fatalf("branch in the old directory = %q, want the follow-up's", branch)
	}
	if got := readWorktreeFile(t, wt, "result.txt"); got != "old result\n" {
		t.Fatalf("result.txt on the new branch = %q, want the old result", got)
	}
}

// requireResumedTurn waits for the first turn and checks that it is Fugue's,
// names both tasks and carries the request as an untrusted block.
func (h *followUpHarness) requireResumedTurn(t *testing.T, newID string) {
	t.Helper()
	testutil.Spin(t, "first turn delivered", func() bool { return len(h.sends.snapshot()) >= 2 })
	turn := h.sends.snapshot()[1]
	if turn.sessionID != h.oldSession || turn.origin != vendor.OriginFugue || turn.resumeID != pdResumeHandle ||
		!strings.Contains(turn.text, newID) || !strings.Contains(turn.text, fuTaskID) || !strings.Contains(turn.text, "rename the exported helper") ||
		!strings.Contains(turn.text, "⟪untrusted source=follow_up") {
		t.Fatalf("first turn = %+v, want a fugue turn naming both tasks with the request as an untrusted block", turn)
	}
}

// requireTokenHandover checks that the token of the first process is gone, the
// new process has its own and the session now belongs to the follow-up.
func (h *followUpHarness) requireTokenHandover(t *testing.T, oldToken string, specs []*vendor.StartSpec, newID string) {
	t.Helper()
	if _, ok := h.svc.tokens.verify(oldToken); ok {
		t.Fatal("the token of the old process still opens the session")
	}
	if _, ok := h.svc.tokens.verify(specs[1].SessionToken.Reveal()); !ok {
		t.Fatal("the new process token does not open the session")
	}
	caller, found, err := h.f.store.TaskForSession(t.Context(), h.oldSession)
	if err != nil || !found || caller.TaskID != newID {
		t.Fatalf("task of the session = (%+v, %v, %v), want %s", caller, found, err, newID)
	}
}

// TestFollowUpResumesTheSameAgentInItsWorktreeOnANewBranch is OR-E23 resume:
// the vendor gets the stored resume id, in the old account home and the old
// directory, on a branch that carries the old result; the old task stays done
// and its token and task ID no longer reach the session.
func TestFollowUpResumesTheSameAgentInItsWorktreeOnANewBranch(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	h := newFollowUpHarness(t)
	defer mustCloseActorSessions(t, h.m)
	h.integrateOldResult(t)
	h.accept(t, fuTaskID)
	oldToken := h.ad.startSpecs()[0].SessionToken.Reveal()
	// work-2 is the only account with room, as it was at the first start.
	h.f.clock.Advance(time.Minute)

	raw, err := h.tt.FollowUp(ctx, fuLeadSes, &followUpArgs{TaskID: fuTaskID, Message: "rename the exported helper"})
	if err != nil {
		t.Fatalf("FollowUp: %v", err)
	}
	newID, mode, reason := followUpResult(t, raw)
	if newID != fuTaskID+"~f1" || mode != vendorstore.FollowUpResumed || reason != "" {
		t.Fatalf("result = (%s, %s, %q), want (%s~f1, resumed, \"\")", newID, mode, reason, fuTaskID)
	}
	specs := h.ad.startSpecs()
	h.requireResumedTask(t, newID)
	h.requireResumeSpec(t, specs)
	h.requireResumedBranch(t, newID)
	h.requireResumedTurn(t, newID)
	h.requireTokenHandover(t, oldToken, specs, newID)
}

func (h *followUpHarness) limitAccount(account string, utilization float64) {
	h.accounts.ObserveAccountQuota(VendorClaude, account, &vendor.RateLimit{
		Windows: []vendor.Window{{Name: "5h", Utilization: utilization, ResetsAt: h.f.clock.Now().Add(time.Hour)}},
	})
}

func (h *followUpHarness) wait(t *testing.T, what string, cond func() bool) {
	t.Helper()
	testutil.Spin(t, what, cond)
}

// TestFollowUpWaitsQueuedWhenItsAccountIsBlockedByTheQuotaGate pins that a
// resumed follow-up never moves to another account: while work-2 is gated the
// task stays queued although the default account has room, and it resumes on
// work-2 once the gate opens.
func TestFollowUpWaitsQueuedWhenItsAccountIsBlockedByTheQuotaGate(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	h := newFollowUpHarness(t)
	defer mustCloseActorSessions(t, h.m)
	h.accept(t, fuTaskID)
	h.limitAccount(fuAccount, 1.0)
	h.limitAccount(vendorDefaultAccount, 0.1)

	raw, err := h.tt.FollowUp(ctx, fuLeadSes, &followUpArgs{TaskID: fuTaskID, Message: "tighten the error text"})
	if err != nil {
		t.Fatalf("FollowUp: %v", err)
	}
	newID, mode, _ := followUpResult(t, raw)
	if mode != vendorstore.FollowUpResumed {
		t.Fatalf("mode = %s, want resumed (a gated account does not make it fresh)", mode)
	}
	if got := mustTask(t, ctx, h, newID); got.State != vendorstore.TaskStateQueued || got.SessionID != "" {
		t.Fatalf("follow-up = (%s, session %q), want queued with no session", got.State, got.SessionID)
	}
	if n := len(h.ad.startSpecs()); n != 1 {
		t.Fatalf("vendor starts = %d, want 1: nothing may start while the account is gated", n)
	}

	h.limitAccount(fuAccount, 0.1)
	if err := h.disp.Dispatch(ctx, fuTeamID); err != nil {
		t.Fatalf("Dispatch: %v", err)
	}
	if got := mustTask(t, ctx, h, newID); got.State != vendorstore.TaskStateRunning || got.SessionID != h.oldSession {
		t.Fatalf("follow-up after the gate opened = (%s, session %q), want running in %s", got.State, got.SessionID, h.oldSession)
	}
	specs := h.ad.startSpecs()
	if len(specs) != 2 || specs[1].Home.ConfigDir != h.extraHome || specs[1].ResumeSessionID != pdResumeHandle {
		t.Fatalf("vendor starts = %d, last = %+v, want one resume in the work-2 home", len(specs), specs[len(specs)-1])
	}
}

// seedFollowUpSession stores a session of the member and returns the old task
// pointing at it.
func (h *followUpHarness) seedFollowUpSession(t *testing.T, id, state, proof, handle, account string) *vendorstore.TaskRecord {
	t.Helper()
	closeReason := ""
	if state == vendorstore.StateClosed {
		closeReason = string(vendor.CloseHostStop)
	}
	if err := h.f.store.CreateSession(t.Context(), &vendorstore.Session{
		ID: id, Vendor: VendorClaude, AccountID: account, Role: string(vendorstore.RoleMember), State: state,
		CloseReason: closeReason, StopProof: proof, ResumeHandle: handle,
		WorkspaceID: fuWorkspaceID, WorkspaceRoot: teamTestRootName, TeamID: fuTeamID, TaskID: fuTaskID,
	}); err != nil {
		t.Fatal(err)
	}
	task := h.oldTask
	task.SessionID = id
	return &task
}

// requireFollowUpMode checks the mode decision for the task.
func (h *followUpHarness) requireFollowUpMode(t *testing.T, name string, task *vendorstore.TaskRecord, wantMode, wantReason string) {
	t.Helper()
	fc := &followUpContext{team: h.teamRecord(t), target: task}
	mode, reason, path := h.tt.decideFollowUpMode(t.Context(), fc)
	if mode != wantMode || reason != wantReason || (mode == vendorstore.FollowUpResumed) != (path != "") {
		t.Fatalf("%s: (mode %s, reason %q, path %q), want (%s, %q)", name, mode, reason, path, wantMode, wantReason)
	}
}

// requireFreshForWorktreeAndVendor covers the conditions of the worktree and
// the vendor.
func (h *followUpHarness) requireFreshForWorktreeAndVendor(t *testing.T) {
	t.Helper()
	fresh := vendorstore.FollowUpFresh
	missing := h.oldTask
	missing.TaskID = fuTeamID + ".ghost"
	h.requireFollowUpMode(t, "a worktree that is gone", &missing, fresh, freshWorktreeMiss)
	dirty := h.oldWorktree(t) + "/untracked.txt"
	writeTestFile(t, dirty, "uncommitted\n")
	h.requireFollowUpMode(t, "a dirty worktree", &h.oldTask, fresh, freshWorktreeDirty)
	if err := os.Remove(dirty); err != nil {
		t.Fatal(err)
	}

	h.m.capMu.Lock()
	h.m.capabilities[VendorClaude] = vendor.Capability{Resume: false}
	h.m.capMu.Unlock()
	h.requireFollowUpMode(t, "a vendor that cannot resume", &h.oldTask, fresh, freshVendorCannot)
}

// TestFollowUpDecidesFreshForEachMissingCondition is OR-E23 "agent mới": each
// missing condition of §5.5 gives a fresh agent and the tool says why.
func TestFollowUpDecidesFreshForEachMissingCondition(t *testing.T) {
	t.Parallel()
	h := newFollowUpHarness(t)
	defer mustCloseActorSessions(t, h.m)
	h.accept(t, fuTaskID)
	fresh := vendorstore.FollowUpFresh
	closed, proved := vendorstore.StateClosed, vendorstore.StopProved

	h.requireFollowUpMode(t, "a resumable session", &h.oldTask, vendorstore.FollowUpResumed, "")
	h.requireFollowUpMode(t, "no resume id", h.seedFollowUpSession(t, "fu-nohandle", closed, proved, "", fuAccount), fresh, freshNoHandle)
	h.requireFollowUpMode(t, "stop proof unknown", h.seedFollowUpSession(t, "fu-unknown", closed, vendorstore.StopUnknown, pdResumeHandle, fuAccount), fresh, freshStopUnproved)
	h.requireFollowUpMode(t, "a session still active", h.seedFollowUpSession(t, "fu-active", vendorstore.StateReady, "", pdResumeHandle, fuAccount), fresh, freshSessionActive)
	h.requireFollowUpMode(t, "an account that is gone", h.seedFollowUpSession(t, "fu-account", closed, proved, pdResumeHandle, "ghost"), fresh, freshAccountGone)
	noSession := h.oldTask
	noSession.SessionID = ""
	h.requireFollowUpMode(t, "no session at all", &noSession, fresh, freshNoHandle)
	h.requireFreshForWorktreeAndVendor(t)
}

// TestFollowUpStartsAFreshAgentWithTheOldResultWhenTheWorktreeIsDirty runs the
// fresh path whole: a new session in a new worktree, the request and the old
// summary in its intro, read access to the old result, and the old task and
// its worktree left as they were.
func TestFollowUpStartsAFreshAgentWithTheOldResultWhenTheWorktreeIsDirty(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	h := newFollowUpHarness(t)
	defer mustCloseActorSessions(t, h.m)
	h.integrateOldResult(t)
	h.accept(t, fuTaskID)
	h.limitAccount(vendorDefaultAccount, 0.1)
	oldWT := h.oldWorktree(t)
	writeTestFile(t, filepath.Join(oldWT, "scratch.txt"), "left behind\n")

	raw, err := h.tt.FollowUp(ctx, fuLeadSes, &followUpArgs{TaskID: fuTaskID, Message: "also cover the empty input"})
	if err != nil {
		t.Fatalf("FollowUp: %v", err)
	}
	newID, mode, reason := followUpResult(t, raw)
	if mode != vendorstore.FollowUpFresh || reason != freshWorktreeDirty || !strings.Contains(raw, freshReasonText(freshWorktreeDirty)) {
		t.Fatalf("result %s: (mode %s, reason %q), want fresh because of the dirty worktree", raw, mode, reason)
	}
	task := h.requireFreshTask(t, newID)
	h.requireFreshWorktrees(t, newID, oldWT)
	h.requireFreshIntro(t, &task)
}

// requireFreshTask checks the fresh follow-up and the old task, and returns
// the follow-up.
func (h *followUpHarness) requireFreshTask(t *testing.T, newID string) vendorstore.TaskRecord {
	t.Helper()
	ctx := t.Context()
	task := mustTask(t, ctx, h, newID)
	if task.State != vendorstore.TaskStateRunning || task.SessionID == h.oldSession || task.FollowUpMode != vendorstore.FollowUpFresh ||
		task.FollowUpReason != freshWorktreeDirty || task.WorktreePath != "" {
		t.Fatalf("follow-up task = %+v, want running in a new session, fresh, no recorded worktree", task)
	}
	if got := mustTask(t, ctx, h, fuTaskID); got.State != vendorstore.TaskStateDone {
		t.Fatalf("old task = %s, want done", got.State)
	}
	return task
}

// requireFreshWorktrees checks that the new worktree carries the old result
// and that the old one stayed on its branch.
func (h *followUpHarness) requireFreshWorktrees(t *testing.T, newID, oldWT string) {
	t.Helper()
	newWT, err := gitops.TaskWorktreePath(h.dataDir, repoIDFor(h.repoDir), gitTaskID(newID))
	if err != nil {
		t.Fatal(err)
	}
	if got := readWorktreeFile(t, newWT, "result.txt"); got != "old result\n" {
		t.Fatalf("fresh worktree result.txt = %q, want the old result", got)
	}
	if runGit(t, oldWT, "rev-parse", "--abbrev-ref", "HEAD") != "fugue/task/"+gitTaskID(fuTaskID) {
		t.Fatal("the old worktree changed branch")
	}
}

// requireFreshIntro checks the intro of the fresh agent and that it reads the
// old result like a dependency.
func (h *followUpHarness) requireFreshIntro(t *testing.T, task *vendorstore.TaskRecord) {
	t.Helper()
	h.wait(t, "intro delivered", func() bool { return len(h.sends.snapshot()) >= 2 })
	intro := h.sends.snapshot()[1]
	if intro.sessionID != task.SessionID || intro.origin != vendor.OriginFugue || !strings.Contains(intro.text, "also cover the empty input") ||
		!strings.Contains(intro.text, "⟪untrusted source=follow_up") || !strings.Contains(intro.text, "fugue_task_result") ||
		!strings.Contains(intro.text, freshReasonText(freshWorktreeDirty)) || !strings.Contains(intro.text, "dependency "+fuTaskID) {
		t.Fatalf("fresh intro:\n%s", intro.text)
	}
	if !dependsOnTask(task, mustTeamTasks(t, t.Context(), h.multiAcctHarness, fuTeamID), fuTaskID) {
		t.Fatal("the fresh agent cannot read the old task result")
	}
}
