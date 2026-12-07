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
