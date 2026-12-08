package gitops

import (
	"context"
	"fmt"
	"path/filepath"
	"strings"
)

// WorkTreeTop returns the canonical (symlink-resolved) top-level directory of
// the work tree that contains dir. ok is false when dir is not inside a work
// tree (not a repository, or a bare one); a git that cannot start or a
// cancelled context is an error. The caller compares the result with its own
// canonical path to learn whether dir is a top level (FUG-218).
func (m *Manager) WorkTreeTop(ctx context.Context, dir string) (string, bool, error) {
	res, err := m.exec(ctx, dir, "rev-parse", "--show-toplevel")
	if err != nil {
		return "", false, err
	}
	if res.ExitCode != 0 {
		return "", false, nil
	}
	top := strings.TrimSpace(res.Stdout)
	if top == "" {
		return "", false, nil
	}
	resolved, evalErr := filepath.EvalSymlinks(top)
	if evalErr != nil {
		return "", false, fmt.Errorf("gitops: resolve the work tree top level: %w", evalErr)
	}
	return resolved, true, nil
}

// Checkout is where a directory sits in git: the branch it has checked out
// and, for a linked worktree, the worktree's top-level folder.
type Checkout struct {
	// Branch is empty on a detached HEAD.
	Branch string
	// Worktree is the top-level folder when dir is in a linked worktree, and
	// empty for a main checkout.
	Worktree string
}

// CheckoutOf reads dir's branch and worktree with one git call. A directory
// outside a work tree is not an error: it returns the zero Checkout.
func (m *Manager) CheckoutOf(ctx context.Context, dir string) (Checkout, error) {
	res, err := m.exec(ctx, dir, "rev-parse", "--show-toplevel", "--git-dir", "--git-common-dir", "--abbrev-ref", "HEAD")
	if err != nil {
		return Checkout{}, err
	}
	lines := strings.Split(strings.TrimSpace(res.Stdout), "\n")
	const want = 4
	if res.ExitCode != 0 || len(lines) != want {
		return Checkout{}, nil
	}
	out := Checkout{}
	if lines[3] != "HEAD" {
		out.Branch = lines[3]
	}
	if absGitPath(dir, lines[1]) != absGitPath(dir, lines[2]) {
		out.Worktree = lines[0]
	}
	return out, nil
}

// absGitPath resolves a path git printed, which is relative to dir for a main
// checkout, so the git dir and the common dir compare equal there.
func absGitPath(dir, p string) string {
	if filepath.IsAbs(p) {
		return filepath.Clean(p)
	}
	return filepath.Join(dir, p)
}
