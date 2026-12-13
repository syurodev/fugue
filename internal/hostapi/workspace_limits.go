package hostapi

import (
	"context"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1/workspacev1connect"
)

// workspaceRequestLimit gives every WorkspaceService method its own request
// cap. The service-wide read cap is large enough for one saved buffer, but only
// WriteWorkspaceFile and SetOpenFiles may use it; every other method keeps the
// 256 KiB bound it had before the editor.
func workspaceRequestLimit() connect.Interceptor {
	return connect.UnaryInterceptorFunc(func(next connect.UnaryFunc) connect.UnaryFunc {
		return func(ctx context.Context, req connect.AnyRequest) (connect.AnyResponse, error) {
			switch req.Spec().Procedure {
			case workspacev1connect.WorkspaceServiceWriteWorkspaceFileProcedure, workspacev1connect.WorkspaceServiceCreateWorkspaceFileProcedure, workspacev1connect.WorkspaceServiceSetOpenFilesProcedure:
			default:
				if msg, ok := req.Any().(proto.Message); ok && proto.Size(msg) > app.WorkspaceConfigMaxBytes {
					return nil, connect.NewError(connect.CodeResourceExhausted, clientMessage("the request exceeds the 256 KiB limit"))
				}
			}
			return next(ctx, req)
		}
	})
}
