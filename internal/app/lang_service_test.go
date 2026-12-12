package app

import (
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/lang"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/fakelsp"
)

const (
	langRoot = "main"
	langMain = "main.go"
)

// langFixture is a host whose language server table holds the fake server, a
// workspace with one read-write root and the files the locations name.
type langFixture struct {
	hp      *HostProcess
	rt      *HostRuntime
	wsID    string
	rootDir string
	dataDir string
	outside string
	result  string
}

func newLangFixture(t *testing.T, mode string) *langFixture {
	t.Helper()
	ctx := t.Context()
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	dataDir := t.TempDir()
	result := filepath.Join(t.TempDir(), "result.json")
	deps := testHostDeps(t, dataDir, clock.NewFake(time.Unix(100, 0)), newScriptedTransport())
	deps.WorkspaceEnv = config.MapEnv{config.EnvFugueHome: filepath.Join(t.TempDir(), "Fugue")}
	deps.TestLangProcessClock = testutil.OSClock()
	deps.TestLanguageServers = []lang.Spec{{Language: "go", Command: exe, Args: fakelsp.Args(mode, result), Files: map[string]string{".go": "go"}}}
	hp, err := StartHost(ctx, deps)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := hp.Close(); closeErr != nil {
			t.Errorf("close host: %v", closeErr)
		}
	})
	rt := hp.Runtime()
	created, err := rt.CreateWorkspace(ctx, string(KindApp), "lang")
	if err != nil {
		t.Fatal(err)
	}
	rootDir, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	outside, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	if _, err := rt.AddWorkspaceRoot(ctx, string(KindApp), created.ID, langRoot, rootDir, "rw", created.ConfigHash); err != nil {
		t.Fatal(err)
	}
	f := &langFixture{hp: hp, rt: rt, wsID: created.ID, rootDir: rootDir, dataDir: dataDir, outside: outside, result: result}
	f.write(t, f.rootDir, langMain, "package main\n")
	return f
}

func (f *langFixture) write(t *testing.T, dir, name, content string) string {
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

func (f *langFixture) answer(t *testing.T, locations ...string) {
	t.Helper()
	f.write(t, filepath.Dir(f.result), filepath.Base(f.result), "["+strings.Join(locations, ",")+"]")
}

func langLocation(path string, line int) string {
	return `{"uri":"file://` + path + `","range":{"start":{"line":` + strconv.Itoa(line) + `,"character":2}}}`
}

func (f *langFixture) definition(t *testing.T, principal string) ([]LangLocationView, error) {
	t.Helper()
	return f.rt.GoToDefinition(t.Context(), principal, LangDocRef{WorkspaceID: f.wsID, RootName: langRoot, Path: langMain}, 0, 0)
}

// taskNames lists the names of the supervised tasks the host has started.
func (hp *HostProcess) taskNames() []string {
	hp.tasksMu.Lock()
	defer hp.tasksMu.Unlock()
	names := make([]string, 0, len(hp.tasks))
	for _, task := range hp.tasks {
		names = append(names, task.Name())
	}
	return names
}

func (hp *HostProcess) hasTask(name string) bool {
	return slices.Contains(hp.taskNames(), name)
}

func langErrorCode(err error) errcode.Code {
	var coded *errcode.Error
	if errors.As(err, &coded) {
		return coded.Code()
	}
	return ""
}

// TestGoToDefinitionThroughTheHost is FE-E05 and FE-E06 with a real workspace:
// the consent is asked, stored in the workspace configuration and then
// honoured; locations pass the real path rules; the app only.
func TestGoToDefinitionThroughTheHost(t *testing.T) {
	t.Parallel()
	f := newLangFixture(t, fakelsp.Normal)
	f.assertGateBeforeConsent(t)
	f.allow(t)
	f.assertLocationsPassThePathRules(t)

	// A refusal stops the workspace's servers and nothing starts again.
	if err := f.rt.SetLanguageConsent(t.Context(), string(KindApp), f.wsID, false); err != nil {
		t.Fatal(err)
	}
	if _, err := f.definition(t, string(KindApp)); langErrorCode(err) != errcode.LangConsentRequired {
		t.Fatalf("after a refusal: %v, want lang.consent_required", err)
	}
	testutil.Poll(t, "the server exits", func() bool {
		_, statErr := os.Stat(fakelsp.ExitedPath(f.result))
		return statErr == nil
	})
}

// assertGateBeforeConsent pins that nothing runs, and no task exists, until the
// app asks with the workspace's consent, and that only the app client asks.
func (f *langFixture) assertGateBeforeConsent(t *testing.T) {
	t.Helper()
	for _, task := range f.hp.taskNames() {
		if strings.HasPrefix(task, "lang.") {
			t.Fatalf("an idle host has the task %q", task)
		}
	}
	if _, err := f.definition(t, string(KindCLI)); langErrorCode(err) != errcode.PermissionDenied {
		t.Fatalf("a non-app client: %v, want permission_denied", err)
	}
	if _, err := f.definition(t, string(KindApp)); langErrorCode(err) != errcode.LangConsentRequired {
		t.Fatalf("without consent: %v, want lang.consent_required", err)
	}
	servers, err := f.rt.ListLanguageServers(t.Context(), string(KindApp), f.wsID)
	if err != nil || len(servers) != 1 || servers[0].Consent != lang.ConsentAsk || servers[0].State != "stopped" || !servers[0].Installed {
		t.Fatalf("list = (%+v, %v)", servers, err)
	}
	if err := f.rt.SetLanguageConsent(t.Context(), string(KindCLI), f.wsID, true); langErrorCode(err) != errcode.PermissionDenied {
		t.Fatalf("a non-app client set the consent: %v", err)
	}
}

// allow records the consent and checks it landed in the workspace configuration.
func (f *langFixture) allow(t *testing.T) {
	t.Helper()
	if err := f.rt.SetLanguageConsent(t.Context(), string(KindApp), f.wsID, true); err != nil {
		t.Fatal(err)
	}
	cfg, _, err := f.rt.workspaces.domain.GetEffectiveConfig(t.Context(), f.wsID, nil)
	if err != nil || cfg.Policy.LanguageServers != lang.ConsentAllow {
		t.Fatalf("the consent is not in the workspace configuration: (%q, %v)", cfg.Policy.LanguageServers, err)
	}
}

func (f *langFixture) assertLocationsPassThePathRules(t *testing.T) {
	t.Helper()
	stdlib := f.write(t, f.outside, "fmt/print.go", "package fmt\n")
	f.write(t, f.rootDir, "pkg/util.go", "package pkg\n")
	f.write(t, f.rootDir, ".git/config", "[core]\n")
	secret := f.write(t, f.dataDir, "notes/private.txt", "private\n")
	f.write(t, f.outside, "bin.o", "\x7fELF\x00\x00")
	f.answer(t,
		langLocation(filepath.Join(f.rootDir, "pkg", "util.go"), 4),
		langLocation(stdlib, 7),
		langLocation(filepath.Join(f.rootDir, ".git", "config"), 0),
		langLocation(secret, 0),
		langLocation(filepath.Join(f.outside, "bin.o"), 0),
		langLocation(filepath.Join(f.rootDir, "missing.go"), 0),
		langLocation("/etc/../etc/hostname", 0),
	)
	got, err := f.definition(t, string(KindApp))
	if err != nil {
		t.Fatal(err)
	}
	want := []LangLocationView{
		{InsideRoot: true, RootName: langRoot, Path: "pkg/util.go", AbsolutePath: filepath.Join(f.rootDir, "pkg", "util.go"), Line: 4, Character: 2},
		{AbsolutePath: stdlib, Line: 7, Character: 2},
	}
	if len(got) != len(want) {
		t.Fatalf("locations = %+v, want %+v", got, want)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Errorf("location %d = %+v, want %+v", i, got[i], want[i])
		}
	}
	if !f.hp.hasTask("lang.server") {
		t.Fatal("the server has no supervised task")
	}
}

// TestApplyEditFromAServerChangesNoFileThroughTheHost is FE-E05 through the
// host: the server asks for an edit and the file stays as it was.
func TestApplyEditFromAServerChangesNoFileThroughTheHost(t *testing.T) {
	t.Parallel()
	f := newLangFixture(t, fakelsp.ApplyEdit)
	app := string(KindApp)
	f.allow(t)
	f.answer(t, langLocation(filepath.Join(f.rootDir, langMain), 0))
	if got, err := f.definition(t, app); err != nil || len(got) != 1 {
		t.Fatalf("definition = (%v, %v)", got, err)
	}
	raw, err := os.ReadFile(filepath.Join(f.rootDir, langMain))
	if err != nil || string(raw) != "package main\n" {
		t.Fatalf("main.go = (%q, %v)", raw, err)
	}
	replies, err := os.ReadFile(fakelsp.ReplyPath(f.result))
	if err != nil || !strings.Contains(string(replies), `"applied":false`) {
		t.Fatalf("the host did not refuse the edit: (%q, %v)", replies, err)
	}
}

func TestSyncAndListThroughTheHost(t *testing.T) {
	t.Parallel()
	f := newLangFixture(t, fakelsp.Normal)
	app := string(KindApp)
	ref := LangDocRef{WorkspaceID: f.wsID, RootName: langRoot, Path: langMain}
	if err := f.rt.SyncDocument(t.Context(), app, ref, 1, "package main\n", false); langErrorCode(err) != errcode.LangConsentRequired {
		t.Fatalf("sync without consent: %v", err)
	}
	if err := f.rt.SyncDocument(t.Context(), string(KindCLI), ref, 1, "x", false); langErrorCode(err) != errcode.PermissionDenied {
		t.Fatalf("sync by a non-app client: %v", err)
	}
	f.allow(t)
	if err := f.rt.SyncDocument(t.Context(), app, ref, 1, "package main\n", false); err != nil {
		t.Fatal(err)
	}
	servers, err := f.rt.ListLanguageServers(t.Context(), app, f.wsID)
	if err != nil || servers[0].State != "ready" || servers[0].Consent != lang.ConsentAllow {
		t.Fatalf("list = (%+v, %v)", servers, err)
	}
	if _, err := f.rt.ListLanguageServers(t.Context(), string(KindCLI), f.wsID); langErrorCode(err) != errcode.PermissionDenied {
		t.Fatalf("list by a non-app client: %v", err)
	}
	if _, err := f.rt.ListLanguageServers(t.Context(), app, "no-such-workspace"); langErrorCode(err) != errcode.WorkspaceNotFound {
		t.Fatalf("list of an unknown workspace: %v", err)
	}
}
