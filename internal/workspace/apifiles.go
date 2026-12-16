package workspace

import (
	"context"
	"errors"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"unicode/utf8"
)

const (
	apiRootPrefix    = ".fugue/api"
	maxAPITreeIssues = 100
	maxAPITreeDepth  = 16
	maxAPIDirEntries = 10000
	apiDirReadBatch  = 512
)

// checkAPIPath enforces that relPath is a clean root-relative path strictly
// inside .fugue/api/.
func checkAPIPath(relPath string) (string, error) {
	if relPath == "" || filepath.IsAbs(relPath) || strings.ContainsRune(relPath, 0) {
		return "", NewError(ErrPathOutsideRoot, "the path must be relative under .fugue/api/")
	}
	clean := filepath.ToSlash(filepath.Clean(relPath))
	if !strings.HasPrefix(clean, apiRootPrefix+"/") {
		return "", NewError(ErrPathOutsideRoot, "the path must be inside .fugue/api/")
	}
	return clean, nil
}

// ReadAPIFile reads raw UTF-8 bytes of a file under .fugue/api/ using the
// workspace's confinement rules and 1 MiB cap, without editor newline
// normalization. Truncated/oversized files are refused with ErrFileTooLarge.
func (s *Service) ReadAPIFile(ctx context.Context, workspaceID, rootName, relPath string) (*FileRead, error) {
	clean, err := checkAPIPath(relPath)
	if err != nil {
		return nil, err
	}
	target, err := s.resolveFile(ctx, workspaceID, rootName, clean)
	if err != nil {
		return nil, err
	}
	return readRawAPIFile(target.Path)
}

func readRawAPIFile(path string) (*FileRead, error) {
	f, info, err := openRegular(path)
	if err != nil {
		return nil, err
	}
	defer closeReadOnly(f)
	if info.Size() > FileReadMaxBytes {
		return nil, NewError(ErrFileTooLarge, "the file exceeds the 1 MiB limit")
	}
	raw, err := io.ReadAll(io.LimitReader(f, FileReadMaxBytes+1))
	if err != nil {
		return nil, NewError(ErrFileNotFound, "the file could not be read")
	}
	if len(raw) > FileReadMaxBytes {
		return nil, NewError(ErrFileTooLarge, "the file exceeds the 1 MiB limit")
	}
	if !utf8.Valid(raw) {
		return nil, NewError(ErrNotText, "the file is not UTF-8 text")
	}
	stamp := FileStamp{Version: contentVersion(raw), Size: int64(len(raw)), MtimeNS: info.ModTime().UnixNano()}
	return &FileRead{Content: string(raw), Stamp: stamp}, nil
}

// APITreeIssue reports a symlink or unreadable entry skipped during ListAPITree.
// It carries only the relative path and a short reason, never file content.
type APITreeIssue struct {
	Path   string
	Reason string
}

// APITree is the result of walking .fugue/api/.
type APITree struct {
	Files  []string
	Issues []APITreeIssue
}

// ListAPITree walks .fugue/api inside a registered root using os.OpenRoot,
// never following symlinks, and returns sorted slash-separated relative paths
// of regular files alongside any skipped hostile or unreadable entries.
// A symlinked or non-directory .fugue/api itself still fails closed.
// If .fugue/api does not exist it returns an empty APITree.
func (s *Service) ListAPITree(ctx context.Context, workspaceID, rootName string, maxEntries int) (APITree, error) {
	if maxEntries <= 0 {
		maxEntries = DirListMaxEntries
	}
	_, resolvedRoot, err := s.resolveRoot(ctx, workspaceID, rootName)
	if err != nil {
		return APITree{}, err
	}
	root, err := os.OpenRoot(resolvedRoot)
	if err != nil {
		return APITree{}, NewError(ErrRootMissing, "the root could not be opened")
	}
	defer closeOSRoot(root)
	info, err := root.Lstat(apiRootPrefix)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return APITree{}, nil
		}
		return APITree{}, NewError(ErrPathOutsideRoot, "the .fugue/api directory could not be inspected")
	}
	if info.Mode()&os.ModeSymlink != 0 {
		return APITree{}, NewError(ErrPathOutsideRoot, "the .fugue/api path must not be a symlink")
	}
	if !info.IsDir() {
		return APITree{}, NewError(ErrPathOutsideRoot, "the .fugue/api path must be a directory")
	}
	var tree APITree
	var capped bool
	if err := walkAPIDir(root, apiRootPrefix, 0, maxEntries, &tree, &capped); err != nil {
		return APITree{}, err
	}
	slices.Sort(tree.Files)
	slices.SortFunc(tree.Issues, func(a, b APITreeIssue) int {
		if c := strings.Compare(a.Path, b.Path); c != 0 {
			return c
		}
		return strings.Compare(a.Reason, b.Reason)
	})
	if capped {
		tree.Issues = append(tree.Issues, APITreeIssue{
			Path:   apiRootPrefix,
			Reason: "more entries were skipped",
		})
	}
	return tree, nil
}

func recordAPIIssue(tree *APITree, capped *bool, p, reason string) {
	if len(tree.Issues) >= maxAPITreeIssues {
		*capped = true
		return
	}
	tree.Issues = append(tree.Issues, APITreeIssue{Path: p, Reason: reason})
}

func closeOSRoot(root *os.Root) {
	if err := root.Close(); err != nil {
		return
	}
}

func readAPIDirEntries(root *os.Root, dir string) ([]os.DirEntry, string) {
	f, err := root.Open(dir)
	if err != nil {
		return nil, "directory could not be opened"
	}
	defer closeReadOnly(f)
	var out []os.DirEntry
	for {
		batch, readErr := f.ReadDir(apiDirReadBatch)
		if len(out)+len(batch) > maxAPIDirEntries {
			return nil, "directory exceeds maximum entry count"
		}
		out = append(out, batch...)
		if errors.Is(readErr, io.EOF) {
			return out, ""
		}
		if readErr != nil {
			return nil, "directory could not be read"
		}
	}
}

func walkAPIDir(root *os.Root, dir string, depth, maxEntries int, tree *APITree, capped *bool) error {
	entries, reason := readAPIDirEntries(root, dir)
	if reason != "" {
		recordAPIIssue(tree, capped, dir, reason)
		return nil
	}
	for _, entry := range entries {
		if err := visitAPIEntry(root, dir, entry.Name(), depth, maxEntries, tree, capped); err != nil {
			return err
		}
	}
	return nil
}

func lstatAPIChild(root *os.Root, child string) (os.FileInfo, string) {
	info, err := root.Lstat(child)
	if err != nil {
		return nil, "entry could not be inspected"
	}
	return info, ""
}

func visitAPIEntry(root *os.Root, dir, name string, depth, maxEntries int, tree *APITree, capped *bool) error {
	if name == "" || name == "." || name == ".." {
		return nil
	}
	child := dir + "/" + name
	info, reason := lstatAPIChild(root, child)
	if reason != "" {
		recordAPIIssue(tree, capped, child, reason)
		return nil
	}
	if info.Mode()&os.ModeSymlink != 0 {
		recordAPIIssue(tree, capped, child, "symlinks are not allowed inside .fugue/api/")
		return nil
	}
	if info.IsDir() {
		if depth >= maxAPITreeDepth {
			recordAPIIssue(tree, capped, child, "directory is nested too deeply")
			return nil
		}
		return walkAPIDir(root, child, depth+1, maxEntries, tree, capped)
	}
	if !info.Mode().IsRegular() {
		return nil
	}
	if len(tree.Files) >= maxEntries {
		return NewError(ErrFileTooLarge, "the API collection exceeds the maximum file count")
	}
	tree.Files = append(tree.Files, child)
	return nil
}

// WriteAPIFile saves a file under .fugue/api/. When baseVersion is non-empty
// it delegates directly to WriteFile for conditional replacement (stamp check).
// When baseVersion is empty it creates a new file atomically, refusing with
// ErrFileChanged if a file already exists at the path so a hand-created file
// is never overwritten.
func (s *Service) WriteAPIFile(ctx context.Context, workspaceID, rootName, relPath, baseVersion, content string) (FileStamp, error) {
	clean, err := checkAPIPath(relPath)
	if err != nil {
		return FileStamp{}, err
	}
	if len(content) > FileReadMaxBytes {
		return FileStamp{}, NewError(ErrFileTooLarge, "the content exceeds the 1 MiB limit")
	}
	if !utf8.ValidString(content) {
		return FileStamp{}, NewError(ErrNotText, "the content is not UTF-8 text")
	}
	if baseVersion != "" {
		return s.overwriteAPIFile(ctx, workspaceID, rootName, clean, baseVersion, content)
	}
	root, resolvedRoot, err := s.resolveRoot(ctx, workspaceID, rootName)
	if err != nil {
		return FileStamp{}, err
	}
	if root.Access != AccessReadWrite {
		return FileStamp{}, NewError(ErrFileReadOnly, "the file cannot be created: "+ReadOnlyRootReadOnly)
	}
	resolved, err := resolveNewFile(resolvedRoot, filepath.FromSlash(clean))
	if err != nil {
		return FileStamp{}, err
	}
	if s.protectedPath(resolvedRoot, filepath.FromSlash(clean), resolved) {
		return FileStamp{}, NewError(ErrFileReadOnly, "the file cannot be created: "+ReadOnlyProtectedPath)
	}
	unlock := s.writeLocks.lock(resolved)
	defer unlock()
	return createAPIFileInRoot(resolvedRoot, filepath.FromSlash(clean), content)
}

func (s *Service) overwriteAPIFile(ctx context.Context, workspaceID, rootName, clean, baseVersion, content string) (FileStamp, error) {
	root, resolvedRoot, err := s.resolveRoot(ctx, workspaceID, rootName)
	if err != nil {
		return FileStamp{}, err
	}
	if root.Access != AccessReadWrite {
		return FileStamp{}, NewError(ErrFileReadOnly, "the file is read-only: "+ReadOnlyRootReadOnly)
	}
	target, err := s.resolveFile(ctx, workspaceID, rootName, clean)
	if err != nil {
		return FileStamp{}, err
	}
	if reason := target.readOnlyReason(); reason != "" {
		return FileStamp{}, NewError(ErrFileReadOnly, "the file is read-only: "+reason)
	}
	unlock := s.writeLocks.lock(target.Path)
	defer unlock()
	return overwriteAPIFileInRoot(resolvedRoot, target.Path, filepath.FromSlash(clean), baseVersion, []byte(content))
}

func overwriteAPIFileInRoot(resolvedRoot, targetAbs, rel, baseVersion string, data []byte) (stamp FileStamp, retErr error) {
	mode, err := verifyFileStampMode(targetAbs, baseVersion)
	if err != nil {
		return FileStamp{}, err
	}
	osRoot, err := os.OpenRoot(resolvedRoot)
	if err != nil {
		return FileStamp{}, NewError(ErrRootMissing, "the root could not be opened")
	}
	defer func() {
		if cerr := osRoot.Close(); cerr != nil && retErr == nil {
			retErr = NewError(ErrWriteFailed, "the root could not be closed")
		}
	}()
	tmp, tmpRel, err := openTempInRoot(osRoot, filepath.Dir(rel), mode)
	if err != nil {
		return FileStamp{}, err
	}
	renamed := false
	defer func() {
		if !renamed {
			removeInRoot(osRoot, tmpRel)
		}
	}()
	if ferr := fillTemp(tmp, data, mode); ferr != nil {
		return FileStamp{}, ferr
	}
	if rerr := osRoot.Rename(tmpRel, rel); rerr != nil {
		return FileStamp{}, writeRefusal(rerr)
	}
	renamed = true
	stamp = FileStamp{Version: contentVersion(data), Size: int64(len(data))}
	if after, serr := osRoot.Lstat(rel); serr == nil {
		stamp.MtimeNS = after.ModTime().UnixNano()
	}
	return stamp, nil
}

func openTempInRoot(osRoot *os.Root, dir string, mode os.FileMode) (*os.File, string, error) {
	for i := range 1000 {
		name := ".fugue-api-" + strconv.Itoa(i)
		tmpRel := filepath.Join(dir, name)
		f, err := osRoot.OpenFile(tmpRel, os.O_WRONLY|os.O_CREATE|os.O_EXCL, mode)
		if errors.Is(err, fs.ErrExist) {
			continue
		}
		if err != nil {
			return nil, "", writeRefusal(err)
		}
		return f, tmpRel, nil
	}
	return nil, "", NewError(ErrWriteFailed, "could not create temporary file name")
}

func verifyFileStampMode(path, baseVersion string) (os.FileMode, error) {
	f, info, err := openRegular(path)
	if err != nil {
		return 0, err
	}
	defer closeReadOnly(f)
	if info.Size() > FileReadMaxBytes {
		return 0, NewError(ErrFileTooLarge, "the file exceeds the 1 MiB limit")
	}
	raw, readErr := io.ReadAll(io.LimitReader(f, FileReadMaxBytes+1))
	if readErr != nil || len(raw) > FileReadMaxBytes {
		return 0, NewError(ErrFileTooLarge, "the file could not be read within the 1 MiB limit")
	}
	if current := contentVersion(raw); current != baseVersion {
		return 0, &Error{Code: ErrFileChanged, Message: "the file changed on disk since it was read", Version: current}
	}
	return info.Mode().Perm(), nil
}

func createAPIFileInRoot(resolvedRoot, rel, content string) (stamp FileStamp, retErr error) {
	osRoot, err := os.OpenRoot(resolvedRoot)
	if err != nil {
		return FileStamp{}, NewError(ErrRootMissing, "the root could not be opened")
	}
	defer func() {
		if cerr := osRoot.Close(); cerr != nil && retErr == nil {
			retErr = NewError(ErrWriteFailed, "the root could not be closed")
		}
	}()
	if conflictErr := checkExistingAPIFile(osRoot, rel); conflictErr != nil {
		return FileStamp{}, conflictErr
	}
	return createAPIFileExclusive(osRoot, rel, content)
}

func checkExistingAPIFile(osRoot *os.Root, rel string) error {
	info, statErr := osRoot.Lstat(rel)
	if statErr != nil {
		if errors.Is(statErr, fs.ErrNotExist) {
			return nil
		}
		return NewError(ErrPathOutsideRoot, "the target path could not be inspected")
	}
	if info.Mode()&os.ModeSymlink != 0 {
		return NewError(ErrPathOutsideRoot, "symlinks are not allowed inside .fugue/api/")
	}
	if !info.Mode().IsRegular() {
		return NewError(ErrFileExists, "something already exists at the path")
	}
	return &Error{Code: ErrFileChanged, Message: "the file already exists on disk", Version: readVersionInRoot(osRoot, rel)}
}

func readVersionInRoot(osRoot *os.Root, rel string) string {
	f, err := osRoot.Open(rel)
	if err != nil {
		return ""
	}
	defer closeReadOnly(f)
	raw, rerr := io.ReadAll(io.LimitReader(f, FileReadMaxBytes+1))
	if rerr != nil || len(raw) > FileReadMaxBytes {
		return ""
	}
	return contentVersion(raw)
}

func createAPIFileExclusive(osRoot *os.Root, rel, content string) (FileStamp, error) {
	if dir := filepath.Dir(rel); dir != "." {
		if mkErr := osRoot.MkdirAll(dir, newDirMode); mkErr != nil {
			return FileStamp{}, createRefusal(mkErr)
		}
	}
	f, err := osRoot.OpenFile(rel, os.O_WRONLY|os.O_CREATE|os.O_EXCL, newFileMode)
	if err != nil {
		return FileStamp{}, createRefusal(err)
	}
	if _, err := f.WriteString(content); err != nil {
		closeReadOnly(f)
		removeInRoot(osRoot, rel)
		return FileStamp{}, writeRefusal(err)
	}
	if err := f.Sync(); err != nil {
		closeReadOnly(f)
		removeInRoot(osRoot, rel)
		return FileStamp{}, writeRefusal(err)
	}
	info, statErr := f.Stat()
	if err := f.Close(); err != nil {
		removeInRoot(osRoot, rel)
		return FileStamp{}, writeRefusal(err)
	}
	stamp := FileStamp{Version: contentVersion([]byte(content)), Size: int64(len(content))}
	if statErr == nil {
		stamp.MtimeNS = info.ModTime().UnixNano()
	}
	return stamp, nil
}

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
