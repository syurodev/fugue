package workspace

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const (
	localFileNotes = "notes.md"
	localFileNote  = "# Notes\none\ntwo\nthree\n"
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
	resolvedRoot, err := filepath.EvalSymlinks(f.root)
	if err != nil {
		t.Fatal(err)
	}

	rel, code := f.readLocal(t, localFileNotes, 0, 0)
	if code != "" || rel.Kind != LocalFileText || rel.TotalLines != 4 || rel.Language != langMarkdown || rel.SizeBytes != int64(len(localFileNote)) {
		t.Fatalf("relative read = (%+v, %q)", rel, code)
	}
	if rel.ResolvedPath != filepath.Join(resolvedRoot, localFileNotes) {
		t.Fatalf("resolved path = %q", rel.ResolvedPath)
	}

	if rel.RootRelativePath != localFileNotes {
		t.Fatalf("root relative path = %q", rel.RootRelativePath)
	}

	abs, code := f.readLocal(t, filepath.Join(f.root, localFileNotes), 2, 3)
	if code != "" || abs.Content != "one\ntwo" || !abs.Truncated || abs.TotalLines != 4 {
		t.Fatalf("absolute ranged read = (%+v, %q)", abs, code)
	}

	outside, code := f.readLocal(t, skill, 0, 0)
	if code != "" || outside.Content != "skill" || outside.RootRelativePath != "" {
		t.Fatalf("a path outside the workspace = (%+v, %q), want it served", outside, code)
	}
	tilde, code := f.readLocal(t, "~/.claude/skills/x/SKILL.md", 0, 0)
	if code != "" || tilde.Content != "skill" {
		t.Fatalf("home path = (%+v, %q)", tilde, code)
	}
}

// TestReadLocalFileReportsKindsWithoutContent covers the answers that carry
// the path and size but no content: binary, over the cap, and a directory.
func TestReadLocalFileReportsKindsWithoutContent(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)

	bin, code := f.readLocal(t, "bin.dat", 0, 0)
	if code != "" || bin.Kind != LocalFileBinary || bin.Content != "" || bin.ResolvedPath == "" {
		t.Fatalf("binary = (%+v, %q)", bin, code)
	}
	writeLocal(t, f.root, "latin1.txt", "caf\xe9\n")
	if got, code := f.readLocal(t, "latin1.txt", 0, 0); code != "" || got.Kind != LocalFileBinary {
		t.Fatalf("invalid UTF-8 = (%+v, %q), want binary", got, code)
	}
	big, code := f.readLocal(t, "big.txt", 0, 0)
	if code != "" || big.Kind != LocalFileTooLarge || big.Content != "" || big.SizeBytes != FileReadMaxBytes+1 {
		t.Fatalf("big = (%+v, %q)", big, code)
	}
	dir, code := f.readLocal(t, fileTestNested, 0, 0)
	if code != "" || dir.Kind != LocalFileDirectory || dir.ResolvedPath == "" {
		t.Fatalf("directory = (%+v, %q)", dir, code)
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
		"relative escape":  {"../outside/secret.txt", ErrPathOutsideRoot},
		"absolute parent":  {f.root + "/../outside/secret.txt", ErrPathOutsideRoot},
		"missing relative": {"nope.go", ErrFileNotFound},
		"missing absolute": {filepath.Join(f.outside, "nope.go"), ErrFileNotFound},
		"fugue data dir":   {own, ErrPathDenied},
		"fugue home":       {home, ErrPathDenied},
		"fugue data root":  {f.svc.paths.DataDir, ErrPathDenied},
	}
	for name, tc := range cases {
		if _, code := f.readLocal(t, tc.path, 0, 0); code != tc.want {
			t.Errorf("%s: code = %q, want %q", name, code, tc.want)
		}
	}
	if _, err := f.svc.ReadLocalFile(t.Context(), "no-such-workspace", testMainRoot, filepath.Join(f.outside, "secret.txt"), 0, 0); err == nil {
		t.Fatal("an unknown workspace read a file")
	}
	_, err := f.svc.ReadLocalFile(t.Context(), f.wsID, testMainRoot, filepath.Join(f.outside, "nope.go"), 0, 0)
	if err == nil || strings.Contains(err.Error(), "nope.go") {
		t.Fatalf("the refusal must not carry the path: %v", err)
	}
}
