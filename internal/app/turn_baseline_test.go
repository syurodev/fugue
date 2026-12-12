package app

// FUG-266 (file editor FE-14): the content a file had when the turn that last
// changed it started is kept out of the turn-start snapshot, bounded, and
// served to the app.

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/workspace"
)

const baselineWorkDir = "/work"

// TestTurnBaselineKeepsTheStartOfTheTurnThatLastChangedAFile: after two turns,
// a file changed by both has the content the second turn started with, a file
// only the first turn changed keeps the first turn's start, a created file has
// an empty baseline that says it did not exist, and binary, deleted and huge
// files are not offered. Ending the session drops them all.
func TestTurnBaselineKeepsTheStartOfTheTurnThatLastChangedAFile(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	writeTestFile(t, filepath.Join(dir, "main.go"), "package main\r\n// v0\r\n")
	writeTestFile(t, filepath.Join(dir, "only1.txt"), "one")
	writeTestFile(t, filepath.Join(dir, "gone.txt"), "gone\n")
	writeTestFile(t, filepath.Join(dir, "blob.bin"), "ok\x00bin")
	writeTestFile(t, filepath.Join(dir, "huge.txt"), strings.Repeat("x", TurnBaselineFileCap+1))
	h := newTurnDiffHarness(t, dir, realTurnSnapshots(t))
	h.runTurn(func() {
		writeTestFile(t, filepath.Join(dir, "main.go"), "package main\r\n// v1\r\n")
		writeTestFile(t, filepath.Join(dir, "only1.txt"), "one!")
		writeTestFile(t, filepath.Join(dir, "created.txt"), "new\n")
		writeTestFile(t, filepath.Join(dir, "blob.bin"), "ok\x00bin2")
		writeTestFile(t, filepath.Join(dir, "huge.txt"), strings.Repeat("y", TurnBaselineFileCap+1))
		if err := os.Remove(filepath.Join(dir, "gone.txt")); err != nil {
			t.Fatal(err)
		}
	})
	h.runTurn(func() { writeTestFile(t, filepath.Join(dir, "main.go"), "package main\r\n// v2\r\n") })

	real, err := filepath.EvalSymlinks(dir)
	if err != nil {
		t.Fatal(err)
	}
	at := func(name string) TurnBaselineView {
		return h.manager.TurnBaseline(testActorSessionID, filepath.Join(real, name))
	}
	// The editor's buffer form: LF endings, no final newline.
	turn1, turn2 := "turn-"+strconv.Itoa(1), "turn-"+strconv.Itoa(2)
	want := map[string]TurnBaselineView{
		"main.go":     {Status: TurnBaselineAvailable, Content: "package main\n// v1", FileExisted: true, TurnID: turn2},
		"only1.txt":   {Status: TurnBaselineAvailable, Content: "one", FileExisted: true, TurnID: turn1},
		"created.txt": {Status: TurnBaselineAvailable, Content: "", FileExisted: false, TurnID: turn1},
		"huge.txt":    {Status: TurnBaselineTooLarge, FileExisted: true, TurnID: turn1},
		"blob.bin":    {Status: TurnBaselineNone},
		"gone.txt":    {Status: TurnBaselineNone},
		"nothing.txt": {Status: TurnBaselineNone},
	}
	for name, view := range want {
		if got := at(name); got != view {
			t.Errorf("%s = %+v, want %+v", name, got, view)
		}
	}
	if got := h.manager.TurnBaseline("another-session", filepath.Join(real, "main.go")); got.Status != TurnBaselineNone {
		t.Fatalf("another session = %+v, want none", got)
	}

	if err := h.manager.CloseAll(t.Context()); err != nil {
		t.Fatal(err)
	}
	if got := at("main.go"); got.Status != TurnBaselineNone {
		t.Fatalf("after the session ended main.go = %+v, want none", got)
	}
}

func baselinePut(b *turnBaselines, session, workDir, turn string, names ...string) {
	entries := map[string]turnBaselineEntry{}
	for _, n := range names {
		entries[n] = turnBaselineEntry{turnID: turn, text: "t", existed: true}
	}
	b.put(session, workDir, entries, names)
}

// TestTurnBaselineStoreBoundsFilesAndReplacesEntries: a session keeps at most 64
// files, oldest turn first, and a file changed again replaces its entry.
func TestTurnBaselineStoreBoundsFilesAndReplacesEntries(t *testing.T) {
	t.Parallel()
	b := newTurnBaselines()
	names := make([]string, 0, turnBaselineSessionFiles+6)
	for i := range turnBaselineSessionFiles + 6 {
		names = append(names, "f"+strconv.Itoa(i))
	}
	baselinePut(b, "s", baselineWorkDir, "t1", names[:turnBaselineSessionFiles]...)
	baselinePut(b, "s", baselineWorkDir, "t2", names[turnBaselineSessionFiles:]...)
	if _, ok := b.lookup("s", baselineWorkDir+"/"+names[0]); ok {
		t.Fatal("the oldest file survived the file bound")
	}
	if e, ok := b.lookup("s", baselineWorkDir+"/"+names[len(names)-1]); !ok || e.turnID != "t2" {
		t.Fatalf("the newest file = %+v, %v", e, ok)
	}
	baselinePut(b, "s", baselineWorkDir, "t3", names[10])
	if e, _ := b.lookup("s", baselineWorkDir+"/"+names[10]); e.turnID != "t3" {
		t.Fatalf("a file changed again keeps turn %s, want t3", e.turnID)
	}
	if len(b.sessions["s"].order) != len(b.sessions["s"].files) {
		t.Fatal("the eviction order and the files disagree")
	}
}

// TestTurnBaselineStoreBoundsBytesAndForgetsASession: the byte bound evicts the
// oldest files, a new working directory starts the entries over, and drop
// forgets a session.
func TestTurnBaselineStoreBoundsBytesAndForgetsASession(t *testing.T) {
	t.Parallel()
	b := newTurnBaselines()
	big := strings.Repeat("x", TurnBaselineFileCap)
	for i := range 6 {
		name := "big" + strconv.Itoa(i)
		b.put("s", baselineWorkDir, map[string]turnBaselineEntry{name: {turnID: "t", text: big, existed: true}}, []string{name})
	}
	if got := b.sessions["s"].bytes; got > turnBaselineSessionBytes {
		t.Fatalf("session holds %d bytes, over the %d bound", got, turnBaselineSessionBytes)
	}
	if _, ok := b.lookup("s", baselineWorkDir+"/big0"); ok {
		t.Fatal("the oldest big file survived the byte bound")
	}
	b.put("s", "/elsewhere", map[string]turnBaselineEntry{"x": {turnID: "t"}}, []string{"x"})
	if _, ok := b.lookup("s", baselineWorkDir+"/big5"); ok {
		t.Fatal("entries of another working directory survived")
	}
	for _, outside := range []string{"/elsewhere", "/elsewhere/../x", "/other/x"} {
		if _, ok := b.lookup("s", outside); ok {
			t.Fatalf("%s must not match", outside)
		}
	}
	b.drop("s")
	if _, ok := b.lookup("s", "/elsewhere/x"); ok {
		t.Fatal("a dropped session still answers")
	}
}

// TestReadTurnBaselineIsAppOnlyConfinedAndTyped proves the host-level half:
// only the app client asks, the session is named, the path stays inside the
// root, and a known baseline comes back in the editor's form.
func TestReadTurnBaselineIsAppOnlyConfinedAndTyped(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	ctx := t.Context()
	real, err := filepath.EvalSymlinks(f.rootDir)
	if err != nil {
		t.Fatal(err)
	}
	f.rt.vendors.sessions.baselines.put("sess", real, map[string]turnBaselineEntry{
		localFileNotes: {turnID: "turn-9", text: "# before", existed: true},
	}, []string{localFileNotes})

	got, err := f.rt.ReadTurnBaseline(ctx, string(KindApp), "sess", f.ws.ID, "main", localFileNotes)
	if err != nil || got.Status != TurnBaselineAvailable || got.Content != "# before" || got.TurnID != "turn-9" {
		t.Fatalf("baseline = (%+v, %v)", got, err)
	}
	if none, noneErr := f.rt.ReadTurnBaseline(ctx, string(KindApp), "sess", f.ws.ID, "main", "nested/inner.go"); noneErr != nil || none.Status != TurnBaselineNone {
		t.Fatalf("an unchanged file = (%+v, %v), want none", none, noneErr)
	}
	if _, badErr := f.rt.ReadTurnBaseline(ctx, string(KindApp), "", f.ws.ID, "main", localFileNotes); errcode.CodeOf(badErr) != errcode.InvalidArgument {
		t.Fatalf("no session error = %v", badErr)
	}
	for _, path := range []string{"../outside/secret.txt", "missing.txt", "/etc/passwd"} {
		if _, outErr := f.rt.ReadTurnBaseline(ctx, string(KindApp), "sess", f.ws.ID, "main", path); errcode.CodeOf(outErr) == "" {
			t.Fatalf("%s must be refused with a public code", path)
		}
	}
}

// TestReadTurnBaselineDeniesEveryClientButTheApp: the session principal and the
// other client kinds are refused before the path is looked at.
func TestReadTurnBaselineDeniesEveryClientButTheApp(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	for _, principal := range []string{PrincipalSession, string(KindTUI), string(KindCLI), string(KindAppBackground)} {
		if _, deniedErr := f.rt.ReadTurnBaseline(t.Context(), principal, "sess", f.ws.ID, "main", localFileNotes); errcode.CodeOf(deniedErr) != errcode.PermissionDenied {
			t.Fatalf("%s error = %v, want permission_denied", principal, deniedErr)
		}
	}
}

// TestEditableTextMatchesTheBuffer keeps the baseline comparable with what the
// editor holds: BOM and final newline off, CRLF to LF, mixed endings kept.
func TestEditableTextMatchesTheBuffer(t *testing.T) {
	t.Parallel()
	for in, want := range map[string]string{
		"a\r\nb\r\n":      "a\nb",
		"\xef\xbb\xbfx\n": "x",
		"a\r\nb\nc":       "a\r\nb\nc",
		"":                "",
		"no newline":      "no newline",
		"trailing\n\n":    "trailing\n",
	} {
		if got := workspace.EditableText([]byte(in)); got != want {
			t.Errorf("EditableText(%q) = %q, want %q", in, got, want)
		}
	}
}
