package workspace

import (
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
)

const (
	createRel    = "queries/orders-1.sql"
	createBody   = "SELECT 1;\n"
	createNoRoot = "no-such-root"
)

func (e *editFixture) create(t *testing.T, root, rel, content string) (FileStamp, error) {
	t.Helper()
	return e.svc.CreateFile(t.Context(), e.wsID, root, rel, content)
}

// TestCreateFileMakesTheFoldersAndTheFile is the happy path of "New .sql file":
// the folders above the file are made, the text is exactly what was given, and the
// stamp is the one the editor's next read answers with.
func TestCreateFileMakesTheFoldersAndTheFile(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	stamp, err := e.create(t, testMainRoot, createRel, createBody)
	if err != nil {
		t.Fatalf("create: %v", err)
	}
	if got := string(readTestFile(t, filepath.Join(e.root, createRel))); got != createBody {
		t.Fatalf("file = %q, want %q", got, createBody)
	}
	read, err := e.svc.ReadFile(t.Context(), e.wsID, testMainRoot, createRel, 0, 0)
	if err != nil || read.Stamp.Version != stamp.Version || stamp.Size != int64(len(createBody)) || read.ReadOnlyReason != "" {
		t.Fatalf("read after create = (%+v, %v), stamp %+v", read, err, stamp)
	}
	// With one root the name may be left out, as a read does.
	if _, err := e.create(t, "", "other/two.sql", ""); err == nil || CodeOf(err) != ErrRootInvalid {
		t.Fatalf("an unnamed root with two roots: error = %v, want root_invalid", err)
	}
}

// TestCreateFileNeverReplacesAnything is the heart of the safety: a file, a
// folder, a symlink and a dangling symlink at the path all refuse with
// file_exists and leave what was there alone.
func TestCreateFileNeverReplacesAnything(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	existing := e.put(t, e.root, "keep.sql", []byte("MINE"), 0o600)
	outside := e.put(t, e.outside, "target.txt", []byte("OUTSIDE"), 0o600)
	if err := os.Mkdir(filepath.Join(e.root, "adir"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(e.root, "link.sql")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(e.outside, "missing.txt"), filepath.Join(e.root, "dangling.sql")); err != nil {
		t.Fatal(err)
	}
	for _, rel := range []string{"keep.sql", "adir", "link.sql", "dangling.sql"} {
		if _, err := e.create(t, testMainRoot, rel, "REPLACED"); CodeOf(err) != ErrFileExists {
			t.Fatalf("%s: error = %v, want file_exists", rel, err)
		}
	}
	if got := string(readTestFile(t, existing)); got != "MINE" {
		t.Fatalf("an existing file was changed to %q", got)
	}
	if got := string(readTestFile(t, outside)); got != "OUTSIDE" {
		t.Fatalf("a file behind a symlink was changed to %q", got)
	}
	if _, err := os.Stat(filepath.Join(e.outside, "missing.txt")); !os.IsNotExist(err) {
		t.Fatalf("a dangling symlink was followed: %v", err)
	}
}

// TestCreateFileStaysInsideWritableRoots: escapes, protected paths, read-only roots
// and bad input are typed refusals, and nothing is made.
func TestCreateFileStaysInsideWritableRoots(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	if err := os.Symlink(e.outside, filepath.Join(e.root, "out-dir")); err != nil {
		t.Fatal(err)
	}
	cases := map[string]struct {
		root, path string
		want       Code
	}{
		"parent segment":          {testMainRoot, "../outside/new.sql", ErrPathOutsideRoot},
		"dotdot in the middle":    {testMainRoot, "a/../../outside/new.sql", ErrPathOutsideRoot},
		"absolute path":           {testMainRoot, filepath.Join(e.outside, "new.sql"), ErrPathOutsideRoot},
		"through a symlinked dir": {testMainRoot, "out-dir/new.sql", ErrPathOutsideRoot},
		"no path":                 {testMainRoot, "", ErrPathOutsideRoot},
		"the root itself":         {testMainRoot, ".", ErrPathOutsideRoot},
		"a NUL byte":              {testMainRoot, "a\x00.sql", ErrPathOutsideRoot},
		"git folder":              {testMainRoot, ".git/hooks/pre-commit", ErrFileReadOnly},
		"git in the middle":       {testMainRoot, "sub/.GIT/x.sql", ErrFileReadOnly},
		"read-only root":          {editRoRoot, "new.sql", ErrFileReadOnly},
		"missing root":            {createNoRoot, "new.sql", ErrRootInvalid},
	}
	for name, tc := range cases {
		if _, err := e.create(t, tc.root, tc.path, "x"); CodeOf(err) != tc.want {
			t.Fatalf("%s: error = %v, want %s", name, err, tc.want)
		}
	}
	if entries, err := os.ReadDir(e.outside); err != nil || len(entries) != 0 {
		t.Fatalf("something was made outside the root: %v %v", entries, err)
	}
	if entries, err := os.ReadDir(e.roRoot); err != nil || len(entries) != 0 {
		t.Fatalf("something was made in the read-only root: %v %v", entries, err)
	}
	if _, err := os.Stat(filepath.Join(e.root, ".git", "hooks")); !os.IsNotExist(err) {
		t.Fatalf("a protected folder was made: %v", err)
	}
}

// TestCreateFileRefusesContentThatIsTooLargeOrNotText: the limits of a save apply.
func TestCreateFileRefusesContentThatIsTooLargeOrNotText(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	if _, err := e.create(t, testMainRoot, "big.sql", strings.Repeat("x", FileReadMaxBytes+1)); CodeOf(err) != ErrFileTooLarge {
		t.Fatalf("over-limit error = %v", err)
	}
	if _, err := e.create(t, testMainRoot, "bin.sql", "a\xffb"); CodeOf(err) != ErrNotText {
		t.Fatalf("invalid UTF-8 error = %v", err)
	}
	if _, err := e.create(t, testMainRoot, "file.sql/inside.sql", "x"); err != nil {
		t.Fatalf("a folder named like a file is allowed: %v", err)
	}
	// A path component that is a file cannot become a folder: something is there.
	if _, err := e.create(t, testMainRoot, "file.sql/inside.sql/deeper.sql", "x"); CodeOf(err) != ErrFileExists {
		t.Fatalf("a file as a folder: error = %v, want file_exists", err)
	}
}

// TestCreateFileKeepsContentOutOfLogsAndErrors: the text of the new file is data,
// not a log line, and no error names it or the path.
func TestCreateFileKeepsContentOutOfLogsAndErrors(t *testing.T) {
	t.Parallel()
	var logs testutil.SyncBuffer
	e := newEditFixture(t, WithLogger(slog.New(slog.NewTextHandler(&logs, &slog.HandlerOptions{Level: slog.LevelDebug}))))
	if _, err := e.create(t, testMainRoot, "ok.sql", editSecret); err != nil {
		t.Fatal(err)
	}
	for _, rel := range []string{"ok.sql", "../x.sql", ".git/x.sql"} {
		_, err := e.create(t, testMainRoot, rel, editSecret)
		if err == nil {
			t.Fatalf("%s: expected a refusal", rel)
		}
		if strings.Contains(err.Error(), editSecret) || strings.Contains(err.Error(), e.root) {
			t.Fatalf("%s: error %q leaks content or the path", rel, err)
		}
	}
	if strings.Contains(logs.String(), editSecret) {
		t.Fatalf("log holds the content: %s", logs.String())
	}
}
