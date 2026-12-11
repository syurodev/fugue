package workspace

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const (
	localFileNotes  = "notes.md"
	localFileNote   = "# Notes\none\ntwo\nthree\n"
	localFileSecret = "secret.txt"
	localFileAbsent = "nope.go"
	localFileClimb  = "../outside/" + localFileSecret
	localFileSkill  = "~/.claude/skills/x/SKILL.md"
)

// writeLocal writes a file with parents and returns its path.
func writeLocal(t *testing.T, dir, name, content string) string {
	t.Helper()
	path := filepath.Join(dir, name)
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

func (f *fileReadFixture) readLocal(t *testing.T, path string, start, end int64) (*LocalFile, Code) {
	t.Helper()
	got, err := f.svc.ReadLocalFile(t.Context(), f.wsID, testMainRoot, path, start, end)
	return got, CodeOf(err)
}

// TestReadLocalFileServesRelativeAbsoluteAndHomePaths pins the three ways a
// transcript names a file, the resolved path it returns and the line range.
func TestReadLocalFileServesRelativeAbsoluteAndHomePaths(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	home := t.TempDir()
	f.svc.homeDir = home
	writeLocal(t, f.root, localFileNotes, localFileNote)
	skill := writeLocal(t, home, filepath.Join(".claude", "skills", "x", "SKILL.md"), "skill\n")

	assertLocalRelativeRead(t, f)
	assertLocalAbsoluteRead(t, f)
	for _, path := range []string{skill, localFileSkill} {
		got, code := f.readLocal(t, path, 0, 0)
		if code != "" || got.Content != "skill" || got.RootRelativePath != "" {
			t.Fatalf("%s = (%+v, %q), want it served outside every root", path, got, code)
		}
	}
}

func assertLocalRelativeRead(t *testing.T, f *fileReadFixture) {
	t.Helper()
	resolvedRoot, err := filepath.EvalSymlinks(f.root)
	if err != nil {
		t.Fatal(err)
	}
	rel, code := f.readLocal(t, localFileNotes, 0, 0)
	if code != "" || rel.Kind != LocalFileText || rel.TotalLines != 4 || rel.Language != langMarkdown || rel.SizeBytes != int64(len(localFileNote)) {
		t.Fatalf("relative read = (%+v, %q)", rel, code)
	}
	if rel.ResolvedPath != filepath.Join(resolvedRoot, localFileNotes) || rel.RootRelativePath != localFileNotes {
		t.Fatalf("resolved = %q, relative = %q", rel.ResolvedPath, rel.RootRelativePath)
	}
}

func assertLocalAbsoluteRead(t *testing.T, f *fileReadFixture) {
	t.Helper()
	abs, code := f.readLocal(t, filepath.Join(f.root, localFileNotes), 2, 3)
	if code != "" || abs.Content != "one\ntwo" || !abs.Truncated || abs.TotalLines != 4 {
		t.Fatalf("absolute ranged read = (%+v, %q)", abs, code)
	}
}

// TestReadLocalFileReportsKindsWithoutContent covers the answers that carry
// the path and size but no content: binary, over the cap, and a directory.
func TestReadLocalFileReportsKindsWithoutContent(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	writeLocal(t, f.root, "latin1.txt", "caf\xe9\n")
	cases := []struct {
		name string
		path string
		kind string
		size int64
	}{
		{"binary", "bin.dat", LocalFileBinary, 3},
		{"invalid UTF-8", "latin1.txt", LocalFileBinary, 5},
		{"over the cap", "big.txt", LocalFileTooLarge, FileReadMaxBytes + 1},
		{"folder", fileTestNested, LocalFileDirectory, 0},
	}
	for _, tc := range cases {
		got, code := f.readLocal(t, tc.path, 0, 0)
		if code != "" || got.Kind != tc.kind || got.Content != "" || got.ResolvedPath == "" || got.SizeBytes != tc.size {
			t.Errorf("%s = (%+v, %q)", tc.name, got, code)
		}
	}
}

// TestReadLocalFileResolvesSymlinks pins that a symlink is followed to its
// target before the read, and that the answer names the target.
func TestReadLocalFileResolvesSymlinks(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	target := writeLocal(t, f.outside, "real.txt", "real\n")
	link := filepath.Join(f.outside, "alias.txt")
	if err := os.Symlink(target, link); err != nil {
		t.Fatal(err)
	}
	got, code := f.readLocal(t, link, 0, 0)
	resolved, err := filepath.EvalSymlinks(target)
	if err != nil {
		t.Fatal(err)
	}
	if code != "" || got.Content != "real" || got.ResolvedPath != resolved {
		t.Fatalf("symlink read = (%+v, %q), want the target %q", got, code, resolved)
	}
	// A relative path stays confined to the root even through a symlink.
	if _, code := f.readLocal(t, "link.txt", 0, 0); code != ErrPathOutsideRoot {
		t.Fatalf("relative symlink out of the root = %q, want %q", code, ErrPathOutsideRoot)
	}
}

// TestReadLocalFileRefusesWithTypedCodes covers every refusal; none carries
// the path.
func TestReadLocalFileRefusesWithTypedCodes(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	own := writeLocal(t, f.svc.paths.DataDir, "fugue.db", "db\n")
	home := writeLocal(t, f.svc.paths.FugueHome, "scratch.txt", "x\n")
	cases := map[string]struct {
		path string
		want Code
	}{
		"empty":            {"", ErrPathOutsideRoot},
		"NUL":              {"notes\x00.md", ErrPathOutsideRoot},
		"relative escape":  {localFileClimb, ErrPathOutsideRoot},
		"absolute parent":  {f.root + "/" + localFileClimb, ErrPathOutsideRoot},
		"missing relative": {localFileAbsent, ErrFileNotFound},
		"missing absolute": {filepath.Join(f.outside, localFileAbsent), ErrFileNotFound},
		"fugue data dir":   {own, ErrPathDenied},
		"fugue home":       {home, ErrPathDenied},
		"fugue data root":  {f.svc.paths.DataDir, ErrPathDenied},
	}
	for name, tc := range cases {
		if _, code := f.readLocal(t, tc.path, 0, 0); code != tc.want {
			t.Errorf("%s: code = %q, want %q", name, code, tc.want)
		}
	}
	if _, err := f.svc.ReadLocalFile(t.Context(), "no-such-workspace", testMainRoot, filepath.Join(f.outside, localFileSecret), 0, 0); err == nil {
		t.Fatal("an unknown workspace read a file")
	}
	_, err := f.svc.ReadLocalFile(t.Context(), f.wsID, testMainRoot, filepath.Join(f.outside, localFileAbsent), 0, 0)
	if err == nil || strings.Contains(err.Error(), localFileAbsent) {
		t.Fatalf("the refusal must not carry the path: %v", err)
	}
}
