package app

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	localFileApp    = "main"
	localFileNotes  = "notes.md"
	localFileAbsent = "nope.go"
)

// TestReadLocalFileIsAppOnlyAndTyped proves the host-level half of FUG-261:
// only the app client kind reads a local file, a path outside the workspace
// is served, and a refusal carries a public code without the path.
func TestReadLocalFileIsAppOnlyAndTyped(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	f.write(t, localFileNotes, "# a\nb\n")

	assertLocalFileServed(t, f)
	assertLocalFileDeniedToOthers(t, f)
	assertLocalFileRefusals(t, f)
}

func assertLocalFileServed(t *testing.T, f *fileReadFixture) {
	t.Helper()
	ctx := t.Context()
	got, err := f.rt.ReadLocalFile(ctx, string(KindApp), f.ws.ID, localFileApp, localFileNotes, 0, 0)
	if err != nil || got.Kind != "text" || got.Content != "# a\nb" || got.TotalLines != 2 || got.ResolvedPath == "" {
		t.Fatalf("app read = (%+v, %v)", got, err)
	}
	outside, err := f.rt.ReadLocalFile(ctx, string(KindApp), f.ws.ID, localFileApp, filepath.Join(f.outsideDir, "secret.txt"), 0, 0)
	if err != nil || outside.Content != "outside" {
		t.Fatalf("outside read = (%+v, %v)", outside, err)
	}
}

func assertLocalFileDeniedToOthers(t *testing.T, f *fileReadFixture) {
	t.Helper()
	ctx := t.Context()
	for _, principal := range []string{PrincipalSession, string(KindTUI), string(KindCLI), string(KindAppBackground)} {
		if _, err := f.rt.ReadLocalFile(ctx, principal, f.ws.ID, localFileApp, localFileNotes, 0, 0); errcode.CodeOf(err) != errcode.PermissionDenied {
			t.Fatalf("%s local file read error = %v, want permission_denied", principal, err)
		}
	}
	if _, err := f.rt.ReadLocalFile(ctx, string(KindApp), f.ws.ID, localFileApp, localFileNotes, -1, 0); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("negative bound error = %v", err)
	}
}

func assertLocalFileRefusals(t *testing.T, f *fileReadFixture) {
	t.Helper()
	cases := []struct {
		name string
		path string
		code errcode.Code
	}{
		{"no such file", localFileAbsent, errcode.WorkspaceFileNotFound},
		{"relative climb", "../x", errcode.WorkspacePathOutsideRoot},
		{"absolute climb", f.rootDir + "/../x", errcode.WorkspacePathOutsideRoot},
	}
	for _, tc := range cases {
		_, err := f.rt.ReadLocalFile(t.Context(), string(KindApp), f.ws.ID, localFileApp, tc.path, 0, 0)
		if errcode.CodeOf(err) != tc.code {
			t.Fatalf("%s: error = %v, want %v", tc.name, err, tc.code)
		}
		if err != nil && strings.Contains(err.Error(), localFileAbsent) {
			t.Fatalf("%s: the error carries the path", tc.name)
		}
	}
}
