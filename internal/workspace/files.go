package workspace

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"io"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"unicode/utf8"
)

// The read-only file and directory reads of host-api v0.18 §5.4: the app's
// viewer asks the host, the host confines every path to the workspace's
// registered roots and never caches content. Transcript paths are untrusted
// data; every rule here assumes the caller got the path from a model.

const (
	// FileReadMaxBytes is the per-read size limit; larger files are refused
	// with ErrFileTooLarge (host-api §5.4).
	FileReadMaxBytes = 1 << 20
	// FileHashMaxBytes is the upper bound for streamed content hashing by
	// HashFile (64 MiB), bounding disk I/O while supporting binary and large
	// files.
	FileHashMaxBytes = 64 << 20
	// DirListMaxEntries caps one directory listing.
	DirListMaxEntries = 1000
	// binarySniffBytes is how much of the head a binary check inspects.
	binarySniffBytes = 8 * 1024
)

// FileRead is one confined ReadWorkspaceFile result. Content is UTF-8 text with
// LF line endings, no BOM and no final newline (Format restores them on save);
// callers must keep it out of logs, errors and audit metadata.
type FileRead struct {
	Content    string
	TotalLines int64
	Language   string
	Truncated  bool
	// Stamp.Version is empty for a file above the read limit.
	Stamp  FileStamp
	Format FileFormat
	// ReadOnlyReason is why the editor may not save the file, "" when it may.
	ReadOnlyReason string
}

// DirEntry is one listed directory entry (host-api §5.4).
type DirEntry struct {
	Name string
	Kind string // "file" or "dir"
	Size int64
	// Ignored is set for an entry that matches a .gitignore of the root or the
	// workspace's files.exclude, or that lies in such a directory (ignore.go).
	Ignored bool
}

// ReadFile reads a UTF-8 text file inside one of the workspace's registered
// roots. The path is root-relative; absolute paths, ".." escapes and
// symlinks resolving outside the root are refused with ErrPathOutsideRoot.
// startLine and endLine are a 1-based inclusive range; zero on either bound
// means "from the first line" / "to the last line". A file above the 1 MiB
// limit answers its first 1 MiB, truncated and read-only (file editor §5.1).
func (s *Service) ReadFile(ctx context.Context, workspaceID, rootName, path string, startLine, endLine int64) (*FileRead, error) {
	target, err := s.resolveFile(ctx, workspaceID, rootName, path)
	if err != nil {
		return nil, err
	}
	f, info, err := openRegular(target.Path)
	if err != nil {
		return nil, err
	}
	defer closeReadOnly(f)
	raw, readErr := io.ReadAll(io.LimitReader(f, FileReadMaxBytes+1))
	if readErr != nil {
		return nil, NewError(ErrFileNotFound, "the file could not be read")
	}
	tooLarge := len(raw) > FileReadMaxBytes
	if tooLarge {
		raw = validUTF8Prefix(raw[:FileReadMaxBytes])
	}
	if hasNULInHead(raw, binarySniffBytes) || !utf8.Valid(raw) {
		return nil, NewError(ErrNotText, "the file is not UTF-8 text")
	}
	content, format := decodeEditable(raw)
	out := &FileRead{
		Content: content, TotalLines: totalLines(content), Language: LanguageHint(path), Format: format,
		Stamp: FileStamp{Size: info.Size(), MtimeNS: info.ModTime().UnixNano()}, ReadOnlyReason: target.readOnlyReason(),
	}
	if tooLarge {
		out.Truncated, out.Format.FinalNewline = true, false
		if out.ReadOnlyReason == "" {
			out.ReadOnlyReason = ReadOnlyTooLarge
		}
	} else {
		out.Stamp.Version = contentVersion(raw)
	}
	if applyLineRange(&out.Content, out.TotalLines, startLine, endLine) {
		out.Truncated = true
	}
	return out, nil
}

// validUTF8Prefix drops a trailing, cut-off rune so a prefix of valid UTF-8
// text stays valid.
func validUTF8Prefix(raw []byte) []byte {
	for cut := 0; cut < utf8.UTFMax && cut < len(raw); cut++ {
		if utf8.Valid(raw[:len(raw)-cut]) {
			return raw[:len(raw)-cut]
		}
	}
	return raw
}

// HashFile computes the lowercase hex SHA-256 digest of a file inside one of
// the workspace's registered roots by streaming raw bytes (C-06). It enforces
// the same root-confinement rules as ReadFile without UTF-8 checks, trailing
// newline trimming, or the 1 MiB text read limit, bounded by FileHashMaxBytes
// (64 MiB).
func (s *Service) HashFile(ctx context.Context, workspaceID, rootName, path string) (digest string, retErr error) {
	target, err := s.confinedPath(ctx, workspaceID, rootName, path)
	if err != nil {
		return "", err
	}
	info, err := os.Stat(target)
	if err != nil {
		if os.IsNotExist(err) {
			return "", NewError(ErrFileNotFound, "the file does not exist in the workspace root")
		}
		return "", WrapError(ErrFileNotFound, "stat the file", err)
	}
	// Only a regular file: opening a FIFO or device an agent anchored would
	// block the host goroutine (memory anchors come from agent writes).
	if !info.Mode().IsRegular() {
		return "", NewError(ErrFileNotFound, "the path is not a regular file")
	}
	if info.Size() > FileHashMaxBytes {
		return "", NewError(ErrFileTooLarge, "the file exceeds the 64 MiB hash limit")
	}
	f, err := os.OpenInRoot(filepath.Dir(target), filepath.Base(target))
	if err != nil {
		if os.IsNotExist(err) {
			return "", NewError(ErrFileNotFound, "the file does not exist in the workspace root")
		}
		return "", WrapError(ErrFileNotFound, "open the file", err)
	}
	defer func() {
		if cerr := f.Close(); cerr != nil && retErr == nil {
			retErr = WrapError(ErrFileNotFound, "close the file", cerr)
		}
	}()
	h := sha256.New()
	n, err := io.Copy(h, io.LimitReader(f, FileHashMaxBytes+1))
	if err != nil {
		return "", WrapError(ErrFileNotFound, "hash the file", err)
	}
	if n > FileHashMaxBytes {
		return "", NewError(ErrFileTooLarge, "the file exceeds the 64 MiB hash limit")
	}
	return hex.EncodeToString(h.Sum(nil)), nil
}

func totalLines(content string) int64 {
	if content == "" {
		return 0
	}
	return int64(strings.Count(content, "\n")) + 1
}

// applyLineRange clips content to the 1-based inclusive [startLine, endLine]
// range in place and reports whether any content was cut. A bound of zero
// means unset; out-of-range or inverted ranges are left unclipped and report
// no cut, so a caller asking for lines of an empty file still reads it whole.
func applyLineRange(content *string, total, startLine, endLine int64) bool {
	if startLine <= 0 && endLine <= 0 {
		return false
	}
	if endLine > 0 && startLine > 0 && endLine < startLine {
		return false
	}
	first := max(startLine, 1)
	last := total
	if endLine > 0 {
		last = min(endLine, total)
	}
	if first > total || first == 1 && last == total {
		return false
	}
	parts := strings.Split(*content, "\n")
	*content = strings.Join(parts[first-1:min(last, int64(len(parts)))], "\n")
	return true
}

// ListDir lists one directory inside a registered root, sorted by name and
// capped at DirListMaxEntries. An empty path lists the root itself.
func (s *Service) ListDir(ctx context.Context, workspaceID, rootName, path string) ([]DirEntry, error) {
	if path == "" {
		path = "."
	}
	target, err := s.confinedPath(ctx, workspaceID, rootName, path)
	if err != nil {
		return nil, err
	}
	entries, err := os.ReadDir(target)
	if err != nil {
		if os.IsNotExist(err) {
			return nil, NewError(ErrFileNotFound, "the directory does not exist in the workspace root")
		}
		return nil, WrapError(ErrFileNotFound, "list the directory", err)
	}
	sort.Slice(entries, func(i, j int) bool { return entries[i].Name() < entries[j].Name() })
	out := make([]DirEntry, 0, min(len(entries), DirListMaxEntries))
	for _, e := range entries {
		if len(out) == DirListMaxEntries {
			break
		}
		entry := DirEntry{Name: e.Name(), Kind: "file"}
		if e.Type().IsDir() {
			entry.Kind = "dir"
		} else if info, statErr := e.Info(); statErr == nil {
			entry.Size = info.Size()
		}
		out = append(out, entry)
	}
	s.markIgnored(ctx, workspaceID, rootName, target, out)
	return out, nil
}

// confinedPath resolves a root-relative transcript path to a real path inside
// the root's canonical directory (host-api §5.4): reject absolute paths,
// normalize, resolve symlinks on the result, then require the resolved path
// to stay inside the resolved registered root.
func (s *Service) confinedPath(ctx context.Context, workspaceID, rootName, path string) (string, error) {
	if path == "" {
		return "", NewError(ErrPathOutsideRoot, "the path is empty")
	}
	if filepath.IsAbs(path) || strings.ContainsRune(path, 0) {
		return "", NewError(ErrPathOutsideRoot, "the path must be relative to the workspace root")
	}
	rootPath, err := s.confinedRoot(ctx, workspaceID, rootName)
	if err != nil {
		return "", err
	}
	return resolveInsideRoot(rootPath, path)
}

// confinedRoot resolves the named root of the workspace to its canonical
// on-disk directory, refusing unknown names and missing roots.
func (s *Service) confinedRoot(ctx context.Context, workspaceID, rootName string) (string, error) {
	ws, err := s.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return "", err
	}
	targetName, resolveErr := resolveTargetRootName(ws.Roots, rootName)
	if resolveErr != nil {
		return "", resolveErr
	}
	idx := slices.IndexFunc(ws.Roots, func(r Root) bool { return r.Name == targetName })
	if idx == -1 {
		return "", NewError(ErrRootInvalid, "root not found in the workspace")
	}
	root := ws.Roots[idx]
	if IsRootMissing(root) {
		return "", NewError(ErrRootMissing, "the root is missing on disk")
	}
	resolvedRoot, err := filepath.EvalSymlinks(root.Path)
	if err != nil {
		return "", WrapError(ErrRootMissing, "resolve the root", err)
	}
	return resolvedRoot, nil
}

// resolveInsideRoot normalizes a root-relative path, resolves symlinks on
// the join, and refuses anything resolving outside the root: a ".." escape
// before the join and a resolved path outside after it both fail with one
// code (host-api §5.4).
func resolveInsideRoot(resolvedRoot, path string) (string, error) {
	clean := filepath.Clean(path)
	if clean == ".." || strings.HasPrefix(clean, ".."+string(filepath.Separator)) {
		return "", NewError(ErrPathOutsideRoot, "the path escapes the workspace root")
	}
	resolved, err := filepath.EvalSymlinks(filepath.Join(resolvedRoot, clean))
	if err != nil {
		if os.IsNotExist(err) {
			return "", NewError(ErrFileNotFound, "the path does not exist in the workspace root")
		}
		return "", WrapError(ErrFileNotFound, "resolve the path", err)
	}
	rel, relErr := filepath.Rel(resolvedRoot, resolved)
	if relErr != nil || rel == "." && clean != "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return "", NewError(ErrPathOutsideRoot, "the path resolves outside the workspace root")
	}
	return resolved, nil
}

func hasNULInHead(raw []byte, head int) bool {
	n := min(len(raw), head)
	for _, b := range raw[:n] {
		if b == 0 {
			return true
		}
	}
	return false
}

// Language names LanguageHint returns for more than one extension, named so
// the extension table carries no duplicate literals.
const (
	langBash       = "bash"
	langCPP        = "cpp"
	langGo         = "go"
	langJavaScript = "javascript"
	langMarkdown   = "markdown"
	langText       = "text"
	langTypeScript = "typescript"
)

// LanguageHint suggests a language name from the file's extension (host-api
// §5.4), matching the viewer's chroma roles; known special filenames return
// their own language, everything else "text".
func LanguageHint(path string) string {
	trimmed := strings.TrimSpace(path)
	name := strings.ToLower(filepath.Base(trimmed))
	switch {
	case name == "dockerfile" || strings.HasPrefix(name, "dockerfile."):
		return "dockerfile"
	case name == "makefile" || strings.HasPrefix(name, "makefile."):
		return "makefile"
	case name == "go.mod" || name == "go.sum" || name == "go.work":
		return langGo
	}
	lang, ok := languageHints()[strings.ToLower(filepath.Ext(trimmed))]
	if !ok {
		return langText
	}
	return lang
}

// languageHints maps file extensions to language names (host-api §5.4).
func languageHints() map[string]string {
	return map[string]string{
		".go": langGo, ".ts": langTypeScript, ".tsx": langTypeScript,
		".js": langJavaScript, ".jsx": langJavaScript, ".py": "python",
		".rs": "rust", ".rb": "ruby", ".java": "java", ".kt": "kotlin",
		".swift": "swift", ".c": "c", ".h": "c", ".cpp": langCPP, ".cc": langCPP,
		".hpp": langCPP, ".cs": "csharp", ".php": "php", ".json": "json",
		".yaml": "yaml", ".yml": "yaml", ".toml": "toml", ".sql": "sql",
		".proto": "protobuf", ".sh": langBash, ".bash": langBash, ".zsh": langBash,
		".md": langMarkdown, ".mdx": langMarkdown, ".css": "css", ".scss": "scss",
		".html": "html", ".xml": "xml", ".lua": "lua",
	}
}
