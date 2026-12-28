package hostapi

import (
	"context"
	"errors"
	"fmt"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

func callVendorVoid[Req, Res any](h *vendorHandler, ctx context.Context, req *connect.Request[Req], res *Res, fn func(*app.VendorService, string, *Req) error) (*connect.Response[Res], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	if callErr := fn(svc, principal, req.Msg); callErr != nil {
		return nil, callErr
	}
	return connect.NewResponse(res), nil
}

func callVendorTyped[Req, Res any](h *vendorHandler, ctx context.Context, req *connect.Request[Req], fn func(*app.VendorService, string, *Req) (*Res, error)) (*connect.Response[Res], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	res, callErr := fn(svc, principal, req.Msg)
	if callErr != nil {
		return nil, callErr
	}
	return connect.NewResponse(res), nil
}

func (h *vendorHandler) SetSessionModel(ctx context.Context, req *connect.Request[vendorsv1.SetSessionModelRequest]) (*connect.Response[vendorsv1.SetSessionModelResponse], error) {
	return callVendorSwitch(h, ctx, req, setSessionModel, modelSwitched)
}

func (h *vendorHandler) SetSessionEffort(ctx context.Context, req *connect.Request[vendorsv1.SetSessionEffortRequest]) (*connect.Response[vendorsv1.SetSessionEffortResponse], error) {
	return callVendorSwitch(h, ctx, req, setSessionEffort, effortSwitched)
}

func setSessionModel(ctx context.Context, svc *app.VendorService, principal string, m *vendorsv1.SetSessionModelRequest) (app.VendorSessionView, error) {
	view, err := svc.SetModel(ctx, principal, &app.SetVendorSessionModel{CommandID: m.CommandId, SessionID: m.SessionId, Model: m.Model})
	if err != nil {
		return view, fmt.Errorf("switch the model: %w", err)
	}
	return view, nil
}

func setSessionEffort(ctx context.Context, svc *app.VendorService, principal string, m *vendorsv1.SetSessionEffortRequest) (app.VendorSessionView, error) {
	view, err := svc.SetEffort(ctx, principal, &app.SetVendorSessionEffort{CommandID: m.CommandId, SessionID: m.SessionId, Effort: m.Effort})
	if err != nil {
		return view, fmt.Errorf("switch the effort: %w", err)
	}
	return view, nil
}

func modelSwitched(s *vendorsv1.VendorSession) *vendorsv1.SetSessionModelResponse {
	return &vendorsv1.SetSessionModelResponse{Session: s}
}

func effortSwitched(s *vendorsv1.VendorSession) *vendorsv1.SetSessionEffortResponse {
	return &vendorsv1.SetSessionEffortResponse{Session: s}
}

// callVendorSwitch runs a switch on a running session and answers with it.
func callVendorSwitch[Req, Res any](h *vendorHandler, ctx context.Context, req *connect.Request[Req],
	run func(context.Context, *app.VendorService, string, *Req) (app.VendorSessionView, error), wrap func(*vendorsv1.VendorSession) *Res,
) (*connect.Response[Res], error) {
	return callVendorTyped(h, ctx, req, func(svc *app.VendorService, principal string, m *Req) (*Res, error) {
		view, err := run(ctx, svc, principal, m)
		if err != nil {
			return nil, toConnectError(ctx, h.backend, err)
		}
		return wrap(protoVendorSession(&view)), nil
	})
}

func (h *vendorHandler) GetContextUsage(ctx context.Context, req *connect.Request[vendorsv1.GetContextUsageRequest]) (*connect.Response[vendorsv1.GetContextUsageResponse], error) {
	return callVendorTyped(h, ctx, req, func(svc *app.VendorService, principal string, m *vendorsv1.GetContextUsageRequest) (*vendorsv1.GetContextUsageResponse, error) {
		usage, err := svc.ContextUsage(ctx, principal, m.SessionId)
		if err != nil {
			return nil, toConnectError(ctx, h.backend, err)
		}
		cats := make([]*vendorsv1.ContextUsageCategory, 0, len(usage.Categories))
		for i := range usage.Categories {
			c := &usage.Categories[i]
			cats = append(cats, &vendorsv1.ContextUsageCategory{Name: c.Name, Tokens: c.Tokens, Deferred: c.Deferred})
		}
		return &vendorsv1.GetContextUsageResponse{
			Model: usage.Model, UsedTokens: usage.UsedTokens, WindowTokens: usage.WindowTokens,
			Percentage: usage.Percentage, Categories: cats, AutoCompactEnabled: usage.AutoCompactEnabled, AutoCompactAt: usage.AutoCompactAt,
		}, nil
	})
}

func (h *vendorHandler) GetSessionMcpStatus(ctx context.Context, req *connect.Request[vendorsv1.GetSessionMcpStatusRequest]) (*connect.Response[vendorsv1.GetSessionMcpStatusResponse], error) {
	return callVendorTyped(h, ctx, req, func(svc *app.VendorService, principal string, m *vendorsv1.GetSessionMcpStatusRequest) (*vendorsv1.GetSessionMcpStatusResponse, error) {
		servers, err := svc.MCPStatus(ctx, principal, m.SessionId)
		if err != nil {
			return nil, toConnectError(ctx, h.backend, err)
		}
		out := make([]*vendorsv1.McpServerStatus, 0, len(servers))
		for i := range servers {
			out = append(out, &vendorsv1.McpServerStatus{Name: servers[i].Name, Status: servers[i].Status})
		}
		return &vendorsv1.GetSessionMcpStatusResponse{Servers: out}, nil
	})
}

func (h *vendorHandler) ReconnectSessionMcp(ctx context.Context, req *connect.Request[vendorsv1.ReconnectSessionMcpRequest]) (*connect.Response[vendorsv1.ReconnectSessionMcpResponse], error) {
	return callVendorVoid(h, ctx, req, &vendorsv1.ReconnectSessionMcpResponse{}, func(svc *app.VendorService, principal string, m *vendorsv1.ReconnectSessionMcpRequest) error {
		return toConnectError(ctx, h.backend, svc.ReconnectMCP(ctx, principal, &app.VendorMCPNameCommand{CommandID: m.CommandId, SessionID: m.SessionId, Name: m.Name}))
	})
}

func (h *vendorHandler) ToggleSessionMcp(ctx context.Context, req *connect.Request[vendorsv1.ToggleSessionMcpRequest]) (*connect.Response[vendorsv1.ToggleSessionMcpResponse], error) {
	return callVendorVoid(h, ctx, req, &vendorsv1.ToggleSessionMcpResponse{}, func(svc *app.VendorService, principal string, m *vendorsv1.ToggleSessionMcpRequest) error {
		return toConnectError(ctx, h.backend, svc.ToggleMCP(ctx, principal, &app.VendorMCPToggleCommand{CommandID: m.CommandId, SessionID: m.SessionId, Name: m.Name, Enabled: m.Enabled}))
	})
}

func (h *vendorHandler) AuthenticateSessionMcp(ctx context.Context, req *connect.Request[vendorsv1.AuthenticateSessionMcpRequest]) (*connect.Response[vendorsv1.AuthenticateSessionMcpResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	auth, err := svc.AuthenticateMCP(ctx, principal, &app.VendorMCPNameCommand{CommandID: m.CommandId, SessionID: m.SessionId, Name: m.Name})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&vendorsv1.AuthenticateSessionMcpResponse{AuthUrl: auth.AuthURL, CallbackExpected: auth.CallbackExpected}), nil
}

func (h *vendorHandler) SubmitSessionMcpOAuthCallback(ctx context.Context, req *connect.Request[vendorsv1.SubmitSessionMcpOAuthCallbackRequest]) (*connect.Response[vendorsv1.SubmitSessionMcpOAuthCallbackResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	if err := svc.SubmitMCPOAuthCallback(ctx, principal, &app.VendorMCPCallbackCommand{
		CommandID: m.CommandId, SessionID: m.SessionId, Name: m.Name, CallbackURL: m.CallbackUrl,
	}); err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&vendorsv1.SubmitSessionMcpOAuthCallbackResponse{}), nil
}

func (h *vendorHandler) StopSessionTask(ctx context.Context, req *connect.Request[vendorsv1.StopSessionTaskRequest]) (*connect.Response[vendorsv1.StopSessionTaskResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	if err := svc.StopTask(ctx, principal, &app.VendorTaskCommand{
		CommandID: m.CommandId, SessionID: m.SessionId, TaskID: m.TaskId,
	}); err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&vendorsv1.StopSessionTaskResponse{}), nil
}

func (h *vendorHandler) BackgroundSessionTask(ctx context.Context, req *connect.Request[vendorsv1.BackgroundSessionTaskRequest]) (*connect.Response[vendorsv1.BackgroundSessionTaskResponse], error) {
	return callVendorTyped(h, ctx, req, func(svc *app.VendorService, principal string, m *vendorsv1.BackgroundSessionTaskRequest) (*vendorsv1.BackgroundSessionTaskResponse, error) {
		bg, err := svc.BackgroundTask(ctx, principal, &app.VendorBackgroundTaskCommand{CommandID: m.CommandId, SessionID: m.SessionId, ToolUseID: m.ToolUseId})
		if err != nil {
			return nil, toConnectError(ctx, h.backend, err)
		}
		return &vendorsv1.BackgroundSessionTaskResponse{Background: bg}, nil
	})
}

func (h *vendorHandler) CancelSessionQueued(ctx context.Context, req *connect.Request[vendorsv1.CancelSessionQueuedRequest]) (*connect.Response[vendorsv1.CancelSessionQueuedResponse], error) {
	return callVendorTyped(h, ctx, req, func(svc *app.VendorService, principal string, m *vendorsv1.CancelSessionQueuedRequest) (*vendorsv1.CancelSessionQueuedResponse, error) {
		receipt, err := svc.CancelQueued(ctx, principal, &app.VendorStop{CommandID: m.CommandId, SessionID: m.SessionId})
		if err != nil {
			return nil, toConnectError(ctx, h.backend, err)
		}
		return &vendorsv1.CancelSessionQueuedResponse{Cancelled: receipt.Cancelled, StillQueued: receipt.StillQueued}, nil
	})
}

var errSendNowRustOnly = errors.New("sending a waiting message now is served by the Rust host only")

// SendWaitingNow is served by the Rust host only; the Go host is frozen (ADR 0018).
func (h *vendorHandler) SendWaitingNow(context.Context, *connect.Request[vendorsv1.SendWaitingNowRequest]) (*connect.Response[vendorsv1.SendWaitingNowResponse], error) {
	return nil, connect.NewError(connect.CodeUnimplemented, errSendNowRustOnly)
}
