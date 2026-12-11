package workspace

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/testutil"
)

const (
	editRoRoot     = "docs"
	editSecret     = "TOP-SECRET-BODY-4711"
	editBase       = "line one\nline two"
	editPlainRel   = "plain.txt"
	editEscapePath = "../outside/secret.txt"
)

// editFixture is a workspace with one writable root (main), one read-only root
// (docs) and a directory outside both.
type editFixture struct {
	*testFixture
	wsID    string
	root    string
	roRoot  string
	outside string
}

func newEditFixture(t *testing.T, opts ...ServiceOption) *editFixture {
	t.Helper()
	f := newTestFixture(t, opts...)
	e := &editFixture{
		testFixture: f, root: filepath.Join(f.tempDir, "repo"),
		roRoot: filepath.Join(f.tempDir, "docs"), outside: filepath.Join(f.tempDir, "outside"),
	}
	for _, dir := range []string{e.root, filepath.Join(e.root, ".git"), e.roRoot, e.outside} {
		if err := os.MkdirAll(dir, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	ws, err := f.svc.CreateWorkspace(t.Context(), CreateWorkspaceRequest{
		Name: "editing", HomeDir: filepath.Join(f.tempDir, "userhome"),
		Roots: []RootSpec{
			{Name: testMainRoot, Path: e.root, Access: AccessReadWrite},
			{Name: editRoRoot, Path: e.roRoot, Access: AccessReadOnly},
		},
	})
	if err != nil {
		t.Fatalf("create workspace: %v", err)
	}
	e.wsID = ws.ID
	return e
}

func (e *editFixture) put(t *testing.T, dir, name string, content []byte, mode os.FileMode) string {
	t.Helper()
	path := filepath.Join(dir, name)
	if err := os.WriteFile(path, content, mode); err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(path, mode); err != nil {
		t.Fatal(err)
	}
	return path
}

func (e *editFixture) read(t *testing.T, rel string) *FileRead {
	t.Helper()
	got, err := e.svc.ReadFile(t.Context(), e.wsID, testMainRoot, rel, 0, 0)
	if err != nil {
		t.Fatalf("read %s: %v", rel, err)
	}
	return got
}

func (e *editFixture) write(t *testing.T, rel, base, content string) (FileStamp, error) {
	t.Helper()
	return e.svc.WriteFile(t.Context(), e.wsID, testMainRoot, rel, base, content)
}

func readTestFile(t *testing.T, path string) []byte {
	t.Helper()
	raw, err := os.ReadFile(path) // #nosec G304 -- a file the test wrote in its own temp directory.
	if err != nil {
		t.Fatal(err)
	}
	return raw
}

func listTestDir(t *testing.T, dir string) []os.DirEntry {
	t.Helper()
	entries, err := os.ReadDir(dir)
	if err != nil {
		t.Fatal(err)
	}
	return entries
}

func sha(raw []byte) string {
	sum := sha256.Sum256(raw)
	return hex.EncodeToString(sum[:])
}

// TestReadFileReportsTheEditorFields pins the extended read: version is the
// SHA-256 of the bytes on disk, the format flags describe the file, and the
// buffer is LF text without BOM or final newline.
func TestReadFileReportsTheEditorFields(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	raw := []byte("\xef\xbb\xbfone\r\ntwo\r\n")
	e.put(t, e.root, "crlf.txt", raw, 0o600)
	got := e.read(t, "crlf.txt")
	want := FileRead{
		Content: "one\ntwo", TotalLines: 2, Language: langText,
		Stamp:  FileStamp{Version: sha(raw), Size: int64(len(raw))},
		Format: FileFormat{LineEnding: LineEndingCRLF, BOM: true, FinalNewline: true},
	}
	got.Stamp.MtimeNS = 0
	if diff := cmp.Diff(want, *got); diff != "" {
		t.Fatalf("read mismatch (-want +got):\n%s", diff)
	}
}

func TestReadFileReadOnlyReasons(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	e.put(t, e.roRoot, "ro.md", []byte("x"), 0o600)
	e.put(t, filepath.Join(e.root, ".git"), "config", []byte("[core]"), 0o600)
	e.put(t, e.root, "big.txt", []byte(strings.Repeat("é", FileReadMaxBytes)), 0o600)
	e.put(t, e.root, editPlainRel, []byte("x"), 0o600)
	cases := map[string]struct{ root, path, reason string }{
		"readonly root": {editRoRoot, "ro.md", ReadOnlyRootReadOnly},
		"git":           {testMainRoot, ".git/config", ReadOnlyProtectedPath},
		"too large":     {testMainRoot, "big.txt", ReadOnlyTooLarge},
		"writable":      {testMainRoot, editPlainRel, ""},
	}
	for name, tc := range cases {
		got, err := e.svc.ReadFile(t.Context(), e.wsID, tc.root, tc.path, 0, 0)
		if err != nil || got.ReadOnlyReason != tc.reason {
			t.Fatalf("%s = (%+v, %v), want reason %q", name, got, err, tc.reason)
		}
	}
	big := e.read(t, "big.txt")
	if !big.Truncated || len(big.Content) > FileReadMaxBytes || big.Stamp.Version != "" {
		t.Fatalf("over-limit read = truncated %v, %d bytes, version %q", big.Truncated, len(big.Content), big.Stamp.Version)
	}
}

// TestWriteFilePreservesModeEndingsBOMAndFinalNewline is the preservation half
// of FE-E02: a save gives back every byte of format the read took away.
func TestWriteFilePreservesModeEndingsBOMAndFinalNewline(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	cases := map[string]struct {
		raw, content, want string
		mode               os.FileMode
	}{
		"crlf bom no final newline": {"\xef\xbb\xbfa\r\nb", "a\nb\nc  ", "\xef\xbb\xbfa\r\nb\r\nc  ", 0o640},
		"lf final newline":          {"a\nb\n", "a\n\nb\n", "a\n\nb\n\n", 0o755},
		"zero bytes":                {"", "", "", 0o600},
		"trailing blanks":           {"x\n", "x \t\n  ", "x \t\n  \n", 0o600},
	}
	for name, tc := range cases {
		path := e.put(t, e.root, "f.txt", []byte(tc.raw), tc.mode)
		before := e.read(t, "f.txt")
		stamp, err := e.write(t, "f.txt", before.Stamp.Version, tc.content)
		if err != nil {
			t.Fatalf("%s: write: %v", name, err)
		}
		disk := readTestFile(t, path)
		info, statErr := os.Stat(path)
		if statErr != nil {
			t.Fatal(statErr)
		}
		if string(disk) != tc.want || info.Mode().Perm() != tc.mode || stamp.Version != sha(disk) || stamp.Size != int64(len(disk)) {
			t.Fatalf("%s: disk %q mode %v stamp %+v, want %q mode %v", name, disk, info.Mode().Perm(), stamp, tc.want, tc.mode)
		}
	}
	for _, ent := range listTestDir(t, e.root) {
		if strings.HasPrefix(ent.Name(), ".fugue-save-") {
			t.Fatalf("temporary file %s left behind", ent.Name())
		}
	}
}

// TestWriteFileRefusesAStaleBaseVersion is the conditional half of FE-E02.
func TestWriteFileRefusesAStaleBaseVersion(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	path := e.put(t, e.root, editPlainRel, []byte(editBase), 0o600)
	stale := e.read(t, editPlainRel).Stamp.Version
	other := []byte("changed by an agent")
	e.put(t, e.root, editPlainRel, other, 0o600)

	_, err := e.write(t, editPlainRel, stale, "mine")
	var domain *Error
	if CodeOf(err) != ErrFileChanged || !errors.As(err, &domain) || domain.Version != sha(other) {
		t.Fatalf("stale write error = %v, want file_changed carrying %s", err, sha(other))
	}
	if disk := readTestFile(t, path); !bytes.Equal(disk, other) {
		t.Fatalf("a refused save changed the file to %q", disk)
	}

	// Same bytes, later mtime (a touch): the hash decides, so the save goes through.
	e.put(t, e.root, "touched.txt", []byte(editBase), 0o600)
	version := e.read(t, "touched.txt").Stamp.Version
	later := time.Unix(2_000_000_000, 0)
	if err := os.Chtimes(filepath.Join(e.root, "touched.txt"), later, later); err != nil {
		t.Fatal(err)
	}
	if _, err := e.write(t, "touched.txt", version, "touched mine"); err != nil {
		t.Fatalf("write after a touch: %v", err)
	}
}

// TestWriteFileRefusesPathsOutsideWritableRoots is FE-E01's write half: every
// refusal is typed and no file changes.
func TestWriteFileRefusesPathsOutsideWritableRoots(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	secret := e.put(t, e.outside, "secret.txt", []byte("outside"), 0o600)
	e.put(t, e.roRoot, "ro.md", []byte("ro"), 0o600)
	gitConfig := e.put(t, filepath.Join(e.root, ".git"), "config", []byte("[core]"), 0o600)
	if err := os.Symlink(secret, filepath.Join(e.root, "link-out.txt")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(e.roRoot, "ro.md"), filepath.Join(e.root, "link-ro.md")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(gitConfig, filepath.Join(e.root, "link-git")); err != nil {
		t.Fatal(err)
	}
	e.put(t, e.root, "bin.dat", []byte("a\x00b"), 0o600)
	if err := os.Mkdir(filepath.Join(e.root, "adir"), 0o700); err != nil {
		t.Fatal(err)
	}
	cases := map[string]struct {
		root, path string
		want       Code
	}{
		"dotdot":         {testMainRoot, editEscapePath, ErrPathOutsideRoot},
		"absolute":       {testMainRoot, secret, ErrPathOutsideRoot},
		"symlink out":    {testMainRoot, "link-out.txt", ErrPathOutsideRoot},
		"symlink to ro":  {testMainRoot, "link-ro.md", ErrPathOutsideRoot},
		"git":            {testMainRoot, ".git/config", ErrFileReadOnly},
		"symlink to git": {testMainRoot, "link-git", ErrFileReadOnly},
		"readonly root":  {editRoRoot, "ro.md", ErrFileReadOnly},
		"missing":        {testMainRoot, "gone.txt", ErrFileNotFound},
		"dir target":     {testMainRoot, "adir", ErrFileNotFound},
		"unknown root":   {"nope", "x", ErrRootInvalid},
	}
	for name, tc := range cases {
		_, err := e.svc.WriteFile(t.Context(), e.wsID, tc.root, tc.path, strings.Repeat("0", 64), "pwned")
		if CodeOf(err) != tc.want {
			t.Fatalf("%s: error = %v, want %s", name, err, tc.want)
		}
	}
	if _, err := e.write(t, "bin.dat", sha([]byte("a\x00b")), "text"); CodeOf(err) != ErrNotText {
		t.Fatalf("binary file error = %v, want not_text", err)
	}
	for path, want := range map[string]string{secret: "outside", gitConfig: "[core]", filepath.Join(e.roRoot, "ro.md"): "ro"} {
		if disk := readTestFile(t, path); string(disk) != want {
			t.Fatalf("%s was changed to %q", path, disk)
		}
	}
	if _, err := e.write(t, "bin.dat", "x", strings.Repeat("x", FileReadMaxBytes+1)); CodeOf(err) != ErrFileTooLarge {
		t.Fatalf("over-limit content error = %v", err)
	}
}

// TestWriteFileKeepsContentOutOfLogsAndErrors is FE-E08 for the domain: at
// debug level, with every failure kind, neither the buffer nor the file's old
// text appears in a log line or an error message.
func TestWriteFileKeepsContentOutOfLogsAndErrors(t *testing.T) {
	t.Parallel()
	var logs testutil.SyncBuffer
	e := newEditFixture(t, WithLogger(slog.New(slog.NewTextHandler(&logs, &slog.HandlerOptions{Level: slog.LevelDebug}))))
	e.put(t, e.root, editPlainRel, []byte(editSecret+" on disk"), 0o600)
	base := e.read(t, editPlainRel).Stamp.Version
	var msgs []string
	collect := func(err error) {
		if err != nil {
			msgs = append(msgs, err.Error())
		}
	}
	_, err := e.write(t, editPlainRel, strings.Repeat("0", 64), editSecret+" new")
	collect(err)
	_, err = e.write(t, editPlainRel, base, editSecret+" saved")
	collect(err)
	_, err = e.svc.WriteFile(t.Context(), e.wsID, testMainRoot, ".git/config", base, editSecret)
	collect(err)
	_, err = e.svc.WriteFile(t.Context(), e.wsID, testMainRoot, "../elsewhere", base, editSecret)
	collect(err)
	for _, text := range append(msgs, logs.String()) {
		if strings.Contains(text, editSecret) {
			t.Fatalf("file content reached a log or an error: %q", text)
		}
	}
	if !strings.Contains(logs.String(), "workspace file saved") {
		t.Fatalf("the debug save line is missing: %q", logs.String())
	}
}

func TestReplaceAtomicallyLeavesTheOldFileAndNoTemporaryWhenItFails(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	target := filepath.Join(dir, "target")
	if err := os.MkdirAll(filepath.Join(target, "child"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := replaceAtomically(target, []byte("new"), 0o600); CodeOf(err) != ErrWriteFailed {
		t.Fatalf("replace over a directory error = %v", err)
	}
	entries := listTestDir(t, dir)
	if len(entries) != 1 || entries[0].Name() != "target" {
		t.Fatalf("directory after a failed replace = %v, want only the target", entries)
	}
}

// TestMixedLineEndingsRoundTripLosslessly pins that a file with both CRLF and
// bare LF lines is never rewritten in one style: an unchanged buffer saves the
// same bytes and an edit changes only the edited line.
func TestMixedLineEndingsRoundTripLosslessly(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	raw := "\xef\xbb\xbfone\r\ntwo\nthree\r\nfour\r\n"
	path := e.put(t, e.root, "mixed.txt", []byte(raw), 0o640)
	got := e.read(t, "mixed.txt")
	if got.Format.LineEnding != LineEndingMixed || !got.Format.BOM || got.Content != "one\r\ntwo\nthree\r\nfour\r\n" {
		t.Fatalf("read = %+v, want mixed with the bytes as read", got)
	}
	if _, err := e.write(t, "mixed.txt", got.Stamp.Version, got.Content); err != nil {
		t.Fatal(err)
	}
	if disk := readTestFile(t, path); string(disk) != raw {
		t.Fatalf("an unchanged buffer saved %q, want the original bytes", disk)
	}
	edited := strings.Replace(got.Content, "three", "THREE", 1)
	if _, err := e.write(t, "mixed.txt", sha([]byte(raw)), edited); err != nil {
		t.Fatal(err)
	}
	if disk, want := readTestFile(t, path), "\xef\xbb\xbfone\r\ntwo\nTHREE\r\nfour\r\n"; string(disk) != want {
		t.Fatalf("after one edit disk = %q, want %q", disk, want)
	}
}
