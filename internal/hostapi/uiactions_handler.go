package hostapi

import (
	"context"
	"errors"
	"net/http"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	uiactionsv1 "github.com/syurodev/fugue/pkg/pb/fugue/uiactions/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/uiactions/v1/uiactionsv1connect"
)

// uiactionsRequestMaxBytes bounds a request: two short strings.
const uiactionsRequestMaxBytes = 4 * 1024

type uiactionsHandler struct{ backend app.Backend }

// uiactionsServiceRoute mounts UiActionsService with its request read limit.
func uiactionsServiceRoute(backend app.Backend) (string, http.Handler) {
	return uiactionsv1connect.NewUiActionsServiceHandler(
		&uiactionsHandler{backend: backend},
		connect.WithReadMaxBytes(uiactionsRequestMaxBytes),
	)
}

type uiactionsServiceProvider interface {
	UIActionsService() (*app.UIActionsService, error)
}

var errRustOnly = errors.New("screen requests are delivered by the Rust host only")

// Watch is served by the Rust host only.
func (h *uiactionsHandler) Watch(context.Context, *connect.Request[uiactionsv1.WatchRequest], *connect.ServerStream[uiactionsv1.WatchResponse]) error {
	return connect.NewError(connect.CodeUnimplemented, errRustOnly)
}

// GetRequest is served by the Rust host only.
func (h *uiactionsHandler) GetRequest(context.Context, *connect.Request[uiactionsv1.GetRequestRequest]) (*connect.Response[uiactionsv1.GetRequestResponse], error) {
	return nil, connect.NewError(connect.CodeUnimplemented, errRustOnly)
}

// MuteUISession creates the mute. The principal is checked before the request
// body is used (the connect layer decodes it, capped at 4 KiB): a refused
// caller learns nothing about how its request parsed.
func (h *uiactionsHandler) MuteUISession(ctx context.Context, req *connect.Request[uiactionsv1.MuteUISessionRequest]) (*connect.Response[uiactionsv1.MuteUISessionResponse], error) {
	principal, authErr := localSessionPrincipal(ctx, h.backend, "ui actions")
	if authErr != nil {
		return nil, authErr
	}
	provider, ok := h.backend.(uiactionsServiceProvider)
	if !ok {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.Unavailable, "the ui actions service is unavailable"))
	}
	svc, err := provider.UIActionsService()
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	if err := svc.CheckPrincipal(principal); err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	if err := svc.MuteUISession(ctx, principal, req.Msg.GetSessionId(), req.Msg.GetScreen()); err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&uiactionsv1.MuteUISessionResponse{}), nil
}
