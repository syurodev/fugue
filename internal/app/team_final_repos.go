package app

// The final review and the final merge work per repository (Q-119, FUG-218):
// a team whose tasks used several repositories under one workspace root
// reviews and merges each repository's team branch into that repository's
// current branch. A team that only uses the root has exactly one repository,
// the root, and behaves as before.

import (
	"context"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/gitops"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workspace"
)

// teamRepoRef is one repository a team's tasks work in. name is the validated
// relative path the tasks named, empty for the workspace root.
type teamRepoRef struct {
	name string
	dir  string
	id   string
}

// finalReviewRepo is a repository with team commits not yet in its current
// branch.
type finalReviewRepo struct {
	teamRepoRef
	targetBranch string
}

// teamRepos lists the distinct repositories the team's non-lead tasks work in,
// ordered by name. A team that names none uses the root. A spec that cannot be
// read (vault locked) yields none, so nothing merges on a guess.
func teamRepos(ctx context.Context, store *vendorstore.Store, workspaces *workspace.Service, rec *vendorstore.TeamRecord, tasks []vendorstore.TaskRecord) []teamRepoRef {
	root, _ := resolveTeamRepo(ctx, workspaces, rec)
	if root == "" {
		return nil
	}
	var refs []teamRepoRef
	for i := range tasks {
		if tasks[i].HierarchyRole == vendorstore.RoleLead {
			continue
		}
		name, err := taskRepoName(ctx, store, rec.TeamID, tasks[i].TaskID)
		if err != nil {
			return nil
		}
		dir, dirErr := repoDirOf(root, name)
		if dirErr != nil {
			return nil
		}
		if !slices.ContainsFunc(refs, func(r teamRepoRef) bool { return r.dir == dir }) {
			refs = append(refs, teamRepoRef{name: name, dir: dir, id: repoIDFor(dir)})
		}
	}
	if len(refs) == 0 {
		refs = append(refs, teamRepoRef{dir: root, id: repoIDFor(root)})
	}
	slices.SortFunc(refs, func(a, b teamRepoRef) int { return strings.Compare(a.name, b.name) })
	return refs
}

// label names a repository in text the user or the lead reads; the root has
// no label. The name is a validated relative path, shown as plain text.
func (r *teamRepoRef) label() string {
	if r.name == "" {
		return ""
	}
	return " of " + r.name
}

// finalReviewRepos returns the repositories with unmerged team commits, each
// with its current branch, and the team branch name.
func (s *teamTaskService) finalReviewRepos(ctx context.Context, rec *vendorstore.TeamRecord, tasks []vendorstore.TaskRecord) ([]finalReviewRepo, string, bool) {
	teamBranch, err := gitops.TeamBranchName(rec.TeamID)
	if err != nil {
		return nil, "", false
	}
	var out []finalReviewRepo
	for _, ref := range teamRepos(ctx, s.store, s.workspaces, rec, tasks) {
		target, brErr := teamTargetBranch(ctx, s.git, s.store, rec.TeamID, ref.name, ref.dir)
		if brErr != nil || target == "" {
			continue
		}
		if unmerged, uErr := s.git.HasUnmergedCommits(ctx, ref.dir, target, teamBranch); uErr == nil && unmerged {
			out = append(out, finalReviewRepo{teamRepoRef: ref, targetBranch: target})
		}
	}
	return out, teamBranch, len(out) > 0
}

// allReposMerged reports whether the team branch of every repository that has
// one is contained in that repository's current branch. It reads refs only, so
// a restart or a concurrent repository merge reaches the same answer.
func (s *teamTaskService) allReposMerged(ctx context.Context, rec *vendorstore.TeamRecord, tasks []vendorstore.TaskRecord, teamBranch string) bool {
	refs := teamRepos(ctx, s.store, s.workspaces, rec, tasks)
	if len(refs) == 0 {
		return false
	}
	for _, ref := range refs {
		head, err := s.git.BranchHead(ctx, ref.dir, teamBranch)
		if err != nil || head == "" {
			if len(refs) == 1 {
				return false
			}
			continue
		}
		target, brErr := teamTargetBranch(ctx, s.git, s.store, rec.TeamID, ref.name, ref.dir)
		if brErr != nil || target == "" {
			return false
		}
		if merged, cErr := s.git.BranchContainsCommit(ctx, ref.dir, target, head); cErr != nil || !merged {
			return false
		}
	}
	return true
}

// taskRepoRefs is the single repository a task works in, as a list.
func taskRepoRefs(ctx context.Context, store *vendorstore.Store, workspaces *workspace.Service, rec *vendorstore.TeamRecord, task *vendorstore.TaskRecord) []teamRepoRef {
	root, _ := resolveTeamRepo(ctx, workspaces, rec)
	name, err := taskRepoName(ctx, store, rec.TeamID, task.TaskID)
	if root == "" || err != nil {
		return nil
	}
	dir, dirErr := repoDirOf(root, name)
	if dirErr != nil {
		return nil
	}
	return []teamRepoRef{{name: name, dir: dir, id: repoIDFor(dir)}}
}

// populateTeamDiff fills the team view's diff: the whole team's diff per
// repository (labelled with the repository name when there are several), or
// one task's diff in its own repository.
func (s *TasksService) populateTeamDiff(
	view *TeamView, rec *vendorstore.TeamRecord,
	tasks []vendorstore.TaskRecord, diffTaskID string, ctx context.Context,
) {
	if view.VaultLocked || s.git == nil {
		return
	}
	var refs []teamRepoRef
	if diffTaskID == teamDiffTargetAll {
		refs = teamRepos(ctx, s.store, s.workspaces, rec, tasks)
	} else if task, ok := findTask(tasks, diffTaskID); ok {
		refs = taskRepoRefs(ctx, s.store, s.workspaces, rec, task)
	}
	var parts []string
	for i := range refs {
		text, truncated, ok := s.repoDiffSection(ctx, rec, tasks, &refs[i], diffTaskID, len(refs) > 1)
		if ok {
			parts = append(parts, text)
			view.DiffTruncated = view.DiffTruncated || truncated
		}
	}
	view.DiffText = strings.Join(parts, "\n")
	if len(view.DiffText) > maxTeamDiffBytes {
		view.DiffText = strings.ToValidUTF8(view.DiffText[:maxTeamDiffBytes], "")
		view.DiffTruncated = true
	}
}

func (s *TasksService) repoDiffSection(
	ctx context.Context, rec *vendorstore.TeamRecord, tasks []vendorstore.TaskRecord,
	ref *teamRepoRef, diffTaskID string, labelled bool,
) (text string, truncated, ok bool) {
	baseRef, headRef, found := s.resolveDiffRefs(ctx, rec, tasks, ref.name, ref.dir, diffTaskID)
	if !found {
		return "", false, false
	}
	res, err := s.git.DiffBetween(ctx, ref.dir, baseRef, headRef, maxTeamDiffBytes)
	if err != nil {
		return "", false, false
	}
	text = res.Text
	if labelled && text != "" {
		text = "# repository " + ref.name + "\n" + text
	}
	return text, res.HasMore || res.Truncated, true
}
