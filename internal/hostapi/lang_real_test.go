//go:build fugue_reallsp

package hostapi

// Manual run of go to definition through the real Host API socket and a real gopls (FUG-268 follow-up):
//
//	go test -tags fugue_reallsp -run TestRealGoplsDefinitionOverTheWire ./internal/hostapi
//
// It needs gopls on PATH; there is no skip, so a machine without it fails loudly.

import (
	"os"
	"path/filepath"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	langv1 "github.com/syurodev/fugue/pkg/pb/fugue/lang/v1"
)

func TestRealGoplsDefinitionOverTheWire(t *testing.T) {
	spec := app.LangServerSpec{Language: "go", Command: "gopls", Files: map[string]string{".go": "go"}}
	w := newLangWireFor(t, spec, filepath.Join(t.TempDir(), "unused.json"))
	files := map[string]string{
		"go.mod":  "module example.com/m\n\ngo 1.22\n",
		"main.go": "package main\n\nfunc main() {\n\t_ = helper()\n}\n",
		"util.go": "package main\n\nfunc helper() int { return 1 }\n",
	}
	for name, text := range files {
		if err := os.WriteFile(filepath.Join(w.root, name), []byte(text), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	w.allow(t)
	res, err := w.langs.GoToDefinition(t.Context(), connect.NewRequest(&langv1.GoToDefinitionRequest{
		WorkspaceId: w.wsID, RootName: workspaceTestMainRoot, Path: langWireMain, Line: 3, Character: 6,
	}))
	if err != nil {
		t.Fatal(err)
	}
	if len(res.Msg.Locations) != 1 {
		t.Fatalf("locations = %v, want one", res.Msg.Locations)
	}
	if loc := res.Msg.Locations[0]; !loc.InsideRoot || loc.Path != "util.go" || loc.Line != 2 {
		t.Fatalf("location = %v, want util.go line 2", loc)
	}
}
