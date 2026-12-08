package gitops

import (
	"os"
	"path/filepath"
	"testing"
)

// TestWorkTreeTop pins the top-level query of the multi-repo root check
// (FUG-218): a repository root reports itself, a subdirectory reports the
// repository above it, and a plain directory is not a work tree.
func TestWorkTreeTop(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	m, _, _ := testManager(t)
	repo := initRepo(t)
	resolvedRepo, err := filepath.EvalSymlinks(repo)
	if err != nil {
		t.Fatalf("resolve repo: %v", err)
	}
	sub := filepath.Join(repo, "pkg")
	if mkErr := os.Mkdir(sub, 0o750); mkErr != nil {
		t.Fatalf("mkdir: %v", mkErr)
	}

	top, ok, err := m.WorkTreeTop(ctx, repo)
	if err != nil || !ok || top != resolvedRepo {
		t.Fatalf("repo root = (%q, %v, %v), want (%q, true, nil)", top, ok, err, resolvedRepo)
	}
	top, ok, err = m.WorkTreeTop(ctx, sub)
	if err != nil || !ok || top != resolvedRepo {
		t.Fatalf("subdirectory = (%q, %v, %v), want the repo root", top, ok, err)
	}
	_, ok, err = m.WorkTreeTop(ctx, t.TempDir())
	if err != nil || ok {
		t.Fatalf("plain directory = (%v, %v), want (false, nil)", ok, err)
	}
}

// testDefaultBranch is the branch initRepo checks out.
const testDefaultBranch = "main"

// TestCheckoutOf pins what a new session records (FUG-230): the branch of a
// main checkout with no worktree folder, the branch and folder of a linked
// worktree, no branch on a detached HEAD, and nothing outside a work tree.
func TestCheckoutOf(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	m, _, _ := testManager(t)
	repo := initRepo(t)

	got, err := m.CheckoutOf(ctx, repo)
	if err != nil || got != (Checkout{Branch: testDefaultBranch}) {
		t.Fatalf("main checkout = (%+v, %v), want branch main and no worktree", got, err)
	}

	linked := filepath.Join(t.TempDir(), "linked")
	fixtureGit(t, repo, "worktree", "add", "--quiet", "-b", "feature/x", linked)
	resolved, err := filepath.EvalSymlinks(linked)
	if err != nil {
		t.Fatalf("resolve worktree: %v", err)
	}
	got, err = m.CheckoutOf(ctx, linked)
	if err != nil || got.Branch != "feature/x" || got.Worktree != resolved {
		t.Fatalf("linked worktree = (%+v, %v), want feature/x at %q", got, err, resolved)
	}

	fixtureGit(t, repo, "checkout", "--quiet", "--detach")
	got, err = m.CheckoutOf(ctx, repo)
	if err != nil || got != (Checkout{}) {
		t.Fatalf("detached HEAD = (%+v, %v), want zero", got, err)
	}

	got, err = m.CheckoutOf(ctx, t.TempDir())
	if err != nil || got != (Checkout{}) {
		t.Fatalf("plain directory = (%+v, %v), want zero", got, err)
	}
}
