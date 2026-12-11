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
