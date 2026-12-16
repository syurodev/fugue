package workspace

import (
	"os"
	"path/filepath"
	"slices"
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
