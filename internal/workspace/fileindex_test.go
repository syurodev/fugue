package workspace

import (
	"context"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"testing"
	"time"

	"github.com/fsnotify/fsnotify"

	"github.com/syurodev/fugue/internal/platform/clock"
)

const (
	idxReadme = "README.md"
	idxMainGo = "cmd/main.go"
	idxMainB  = "main:b.txt"
)

// mk writes a file with its parent directories.
func mk(t *testing.T, root, rel, content string) {
	t.Helper()
	full := filepath.Join(root, filepath.FromSlash(rel))
	if err := os.MkdirAll(filepath.Dir(full), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(full, []byte(content), 0o600); err != nil {
		t.Fatal(err)
	}
}

// idleClock is the index's clock under test. Now reads the scripted time plus
// offset and calls onNow first; a timer is due only once the watcher has no
// event or error left, so a run drains its queue before the idle check.
type idleClock struct {
	base   time.Time
	offset time.Duration
	w      func() *scriptedWatcher
	onNow  func()
}

func (c *idleClock) Now() time.Time {
	if c.onNow != nil {
		c.onNow()
	}
	return c.base.Add(c.offset)
}

func (c *idleClock) NewTimer(time.Duration) clock.Timer { return &idleTimer{c: c} }

type idleTimer struct{ c *idleClock }

func (t *idleTimer) C() <-chan time.Time {
	if w := t.c.w(); len(w.ev) != 0 || len(w.errs) != 0 {
		return nil
	}
	ch := make(chan time.Time, 1)
	ch <- t.c.base
	return ch
}
func (t *idleTimer) Stop() bool               { return false }
func (t *idleTimer) Reset(time.Duration) bool { return false }

// indexEnv is an index over the edit fixture with a scripted clock and watcher.
// No goroutine runs: a test that needs the loop calls Run itself.
type indexEnv struct {
	*editFixture
	x       *FileIndex
	clk     *idleClock
	watcher *scriptedWatcher
	started int
}

func newIndexEnv(t *testing.T, opts ...FileIndexOption) *indexEnv {
	t.Helper()
	env := &indexEnv{editFixture: newEditFixture(t), watcher: newScriptedWatcher()}
	env.clk = &idleClock{base: time.Date(2026, 12, 11, 9, 0, 0, 0, time.UTC), w: func() *scriptedWatcher { return env.watcher }}
	all := append([]FileIndexOption{
		WithIndexClock(env.clk),
		WithIndexWatcher(func() (DirWatcher, error) { env.watcher = newScriptedWatcher(); return env.watcher, nil }),
		WithIndexStarter(func(func(context.Context) error) { env.started++ }),
	}, opts...)
	env.x = NewFileIndex(env.svc, all...)
	return env
}

// advance moves the index's clock forward.
func (e *indexEnv) advance(d time.Duration) { e.clk.offset += d }

func (e *indexEnv) find(t *testing.T, query string, limit int) []string {
	t.Helper()
	res, err := e.x.Find(t.Context(), e.wsID, query, limit)
	if err != nil {
		t.Fatalf("Find(%q): %v", query, err)
	}
	out := make([]string, 0, len(res.Matches))
	for _, m := range res.Matches {
		out = append(out, m.RootName+":"+m.Path)
	}
	return out
}

func (e *indexEnv) stale() bool {
	e.x.mu.Lock()
	defer e.x.mu.Unlock()
	for _, en := range e.x.entries {
		if en.stale {
			return true
		}
	}
	return false
}

func TestFindRanksAcrossRootsDeterministically(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	mk(t, e.root, idxMainGo, "")
	mk(t, e.root, "internal/domain/main_test.go", "")
	mk(t, e.root, idxReadme, "")
	mk(t, e.roRoot, "guide/main.go", "")
	want := []string{"main:cmd/main.go", "docs:guide/main.go", "main:internal/domain/main_test.go"}
	for range 3 {
		if got := e.find(t, "main.go", 0); !slices.Equal(got, want) {
			t.Fatalf("Find = %v, want %v", got, want)
		}
	}
	if got := e.find(t, "mn", 0); len(got) != 3 || got[2] != want[2] {
		t.Fatalf("Find(mn) = %v, want the longer test path last", got)
	}
	if got := e.find(t, "", 2); !slices.Equal(got, []string{"main:README.md", "main:cmd/main.go"}) {
		t.Fatalf("empty query = %v, want shallowest first", got)
	}
}

func TestFindHonoursGitignoreNestedGitignoreAndFilesExclude(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	mk(t, e.root, ".gitignore", "*.log\nbuild/\n/secret.txt\n")
	mk(t, e.root, "keep.go", "")
	mk(t, e.root, "a.log", "")
	mk(t, e.root, "build/out.go", "")
	mk(t, e.root, "secret.txt", "")
	mk(t, e.root, "sub/secret.txt", "")
	mk(t, e.root, "sub/.gitignore", "!a.log\n*.tmp\n")
	mk(t, e.root, "sub/a.log", "")
	mk(t, e.root, "sub/x.tmp", "")
	mk(t, e.root, ".git/HEAD", "")
	mk(t, e.root, "vendor/lib.go", "")
	mk(t, e.root, "docs/vendor.md", "")
	testWriteFile(t, e.paths.ConfigPath(e.wsID), []byte("name = \"editing\"\n[files]\nexclude = [\"vendor/\"]\n\n[[roots]]\nname = \"main\"\npath = \""+
		filepath.ToSlash(e.root)+"\"\naccess = \"rw\"\n\n[[roots]]\nname = \"docs\"\npath = \""+filepath.ToSlash(e.roRoot)+"\"\naccess = \"ro\"\n"))
	got := e.find(t, "", 200)
	slices.Sort(got)
	want := []string{"main:.gitignore", "main:docs/vendor.md", "main:keep.go", "main:sub/.gitignore", "main:sub/a.log", "main:sub/secret.txt"}
	if !slices.Equal(got, want) {
		t.Fatalf("files = %v, want %v", got, want)
	}
}

func TestFindDoesNotLeaveTheRoot(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	mk(t, e.outside, "secret.txt", "")
	mk(t, e.outside, "dir/deep.txt", "")
	mk(t, e.root, "inside.txt", "")
	if err := os.Symlink(filepath.Join(e.outside, "secret.txt"), filepath.Join(e.root, "link-file")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(e.outside, filepath.Join(e.root, "link-dir")); err != nil {
		t.Fatal(err)
	}
	got := e.find(t, "", 200)
	if !slices.Equal(got, []string{"main:inside.txt"}) {
		t.Fatalf("files = %v, want only the regular file inside the root", got)
	}
	if got := e.find(t, "secret", 200); len(got) != 0 {
		t.Fatalf("a path outside the root was found: %v", got)
	}
}

func TestFindLimitsAndErrors(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	for i := range 250 {
		mk(t, e.root, "f"+strconv.Itoa(i)+".txt", "")
	}
	if got := e.find(t, "f", 0); len(got) != FindDefaultLimit {
		t.Fatalf("default limit gave %d", len(got))
	}
	if got := e.find(t, "f", 1000); len(got) != FindMaxLimit {
		t.Fatalf("limit above the cap gave %d, want %d", len(got), FindMaxLimit)
	}
	if got := e.find(t, "f", 3); len(got) != 3 {
		t.Fatalf("limit 3 gave %d", len(got))
	}
	long := make([]byte, FindQueryMaxBytes+50)
	for i := range long {
		long[i] = 'f'
	}
	if got := e.find(t, string(long), 5); len(got) != 0 {
		t.Fatalf("an over-long query matched %v", got)
	}
	if _, err := e.x.Find(t.Context(), "no-such-workspace", "x", 1); err == nil {
		t.Fatal("an unknown workspace must fail")
	}
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	e.x.mu.Lock()
	e.x.entries = map[string]*indexEntry{}
	e.x.mu.Unlock()
	if _, err := e.x.Find(ctx, e.wsID, "f", 1); err == nil {
		t.Fatal("a cancelled search must fail")
	}
}

func TestFindCapsFilesPerRootAndSaysSo(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t, WithIndexMaxFiles(3))
	for _, n := range []string{"a", "b", "c", "d", "e"} {
		mk(t, e.root, n+".txt", "")
	}
	res, err := e.x.Find(t.Context(), e.wsID, "", 200)
	if err != nil {
		t.Fatal(err)
	}
	if !res.Truncated || len(res.Matches) != 3 {
		t.Fatalf("matches = %d truncated = %v, want 3 and true", len(res.Matches), res.Truncated)
	}
}

func TestFindSkipsAMissingRoot(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	mk(t, e.root, "a.txt", "")
	if err := os.RemoveAll(e.roRoot); err != nil {
		t.Fatal(err)
	}
	if got := e.find(t, "a", 5); !slices.Equal(got, []string{"main:a.txt"}) {
		t.Fatalf("files = %v", got)
	}
}

func TestIdleHostStartsNothingUntilTheFirstFind(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	if e.started != 0 || len(e.watcher.added) != 0 {
		t.Fatal("a new index must not start a loop or a watch")
	}
	mk(t, e.root, "a.txt", "")
	e.find(t, "a", 5)
	e.find(t, "a", 5)
	if e.started != 1 {
		t.Fatalf("loops started = %d, want 1", e.started)
	}
	if !slices.Contains(e.watcher.added, mustEval(t, e.root)) {
		t.Fatalf("the root directory is not watched: %v", e.watcher.added)
	}
}

func mustEval(t *testing.T, p string) string {
	t.Helper()
	r, err := filepath.EvalSymlinks(p)
	if err != nil {
		t.Fatal(err)
	}
	return r
}

func TestEventsMarkTheListStaleAndFindRebuildsIt(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	mk(t, e.root, "a.txt", "")
	e.find(t, "", 10)
	root := mustEval(t, e.root)
	mk(t, e.root, "b.txt", "")
	for name, ev := range map[string]fsnotify.Event{
		"a write to a file":              {Name: filepath.Join(root, "a.txt"), Op: fsnotify.Write},
		"an event in an unwatched place": {Name: filepath.Join(root, "other", "x"), Op: fsnotify.Create},
	} {
		e.x.onEvent(ev)
		if e.stale() {
			t.Fatalf("%s must not mark the list stale", name)
		}
	}
	if got := e.find(t, "b", 10); len(got) != 0 {
		t.Fatalf("a change without a relevant event must not rebuild: %v", got)
	}
	e.x.onEvent(fsnotify.Event{Name: filepath.Join(root, "b.txt"), Op: fsnotify.Create})
	if !e.stale() {
		t.Fatal("a create must mark the list stale")
	}
	if got := e.find(t, "b", 10); !slices.Equal(got, []string{idxMainB}) {
		t.Fatalf("after the event Find = %v", got)
	}
	if e.stale() {
		t.Fatal("a rebuilt list must not be stale")
	}
	e.x.onEvent(fsnotify.Event{Name: filepath.Join(root, ".gitignore"), Op: fsnotify.Write})
	if !e.stale() {
		t.Fatal("a .gitignore write must mark the list stale")
	}
	e.find(t, "", 10)
	e.x.markAllStale()
	if !e.stale() {
		t.Fatal("a watcher error must mark every list stale")
	}
}

// TestRunDrainsEventsThenEndsAfterTheIdleTTL drives the loop in the test's own
// goroutine: the queued event and error are handled before the idle timer is
// due, a use inside the window pushes the expiry out, and at expiry the watcher
// is closed and every list dropped.
func TestRunDrainsEventsThenEndsAfterTheIdleTTL(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	mk(t, e.root, "a.txt", "")
	e.find(t, "", 10)
	first := e.watcher
	root := mustEval(t, e.root)
	first.ev <- fsnotify.Event{Name: filepath.Join(root, "new.txt"), Op: fsnotify.Create}
	first.errs <- errScripted
	e.advance(IndexIdleTTL / 2)
	var checks int
	var staleAtFirstCheck bool
	e.clk.onNow = func() {
		checks++
		if checks == 1 {
			staleAtFirstCheck = e.stale()
			return
		}
		if checks == 2 {
			e.clk.offset = IndexIdleTTL + 1
		}
	}
	if err := e.x.Run(t.Context()); err != nil {
		t.Fatal(err)
	}
	if !staleAtFirstCheck || checks < 2 {
		t.Fatalf("stale at the first idle check = %v after %d checks, want true after at least 2", staleAtFirstCheck, checks)
	}
	if !first.closed {
		t.Fatal("the watcher must be closed when the loop ends")
	}
	e.x.mu.Lock()
	left, running := len(e.x.entries), e.x.running
	e.x.mu.Unlock()
	if left != 0 || running {
		t.Fatalf("entries = %d running = %v after expiry", left, running)
	}
	e.clk.onNow = nil
	e.find(t, "a", 5)
	if e.started != 2 || e.watcher == first {
		t.Fatalf("the next Find must start a new loop with a new watcher (started %d)", e.started)
	}
}

func TestRunHandlesAClosedEventChannelAndStopsWithItsContext(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	mk(t, e.root, "a.txt", "")
	e.find(t, "", 10)
	close(e.watcher.ev)
	close(e.watcher.errs)
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if err := e.x.Run(ctx); err != nil {
		t.Fatal(err)
	}
	if !e.watcher.closed {
		t.Fatal("a stopped loop must close the watcher")
	}
}

func TestUnwatchedListsRebuildAfterThePollWindow(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	mk(t, e.root, "a.txt", "")
	// The watcher is created on the first Find, so script its refusal there.
	e.x.newWatcher = func() (DirWatcher, error) {
		e.watcher = newScriptedWatcher()
		e.watcher.failAdd[mustEval(t, e.root)] = true
		return e.watcher, nil
	}
	e.find(t, "", 10)
	mk(t, e.root, "b.txt", "")
	if got := e.find(t, "b", 10); len(got) != 0 {
		t.Fatalf("inside the poll window the list is reused: %v", got)
	}
	e.advance(IndexPollTTL)
	if got := e.find(t, "b", 10); !slices.Equal(got, []string{idxMainB}) {
		t.Fatalf("after the poll window Find = %v", got)
	}
}

func TestNoWatcherFallsBackToThePollWindow(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	e.x.newWatcher = func() (DirWatcher, error) { return nil, errScripted }
	mk(t, e.root, "a.txt", "")
	e.find(t, "", 10)
	mk(t, e.root, "b.txt", "")
	e.advance(IndexPollTTL)
	if got := e.find(t, "b", 10); !slices.Equal(got, []string{idxMainB}) {
		t.Fatalf("Find = %v", got)
	}
}

func TestWatchBudgetAndEviction(t *testing.T) {
	t.Parallel()
	e := newIndexEnv(t)
	e.find(t, "", 1)
	e.x.mu.Lock()
	for i := range IndexMaxWatchedDirs {
		e.x.dirOwners["/fake/"+strconv.Itoa(i)] = map[string]struct{}{"x": {}}
	}
	e.x.mu.Unlock()
	if e.x.watchDir("k", "/another") {
		t.Fatal("a directory over the watch budget must not be watched")
	}
	e.x.mu.Lock()
	e.x.dirOwners = map[string]map[string]struct{}{}
	e.x.entries = map[string]*indexEntry{}
	now := e.clk.Now()
	for i := range IndexMaxRoots + 2 {
		e.x.entries["k"+strconv.Itoa(i)] = &indexEntry{used: now.Add(time.Duration(i) * time.Second)}
	}
	e.x.evictLocked("k0")
	left := len(e.x.entries)
	_, kept := e.x.entries["k0"]
	_, k1Present := e.x.entries["k1"]
	evicted := !k1Present
	e.x.mu.Unlock()
	if left != IndexMaxRoots || !kept || !evicted {
		t.Fatalf("entries = %d kept(k0) = %v evicted(k1) = %v", left, kept, evicted)
	}
}

func TestListDirMarksIgnoredEntries(t *testing.T) {
	t.Parallel()
	e := newEditFixture(t)
	mk(t, e.root, ".gitignore", "*.log\nbuild/\n")
	mk(t, e.root, ignGoA, "")
	mk(t, e.root, "x.log", "")
	mk(t, e.root, "build/out.go", "")
	mk(t, e.root, "src/.gitignore", "gen.go\n")
	mk(t, e.root, "src/gen.go", "")
	mk(t, e.root, "src/real.go", "")
	list := func(path string) map[string]bool {
		t.Helper()
		entries, err := e.svc.ListDir(t.Context(), e.wsID, testMainRoot, path)
		if err != nil {
			t.Fatalf("ListDir(%q): %v", path, err)
		}
		out := map[string]bool{}
		for _, en := range entries {
			out[en.Name] = en.Ignored
		}
		return out
	}
	root := list("")
	for name, want := range map[string]bool{ignGoA: false, "x.log": true, "build": true, "src": false, ".git": true, ".gitignore": false} {
		if root[name] != want {
			t.Errorf("root entry %q ignored = %v, want %v", name, root[name], want)
		}
	}
	if got := list("src"); got["gen.go"] != true || got["real.go"] != false {
		t.Errorf("nested .gitignore not applied: %v", got)
	}
	if got := list("build"); got["out.go"] != true {
		t.Errorf("an entry of an ignored directory must be ignored: %v", got)
	}
}
