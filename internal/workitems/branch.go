package workitems

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

const (
	gitDirName       = ".git"
	gitHeadFile      = "HEAD"
	gitDirFilePrefix = "gitdir:"
	gitHeadsRef      = "ref: refs/heads/"
	maxGitFileBytes  = 4096
)

// ReadGitBranch reads the current branch name for dir by parsing .git/HEAD
// directly without spawning git. Supports both a .git directory and a .git
// worktree file ("gitdir: ..."). Returns ("", false) for detached HEAD or
// when no git repository is found.
func ReadGitBranch(dir string) (string, bool) {
	dir = strings.TrimSpace(dir)
	if dir == "" {
		return "", false
	}
	abs, err := filepath.Abs(dir)
	if err != nil {
		return "", false
	}
	for cur := abs; ; {
		headPath, ok := resolveGitHeadPath(cur)
		if ok {
			return parseGitHeadFile(headPath)
		}
		parent := filepath.Dir(cur)
		if parent == cur {
			return "", false
		}
		cur = parent
	}
}

func resolveGitHeadPath(repoDir string) (string, bool) {
	dotGit := filepath.Join(repoDir, gitDirName)
	info, err := os.Stat(dotGit)
	if err != nil {
		return "", false
	}
	if info.IsDir() {
		return filepath.Join(dotGit, gitHeadFile), true
	}
	raw, readErr := readBoundedFile(dotGit, maxGitFileBytes)
	if readErr != nil {
		return "", false
	}
	line := strings.TrimSpace(raw)
	if !strings.HasPrefix(line, gitDirFilePrefix) {
		return "", false
	}
	target := strings.TrimSpace(strings.TrimPrefix(line, gitDirFilePrefix))
	if target == "" {
		return "", false
	}
	if !filepath.IsAbs(target) {
		target = filepath.Join(repoDir, target)
	}
	return filepath.Join(filepath.Clean(target), gitHeadFile), true
}

func parseGitHeadFile(headPath string) (string, bool) {
	raw, err := readBoundedFile(headPath, maxGitFileBytes)
	if err != nil {
		return "", false
	}
	line := strings.TrimSpace(raw)
	if !strings.HasPrefix(line, gitHeadsRef) {
		return "", false
	}
	branch := strings.TrimSpace(strings.TrimPrefix(line, gitHeadsRef))
	if branch == "" {
		return "", false
	}
	return branch, true
}

func readBoundedFile(path string, maxBytes int64) (string, error) {
	info, err := os.Stat(path)
	if err != nil || info.IsDir() || info.Size() > maxBytes {
		return "", os.ErrInvalid
	}
	root, err := os.OpenRoot(filepath.Dir(path))
	if err != nil {
		return "", fmt.Errorf("open git dir: %w", err)
	}
	data, readErr := root.ReadFile(filepath.Base(path))
	closeErr := root.Close()
	if readErr != nil {
		return "", fmt.Errorf("read git file: %w", readErr)
	}
	if closeErr != nil {
		return "", fmt.Errorf("close git dir: %w", closeErr)
	}
	return string(data), nil
}
