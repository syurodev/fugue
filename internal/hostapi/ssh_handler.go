package hostapi

import (
	"context"
	"net/http"
	"strings"
	"sync"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/types/known/timestamppb"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	sshv1 "github.com/syurodev/fugue/pkg/pb/fugue/ssh/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/ssh/v1/sshv1connect"
)

// sshRequestMaxBytes bounds a request: a configuration is small and a secret
// is at most 4 KiB.
const sshRequestMaxBytes = 64 * 1024

type sshHandler struct{ backend app.Backend }

// sshServiceRoute mounts SshConfigService with its request read limit.
func sshServiceRoute(backend app.Backend) (string, http.Handler) {
	return sshv1connect.NewSshConfigServiceHandler(
		&sshHandler{backend: backend},
		connect.WithReadMaxBytes(sshRequestMaxBytes),
	)
}

type sshServiceProvider interface {
	SSHConfigService() (*app.SSHConfigService, error)
}

func (h *sshHandler) service(ctx context.Context) (string, *app.SSHConfigService, error) {
	principal, authErr := localSessionPrincipal(ctx, h.backend, "SSH configurations")
	if authErr != nil {
		return "", nil, authErr
	}
	provider, ok := h.backend.(sshServiceProvider)
	if !ok {
		return "", nil, toConnectError(ctx, h.backend, errcode.New(errcode.Unavailable, "the ssh configuration service is unavailable"))
	}
	svc, err := provider.SSHConfigService()
	if err != nil {
		return "", nil, toConnectError(ctx, h.backend, err)
	}
	return principal, svc, nil
}

func (h *sshHandler) List(ctx context.Context, req *connect.Request[sshv1.ListRequest]) (*connect.Response[sshv1.ListResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	listing, err := svc.List(ctx, principal, req.Msg.GetWorkspaceId())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := make([]*sshv1.SshConfig, 0, len(listing.Configs))
	for i := range listing.Configs {
		out = append(out, protoSSHConfig(&listing.Configs[i], listing.DetailsWithheld))
	}
	return connect.NewResponse(&sshv1.ListResponse{Configs: out, DetailsWithheld: listing.DetailsWithheld}), nil
}

func (h *sshHandler) Get(ctx context.Context, req *connect.Request[sshv1.GetRequest]) (*connect.Response[sshv1.GetResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	c, err := svc.Get(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&sshv1.GetResponse{Config: protoSSHConfig(&c, false)}), nil
}

func (h *sshHandler) Save(ctx context.Context, req *connect.Request[sshv1.SaveRequest]) (*connect.Response[sshv1.SaveResponse], error) {
	// The wire bytes are zeroed as soon as the handler is done with them.
	defer clear(req.Msg.GetSecret())
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	cfg, err := sshConfigFromProto(req.Msg.GetConfig())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	saved, err := svc.Save(ctx, principal, &app.SSHSaveInput{
		Config:      cfg,
		Secret:      redact.NewSecret(string(req.Msg.GetSecret())),
		ClearSecret: req.Msg.GetClearSecret(),
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&sshv1.SaveResponse{Config: protoSSHConfig(&saved, false)}), nil
}

func (h *sshHandler) Delete(ctx context.Context, req *connect.Request[sshv1.DeleteRequest]) (*connect.Response[sshv1.DeleteResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	res, err := svc.Delete(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), req.Msg.GetConfirm())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	users := make([]*sshv1.SshConfigUser, 0, len(res.Users))
	for _, u := range res.Users {
		users = append(users, &sshv1.SshConfigUser{Kind: u.Kind, Id: u.ID, Name: u.Name})
	}
	return connect.NewResponse(&sshv1.DeleteResponse{Deleted: res.Deleted, Users: users, HiddenUsers: safeUint32(res.HiddenUsers)}), nil
}

func (h *sshHandler) Duplicate(ctx context.Context, req *connect.Request[sshv1.DuplicateRequest]) (*connect.Response[sshv1.DuplicateResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	c, err := svc.Duplicate(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), req.Msg.GetName())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&sshv1.DuplicateResponse{Config: protoSSHConfig(&c, false)}), nil
}

func (h *sshHandler) ImportCandidates(ctx context.Context, _ *connect.Request[sshv1.ImportCandidatesRequest]) (*connect.Response[sshv1.ImportCandidatesResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	res, err := svc.ImportCandidates(ctx, principal)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &sshv1.ImportCandidatesResponse{}
	for i := range res.Candidates {
		c := &res.Candidates[i]
		out.Candidates = append(out.Candidates, &sshv1.SshImportCandidate{
			Alias: c.Alias, Host: c.Host, Port: safeUint32(c.Port), User: c.User, KeyPath: c.KeyPath, ProxyJump: c.ProxyJump,
		})
	}
	for _, is := range res.Issues {
		out.Issues = append(out.Issues, &sshv1.SshImportIssue{File: safeUint32(is.File), Line: safeUint32(is.Line), Reason: is.Reason})
	}
	return connect.NewResponse(out), nil
}

// Test streams the steps of a connection test and ends with its result. The
// host calls emit from the test's goroutine and from the SSH library's key
// exchange goroutine, so sends and the first send error are guarded.
func (h *sshHandler) Test(ctx context.Context, req *connect.Request[sshv1.TestRequest], stream *connect.ServerStream[sshv1.TestResponse]) error {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return authErr
	}
	var (
		mu      sync.Mutex
		sendErr error
	)
	res, err := svc.Test(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), func(ev app.SSHStepEvent) {
		mu.Lock()
		defer mu.Unlock()
		if sendErr == nil {
			sendErr = stream.Send(&sshv1.TestResponse{Event: &sshv1.TestResponse_Step{Step: protoSSHStep(&ev)}})
		}
	})
	if err != nil {
		return toConnectError(ctx, h.backend, err)
	}
	out := &sshv1.SshTestResult{Ok: res.OK, Warnings: res.Warnings}
	if res.Failed != nil {
		out.Failed = protoSSHStep(res.Failed)
	}
	mu.Lock()
	defer mu.Unlock()
	if sendErr == nil {
		sendErr = stream.Send(&sshv1.TestResponse{Event: &sshv1.TestResponse_Result{Result: out}})
	}
	if sendErr != nil {
		return toConnectError(ctx, h.backend, errcode.Wrap(errcode.Unavailable, "stream ssh test result", sendErr))
	}
	return nil
}

func protoSSHStep(e *app.SSHStepEvent) *sshv1.SshTestStep {
	return &sshv1.SshTestStep{
		Step:              sshv1.SshStep(sshv1.SshStep_value["SSH_STEP_"+string(e.Step)]),
		Hop:               sshv1.SshHop(sshv1.SshHop_value["SSH_HOP_"+strings.ToUpper(string(e.Hop))]),
		Status:            sshv1.SshStepStatus(sshv1.SshStepStatus_value["SSH_STEP_STATUS_"+strings.ToUpper(string(e.Status))]),
		ErrorCode:         string(e.Code),
		Fingerprint:       e.Fingerprint,
		KnownFingerprints: append([]string(nil), e.Known...),
	}
}

func (h *sshHandler) TrustHostKey(ctx context.Context, req *connect.Request[sshv1.TrustHostKeyRequest]) (*connect.Response[sshv1.TrustHostKeyResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	m := req.Msg
	cfg, err := svc.TrustHostKey(ctx, principal, m.GetId(), m.GetWorkspaceId(), m.GetFingerprint())
	return connectConfig(ctx, h, &cfg, err, func(c *sshv1.SshConfig) *sshv1.TrustHostKeyResponse {
		return &sshv1.TrustHostKeyResponse{Config: c}
	})
}

// connectConfig maps a configuration result to a response, or its error to a
// Connect error.
func connectConfig[R any](ctx context.Context, h *sshHandler, cfg *app.SSHConfig, err error, wrap func(*sshv1.SshConfig) *R) (*connect.Response[R], error) {
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(wrap(protoSSHConfig(cfg, false))), nil
}

func (h *sshHandler) ProvideSecret(ctx context.Context, req *connect.Request[sshv1.ProvideSecretRequest]) (*connect.Response[sshv1.ProvideSecretResponse], error) {
	defer clear(req.Msg.GetSecret())
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	if err := svc.ProvideSecret(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), redact.NewSecret(string(req.Msg.GetSecret()))); err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&sshv1.ProvideSecretResponse{}), nil
}

// protoSSHConfig maps a configuration to proto. With summaryOnly it fills only
// id, name and scope, which is all a locked vault may show.
func protoSSHConfig(c *app.SSHConfig, summaryOnly bool) *sshv1.SshConfig {
	out := &sshv1.SshConfig{
		Id: c.ID, Name: c.Name, ScopeKind: sshScopeToProto(c.Scope.Kind), WorkspaceId: c.Scope.WorkspaceID,
	}
	if summaryOnly {
		return out
	}
	out.Host, out.User, out.KeyPath, out.ProxyJumpId = c.Host, c.User, c.KeyPath, c.ProxyJumpID
	out.Port = safeUint32(c.Port)
	out.Auth, out.SaveMode = sshAuthToProto(c.Auth), sshSaveModeToProto(c.SaveMode)
	out.TrustedHostKeys = append([]string(nil), c.TrustedHostKeys...)
	out.HasSecret = c.HasSecret
	out.CreatedAt, out.UpdatedAt = timestamppb.New(c.CreatedAt), timestamppb.New(c.UpdatedAt)
	return out
}

func sshConfigFromProto(m *sshv1.SshConfig) (app.SSHConfig, error) {
	if m == nil {
		return app.SSHConfig{}, errcode.New(errcode.InvalidArgument, "config is required")
	}
	if m.GetPort() > 65535 {
		return app.SSHConfig{}, errcode.New(errcode.SSHInvalidConfig, "port must be between 1 and 65535")
	}
	return app.SSHConfig{
		ID: m.GetId(), Name: m.GetName(), Host: m.GetHost(), Port: int(m.GetPort()), User: m.GetUser(),
		KeyPath: m.GetKeyPath(), ProxyJumpID: m.GetProxyJumpId(),
		Auth:     app.SSHAuth(enumSuffix(m.GetAuth().String(), "SSH_AUTH_")),
		SaveMode: app.SSHSaveMode(enumSuffix(m.GetSaveMode().String(), "SSH_SAVE_MODE_")),
		Scope: app.SSHScope{
			Kind:        app.SSHScopeKind(strings.ToLower(enumSuffix(m.GetScopeKind().String(), "SSH_SCOPE_KIND_"))),
			WorkspaceID: m.GetWorkspaceId(),
		},
	}, nil
}

// enumSuffix turns a proto enum name such as SSH_AUTH_KEY_FILE into the
// domain value KEY_FILE. UNSPECIFIED becomes empty, which the domain refuses.
func enumSuffix(name, prefix string) string {
	v := strings.TrimPrefix(name, prefix)
	if v == "UNSPECIFIED" {
		return ""
	}
	return v
}

func sshAuthToProto(a app.SSHAuth) sshv1.SshAuth {
	return sshv1.SshAuth(sshv1.SshAuth_value["SSH_AUTH_"+string(a)])
}

func sshSaveModeToProto(m app.SSHSaveMode) sshv1.SshSaveMode {
	return sshv1.SshSaveMode(sshv1.SshSaveMode_value["SSH_SAVE_MODE_"+string(m)])
}

func sshScopeToProto(k app.SSHScopeKind) sshv1.SshScopeKind {
	return sshv1.SshScopeKind(sshv1.SshScopeKind_value["SSH_SCOPE_KIND_"+strings.ToUpper(string(k))])
}

var _ sshv1connect.SshConfigServiceHandler = (*sshHandler)(nil)
