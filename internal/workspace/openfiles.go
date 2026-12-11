package workspace

import (
	"context"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"
)

// The open-file watcher behind the workspace_files topic (file editor §5.2,
// FE-05). Each editor window declares the files it has open; the host watches
// the union, at most OpenFilesMax, and reports every change as a FileChange
// that carries the new stamp and never content. The watcher polls the stat of
// those few files on an injected-clock timer instead of walking directories,
// so the work is bounded by the set, not by the workspace, and one 100 ms tick
// is also the coalescing window: any number of changes to a file inside it
// become one event.

const (
	// OpenFilesMax bounds the union of every window's open files.
	OpenFilesMax = 256
	// FileWatchInterval is the polling and coalescing period.
	FileWatchInterval = 100 * time.Millisecond
)

// ErrTooManyOpenFiles refuses a set that would take the union past OpenFilesMax.
const ErrTooManyOpenFiles Code = "workspace.too_many_open_files"

// OpenFileRef names one open file by the workspace root it lives in.
type OpenFileRef struct {
	WorkspaceID, RootName, Path string
}

// FileChange is one change of a watched file. Deleted is set when the file is
// gone; otherwise Stamp is its new stamp (Version empty above the read limit).
type FileChange struct {
	Ref     OpenFileRef
	Stamp   FileStamp
	Deleted bool
}

// fileState is what one poll learns of a path; the zero value is "absent".
type fileState struct {
	exists  bool
	size    int64
	mtimeNS int64
}

type watchedFile struct {
	path  string
	state fileState
	// force reports the next tick even if the state did not move: a save by
	// this host (§5.2: the host emits for its own writes).
	force bool
}

type windowKey struct{ owner, window string }

// OpenFiles holds every window's open-file set and polls the union.
type OpenFiles struct {
	svc  *Service
	emit func(*FileChange)
	wake chan struct{}

	mu      sync.Mutex
	sets    map[windowKey][]OpenFileRef
	watched map[OpenFileRef]*watchedFile
}

// NewOpenFiles returns a watcher that reports changes to emit, which must not
// block. Time comes from the service's clock; Run drives it.
func NewOpenFiles(svc *Service, emit func(*FileChange)) *OpenFiles {
	return &OpenFiles{
		svc: svc, emit: emit, wake: make(chan struct{}, 1),
		sets: map[windowKey][]OpenFileRef{}, watched: map[OpenFileRef]*watchedFile{},
	}
}

// normalize cleans a ref's path into the form events carry.
func (r OpenFileRef) normalize() OpenFileRef {
	r.Path = filepath.ToSlash(filepath.Clean(r.Path))
	return r
}

// Set replaces one window's set and returns how many of its files are
// watched; a file that no root of its workspace holds is skipped. owner
// identifies the connection so a disconnect can drop the set (Drop).
func (o *OpenFiles) Set(ctx context.Context, owner, window string, refs []OpenFileRef) (int, error) {
	fresh := make(map[OpenFileRef]*watchedFile, len(refs))
	ordered := make([]OpenFileRef, 0, len(refs))
	for _, ref := range refs {
		ref = ref.normalize()
		if _, dup := fresh[ref]; dup {
			continue
		}
		path, err := o.svc.watchPath(ctx, ref)
		if err != nil {
			if CodeOf(err) == ErrPathOutsideRoot {
				continue
			}
			return 0, err
		}
		fresh[ref] = &watchedFile{path: path, state: statState(path)}
		ordered = append(ordered, ref)
	}
	o.mu.Lock()
	key := windowKey{owner, window}
	next := o.unionWith(key, ordered)
	if len(next) > OpenFilesMax {
		o.mu.Unlock()
		return 0, NewError(ErrTooManyOpenFiles, "more than 256 files are open")
	}
	o.sets[key] = ordered
	if len(ordered) == 0 {
		delete(o.sets, key)
	}
	o.adopt(next, fresh)
	o.mu.Unlock()
	o.nudge()
	return len(ordered), nil
}

// Drop forgets every set the connection owns.
func (o *OpenFiles) Drop(owner string) {
	o.mu.Lock()
	for key := range o.sets {
		if key.owner == owner {
			delete(o.sets, key)
		}
	}
	o.adopt(o.unionWith(windowKey{}, nil), nil)
	o.mu.Unlock()
}

// Notify makes the next tick report a file this host just wrote, if any window
// watches it. Called after a successful save.
func (o *OpenFiles) Notify(ref OpenFileRef) {
	o.mu.Lock()
	if w := o.watched[ref.normalize()]; w != nil {
		w.force = true
	}
	o.mu.Unlock()
	o.nudge()
}

// unionWith is the union of every set with key's replaced by replacement.
// Called with the mutex held.
func (o *OpenFiles) unionWith(key windowKey, replacement []OpenFileRef) map[OpenFileRef]struct{} {
	union := make(map[OpenFileRef]struct{})
	for k, set := range o.sets {
		if k == key {
			continue
		}
		for _, ref := range set {
			union[ref] = struct{}{}
		}
	}
	for _, ref := range replacement {
		union[ref] = struct{}{}
	}
	return union
}

// adopt makes the watched map exactly union, keeping the state of files that
// stay and taking fresh baselines for new ones. Called with the mutex held.
func (o *OpenFiles) adopt(union map[OpenFileRef]struct{}, fresh map[OpenFileRef]*watchedFile) {
	for ref := range o.watched {
		if _, keep := union[ref]; !keep {
			delete(o.watched, ref)
		}
	}
	for ref := range union {
		if _, have := o.watched[ref]; !have {
			if w := fresh[ref]; w != nil {
				o.watched[ref] = w
			}
		}
	}
}

func (o *OpenFiles) nudge() {
	select {
	case o.wake <- struct{}{}:
	default:
	}
}

// Run polls until ctx ends. With nothing watched it sleeps on the wake signal
// instead of ticking.
func (o *OpenFiles) Run(ctx context.Context) error {
	for {
		if o.empty() {
			select {
			case <-o.wake:
				continue
			case <-ctx.Done():
				return nil
			}
		}
		timer := o.svc.clock.NewTimer(FileWatchInterval)
		select {
		case <-timer.C():
			o.tick()
		case <-ctx.Done():
			timer.Stop()
			return nil
		}
	}
}

func (o *OpenFiles) empty() bool {
	o.mu.Lock()
	defer o.mu.Unlock()
	return len(o.watched) == 0
}

type polled struct {
	ref  OpenFileRef
	file *watchedFile
	prev fileState
	// force is the flag taken from the entry at snapshot time.
	force bool
}

// tick polls every watched file once and reports those that changed.
func (o *OpenFiles) tick() {
	o.mu.Lock()
	batch := make([]polled, 0, len(o.watched))
	for ref, w := range o.watched {
		batch = append(batch, polled{ref: ref, file: w, prev: w.state, force: w.force})
		w.force = false
	}
	o.mu.Unlock()
	slices.SortFunc(batch, func(a, b polled) int { return strings.Compare(a.ref.Path, b.ref.Path) })
	var changes []*FileChange
	for _, p := range batch {
		cur := statState(p.file.path)
		if cur == p.prev && !p.force {
			continue
		}
		change := FileChange{Ref: p.ref, Deleted: !cur.exists}
		if cur.exists {
			change.Stamp = FileStamp{Version: versionOf(p.file.path, cur), Size: cur.size, MtimeNS: cur.mtimeNS}
		}
		o.mu.Lock()
		if o.watched[p.ref] == p.file {
			p.file.state = cur
			changes = append(changes, &change)
		}
		o.mu.Unlock()
	}
	for _, c := range changes {
		o.emit(c)
	}
}

// statState reads the cheap part of a file's stamp.
func statState(path string) fileState {
	info, err := os.Stat(path)
	if err != nil || info.IsDir() {
		return fileState{}
	}
	return fileState{exists: true, size: info.Size(), mtimeNS: info.ModTime().UnixNano()}
}

// versionOf hashes a watched file, or answers "" when it is above the read
// limit, unreadable or not a regular file: the client then reads it again.
func versionOf(path string, st fileState) string {
	if st.size > FileReadMaxBytes {
		return ""
	}
	f, _, err := openRegular(path)
	if err != nil {
		return ""
	}
	defer closeReadOnly(f)
	raw, err := io.ReadAll(io.LimitReader(f, FileReadMaxBytes+1))
	if err != nil || len(raw) > FileReadMaxBytes {
		return ""
	}
	return contentVersion(raw)
}

// watchPath resolves a ref to the absolute path to poll, confined to its root.
// A file that does not exist yet (or any more) is watched at its would-be
// path, so a deletion and a re-creation both show.
func (s *Service) watchPath(ctx context.Context, ref OpenFileRef) (string, error) {
	if ref.WorkspaceID == "" || ref.Path == "" {
		return "", NewError(ErrPathOutsideRoot, "the path is empty")
	}
	target, err := s.resolveFile(ctx, ref.WorkspaceID, ref.RootName, ref.Path)
	if err == nil {
		return target.Path, nil
	}
	if CodeOf(err) != ErrFileNotFound {
		return "", err
	}
	root, rootErr := s.confinedRoot(ctx, ref.WorkspaceID, ref.RootName)
	if rootErr != nil {
		return "", rootErr
	}
	clean := filepath.Clean(ref.Path)
	if filepath.IsAbs(clean) || clean == ".." || strings.HasPrefix(clean, ".."+string(filepath.Separator)) {
		return "", NewError(ErrPathOutsideRoot, "the path escapes the workspace root")
	}
	full := filepath.Join(root, clean)
	if dir, evalErr := filepath.EvalSymlinks(filepath.Dir(full)); evalErr == nil {
		full = filepath.Join(dir, filepath.Base(full))
	}
	if !withinDir(root, full) {
		return "", NewError(ErrPathOutsideRoot, "the path resolves outside the workspace root")
	}
	return full, nil
}
