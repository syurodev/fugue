package workspace

import (
	"context"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
)

// ErrFileExists refuses CreateFile when anything is already at the path.
const ErrFileExists Code = "workspace.file_exists"

// ErrCreateInvalid refuses CreateFile for a name or a place a new file may not
// have, and for any content: only an empty query file is made.
const ErrCreateInvalid Code = "workspace.create_invalid"

// newFileMode and newDirMode are what a file and the folders made for it get; the
// user's umask may narrow them.
const (
	newFileMode os.FileMode = 0o644
	newDirMode  os.FileMode = 0o755
)

// CreateFile creates a new, empty query file (`.sql`), and the folders above it,
// inside a writable registered root, for "New .sql file" (FUG-293). It is not a
// general file writer: the renderer must not be able to drop a hook, a workflow
// or a build file into a project, so the host decides what may be created.
//   - The name is one NFC component of at most 64 letters, digits, dot, dash and
//     underscore, starting with a letter or digit, ending in ".sql" in any case.
//   - No folder above it starts with a dot (.git, .claude, .github, .vscode,
//     .husky, .fugue) or is node_modules, compared after NFC and case folding,
//     with trailing dots and spaces dropped (Windows reads them as absent).
//   - The place is resolved through symlinks first, as a save does, and the
//     resolved place must lie in the root and pass the same checks and the
//     protected paths of a save, so an alias such as gl -> .git cannot reach one.
//   - Nothing is replaced: anything at the path, a symlink included, refuses with
//     ErrFileExists. The work runs inside an os.Root.
//   - The content must be empty.
func (s *Service) CreateFile(ctx context.Context, workspaceID, rootName, path, content string) (FileStamp, error) {
	clean, err := checkNewFileRequest(path, content)
	if err != nil {
		return FileStamp{}, err
	}
	root, resolvedRoot, err := s.resolveRoot(ctx, workspaceID, rootName)
	if err != nil {
		return FileStamp{}, err
	}
	if root.Access != AccessReadWrite {
		return FileStamp{}, NewError(ErrFileReadOnly, "the file cannot be created: "+ReadOnlyRootReadOnly)
	}
	resolved, err := s.checkNewFilePlace(resolvedRoot, clean)
	if err != nil {
		return FileStamp{}, err
	}
	unlock := s.writeLocks.lock(resolved)
	defer unlock()
	return createInRoot(resolvedRoot, clean, content)
}

// checkNewFileRequest holds the request to its own rules before the disk is read:
// no content, a path inside the root, a plain name and no hidden folder.
func checkNewFileRequest(path, content string) (string, error) {
	if content != "" {
		return "", NewError(ErrCreateInvalid, "a new query file is created empty")
	}
	clean := filepath.Clean(path)
	if path == "" || filepath.IsAbs(path) || strings.ContainsRune(path, 0) || clean == "." || clean == ".." || strings.HasPrefix(clean, ".."+string(filepath.Separator)) {
		return "", NewError(ErrPathOutsideRoot, "the path must name a file inside the workspace root")
	}
	return clean, checkNewFilePath(clean)
}

// checkNewFilePlace resolves the place through symlinks and holds the resolved
// place to the same rules and to the protected paths of a save. It returns the
// resolved path of the new file.
func (s *Service) checkNewFilePlace(resolvedRoot, clean string) (string, error) {
	resolved, err := resolveNewFile(resolvedRoot, clean)
	if err != nil {
		return "", err
	}
	rel, relErr := filepath.Rel(resolvedRoot, resolved)
	if relErr != nil {
		return "", NewError(ErrPathOutsideRoot, "the path resolves outside the workspace root")
	}
	// The place a symlink leads to is held to the same rules as the one that was named.
	if err := checkNewFilePath(rel); err != nil {
		return "", err
	}
	if s.protectedPath(resolvedRoot, clean, resolved) {
		return "", NewError(ErrFileReadOnly, "the file cannot be created: "+ReadOnlyProtectedPath)
	}
	return resolved, nil
}

// resolveNewFile resolves the deepest folder of path that exists, through
// symlinks, and appends what does not exist yet. A folder that resolves outside
// the root is refused.
func resolveNewFile(resolvedRoot, clean string) (string, error) {
	dir := filepath.Dir(clean)
	var missing []string
	existing := filepath.Join(resolvedRoot, dir)
	for existing != resolvedRoot {
		if _, err := os.Lstat(existing); err == nil {
			break
		}
		missing = append([]string{filepath.Base(existing)}, missing...)
		existing = filepath.Dir(existing)
	}
	real, err := filepath.EvalSymlinks(existing)
	if err != nil {
		return "", NewError(ErrPathOutsideRoot, "the folder could not be resolved")
	}
	if real != resolvedRoot && !withinDir(resolvedRoot, real) {
		return "", NewError(ErrPathOutsideRoot, "the folder resolves outside the workspace root")
	}
	return filepath.Join(append([]string{real}, append(missing, filepath.Base(clean))...)...), nil
}

// createInRoot makes the folders and the file under one os.Root.
func createInRoot(resolvedRoot, rel, content string) (stamp FileStamp, retErr error) {
	root, err := os.OpenRoot(resolvedRoot)
	if err != nil {
		return FileStamp{}, NewError(ErrRootMissing, "the root could not be opened")
	}
	defer func() {
		if cerr := root.Close(); cerr != nil && retErr == nil {
			retErr = NewError(ErrWriteFailed, "the root could not be closed")
		}
	}()
	if dir := filepath.Dir(rel); dir != "." {
		if mkErr := root.MkdirAll(dir, newDirMode); mkErr != nil {
			return FileStamp{}, createRefusal(mkErr)
		}
	}
	f, err := root.OpenFile(rel, os.O_WRONLY|os.O_CREATE|os.O_EXCL, newFileMode)
	if err != nil {
		return FileStamp{}, createRefusal(err)
	}
	if _, err := f.WriteString(content); err != nil {
		closeReadOnly(f)
		removeInRoot(root, rel)
		return FileStamp{}, writeRefusal(err)
	}
	if err := f.Sync(); err != nil {
		closeReadOnly(f)
		removeInRoot(root, rel)
		return FileStamp{}, writeRefusal(err)
	}
	info, statErr := f.Stat()
	if err := f.Close(); err != nil {
		removeInRoot(root, rel)
		return FileStamp{}, writeRefusal(err)
	}
	stamp = FileStamp{Version: contentVersion([]byte(content)), Size: int64(len(content))}
	if statErr == nil {
		stamp.MtimeNS = info.ModTime().UnixNano()
	}
	return stamp, nil
}

// removeInRoot deletes a file this call made and could not finish; if that fails
// too, the half-written file is all that remains and the create already failed.
func removeInRoot(root *os.Root, rel string) {
	if err := root.Remove(rel); err != nil {
		return
	}
}

// createRefusal maps the errors of the folder and file creation to coded ones;
// none of them names the path.
func createRefusal(err error) error {
	switch {
	case errors.Is(err, fs.ErrExist):
		return NewError(ErrFileExists, "something already exists at the path")
	case errors.Is(err, fs.ErrPermission):
		return writeRefusal(err)
	case strings.Contains(err.Error(), "path escapes from parent"): // os.Root's own refusal has no exported value to match
		return NewError(ErrPathOutsideRoot, "the path resolves outside the workspace root")
	default:
		return NewError(ErrWriteFailed, "the file could not be created")
	}
}
