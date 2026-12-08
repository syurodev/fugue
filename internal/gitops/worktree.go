package gitops

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// undoWorktreeTimeout bounds best-effort cleanup after a failed or canceled
// worktree add so a wedged git invocation cannot block shutdown indefinitely.
const undoWorktreeTimeout = 5 * time.Second

// CreateTeamBranch creates the team branch fugue/team/<team-id> at base in the
// repository behind repoDir (orchestration §9). The branch is created without
// checking it out. An existing team branch is a typed error.
func (m *Manager) CreateTeamBranch(ctx context.Context, repoDir, teamID, base string) error {
	branch, err := TeamBranchName(teamID)
	if err != nil {
		return err
	}
	if err := ValidateRev(base); err != nil {
		return errcode.New(errcode.InvalidArgument, "gitops: invalid base commit")
	}
	return m.withRepoLock(ctx, repoDir, func() error {
		exists, existsErr := m.branchExists(ctx, repoDir, branch)
		if existsErr != nil {
			return existsErr
		}
		if exists {
			return errcode.New(errcode.AlreadyExists, "gitops: team branch already exists")
		}
		if _, runErr := m.run(ctx, repoDir, "branch", branch, base); runErr != nil {
			return runErr
		}
		return nil
	})
}

// CreateTaskWorktree creates the task branch fugue/task/<task-id> from
// parentBranch and checks it out in a worktree at
// <root>/worktrees/<repo-id>/<task-id> (orchestration §9). It returns the
// worktree path. The caller passes the data directory, which must be absolute
// and is resolved once for both the existence check and the worktree add. When
// the add fails after git created the branch, what this call made is removed
// so a retry starts clean; a pre-existing branch is never deleted.
func (m *Manager) CreateTaskWorktree(ctx context.Context, root, repoDir, repoID, taskID, parentBranch string) (string, error) {
	branch, err := TaskBranchName(taskID)
	if err != nil {
		return "", err
	}
	if err := ValidateRefName(parentBranch); err != nil {
		return "", errcode.New(errcode.InvalidArgument, "gitops: invalid parent branch")
	}
	root, rootErr := resolveRoot(root)
	if rootErr != nil {
		return "", rootErr
	}
	wtPath, pathErr := TaskWorktreePath(root, repoID, taskID)
	if pathErr != nil {
		return "", pathErr
	}
	lockErr := m.withRepoLock(ctx, repoDir, func() error {
		return m.addTaskWorktree(ctx, repoDir, wtPath, branch, parentBranch)
	})
	if lockErr != nil {
		return "", lockErr
	}
	return wtPath, nil
}

// addTaskWorktree is the lock-held body of CreateTaskWorktree.
func (m *Manager) addTaskWorktree(ctx context.Context, repoDir, wtPath, branch, parentBranch string) error {
	exists, existsErr := m.branchExists(ctx, repoDir, branch)
	if existsErr != nil {
		return existsErr
	}
	if exists {
		return errcode.New(errcode.AlreadyExists, "gitops: task branch already exists")
	}
	if _, statErr := os.Lstat(wtPath); statErr == nil {
		return errcode.New(errcode.AlreadyExists, "gitops: task worktree path already exists")
	}
	if mkdirErr := os.MkdirAll(filepath.Dir(wtPath), 0o700); mkdirErr != nil {
		return fmt.Errorf("gitops: create worktree parent directory: %w", mkdirErr)
	}
	if _, addErr := m.run(ctx, repoDir, "worktree", "add", "-b", branch, wtPath, parentBranch); addErr != nil {
		if undoErr := m.undoFailedWorktreeAdd(ctx, repoDir, wtPath, branch); undoErr != nil {
			return errors.Join(addErr, undoErr)
		}
		return addErr
	}
	return nil
}

// undoFailedWorktreeAdd removes the worktree and branch a failed worktree add
// may have left behind. The branch was verified absent under the repo lock
// before the add, so deleting it never touches a pre-existing one. Cleanup runs
// with WithoutCancel and a short timeout so canceling the add mid-flight still
// removes any half-made worktree or branch. Every step is best effort: the
// caller reports the original add failure alongside.
func (m *Manager) undoFailedWorktreeAdd(ctx context.Context, repoDir, wtPath, branch string) error {
	cleanupCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), undoWorktreeTimeout)
	defer cancel()

	var undoErrs []error
	if _, removeErr := m.run(cleanupCtx, repoDir, "worktree", "remove", "--force", wtPath); removeErr != nil {
		// The worktree directory may be missing or half-built; the admin
		// entry prune is what clears it either way.
		if _, pruneErr := m.run(cleanupCtx, repoDir, "worktree", "prune"); pruneErr != nil {
			undoErrs = append(undoErrs, pruneErr)
		}
	}
	if deleteErr := m.deleteBranch(cleanupCtx, repoDir, branch); deleteErr != nil {
		undoErrs = append(undoErrs, deleteErr)
	}
	return errors.Join(undoErrs...)
}

// RemoveTaskWorktree removes the worktree of a task and deletes its branch
// fugue/task/<task-id>. A worktree directory that is already gone is treated
// as stale (its admin entry is pruned) and a missing branch is not an error,
// so removal is idempotent for cleanup paths.
func (m *Manager) RemoveTaskWorktree(ctx context.Context, repoDir, root, repoID, taskID string) error {
	branch, err := TaskBranchName(taskID)
	if err != nil {
		return err
	}
	root, rootErr := resolveRoot(root)
	if rootErr != nil {
		return rootErr
	}
	wtPath, pathErr := TaskWorktreePath(root, repoID, taskID)
	if pathErr != nil {
		return pathErr
	}
	return m.withRepoLock(ctx, repoDir, func() error {
		if _, statErr := os.Lstat(wtPath); statErr == nil {
			if _, rmErr := m.run(ctx, repoDir, "worktree", "remove", "--force", wtPath); rmErr != nil {
				return rmErr
			}
		}
		if _, pruneErr := m.run(ctx, repoDir, "worktree", "prune"); pruneErr != nil {
			return pruneErr
		}
		return m.deleteBranch(ctx, repoDir, branch)
	})
}

// branchExists reports whether a local branch exists in repoDir.
func (m *Manager) branchExists(ctx context.Context, repoDir, branch string) (bool, error) {
	res, err := m.exec(ctx, repoDir, "rev-parse", "--verify", "--quiet", "refs/heads/"+branch)
	if err != nil {
		return false, err
	}
	switch res.ExitCode {
	case 0:
		return true, nil
	case 1, 128:
		return false, nil
	default:
		return false, m.gitFailure("rev-parse", res)
	}
}

// deleteBranch deletes a local branch. A missing branch is not an error so
// cleanup paths stay idempotent.
func (m *Manager) deleteBranch(ctx context.Context, repoDir, branch string) error {
	_, err := m.deleteBranchStatus(ctx, repoDir, branch)
	return err
}

func (m *Manager) deleteBranchStatus(ctx context.Context, repoDir, branch string) (bool, error) {
	res, err := m.exec(ctx, repoDir, "branch", "-D", branch)
	if err != nil {
		return false, err
	}
	if res.ExitCode == 0 {
		return true, nil
	}
	if classify(res.Stderr) != failureMissingRef {
		return false, m.gitFailure("branch", res)
	}
	return false, nil
}

// worktreeListRows returns the worktree paths git knows about.
func (m *Manager) worktreeListRows(ctx context.Context, repoDir string) ([]string, error) {
	out, err := m.run(ctx, repoDir, "worktree", "list", "--porcelain")
	if err != nil {
		return nil, err
	}
	var rows []string
	for line := range strings.SplitSeq(out, "\n") {
		if path, ok := strings.CutPrefix(line, "worktree "); ok {
			rows = append(rows, strings.TrimSpace(path))
		}
	}
	return rows, nil
}

// ReuseTaskWorktree makes the branch fugue/task/<new-task-id> from
// parentBranch and checks it out in the worktree directory of an earlier task
// (<root>/worktrees/<repo-id>/<dir-id>), so a follow-up continues in the same
// directory a vendor session is bound to (orchestration §5.5). It runs under the
// repository lock. The directory must still exist and be clean, and the new
// branch must not exist; nothing is changed otherwise. It returns the
// worktree path.
func (m *Manager) ReuseTaskWorktree(ctx context.Context, root, repoDir, repoID, dirID, newTaskID, parentBranch string) (string, error) {
	branch, err := TaskBranchName(newTaskID)
	if err != nil {
		return "", err
	}
	if err := ValidateRefName(parentBranch); err != nil {
		return "", errcode.New(errcode.InvalidArgument, "gitops: invalid parent branch")
	}
	root, rootErr := resolveRoot(root)
	if rootErr != nil {
		return "", rootErr
	}
	wtPath, pathErr := TaskWorktreePath(root, repoID, dirID)
	if pathErr != nil {
		return "", pathErr
	}
	lockErr := m.withRepoLock(ctx, repoDir, func() error {
		if _, statErr := os.Lstat(wtPath); statErr != nil {
			return errcode.New(errcode.FailedPrecondition, "gitops: task worktree is missing")
		}
		st, statusErr := m.WorktreeStatus(ctx, wtPath)
		if statusErr != nil {
			return statusErr
		}
		if st.Dirty {
			return errcode.New(errcode.FailedPrecondition, "gitops: task worktree has uncommitted changes")
		}
		exists, existsErr := m.branchExists(ctx, repoDir, branch)
		if existsErr != nil {
			return existsErr
		}
		if exists {
			return errcode.New(errcode.AlreadyExists, "gitops: task branch already exists")
		}
		_, runErr := m.run(ctx, wtPath, "checkout", "-b", branch, parentBranch)
		return runErr
	})
	if lockErr != nil {
		return "", lockErr
	}
	return wtPath, nil
}

// maxLocalBranches bounds LocalBranches so a repository with thousands of
// branches cannot flood a card or an error text.
const maxLocalBranches = 200

// reservedBranchPrefix marks the branches Fugue creates for teams and tasks;
// they are never offered as a team base.
const reservedBranchPrefix = "fugue/"

// IsReservedBranch reports whether name is inside the namespace Fugue creates
// its own team and task branches in.
func IsReservedBranch(name string) bool {
	return strings.HasPrefix(name, reservedBranchPrefix)
}

// LocalBranches lists the local branches of the repository behind repoDir that
// can serve as a team base: names that pass ValidateRefName and sit outside
// the namespace Fugue creates its own team and task branches in, sorted by git
// and capped at maxLocalBranches.
func (m *Manager) LocalBranches(ctx context.Context, repoDir string) ([]string, error) {
	out, err := m.run(ctx, repoDir, "for-each-ref", "--format=%(refname:short)", "refs/heads")
	if err != nil {
		return nil, err
	}
	var names []string
	for name := range strings.SplitSeq(out, "\n") {
		name = strings.TrimSpace(name)
		if name == "" || IsReservedBranch(name) || ValidateRefName(name) != nil {
			continue
		}
		if names = append(names, name); len(names) >= maxLocalBranches {
			break
		}
	}
	return names, nil
}
