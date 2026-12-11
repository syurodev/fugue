package workspace

import (
	"context"
	"log/slog"
	"path/filepath"
	"time"

	"github.com/fsnotify/fsnotify"

	"github.com/syurodev/fugue/internal/platform/clock"
)

// loop is the state Run keeps between wake-ups.
type loop struct {
	debounce  clock.Timer
	debounceC <-chan time.Time
	safety    clock.Timer
	safetyC   <-chan time.Time
	events    <-chan fsnotify.Event
	errs      <-chan error
}

// Run watches until ctx ends or nothing is open any more, then closes the file
// system watcher and stops its timers. It is started by Set, never twice at once.
func (o *OpenFiles) Run(ctx context.Context) error {
	l := &loop{}
	o.dirMu.Lock()
	if o.fsw != nil {
		l.events, l.errs = o.fsw.Events(), o.fsw.Errors()
	}
	o.dirMu.Unlock()
	defer l.stop()
	for {
		select {
		case <-ctx.Done():
			o.exit(true)
			return nil
		case <-o.wake:
			o.arm(l)
		case ev, ok := <-l.events:
			o.onEvent(l, ev, ok)
		case watchErr := <-l.errs:
			o.onWatchError(l, watchErr)
		case <-l.debounceC:
			l.debounceC = nil
			o.poll(true)
		case <-l.safetyC:
			l.safetyC = nil
			o.syncDirs()
			o.poll(false)
			o.arm(l)
		}
		if l.debounceC == nil && o.exit(false) {
			return nil
		}
	}
}

func (o *OpenFiles) onEvent(l *loop, ev fsnotify.Event, ok bool) {
	if !ok {
		l.events, l.errs = nil, nil
		return
	}
	if o.markDirty(filepath.Clean(ev.Name)) {
		o.arm(l)
	}
}

func (o *OpenFiles) onWatchError(l *loop, err error) {
	if err == nil {
		l.errs = nil
		return
	}
	// Events may have been lost: let the poll look at everything now.
	o.poll(false)
}

// exit ends the run: with force always, otherwise only when no file is open.
// The decision and the detaching of the watcher happen under the same lock Set
// takes to add a file, so a Set either lands before it (the run goes on) or
// after it (Set starts a new run with a new watcher).
func (o *OpenFiles) exit(force bool) bool {
	o.mu.Lock()
	if !force && len(o.watched) > 0 {
		o.mu.Unlock()
		return false
	}
	o.running = false
	o.dirMu.Lock()
	fsw := o.fsw
	o.fsw, o.dirs = nil, map[string]bool{}
	o.dirMu.Unlock()
	o.mu.Unlock()
	if fsw != nil {
		closeWatcher(fsw)
	}
	return true
}

func closeWatcher(w DirWatcher) {
	if err := w.Close(); err != nil {
		return
	}
}

func (l *loop) stop() {
	if l.debounce != nil {
		l.debounce.Stop()
	}
	if l.safety != nil {
		l.safety.Stop()
	}
}

// arm starts the timers the current state calls for: the coalescing timer when
// some file is dirty, the safety poll while any file is open.
func (o *OpenFiles) arm(l *loop) {
	empty, dirty := o.state()
	if dirty && l.debounceC == nil {
		l.debounce = o.clk.NewTimer(FileWatchInterval)
		l.debounceC = l.debounce.C()
	}
	if !empty && l.safetyC == nil {
		l.safety = o.clk.NewTimer(SafetyPollInterval)
		l.safetyC = l.safety.C()
	}
}

func (o *OpenFiles) state() (empty, dirty bool) {
	o.mu.Lock()
	defer o.mu.Unlock()
	for _, w := range o.watched {
		if w.dirty {
			return false, true
		}
	}
	return len(o.watched) == 0, false
}

// markDirty flags the open files at path and reports whether there were any.
func (o *OpenFiles) markDirty(path string) bool {
	o.mu.Lock()
	defer o.mu.Unlock()
	hit := false
	for _, w := range o.watched {
		if w.path == path {
			w.dirty, hit = true, true
		}
	}
	return hit
}

// syncDirs makes the watched directories exactly the parents of the open files,
// one watch per directory however many files it holds.
func (o *OpenFiles) syncDirs() {
	want := map[string]bool{}
	o.mu.Lock()
	for _, w := range o.watched {
		want[filepath.Dir(w.path)] = true
	}
	o.mu.Unlock()
	o.dirMu.Lock()
	defer o.dirMu.Unlock()
	if o.fsw == nil {
		return
	}
	for dir := range o.dirs {
		if !want[dir] {
			if err := o.fsw.Remove(dir); err != nil {
				slog.Debug("remove a directory watch failed")
			}
			delete(o.dirs, dir)
		}
	}
	for dir := range want {
		if o.dirs[dir] {
			continue
		}
		// A directory that is not there yet stays unwatched; the safety poll
		// retries it and still sees the file appear.
		if err := o.fsw.Add(dir); err == nil {
			o.dirs[dir] = true
		}
	}
}
