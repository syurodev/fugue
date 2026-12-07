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
