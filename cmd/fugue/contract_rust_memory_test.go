package main

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/workspace"
	"github.com/syurodev/fugue/internal/workspacememory"
)

// What the memory cases start from, and the volatile values of fugue.memory.v1
// (FUG-627). The Go store writes the seed, with a clock and ids of its own, so
// both hosts start from the same rows and the same full-text index.
//
// Scores are compared only in a case that changes no entry before it searches:
// the Go host's SQLite keeps a removed row in the statistics of bm25 and the
// bundled one of fugue-hostd does not (docs/ports.md).

// The workspaces of the seed and the entries in the first one.
const (
	memoryWorkspace = contractWorkspace
	otherWorkspace  = "contract-other-1"

	seededFact   = "seed-1"
	seededNote   = "seed-2"
	seededPinned = "seed-3"
	// seededAgent is the one an agent wrote, so it is not verified.
	seededAgent = "seed-4"
)

// The fields and columns that hold a time of a memory write.
const (
	keyWrittenAt    = "writtenAt"
	keyUpdatedAtDB  = "updated_at"
	keyWrittenAtDB  = "written_at"
	exportTimeLines = `(exported_at|updated_at): "?([0-9T:.\-]+Z)"?`
)

var exportTime = regexp.MustCompile(exportTimeLines)

// memoryValue replaces the times of memory answers and rows. The rows keep
// them as Unix milliseconds.
func (v *volatile) memoryValue(name string, value any, text string) (any, bool) {
	switch name {
	case keyWrittenAt:
		return v.observed(text)
	case keyUpdatedAtDB, keyWrittenAtDB:
		number, isNumber := value.(json.Number)
		ms, err := number.Int64()
		if !isNumber || err != nil {
			return nil, false
		}
		return v.observed(time.UnixMilli(ms).UTC().Format(time.RFC3339Nano))
	}
	return nil, false
}

// exportText is an exported file with the times of this case replaced.
func (v *volatile) exportText(content []byte) string {
	return exportTime.ReplaceAllStringFunc(string(content), func(line string) string {
		parts := exportTime.FindStringSubmatch(line)
		if marker, ok := v.observed(parts[2]); ok {
			return strings.Replace(line, parts[2], marker.(string), 1)
		}
		return line
	})
}

type seedScanner struct{}

func (seedScanner) Scan(string) []workspacememory.SecretFinding { return nil }

type seedHasher struct{ workspaces *workspace.Service }

func (h seedHasher) HashAnchor(ctx context.Context, workspaceID, rootName, relPath string) (string, error) {
	return h.workspaces.HashFile(ctx, workspaceID, rootName, relPath)
}

// seedMemory makes two workspaces, the first with a root of two files and four
// entries.
func seedMemory(t *testing.T, dataDir string) {
	t.Helper()
	home := filepath.Dir(dataDir)
	repo := filepath.Join(home, "repo")
	for _, dir := range []string{repo, filepath.Join(repo, "docs")} {
		if err := os.Mkdir(dir, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	for name, text := range map[string]string{"a.txt": "alpha\n", "docs/b.md": "beta\n"} {
		if err := os.WriteFile(filepath.Join(repo, name), []byte(text), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	db := openGoStore(t, dataDir)
	defer closeGoStore(t, db)
	fugueHome := filepath.Join(home, "f")
	paths := workspace.Paths{FugueHome: fugueHome, WorkspacesDir: filepath.Join(fugueHome, "workspaces"), DataDir: dataDir}
	service := workspace.NewService(paths, db.DB(), secretsClock(), ids.NewSequence("contract-ws"))
	made, err := service.CreateWorkspace(t.Context(), workspace.CreateWorkspaceRequest{
		Name: "contract", HomeDir: filepath.Join(home, "h"),
		Roots: []workspace.RootSpec{{Name: "repo", Path: repo, Access: workspace.AccessReadWrite}},
	})
	if err != nil || made.ID != memoryWorkspace {
		t.Fatalf("CreateWorkspace: %v", err)
	}
	others := workspace.NewService(paths, db.DB(), secretsClock(), ids.NewSequence("contract-other"))
	other, err := others.CreateWorkspace(t.Context(), workspace.CreateWorkspaceRequest{Name: "other", HomeDir: filepath.Join(home, "o")})
	if err != nil || other.ID != otherWorkspace {
		t.Fatalf("CreateWorkspace: %+v %v", other, err)
	}
	store, err := workspacememory.NewStore(db.DB(), secretsClock(), ids.NewSequence("seed"), seedScanner{}, seedHasher{service}, nil, workspacememory.Config{})
	if err != nil {
		t.Fatalf("NewStore: %v", err)
	}
	for _, in := range seedEntries() {
		if _, err := store.Add(t.Context(), &in); err != nil {
			t.Fatalf("Add %q: %v", in.Label, err)
		}
	}
}

func seedEntries() []workspacememory.AddInput {
	user := workspacememory.Provenance{Principal: "app"}
	entry := func(kind workspacememory.Kind, label, summary, body string, keywords ...string) workspacememory.AddInput {
		return workspacememory.AddInput{
			WorkspaceID: memoryWorkspace, Kind: kind, Label: label, Summary: summary, Body: body, Keywords: keywords,
			Author: workspacememory.AuthorUser, Provenance: user,
		}
	}
	fact := entry(workspacememory.KindFact, "vault records", "The vault seals every record before it is stored.",
		"Records are sealed with a key that only the unlocked vault holds.", "mật khẩu", "niêm phong")
	fact.Anchors = []workspacememory.AnchorInput{{RootName: "repo", RelPath: "a.txt"}}
	agent := entry(workspacememory.KindDecision, "socket path", "The host listens on a socket in the data directory.", "")
	agent.Author = workspacememory.AuthorAgent
	agent.Provenance = workspacememory.Provenance{Principal: "session", SessionID: "seed-session", Role: "lead"}
	return []workspacememory.AddInput{
		fact,
		entry(workspacememory.KindNote, "release checklist", "The release is built from a clean checkout of the main branch.",
			"Tag the commit, then build. Đăng nhập trước khi phát hành.\n<a & b> \u00e9", "release", "Đăng nhập"),
		entry(workspacememory.KindPinned, "house style", "Every commit carries the ticket of the work it belongs to.", "", "commit"),
		agent,
	}
}
