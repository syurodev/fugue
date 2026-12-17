package hostapi

import (
	"context"
	"net/http"
	"strings"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/types/known/timestamppb"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	argocdv1 "github.com/syurodev/fugue/pkg/pb/fugue/argocd/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/argocd/v1/argocdv1connect"
)

// argocdRequestMaxBytes bounds a request: a profile is small and a secret is at
// most 8 KiB.
const argocdRequestMaxBytes = 64 * 1024

type argocdHandler struct{ backend app.Backend }

// argocdServiceRoute mounts ArgoCdService with its request read limit.
func argocdServiceRoute(backend app.Backend) (string, http.Handler) {
	return argocdv1connect.NewArgoCdServiceHandler(
		&argocdHandler{backend: backend},
		connect.WithReadMaxBytes(argocdRequestMaxBytes),
	)
}

type argocdServiceProvider interface {
	ArgoCDService() (*app.ArgoCDService, error)
}

func (h *argocdHandler) service(ctx context.Context) (string, *app.ArgoCDService, error) {
	principal, authErr := localSessionPrincipal(ctx, h.backend, "ArgoCD profiles")
	if authErr != nil {
		return "", nil, authErr
	}
	provider, ok := h.backend.(argocdServiceProvider)
	if !ok {
		return "", nil, toConnectError(ctx, h.backend, errcode.New(errcode.Unavailable, "the argocd service is unavailable"))
	}
	svc, err := provider.ArgoCDService()
	if err != nil {
		return "", nil, toConnectError(ctx, h.backend, err)
	}
	return principal, svc, nil
}

// argoCall runs one RPC: it resolves the principal and the service, runs fn and
// maps its result or error to the Connect response.
func argoCall[Res any](ctx context.Context, h *argocdHandler, fn func(principal string, svc *app.ArgoCDService) (*Res, error)) (*connect.Response[Res], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	res, err := fn(principal, svc)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(res), nil
}

func (h *argocdHandler) ListProfiles(ctx context.Context, req *connect.Request[argocdv1.ListProfilesRequest]) (*connect.Response[argocdv1.ListProfilesResponse], error) {
	return argoCall(ctx, h, func(principal string, svc *app.ArgoCDService) (*argocdv1.ListProfilesResponse, error) {
		listing, err := svc.ListProfiles(ctx, principal, req.Msg.GetWorkspaceId())
		if err != nil {
			return nil, wrapArgo(err)
		}
		out := make([]*argocdv1.ArgoProfile, 0, len(listing.Profiles))
		for i := range listing.Profiles {
			out = append(out, protoArgoProfile(&listing.Profiles[i], listing.DetailsWithheld))
		}
		return &argocdv1.ListProfilesResponse{Profiles: out, DetailsWithheld: listing.DetailsWithheld}, nil
	})
}

func (h *argocdHandler) GetProfile(ctx context.Context, req *connect.Request[argocdv1.GetProfileRequest]) (*connect.Response[argocdv1.GetProfileResponse], error) {
	return argoCall(ctx, h, func(principal string, svc *app.ArgoCDService) (*argocdv1.GetProfileResponse, error) {
		p, err := svc.GetProfile(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId())
		return &argocdv1.GetProfileResponse{Profile: protoArgoProfile(&p, false)}, wrapArgo(err)
	})
}

func (h *argocdHandler) SaveProfile(ctx context.Context, req *connect.Request[argocdv1.SaveProfileRequest]) (*connect.Response[argocdv1.SaveProfileResponse], error) {
	// The wire bytes are zeroed as soon as the handler is done with them.
	defer clear(req.Msg.GetSecret())
	return argoCall(ctx, h, func(principal string, svc *app.ArgoCDService) (*argocdv1.SaveProfileResponse, error) {
		p, err := argoProfileFromProto(req.Msg.GetProfile())
		if err != nil {
			return nil, wrapArgo(err)
		}
		saved, err := svc.SaveProfile(ctx, principal, &app.ArgoSaveInput{
			Profile:     p,
			Secret:      redact.NewSecret(string(req.Msg.GetSecret())),
			ClearSecret: req.Msg.GetClearSecret(),
		})
		return &argocdv1.SaveProfileResponse{Profile: protoArgoProfile(&saved, false)}, wrapArgo(err)
	})
}

func (h *argocdHandler) DeleteProfile(ctx context.Context, req *connect.Request[argocdv1.DeleteProfileRequest]) (*connect.Response[argocdv1.DeleteProfileResponse], error) {
	return argoCall(ctx, h, func(principal string, svc *app.ArgoCDService) (*argocdv1.DeleteProfileResponse, error) {
		return &argocdv1.DeleteProfileResponse{}, wrapArgo(svc.DeleteProfile(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId()))
	})
}

func (h *argocdHandler) ProvideSecret(ctx context.Context, req *connect.Request[argocdv1.ProvideSecretRequest]) (*connect.Response[argocdv1.ProvideSecretResponse], error) {
	defer clear(req.Msg.GetSecret())
	return argoCall(ctx, h, func(principal string, svc *app.ArgoCDService) (*argocdv1.ProvideSecretResponse, error) {
		secret := redact.NewSecret(string(req.Msg.GetSecret()))
		return &argocdv1.ProvideSecretResponse{}, wrapArgo(svc.ProvideSecret(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), secret))
	})
}

func (h *argocdHandler) ProbeServer(ctx context.Context, req *connect.Request[argocdv1.ProbeServerRequest]) (*connect.Response[argocdv1.ProbeServerResponse], error) {
	return argoCall(ctx, h, func(principal string, svc *app.ArgoCDService) (*argocdv1.ProbeServerResponse, error) {
		res, err := svc.ProbeServer(ctx, principal, req.Msg.GetBaseUrl(), req.Msg.GetTlsInsecure())
		return &argocdv1.ProbeServerResponse{Version: res.Version, Sso: res.SSO, Local: res.Local}, wrapArgo(err)
	})
}

func (h *argocdHandler) Connect(ctx context.Context, req *connect.Request[argocdv1.ConnectRequest]) (*connect.Response[argocdv1.ConnectResponse], error) {
	return argoCall(ctx, h, func(principal string, svc *app.ArgoCDService) (*argocdv1.ConnectResponse, error) {
		st, err := svc.Connect(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId())
		return &argocdv1.ConnectResponse{Status: protoArgoStatus(&st)}, wrapArgo(err)
	})
}

func (h *argocdHandler) SignOut(ctx context.Context, req *connect.Request[argocdv1.SignOutRequest]) (*connect.Response[argocdv1.SignOutResponse], error) {
	return argoCall(ctx, h, func(principal string, svc *app.ArgoCDService) (*argocdv1.SignOutResponse, error) {
		return &argocdv1.SignOutResponse{}, wrapArgo(svc.SignOut(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId()))
	})
}

func (h *argocdHandler) GetAuthStatus(ctx context.Context, req *connect.Request[argocdv1.GetAuthStatusRequest]) (*connect.Response[argocdv1.GetAuthStatusResponse], error) {
	return argoCall(ctx, h, func(principal string, svc *app.ArgoCDService) (*argocdv1.GetAuthStatusResponse, error) {
		st, err := svc.GetAuthStatus(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId())
		return &argocdv1.GetAuthStatusResponse{Status: protoArgoStatus(&st)}, wrapArgo(err)
	})
}

// wrapArgo keeps the code of an error from the service and names the layer, so
// the Connect error carries the public code.
func wrapArgo(err error) error {
	if err == nil {
		return nil
	}
	return errcode.Wrap(errcode.CodeOf(err), "argocd", err)
}

// argoEnum maps a Go enum string to its proto value by the enum's name prefix.
func argoEnum(values map[string]int32, prefix, v string) int32 {
	return values[prefix+strings.ToUpper(v)]
}

func protoArgoProfile(p *app.ArgoProfile, summaryOnly bool) *argocdv1.ArgoProfile {
	out := &argocdv1.ArgoProfile{
		Id: p.ID, Name: p.Name, EnvLabel: p.EnvLabel, Group: p.Group,
		ScopeKind:   argocdv1.ArgoScopeKind(argoEnum(argocdv1.ArgoScopeKind_value, "ARGO_SCOPE_KIND_", string(p.Scope.Kind))),
		WorkspaceId: p.Scope.WorkspaceID,
	}
	if summaryOnly {
		return out
	}
	out.BaseUrl, out.Username, out.TlsInsecure = p.BaseURL, p.Username, p.TLSInsecure
	out.AuthMode = argocdv1.ArgoAuthMode(argoEnum(argocdv1.ArgoAuthMode_value, "ARGO_AUTH_MODE_", string(p.AuthMode)))
	out.SaveMode = argocdv1.ArgoSaveMode(argoEnum(argocdv1.ArgoSaveMode_value, "ARGO_SAVE_MODE_", string(p.SaveMode)))
	out.AgentAccess = argocdv1.ArgoAgentAccess(argoEnum(argocdv1.ArgoAgentAccess_value, "ARGO_AGENT_ACCESS_", string(p.AgentAccess)))
	out.DefaultProjects = append([]string(nil), p.DefaultProjects...)
	out.HasSecret = p.HasSecret
	out.CreatedAt, out.UpdatedAt = timestamppb.New(p.CreatedAt), timestamppb.New(p.UpdatedAt)
	return out
}

func argoProfileFromProto(m *argocdv1.ArgoProfile) (app.ArgoProfile, error) {
	if m == nil {
		return app.ArgoProfile{}, errcode.New(errcode.InvalidArgument, "profile is required")
	}
	return app.ArgoProfile{
		ID: m.GetId(), Name: m.GetName(), BaseURL: m.GetBaseUrl(), EnvLabel: m.GetEnvLabel(), Group: m.GetGroup(),
		Username: m.GetUsername(), TLSInsecure: m.GetTlsInsecure(), DefaultProjects: m.GetDefaultProjects(),
		AuthMode:    app.ArgoAuthMode(strings.ToLower(enumSuffix(m.GetAuthMode().String(), "ARGO_AUTH_MODE_"))),
		SaveMode:    app.ArgoSaveMode(enumSuffix(m.GetSaveMode().String(), "ARGO_SAVE_MODE_")),
		AgentAccess: app.ArgoAgentAccess(strings.ToLower(enumSuffix(m.GetAgentAccess().String(), "ARGO_AGENT_ACCESS_"))),
		Scope: app.ArgoScope{
			Kind:        app.ArgoScopeKind(strings.ToLower(enumSuffix(m.GetScopeKind().String(), "ARGO_SCOPE_KIND_"))),
			WorkspaceID: m.GetWorkspaceId(),
		},
	}, nil
}

func protoArgoStatus(st *app.ArgoAuthStatus) *argocdv1.ArgoAuthStatus {
	out := &argocdv1.ArgoAuthStatus{
		State:     argocdv1.ArgoSessionState(argoEnum(argocdv1.ArgoSessionState_value, "ARGO_SESSION_STATE_", string(st.State))),
		Reason:    argocdv1.ArgoAuthReason(argoEnum(argocdv1.ArgoAuthReason_value, "ARGO_AUTH_REASON_", string(st.Reason))),
		ErrorCode: st.ErrorCode,
	}
	if !st.ExpiresAt.IsZero() {
		out.ExpiresAt = timestamppb.New(st.ExpiresAt)
	}
	return out
}
