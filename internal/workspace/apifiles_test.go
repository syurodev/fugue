package workspace

import (
	"context"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestAPIFileConfinementAndStamp(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	assertAPIPathsRejected(t, e)
	assertAPIStampAndSymlink(t, e)
}

func assertAPIPathsRejected(t *testing.T, e *editFixture) {
	t.Helper()
	ctx := t.Context()
	for _, bad := range []string{"plain.txt", ".fugue/other.yaml", ".fugue/api/../../outside/secret.txt", "/etc/passwd"} {
		if _, err := e.svc.WriteAPIFile(ctx, e.wsID, testMainRoot, bad, "", "schema: 1\n"); CodeOf(err) != ErrPathOutsideRoot {
			t.Fatalf("WriteAPIFile(%q): expected path_outside_root, got %v (%v)", bad, CodeOf(err), err)
		}
		if _, err := e.svc.ReadAPIFile(ctx, e.wsID, testMainRoot, bad); CodeOf(err) != ErrPathOutsideRoot {
			t.Fatalf("ReadAPIFile(%q): expected path_outside_root, got %v (%v)", bad, CodeOf(err), err)
		}
	}
	empty, err := e.svc.ListAPITree(ctx, e.wsID, testMainRoot, 100)
	if err != nil || len(empty.Files) != 0 || len(empty.Issues) != 0 {
		t.Fatalf("ListAPITree empty = (%v, %v)", empty, err)
	}
}

func assertAPIStampAndSymlink(t *testing.T, e *editFixture) {
	t.Helper()
	ctx := t.Context()
	rel := ".fugue/api/users/get.request.yaml"
	st1, err := e.svc.WriteAPIFile(ctx, e.wsID, testMainRoot, rel, "", "schema: 1\nname: get\nprotocol: http\n")
	if err != nil {
		t.Fatalf("WriteAPIFile create: %v", err)
	}
	if _, err := e.svc.WriteAPIFile(ctx, e.wsID, testMainRoot, rel, "", "overwrite"); CodeOf(err) != ErrFileChanged {
		t.Fatalf("expected file_changed when creating over existing file, got %v (%v)", CodeOf(err), err)
	}
	abs := filepath.Join(e.root, filepath.FromSlash(rel))
	if err := os.WriteFile(abs, []byte("schema: 1\nname: edited\nprotocol: http\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := e.svc.WriteAPIFile(ctx, e.wsID, testMainRoot, rel, st1.Version, "stale write"); CodeOf(err) != ErrFileChanged {
		t.Fatalf("expected file_changed on stale stamp, got %v (%v)", CodeOf(err), err)
	}
}

func TestAPIListTreeSkipsHostileAndUnreadableEntries(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	sibling := seedHostileAPITree(t, e)
	tree, err := e.svc.ListAPITree(t.Context(), e.wsID, testMainRoot, 100)
	if err != nil {
		t.Fatalf("ListAPITree should skip hostile entries, got err: %v", err)
	}
	if !slices.Contains(tree.Files, sibling) {
		t.Fatalf("sibling file missing from tree.Files: %v", tree.Files)
	}
	for _, want := range []string{".fugue/api/evil-dir", ".fugue/api/evil-file.request.yaml", ".fugue/api/locked"} {
		if !slices.ContainsFunc(tree.Issues, func(iss APITreeIssue) bool { return iss.Path == want }) {
			t.Fatalf("expected issue for %s, got %+v", want, tree.Issues)
		}
	}
	assertSymlinkedAPIRootFails(t)
}

func seedHostileAPITree(t *testing.T, e *editFixture) string {
	t.Helper()
	sibling := ".fugue/api/users/good.request.yaml"
	if _, err := e.svc.WriteAPIFile(t.Context(), e.wsID, testMainRoot, sibling, "", "schema: 1\nname: good\nprotocol: http\n"); err != nil {
		t.Fatal(err)
	}
	outsideFile := filepath.Join(e.outside, "secret.yaml")
	if err := os.WriteFile(outsideFile, []byte("secret"), 0o600); err != nil {
		t.Fatal(err)
	}
	apiDir := filepath.Join(e.root, ".fugue", "api")
	if err := os.Symlink(outsideFile, filepath.Join(apiDir, "evil-file.request.yaml")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(e.outside, filepath.Join(apiDir, "evil-dir")); err != nil {
		t.Fatal(err)
	}
	unreadableDir := filepath.Join(apiDir, "locked")
	if err := os.MkdirAll(unreadableDir, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(unreadableDir, 0o000); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if chErr := os.Chmod(unreadableDir, 0o600); chErr != nil {
			t.Logf("restore mode: %v", chErr)
		}
	})
	return sibling
}

func assertSymlinkedAPIRootFails(t *testing.T) {
	t.Helper()
	e2 := newEditFixture(t)
	if err := os.MkdirAll(filepath.Join(e2.root, ".fugue"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(e2.outside, filepath.Join(e2.root, ".fugue", "api")); err != nil {
		t.Fatal(err)
	}
	if _, err := e2.svc.ListAPITree(t.Context(), e2.wsID, testMainRoot, 100); CodeOf(err) != ErrPathOutsideRoot {
		t.Fatalf("expected path_outside_root for symlinked .fugue/api, got %v (%v)", CodeOf(err), err)
	}
}

func TestAPIListTreeBounds(t *testing.T) {
	t.Parallel()
	t.Run("issue cap", func(t *testing.T) {
		t.Parallel()
		assertAPIIssueCap(t)
	})
	t.Run("depth cap", func(t *testing.T) {
		t.Parallel()
		assertAPIDepthCap(t)
	})
	t.Run("dir entry cap", func(t *testing.T) {
		t.Parallel()
		assertAPIDirEntryCap(t)
	})
}

func assertAPIIssueCap(t *testing.T) {
	t.Helper()
	e := newEditFixture(t)
	apiDir := filepath.Join(e.root, ".fugue", "api")
	if err := os.MkdirAll(apiDir, 0o700); err != nil {
		t.Fatal(err)
	}
	for i := range 150 {
		if err := os.Symlink(e.outside, filepath.Join(apiDir, fmt.Sprintf("sym-%03d", i))); err != nil {
			t.Fatal(err)
		}
	}
	tree, err := e.svc.ListAPITree(t.Context(), e.wsID, testMainRoot, 100)
	if err != nil {
		t.Fatalf("ListAPITree: %v", err)
	}
	if len(tree.Issues) != maxAPITreeIssues+1 {
		t.Fatalf("expected %d issues (cap + 1 marker), got %d", maxAPITreeIssues+1, len(tree.Issues))
	}
	last := tree.Issues[len(tree.Issues)-1]
	if last.Path != apiRootPrefix || last.Reason != "more entries were skipped" {
		t.Fatalf("unexpected final marker issue: %+v", last)
	}
}

func assertAPIDepthCap(t *testing.T) {
	t.Helper()
	e := newEditFixture(t)
	sibling := ".fugue/api/ok.request.yaml"
	if _, err := e.svc.WriteAPIFile(t.Context(), e.wsID, testMainRoot, sibling, "", "schema: 1\nname: ok\nprotocol: http\n"); err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(e.root, ".fugue", "api")
	for i := range 20 {
		dir = filepath.Join(dir, fmt.Sprintf("d%02d", i))
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	tree, err := e.svc.ListAPITree(t.Context(), e.wsID, testMainRoot, 100)
	if err != nil {
		t.Fatalf("ListAPITree: %v", err)
	}
	if !slices.Contains(tree.Files, sibling) {
		t.Fatalf("sibling file missing: %v", tree.Files)
	}
	if !slices.ContainsFunc(tree.Issues, func(iss APITreeIssue) bool {
		return iss.Reason == "directory is nested too deeply"
	}) {
		t.Fatalf("expected depth issue, got %+v", tree.Issues)
	}
}

func assertAPIDirEntryCap(t *testing.T) {
	t.Helper()
	e := newEditFixture(t)
	sibling := ".fugue/api/ok.request.yaml"
	if _, err := e.svc.WriteAPIFile(t.Context(), e.wsID, testMainRoot, sibling, "", "schema: 1\nname: ok\nprotocol: http\n"); err != nil {
		t.Fatal(err)
	}
	hugeDir := filepath.Join(e.root, ".fugue", "api", "huge")
	if err := os.MkdirAll(hugeDir, 0o700); err != nil {
		t.Fatal(err)
	}
	hugeRoot, err := os.OpenRoot(hugeDir)
	if err != nil {
		t.Fatal(err)
	}
	defer closeOSRoot(hugeRoot)
	for i := range maxAPIDirEntries + 1 {
		f, cerr := hugeRoot.Create(fmt.Sprintf("f%05d", i))
		if cerr != nil {
			t.Fatal(cerr)
		}
		if cerr = f.Close(); cerr != nil {
			t.Fatal(cerr)
		}
	}
	tree, err := e.svc.ListAPITree(t.Context(), e.wsID, testMainRoot, 100)
	if err != nil {
		t.Fatalf("ListAPITree: %v", err)
	}
	if !slices.Contains(tree.Files, sibling) {
		t.Fatalf("sibling file missing: %v", tree.Files)
	}
	if !slices.ContainsFunc(tree.Issues, func(iss APITreeIssue) bool {
		return iss.Path == ".fugue/api/huge" && iss.Reason == "directory exceeds maximum entry count"
	}) {
		t.Fatalf("expected huge dir issue, got %+v", tree.Issues)
	}
}

func TestAPIReadRejectsTruncatedFile(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	ctx := t.Context()
	prefix := "schema: 1\nname: big\nprotocol: http\n# "
	exactPath := ".fugue/api/exact.request.yaml"
	exact := prefix + strings.Repeat("a", FileReadMaxBytes-len(prefix))
	if _, err := e.svc.WriteAPIFile(ctx, e.wsID, testMainRoot, exactPath, "", exact); err != nil {
		t.Fatalf("WriteAPIFile exact: %v", err)
	}
	got, err := e.svc.ReadAPIFile(ctx, e.wsID, testMainRoot, exactPath)
	if err != nil {
		t.Fatalf("ReadAPIFile exact limit should succeed: %v", err)
	}
	if got.Truncated || len(got.Content) != FileReadMaxBytes {
		t.Fatalf("unexpected exact read: truncated=%v len=%d", got.Truncated, len(got.Content))
	}

	overPath := ".fugue/api/over.request.yaml"
	over := exact + "b"
	overAbs := filepath.Join(e.root, filepath.FromSlash(overPath))
	if werr := os.WriteFile(overAbs, []byte(over), 0o600); werr != nil {
		t.Fatal(werr)
	}
	res, err := e.svc.ReadAPIFile(ctx, e.wsID, testMainRoot, overPath)
	if CodeOf(err) != ErrFileTooLarge {
		t.Fatalf("ReadAPIFile oversized: got %v (%v), want %v", CodeOf(err), err, ErrFileTooLarge)
	}
	if res != nil {
		t.Fatalf("ReadAPIFile must not return truncated content on error")
	}
}

func TestAPIFileRawBytesRoundTrip(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	cases := []struct {
		name    string
		initial string
		updated string
	}{
		{"final-lf", strings.Repeat("x", 262144) + "\n", "second\n"},
		{LineEndingCRLF, "line1\r\nline2\r\n", "a\r\nb\r\n"},
		{"no-newline", "raw-no-eol", "still-no-eol"},
	}
	for _, tc := range cases {
		assertRawRoundTrip(t, e, tc.name, tc.initial, tc.updated)
	}
}

func assertRawRoundTrip(t *testing.T, e *editFixture, name, initial, updated string) {
	t.Helper()
	ctx := t.Context()
	rel := ".fugue/api/raw-" + name + ".body.txt"
	st1, err := e.svc.WriteAPIFile(ctx, e.wsID, testMainRoot, rel, "", initial)
	if err != nil {
		t.Fatalf("%s create: %v", name, err)
	}
	got1, err := e.svc.ReadAPIFile(ctx, e.wsID, testMainRoot, rel)
	if err != nil {
		t.Fatalf("%s read1: %v", name, err)
	}
	if got1.Content != initial {
		t.Fatalf("%s create round-trip changed bytes: got len=%d want len=%d", name, len(got1.Content), len(initial))
	}
	st2, err := e.svc.WriteAPIFile(ctx, e.wsID, testMainRoot, rel, st1.Version, updated)
	if err != nil {
		t.Fatalf("%s overwrite: %v", name, err)
	}
	got2, err := e.svc.ReadAPIFile(ctx, e.wsID, testMainRoot, rel)
	if err != nil {
		t.Fatalf("%s read2: %v", name, err)
	}
	if got2.Content != updated || got2.Stamp.Version != st2.Version {
		t.Fatalf("%s overwrite round-trip mismatch: got len=%d want len=%d", name, len(got2.Content), len(updated))
	}
	if _, err = e.svc.WriteAPIFile(ctx, e.wsID, testMainRoot, rel, st1.Version, "stale"); CodeOf(err) != ErrFileChanged {
		t.Fatalf("%s stale overwrite: got %v (%v), want %v", name, CodeOf(err), err, ErrFileChanged)
	}
}

func TestOpenWorkspaceFileConfinement(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	ctx := t.Context()

	assertOpenRegularAndTooLarge(t, e, ctx)
	assertOpenSymlinkAndProtectedRefused(t, e, ctx)
}

func assertOpenRegularAndTooLarge(t *testing.T, e *editFixture, ctx context.Context) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(e.root, "payload.bin"), []byte("body-123"), 0o600); err != nil {
		t.Fatalf("write payload: %v", err)
	}
	rc, size, err := e.svc.OpenWorkspaceFile(ctx, e.wsID, testMainRoot, "payload.bin", 64)
	if err != nil {
		t.Fatalf("OpenWorkspaceFile regular: %v", err)
	}
	got, rerr := io.ReadAll(rc)
	if cerr := rc.Close(); cerr != nil {
		t.Fatalf("close payload: %v", cerr)
	}
	if rerr != nil || size != 8 || string(got) != "body-123" {
		t.Fatalf("read = (%q, size=%d, err=%v), want body-123", got, size, rerr)
	}
	if _, _, lerr := e.svc.OpenWorkspaceFile(ctx, e.wsID, testMainRoot, "payload.bin", 4); CodeOf(lerr) != ErrFileTooLarge {
		t.Fatalf("oversized file = %v, want %v", lerr, ErrFileTooLarge)
	}
}

func assertOpenSymlinkAndProtectedRefused(t *testing.T, e *editFixture, ctx context.Context) {
	t.Helper()
	outside := filepath.Join(t.TempDir(), "escape.txt")
	if werr := os.WriteFile(outside, []byte("secret"), 0o600); werr != nil {
		t.Fatalf("write outside: %v", werr)
	}
	if serr := os.Symlink(outside, filepath.Join(e.root, "escape.bin")); serr != nil {
		t.Fatalf("symlink: %v", serr)
	}
	if _, _, eerr := e.svc.OpenWorkspaceFile(ctx, e.wsID, testMainRoot, "escape.bin", 64); CodeOf(eerr) != ErrPathOutsideRoot {
		t.Fatalf("symlink escape = %v, want %v", eerr, ErrPathOutsideRoot)
	}
	gitDir := filepath.Join(e.root, ".git")
	if merr := os.MkdirAll(gitDir, 0o700); merr != nil {
		t.Fatalf("mkdir .git: %v", merr)
	}
	if werr := os.WriteFile(filepath.Join(gitDir, "config"), []byte("[core]\n"), 0o600); werr != nil {
		t.Fatalf("write .git/config: %v", werr)
	}
	if _, _, perr := e.svc.OpenWorkspaceFile(ctx, e.wsID, testMainRoot, ".git/config", 64); CodeOf(perr) != ErrPathDenied {
		t.Fatalf("protected .git/config = %v, want %v", perr, ErrPathDenied)
	}
}
