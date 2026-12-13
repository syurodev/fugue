package workspace

import (
	"context"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"unicode/utf8"
)

// ErrFileExists refuses CreateFile when anything is already at the path.
const ErrFileExists Code = "workspace.file_exists"

// newFileMode and newDirMode are what a file and the folders made for it get; the
// user's umask may narrow them.
const (
	newFileMode os.FileMode = 0o644
	newDirMode  os.FileMode = 0o755
)

// CreateFile creates a new file, and the folders above it, inside a writable
// registered root, for the editor's "New file" (FUG-293). It never replaces:
// whatever is at the path, even a dangling symlink, makes it refuse with
// ErrFileExists, so a user's file cannot be lost to it. The work runs inside an
// os.Root, so a symlink or ".." cannot lead it out of the root, and the same
// protected paths as a save (.git, credential directories, Fugue's own
// directories) are refused. The content is the first version of the file: UTF-8,
// at most 1 MiB, written as given.
func (s *Service) CreateFile(ctx context.Context, workspaceID, rootName, path, content string) (FileStamp, error) {
	if len(content) > FileReadMaxBytes {
		return FileStamp{}, NewError(ErrFileTooLarge, "the content exceeds the 1 MiB limit")
	}
	if !utf8.ValidString(content) {
		return FileStamp{}, NewError(ErrNotText, "the content is not UTF-8 text")
	}
	clean := filepath.Clean(path)
	if path == "" || filepath.IsAbs(path) || strings.ContainsRune(path, 0) || clean == "." || clean == ".." || strings.HasPrefix(clean, ".."+string(filepath.Separator)) {
		return FileStamp{}, NewError(ErrPathOutsideRoot, "the path must name a file inside the workspace root")
	}
	root, resolvedRoot, err := s.resolveRoot(ctx, workspaceID, rootName)
	if err != nil {
		return FileStamp{}, err
	}
	target := &fileTarget{Path: filepath.Join(resolvedRoot, clean), RootAccess: root.Access, Protected: s.protectedPath(resolvedRoot, clean, filepath.Join(resolvedRoot, clean))}
	if reason := target.readOnlyReason(); reason != "" {
		return FileStamp{}, NewError(ErrFileReadOnly, "the file cannot be created: "+reason)
	}
	unlock := s.writeLocks.lock(target.Path)
	defer unlock()
	return createInRoot(resolvedRoot, clean, content)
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
