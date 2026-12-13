package hostapi

import (
	"context"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
)

// WriteWorkspaceFile saves the editor's buffer conditionally (file editor
// §5.1). The content is passed on and never logged.
func (h *workspaceHandler) WriteWorkspaceFile(ctx context.Context, req *connect.Request[workspacev1.WriteWorkspaceFileRequest]) (*connect.Response[workspacev1.WriteWorkspaceFileResponse], error) {
	svc, principal, err := h.fileAuth(ctx)
	if err != nil {
		return nil, err
	}
	if req.Msg == nil {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "request is required"))
	}
	m := req.Msg
	stamp, err := svc.WriteWorkspaceFile(ctx, &app.WriteWorkspaceFileCommand{
		Principal: principal, CommandID: m.CommandId, WorkspaceID: m.WorkspaceId, RootName: m.RootName,
		Path: m.Path, BaseVersion: m.BaseVersion, Content: m.Content,
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workspacev1.WriteWorkspaceFileResponse{Version: stamp.Version, Size: stamp.Size, MtimeNs: stamp.MtimeNS}), nil
}

// CreateWorkspaceFile creates a new file, and the folders above it, in a
// writable root (FUG-293). It never replaces a file. The content is passed on
// and never logged.
func (h *workspaceHandler) CreateWorkspaceFile(ctx context.Context, req *connect.Request[workspacev1.CreateWorkspaceFileRequest]) (*connect.Response[workspacev1.CreateWorkspaceFileResponse], error) {
	svc, principal, err := h.fileAuth(ctx)
	if err != nil {
		return nil, err
	}
	if req.Msg == nil {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "request is required"))
	}
	m := req.Msg
	stamp, err := svc.CreateWorkspaceFile(ctx, &app.CreateWorkspaceFileCommand{
		Principal: principal, WorkspaceID: m.WorkspaceId, RootName: m.RootName, Path: m.Path, Content: m.Content,
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workspacev1.CreateWorkspaceFileResponse{Version: stamp.Version, Size: stamp.Size, MtimeNs: stamp.MtimeNS}), nil
}

// SetOpenFiles replaces one window's open-file set (file editor §5.2). The set
// belongs to the calling connection and goes away with it.
func (h *workspaceHandler) SetOpenFiles(ctx context.Context, req *connect.Request[workspacev1.SetOpenFilesRequest]) (*connect.Response[workspacev1.SetOpenFilesResponse], error) {
	svc, principal, err := h.fileAuth(ctx)
	if err != nil {
		return nil, err
	}
	if req.Msg == nil {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "request is required"))
	}
	st, err := connectionState(ctx)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	files := make([]app.OpenFileRef, 0, len(req.Msg.Files))
	for _, f := range req.Msg.Files {
		files = append(files, app.OpenFileRef{WorkspaceID: f.WorkspaceId, RootName: f.RootName, Path: f.Path})
	}
	watched, err := svc.SetOpenFiles(ctx, principal, st.id, req.Msg.WindowId, files)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workspacev1.SetOpenFilesResponse{Watched: int32(watched)}), nil // #nosec G115 -- watched is at most workspace.OpenFilesMax (256).
}

// FindWorkspaceFiles ranks the files of a workspace's roots for Quick open
// (file editor §5.1).
func (h *workspaceHandler) FindWorkspaceFiles(ctx context.Context, req *connect.Request[workspacev1.FindWorkspaceFilesRequest]) (*connect.Response[workspacev1.FindWorkspaceFilesResponse], error) {
	svc, principal, err := h.fileAuth(ctx)
	if err != nil {
		return nil, err
	}
	if req.Msg == nil {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "request is required"))
	}
	found, err := svc.FindWorkspaceFiles(ctx, principal, req.Msg.WorkspaceId, req.Msg.Query, int(req.Msg.Limit))
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &workspacev1.FindWorkspaceFilesResponse{Files: make([]*workspacev1.FoundFile, 0, len(found.Files)), Truncated: found.Truncated}
	for _, f := range found.Files {
		out.Files = append(out.Files, &workspacev1.FoundFile{RootName: f.RootName, Path: f.Path})
	}
	return connect.NewResponse(out), nil
}

// ReadTurnBaseline answers the File | Diff baseline of one file: what it held
// when the agent turn that last changed it started (file editor §4.4). The
// content is passed on and never logged.
func (h *workspaceHandler) ReadTurnBaseline(ctx context.Context, req *connect.Request[workspacev1.ReadTurnBaselineRequest]) (*connect.Response[workspacev1.ReadTurnBaselineResponse], error) {
	svc, principal, err := h.fileAuth(ctx)
	if err != nil {
		return nil, err
	}
	if req.Msg == nil {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "request is required"))
	}
	m := req.Msg
	view, err := svc.ReadTurnBaseline(ctx, principal, m.SessionId, m.WorkspaceId, m.RootName, m.Path)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workspacev1.ReadTurnBaselineResponse{
		Status: view.Status, TurnId: view.TurnID, Content: view.Content, FileExisted: view.FileExisted,
	}), nil
}
