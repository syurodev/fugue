package app

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/workspace"
)

const (
	editNotes  = "notes.txt"
	editOther  = "other.txt"
	editSecret = "EDITOR-SECRET-BODY-4711"
	editEscape = "../escape.txt"
)

// editHostFixture is one host with a writable root holding two small files.
type editHostFixture struct {
	rt   *HostRuntime
	clk  *clock.Fake
	ws   *WorkspaceView
	root string
}

func newEditHostFixture(t *testing.T) *editHostFixture {
	t.Helper()
	clk := clock.NewFake(time.Unix(100, 0))
	deps := testHostDeps(t, t.TempDir(), clk, newScriptedTransport())
	deps.WorkspaceEnv = config.MapEnv{config.EnvFugueHome: filepath.Join(t.TempDir(), "Fugue")}
	host, err := StartHost(t.Context(), deps)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := host.Close(); closeErr != nil {
			t.Errorf("close host: %v", closeErr)
		}
	})
	rt := host.Runtime()
	created, err := rt.CreateWorkspace(t.Context(), string(KindApp), "editing")
	if err != nil {
		t.Fatal(err)
	}
	root := filepath.Join(t.TempDir(), "main")
	if err := os.MkdirAll(root, 0o700); err != nil {
		t.Fatal(err)
	}
	f := &editHostFixture{rt: rt, clk: clk, ws: created, root: root}
	f.put(t, editNotes, "hello\n")
	f.put(t, editOther, "other\n")
	if _, err := rt.AddWorkspaceRoot(t.Context(), string(KindApp), created.ID, teamTestRootName, root, "rw", created.ConfigHash); err != nil {
		t.Fatal(err)
	}
	return f
}

func (f *editHostFixture) put(t *testing.T, name, content string) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(f.root, name), []byte(content), 0o600); err != nil {
		t.Fatal(err)
	}
}

func (f *editHostFixture) notes(t *testing.T) string {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join(f.root, editNotes)) // #nosec G304 -- a file the test wrote in its own temp directory.
	if err != nil {
		t.Fatal(err)
	}
	return string(raw)
}

func (f *editHostFixture) cmd(commandID, base, content string) *WriteWorkspaceFileCommand {
	return &WriteWorkspaceFileCommand{
		Principal: string(KindApp), CommandID: commandID, WorkspaceID: f.ws.ID, RootName: teamTestRootName,
		Path: editNotes, BaseVersion: base, Content: content,
	}
}

func hexSHA(s string) string {
	sum := sha256.Sum256([]byte(s))
	return hex.EncodeToString(sum[:])
}

// TestWriteWorkspaceFileIsAppOnlyConditionalAndIdempotent covers the host
// level of FE-E02: the same command_id gives the first result and writes
// nothing again, a stale base writes nothing and carries the current version,
// and only the app client kind may call it.
func TestWriteWorkspaceFileIsAppOnlyConditionalAndIdempotent(t *testing.T) {
	t.Parallel()
	f := newEditHostFixture(t)
	read, err := f.rt.ReadWorkspaceFile(t.Context(), string(KindApp), f.ws.ID, teamTestRootName, editNotes, 0, 0)
	if err != nil || read.Version != hexSHA("hello\n") || read.LineEnding != "lf" || !read.FinalNewline || read.ReadOnly {
		t.Fatalf("read = (%+v, %v)", read, err)
	}
	assertWriteRefusedForNonApp(t, f, read.Version)
	assertWriteNeedsCommandAndBase(t, f, read.Version)

	first, err := f.rt.WriteWorkspaceFile(t.Context(), f.cmd("c1", read.Version, "saved"))
	if err != nil || first.Version != hexSHA("saved\n") || f.notes(t) != "saved\n" {
		t.Fatalf("first save = (%+v, %v), disk %q", first, err, f.notes(t))
	}
	f.put(t, editNotes, "an agent wrote this\n")
	assertRetryReturnsTheFirstResult(t, f, read.Version, first)

	assertStaleSaveCarriesTheCurrentVersion(t, f, first.Version)
}

func assertStaleSaveCarriesTheCurrentVersion(t *testing.T, f *editHostFixture, stale string) {
	t.Helper()
	_, err := f.rt.WriteWorkspaceFile(t.Context(), f.cmd("c2", stale, "mine"))
	var changed *FileChangedError
	if errcode.CodeOf(err) != errcode.WorkspaceFileChanged || !errors.As(err, &changed) || changed.CurrentVersion() != hexSHA("an agent wrote this\n") {
		t.Fatalf("stale save error = %v, want file_changed with the current version", err)
	}
	if f.notes(t) != "an agent wrote this\n" {
		t.Fatal("a refused save changed the file")
	}
}

func assertWriteRefusedForNonApp(t *testing.T, f *editHostFixture, base string) {
	t.Helper()
	for _, principal := range []string{string(KindTUI), string(KindCLI), string(KindAppBackground), PrincipalSession} {
		denied := f.cmd("c-denied", base, "x")
		denied.Principal = principal
		if _, err := f.rt.WriteWorkspaceFile(t.Context(), denied); errcode.CodeOf(err) != errcode.PermissionDenied {
			t.Fatalf("%s write error = %v, want permission_denied", principal, err)
		}
	}
}

func assertWriteNeedsCommandAndBase(t *testing.T, f *editHostFixture, base string) {
	t.Helper()
	for _, bad := range []*WriteWorkspaceFileCommand{f.cmd("", base, "x"), f.cmd("c-x", "", "x")} {
		if _, err := f.rt.WriteWorkspaceFile(t.Context(), bad); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Fatalf("incomplete command error = %v, want invalid_argument", err)
		}
	}
}

// assertRetryReturnsTheFirstResult resends c1 after an agent changed the file:
// the answer is the first one and nothing is written again.
func assertRetryReturnsTheFirstResult(t *testing.T, f *editHostFixture, base string, first *WorkspaceFileStamp) {
	t.Helper()
	again, err := f.rt.WriteWorkspaceFile(t.Context(), f.cmd("c1", base, "saved"))
	if err != nil || *again != *first || f.notes(t) != "an agent wrote this\n" {
		t.Fatalf("retry = (%+v, %v), disk %q; want the first result and no second write", again, err, f.notes(t))
	}
	if _, reuseErr := f.rt.WriteWorkspaceFile(t.Context(), f.cmd("c1", base, "different")); errcode.CodeOf(reuseErr) != errcode.InvalidArgument {
		t.Fatalf("reused command_id error = %v, want invalid_argument", reuseErr)
	}
}

// TestWriteWorkspaceFileRefusalsUseThePublicCodes maps the domain refusals.
func TestWriteWorkspaceFileRefusalsUseThePublicCodes(t *testing.T) {
	t.Parallel()
	f := newEditHostFixture(t)
	if err := os.MkdirAll(filepath.Join(f.root, ".git"), 0o700); err != nil {
		t.Fatal(err)
	}
	f.put(t, ".git/config", "[core]")
	cases := map[string]struct {
		path string
		want errcode.Code
	}{
		"climb":        {editEscape, errcode.WorkspacePathOutsideRoot},
		"no such file": {"gone.txt", errcode.WorkspaceFileNotFound},
		"git dir":      {".git/config", errcode.WorkspaceFileReadOnly},
	}
	for name, tc := range cases {
		cmd := f.cmd("c-"+name, hexSHA("x"), editSecret)
		cmd.Path = tc.path
		_, err := f.rt.WriteWorkspaceFile(t.Context(), cmd)
		if errcode.CodeOf(err) != tc.want || strings.Contains(err.Error(), editSecret) {
			t.Fatalf("%s error = %v, want %s", name, err, tc.want)
		}
	}
	tooLarge := f.cmd("c-big", hexSHA("x"), strings.Repeat("x", workspace.FileReadMaxBytes+1))
	if _, err := f.rt.WriteWorkspaceFile(t.Context(), tooLarge); errcode.CodeOf(err) != errcode.WorkspaceFileTooLarge {
		t.Fatalf("over-limit error = %v", err)
	}
}

type fileChangedPayload struct {
	WorkspaceID string `json:"workspace_id"`
	RootName    string `json:"root_name"`
	Path        string `json:"path"`
	Version     string `json:"version"`
	Deleted     bool   `json:"deleted"`
}

func (f *editHostFixture) nextChange(t *testing.T, sub *Subscription) (fileChangedPayload, string) {
	t.Helper()
	// File system events reach the watcher asynchronously, so step the fake
	// clock in coalescing-window steps until a change is published.
	var event Event
	testutil.Spin(t, "a published change", func() bool {
		f.clk.Advance(workspace.FileWatchInterval)
		var ok bool
		event, ok = sub.popEvent()
		return ok
	})
	if event.Type != EventWorkspaceFileChanged {
		t.Fatalf("event = %+v, want file_changed", event)
	}
	var p fileChangedPayload
	if err := json.Unmarshal(event.Payload, &p); err != nil {
		t.Fatal(err)
	}
	return p, string(event.Payload)
}

func (f *editHostFixture) openFile(path string) []OpenFileRef {
	return []OpenFileRef{{WorkspaceID: f.ws.ID, RootName: teamTestRootName, Path: path}}
}

// TestSetOpenFilesAndTheTopicAreAppOnly pins FE-11 for the watcher.
func TestSetOpenFilesAndTheTopicAreAppOnly(t *testing.T) {
	t.Parallel()
	f := newEditHostFixture(t)
	ctx := t.Context()
	if _, err := f.rt.Subscribe(ctx, SubscribeParams{Principal: string(KindTUI), Topic: TopicWorkspaceFiles}); !errors.Is(err, ErrSubscriptionDenied) {
		t.Fatalf("tui subscribe error = %v, want denied", err)
	}
	if _, err := f.rt.SetOpenFiles(ctx, string(KindTUI), "conn-1", "win-1", f.openFile(editNotes)); errcode.CodeOf(err) != errcode.PermissionDenied {
		t.Fatalf("tui SetOpenFiles error = %v, want permission_denied", err)
	}
	if _, err := f.rt.SetOpenFiles(ctx, string(KindApp), "conn-1", "", f.openFile(editNotes)); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("empty window_id error = %v, want invalid_argument", err)
	}
	tooMany := make([]OpenFileRef, workspace.OpenFilesMax+1)
	if _, err := f.rt.SetOpenFiles(ctx, string(KindApp), "conn-1", "win-1", tooMany); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("257 files error = %v, want invalid_argument", err)
	}
}

// TestWorkspaceFilesTopicReportsOpenFilesWithoutContent is FE-E03 and FE-E08 at
// the host: a change of an open file arrives with its version and no content, a
// file outside every set is silent, our own save is reported, and a closed
// connection's set is dropped.
func TestWorkspaceFilesTopicReportsOpenFilesWithoutContent(t *testing.T) {
	t.Parallel()
	f := newEditHostFixture(t)
	ctx := t.Context()
	sub, err := f.rt.Subscribe(ctx, SubscribeParams{Principal: string(KindApp), Topic: TopicWorkspaceFiles})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(sub.Close)
	if n, setErr := f.rt.SetOpenFiles(ctx, string(KindApp), "conn-1", "win-1", f.openFile(editNotes)); setErr != nil || n != 1 {
		t.Fatalf("SetOpenFiles = (%d, %v)", n, setErr)
	}

	f.put(t, editNotes, editSecret+"\n")
	f.put(t, editOther, "changed but not open\n")
	got, raw := f.nextChange(t, sub)
	if got.Path != editNotes || got.WorkspaceID != f.ws.ID || got.RootName != teamTestRootName || got.Version != hexSHA(editSecret+"\n") || got.Deleted {
		t.Fatalf("change = %+v", got)
	}
	if strings.Contains(raw, editSecret) {
		t.Fatalf("the event carries file content: %s", raw)
	}

	saved := assertOwnSaveIsReported(t, f, sub, got.Version)

	assertDisconnectDropsTheSet(t, f, sub, saved)
}

// assertOwnSaveIsReported saves notes.txt as conn-1's own write and checks the
// topic reports it, returning the saved version.
func assertOwnSaveIsReported(t *testing.T, f *editHostFixture, sub *Subscription, base string) string {
	t.Helper()
	stamp, err := f.rt.WriteWorkspaceFile(t.Context(), f.cmd("c1", base, "saved"))
	if err != nil {
		t.Fatal(err)
	}
	if own, _ := f.nextChange(t, sub); own.Path != editNotes || own.Version != stamp.Version {
		t.Fatalf("own save event = %+v, want version %s", own, stamp.Version)
	}
	return stamp.Version
}

// assertDisconnectDropsTheSet has conn-2 watch other.txt and conn-1 disconnect.
// The next event is other.txt's, so notes.txt (changed too, and sorted first)
// was dropped.
//
// A save can be reported twice with the same version: a poll already armed by a
// file system event can see the renamed file and report it before Notify runs,
// and Notify then forces a second report of that version. A repeat of the saved
// version of notes.txt is therefore skipped; any other change to notes.txt
// fails the test.
func assertDisconnectDropsTheSet(t *testing.T, f *editHostFixture, sub *Subscription, savedVersion string) {
	t.Helper()
	if _, err := f.rt.SetOpenFiles(t.Context(), string(KindApp), "conn-2", "win-2", f.openFile(editOther)); err != nil {
		t.Fatal(err)
	}
	f.rt.LeaseReleased(t.Context(), "conn-1")
	f.put(t, editNotes, "after the disconnect\n")
	f.put(t, editOther, "other again\n")
	next, _ := f.nextChange(t, sub)
	for next.Path == editNotes && next.Version == savedVersion {
		next, _ = f.nextChange(t, sub)
	}
	if next.Path != editOther {
		t.Fatalf("after the disconnect the change is %+v, want other.txt only", next)
	}
}

// wantCreateRefusal creates a file as principal and checks the typed refusal.
func (f *editHostFixture) wantCreateRefusal(t *testing.T, principal, path string, want errcode.Code) {
	t.Helper()
	cmd := &CreateWorkspaceFileCommand{Principal: principal, WorkspaceID: f.ws.ID, RootName: teamTestRootName, Path: path, Content: ""}
	if _, err := f.rt.CreateWorkspaceFile(t.Context(), cmd); errcode.CodeOf(err) != want {
		t.Fatalf("%s create %q error = %v, want %s", principal, path, err, want)
	}
}

// TestCreateWorkspaceFileIsAppOnlyAndNeverReplaces covers the host level of
// "New .sql file" (FUG-293): only the app client kind may create, the new file
// appears with its first text, and a second create at the same path is refused
// with workspace.file_exists and leaves the file alone.
func TestCreateWorkspaceFileIsAppOnlyAndNeverReplaces(t *testing.T) {
	t.Parallel()
	f := newEditHostFixture(t)
	const made = "queries/orders-1.sql"
	for _, principal := range []string{string(KindTUI), string(KindCLI), string(KindAppBackground), PrincipalSession} {
		f.wantCreateRefusal(t, principal, made, errcode.PermissionDenied)
	}
	if _, err := os.Stat(filepath.Join(f.root, "queries")); !os.IsNotExist(err) {
		t.Fatalf("a refused create made a folder: %v", err)
	}
	cmd := &CreateWorkspaceFileCommand{Principal: string(KindApp), WorkspaceID: f.ws.ID, RootName: teamTestRootName, Path: made, Content: ""}
	stamp, err := f.rt.CreateWorkspaceFile(t.Context(), cmd)
	if err != nil || stamp.Version != hexSHA("") || stamp.Size != 0 {
		t.Fatalf("create = (%+v, %v)", stamp, err)
	}
	read, err := f.rt.ReadWorkspaceFile(t.Context(), string(KindApp), f.ws.ID, teamTestRootName, made, 0, 0)
	if err != nil || read.Version != stamp.Version || read.Content != "" {
		t.Fatalf("read after create = (%+v, %v)", read, err)
	}
	f.wantCreateRefusal(t, string(KindApp), made, errcode.WorkspaceFileExists)
	f.wantCreateRefusal(t, string(KindApp), editEscape, errcode.WorkspacePathOutsideRoot)
	f.wantCreateRefusal(t, string(KindApp), ".claude/settings.local.json", errcode.WorkspaceCreateInvalid)
	again, err := f.rt.ReadWorkspaceFile(t.Context(), string(KindApp), f.ws.ID, teamTestRootName, made, 0, 0)
	if err != nil || again.Content != "" {
		t.Fatalf("file after the refused create = (%+v, %v)", again, err)
	}
}
