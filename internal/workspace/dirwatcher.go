package workspace

import (
	"context"
	"fmt"

	"github.com/fsnotify/fsnotify"

	"github.com/syurodev/fugue/internal/platform/clock"
)

// DirWatcher is the part of fsnotify the open-file watcher uses.
type DirWatcher interface {
	Add(dir string) error
	Remove(dir string) error
	Events() <-chan fsnotify.Event
	Errors() <-chan error
	Close() error
}

type fsWatcher struct{ *fsnotify.Watcher }

func (w fsWatcher) Events() <-chan fsnotify.Event { return w.Watcher.Events }
func (w fsWatcher) Errors() <-chan error          { return w.Watcher.Errors }

// NewFSDirWatcher is the real file system watcher, the default of OpenFiles.
func NewFSDirWatcher() (DirWatcher, error) {
	w, err := fsnotify.NewWatcher()
	if err != nil {
		return nil, fmt.Errorf("start the file system watcher: %w", err)
	}
	return fsWatcher{w}, nil
}

// OpenFilesOption configures an OpenFiles.
type OpenFilesOption func(*OpenFiles)

// WithClock replaces the service's clock as the source of the timers.
func WithClock(clk clock.Clock) OpenFilesOption { return func(o *OpenFiles) { o.clk = clk } }

// WithDirWatcher replaces the fsnotify watcher (tests).
func WithDirWatcher(factory func() (DirWatcher, error)) OpenFilesOption {
	return func(o *OpenFiles) { o.newWatcher = factory }
}

// WithStarter sets how the loop is started: the first non-empty set calls it
// with Run, and Run returns when nothing is open.
func WithStarter(start func(run func(context.Context) error)) OpenFilesOption {
	return func(o *OpenFiles) { o.start = start }
}
