package app

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// TestReadLocalFileIsAppOnlyAndTyped proves the host-level half of FUG-261:
// only the app client kind reads a local file, a path outside the workspace
// is served, and a refusal carries a public code without the path.
func TestReadLocalFileIsAppOnlyAndTyped(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	f.write(t, "notes.md", "# a\nb\n")
	ctx := t.Context()

	got, err := f.rt.ReadLocalFile(ctx, string(KindApp), f.ws.ID, "main", "notes.md", 0, 0)
	if err != nil || got.Kind != "text" || got.Content != "# a\nb" || got.TotalLines != 2 || got.ResolvedPath == "" {
		t.Fatalf("app read = (%+v, %v)", got, err)
	}
	outside, err := f.rt.ReadLocalFile(ctx, string(KindApp), f.ws.ID, "main", filepath.Join(f.outsideDir, "secret.txt"), 0, 0)
	if err != nil || outside.Content != "outside" {
		t.Fatalf("outside read = (%+v, %v)", outside, err)
	}
	for _, principal := range []string{PrincipalSession, string(KindTUI), string(KindCLI), string(KindAppBackground)} {
		if _, deniedErr := f.rt.ReadLocalFile(ctx, principal, f.ws.ID, "main", "notes.md", 0, 0); errcode.CodeOf(deniedErr) != errcode.PermissionDenied {
			t.Fatalf("%s local file read error = %v, want permission_denied", principal, deniedErr)
		}
	}
	if _, negErr := f.rt.ReadLocalFile(ctx, string(KindApp), f.ws.ID, "main", "notes.md", -1, 0); errcode.CodeOf(negErr) != errcode.InvalidArgument {
		t.Fatalf("negative bound error = %v", negErr)
	}
	for name, tc := range map[string]struct {
		path string
		code errcode.Code
	}{
		"missing": {"nope.go", errcode.WorkspaceFileNotFound},
		"escape":  {"../x", errcode.WorkspacePathOutsideRoot},
		"parent":  {f.rootDir + "/../x", errcode.WorkspacePathOutsideRoot},
	} {
		_, readErr := f.rt.ReadLocalFile(ctx, string(KindApp), f.ws.ID, "main", tc.path, 0, 0)
		if errcode.CodeOf(readErr) != tc.code {
			t.Fatalf("%s: error = %v, want %v", name, readErr, tc.code)
		}
		if readErr != nil && strings.Contains(readErr.Error(), "nope.go") {
			t.Fatalf("%s: the error carries the path", name)
		}
	}
}
