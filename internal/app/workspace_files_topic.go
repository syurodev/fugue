package app

import (
	"context"
	"encoding/json"
	"log/slog"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/workspace"
)

// TopicWorkspaceFiles is the ephemeral, app-only topic that reports changes to
// the files an editor window has open (file editor §5.2, FE-05).
const TopicWorkspaceFiles = "workspace_files"

// EventWorkspaceFileChanged is the one event type of TopicWorkspaceFiles.
const EventWorkspaceFileChanged = "file_changed"

// OpenFileRef names one file an editor window has open.
type OpenFileRef struct {
	WorkspaceID, RootName, Path string
}

// workspaceFileEvent is the file_changed payload: identity and stamp, never
// content. Version is empty for a deletion and for a file above the read limit.
type workspaceFileEvent struct {
	WorkspaceID string `json:"workspace_id"`
	RootName    string `json:"root_name"`
	Path        string `json:"path"`
	Version     string `json:"version,omitempty"`
	Size        int64  `json:"size,omitempty"`
	MtimeNS     int64  `json:"mtime_ns,omitempty"`
	Deleted     bool   `json:"deleted,omitempty"`
}

// workspaceFiles is the editor half of the workspace service: the open-file
// watcher, its topic and the save dedupe.
type workspaceFiles struct {
	hub       *EventHub
	openFiles *workspace.OpenFiles
	index     *workspace.FileIndex
	writes    *writeDedup
	goTask    func(name string, fn func(context.Context) error) *supervise.Task
}

func newWorkspaceFiles(domain *workspace.Service, hub *EventHub) (*workspaceFiles, error) {
	f := &workspaceFiles{hub: hub, writes: newWriteDedup()}
	f.openFiles = workspace.NewOpenFiles(domain, f.publish, workspace.WithStarter(f.startRun))
	f.index = workspace.NewFileIndex(domain, workspace.WithIndexStarter(f.startIndexRun))
	snapshot := func(context.Context) ([]byte, error) { return []byte("{}"), nil }
	if err := hub.RegisterEphemeral(TopicWorkspaceFiles, snapshot, defaultEphemeralBufferCap); err != nil {
		return nil, err
	}
	hub.mu.Lock()
	hub.topics[TopicWorkspaceFiles].appOnly = true
	hub.mu.Unlock()
	return f, nil
}

// publish sends one change. The event is never latest-for-key: a dropped
// change would hide an edit, so pressure ends the stream with a resync instead.
func (f *workspaceFiles) publish(c *workspace.FileChange) {
	payload, err := json.Marshal(workspaceFileEvent{
		WorkspaceID: c.Ref.WorkspaceID, RootName: c.Ref.RootName, Path: c.Ref.Path,
		Version: c.Stamp.Version, Size: c.Stamp.Size, MtimeNS: c.Stamp.MtimeNS, Deleted: c.Deleted,
	})
	if err != nil {
		return
	}
	ev := Event{Type: EventWorkspaceFileChanged, Key: c.Ref.WorkspaceID, Payload: payload}
	if _, err := f.hub.Publish(TopicWorkspaceFiles, ev); err != nil {
		slog.Warn("workspace file event publish failed", "workspace_id", c.Ref.WorkspaceID, "err", err.Error())
	}
}

// startRun runs the watcher loop as a supervised task. The loop starts when the
// first file is opened and ends when the last is closed, so an idle host has no
// watcher task; it also stops with the host context.
func (f *workspaceFiles) startRun(run func(context.Context) error) {
	if f.goTask != nil {
		f.goTask("workspace.open-files", run)
	}
}

// startIndexRun runs the Quick open index loop as a supervised task. It starts
// with the first FindWorkspaceFiles and ends after ten idle minutes, so an idle
// host has no index task.
func (f *workspaceFiles) startIndexRun(run func(context.Context) error) {
	if f.goTask != nil {
		f.goTask("workspace.file-index", run)
	}
}

// StartFileWatch gives the open-file watcher the host's supervisor. It starts
// nothing by itself.
func (s *WorkspaceService) StartFileWatch(goTask func(name string, fn func(context.Context) error) *supervise.Task) {
	s.files.goTask = goTask
}

// SetOpenFiles serves the SetOpenFiles Host API RPC: it replaces the set of
// files one window has open and returns how many are watched. connID ties the
// set to its connection so a disconnect drops it.
func (s *WorkspaceService) SetOpenFiles(ctx context.Context, principal, connID, windowID string, files []OpenFileRef) (int, error) {
	if !IsAppPrincipal(principal) {
		return 0, errcode.New(errcode.PermissionDenied, "only the app client may watch workspace files")
	}
	if windowID == "" || connID == "" {
		return 0, errcode.New(errcode.InvalidArgument, "window_id is required")
	}
	if len(files) > workspace.OpenFilesMax {
		return 0, errcode.New(errcode.InvalidArgument, "too many files are open (at most 256)")
	}
	refs := make([]workspace.OpenFileRef, 0, len(files))
	for _, f := range files {
		refs = append(refs, workspace.OpenFileRef{WorkspaceID: f.WorkspaceID, RootName: f.RootName, Path: f.Path})
	}
	n, err := s.files.openFiles.Set(ctx, connID, windowID, refs)
	return n, publicWorkspaceError(err)
}

// dropOpenFiles forgets the sets of a closed connection.
func (s *WorkspaceService) dropOpenFiles(connID string) { s.files.openFiles.Drop(connID) }
