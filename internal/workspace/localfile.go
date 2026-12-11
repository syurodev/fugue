package workspace

import (
	"context"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"unicode/utf8"
)

// The read-only local file read behind the transcript's file references
// (FUG-261, host-api §5.4). The path comes from a model or the user's own
// message, so it is untrusted data. Unlike ReadFile it accepts any absolute
// path the host user can read (owner decision, 2026-12-11), because a transcript
// legitimately names files such as ~/.claude/skills/...; what it never serves
// is Fugue's own runtime, data and home directories, and anything that is not
// a regular file or a directory. Every refusal is typed and carries neither the
// path nor any content.

// Kinds a ReadLocalFile answer can have.
const (
	LocalFileText      = "text"
	LocalFileBinary    = "binary"
	LocalFileTooLarge  = "too_large"
	LocalFileDirectory = "directory"
)

// LocalFile is one ReadLocalFile result. Content is set for the text kind only;
// ResolvedPath is the canonical absolute path (symlinks resolved) the caller
// may hand to the shell actions. Callers keep both out of logs, errors and
// audit metadata.
type LocalFile struct {
	Kind         string
	Content      string
	TotalLines   int64
	Language     string
	Truncated    bool
	SizeBytes    int64
	ResolvedPath string
	// RootRelativePath is ResolvedPath relative to the workspace root that holds
	// it, "" when the file is outside every root.
	RootRelativePath string
}

// ReadLocalFile reads one file, or describes one directory, for the viewer.
// A relative path is confined to the named root of the workspace like
// ReadFile; `~` and an absolute path may point anywhere outside Fugue's own
// directories. Symlinks are resolved before anything is opened and the final
// open refuses a symlink and never blocks on a FIFO or device. startLine and
// endLine are a 1-based inclusive range as in ReadFile.
func (s *Service) ReadLocalFile(ctx context.Context, workspaceID, rootName, path string, startLine, endLine int64) (*LocalFile, error) {
	if path == "" || strings.ContainsRune(path, 0) {
		return nil, NewError(ErrPathOutsideRoot, "the path is empty or invalid")
	}
	target, err := s.localFileTarget(ctx, workspaceID, rootName, path)
	if err != nil {
		return nil, err
	}
	if denyErr := s.denyOwnDirs(target); denyErr != nil {
		return nil, denyErr
	}
	out, err := readResolvedFile(target, startLine, endLine)
	if err != nil {
		return nil, err
	}
	out.RootRelativePath = s.rootRelative(ctx, workspaceID, target)
	return out, nil
}

// rootRelative names the resolved path relative to the first registered root
// that holds it; a missing root or an unreadable workspace leaves it empty.
func (s *Service) rootRelative(ctx context.Context, workspaceID, resolved string) string {
	ws, err := s.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return ""
	}
	for _, r := range ws.Roots {
		if IsRootMissing(r) {
			continue
		}
		root, evalErr := filepath.EvalSymlinks(r.Path)
		if evalErr != nil || !withinDir(root, resolved) {
			continue
		}
		if rel, relErr := filepath.Rel(root, resolved); relErr == nil {
			return filepath.ToSlash(rel)
		}
	}
	return ""
}

// localFileTarget resolves the requested path to a canonical absolute one.
func (s *Service) localFileTarget(ctx context.Context, workspaceID, rootName, path string) (string, error) {
	if path == "~" || strings.HasPrefix(path, "~/") || filepath.IsAbs(path) {
		return s.resolveAbsolute(ctx, workspaceID, path)
	}
	return s.confinedPath(ctx, workspaceID, rootName, path)
}

func (s *Service) resolveAbsolute(ctx context.Context, workspaceID, path string) (string, error) {
	// The workspace must exist even when the path is outside its roots: the
	// read belongs to a session of that workspace.
	if _, err := s.GetWorkspace(ctx, workspaceID); err != nil {
		return "", err
	}
	if path == "~" || strings.HasPrefix(path, "~/") {
		home, err := s.userHome("")
		if err != nil {
			return "", err
		}
		path = filepath.Join(home, strings.TrimPrefix(path, "~"))
	}
	if slices.Contains(strings.Split(filepath.ToSlash(path), "/"), "..") {
		return "", NewError(ErrPathOutsideRoot, "the path contains a parent reference")
	}
	resolved, err := filepath.EvalSymlinks(filepath.Clean(path))
	if err != nil {
		return "", NewError(ErrFileNotFound, "the path does not exist")
	}
	return resolved, nil
}

// denyOwnDirs refuses a resolved path inside Fugue's runtime, data or home
// directory: they hold the database and sockets, never something to preview.
func (s *Service) denyOwnDirs(resolved string) error {
	for _, dir := range []string{s.paths.RuntimeDir, s.paths.DataDir, s.paths.FugueHome} {
		if dir == "" {
			continue
		}
		if real, err := filepath.EvalSymlinks(dir); err == nil {
			dir = real
		}
		if resolved == dir || withinDir(dir, resolved) {
			return NewError(ErrPathDenied, "the path is inside a Fugue directory")
		}
	}
	return nil
}

func readResolvedFile(target string, startLine, endLine int64) (out *LocalFile, retErr error) {
	f, err := os.OpenFile(target, imageOpenFlags, 0) // #nosec G304 -- target was resolved and checked by ReadLocalFile.
	if err != nil {
		return nil, openRefusal(err)
	}
	defer func() {
		if cerr := f.Close(); cerr != nil && retErr == nil {
			retErr = WrapError(ErrFileNotFound, "close the file", cerr)
		}
	}()
	info, err := f.Stat()
	if err != nil {
		return nil, NewError(ErrFileNotFound, "the file could not be inspected")
	}
	if info.IsDir() {
		return &LocalFile{Kind: LocalFileDirectory, ResolvedPath: target}, nil
	}
	if !info.Mode().IsRegular() {
		return nil, NewError(ErrFileNotFound, "the path is not a regular file")
	}
	out = &LocalFile{Kind: LocalFileTooLarge, SizeBytes: info.Size(), ResolvedPath: target, Language: LanguageHint(target)}
	if info.Size() > FileReadMaxBytes {
		return out, nil
	}
	raw, err := io.ReadAll(io.LimitReader(f, FileReadMaxBytes+1))
	if err != nil {
		return nil, WrapError(ErrFileNotFound, "read the file", err)
	}
	if int64(len(raw)) > FileReadMaxBytes {
		// The file grew after the stat; the limit still holds.
		return out, nil
	}
	out.SizeBytes = int64(len(raw))
	if hasNULInHead(raw, binarySniffBytes) || !utf8.Valid(raw) {
		out.Kind = LocalFileBinary
		return out, nil
	}
	content := strings.TrimSuffix(string(raw), "\n")
	out.Kind = LocalFileText
	out.Content = content
	out.TotalLines = totalLines(content)
	out.Truncated = applyLineRange(&out.Content, out.TotalLines, startLine, endLine)
	return out, nil
}

func openRefusal(err error) error {
	if os.IsPermission(err) {
		return NewError(ErrFileNotFound, "the file is not readable")
	}
	return NewError(ErrFileNotFound, "the file could not be opened")
}
