package teams

import (
	"path"
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"
)

// MaxRepoPathBytes bounds a task's repo path; it is input sanity only, the
// host re-checks the real directory (Q-119, FUG-218).
const MaxRepoPathBytes = 256

// maxRepoInheritDepth bounds the parent walk of InheritRepos; a validated
// team tree is at most this deep, and the bound keeps an unvalidated cycle
// from looping.
const maxRepoInheritDepth = 4

// ValidateRepoPath checks the shape of a task's repo: empty (the root), or a
// clean relative slash path of at most MaxRepoPathBytes without control
// characters, backslashes, a drive prefix or any "." or ".." segment. It never
// touches the file system; the host resolves symlinks and top levels itself.
// The value is untrusted model output and never appears in the error.
func ValidateRepoPath(repo string) error {
	if repo == "" {
		return nil
	}
	if !validRepoShape(repo) {
		return &ValidationError{Field: "task.repo", Detail: "repo must be a clean relative path inside the workspace root, at most 256 bytes", Reason: ErrInvalidSpec}
	}
	return nil
}

func validRepoShape(repo string) bool {
	if len(repo) > MaxRepoPathBytes || !utf8.ValidString(repo) || strings.ContainsFunc(repo, isForbiddenRepoRune) {
		return false
	}
	if strings.HasPrefix(repo, "/") || path.Clean(repo) != repo {
		return false
	}
	return !slices.ContainsFunc(strings.Split(repo, "/"), isForbiddenRepoSegment)
}

func isForbiddenRepoRune(r rune) bool { return unicode.IsControl(r) || r == '\\' || r == ':' }

func isForbiddenRepoSegment(seg string) bool { return seg == "." || seg == ".." || seg == ".git" }

func validateTaskRepos(tasks []ProposedTask) error {
	for i := range tasks {
		if err := ValidateRepoPath(tasks[i].Repo); err != nil {
			return err
		}
	}
	return nil
}

// InheritRepos fills the repo of every task that names none from its nearest
// ancestor that does (Q-119): a child task works where its parent works unless
// it names its own. It edits in place and is meant to run after validation, so
// the sealed spec and the card carry the effective repo.
func InheritRepos(tasks []ProposedTask) {
	byID := make(map[string]*ProposedTask, len(tasks))
	for i := range tasks {
		byID[tasks[i].ID] = &tasks[i]
	}
	inherited := make([]string, len(tasks))
	for i := range tasks {
		if tasks[i].Repo != "" {
			continue
		}
		inherited[i] = ancestorRepo(byID, tasks[i].ParentTaskID)
	}
	for i := range tasks {
		if tasks[i].Repo == "" {
			tasks[i].Repo = inherited[i]
		}
	}
}

func ancestorRepo(byID map[string]*ProposedTask, parentID string) string {
	for range maxRepoInheritDepth {
		parent, ok := byID[parentID]
		if !ok {
			return ""
		}
		if parent.Repo != "" {
			return parent.Repo
		}
		parentID = parent.ParentTaskID
	}
	return ""
}
