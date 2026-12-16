package workspace

import (
	"context"
	"errors"
	"io"
	"io/fs"
	"os"
	"path/filepath"
)

// DeleteAPIFile removes a regular file under .fugue/api/. When baseVersion is
// non-empty it verifies the file's content hash first and refuses with
// ErrFileChanged on mismatch.
func (s *Service) DeleteAPIFile(ctx context.Context, workspaceID, rootName, relPath, baseVersion string) error {
	clean, err := checkAPIPath(relPath)
	if err != nil {
		return err
	}
	target, err := s.resolveFile(ctx, workspaceID, rootName, clean)
	if err != nil {
		return err
	}
	if reason := target.readOnlyReason(); reason != "" {
		return NewError(ErrFileReadOnly, "the file is read-only: "+reason)
	}
	unlock := s.writeLocks.lock(target.Path)
	defer unlock()
	if baseVersion != "" {
		if stampErr := verifyFileStamp(target.Path, baseVersion); stampErr != nil {
			return stampErr
		}
	}
	_, resolvedRoot, err := s.resolveRoot(ctx, workspaceID, rootName)
	if err != nil {
		return err
	}
	osRoot, err := os.OpenRoot(resolvedRoot)
	if err != nil {
		return NewError(ErrRootMissing, "the root could not be opened")
	}
	defer closeOSRoot(osRoot)
	if rmErr := osRoot.Remove(filepath.FromSlash(clean)); rmErr != nil {
		if errors.Is(rmErr, fs.ErrNotExist) {
			return NewError(ErrFileNotFound, "the file does not exist in the workspace root")
		}
		return writeRefusal(rmErr)
	}
	return nil
}

// MoveAPIFile moves a regular file within .fugue/api/, keeping its contents
// intact. Both paths are confined to .fugue/api/ and locked in canonical order.
func (s *Service) MoveAPIFile(ctx context.Context, workspaceID, rootName, fromRelPath, toRelPath, baseVersion string) (FileStamp, error) {
	fromClean, err := checkAPIPath(fromRelPath)
	if err != nil {
		return FileStamp{}, err
	}
	toClean, err := checkAPIPath(toRelPath)
	if err != nil {
		return FileStamp{}, err
	}
	root, resolvedRoot, err := s.resolveRoot(ctx, workspaceID, rootName)
	if err != nil {
		return FileStamp{}, err
	}
	if root.Access != AccessReadWrite {
		return FileStamp{}, NewError(ErrFileReadOnly, "the file cannot be moved: "+ReadOnlyRootReadOnly)
	}
	srcTarget, err := s.resolveFile(ctx, workspaceID, rootName, fromClean)
	if err != nil {
		return FileStamp{}, err
	}
	if reason := srcTarget.readOnlyReason(); reason != "" {
		return FileStamp{}, NewError(ErrFileReadOnly, "the file is read-only: "+reason)
	}
	dstResolved, err := resolveNewFile(resolvedRoot, filepath.FromSlash(toClean))
	if err != nil {
		return FileStamp{}, err
	}
	if s.protectedPath(resolvedRoot, filepath.FromSlash(toClean), dstResolved) {
		return FileStamp{}, NewError(ErrFileReadOnly, "the destination is protected: "+ReadOnlyProtectedPath)
	}
	first, second := srcTarget.Path, dstResolved
	if second < first {
		first, second = second, first
	}
	unlockFirst := s.writeLocks.lock(first)
	defer unlockFirst()
	if second != first {
		unlockSecond := s.writeLocks.lock(second)
		defer unlockSecond()
	}
	return moveAPIFileLocked(resolvedRoot, srcTarget.Path, filepath.FromSlash(fromClean), filepath.FromSlash(toClean), baseVersion)
}

func moveAPIFileLocked(resolvedRoot, srcAbs, fromRel, toRel, baseVersion string) (FileStamp, error) {
	if baseVersion != "" {
		if stampErr := verifyFileStamp(srcAbs, baseVersion); stampErr != nil {
			return FileStamp{}, stampErr
		}
	}
	osRoot, err := os.OpenRoot(resolvedRoot)
	if err != nil {
		return FileStamp{}, NewError(ErrRootMissing, "the root could not be opened")
	}
	defer closeOSRoot(osRoot)
	if _, statErr := osRoot.Lstat(toRel); statErr == nil {
		return FileStamp{}, NewError(ErrFileExists, "something already exists at the destination path")
	}
	if dir := filepath.Dir(toRel); dir != "." {
		if mkErr := osRoot.MkdirAll(dir, newDirMode); mkErr != nil {
			return FileStamp{}, createRefusal(mkErr)
		}
	}
	if renameErr := osRoot.Rename(fromRel, toRel); renameErr != nil {
		return FileStamp{}, writeRefusal(renameErr)
	}
	return statStampInRoot(osRoot, toRel)
}

func statStampInRoot(osRoot *os.Root, rel string) (FileStamp, error) {
	f, err := osRoot.Open(rel)
	if err != nil {
		return FileStamp{}, NewError(ErrFileNotFound, "the moved file could not be read")
	}
	defer closeReadOnly(f)
	info, statErr := f.Stat()
	raw, readErr := io.ReadAll(io.LimitReader(f, FileReadMaxBytes+1))
	if readErr != nil || len(raw) > FileReadMaxBytes {
		return FileStamp{}, NewError(ErrFileTooLarge, "the file exceeds the 1 MiB limit")
	}
	stamp := FileStamp{Version: contentVersion(raw), Size: int64(len(raw))}
	if statErr == nil {
		stamp.MtimeNS = info.ModTime().UnixNano()
	}
	return stamp, nil
}

func verifyFileStamp(path, baseVersion string) error {
	_, err := verifyFileStampMode(path, baseVersion)
	return err
}
