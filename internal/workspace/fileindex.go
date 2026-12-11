package workspace

import (
	"context"
	"log/slog"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
)

// The Quick open index (file editor §5.1, FUG-267). The host keeps the file list
// of each root it was asked about in memory and answers FindWorkspaceFiles from
// it; no file content is read. Nothing runs on an idle host: the first Find
// builds the list, creates one directory watcher and starts one supervised
// loop, and the loop ends, dropping the lists and closing the watcher, after
// IndexIdleTTL without a Find.
//
// Bounds. A root keeps at most IndexMaxFilesPerRoot files; above it the walk
// stops (directories in name order, depth first) and the answer says Truncated,
// so files after the cap are not found. At most IndexMaxRoots lists are kept,
// the least recently used goes first. At most IndexMaxWatchedDirs directories
// are watched in all; a list that does not fit is rebuilt after IndexPollTTL
// instead of on an event. Only regular files are listed: a symlink is neither
// followed nor listed, so no result can leave its root.
//
// Refresh. A create, remove or rename in a watched directory, a change to a
// .gitignore, or a watcher error marks the lists affected stale; the next Find
// rebuilds them. A change of the workspace's files.exclude is a different list
// key, so it is rebuilt too.

const (
	// IndexMaxFilesPerRoot caps the files kept for one root.
	IndexMaxFilesPerRoot = 50_000
	// IndexMaxRoots caps how many root lists stay in memory.
	IndexMaxRoots = 8
	// IndexMaxWatchedDirs caps the directories watched in all.
	IndexMaxWatchedDirs = 4096
	// IndexIdleTTL is how long without a Find before the lists and the watcher go.
	IndexIdleTTL = 10 * time.Minute
	// IndexPollTTL is how long a list without full watch coverage is reused.
	IndexPollTTL = 30 * time.Second
	// FindDefaultLimit is the result count when the request names none.
	FindDefaultLimit = 50
	// FindMaxLimit is the most results one Find returns.
	FindMaxLimit = 200
	// FindQueryMaxBytes bounds the query.
	FindQueryMaxBytes = 256
	indexMaxDepth     = 64
)

// FileMatch is one ranked result: a file of one root of the workspace.
type FileMatch struct {
	RootName string
	// Path is root-relative and slash-separated.
	Path string
}

// FindResult is the ranked matches and whether any root's list hit the cap.
type FindResult struct {
	Matches   []FileMatch
	Truncated bool
}

type indexEntry struct {
	files     []string
	truncated bool
	built     time.Time
	used      time.Time
	// stale and the watch bookkeeping are guarded by FileIndex.mu.
	stale      bool
	watchedAll bool
}

// FileIndex answers FindWorkspaceFiles from per-root file lists.
type FileIndex struct {
	svc        *Service
	clk        clock.Clock
	newWatcher func() (DirWatcher, error)
	start      func(run func(context.Context) error)
	maxFiles   int

	// findMu serializes Find so a list is built once and never read half built.
	findMu sync.Mutex

	mu        sync.Mutex
	entries   map[string]*indexEntry
	dirOwners map[string]map[string]struct{}
	fsw       DirWatcher
	noWatcher bool
	running   bool
	lastUse   time.Time
}

// FileIndexOption configures a FileIndex.
type FileIndexOption func(*FileIndex)

// WithIndexClock replaces the service's clock as the source of time.
func WithIndexClock(clk clock.Clock) FileIndexOption { return func(x *FileIndex) { x.clk = clk } }

// WithIndexWatcher replaces the fsnotify watcher (tests).
func WithIndexWatcher(factory func() (DirWatcher, error)) FileIndexOption {
	return func(x *FileIndex) { x.newWatcher = factory }
}

// WithIndexStarter sets how the loop (Run) is started: the first Find calls it
// and Run returns after IndexIdleTTL without a Find.
func WithIndexStarter(start func(run func(context.Context) error)) FileIndexOption {
	return func(x *FileIndex) { x.start = start }
}

// WithIndexMaxFiles lowers the per-root file cap (tests); the default is
// IndexMaxFilesPerRoot.
func WithIndexMaxFiles(n int) FileIndexOption { return func(x *FileIndex) { x.maxFiles = n } }

// NewFileIndex returns an index that has built and started nothing.
func NewFileIndex(svc *Service, opts ...FileIndexOption) *FileIndex {
	x := &FileIndex{
		svc: svc, clk: svc.clock, newWatcher: NewFSDirWatcher, maxFiles: IndexMaxFilesPerRoot,
		entries: map[string]*indexEntry{}, dirOwners: map[string]map[string]struct{}{},
	}
	for _, opt := range opts {
		opt(x)
	}
	return x
}

// Find ranks the files of every root of the workspace against query. An empty
// query lists the shallowest paths first. limit 0 means FindDefaultLimit and
// more than FindMaxLimit is cut to it; a longer query is cut to FindQueryMaxBytes
// (the app layer refuses one before it gets here).
func (x *FileIndex) Find(ctx context.Context, workspaceID, query string, limit int) (*FindResult, error) {
	limit = min(max(limit, 0), FindMaxLimit)
	if limit == 0 {
		limit = FindDefaultLimit
	}
	query = query[:min(len(query), FindQueryMaxBytes)]
	ws, err := x.svc.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return nil, err
	}
	exclude := x.svc.filesExclude(ctx, workspaceID)
	x.findMu.Lock()
	defer x.findMu.Unlock()
	x.touch()
	tokens, out := queryTokens(query), &FindResult{}
	var cands []candidate
	for ri, root := range ws.Roots {
		entry, listErr := x.listRoot(ctx, workspaceID, root, exclude)
		if listErr != nil {
			return nil, listErr
		}
		out.Truncated = out.Truncated || entry.truncated
		for _, p := range entry.files {
			if score, ok := scorePath(p, tokens); ok {
				cands = append(cands, candidate{root: ri, path: p, score: score})
			}
		}
	}
	slices.SortFunc(cands, compareCandidates)
	for _, c := range cands[:min(len(cands), limit)] {
		out.Matches = append(out.Matches, FileMatch{RootName: ws.Roots[c.root].Name, Path: c.path})
	}
	return out, nil
}

// listRoot is the file list of one root; a root that is missing or cannot be
// resolved has an empty one.
func (x *FileIndex) listRoot(ctx context.Context, workspaceID string, root Root, exclude []string) (*indexEntry, error) {
	rootAbs, ok := resolvedRoot(root)
	if !ok {
		return &indexEntry{}, nil
	}
	return x.list(ctx, workspaceID, root.Name, rootAbs, exclude)
}

func resolvedRoot(root Root) (string, bool) {
	if IsRootMissing(root) {
		return "", false
	}
	rootAbs, err := filepath.EvalSymlinks(root.Path)
	return rootAbs, err == nil
}

type candidate struct {
	root  int
	path  string
	score int
}

// compareCandidates orders by score, then shorter path, then root order, then
// path, so equal inputs always answer in the same order.
func compareCandidates(a, b candidate) int {
	switch {
	case a.score != b.score:
		return b.score - a.score
	case len(a.path) != len(b.path):
		return len(a.path) - len(b.path)
	case a.root != b.root:
		return a.root - b.root
	}
	return strings.Compare(a.path, b.path)
}

func (x *FileIndex) touch() {
	x.mu.Lock()
	x.lastUse = x.clk.Now()
	if x.fsw == nil && !x.noWatcher {
		fsw, err := x.newWatcher()
		if err != nil {
			x.noWatcher = true
			slog.Warn("file system watcher unavailable, rebuilding file lists on a timer", "err", err.Error())
		} else {
			x.fsw = fsw
		}
	}
	launch := !x.running
	x.running = true
	x.mu.Unlock()
	if launch && x.start != nil {
		x.start(x.Run)
	}
}

// list returns the root's current file list, building it when missing, stale or
// out of its poll window.
func (x *FileIndex) list(ctx context.Context, workspaceID, rootName, rootAbs string, exclude []string) (*indexEntry, error) {
	key := rootAbs + "\x00" + strings.Join(exclude, "\x00")
	now := x.clk.Now()
	x.mu.Lock()
	e := x.entries[key]
	fresh := e != nil && !e.stale && (e.watchedAll || now.Sub(e.built) < IndexPollTTL)
	if fresh {
		e.used = now
	}
	x.mu.Unlock()
	if fresh {
		return e, nil
	}
	e, err := x.build(ctx, key, rootAbs, exclude)
	if err != nil {
		return nil, err
	}
	slog.Debug("workspace file list built", "workspace_id", workspaceID, "root", rootName, "files", len(e.files), "truncated", e.truncated)
	return e, nil
}

func (x *FileIndex) build(ctx context.Context, key, rootAbs string, exclude []string) (*indexEntry, error) {
	now := x.clk.Now()
	e := &indexEntry{watchedAll: true, built: now, used: now}
	x.mu.Lock()
	x.dropEntryLocked(key)
	x.entries[key] = e
	x.evictLocked(key)
	x.mu.Unlock()
	w := &indexWalker{x: x, key: key, e: e}
	w.walk(ctx, rootAbs, "", newIgnoreStack(rootAbs, exclude), 0)
	if err := ctx.Err(); err != nil {
		x.mu.Lock()
		x.dropEntryLocked(key)
		x.mu.Unlock()
		return nil, WrapError(ErrFileNotFound, "the file search was cancelled", err)
	}
	return e, nil
}

type indexWalker struct {
	x   *FileIndex
	key string
	e   *indexEntry
}

// walk lists dirAbs (slash-separated rel below the root) depth first, skipping
// ignored entries and everything that is not a regular file or a directory.
func (w *indexWalker) walk(ctx context.Context, dirAbs, rel string, stack ignoreStack, depth int) {
	if ctx.Err() != nil || w.e.truncated || depth > indexMaxDepth {
		return
	}
	if !w.x.watchDir(w.key, dirAbs) {
		w.x.mu.Lock()
		w.e.watchedAll = false
		w.x.mu.Unlock()
	}
	entries, err := os.ReadDir(dirAbs)
	if err != nil {
		return
	}
	for _, d := range entries {
		if w.e.truncated {
			return
		}
		w.entry(ctx, d, dirAbs, rel, stack, depth)
	}
}

// entry handles one directory entry of walk.
func (w *indexWalker) entry(ctx context.Context, d os.DirEntry, dirAbs, rel string, stack ignoreStack, depth int) {
	childRel := d.Name()
	if rel != "" {
		childRel = rel + "/" + childRel
	}
	switch {
	case d.IsDir():
		if !stack.ignored(childRel, true) {
			childAbs := filepath.Join(dirAbs, d.Name())
			w.walk(ctx, childAbs, childRel, stack.with(loadIgnoreLayer(childAbs, childRel)), depth+1)
		}
	case d.Type().IsRegular() && !stack.ignored(childRel, false):
		if len(w.e.files) >= w.x.maxFiles {
			w.e.truncated = true
			return
		}
		w.e.files = append(w.e.files, childRel)
	}
}

// watchDir watches dir for the list key and reports whether it is watched.
func (x *FileIndex) watchDir(key, dir string) bool {
	x.mu.Lock()
	defer x.mu.Unlock()
	if x.fsw == nil {
		return false
	}
	owners, have := x.dirOwners[dir]
	if !have {
		if len(x.dirOwners) >= IndexMaxWatchedDirs || x.fsw.Add(dir) != nil {
			return false
		}
		owners = map[string]struct{}{}
		x.dirOwners[dir] = owners
	}
	owners[key] = struct{}{}
	return true
}

// dropEntryLocked forgets the list key and the watches only it needed.
func (x *FileIndex) dropEntryLocked(key string) {
	delete(x.entries, key)
	for dir, owners := range x.dirOwners {
		if _, mine := owners[key]; !mine {
			continue
		}
		delete(owners, key)
		if len(owners) > 0 {
			continue
		}
		delete(x.dirOwners, dir)
		if x.fsw != nil && x.fsw.Remove(dir) != nil {
			slog.Debug("remove a directory watch failed")
		}
	}
}

// evictLocked drops the least recently used lists above IndexMaxRoots, never keep.
func (x *FileIndex) evictLocked(keep string) {
	for len(x.entries) > IndexMaxRoots {
		oldest, oldestUsed := "", time.Time{}
		for k, e := range x.entries {
			if k != keep && (oldest == "" || e.used.Before(oldestUsed) || e.used.Equal(oldestUsed) && k < oldest) {
				oldest, oldestUsed = k, e.used
			}
		}
		x.dropEntryLocked(oldest)
	}
}
