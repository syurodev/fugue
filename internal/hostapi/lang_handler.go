package hostapi

import (
	"context"
	"log/slog"
	"net/http"
	"slices"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	langv1 "github.com/syurodev/fugue/pkg/pb/fugue/lang/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/lang/v1/langv1connect"
)

// langHandler maps fugue.lang.v1 onto the app LangService (file editor §5.3).
// Only the app's client kind passes; every other local kind and the session
// principal are denied before a request reaches the service.
type langHandler struct{ backend app.Backend }

func (h *langHandler) auth(ctx context.Context) (app.LangBackend, string, error) {
	st, err := connectionState(ctx)
	if err == nil {
		err = requireHelloed(ctx)
	}
	if err != nil {
		return nil, "", toConnectError(ctx, h.backend, err)
	}
	principal := string(st.principal())
	svc, ok := h.backend.(app.LangBackend)
	switch {
	case !app.IsAppPrincipal(principal):
		err = errcode.New(errcode.PermissionDenied, "only the app client may use language servers")
	case !ok:
		err = errcode.New(errcode.Unavailable, "the language server service is unavailable")
	default:
		return svc, principal, nil
	}
	return nil, "", toConnectError(ctx, h.backend, err)
}

// fail answers a failed call. The codes the File tab turns into its own wording stay quiet; any other failure is
// logged with its code and the RPC (never a path or text), so a generic "not available" in the UI can be traced.
func (h *langHandler) fail(ctx context.Context, rpc string, err error) error {
	if code := errcode.CodeOf(err); !slices.Contains([]errcode.Code{errcode.LangConsentRequired, errcode.LangNoServer, errcode.LangTimeout, errcode.LangServerFailed}, code) {
		slog.WarnContext(ctx, "language service call failed", "rpc", rpc, "error_code", string(code))
	}
	return toConnectError(ctx, h.backend, err)
}

func (h *langHandler) ListLanguageServers(ctx context.Context, req *connect.Request[langv1.ListLanguageServersRequest]) (*connect.Response[langv1.ListLanguageServersResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	servers, err := svc.ListLanguageServers(ctx, principal, req.Msg.GetWorkspaceId())
	if err != nil {
		return nil, h.fail(ctx, "ListLanguageServers", err)
	}
	out := &langv1.ListLanguageServersResponse{Servers: make([]*langv1.LanguageServer, 0, len(servers))}
	for _, s := range servers {
		out.Servers = append(out.Servers, &langv1.LanguageServer{Language: s.Language, Server: s.Server, Installed: s.Installed, State: s.State, Consent: s.Consent})
	}
	return connect.NewResponse(out), nil
}

func (h *langHandler) SetLanguageConsent(ctx context.Context, req *connect.Request[langv1.SetLanguageConsentRequest]) (*connect.Response[langv1.SetLanguageConsentResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	if req.Msg.GetCommandId() == "" {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "command_id is required"))
	}
	if err := svc.SetLanguageConsent(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetAllowed()); err != nil {
		return nil, h.fail(ctx, "SetLanguageConsent", err)
	}
	return connect.NewResponse(&langv1.SetLanguageConsentResponse{}), nil
}

// SyncDocument passes the buffer text on; it is never logged.
func (h *langHandler) SyncDocument(ctx context.Context, req *connect.Request[langv1.SyncDocumentRequest]) (*connect.Response[langv1.SyncDocumentResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	ref := app.LangDocRef{WorkspaceID: m.GetWorkspaceId(), RootName: m.GetRootName(), Path: m.GetPath()}
	if err := svc.SyncDocument(ctx, principal, ref, m.GetVersion(), m.GetContent(), m.GetClosed()); err != nil {
		return nil, h.fail(ctx, "SyncDocument", err)
	}
	return connect.NewResponse(&langv1.SyncDocumentResponse{}), nil
}

func (h *langHandler) GoToDefinition(ctx context.Context, req *connect.Request[langv1.GoToDefinitionRequest]) (*connect.Response[langv1.GoToDefinitionResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	ref := app.LangDocRef{WorkspaceID: m.GetWorkspaceId(), RootName: m.GetRootName(), Path: m.GetPath()}
	locs, err := svc.GoToDefinition(ctx, principal, ref, int(m.GetLine()), int(m.GetCharacter()))
	if err != nil {
		return nil, h.fail(ctx, "GoToDefinition", err)
	}
	out := &langv1.GoToDefinitionResponse{Locations: make([]*langv1.DefinitionLocation, 0, len(locs))}
	for _, l := range locs {
		out.Locations = append(out.Locations, &langv1.DefinitionLocation{
			InsideRoot: l.InsideRoot, RootName: l.RootName, Path: l.Path, AbsolutePath: l.AbsolutePath,
			Line: clampInt32(l.Line), Character: clampInt32(l.Character),
		})
	}
	return connect.NewResponse(out), nil
}

func newLangHandler(backend app.Backend) (string, http.Handler) {
	return langv1connect.NewLangServiceHandler(&langHandler{backend: backend}, connect.WithReadMaxBytes(app.LangRequestMaxBytes))
}
