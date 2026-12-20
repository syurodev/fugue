package quality

import (
	"errors"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// runFuzzArtifacts runs quality/fuzz-artifacts.sh in dir (a git repo) and
// returns the staging dir, the GITHUB_OUTPUT text and the step summary.
func runFuzzArtifacts(t *testing.T, dir string) (stage, output, summary string) {
	t.Helper()
	script, err := filepath.Abs("fuzz-artifacts.sh")
	if err != nil {
		t.Fatal(err)
	}
	stage = filepath.Join(t.TempDir(), "stage")
	outFile := filepath.Join(t.TempDir(), "out")
	sumFile := filepath.Join(t.TempDir(), "sum")
	cmd := exec.CommandContext(t.Context(), "bash", "-c", `bash "$FUZZ_SCRIPT" fuzz-long "$FUZZ_STAGE"`)
	cmd.Dir = dir
	cmd.Env = append(os.Environ(), "FUZZ_SCRIPT="+script, "FUZZ_STAGE="+stage, "GITHUB_OUTPUT="+outFile, "GITHUB_STEP_SUMMARY="+sumFile)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("script failed: %v\n%s", err, out)
	}
	return stage, readOptional(t, outFile), readOptional(t, sumFile)
}

// readOptional returns a file the script may not have written, as text.
func readOptional(t *testing.T, name string) string {
	t.Helper()
	data, err := fs.ReadFile(os.DirFS(filepath.Dir(name)), filepath.Base(name))
	if errors.Is(err, fs.ErrNotExist) {
		return ""
	}
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

func newFuzzRepo(t *testing.T) string {
	t.Helper()
	dir := t.TempDir()
	init := exec.CommandContext(t.Context(), "git", "init", "-q")
	init.Dir = dir
	if out, err := init.CombinedOutput(); err != nil {
		t.Fatalf("git init: %v\n%s", err, out)
	}
	return dir
}

func writeFuzzFile(t *testing.T, dir, rel string) {
	t.Helper()
	p := filepath.Join(dir, rel)
	if err := os.MkdirAll(filepath.Dir(p), 0o750); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(p, []byte("synthetic\n"), 0o600); err != nil {
		t.Fatal(err)
	}
}

func exists(p string) bool { _, err := os.Lstat(p); return err == nil }

func TestFuzzArtifactsNoFiles(t *testing.T) {
	t.Parallel()
	_, out, sum := runFuzzArtifacts(t, newFuzzRepo(t))
	if !strings.Contains(out, "found=false") || sum != "" {
		t.Errorf("output %q summary %q", out, sum)
	}
}

func TestFuzzArtifactsStagesNestedAndRootInputs(t *testing.T) {
	t.Parallel()
	dir := newFuzzRepo(t)
	writeFuzzFile(t, dir, "internal/x/testdata/fuzz/FuzzA/abc123")
	writeFuzzFile(t, dir, "testdata/fuzz/FuzzB/def456")
	stage, out, sum := runFuzzArtifacts(t, dir)
	if !strings.Contains(out, "found=true") {
		t.Errorf("output %q", out)
	}
	for _, rel := range []string{"internal/x/testdata/fuzz/FuzzA/abc123", "testdata/fuzz/FuzzB/def456"} {
		if !exists(filepath.Join(stage, rel)) {
			t.Errorf("%s not staged", rel)
		}
	}
	for _, want := range []string{"fuzz-long", "go test -run='^FuzzA/abc123$' ./internal/x", "go test -run='^FuzzB/def456$' ./."} {
		if !strings.Contains(sum, want) {
			t.Errorf("summary lacks %q:\n%s", want, sum)
		}
	}
}

func TestFuzzArtifactsSkipsUnsafeEntries(t *testing.T) {
	t.Parallel()
	dir := newFuzzRepo(t)
	fz := filepath.Join(dir, "pkg/testdata/fuzz/FuzzA")
	writeFuzzFile(t, dir, "pkg/testdata/fuzz/FuzzA/good")
	writeFuzzFile(t, dir, "pkg/testdata/fuzz/FuzzA/has space")
	secret := filepath.Join(t.TempDir(), "secret")
	if err := os.WriteFile(secret, []byte("s"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(secret, filepath.Join(fz, "link")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(dir, "nowhere"), filepath.Join(fz, "dangling")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(dir, filepath.Join(fz, "dirlink")); err != nil {
		t.Fatal(err)
	}
	stage, out, sum := runFuzzArtifacts(t, dir)
	if !strings.Contains(out, "found=true") {
		t.Fatalf("output %q", out)
	}
	if !exists(filepath.Join(stage, "pkg/testdata/fuzz/FuzzA/good")) {
		t.Error("the real input was not staged")
	}
	for _, bad := range []string{"has space", "link", "dangling", "dirlink"} {
		if exists(filepath.Join(stage, "pkg/testdata/fuzz/FuzzA", bad)) {
			t.Errorf("%q was staged", bad)
		}
		if strings.Contains(sum, bad) {
			t.Errorf("summary mentions %q", bad)
		}
	}
}

func TestFuzzJobsUploadNewInputs(t *testing.T) {
	t.Parallel()
	for _, name := range []string{nightlyWorkflow, prWorkflow} {
		wf := readWorkflow(t, name)
		for _, want := range []string{"quality/fuzz-artifacts.sh", "retention-days: 30", "overwrite: true"} {
			if !strings.Contains(wf, want) {
				t.Errorf("%s lacks %q", name, want)
			}
		}
	}
}
