package workitems

import (
	"os"
	"path/filepath"
	"testing"
)

func TestReadGitBranchDirectory(t *testing.T) {
	t.Parallel()
	repo := t.TempDir()
	gitDir := filepath.Join(repo, ".git")
	if err := os.MkdirAll(gitDir, 0o750); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(gitDir, "HEAD"), []byte("ref: refs/heads/feat/PROJ-12-retry\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	branch, ok := ReadGitBranch(repo)
	if !ok || branch != "feat/PROJ-12-retry" {
		t.Fatalf("ReadGitBranch = (%q, %v), want (feat/PROJ-12-retry, true)", branch, ok)
	}
	sub := filepath.Join(repo, "sub", "dir")
	if err := os.MkdirAll(sub, 0o750); err != nil {
		t.Fatal(err)
	}
	if subBranch, subOK := ReadGitBranch(sub); !subOK || subBranch != "feat/PROJ-12-retry" {
		t.Fatalf("ReadGitBranch(sub) = (%q, %v), want (feat/PROJ-12-retry, true)", subBranch, subOK)
	}
}

func TestReadGitBranchWorktreeFile(t *testing.T) {
	t.Parallel()
	base := t.TempDir()
	wt := filepath.Join(base, "wt")
	actualGit := filepath.Join(base, "main", ".git", "worktrees", "wt")
	if err := os.MkdirAll(wt, 0o750); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(actualGit, 0o750); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(actualGit, "HEAD"), []byte("ref: refs/heads/fix/ENG-9\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(wt, ".git"), []byte("gitdir: "+actualGit+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	branch, ok := ReadGitBranch(wt)
	if !ok || branch != "fix/ENG-9" {
		t.Fatalf("ReadGitBranch(worktree) = (%q, %v), want (fix/ENG-9, true)", branch, ok)
	}
}

func TestReadGitBranchDetachedAndNoRepo(t *testing.T) {
	t.Parallel()
	repo := t.TempDir()
	gitDir := filepath.Join(repo, ".git")
	if err := os.MkdirAll(gitDir, 0o750); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(gitDir, "HEAD"), []byte("0123456789abcdef0123456789abcdef01234567\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if branch, ok := ReadGitBranch(repo); ok || branch != "" {
		t.Fatalf("ReadGitBranch(detached) = (%q, %v), want (\"\", false)", branch, ok)
	}
	if branch, ok := ReadGitBranch(t.TempDir()); ok || branch != "" {
		t.Fatalf("ReadGitBranch(no repo) = (%q, %v), want (\"\", false)", branch, ok)
	}
}
