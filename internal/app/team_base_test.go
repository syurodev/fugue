package app

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	baseBranchName = "feat/kong-v1"
	basePlanPath   = "docs/plan.md"
	unknownBase    = "no-such-branch"
	planBody       = "the plan\n"
)

// baseFixture is a dispatch fixture whose workspace root sits on the default
// branch while another branch lives in its own linked worktree, as in the
// FUG-229 report: the lead planned in the other worktree.
type baseFixture struct {
	*dispatchFixture
	baseDir  string
	baseHead string
	mainHead string
}

func newBaseFixture(t *testing.T) *baseFixture {
	t.Helper()
	f := newDispatchFixture(t, true)
	f.rt.teamProposals.SetGit(f.disp.deps.Git)
	mainHead := runGit(t, f.root, "rev-parse", "HEAD")
	baseDir := filepath.Join(t.TempDir(), "base-wt")
	runGit(t, f.root, "worktree", "add", "-b", baseBranchName, baseDir)
	writeTestFile(t, filepath.Join(baseDir, "feature.txt"), "on the base\n")
	runGit(t, baseDir, "add", "feature.txt")
	runGit(t, baseDir, "-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-m", "base work")
	if err := os.MkdirAll(filepath.Join(baseDir, "docs"), 0o750); err != nil {
		t.Fatal(err)
	}
	writeTestFile(t, filepath.Join(baseDir, basePlanPath), planBody)
	return &baseFixture{
		dispatchFixture: f, baseDir: baseDir, mainHead: mainHead,
		baseHead: runGit(t, baseDir, "rev-parse", "HEAD"),
	}
}

// TestTaskWorktreeStartsAtTheProposedBaseBranchHead is the FUG-229 bug: the
// lead's root is on the default branch, the proposal names another branch, and
// the task worktree must start at that branch's head.
func TestTaskWorktreeStartsAtTheProposedBaseBranchHead(t *testing.T) {
	t.Parallel()
	f := newBaseFixture(t)
	args := validTeamProposalArgs()
	args.Base = baseBranchName
	teamID := f.approve(t, args, decisionApprove, "")
	if err := f.disp.Dispatch(t.Context(), teamID); err != nil {
		t.Fatalf("Dispatch: %v", err)
	}
	req, ok := f.sessions.startFor(teamID + "." + teamTestTaskA)
	if !ok {
		t.Fatal("the member did not start")
	}
	if got := runGit(t, req.Cwd, "rev-parse", "HEAD"); got != f.baseHead {
		t.Fatalf("task worktree head = %s, want the base head %s (main is %s)", got, f.baseHead, f.mainHead)
	}
}

// proposeBase proposes with base and files and returns the Propose error.
func (f *baseFixture) proposeBase(t *testing.T, base string, files ...string) error {
	t.Helper()
	args := validTeamProposalArgs()
	args.Base, args.ContextFiles = base, files
	_, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, args)
	return err
}

func (f *baseFixture) startMember(t *testing.T, args *ProposeArgs, option, text string) (string, taskSessionRequest) {
	t.Helper()
	teamID := f.approve(t, args, option, text)
	if err := f.disp.Dispatch(t.Context(), teamID); err != nil {
		t.Fatalf("Dispatch: %v", err)
	}
	req, ok := f.sessions.startFor(teamID + "." + teamTestTaskA)
	if !ok {
		t.Fatal("the member did not start")
	}
	return teamID, req
}

type rejectionCase struct {
	name  string
	base  string
	files []string
	code  string
}

// rejectionFixture adds the files and branches the rejection cases point at
// and returns the cases; outside is a file beside the repository.
func rejectionFixture(t *testing.T, f *baseFixture) ([]rejectionCase, string) {
	t.Helper()
	outside := filepath.Join(t.TempDir(), "secret.txt")
	writeTestFile(t, outside, "secret\n")
	if err := os.Symlink(outside, filepath.Join(f.baseDir, "escape.txt")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(".git", filepath.Join(f.baseDir, "gitlink")); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(f.baseDir, "big.bin"), make([]byte, maxContextFileBytes+1), 0o600); err != nil {
		t.Fatal(err)
	}
	many := make([]string, maxContextFiles+1)
	for i := range many {
		many[i] = "f" + strconv.Itoa(i)
	}
	runGit(t, f.root, "branch", "orphan")
	return []rejectionCase{
		{"unknown base", unknownBase, nil, codeBaseNotFound},
		{"option-like base", "--upload-pack=touch /tmp/x", nil, codeBaseInvalid},
		{"dash base", "-b", nil, codeBaseInvalid},
		{"dot-dot base", "a..b", nil, codeBaseInvalid},
		{"reserved base", "fugue/team/x", nil, codeBaseReserved},
		{"parent path", baseBranchName, []string{"../x"}, codeContextPath},
		{"absolute path", baseBranchName, []string{outside}, codeContextPath},
		{"unclean path", baseBranchName, []string{"docs//plan.md"}, codeContextPath},
		{"git dir path", baseBranchName, []string{".git/config"}, codeContextPath},
		{"duplicate", baseBranchName, []string{basePlanPath, basePlanPath}, codeContextPath},
		{"symlink escape", baseBranchName, []string{"escape.txt"}, codeContextOutside},
		{"symlink to the git entry", baseBranchName, []string{"gitlink"}, codeContextOutside},
		{"directory", baseBranchName, []string{"docs"}, codeContextNotFile},
		{"missing file", baseBranchName, []string{"docs/none.md"}, codeContextMissing},
		{"too large", baseBranchName, []string{"big.bin"}, codeContextFileSize},
		{"too many", baseBranchName, many, codeContextCount},
		{"not checked out", "orphan", []string{basePlanPath}, codeContextNoTree},
	}, outside
}

// TestBaseAndContextAreRejectedWithStableCodes pins the typed rejections: the
// message leads with a stable code the lead can act on, no team is created and
// the offending value is never echoed.
func TestBaseAndContextAreRejectedWithStableCodes(t *testing.T) {
	t.Parallel()
	f := newBaseFixture(t)
	cases, outside := rejectionFixture(t, f)
	for _, tc := range cases {
		err := f.proposeBase(t, tc.base, tc.files...)
		if err == nil || errcode.CodeOf(err) != errcode.InvalidArgument || !strings.Contains(err.Error(), tc.code+": ") {
			t.Errorf("%s: err = %v, want invalid_argument %s", tc.name, err, tc.code)
			continue
		}
		if strings.Contains(err.Error(), outside) || len(tc.base) > 3 && strings.Contains(err.Error(), tc.base) {
			t.Errorf("%s: the error echoes the rejected value: %v", tc.name, err)
		}
	}
	proposed, err := f.hp.vendorStore.TeamIDsByState(t.Context(), vendorstore.TeamStateProposed)
	if err != nil || len(proposed) != 0 {
		t.Fatalf("proposed teams = %v (%v), want none", proposed, err)
	}
}

// TestTotalContextSizeIsCapped: files that pass one by one but exceed the
// total cap are refused.
func TestTotalContextSizeIsCapped(t *testing.T) {
	t.Parallel()
	f := newBaseFixture(t)
	count := maxContextTotalBytes/maxContextFileBytes + 1
	files := make([]string, 0, count)
	for i := range count {
		name := "chunk" + strconv.Itoa(i)
		if err := os.WriteFile(filepath.Join(f.baseDir, name), make([]byte, maxContextFileBytes), 0o600); err != nil {
			t.Fatal(err)
		}
		files = append(files, name)
	}
	if err := f.proposeBase(t, baseBranchName, files...); err == nil || !strings.Contains(err.Error(), codeContextTotalSize+": ") {
		t.Fatalf("err = %v, want %s", err, codeContextTotalSize)
	}
}

// TestContextFilesAreCopiedPrivatelyAndStayOutOfGit pins the copy: the files
// land under .fugue/context/ with 0600 and 0700, the worktree stays clean
// and the member's brief names them.
func TestContextFilesAreCopiedPrivatelyAndStayOutOfGit(t *testing.T) {
	t.Parallel()
	f := newBaseFixture(t)
	args := validTeamProposalArgs()
	args.Base, args.ContextFiles = baseBranchName, []string{basePlanPath, "feature.txt"}
	teamID, req := f.startMember(t, args, decisionApprove, "")
	copied := filepath.Join(req.Cwd, ".fugue", "context", filepath.FromSlash(basePlanPath))
	info, err := os.Stat(copied)
	if err != nil || info.Mode().Perm() != contextFileMode {
		t.Fatalf("copied plan: %v, %v, want a 0600 file", info, err)
	}
	if dir, dirErr := os.Stat(filepath.Dir(copied)); dirErr != nil || dir.Mode().Perm() != contextDirMode {
		t.Fatalf("context directory: %v, %v, want 0700", dir, dirErr)
	}
	if body, readErr := os.ReadFile(filepath.Clean(copied)); readErr != nil || string(body) != planBody {
		t.Fatalf("copied body = %q (%v)", body, readErr)
	}
	if status := runGit(t, req.Cwd, "status", "--porcelain"); status != "" {
		t.Fatalf("task worktree status = %q, want clean", status)
	}
	runGit(t, req.Cwd, "add", "-A")
	if staged := runGit(t, req.Cwd, "diff", "--cached", "--name-only"); staged != "" {
		t.Fatalf("git add -A staged %q, want nothing", staged)
	}
	intro := f.sessions.sends[req.SessionID]
	if len(intro) != 1 || !strings.Contains(intro[0], ".fugue/context/") || !strings.Contains(intro[0], basePlanPath) {
		t.Fatalf("intro = %q, want it to name the context directory and files", intro)
	}
	_ = teamID
}

// TestContextWithoutBaseReadsTheRootWorktree: no base means the lead's own
// worktree is the source of the context files.
func TestContextWithoutBaseReadsTheRootWorktree(t *testing.T) {
	t.Parallel()
	f := newBaseFixture(t)
	writeTestFile(t, filepath.Join(f.root, "root-note.md"), "from the root\n")
	args := validTeamProposalArgs()
	args.ContextFiles = []string{"root-note.md"}
	_, req := f.startMember(t, args, decisionApprove, "")
	if body, err := os.ReadFile(filepath.Clean(filepath.Join(req.Cwd, ".fugue", "context", "root-note.md"))); err != nil || string(body) != "from the root\n" {
		t.Fatalf("copied body = %q (%v)", body, err)
	}
	if got := runGit(t, req.Cwd, "rev-parse", "HEAD"); got != f.mainHead {
		t.Fatalf("head = %s, want the lead's %s", got, f.mainHead)
	}
}

// TestOwnerCanChangeTheBaseOnTheCard: an approve-with-edits document sets the
// base, the task starts there, and an unknown base is refused while the card
// stays answerable.
func TestOwnerCanChangeTheBaseOnTheCard(t *testing.T) {
	t.Parallel()
	f := newBaseFixture(t)
	args := validTeamProposalArgs()
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, args)
	if err != nil {
		t.Fatal(err)
	}
	if answerErr := f.answerCard(t, "dispatch-"+teamID, teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, `{"version":1,"base":"`+unknownBase+`"}`); answerErr == nil {
		t.Fatal("an unknown base was accepted")
	}
	if answerErr := f.answerCard(t, "dispatch-"+teamID, teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, `{"version":1,"base":"`+baseBranchName+`"}`); answerErr != nil {
		t.Fatalf("the card was not answerable after the refusal: %v", answerErr)
	}
	if err := f.disp.Dispatch(t.Context(), teamID); err != nil {
		t.Fatal(err)
	}
	req, _ := f.sessions.startFor(teamID + "." + teamTestTaskA)
	if got := runGit(t, req.Cwd, "rev-parse", "HEAD"); got != f.baseHead {
		t.Fatalf("head = %s, want the edited base head %s", got, f.baseHead)
	}
}

// TestFinalTargetIsTheBaseOrTheCurrentBranch: the final review and merge use
// the decided base; a team without one targets the current branch as before.
func TestFinalTargetIsTheBaseOrTheCurrentBranch(t *testing.T) {
	t.Parallel()
	f := newBaseFixture(t)
	args := validTeamProposalArgs()
	args.Base = baseBranchName
	withBase := f.approve(t, args, decisionApprove, "")
	without := f.approve(t, validTeamProposalArgs(), decisionApprove, "")
	git := f.disp.deps.Git
	if got, err := teamTargetBranch(t.Context(), git, f.hp.vendorStore, withBase, "", f.root); err != nil || got != baseBranchName {
		t.Fatalf("target with a base = %q (%v), want %s", got, err, baseBranchName)
	}
	current, err := git.CurrentBranch(t.Context(), f.root)
	if err != nil {
		t.Fatal(err)
	}
	if got, tErr := teamTargetBranch(t.Context(), git, f.hp.vendorStore, without, "", f.root); tErr != nil || got != current {
		t.Fatalf("target without a base = %q (%v), want %s", got, tErr, current)
	}
}

// TestStagingNeverWritesThroughASymlink: a worktree whose .fugue is a symlink,
// or that already holds a context directory, is refused and nothing is written
// outside it.
func TestStagingNeverWritesThroughASymlink(t *testing.T) {
	t.Parallel()
	f := newBaseFixture(t)
	plan := teamBasePlan{Base: baseBranchName, ContextFiles: []string{basePlanPath}}
	git := f.disp.deps.Git

	linked, escaped := t.TempDir(), t.TempDir()
	if err := os.Symlink(escaped, filepath.Join(linked, ".fugue")); err != nil {
		t.Fatal(err)
	}
	if _, err := stageContextFiles(t.Context(), git, f.root, plan, linked); err == nil {
		t.Fatal("staging followed a .fugue symlink")
	}
	if entries, readErr := os.ReadDir(escaped); readErr != nil || len(entries) != 0 {
		t.Fatalf("a file was written through the symlink: %v", entries)
	}

	existing := t.TempDir()
	if err := os.MkdirAll(filepath.Join(existing, ".fugue", "context"), 0o750); err != nil {
		t.Fatal(err)
	}
	if _, err := stageContextFiles(t.Context(), git, f.root, plan, existing); err == nil {
		t.Fatal("staging reused an existing context directory")
	}
}

// TestPreFUG229TeamsKeepTheirBehaviour: a plan without the new fields reads
// as no base and no context files.
func TestPreFUG229TeamsKeepTheirBehaviour(t *testing.T) {
	t.Parallel()
	f := newBaseFixture(t)
	teamID := f.approve(t, validTeamProposalArgs(), decisionApprove, "")
	plan, decided, err := readTeamBasePlan(t.Context(), f.hp.vendorStore, teamID)
	if err != nil || !decided || plan.Base != "" || len(plan.ContextFiles) != 0 {
		t.Fatalf("plan = %+v decided=%v err=%v, want empty and decided", plan, decided, err)
	}
	var old teams.ProposalInput
	if err := json.Unmarshal([]byte(`{"title":"t","brief":"b","tasks":[]}`), &old); err != nil || old.Base != "" || old.ContextFiles != nil {
		t.Fatalf("old proposal = %+v (%v)", old, err)
	}
}

// TestRecoveryRebuildsTheWorktreeFromTheSameBase: a recovery that has to
// recreate a task worktree starts it at the team's base head and stages the
// context files again.
func TestRecoveryRebuildsTheWorktreeFromTheSameBase(t *testing.T) {
	t.Parallel()
	f := newBaseFixture(t)
	args := validTeamProposalArgs()
	args.Base, args.ContextFiles = baseBranchName, []string{basePlanPath}
	teamID, req := f.startMember(t, args, decisionApprove, "")
	taskID := teamID + "." + teamTestTaskA
	git := f.disp.deps.Git
	if err := git.RemoveTaskWorktree(t.Context(), f.root, f.dataDir, repoIDFor(canonicalDir(t, f.root)), gitTaskID(taskID)); err != nil {
		t.Fatal(err)
	}
	runGit(t, f.root, "branch", "-D", "fugue/team/"+teamID)
	svc := newTeamTaskService(f.hp.vendorStore, f.sessions, f.rt.workspaces.domain, git, f.dataDir, ids.NewSequence("rec-"), f.hp.vault, nil)
	rec, tasks := f.teamSnapshot(t, teamID)
	target := f.tasks(t, teamID)[taskID]
	got, err := svc.ensureWorktreeForRecovery(t.Context(), &rec, &target, tasks, req.Cwd)
	if err != nil {
		t.Fatalf("ensureWorktreeForRecovery: %v", err)
	}
	if head := runGit(t, got, "rev-parse", "HEAD"); head != f.baseHead {
		t.Fatalf("recovered head = %s, want the base head %s", head, f.baseHead)
	}
	if body, readErr := os.ReadFile(filepath.Clean(filepath.Join(got, ".fugue", "context", filepath.FromSlash(basePlanPath)))); readErr != nil || string(body) != planBody {
		t.Fatalf("recovered context = %q (%v)", body, readErr)
	}
}

func canonicalDir(t *testing.T, dir string) string {
	t.Helper()
	canon, err := filepath.EvalSymlinks(dir)
	if err != nil {
		t.Fatal(err)
	}
	return canon
}
