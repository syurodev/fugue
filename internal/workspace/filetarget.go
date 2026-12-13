package workspace

import (
	"context"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
)

// Where an editable file lives and whether it may be written (file editor
// §3 FE-03, §4). Reads and writes share one resolution so a read's read_only
// answer and a write's refusal can never disagree. The "read anywhere" rule of
// ReadLocalFile does not apply here: both stay inside the named root.

// Reasons a file is read-only for the editor.
const (
	ReadOnlyRootReadOnly   = "root_read_only"
	ReadOnlyProtectedPath  = "protected_path"
	ReadOnlyTooLarge       = "too_large"
	gitDirName             = ".git"
	pathLockSetInitialSize = 8
)

// fileTarget is one file resolved inside a registered root.
type fileTarget struct {
	// Path is the canonical absolute path, symlinks resolved.
	Path string
	// RootAccess is the access of the named root.
	RootAccess RootAccess
	// Protected marks a path no write may touch: inside .git, a credential
	// directory or one of Fugue's own directories.
	Protected bool
}

// resolveFile confines a root-relative path to the named root and reports its
// write status. A missing file is ErrFileNotFound, an escape (including a
// symlink whose final target lies outside the root) ErrPathOutsideRoot.
func (s *Service) resolveFile(ctx context.Context, workspaceID, rootName, path string) (*fileTarget, error) {
	if path == "" || filepath.IsAbs(path) || strings.ContainsRune(path, 0) {
		return nil, NewError(ErrPathOutsideRoot, "the path must be relative to the workspace root")
	}
	root, resolvedRoot, err := s.resolveRoot(ctx, workspaceID, rootName)
	if err != nil {
		return nil, err
	}
	target, err := resolveInsideRoot(resolvedRoot, path)
	if err != nil {
		return nil, err
	}
	return &fileTarget{
		Path: target, RootAccess: root.Access,
		Protected: s.protectedPath(resolvedRoot, filepath.Clean(path), target),
	}, nil
}

// resolveRoot finds the named root of a workspace (the only one when the name is
// empty) and returns it with its canonical path.
func (s *Service) resolveRoot(ctx context.Context, workspaceID, rootName string) (Root, string, error) {
	ws, err := s.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return Root{}, "", err
	}
	name, nameErr := resolveTargetRootName(ws.Roots, rootName)
	if nameErr != nil {
		return Root{}, "", nameErr
	}
	idx := slices.IndexFunc(ws.Roots, func(r Root) bool { return r.Name == name })
	if idx == -1 {
		return Root{}, "", NewError(ErrRootInvalid, "root not found in the workspace")
	}
	root := ws.Roots[idx]
	if IsRootMissing(root) {
		return Root{}, "", NewError(ErrRootMissing, "the root is missing on disk")
	}
	resolvedRoot, evalErr := filepath.EvalSymlinks(root.Path)
	if evalErr != nil {
		return Root{}, "", NewError(ErrRootMissing, "the root could not be resolved")
	}
	return root, resolvedRoot, nil
}

// protectedPath reports whether a write to the file must be refused whatever
// the root's access: the requested or the resolved path passes through .git,
// or the resolved path is in a credential directory (~/.ssh, ~/.gnupg,
// ~/.aws, gcloud) or in Fugue's runtime, data or home directory.
func (s *Service) protectedPath(resolvedRoot, requested, resolved string) bool {
	if hasGitComponent(requested) {
		return true
	}
	if rel, err := filepath.Rel(resolvedRoot, resolved); err == nil && hasGitComponent(rel) {
		return true
	}
	for _, dir := range s.protectedDirs() {
		if withinDir(dir, resolved) {
			return true
		}
	}
	return false
}

func hasGitComponent(rel string) bool {
	return slices.ContainsFunc(strings.Split(filepath.ToSlash(rel), "/"), func(part string) bool {
		return strings.EqualFold(part, gitDirName)
	})
}

// protectedDirs lists, as canonical paths where they exist, the directories
// no editor write may reach.
func (s *Service) protectedDirs() []string {
	dirs := []string{s.paths.RuntimeDir, s.paths.DataDir, s.paths.FugueHome}
	if home, err := s.userHome(""); err == nil {
		dirs = append(dirs,
			filepath.Join(home, ".ssh"), filepath.Join(home, ".gnupg"), filepath.Join(home, ".aws"),
			filepath.Join(home, ".config", "gcloud"))
	}
	out := make([]string, 0, len(dirs))
	for _, dir := range dirs {
		if dir == "" {
			continue
		}
		if real, err := filepath.EvalSymlinks(dir); err == nil {
			dir = real
		}
		out = append(out, dir)
	}
	return out
}

// readOnlyReason is the editor's reason a file cannot be saved, "" when it can.
func (t *fileTarget) readOnlyReason() string {
	switch {
	case t.RootAccess != AccessReadWrite:
		return ReadOnlyRootReadOnly
	case t.Protected:
		return ReadOnlyProtectedPath
	default:
		return ""
	}
}

// pathLocks serializes the check-and-write of one path (FE-04). A lock lives
// only while a writer holds or awaits it, so the set never grows.
type pathLocks struct {
	mu   sync.Mutex
	held map[string]*pathLock
}

type pathLock struct {
	mu   sync.Mutex
	refs int
}

func newPathLocks() *pathLocks {
	return &pathLocks{held: make(map[string]*pathLock, pathLockSetInitialSize)}
}

// lock blocks until the path is free and returns the function that frees it.
func (l *pathLocks) lock(path string) func() {
	l.mu.Lock()
	entry := l.held[path]
	if entry == nil {
		entry = &pathLock{}
		l.held[path] = entry
	}
	entry.refs++
	l.mu.Unlock()
	entry.mu.Lock()
	return func() {
		entry.mu.Unlock()
		l.mu.Lock()
		entry.refs--
		if entry.refs == 0 {
			delete(l.held, path)
		}
		l.mu.Unlock()
	}
}

// openRegular opens an already resolved path for reading without following a
// final symlink or blocking on a FIFO, and returns the file with its info.
func openRegular(path string) (*os.File, os.FileInfo, error) {
	f, err := os.OpenFile(path, imageOpenFlags, 0) // #nosec G304 -- path was resolved and confined by resolveFile.
	if err != nil {
		if os.IsNotExist(err) {
			return nil, nil, NewError(ErrFileNotFound, "the file does not exist in the workspace root")
		}
		return nil, nil, openRefusal(err)
	}
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() {
		closeReadOnly(f)
		return nil, nil, NewError(ErrFileNotFound, "the path is not a regular file")
	}
	return f, info, nil
}

// closeReadOnly closes a file that was only read; nothing can be lost by a
// failed close, so the error has no one to tell.
func closeReadOnly(f *os.File) {
	if err := f.Close(); err != nil {
		return
	}
}

// ResolvePath is the canonical absolute path of a file inside a named root,
// confined the way a read is. The File | Diff baseline uses it to match a tab's
// file against the paths of a turn snapshot.
func (s *Service) ResolvePath(ctx context.Context, workspaceID, rootName, path string) (string, error) {
	target, err := s.resolveFile(ctx, workspaceID, rootName, path)
	if err != nil {
		return "", err
	}
	return target.Path, nil
}
