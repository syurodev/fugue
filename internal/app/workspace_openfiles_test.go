package app

import (
	"context"
	"os"
	"path/filepath"
	"strconv"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/workspace"
)

// watchHarness runs one workspace.OpenFiles on the host fixture's fake clock
// and collects its changes on a channel.
type watchHarness struct {
	t      *testing.T
	f      *editHostFixture
	ow     *workspace.OpenFiles
	events chan *workspace.FileChange
}

func newWatchHarness(t *testing.T) *watchHarness {
	t.Helper()
	f := newEditHostFixture(t)
	h := &watchHarness{t: t, f: f, events: make(chan *workspace.FileChange, 64)}
	h.ow = workspace.NewOpenFiles(f.rt.workspaces.domain, func(c *workspace.FileChange) { h.events <- c })
	ctx, cancel := context.WithCancel(t.Context())
	task := supervise.Go(ctx, "test.open-files", h.ow.Run)
	t.Cleanup(func() {
		cancel()
		testutil.Await(t, task.Done())
	})
	return h
}

func (h *watchHarness) ref(path string) workspace.OpenFileRef {
	return workspace.OpenFileRef{WorkspaceID: h.f.ws.ID, RootName: teamTestRootName, Path: path}
}

func (h *watchHarness) set(window string, paths ...string) {
	h.t.Helper()
	refs := make([]workspace.OpenFileRef, 0, len(paths))
	for _, p := range paths {
		refs = append(refs, h.ref(p))
	}
	if _, err := h.ow.Set(h.t.Context(), "conn-1", window, refs); err != nil {
		h.t.Fatalf("set open files: %v", err)
	}
}

func (h *watchHarness) tick() {
	h.t.Helper()
	h.f.tick(h.t)
}

func (h *watchHarness) next() *workspace.FileChange { return testutil.Await(h.t, h.events) }

// TestOpenFilesReportsChangesOfWatchedFilesOnly is FE-E03: an external edit of
// an open file is reported with its new version, a file in no window's set is
// never reported, and deletion and re-creation both show.
func TestOpenFilesReportsChangesOfWatchedFilesOnly(t *testing.T) {
	t.Parallel()
	h := newWatchHarness(t)
	f := h.f
	f.put(t, "a.txt", "a0")
	f.put(t, "b.txt", "b0")
	f.put(t, "c.txt", "c0")
	h.set("w1", "a.txt", "./b.txt")

	f.put(t, "a.txt", "a1 "+editSecret)
	f.put(t, "c.txt", "c1")
	h.tick()
	got := h.next()
	if got.Ref != h.ref("a.txt") || got.Deleted || got.Stamp.Version != hexSHA("a1 "+editSecret) {
		t.Fatalf("first change = %+v, want a.txt at its new version", got)
	}

	if err := os.Remove(filepath.Join(f.root, "b.txt")); err != nil {
		t.Fatal(err)
	}
	h.tick()
	// c.txt changed before the first tick and is in no set: the next event is
	// b.txt's deletion, so nothing for c.txt was queued in between.
	if got = h.next(); got.Ref != h.ref("b.txt") || !got.Deleted {
		t.Fatalf("second change = %+v, want b.txt deleted", got)
	}

	f.put(t, "b.txt", "b2")
	h.tick()
	if got = h.next(); got.Ref != h.ref("b.txt") || got.Deleted || got.Stamp.Version != hexSHA("b2") {
		t.Fatalf("re-creation = %+v", got)
	}
}

// TestOpenFilesCoalescesAndReportsOwnWrites is FE-E12's host half: edits inside
// one interval make one event, a save by the host is reported with the version
// the save returned, and a touch changes the stamp but not the version.
func TestOpenFilesCoalescesAndReportsOwnWrites(t *testing.T) {
	t.Parallel()
	h := newWatchHarness(t)
	f := h.f
	f.put(t, "a.txt", "v0")
	h.set("w1", "a.txt")

	for _, body := range []string{"v1", "v2", "v3"} {
		f.put(t, "a.txt", body)
	}
	h.tick()
	if got := h.next(); got.Stamp.Version != hexSHA("v3") {
		t.Fatalf("coalesced change = %+v, want the last version", got)
	}

	domain := f.rt.workspaces.domain
	stamp, err := domain.WriteFile(t.Context(), f.ws.ID, teamTestRootName, "a.txt", hexSHA("v3"), "saved")
	if err != nil {
		t.Fatal(err)
	}
	h.ow.Notify(h.ref("a.txt"))
	h.tick()
	if got := h.next(); got.Stamp.Version != stamp.Version || got.Stamp.Size != stamp.Size {
		t.Fatalf("own write event = %+v, want the version of the save %+v", got, stamp)
	}

	later := time.Unix(2_000_000_000, 0)
	if err := os.Chtimes(filepath.Join(f.root, "a.txt"), later, later); err != nil {
		t.Fatal(err)
	}
	h.tick()
	if got := h.next(); got.Stamp.Version != stamp.Version || got.Stamp.MtimeNS != later.UnixNano() {
		t.Fatalf("touch event = %+v, want the same version at the new mtime", got)
	}
}

// TestOpenFilesWatchesTheUnionAndDropsAClosedConnection pins §5.2: sets replace
// per window, the union is watched, a dropped connection's files fall out, and
// a path outside the roots or past 256 files is refused.
func TestOpenFilesWatchesTheUnionAndDropsAClosedConnection(t *testing.T) {
	t.Parallel()
	h := newWatchHarness(t)
	f := h.f
	f.put(t, "a.txt", "a0")
	f.put(t, "b.txt", "b0")
	h.set("w1", "a.txt")
	h.set("w2", "a.txt", "b.txt")
	h.set("w1", "b.txt") // a.txt stays watched through w2
	f.put(t, "a.txt", "a1")
	h.tick()
	if got := h.next(); got.Ref != h.ref("a.txt") {
		t.Fatalf("union change = %+v, want a.txt", got)
	}

	n, err := h.ow.Set(t.Context(), "conn-1", "w3", []workspace.OpenFileRef{h.ref(editEscape), h.ref("a.txt")})
	if err != nil || n != 1 {
		t.Fatalf("set with an outside path = (%d, %v), want 1 watched", n, err)
	}
	many := make([]workspace.OpenFileRef, 0, workspace.OpenFilesMax+1)
	for i := range workspace.OpenFilesMax + 1 {
		many = append(many, h.ref("f"+strconv.Itoa(i)+".txt"))
	}
	if _, err := h.ow.Set(t.Context(), "conn-2", "w9", many); workspace.CodeOf(err) != workspace.ErrTooManyOpenFiles {
		t.Fatalf("257 files error = %v, want %s", err, workspace.ErrTooManyOpenFiles)
	}

	// conn-2 watches z.txt; events come out in path order, so z.txt arriving
	// first proves a.txt and b.txt were not queued before it.
	f.put(t, "z.txt", "z0")
	if _, err := h.ow.Set(t.Context(), "conn-2", "w5", []workspace.OpenFileRef{h.ref("z.txt")}); err != nil {
		t.Fatal(err)
	}
	h.ow.Drop("conn-1")
	f.put(t, "a.txt", "a2")
	f.put(t, "b.txt", "b1")
	f.put(t, "z.txt", "z1")
	h.tick()
	if got := h.next(); got.Ref != h.ref("z.txt") {
		t.Fatalf("after the drop the first change is %+v, want only z.txt", got)
	}
}

// TestWriteFileUnderOneLockLetsOneConcurrentSaveWin is FE-E02's lock case: two
// saves from the same base cannot both pass the check.
func TestWriteFileUnderOneLockLetsOneConcurrentSaveWin(t *testing.T) {
	t.Parallel()
	f := newEditHostFixture(t)
	domain := f.rt.workspaces.domain
	const writers = 8
	var mu sync.Mutex
	codes := make([]workspace.Code, 0, writers)
	tasks := make([]*supervise.Task, 0, writers)
	for i := range writers {
		tasks = append(tasks, supervise.Go(t.Context(), "test.save", func(ctx context.Context) error {
			_, err := domain.WriteFile(ctx, f.ws.ID, teamTestRootName, editNotes, hexSHA("hello\n"), "writer "+strconv.Itoa(i))
			mu.Lock()
			codes = append(codes, workspace.CodeOf(err))
			mu.Unlock()
			return nil
		}))
	}
	for _, task := range tasks {
		testutil.Await(t, task.Done())
	}
	counts := map[workspace.Code]int{}
	for _, c := range codes {
		counts[c]++
	}
	won, lost := counts[""], counts[workspace.ErrFileChanged]
	if won != 1 || lost != writers-1 {
		t.Fatalf("saves: %d won, %d file_changed, want 1 and %d (codes %v)", won, lost, writers-1, codes)
	}
}
