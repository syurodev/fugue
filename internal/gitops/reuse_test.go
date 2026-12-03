package gitops

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// TestReuseTaskWorktreeBranchesFromTheParentInTheSameDirectory pins the
// resumed follow-up (orchestration §5.5): the new branch starts at the parent
// branch and is checked out in the directory of the earlier task.
func TestReuseTaskWorktreeBranchesFromTheParentInTheSameDirectory(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	m, root, _ := testManager(t)
	repoDir := initRepo(t)
	const repoID = "r1"
	oldPath, err := m.CreateTaskWorktree(ctx, root, repoDir, repoID, "old", "main")
	if err != nil {
		t.Fatal(err)
	}
	// The earlier task's result reaches the parent branch (integration).
	writeFile(t, oldPath, "result.txt", "old result\n")
	fixtureGit(t, oldPath, "add", "-A")
	fixtureGit(t, oldPath, "commit", "--quiet", "-m", "old result")
	fixtureGit(t, repoDir, "merge", "--quiet", "--ff-only", "fugue/task/old")

	got, err := m.ReuseTaskWorktree(ctx, root, repoDir, repoID, "old", "new", "main")
	if err != nil {
		t.Fatalf("ReuseTaskWorktree: %v", err)
	}
	if got != oldPath {
		t.Fatalf("path = %q, want the old directory %q", got, oldPath)
	}
	if branch := strings.TrimSpace(fixtureGit(t, oldPath, "rev-parse", "--abbrev-ref", "HEAD")); branch != "fugue/task/new" {
		t.Fatalf("branch in the old directory = %q, want fugue/task/new", branch)
	}
	if _, statErr := os.Stat(filepath.Join(oldPath, "result.txt")); statErr != nil {
		t.Fatalf("the new branch lacks the old result: %v", statErr)
	}
	head := strings.TrimSpace(fixtureGit(t, oldPath, "rev-parse", "HEAD"))
	if parent := strings.TrimSpace(fixtureGit(t, repoDir, "rev-parse", "main")); head != parent {
		t.Fatalf("new branch head = %s, want the parent head %s", head, parent)
	}
}

func TestReuseTaskWorktreeRefusesAMissingDirtyOrTakenWorktree(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	m, root, _ := testManager(t)
	repoDir := initRepo(t)
	const repoID = "r1"
	oldPath, err := m.CreateTaskWorktree(ctx, root, repoDir, repoID, "old", "main")
	if err != nil {
		t.Fatal(err)
	}

	if _, reuseErr := m.ReuseTaskWorktree(ctx, root, repoDir, repoID, "gone", "n1", "main"); errcode.CodeOf(reuseErr) != errcode.FailedPrecondition {
		t.Fatalf("missing worktree = %v, want failed_precondition", reuseErr)
	}
	writeFile(t, oldPath, "dirty.txt", "x\n")
	if _, reuseErr := m.ReuseTaskWorktree(ctx, root, repoDir, repoID, "old", "n2", "main"); errcode.CodeOf(reuseErr) != errcode.FailedPrecondition {
		t.Fatalf("dirty worktree = %v, want failed_precondition", reuseErr)
	}
	if err := os.Remove(filepath.Join(oldPath, "dirty.txt")); err != nil {
		t.Fatal(err)
	}
	fixtureGit(t, repoDir, "branch", "fugue/task/n3", "main")
	if _, reuseErr := m.ReuseTaskWorktree(ctx, root, repoDir, repoID, "old", "n3", "main"); errcode.CodeOf(reuseErr) != errcode.AlreadyExists {
		t.Fatalf("taken branch = %v, want already_exists", reuseErr)
	}
	if branch := strings.TrimSpace(fixtureGit(t, oldPath, "rev-parse", "--abbrev-ref", "HEAD")); branch != "fugue/task/old" {
		t.Fatalf("a refused reuse moved the worktree to %q", branch)
	}
}

func TestPruneRemovesTheSharedDirectoryOfAResumedFollowUp(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	m, root, clk := testManager(t)
	repoDir := initRepo(t)
	const repoID = "r1"
	oldPath, err := m.CreateTaskWorktree(ctx, root, repoDir, repoID, "old", "main")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := m.ReuseTaskWorktree(ctx, root, repoDir, repoID, "old", "new", "main"); err != nil {
		t.Fatal(err)
	}
	ended := clk.Now().Add(-2 * DefaultRetention)
	// The follow-up comes first on purpose: its own derived directory does not
	// exist, so its worktree is the shared one and its branch is checked out in it.
	if _, err := m.Prune(ctx, &PruneSpec{Root: root, RepoDir: repoDir, RepoID: repoID, Tasks: []PruneTask{
		{TaskID: "new", WorktreeDir: "old", TeamEndedAt: ended},
		{TaskID: "old", TeamEndedAt: ended},
	}}); err != nil {
		t.Fatalf("Prune: %v", err)
	}
	if _, statErr := os.Stat(oldPath); !os.IsNotExist(statErr) {
		t.Fatalf("shared worktree survived the prune: %v", statErr)
	}
	if out := strings.TrimSpace(fixtureGit(t, repoDir, "branch", "--list", "fugue/task/*")); out != "" {
		t.Fatalf("task branches survived the prune: %q", out)
	}
}
