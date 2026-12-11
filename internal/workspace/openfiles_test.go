package workspace

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"testing"
	"time"

	"github.com/fsnotify/fsnotify"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/testutil"
)

// The open-file watcher is driven here without a goroutine: Run executes in the
// test's own goroutine against scripted dependencies, so the test is
// deterministic. The scripted clock fires its timers the moment they are made,
// the scripted watcher hands out the events the test queued, and the emit
// callback ends the run by closing the last window's set (the loop exits when
// nothing is open any more).

const (
	aTxt    = "a.txt"
	abLines = "a\nb"
)

var errScripted = errors.New("scripted failure")

// instantClock makes timers that are already due. A run that never ends is cut
// off by cancelling its context after maxTimers timers.
type instantClock struct {
	fireDebounce, fireSafety bool
	cancel                   context.CancelFunc
	made                     int
}

const maxTimers = 500

func (c *instantClock) Now() time.Time { return time.Unix(0, 0) }

func (c *instantClock) NewTimer(d time.Duration) clock.Timer {
	c.made++
	if c.made > maxTimers {
		c.cancel()
	}
	ch := make(chan time.Time, 1)
	if (d == FileWatchInterval && c.fireDebounce) || (d == SafetyPollInterval && c.fireSafety) {
		ch <- time.Unix(0, 0)
	}
	return &instantTimer{ch: ch}
}

type instantTimer struct{ ch chan time.Time }

func (t *instantTimer) C() <-chan time.Time      { return t.ch }
func (t *instantTimer) Stop() bool               { return false }
func (t *instantTimer) Reset(time.Duration) bool { return false }

// scriptedWatcher is a DirWatcher whose events the test queues.
type scriptedWatcher struct {
	ev      chan fsnotify.Event
	errs    chan error
	added   []string
	removed []string
	failAdd map[string]bool
	closed  bool
}

func newScriptedWatcher() *scriptedWatcher {
	return &scriptedWatcher{ev: make(chan fsnotify.Event, 16), errs: make(chan error, 4), failAdd: map[string]bool{}}
}

func (w *scriptedWatcher) Add(dir string) error {
	if w.failAdd[dir] {
		return errScripted
	}
	w.added = append(w.added, dir)
	return nil
}

func (w *scriptedWatcher) Remove(dir string) error {
	w.removed = append(w.removed, dir)
	return nil
}
func (w *scriptedWatcher) Events() <-chan fsnotify.Event { return w.ev }
func (w *scriptedWatcher) Errors() <-chan error          { return w.errs }
func (w *scriptedWatcher) Close() error {
	w.closed = true
	return nil
}

type loopEnv struct {
	*editFixture
	ow      *OpenFiles
	w       *scriptedWatcher
	clk     *instantClock
	changes []*FileChange
	created int
}

// newLoopEnv builds the watcher over the fixture. onChange runs inside the
// loop after each reported change.
func newLoopEnv(t *testing.T, clk *instantClock, onChange func(*loopEnv, *FileChange)) *loopEnv {
	t.Helper()
	env := &loopEnv{editFixture: newEditFixture(t), w: newScriptedWatcher(), clk: clk}
	env.ow = NewOpenFiles(env.svc, func(c *FileChange) {
		env.changes = append(env.changes, c)
		onChange(env, c)
	}, WithClock(clk), WithDirWatcher(func() (DirWatcher, error) {
		env.created++
		return env.w, nil
	}))
	return env
}

func (e *loopEnv) ref(path string) OpenFileRef {
	return OpenFileRef{WorkspaceID: e.wsID, RootName: testMainRoot, Path: path}
}

func (e *loopEnv) open(t *testing.T, window string, paths ...string) {
	t.Helper()
	refs := make([]OpenFileRef, 0, len(paths))
	for _, p := range paths {
		refs = append(refs, e.ref(p))
	}
	if _, err := e.ow.Set(t.Context(), "conn", window, refs); err != nil {
		t.Fatal(err)
	}
}

func (e *loopEnv) closeAll(t *testing.T) {
	t.Helper()
	e.ow.Drop("conn")
}

func (e *loopEnv) abs(t *testing.T, name string) string {
	t.Helper()
	root, err := filepath.EvalSymlinks(e.root)
	if err != nil {
		t.Fatal(err)
	}
	return filepath.Join(root, name)
}

func (e *loopEnv) run(t *testing.T) {
	t.Helper()
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	e.clk.cancel = cancel
	if err := e.ow.Run(ctx); err != nil {
		t.Fatal(err)
	}
	if ctx.Err() != nil {
		t.Fatal("the run was cut off: it did not end by itself")
	}
}

// TestOpenFilesLoopCoalescesEventsIntoOneChange: several events for one file
// make one change, and an event for an unrelated file makes none.
func TestOpenFilesLoopCoalescesEventsIntoOneChange(t *testing.T) {
	t.Parallel()
	env := newLoopEnv(t, &instantClock{fireDebounce: true}, nil)
	env.ow.emit = func(c *FileChange) {
		env.changes = append(env.changes, c)
		env.closeAll(t)
	}
	env.put(t, env.root, aTxt, []byte("a0"), 0o600)
	env.put(t, env.root, "other.txt", []byte("o"), 0o600)
	env.open(t, "w1", aTxt)
	env.put(t, env.root, aTxt, []byte("a1"), 0o600)
	for _, name := range []string{aTxt, "other.txt", aTxt, aTxt} {
		env.w.ev <- fsnotify.Event{Name: env.abs(t, name), Op: fsnotify.Write}
	}
	env.run(t)
	if len(env.changes) != 1 || env.changes[0].Ref != env.ref(aTxt) || env.changes[0].Stamp.Version != sha([]byte("a1")) {
		t.Fatalf("changes = %+v, want one for a.txt at its new version", env.changes)
	}
	if !env.w.closed {
		t.Fatal("the watcher was not closed when the loop ended")
	}
}

func TestOpenFilesLoopReportsDeletion(t *testing.T) {
	t.Parallel()
	env := newLoopEnv(t, &instantClock{fireDebounce: true}, nil)
	env.ow.emit = func(c *FileChange) {
		env.changes = append(env.changes, c)
		env.closeAll(t)
	}
	path := env.put(t, env.root, aTxt, []byte("a0"), 0o600)
	env.open(t, "w1", aTxt)
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	env.w.ev <- fsnotify.Event{Name: env.abs(t, aTxt), Op: fsnotify.Remove}
	env.run(t)
	if len(env.changes) != 1 || !env.changes[0].Deleted {
		t.Fatalf("changes = %+v, want one deletion", env.changes)
	}
}

// TestOpenFilesLoopSafetyPollFindsWhatEventsMissed: no event arrives, the poll does.
func TestOpenFilesLoopSafetyPollFindsWhatEventsMissed(t *testing.T) {
	t.Parallel()
	env := newLoopEnv(t, &instantClock{fireSafety: true}, nil)
	env.ow.emit = func(c *FileChange) {
		env.changes = append(env.changes, c)
		env.closeAll(t)
	}
	env.put(t, env.root, aTxt, []byte("a0"), 0o600)
	env.open(t, "w1", aTxt)
	env.put(t, env.root, aTxt, []byte("a1 longer"), 0o600)
	env.run(t)
	if len(env.changes) != 1 || env.changes[0].Stamp.Version != sha([]byte("a1 longer")) {
		t.Fatalf("changes = %+v, want the poll to report a.txt", env.changes)
	}
}

// TestOpenFilesLoopPollsEverythingAfterAWatcherError: an error from the
// watcher means events may be lost, so every open file is looked at at once.
func TestOpenFilesLoopPollsEverythingAfterAWatcherError(t *testing.T) {
	t.Parallel()
	env := newLoopEnv(t, &instantClock{}, nil)
	env.ow.emit = func(c *FileChange) {
		env.changes = append(env.changes, c)
		env.closeAll(t)
	}
	env.put(t, env.root, aTxt, []byte("a0"), 0o600)
	env.open(t, "w1", aTxt)
	env.put(t, env.root, aTxt, []byte("a1 longer"), 0o600)
	env.w.errs <- errScripted
	env.run(t)
	if len(env.changes) != 1 {
		t.Fatalf("changes = %+v, want one from the full poll", env.changes)
	}
}

// TestOpenFilesLoopSurvivesClosedWatcherChannels: a closed events or errors
// channel ends that source; the safety poll still reports changes.
func TestOpenFilesLoopSurvivesClosedWatcherChannels(t *testing.T) {
	t.Parallel()
	env := newLoopEnv(t, &instantClock{fireSafety: true}, nil)
	env.ow.emit = func(c *FileChange) {
		env.changes = append(env.changes, c)
		env.closeAll(t)
	}
	env.put(t, env.root, aTxt, []byte("a0"), 0o600)
	env.open(t, "w1", aTxt)
	env.put(t, env.root, aTxt, []byte("a1 longer"), 0o600)
	close(env.w.errs)
	close(env.w.ev)
	env.run(t)
	if len(env.changes) != 1 {
		t.Fatalf("changes = %+v, want the poll to report a.txt", env.changes)
	}
}

// TestOpenFilesNotifyReportsAnUnchangedFile: a save by this host is reported
// even when the stamp did not move.
func TestOpenFilesNotifyReportsAnUnchangedFile(t *testing.T) {
	t.Parallel()
	env := newLoopEnv(t, &instantClock{fireDebounce: true}, nil)
	env.ow.emit = func(c *FileChange) {
		env.changes = append(env.changes, c)
		env.closeAll(t)
	}
	env.put(t, env.root, aTxt, []byte("same"), 0o600)
	env.open(t, "w1", aTxt)
	env.ow.Notify(env.ref(aTxt))
	env.ow.Notify(env.ref("not-open.txt"))
	env.run(t)
	if len(env.changes) != 1 || env.changes[0].Stamp.Version != sha([]byte("same")) {
		t.Fatalf("changes = %+v, want the forced report", env.changes)
	}
}

// TestOpenFilesLoopEndsWithItsContext: a cancelled context stops the loop and
// closes the watcher even with files open.
func TestOpenFilesLoopEndsWithItsContext(t *testing.T) {
	t.Parallel()
	env := newLoopEnv(t, &instantClock{}, func(*loopEnv, *FileChange) {})
	env.put(t, env.root, aTxt, []byte("a"), 0o600)
	env.open(t, "w1", aTxt)
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if err := env.ow.Run(ctx); err != nil || !env.w.closed {
		t.Fatalf("Run = %v, watcher closed %v, want a clean stop", err, env.w.closed)
	}
}

// TestOpenFilesWatchesParentDirectoriesOnceAndFollowsTheUnion pins the watch
// set: deduplicated parents, released when the union shrinks, a missing
// directory left unwatched, and the limits of a set.
func TestOpenFilesWatchesParentDirectoriesOnceAndFollowsTheUnion(t *testing.T) {
	t.Parallel()
	env := newLoopEnv(t, &instantClock{}, func(*loopEnv, *FileChange) {})
	if err := os.MkdirAll(filepath.Join(env.root, "nested"), 0o700); err != nil {
		t.Fatal(err)
	}
	env.put(t, env.root, aTxt, []byte("a"), 0o600)
	env.put(t, env.root, "b.txt", []byte("b"), 0o600)
	env.put(t, filepath.Join(env.root, "nested"), "c.txt", []byte("c"), 0o600)
	env.open(t, "w1", aTxt, "b.txt", "nested/c.txt", "./a.txt")
	root := env.abs(t, "")
	want := []string{root, filepath.Join(root, "nested")}
	if got := slices.Sorted(slices.Values(env.w.added)); !slices.Equal(got, want) {
		t.Fatalf("watched = %v, want %v", got, want)
	}
	env.open(t, "w1", aTxt)
	if !slices.Equal(env.w.removed, []string{filepath.Join(root, "nested")}) {
		t.Fatalf("released = %v, want only the nested directory", env.w.removed)
	}

	// A file whose directory cannot be watched is still accepted; a path
	// outside the root is skipped; too many files is refused.
	env.w.failAdd[filepath.Join(root, "ghost")] = true
	if n, err := env.ow.Set(t.Context(), "conn", "w2", []OpenFileRef{env.ref("ghost/x.txt"), env.ref("../outside/s.txt")}); err != nil || n != 1 {
		t.Fatalf("Set = (%d, %v), want 1 watched", n, err)
	}
	many := make([]OpenFileRef, 0, OpenFilesMax+1)
	for i := range OpenFilesMax + 1 {
		many = append(many, env.ref("f"+strconv.Itoa(i)+".txt"))
	}
	if _, err := env.ow.Set(t.Context(), "other", "w9", many); CodeOf(err) != ErrTooManyOpenFiles {
		t.Fatalf("257 files error = %v", err)
	}
	if n, err := env.ow.Set(t.Context(), "conn", "w3", []OpenFileRef{{}}); err != nil || n != 0 {
		t.Fatalf("empty ref = (%d, %v), want it skipped", n, err)
	}
	if _, err := env.ow.Set(t.Context(), "conn", "w3", []OpenFileRef{{WorkspaceID: "nope", RootName: testMainRoot, Path: "x"}}); err == nil {
		t.Fatal("an unknown workspace was accepted")
	}
}

// TestOpenFilesStartsOnTheFirstFileAndRestartsAfterItEnds is the lazy
// lifecycle: one start for any number of sets, the loop ends once nothing is
// open, and the next open starts it again with a new watcher.
func TestOpenFilesStartsOnTheFirstFileAndRestartsAfterItEnds(t *testing.T) {
	t.Parallel()
	env := newLoopEnv(t, &instantClock{}, func(*loopEnv, *FileChange) {})
	var runs []func(context.Context) error
	env.ow.start = func(run func(context.Context) error) { runs = append(runs, run) }
	env.put(t, env.root, aTxt, []byte("a"), 0o600)
	env.open(t, "w1")
	if len(runs) != 0 {
		t.Fatal("the loop started with nothing open")
	}
	env.open(t, "w1", aTxt)
	env.open(t, "w2", aTxt)
	if len(runs) != 1 {
		t.Fatalf("%d starts for two sets, want 1", len(runs))
	}
	env.closeAll(t)
	if err := runs[0](t.Context()); err != nil || !env.w.closed {
		t.Fatalf("run = %v, watcher closed %v, want the loop to end by itself", err, env.w.closed)
	}
	env.w = newScriptedWatcher()
	env.open(t, "w1", aTxt)
	if len(runs) != 2 || env.created != 2 {
		t.Fatalf("starts = %d, watchers = %d, want a second of each", len(runs), env.created)
	}
}

// TestOpenFilesFallsBackToPollingWithoutAWatcher: a platform that refuses a
// watcher still gets the safety poll.
func TestOpenFilesFallsBackToPollingWithoutAWatcher(t *testing.T) {
	t.Parallel()
	clk := &instantClock{fireSafety: true}
	ctx, cancel := context.WithCancel(t.Context())
	t.Cleanup(cancel)
	clk.cancel = cancel
	e := newEditFixture(t)
	var got []*FileChange
	var ow *OpenFiles
	ow = NewOpenFiles(e.svc, func(c *FileChange) {
		got = append(got, c)
		ow.Drop("conn")
	}, WithClock(clk), WithDirWatcher(func() (DirWatcher, error) { return nil, errScripted }))
	e.put(t, e.root, aTxt, []byte("a0"), 0o600)
	if _, err := ow.Set(ctx, "conn", "w1", []OpenFileRef{{WorkspaceID: e.wsID, RootName: testMainRoot, Path: aTxt}}); err != nil {
		t.Fatal(err)
	}
	e.put(t, e.root, aTxt, []byte("a1 longer"), 0o600)
	if err := ow.Run(ctx); err != nil || len(got) != 1 {
		t.Fatalf("Run = %v, changes %+v, want the poll to report a.txt", err, got)
	}
}

// TestFSDirWatcherReportsARealWrite covers the fsnotify adapter on the real
// file system.
func TestFSDirWatcherReportsARealWrite(t *testing.T) {
	t.Parallel()
	w, err := NewFSDirWatcher()
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	if err := w.Add(dir); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, "x.txt")
	if err := os.WriteFile(path, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	if ev := testutil.Await(t, w.Events()); filepath.Dir(ev.Name) != dir {
		t.Fatalf("event %+v is not in the watched directory", ev)
	}
	if w.Errors() == nil {
		t.Fatal("no error channel")
	}
	if err := w.Remove(dir); err != nil {
		t.Fatal(err)
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
}

func TestFileFormatRoundTrips(t *testing.T) {
	t.Parallel()
	cases := map[string]struct {
		raw     string
		content string
		format  FileFormat
	}{
		"lf":               {abLines, abLines, FileFormat{LineEnding: LineEndingLF}},
		"lf final newline": {"a\nb\n", abLines, FileFormat{LineEnding: LineEndingLF, FinalNewline: true}},
		"crlf":             {"a\r\nb\r\n", abLines, FileFormat{LineEnding: LineEndingCRLF, FinalNewline: true}},
		"bom crlf":         {"\xef\xbb\xbfa\r\nb", abLines, FileFormat{LineEnding: LineEndingCRLF, BOM: true}},
		"mixed":            {"a\r\nb\nc\r\n", "a\r\nb\nc\r\n", FileFormat{LineEnding: LineEndingMixed}},
		"mixed with bom":   {"\xef\xbb\xbfa\r\nb\n", "a\r\nb\n", FileFormat{LineEnding: LineEndingMixed, BOM: true}},
		"zero bytes":       {"", "", FileFormat{LineEnding: LineEndingLF}},
		"single newline":   {"\n", "", FileFormat{LineEnding: LineEndingLF, FinalNewline: true}},
	}
	for name, tc := range cases {
		content, format := decodeEditable([]byte(tc.raw))
		if content != tc.content || format != tc.format {
			t.Fatalf("%s: decode = (%q, %+v), want (%q, %+v)", name, content, format, tc.content, tc.format)
		}
		if back := encodeEditable(content, format); string(back) != tc.raw {
			t.Fatalf("%s: encode = %q, want %q", name, back, tc.raw)
		}
	}
	// A buffer that arrives with CRLF into an LF or CRLF file is normalized first.
	if got := encodeEditable("a\r\nb", FileFormat{LineEnding: LineEndingCRLF}); string(got) != "a\r\nb" {
		t.Fatalf("crlf buffer into a crlf file = %q", got)
	}
}
