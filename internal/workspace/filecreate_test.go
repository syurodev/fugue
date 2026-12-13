package workspace

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const (
	createRel    = "queries/orders-1.sql"
	createNoRoot = "no-such-root"
)

func (e *editFixture) create(t *testing.T, root, rel, content string) (FileStamp, error) {
	t.Helper()
	return e.svc.CreateFile(t.Context(), e.wsID, root, rel, content)
}

// wantNothingMade fails when a refused create left a file or a folder behind.
func (e *editFixture) wantNothingMade(t *testing.T, rel string) {
	t.Helper()
	if _, err := os.Lstat(filepath.Join(e.root, rel)); !os.IsNotExist(err) {
		t.Fatalf("%s exists after a refused create: %v", rel, err)
	}
}

// TestCreateFileMakesTheFoldersAndAnEmptyFile is the happy path of "New .sql
// file": the folders above the file are made and the file is empty.
func TestCreateFileMakesTheFoldersAndAnEmptyFile(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	stamp, err := e.create(t, testMainRoot, createRel, "")
	if err != nil {
		t.Fatalf("create: %v", err)
	}
	if got := readTestFile(t, filepath.Join(e.root, createRel)); len(got) != 0 {
		t.Fatalf("file = %q, want empty", got)
	}
	read, err := e.svc.ReadFile(t.Context(), e.wsID, testMainRoot, createRel, 0, 0)
	if err != nil || read.Stamp.Version != stamp.Version || stamp.Size != 0 || read.ReadOnlyReason != "" {
		t.Fatalf("read after create = (%+v, %v), stamp %+v", read, err, stamp)
	}
	// The extension may be in any case, and a plain name with dots, dashes and digits is fine.
	for _, rel := range []string{"a/B.SQL", "a/orders-2.v1_x.Sql", "日本語.sql"} {
		if _, err := e.create(t, testMainRoot, rel, ""); err != nil {
			t.Fatalf("%s: %v", rel, err)
		}
	}
	if _, err := e.create(t, "", "other/two.sql", ""); CodeOf(err) != ErrRootInvalid {
		t.Fatalf("an unnamed root with two roots: error = %v, want root_invalid", err)
	}
}

// TestCreateFileRefusesEveryNameThatIsNotAPlainSQLFile: the renderer must not be
// able to drop a hook, a workflow, a build file or a settings file into a project.
func TestCreateFileRefusesEveryNameThatIsNotAPlainSQLFile(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	refused := map[string]string{
		"claude settings":          ".claude/settings.local.json",
		"mcp config":               ".mcp.json",
		"envrc":                    ".envrc",
		"makefile":                 "Makefile",
		"workflow":                 ".github/workflows/x.yml",
		"husky hook":               ".husky/pre-commit",
		"node_modules bin":         "node_modules/.bin/tsc",
		"other extension":          "queries/a.txt",
		"no extension":             "queries/a",
		"sql in the middle":        "queries/a.sql.sh",
		"hidden sql":               "queries/.a.sql",
		"hidden folder":            ".hidden/a.sql",
		"git folder":               ".git/hooks/a.sql",
		"git folder upper case":    "sub/.GIT/a.sql",
		"vscode folder":            ".vscode/a.sql",
		"fugue folder":             ".fugue/a.sql",
		"node_modules folder":      "x/Node_Modules/a.sql",
		"node_modules dot":         "node_modules./a.sql",
		"node_modules space":       "node_modules /a.sql",
		"trailing dot":             "queries/a.sql.",
		"trailing space":           "queries/a.sql ",
		"space in the name":        "queries/a b.sql",
		"leading dash":             "queries/-a.sql",
		"too long":                 "queries/" + strings.Repeat("a", 65) + ".sql",
		"decomposed (not NFC)":     "queries/한.sql",
		"control character":        "queries/a\n.sql",
		"colon (a stream on NTFS)": "queries/a.sql:x",
	}
	for name, rel := range refused {
		if _, err := e.create(t, testMainRoot, rel, ""); CodeOf(err) != ErrCreateInvalid {
			t.Fatalf("%s (%q): error = %v, want create_invalid", name, rel, err)
		}
		e.wantNothingMade(t, rel)
	}
	// The longest name that is allowed.
	if _, err := e.create(t, testMainRoot, "queries/"+strings.Repeat("a", 64)+".sql", ""); err != nil {
		t.Fatalf("a 64-character name: %v", err)
	}
}

// TestCreateFileRefusesContent: only an empty file is made.
func TestCreateFileRefusesContent(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	if _, err := e.create(t, testMainRoot, createRel, "DROP TABLE t;"); CodeOf(err) != ErrCreateInvalid {
		t.Fatalf("non-empty content: error = %v, want create_invalid", err)
	}
	e.wantNothingMade(t, "queries")
}

// linkAliases makes the folders and the symlinks of the alias test and returns the
// alias names.
func (e *editFixture) linkAliases(t *testing.T) []string {
	t.Helper()
	for _, dir := range []string{".github", "node_modules", "plain"} {
		if err := os.Mkdir(filepath.Join(e.root, dir), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.MkdirAll(e.paths.DataDir, 0o700); err != nil {
		t.Fatal(err)
	}
	links := map[string]string{"gl": ".git", "wf": ".github", "deps": "node_modules", "outer": e.outside, "fugue-dir": e.paths.DataDir, "chain": "gl"}
	names := make([]string, 0, len(links))
	for name, target := range links {
		if err := os.Symlink(target, filepath.Join(e.root, name)); err != nil {
			t.Fatal(err)
		}
		names = append(names, name)
	}
	return names
}

// TestCreateFileResolvesSymlinksBeforeItChecks: an alias of a protected place is
// that place. A save resolves first; so does this.
func TestCreateFileResolvesSymlinksBeforeItChecks(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	for _, name := range e.linkAliases(t) {
		_, err := e.create(t, testMainRoot, name+"/hooks/post-checkout.sql", "")
		if code := CodeOf(err); code != ErrCreateInvalid && code != ErrPathOutsideRoot && code != ErrFileReadOnly {
			t.Fatalf("%s: error = %v, want a refusal", name, err)
		}
	}
	for _, made := range []string{
		filepath.Join(e.root, ".git", "hooks"), filepath.Join(e.root, ".github", "hooks"), filepath.Join(e.root, "node_modules", "hooks"),
		filepath.Join(e.outside, "hooks"), filepath.Join(e.paths.DataDir, "hooks"),
	} {
		if _, err := os.Lstat(made); !os.IsNotExist(err) {
			t.Fatalf("%s was made through an alias: %v", made, err)
		}
	}
	// An alias to a plain folder of the same root is just that folder.
	if err := os.Symlink("plain", filepath.Join(e.root, "shortcut")); err != nil {
		t.Fatal(err)
	}
	if _, err := e.create(t, testMainRoot, "shortcut/a.sql", ""); err != nil {
		t.Fatalf("an alias to a plain folder: %v", err)
	}
	if _, err := os.Stat(filepath.Join(e.root, "plain", "a.sql")); err != nil {
		t.Fatalf("the file is in the folder the alias names: %v", err)
	}
}

// TestCreateFileNeverReplacesAnything: a file, a folder, a symlink and a dangling
// symlink at the path all refuse with file_exists and leave what was there alone.
func TestCreateFileNeverReplacesAnything(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	existing := e.put(t, e.root, "keep.sql", []byte("MINE"), 0o600)
	outside := e.put(t, e.outside, "target.txt", []byte("OUTSIDE"), 0o600)
	if err := os.Mkdir(filepath.Join(e.root, "adir.sql"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(e.root, "link.sql")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(e.outside, "missing.txt"), filepath.Join(e.root, "dangling.sql")); err != nil {
		t.Fatal(err)
	}
	for _, rel := range []string{"keep.sql", "adir.sql", "link.sql", "dangling.sql"} {
		if _, err := e.create(t, testMainRoot, rel, ""); CodeOf(err) != ErrFileExists {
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

// TestCreateFileStaysInsideWritableRoots: escapes, read-only roots and unknown
// roots are typed refusals, and nothing is made outside.
func TestCreateFileStaysInsideWritableRoots(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	cases := map[string]struct {
		root, path string
		want       Code
	}{
		"parent segment":       {testMainRoot, "../outside/new.sql", ErrPathOutsideRoot},
		"parent in the middle": {testMainRoot, "a/../../outside/new.sql", ErrPathOutsideRoot},
		"absolute path":        {testMainRoot, filepath.Join(e.outside, "new.sql"), ErrPathOutsideRoot},
		"no path":              {testMainRoot, "", ErrPathOutsideRoot},
		"the root itself":      {testMainRoot, ".", ErrPathOutsideRoot},
		"a NUL byte":           {testMainRoot, "a\x00.sql", ErrPathOutsideRoot},
		"read-only root":       {editRoRoot, "new.sql", ErrFileReadOnly},
		"missing root":         {createNoRoot, "new.sql", ErrRootInvalid},
	}
	for name, tc := range cases {
		if _, err := e.create(t, tc.root, tc.path, ""); CodeOf(err) != tc.want {
			t.Fatalf("%s: error = %v, want %s", name, err, tc.want)
		}
	}
	for _, dir := range []string{e.outside, e.roRoot} {
		if entries, err := os.ReadDir(dir); err != nil || len(entries) != 0 {
			t.Fatalf("something was made in %s: %v %v", dir, entries, err)
		}
	}
	// A path component that is a file cannot become a folder: something is there.
	if _, err := e.create(t, testMainRoot, "q/a.sql", ""); err != nil {
		t.Fatal(err)
	}
	if _, err := e.create(t, testMainRoot, "q/a.sql/b.sql", ""); CodeOf(err) != ErrFileExists {
		t.Fatalf("a file as a folder: error = %v, want file_exists", err)
	}
}

// TestCreateFileErrorsNameNeitherThePathNorTheRoot: a refusal tells nothing about the disk.
func TestCreateFileErrorsNameNeitherThePathNorTheRoot(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	if _, err := e.create(t, testMainRoot, "ok.sql", ""); err != nil {
		t.Fatal(err)
	}
	for _, rel := range []string{"ok.sql", "../x.sql", ".git/x.sql", "x.txt"} {
		_, err := e.create(t, testMainRoot, rel, "")
		if err == nil {
			t.Fatalf("%s: expected a refusal", rel)
		}
		if strings.Contains(err.Error(), e.root) {
			t.Fatalf("%s: error %q names the root", rel, err)
		}
	}
}
