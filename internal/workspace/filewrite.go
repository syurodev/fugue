package workspace

import (
	"context"
	"io"
	"os"
	"path/filepath"
	"unicode/utf8"
)

// ErrWriteFailed is an I/O failure while saving; it has no public code and
// reaches a client as an internal error with nothing about the path.
const ErrWriteFailed Code = "workspace.write_failed"

// WriteFile saves the editor's buffer over a file of a writable registered
// root, but only if the bytes on disk still hash to baseVersion (file editor
// §4.2, FE-04). The check and the write run under one lock per path, so two
// saves of the same file cannot both pass the check. On a mismatch nothing is
// written and the error carries the current version. The file keeps its mode,
// line ending, BOM and final newline; the write is atomic.
func (s *Service) WriteFile(ctx context.Context, workspaceID, rootName, path, baseVersion, content string) (FileStamp, error) {
	if len(content) > FileReadMaxBytes {
		return FileStamp{}, NewError(ErrFileTooLarge, "the content exceeds the 1 MiB limit")
	}
	if !utf8.ValidString(content) {
		return FileStamp{}, NewError(ErrNotText, "the content is not UTF-8 text")
	}
	target, err := s.resolveFile(ctx, workspaceID, rootName, path)
	if err != nil {
		return FileStamp{}, err
	}
	if reason := target.readOnlyReason(); reason != "" {
		return FileStamp{}, NewError(ErrFileReadOnly, "the file is read-only: "+reason)
	}
	unlock := s.writeLocks.lock(target.Path)
	defer unlock()
	stamp, err := writeIfUnchanged(target.Path, baseVersion, content)
	if err != nil {
		return FileStamp{}, err
	}
	s.logger.DebugContext(ctx, "workspace file saved", "workspace_id", workspaceID, "root", rootName, "path", path)
	return stamp, nil
}

// writeIfUnchanged is the locked half of WriteFile.
func writeIfUnchanged(path, baseVersion, content string) (FileStamp, error) {
	f, info, err := openRegular(path)
	if err != nil {
		return FileStamp{}, err
	}
	defer closeReadOnly(f)
	if info.Size() > FileReadMaxBytes {
		return FileStamp{}, NewError(ErrFileTooLarge, "the file exceeds the 1 MiB limit")
	}
	raw, readErr := io.ReadAll(io.LimitReader(f, FileReadMaxBytes+1))
	if readErr != nil || len(raw) > FileReadMaxBytes {
		return FileStamp{}, NewError(ErrFileTooLarge, "the file could not be read within the 1 MiB limit")
	}
	if current := contentVersion(raw); current != baseVersion {
		return FileStamp{}, &Error{Code: ErrFileChanged, Message: "the file changed on disk since it was read", Version: current}
	}
	if hasNULInHead(raw, binarySniffBytes) || !utf8.Valid(raw) {
		return FileStamp{}, NewError(ErrNotText, "the file is not UTF-8 text")
	}
	_, format := decodeEditable(raw)
	out := encodeEditable(content, format)
	if err := replaceAtomically(path, out, info.Mode().Perm()); err != nil {
		return FileStamp{}, err
	}
	stamp := FileStamp{Version: contentVersion(out), Size: int64(len(out))}
	if after, statErr := os.Stat(path); statErr == nil {
		stamp.MtimeNS = after.ModTime().UnixNano()
	}
	return stamp, nil
}

// replaceAtomically writes data to a temporary file next to path, flushes it,
// gives it the original mode and renames it over path, then flushes the
// directory where the platform allows. A crash leaves the old file or the new
// one, never half of either. Errors name no path (an os error would).
func replaceAtomically(path string, data []byte, mode os.FileMode) error {
	dir := filepath.Dir(path)
	tmp, err := os.CreateTemp(dir, ".fugue-save-*")
	if err != nil {
		return writeRefusal(err)
	}
	renamed := false
	defer func() {
		if !renamed {
			removeQuietly(tmp.Name())
		}
	}()
	if err := fillTemp(tmp, data, mode); err != nil {
		return err
	}
	if err := os.Rename(tmp.Name(), path); err != nil {
		return writeRefusal(err)
	}
	renamed = true
	syncDir(dir)
	return nil
}

func fillTemp(tmp *os.File, data []byte, mode os.FileMode) error {
	if err := tmp.Chmod(mode); err != nil {
		closeReadOnly(tmp)
		return writeRefusal(err)
	}
	if _, err := tmp.Write(data); err != nil {
		closeReadOnly(tmp)
		return writeRefusal(err)
	}
	if err := tmp.Sync(); err != nil {
		closeReadOnly(tmp)
		return writeRefusal(err)
	}
	if err := tmp.Close(); err != nil {
		return writeRefusal(err)
	}
	return nil
}

// removeQuietly deletes a leftover temporary file; if that fails too the stray
// dot-file is all that remains, and the save already failed with its own error.
func removeQuietly(path string) {
	if err := os.Remove(path); err != nil {
		return
	}
}

func writeRefusal(err error) error {
	if os.IsPermission(err) {
		return NewError(ErrFileReadOnly, "the directory or file is not writable")
	}
	return NewError(ErrWriteFailed, "the file could not be written")
}

// syncDir flushes the directory entry of a rename. Some platforms and file
// systems cannot sync a directory; the file itself is already flushed, so a
// failure only costs durability across a power cut.
func syncDir(dir string) {
	d, err := os.Open(dir) // #nosec G304 -- dir is the parent of a path confined by resolveFile.
	if err != nil {
		return
	}
	if err := d.Sync(); err != nil {
		closeReadOnly(d)
		return
	}
	closeReadOnly(d)
}
