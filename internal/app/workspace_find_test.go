package app

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// TestFindWorkspaceFilesIsAppOnlyBoundedAndTyped proves the host-level half of
// FUG-267: only the app client kind searches, the request is bounded, the
// answer is ranked and carries root names, and a refusal has a public code.
func TestFindWorkspaceFilesIsAppOnlyBoundedAndTyped(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	f.write(t, localFileNotes, "# a\n")
	f.write(t, "notes_extra.md", "b\n")
	ctx := t.Context()

	got, err := f.rt.FindWorkspaceFiles(ctx, string(KindApp), f.ws.ID, "notes", 0)
	if err != nil || len(got.Files) < 2 || got.Files[0].RootName != localFileApp || got.Files[0].Path != localFileNotes || got.Truncated {
		t.Fatalf("app find = (%+v, %v)", got, err)
	}
	for _, principal := range []string{PrincipalSession, string(KindTUI), string(KindCLI), string(KindAppBackground)} {
		if _, deniedErr := f.rt.FindWorkspaceFiles(ctx, principal, f.ws.ID, "notes", 0); errcode.CodeOf(deniedErr) != errcode.PermissionDenied {
			t.Fatalf("%s find error = %v, want permission_denied", principal, deniedErr)
		}
	}
	if _, badErr := f.rt.FindWorkspaceFiles(ctx, string(KindApp), f.ws.ID, "x", -1); errcode.CodeOf(badErr) != errcode.InvalidArgument {
		t.Fatalf("negative limit error = %v", badErr)
	}
	if _, badErr := f.rt.FindWorkspaceFiles(ctx, string(KindApp), f.ws.ID, strings.Repeat("a", 257), 1); errcode.CodeOf(badErr) != errcode.InvalidArgument {
		t.Fatalf("long query error = %v", badErr)
	}
	if _, missErr := f.rt.FindWorkspaceFiles(ctx, string(KindApp), "no-such", "x", 1); errcode.CodeOf(missErr) == "" {
		t.Fatal("an unknown workspace must fail with a public code")
	}
}
