package hostapi

import (
	"context"
	"net/http"
	"sync"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	apiclientv1 "github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1/apiclientv1connect"
)

// apiClientRequestMaxBytes bounds an ApiClientService wire request (1 MiB file
// limit plus framing headroom).
const apiClientRequestMaxBytes = (1 << 20) + 64*1024

type apiClientHandler struct{ backend app.Backend }

func apiClientServiceRoute(backend app.Backend) (string, http.Handler) {
	return apiclientv1connect.NewApiClientServiceHandler(
		&apiClientHandler{backend: backend},
		connect.WithReadMaxBytes(apiClientRequestMaxBytes),
	)
}

type apiClientServiceProvider interface {
	APIClientService() (*app.APIClientService, error)
}

func (h *apiClientHandler) resolve(ctx context.Context) (principal string, svc *app.APIClientService, err error) {
	if principal, err = localSessionPrincipal(ctx, h.backend, "API client"); err != nil {
		return "", nil, err
	}
	if provider, ok := h.backend.(apiClientServiceProvider); ok {
		svc, err = provider.APIClientService()
	} else {
		err = errcode.New(errcode.Unavailable, "the api client service is unavailable")
	}
	if err != nil {
		return "", nil, toConnectError(ctx, h.backend, err)
	}
	return principal, svc, nil
}

func apiUnary[Out, Res any](ctx context.Context, h *apiClientHandler, call func(string, *app.APIClientService) (Out, error), wrap func(Out) *Res) (*connect.Response[Res], error) {
	principal, svc, err := h.resolve(ctx)
	if err != nil {
		return nil, err
	}
	res, err := call(principal, svc)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(wrap(res)), nil
}

func (h *apiClientHandler) ListCollections(ctx context.Context, req *connect.Request[apiclientv1.ListCollectionsRequest]) (*connect.Response[apiclientv1.ListCollectionsResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APICollectionListing, error) {
		return svc.ListCollections(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetRootName())
	}, func(l app.APICollectionListing) *apiclientv1.ListCollectionsResponse {
		res := &apiclientv1.ListCollectionsResponse{
			Folders:      make([]*apiclientv1.ApiFolderRecord, 0, len(l.Folders)),
			Requests:     make([]*apiclientv1.ApiRequestSummary, 0, len(l.Requests)),
			BrokenFiles:  protoAPIIssues(l.BrokenFiles),
			DuplicateIds: make([]*apiclientv1.ApiDuplicateId, 0, len(l.DuplicateIDs)),
		}
		for i := range l.Folders {
			res.Folders = append(res.Folders, &apiclientv1.ApiFolderRecord{
				Path:   l.Folders[i].Path,
				Stamp:  protoAPIStamp(l.Folders[i].Stamp),
				Folder: protoAPIFolder(&l.Folders[i].Folder),
			})
		}
		for i := range l.Requests {
			res.Requests = append(res.Requests, &apiclientv1.ApiRequestSummary{
				Path:     l.Requests[i].Path,
				Id:       l.Requests[i].ID,
				Name:     l.Requests[i].Name,
				Protocol: l.Requests[i].Protocol,
				Method:   l.Requests[i].Method,
				Stamp:    protoAPIStamp(l.Requests[i].Stamp),
			})
		}
		for i := range l.DuplicateIDs {
			res.DuplicateIds = append(res.DuplicateIds, &apiclientv1.ApiDuplicateId{
				Id:    l.DuplicateIDs[i].ID,
				Paths: l.DuplicateIDs[i].Paths,
			})
		}
		return res
	})
}

func (h *apiClientHandler) GetRequest(ctx context.Context, req *connect.Request[apiclientv1.GetRequestRequest]) (*connect.Response[apiclientv1.GetRequestResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APIRequestRecord, error) {
		return svc.GetRequest(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetRootName(), req.Msg.GetPath())
	}, func(rec app.APIRequestRecord) *apiclientv1.GetRequestResponse {
		return &apiclientv1.GetRequestResponse{Record: protoAPIRequestRecord(&rec)}
	})
}

func (h *apiClientHandler) SaveRequest(ctx context.Context, req *connect.Request[apiclientv1.SaveRequestRequest]) (*connect.Response[apiclientv1.SaveRequestResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APIRequestRecord, error) {
		return svc.SaveRequest(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetRootName(), &app.APISaveRequestInput{
			Path:        req.Msg.GetPath(),
			BaseVersion: req.Msg.GetBaseVersion(),
			Request:     apiRequestFromProto(req.Msg.GetRequest()),
		})
	}, func(rec app.APIRequestRecord) *apiclientv1.SaveRequestResponse {
		return &apiclientv1.SaveRequestResponse{Record: protoAPIRequestRecord(&rec)}
	})
}

func (h *apiClientHandler) DeleteRequest(ctx context.Context, req *connect.Request[apiclientv1.DeleteRequestRequest]) (*connect.Response[apiclientv1.DeleteRequestResponse], error) {
	msg := req.Msg
	if err := h.runVoid(ctx, func(principal string, svc *app.APIClientService) error {
		return svc.DeleteRequest(ctx, principal, msg.GetWorkspaceId(), msg.GetRootName(), msg.GetPath(), msg.GetBaseVersion())
	}); err != nil {
		return nil, err
	}
	return connect.NewResponse(&apiclientv1.DeleteRequestResponse{}), nil
}

func (h *apiClientHandler) MoveRequest(ctx context.Context, req *connect.Request[apiclientv1.MoveRequestRequest]) (*connect.Response[apiclientv1.MoveRequestResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APIRequestRecord, error) {
		return svc.MoveRequest(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetRootName(), req.Msg.GetFromPath(), req.Msg.GetToPath(), req.Msg.GetBaseVersion())
	}, func(rec app.APIRequestRecord) *apiclientv1.MoveRequestResponse {
		return &apiclientv1.MoveRequestResponse{Record: protoAPIRequestRecord(&rec)}
	})
}

func (h *apiClientHandler) ListEnvironments(ctx context.Context, req *connect.Request[apiclientv1.ListEnvironmentsRequest]) (*connect.Response[apiclientv1.ListEnvironmentsResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APIEnvironmentListing, error) {
		return svc.ListEnvironments(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetRootName())
	}, func(l app.APIEnvironmentListing) *apiclientv1.ListEnvironmentsResponse {
		envs := make([]*apiclientv1.ApiEnvironmentRecord, 0, len(l.Environments))
		for i := range l.Environments {
			envs = append(envs, protoAPIEnvironmentRecord(&l.Environments[i]))
		}
		return &apiclientv1.ListEnvironmentsResponse{
			Environments: envs,
			BrokenFiles:  protoAPIIssues(l.BrokenFiles),
		}
	})
}

func (h *apiClientHandler) SaveEnvironment(ctx context.Context, req *connect.Request[apiclientv1.SaveEnvironmentRequest]) (*connect.Response[apiclientv1.SaveEnvironmentResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APIEnvironmentRecord, error) {
		env := apiEnvironmentFromProto(req.Msg.GetEnvironment())
		return svc.SaveEnvironment(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetRootName(), req.Msg.GetName(), req.Msg.GetBaseVersion(), &env)
	}, func(rec app.APIEnvironmentRecord) *apiclientv1.SaveEnvironmentResponse {
		return &apiclientv1.SaveEnvironmentResponse{Record: protoAPIEnvironmentRecord(&rec)}
	})
}

func (h *apiClientHandler) DeleteEnvironment(ctx context.Context, req *connect.Request[apiclientv1.DeleteEnvironmentRequest]) (*connect.Response[apiclientv1.DeleteEnvironmentResponse], error) {
	err := h.runVoid(ctx, func(principal string, svc *app.APIClientService) error {
		return svc.DeleteEnvironment(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetRootName(), req.Msg.GetName(), req.Msg.GetBaseVersion())
	})
	if err != nil {
		return nil, err
	}
	return connect.NewResponse(&apiclientv1.DeleteEnvironmentResponse{}), nil
}

func (h *apiClientHandler) SetActiveEnvironment(ctx context.Context, req *connect.Request[apiclientv1.SetActiveEnvironmentRequest]) (*connect.Response[apiclientv1.SetActiveEnvironmentResponse], error) {
	if err := h.runVoid(ctx, func(principal string, svc *app.APIClientService) error {
		return svc.SetActiveEnvironment(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetEnvironmentName())
	}); err != nil {
		return nil, err
	}
	return connect.NewResponse(&apiclientv1.SetActiveEnvironmentResponse{}), nil
}

func (h *apiClientHandler) runVoid(ctx context.Context, fn func(string, *app.APIClientService) error) error {
	principal, svc, err := h.resolve(ctx)
	if err != nil {
		return err
	}
	if callErr := fn(principal, svc); callErr != nil {
		return toConnectError(ctx, h.backend, callErr)
	}
	return nil
}

func (h *apiClientHandler) GetActiveEnvironment(ctx context.Context, req *connect.Request[apiclientv1.GetActiveEnvironmentRequest]) (*connect.Response[apiclientv1.GetActiveEnvironmentResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (string, error) {
		return svc.GetActiveEnvironment(ctx, principal, req.Msg.GetWorkspaceId())
	}, func(name string) *apiclientv1.GetActiveEnvironmentResponse {
		return &apiclientv1.GetActiveEnvironmentResponse{EnvironmentName: name}
	})
}

func (h *apiClientHandler) PreviewRequest(ctx context.Context, req *connect.Request[apiclientv1.PreviewRequestRequest]) (*connect.Response[apiclientv1.PreviewRequestResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APIDisplayView, error) {
		return svc.PreviewRequest(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetRootName(), req.Msg.GetPath(), req.Msg.GetEnvironmentName())
	}, func(v app.APIDisplayView) *apiclientv1.PreviewRequestResponse {
		return &apiclientv1.PreviewRequestResponse{
			Protocol:        v.Protocol,
			Method:          v.Method,
			Url:             v.URL,
			Query:           protoAPIKVs(v.Query),
			Headers:         protoAPIKVs(v.Headers),
			Body:            protoAPIBody(v.Body),
			Auth:            protoAPIAuth(v.Auth),
			SecretVariables: v.SecretVariables,
		}
	})
}

func (h *apiClientHandler) Send(ctx context.Context, req *connect.Request[apiclientv1.SendRequest], stream *connect.ServerStream[apiclientv1.SendResponse]) error {
	principal, svc, err := h.resolve(ctx)
	if err != nil {
		return err
	}
	// Refuse any request that names a raw path; callers must use a save grant.
	if rawAPISavePath(req.Msg) != "" {
		return toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "a response save file must be named through a save grant token, not a raw path"))
	}
	owner, err := connectionOwner(ctx)
	if err != nil {
		return toConnectError(ctx, h.backend, err)
	}
	var inline *app.APIRequest
	if req.Msg.GetInlineRequest() != nil {
		parsed := apiRequestFromProto(req.Msg.GetInlineRequest())
		inline = &parsed
	}
	in := &app.APISendInput{
		WorkspaceID:              req.Msg.GetWorkspaceId(),
		RootName:                 req.Msg.GetRootName(),
		Path:                     req.Msg.GetPath(),
		InlineRequest:            inline,
		EnvironmentName:          req.Msg.GetEnvironmentName(),
		Owner:                    owner,
		WarningConfirmationToken: req.Msg.GetWarningConfirmationToken(),
		SaveGrantToken:           req.Msg.GetSaveGrantToken(),
	}
	var (
		mu      sync.Mutex
		sendErr error
	)
	callErr := svc.Send(ctx, principal, in, func(ev app.APIExchangeEvent) error {
		mu.Lock()
		defer mu.Unlock()
		if sendErr != nil {
			return sendErr
		}
		if err := stream.Send(protoAPIExchangeEvent(&ev)); err != nil {
			sendErr = errcode.Wrap(errcode.Unavailable, "stream exchange event", err)
			return sendErr
		}
		return nil
	})
	if callErr != nil {
		return toConnectError(ctx, h.backend, callErr)
	}
	return nil
}

func rawAPISavePath(msg *apiclientv1.SendRequest) string {
	m := msg.ProtoReflect()
	return m.Get(m.Descriptor().Fields().ByName("save_body_path")).String()
}

func (h *apiClientHandler) RegisterSaveGrant(ctx context.Context, req *connect.Request[apiclientv1.RegisterSaveGrantRequest]) (*connect.Response[apiclientv1.RegisterSaveGrantResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APISaveGrant, error) {
		owner, err := connectionOwner(ctx)
		if err != nil {
			return app.APISaveGrant{}, err
		}
		return svc.RegisterSaveGrant(principal, &app.APISaveGrantInput{
			WorkspaceID:      req.Msg.GetWorkspaceId(),
			Owner:            owner,
			Path:             req.Msg.GetPath(),
			OverwriteAllowed: req.Msg.GetOverwriteAllowed(),
		})
	}, func(g app.APISaveGrant) *apiclientv1.RegisterSaveGrantResponse {
		return &apiclientv1.RegisterSaveGrantResponse{
			Token:       g.Token,
			ExpiresAtMs: g.Expires.UnixMilli(),
			Exists:      g.Exists,
		}
	})
}

func (h *apiClientHandler) Cancel(ctx context.Context, req *connect.Request[apiclientv1.CancelRequest]) (*connect.Response[apiclientv1.CancelResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (bool, error) {
		return svc.Cancel(principal, req.Msg.GetExchangeId())
	}, func(canceled bool) *apiclientv1.CancelResponse {
		return &apiclientv1.CancelResponse{Canceled: canceled}
	})
}

func (h *apiClientHandler) ClearCookies(ctx context.Context, req *connect.Request[apiclientv1.ClearCookiesRequest]) (*connect.Response[apiclientv1.ClearCookiesResponse], error) {
	if err := h.runVoid(ctx, func(principal string, svc *app.APIClientService) error {
		return svc.ClearCookies(principal, req.Msg.GetWorkspaceId(), req.Msg.GetEnvironmentName())
	}); err != nil {
		return nil, err
	}
	return connect.NewResponse(&apiclientv1.ClearCookiesResponse{}), nil
}

func (h *apiClientHandler) ListSecretBindings(ctx context.Context, req *connect.Request[apiclientv1.ListSecretBindingsRequest]) (*connect.Response[apiclientv1.ListSecretBindingsResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) ([]app.APISecretBinding, error) {
		return svc.ListSecretBindings(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetRootName(), req.Msg.GetEnvironmentName())
	}, func(bindings []app.APISecretBinding) *apiclientv1.ListSecretBindingsResponse {
		out := make([]*apiclientv1.ApiSecretBinding, len(bindings))
		for i := range bindings {
			out[i] = protoAPISecretBinding(&bindings[i])
		}
		return &apiclientv1.ListSecretBindingsResponse{Bindings: out}
	})
}

func (h *apiClientHandler) ApproveSecretBinding(ctx context.Context, req *connect.Request[apiclientv1.ApproveSecretBindingRequest]) (*connect.Response[apiclientv1.ApproveSecretBindingResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APISecretBinding, error) {
		b := app.APISecretBinding{
			WorkspaceID:     req.Msg.GetWorkspaceId(),
			RootName:        req.Msg.GetRootName(),
			EnvironmentName: req.Msg.GetEnvironmentName(),
			VariableName:    req.Msg.GetVariableName(),
			SecretRef:       req.Msg.GetSecretRef(),
			SecretScope:     req.Msg.GetSecretScope(),
		}
		if err := svc.ApproveSecretBinding(ctx, principal, &b); err != nil {
			return b, errcode.Wrap(errcode.CodeOf(err), "approve secret binding", err)
		}
		return b, nil
	}, func(b app.APISecretBinding) *apiclientv1.ApproveSecretBindingResponse {
		return &apiclientv1.ApproveSecretBindingResponse{Binding: protoAPISecretBinding(&b)}
	})
}
