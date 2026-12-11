package workspace

import (
	"context"
	"path/filepath"
	"time"

	"github.com/fsnotify/fsnotify"
)

// Run keeps the lists fresh from the watcher until ctx ends or IndexIdleTTL
// passes without a Find, then closes the watcher and drops every list. It is
// started by the first Find, never twice at once.
func (x *FileIndex) Run(ctx context.Context) error {
	var events <-chan fsnotify.Event
	var errs <-chan error
	x.mu.Lock()
	if x.fsw != nil {
		events, errs = x.fsw.Events(), x.fsw.Errors()
	}
	x.mu.Unlock()
	idle := x.clk.NewTimer(IndexIdleTTL)
	defer idle.Stop()
	for {
		select {
		case <-ctx.Done():
			x.shutdown()
			return nil
		case ev, ok := <-events:
			if !ok {
				events = nil
				x.markAllStale()
				continue
			}
			x.onEvent(ev)
		case watchErr := <-errs:
			if watchErr == nil {
				errs = nil
			}
			x.markAllStale()
		case <-idle.C():
			if wait := x.idleLeft(); wait > 0 {
				idle.Reset(wait)
				continue
			}
			x.shutdown()
			return nil
		}
	}
}

// idleLeft is how long until the lists expire; zero or less means now.
func (x *FileIndex) idleLeft() (left time.Duration) {
	now := x.clk.Now()
	x.mu.Lock()
	defer x.mu.Unlock()
	return IndexIdleTTL - now.Sub(x.lastUse)
}

// onEvent marks the lists that watch the event's directory stale. Writes to a
// file do not change a list; a new, removed or renamed entry does, and so does
// any change to a .gitignore.
func (x *FileIndex) onEvent(ev fsnotify.Event) {
	if !ev.Has(fsnotify.Create|fsnotify.Remove|fsnotify.Rename) && filepath.Base(ev.Name) != ignoreFileName {
		return
	}
	dir := filepath.Dir(ev.Name)
	x.mu.Lock()
	defer x.mu.Unlock()
	for key := range x.dirOwners[dir] {
		if e := x.entries[key]; e != nil {
			e.stale = true
		}
	}
}

// markAllStale is the answer to a lost event or a watcher error.
func (x *FileIndex) markAllStale() {
	x.mu.Lock()
	defer x.mu.Unlock()
	for _, e := range x.entries {
		e.stale = true
	}
}

// shutdown closes the watcher and forgets every list; the next Find starts a
// new run.
func (x *FileIndex) shutdown() {
	x.mu.Lock()
	fsw := x.fsw
	x.fsw, x.running = nil, false
	x.entries, x.dirOwners = map[string]*indexEntry{}, map[string]map[string]struct{}{}
	x.mu.Unlock()
	if fsw != nil {
		closeWatcher(fsw)
	}
}
