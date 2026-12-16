package workspace

import (
	"os"
	"path/filepath"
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
	if err != nil || len(empty) != 0 {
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
	outsideFile := filepath.Join(e.outside, "secret.yaml")
	if err := os.WriteFile(outsideFile, []byte("secret"), 0o600); err != nil {
		t.Fatal(err)
	}
	linkPath := filepath.Join(e.root, ".fugue", "api", "evil.request.yaml")
	if err := os.Symlink(outsideFile, linkPath); err != nil {
		t.Fatal(err)
	}
	if _, err := e.svc.ListAPITree(ctx, e.wsID, testMainRoot, 100); CodeOf(err) != ErrPathOutsideRoot {
		t.Fatalf("expected path_outside_root for symlink in .fugue/api, got %v (%v)", CodeOf(err), err)
	}
}
