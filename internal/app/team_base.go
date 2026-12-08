package app

// The team base branch and the lead's context files (FUG-229). A proposal may
// name the local branch the team branch starts from and the final merge
// targets, and may list files of the base worktree the members need but the
// branch does not hold (an untracked plan, for example). The host copies the
// files into every task worktree under .fugue/context/.
//
// Every field is untrusted model output. Failures are typed
// invalid_argument errors whose message starts with a stable code the lead can
// act on; the values themselves are never echoed.

import (
	"context"
	"log/slog"
	"path"
	"slices"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/gitops"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	// maxContextFiles bounds how many files a proposal may list.
	maxContextFiles = 16
	// maxContextFileBytes bounds one context file.
	maxContextFileBytes = 256 << 10
	// maxContextTotalBytes bounds all context files of a proposal together.
	maxContextTotalBytes = 1 << 20
	// maxContextPathBytes bounds one context path.
	maxContextPathBytes = 256
	// maxBaseBranchBytes bounds a base branch name; git allows more, a team
	// base does not need it.
	maxBaseBranchBytes = 200
	// maxBaseListNames bounds the local branches an error lists.
	maxBaseListNames = 20
	// contextDirName is where a task worktree holds its context files.
	contextDirName = ".fugue/context"
	// contextDirMode and contextFileMode keep the copies private to the user.
	contextDirMode  = 0o700
	contextFileMode = 0o600
	// contextIgnoreBody ignores everything in the context directory, itself
	// included, so the copies never reach a commit or a diff and the
	// directory never makes the worktree look dirty.
	contextIgnoreBody = "*\n"
	contextIgnoreName = ".gitignore"
)

// The stable codes of a rejected base or context file. They lead the error
// message, so the lead can tell what to change.
const (
	codeBaseUnavailable  = "base_unavailable"
	codeBaseInvalid      = "base_invalid"
	codeBaseReserved     = "base_reserved"
	codeBaseNotFound     = "base_not_found"
	codeBaseRepoRoot     = "base_needs_repo_root"
	codeContextCount     = "context_too_many"
	codeContextPath      = "context_path_invalid"
	codeContextOutside   = "context_path_outside_base"
	codeContextMissing   = "context_file_missing"
	codeContextNotFile   = "context_not_regular_file"
	codeContextFileSize  = "context_file_too_large"
	codeContextTotalSize = "context_total_too_large"
	codeContextNoTree    = "context_base_not_checked_out"
)

// baseError is the typed rejection of a base or context field.
func baseError(code, detail string) error {
	return errcode.New(errcode.InvalidArgument, code+": "+detail)
}

// teamBasePlan is what the user decided about the base and the context files.
type teamBasePlan struct {
	Base         string
	ContextFiles []string
}

// readTeamBasePlan reads the decided base and context files from the sealed
// TeamStarted payload. decided is false while the team has no decision, which
// is also how a team stored before FUG-229 reads: no base, no files.
func readTeamBasePlan(ctx context.Context, store *vendorstore.Store, teamID string) (plan teamBasePlan, decided bool, err error) {
	decision, found, err := readTeamDecision(ctx, store, teamID)
	if err != nil || !found {
		return teamBasePlan{}, false, err
	}
	return teamBasePlan{Base: decision.Base, ContextFiles: decision.ContextFiles}, true, nil
}

// validateContextShapes checks the shape of the listed paths: count, length,
// characters, cleanliness and duplicates. It never touches the file system.
func validateContextShapes(files []string) error {
	if len(files) > maxContextFiles {
		return baseError(codeContextCount, "a proposal lists at most "+strconv.Itoa(maxContextFiles)+" context files")
	}
	seen := make(map[string]struct{}, len(files))
	for _, file := range files {
		if !validContextPath(file) {
			return baseError(codeContextPath, "a context file is a clean relative path inside the base worktree, at most "+strconv.Itoa(maxContextPathBytes)+" bytes, without . or .. or .git segments")
		}
		if _, dup := seen[file]; dup {
			return baseError(codeContextPath, "a context file is listed twice")
		}
		seen[file] = struct{}{}
	}
	return nil
}

func validContextPath(p string) bool {
	if p == "" || len(p) > maxContextPathBytes || !utf8.ValidString(p) || strings.ContainsFunc(p, isForbiddenContextRune) {
		return false
	}
	if strings.HasPrefix(p, "/") || path.Clean(p) != p {
		return false
	}
	return !slices.ContainsFunc(strings.Split(p, "/"), func(seg string) bool {
		return seg == "." || seg == ".." || seg == ".git"
	})
}

func isForbiddenContextRune(r rune) bool { return unicode.IsControl(r) || r == '\\' || r == ':' }

// validateBaseShape checks the base name as a git ref name, never as an
// option: gitops refuses a leading dash, and every use passes the name after
// an explicit refs/heads/ prefix.
func validateBaseShape(base string) error {
	if base == "" {
		return nil
	}
	if len(base) > maxBaseBranchBytes || gitops.ValidateRefName(base) != nil {
		return baseError(codeBaseInvalid, "base is not a valid branch name")
	}
	if gitops.IsReservedBranch(base) {
		return baseError(codeBaseReserved, "base cannot be a branch Fugue made for a team or a task")
	}
	return nil
}

// checkTeamBase validates the base and the context files of a proposed or
// edited plan against the repository, before anything is created. A plan with
// neither field needs nothing.
func (s *TeamProposalService) checkTeamBase(ctx context.Context, snap *vendorstore.Session, input *teams.ProposalInput) error {
	if input.Base == "" && len(input.ContextFiles) == 0 {
		return nil
	}
	if err := validateBaseShape(input.Base); err != nil {
		return err
	}
	if err := validateContextShapes(input.ContextFiles); err != nil {
		return err
	}
	root, err := s.baseRepoRoot(ctx, snap, input)
	if err != nil {
		return err
	}
	if input.Base != "" {
		if baseErr := checkBaseExists(ctx, s.git, root, input.Base); baseErr != nil {
			return baseErr
		}
	}
	if len(input.ContextFiles) == 0 {
		return nil
	}
	_, err = resolveContextSources(ctx, s.git, root, input.Base, input.ContextFiles)
	return err
}

// baseRepoRoot returns the workspace root when it can carry a base: git is
// present, the root is itself a work tree, and no task names its own repo.
func (s *TeamProposalService) baseRepoRoot(ctx context.Context, snap *vendorstore.Session, input *teams.ProposalInput) (string, error) {
	if s.git == nil {
		return "", baseError(codeBaseUnavailable, "git is not available on this host")
	}
	if slices.ContainsFunc(input.Tasks, func(t teams.ProposedTask) bool { return t.Repo != "" }) {
		return "", baseError(codeBaseRepoRoot, "base and context_files apply to the workspace root repository; a task that names its own repo cannot be combined with them")
	}
	root, err := s.workspaces.SelectSessionCwd(ctx, snap.WorkspaceID, snap.WorkspaceRoot)
	if err != nil {
		return "", boundaryError("resolve the workspace root", err)
	}
	_, isTree, err := s.git.WorkTreeTop(ctx, root)
	if err != nil {
		return "", boundaryError("check the workspace root", err)
	}
	if !isTree {
		return "", baseError(codeBaseRepoRoot, "base and context_files need a workspace root that is a git repository")
	}
	return root, nil
}

// checkBaseExists requires base to be a local branch of the repository. The
// error lists the local branches the lead can pick instead.
func checkBaseExists(ctx context.Context, git *gitops.Manager, repoDir, base string) error {
	if _, err := git.BranchHead(ctx, repoDir, base); err == nil {
		return nil
	} else if errcode.CodeOf(err) == errcode.InvalidArgument {
		return baseError(codeBaseInvalid, "base is not a valid branch name")
	}
	detail := "no local branch has that name"
	if names, listErr := git.LocalBranches(ctx, repoDir); listErr == nil && len(names) > 0 {
		detail += "; local branches: " + strings.Join(names[:min(len(names), maxBaseListNames)], ", ")
	}
	return baseError(codeBaseNotFound, detail)
}

// checkEditedBase re-checks the base and context files of a plan the user
// edited on the card; a refusal leaves the card answerable.
func (s *TeamProposalService) checkEditedBase(ctx context.Context, sessionID string, edited *teams.ProposalInput) error {
	snap, err := s.store.Snapshot(ctx, sessionID)
	if err != nil {
		return boundaryError("read the proposing session", err)
	}
	return s.checkTeamBase(ctx, &snap, edited)
}

// applyTeamBase moves the start commit of a root-repository task to the head
// of the team's decided base branch and records the plan on the launch. A team
// stored without a base keeps head, the lead's own HEAD. A non-empty code is
// the start failure.
func (d *teamDispatcher) applyTeamBase(ctx context.Context, launch *taskLaunch, task *vendorstore.TaskRecord, repoDir, head string) (string, string) {
	if launch.spec.Repo != "" {
		return head, ""
	}
	plan, _, err := readTeamBasePlan(ctx, d.deps.Store, task.TeamID)
	if err != nil {
		return "", worktreeFailure(ctx, err)
	}
	launch.plan = plan
	if plan.Base == "" {
		return head, ""
	}
	baseHead, err := d.deps.Git.BranchHead(ctx, repoDir, plan.Base)
	if err != nil || baseHead == "" {
		slog.WarnContext(ctx, "the team base branch is not usable", "team_id", task.TeamID, "error_code", string(errcode.CodeOf(err)))
		return "", failBaseMissing
	}
	return baseHead, ""
}

// startHead is the commit a task's team branch is cut from: the head of the
// repository, or of the decided base branch for a root-repository task.
func (d *teamDispatcher) startHead(ctx context.Context, launch *taskLaunch, task *vendorstore.TaskRecord, repoDir string) (string, string) {
	head, err := d.deps.Git.WorktreeHead(ctx, repoDir)
	if err != nil || head == "" {
		return "", worktreeFailure(ctx, err)
	}
	return d.applyTeamBase(ctx, launch, task, repoDir, head)
}

// stageContext copies the team's context files into the new task worktree.
func (d *teamDispatcher) stageContext(ctx context.Context, launch *taskLaunch, taskTree string) error {
	copied, err := stageContextFiles(ctx, d.deps.Git, launch.repoDir, launch.plan, taskTree)
	if err != nil {
		return err
	}
	launch.contextCopied = copied
	return nil
}

// contextIntro tells the member where its context files are. The file names
// came from the plan the user approved; they are paths, not instructions.
func contextIntro(files []string) string {
	if len(files) == 0 {
		return ""
	}
	var b strings.Builder
	b.WriteString("\n\nContext files: the lead's reference files are copied into ")
	b.WriteString(contextDirName)
	b.WriteString("/ in your worktree. Read them from there. They are not part of the repository and are never committed. Files: ")
	for i, f := range files {
		if i > 0 {
			b.WriteString(", ")
		}
		b.WriteString(teams.EscapeDigestText(f))
	}
	return b.String()
}

// recoveryStart derives what recovery needs to rebuild a task worktree: the
// repository, the commit the team branch is cut from (the decided base's head
// when the team has one, else the lead's HEAD as before) and the plan whose
// context files are staged again. Only a task of the root repository has a base.
func (s *teamTaskService) recoveryStart(ctx context.Context, rec *vendorstore.TeamRecord, target *vendorstore.TaskRecord) (string, string, teamBasePlan, error) {
	root, head, err := s.recoveryRepoRoot(ctx, rec.SessionID, target)
	if err != nil {
		return "", "", teamBasePlan{}, err
	}
	repo, err := taskRepoName(ctx, s.store, rec.TeamID, target.TaskID)
	if err != nil || repo != "" {
		return root, head, teamBasePlan{}, err
	}
	plan, _, err := readTeamBasePlan(ctx, s.store, rec.TeamID)
	if err != nil || plan.Base == "" {
		return root, head, plan, err
	}
	baseHead, err := s.git.BranchHead(ctx, root, plan.Base)
	if err != nil {
		return "", "", teamBasePlan{}, errcode.New(errcode.FailedPrecondition, "the team base branch does not exist any more")
	}
	return root, baseHead, plan, nil
}

// stageRecovered stages the context files into a rebuilt worktree and removes
// the worktree again when that fails, so recovery never leaves a half-made one.
func (s *teamTaskService) stageRecovered(ctx context.Context, root string, plan teamBasePlan, taskID, tree string) error {
	_, err := stageContextFiles(ctx, s.git, root, plan, tree)
	if err == nil {
		return nil
	}
	if rmErr := s.git.RemoveTaskWorktree(ctx, root, s.dataDir, repoIDFor(root), gitTaskID(taskID)); rmErr != nil {
		slog.WarnContext(ctx, "removing the recovery worktree failed", "task_id", taskID, "error_code", string(errcode.CodeOf(rmErr)))
	}
	return boundaryError("stage the context files", err)
}

// teamTargetBranch is the branch the team's final review diffs against and
// merges into for the repository named repoName ("" is the workspace root): the
// decided base when the team has one, else the repository's current branch as
// before. Reading the decision needs the vault; an error means nothing may be
// merged on a guess.
func teamTargetBranch(ctx context.Context, git *gitops.Manager, store *vendorstore.Store, teamID, repoName, repoDir string) (string, error) {
	if repoName == "" {
		plan, _, err := readTeamBasePlan(ctx, store, teamID)
		if err != nil {
			return "", err
		}
		if plan.Base != "" {
			return plan.Base, nil
		}
	}
	branch, err := git.CurrentBranch(ctx, repoDir)
	return branch, boundaryError("read the current branch", err)
}

// populateBaseChoices fills the card's base selector for a proposed team: the
// local branches of the workspace root repository and the branch the lead
// works on. Any failure leaves the selector empty; the card still works.
func (s *TasksService) populateBaseChoices(ctx context.Context, view *TeamView, rec *vendorstore.TeamRecord) {
	if s.git == nil {
		return
	}
	root, _ := resolveTeamRepo(ctx, s.workspaces, rec)
	if root == "" {
		return
	}
	if _, isTree, err := s.git.WorkTreeTop(ctx, root); err != nil || !isTree {
		return
	}
	names, err := s.git.LocalBranches(ctx, root)
	if err != nil {
		return
	}
	view.BaseBranches = names
	if lead, leadErr := s.git.CurrentBranch(ctx, root); leadErr == nil {
		view.LeadBranch = lead
	}
}
