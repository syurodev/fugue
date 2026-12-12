package app

// Multi-repository workspace roots (Q-119, FUG-218). A task may name the
// repository it works in, relative to the session's workspace root. The
// propose, decide and start paths all resolve it here, with canonical real
// paths: anything that leaves the root after symlinks are resolved, or that is
// not a work tree's top level, is refused. Directory names and repo values are
// untrusted text: only fixed phrases and sanitised names reach an error.

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"unicode"

	"github.com/syurodev/fugue/internal/gitops"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	// maxRepoListNames bounds the repository names an error lists.
	maxRepoListNames = 50
	// maxRepoChoiceNames bounds the repository names the proposal card offers.
	// It is a bound, not a design limit: a root of a few hundred repositories
	// is fully pickable, and one git call per name is the cost of a cache miss.
	maxRepoChoiceNames = 500
	// maxRepoScanEntries bounds the directory entries the listing inspects.
	maxRepoScanEntries = 1000
	// maxRepoNameRunes bounds one listed name; longer names are skipped, not cut,
	// because a cut name would not be usable as a repo value.
	maxRepoNameRunes = 64
	// maxMissingRepoTasks bounds the task numbers an error lists.
	maxMissingRepoTasks = 10
	// codeRepoNotFound leads the refusal of a repository pick the host cannot
	// map to a repository it found, so the card and the lead can tell why.
	codeRepoNotFound = "repo_not_found"
)

// inRoot resolves repo under root with symlinks followed and reports whether
// the result is a strict descendant of the root. The root is resolved too, so a
// root that sits behind a symlink (macOS keeps temp and home folders under
// /var, a link) compares canonical to canonical instead of looking like an
// escape.
func inRoot(root, repo string) (string, bool) {
	canonRoot, err := filepath.EvalSymlinks(root)
	if err != nil {
		return "", false
	}
	resolved, err := filepath.EvalSymlinks(filepath.Join(canonRoot, filepath.FromSlash(repo)))
	if err != nil {
		return "", false
	}
	rel, err := filepath.Rel(canonRoot, resolved)
	if err != nil || rel == "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return "", false
	}
	return resolved, true
}

// repoDirOf derives the directory of a task's repository without asking git:
// the canonical root for an empty repo, else the resolved directory under the
// root. The path-derivation sites (wake, diff, recovery) use it; the start
// path adds the git check.
func repoDirOf(root, repo string) (string, error) {
	if repo == "" {
		return root, nil
	}
	dir, ok := inRoot(root, repo)
	if !ok {
		return "", errcode.New(errcode.FailedPrecondition, "the task repository is not inside the workspace root")
	}
	return dir, nil
}

// usableRepoDir resolves repo under root and reports whether it is a work
// tree's own top level inside the root. An error means git itself failed.
func usableRepoDir(ctx context.Context, git *gitops.Manager, root, repo string) (string, bool, error) {
	dir, ok := inRoot(root, repo)
	if !ok {
		return "", false, nil
	}
	top, isTree, err := git.WorkTreeTop(ctx, dir)
	if err != nil {
		return "", false, boundaryError("check the task repository", err)
	}
	return dir, isTree && top == dir, nil
}

// taskRepoDir derives the repository directory of one task from its sealed
// spec; a task without a repo works in the root.
func taskRepoDir(ctx context.Context, store *vendorstore.Store, root, teamID, taskID string) (string, error) {
	repo, err := taskRepoName(ctx, store, teamID, taskID)
	if err != nil {
		return "", err
	}
	return repoDirOf(root, repo)
}

// taskRepoName reads the repo a task's sealed spec names; empty is the root.
func taskRepoName(ctx context.Context, store *vendorstore.Store, teamID, taskID string) (string, error) {
	raw, err := store.OpenTaskSpec(ctx, teamID, taskID)
	if err != nil {
		return "", boundaryError("open the task spec", err)
	}
	var spec teams.ProtectedTaskContent
	if decodeErr := json.Unmarshal(raw, &spec); decodeErr != nil {
		return "", errcode.Wrap(errcode.Internal, "decode the task spec", decodeErr)
	}
	return spec.Repo, nil
}

// repoDemands splits the tasks that need a repository: starting tasks (manager
// and member) that name none, and every task that names one. Values are task
// positions, which are safe to quote.
func repoDemands(tasks []teams.ProposedTask) (missing, named []int) {
	for i := range tasks {
		switch {
		case tasks[i].Repo != "":
			named = append(named, i)
		case tasks[i].TeamRole == teams.RoleTeamManager || tasks[i].TeamRole == teams.RoleMember:
			missing = append(missing, i)
		}
	}
	return missing, named
}

// checkTaskRepos validates the repositories of a proposed or edited plan
// before anything is created. A host without git skips it; the start path
// then fails closed with its own reason.
func (s *TeamProposalService) checkTaskRepos(ctx context.Context, snap *vendorstore.Session, tasks []teams.ProposedTask) error {
	missing, named := repoDemands(tasks)
	if s.git == nil || len(missing)+len(named) == 0 {
		return nil
	}
	root, err := s.workspaces.SelectSessionCwd(ctx, snap.WorkspaceID, snap.WorkspaceRoot)
	if err != nil {
		return boundaryError("resolve the workspace root", err)
	}
	for _, i := range named {
		_, usable, checkErr := usableRepoDir(ctx, s.git, root, tasks[i].Repo)
		if checkErr != nil {
			return checkErr
		}
		if !usable {
			return errcode.New(errcode.InvalidArgument, "task "+strconv.Itoa(i+1)+" names a repo that is not a git work tree top level inside the workspace root")
		}
	}
	if len(missing) == 0 {
		return nil
	}
	if _, isTree, topErr := s.git.WorkTreeTop(ctx, root); topErr != nil {
		return boundaryError("check the workspace root", topErr)
	} else if isTree {
		return nil
	}
	return errcode.New(errcode.InvalidArgument, noRepoMessage(missing, listRepos(ctx, s.git, root)))
}

// noRepoMessage is the answer to a proposal that leaves tasks without a repo
// under a root that is not a repository: fixed text, task numbers and the
// sanitised names found. It is data for the proposing model, not instruction.
func noRepoMessage(missing []int, names []string) string {
	nums := make([]string, 0, min(len(missing), maxMissingRepoTasks))
	for _, i := range missing[:min(len(missing), maxMissingRepoTasks)] {
		nums = append(nums, strconv.Itoa(i+1))
	}
	msg := "the workspace root is not a git repository, so every task needs a repo; tasks without one: " + strings.Join(nums, ", ")
	if len(names) == 0 {
		return msg + ". No repositories were found directly under the root."
	}
	return msg + ". Repositories directly under the root (names only): " + strings.Join(names, ", ")
}

// listRepos names the repositories one level under root for the lead's error:
// at most maxRepoListNames (FUG-218).
func listRepos(ctx context.Context, git *gitops.Manager, root string) []string {
	return scanRepos(ctx, git, root, maxRepoListNames)
}

// scanRepos names the repositories one level under root: top levels only, at
// most limit names that pass safeRepoName. A .git entry is the cheap
// pre-filter; git confirms each candidate.
func scanRepos(ctx context.Context, git *gitops.Manager, root string, limit int) []string {
	entries, err := os.ReadDir(root)
	if err != nil {
		return nil
	}
	var names []string
	for i := range entries {
		if i >= maxRepoScanEntries || len(names) >= limit || ctx.Err() != nil {
			break
		}
		if name := entries[i].Name(); isRepoEntry(ctx, git, root, name) {
			names = append(names, name)
		}
	}
	return names
}

// discoverRepo maps name back to a repository the host finds directly under
// root. The name is only compared with the host's own directory listing and
// the matching entry is what gets joined, so a client string that is not an
// entry name ("..", "a/b", an absolute path, empty) never reaches a path. It
// is not capped by the card's list: any repository under root can be picked.
func discoverRepo(ctx context.Context, git *gitops.Manager, root, name string) (string, bool) {
	if !safeRepoName(name) {
		return "", false
	}
	entries, err := os.ReadDir(root)
	if err != nil {
		return "", false
	}
	for i := range entries {
		if entries[i].Name() == name {
			return name, isRepoEntry(ctx, git, root, entries[i].Name())
		}
	}
	return "", false
}

// isRepoEntry reports whether the directory entry name of root is a safe
// name and a work tree's own top level. name must come from a directory
// listing, never from a client.
func isRepoEntry(ctx context.Context, git *gitops.Manager, root, name string) bool {
	if !safeRepoName(name) {
		return false
	}
	if _, statErr := os.Lstat(filepath.Join(root, name, ".git")); statErr != nil {
		return false
	}
	_, usable, checkErr := usableRepoDir(ctx, git, root, name)
	return checkErr == nil && usable
}

// safeRepoName admits short names made of letters, digits and a few
// punctuation marks, so a directory name cannot smuggle control characters or
// instruction-like text into an error the model reads.
func safeRepoName(name string) bool {
	if name == "" || strings.HasPrefix(name, ".") || len([]rune(name)) > maxRepoNameRunes {
		return false
	}
	for _, r := range name {
		if !unicode.IsLetter(r) && !unicode.IsDigit(r) && !strings.ContainsRune("._-+@", r) {
			return false
		}
	}
	return true
}

// populateRepoChoices fills the card's repository picker for a proposed team:
// when the lead session's root is not a repository, every agent must name one,
// and these are the names the host found under it (FUG-220). The scan runs one
// git call per name, so reads share a short-lived cache; approve validates
// fresh. A failure leaves the picker off; the card then behaves as before and
// the host still refuses an unusable plan on approve.
func (s *TasksService) populateRepoChoices(ctx context.Context, view *TeamView, rec *vendorstore.TeamRecord) {
	if s.git == nil || s.workspaces == nil {
		return
	}
	lead, err := s.store.Snapshot(ctx, rec.SessionID)
	if err != nil {
		return
	}
	root, err := s.workspaces.SelectSessionCwd(ctx, lead.WorkspaceID, lead.WorkspaceRoot)
	if err != nil {
		return
	}
	required, names, ok := s.repoCache.get(s.clk, root, func() (bool, []string, bool) {
		if _, isTree, topErr := s.git.WorkTreeTop(ctx, root); topErr != nil || isTree {
			return false, nil, topErr == nil
		}
		return true, scanRepos(ctx, s.git, root, maxRepoChoiceNames), true
	})
	if ok && required {
		view.RepoRequired, view.Repos = true, names
	}
}

// checkRepoPicks maps every repository name an edit document sets back to a
// repository the host itself found under the root. The name is untrusted: it
// is only compared with the discovered names and never joined into a path, so
// "..", "a/b", an absolute path or an empty name cannot match.
func (s *TeamProposalService) checkRepoPicks(ctx context.Context, sessionID string, edit *teams.EditSet) error {
	picks := make([]string, 0, len(edit.TaskRepos)+len(edit.AddTasks))
	for i := range edit.TaskRepos {
		picks = append(picks, edit.TaskRepos[i].Repo)
	}
	for i := range edit.AddTasks {
		if edit.AddTasks[i].Repo != "" {
			picks = append(picks, edit.AddTasks[i].Repo)
		}
	}
	if len(picks) == 0 {
		return nil
	}
	if s.git == nil {
		return errcode.New(errcode.FailedPrecondition, codeRepoNotFound+": git is not available on this host")
	}
	snap, err := s.store.Snapshot(ctx, sessionID)
	if err != nil {
		return boundaryError("read the proposing session", err)
	}
	root, err := s.workspaces.SelectSessionCwd(ctx, snap.WorkspaceID, snap.WorkspaceRoot)
	if err != nil {
		return boundaryError("resolve the workspace root", err)
	}
	for _, pick := range picks {
		if _, found := discoverRepo(ctx, s.git, root, pick); !found {
			return errcode.New(errcode.InvalidArgument, codeRepoNotFound+": an edit names a repository the host did not find under the workspace root")
		}
	}
	return nil
}

// prepareAmendRepos applies the repo rules to the tasks an amend adds: the
// shape check, inheritance (from the added tasks, or from the existing parent
// the amend hangs them under) and the up-front repository check.
func (s *TeamProposalService) prepareAmendRepos(ctx context.Context, snap *vendorstore.Session, args *AmendArgs) error {
	if len(args.AddTasks) == 0 {
		return nil
	}
	for i := range args.AddTasks {
		if err := teams.ValidateRepoPath(args.AddTasks[i].Repo); err != nil {
			return errcode.Wrap(errcode.InvalidArgument, "the amendment does not satisfy the team rules", err)
		}
	}
	s.inheritExistingRepos(ctx, args)
	teams.InheritRepos(args.AddTasks)
	return s.checkTaskRepos(ctx, snap, args.AddTasks)
}

// inheritExistingRepos gives an added task without a repo the repo of the
// existing task it hangs under; a parent that cannot be read leaves it empty.
func (s *TeamProposalService) inheritExistingRepos(ctx context.Context, args *AmendArgs) {
	added := make(map[string]struct{}, len(args.AddTasks))
	for i := range args.AddTasks {
		added[args.AddTasks[i].ID] = struct{}{}
	}
	for i := range args.AddTasks {
		t := &args.AddTasks[i]
		if _, inSet := added[t.ParentTaskID]; t.Repo != "" || t.ParentTaskID == "" || inSet {
			continue
		}
		if content, err := s.openTaskContent(ctx, args.TeamID, durableTaskID(args.TeamID, t.ParentTaskID)); err == nil {
			t.Repo = content.Repo
		}
	}
}

// checkEditedRepos re-checks the repositories of a plan the user edited on the
// card: tasks the user added inherit like proposed ones, and a plan the root
// cannot serve is refused while the card stays answerable.
func (s *TeamProposalService) checkEditedRepos(ctx context.Context, sessionID string, edited *teams.ProposalInput) error {
	teams.InheritRepos(edited.Tasks)
	snap, err := s.store.Snapshot(ctx, sessionID)
	if err != nil {
		return boundaryError("read the proposing session", err)
	}
	return s.checkTaskRepos(ctx, &snap, edited.Tasks)
}

// taskRepoDir returns the directory the task's worktree branches from: the
// root itself when the task names no repo (exactly as before multi-repo roots),
// else the resolved repo directory. A non-empty code is the failure.
func (d *teamDispatcher) taskRepoDir(ctx context.Context, root, repo string) (string, string) {
	if repo == "" {
		if _, isTree, err := d.deps.Git.WorkTreeTop(ctx, root); err != nil {
			return "", worktreeFailure(ctx, err)
		} else if !isTree {
			return "", failRootNotRepo
		}
		return root, ""
	}
	dir, usable, err := usableRepoDir(ctx, d.deps.Git, root, repo)
	if err != nil {
		return "", worktreeFailure(ctx, err)
	}
	if !usable {
		return "", failRepoInvalid
	}
	return dir, ""
}

// bindingOfSession returns the team, task and worktree directory name a
// detached session resumes in: the newest task bound to it, whose worktree a
// resumed follow-up reuses (§5.5), else the session's own task.
func bindingOfSession(ctx context.Context, store *vendorstore.Store, session *vendorstore.Session) (teamID, taskID, dirID string) {
	if task, found, err := store.TaskForSession(ctx, session.ID); err == nil && found {
		return task.TeamID, task.TaskID, worktreeDirID(&task)
	}
	return session.TeamID, session.TaskID, gitTaskID(session.TaskID)
}

// resumedWorktreePath derives, host-side, the worktree of a detached task
// session under the data directory (Q-119): its repository under the root, then
// the worktree directory the task owns.
func resumedWorktreePath(ctx context.Context, store *vendorstore.Store, dataDir, root string, session *vendorstore.Session) (string, error) {
	teamID, taskID, dirID := bindingOfSession(ctx, store, session)
	repoDir, err := taskRepoDir(ctx, store, root, teamID, taskID)
	if err != nil {
		return "", err
	}
	path, err := gitops.TaskWorktreePath(dataDir, repoIDFor(repoDir), dirID)
	if err != nil {
		return "", boundaryError("derive the resumed session worktree path", err)
	}
	return path, nil
}

// leadTaskRepoDir resolves the lead session's workspace root and then the
// repository the task works in under it.
func leadTaskRepoDir(ctx context.Context, store *vendorstore.Store, roots rootResolver, lead *vendorstore.Session, task *vendorstore.TaskRecord) (string, error) {
	root, err := roots.SelectSessionCwd(ctx, lead.WorkspaceID, lead.WorkspaceRoot)
	if err != nil {
		return "", boundaryError("resolve workspace root", err)
	}
	return taskRepoDir(ctx, store, root, task.TeamID, task.TaskID)
}
