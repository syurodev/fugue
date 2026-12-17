package app

import (
	"context"

	"github.com/syurodev/fugue/internal/argocd"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/vault"
)

// The ArgoCD types are the argocd types; the transport maps proto to them and
// never sees the store's.
type (
	// ArgoProfile is one ArgoCD server connection.
	ArgoProfile = argocd.Profile
	// ArgoSaveInput is a SaveProfile request.
	ArgoSaveInput = argocd.SaveInput
	// ArgoListing is the result of ListProfiles.
	ArgoListing = argocd.Listing
	// ArgoProbeResult is what ProbeServer learned.
	ArgoProbeResult = argocd.ProbeResult
	// ArgoAuthStatus is the session state of one profile.
	ArgoAuthStatus = argocd.AuthStatus
	// ArgoScope is Global, or a Workspace with its id.
	ArgoScope = argocd.Scope
	// ArgoScopeKind is global or workspace.
	ArgoScopeKind = argocd.ScopeKind
	// ArgoAuthMode is how a profile authenticates.
	ArgoAuthMode = argocd.AuthMode
	// ArgoSaveMode says where a password or token is kept.
	ArgoSaveMode = argocd.SaveMode
	// ArgoAgentAccess is what agent tools may do with a profile.
	ArgoAgentAccess = argocd.AgentAccess
)

const argoRecordNote = "Used by an ArgoCD profile"

// ArgoCDService serves the ArgoCD profiles and sessions behind the ArgoCdService
// Host API (argocd.mdx §7) with app-only principal enforcement.
type ArgoCDService struct {
	svc *argocd.Service
}

// initArgoCD composes the argocd service over the host database, the vault and
// the secret store. A failure closes what was built before it.
func initArgoCD(hp *HostProcess, store *storage.Store, v *vault.Service, sec *SecretService, deps *HostDeps) error {
	svc, err := argocd.New(&argocd.Options{
		DB: store.DB(), Vault: v, Secrets: argoSecretPort{svc: sec}, Clock: deps.Clock, IDs: deps.IDs,
	})
	if err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "create argocd service", err)
	}
	hp.rt.argocdService = &ArgoCDService{svc: svc}
	return nil
}

// Close drops every token and secret the service holds in RAM.
func (s *ArgoCDService) Close() { s.svc.Close() }

// Redactor returns the redactor of the tokens and passwords the service holds.
func (s *ArgoCDService) Redactor() *argocd.Redactor { return s.svc.Redactor() }

func requireArgoAppPrincipal(principal string) error {
	if !IsAppPrincipal(principal) {
		return errcode.New(errcode.PermissionDenied, "only the app client may manage ArgoCD profiles")
	}
	return nil
}

func argoErr(op string, err error) error {
	if err == nil {
		return nil
	}
	return errcode.Wrap(errcode.CodeOf(err), op, err)
}

// ListProfiles returns the global profiles and those of workspaceID.
func (s *ArgoCDService) ListProfiles(ctx context.Context, principal, workspaceID string) (ArgoListing, error) {
	if err := requireArgoAppPrincipal(principal); err != nil {
		return ArgoListing{}, err
	}
	out, err := s.svc.List(ctx, workspaceID)
	return out, argoErr("list argocd profiles", err)
}

// GetProfile returns one profile.
func (s *ArgoCDService) GetProfile(ctx context.Context, principal, id, workspaceID string) (ArgoProfile, error) {
	if err := requireArgoAppPrincipal(principal); err != nil {
		return ArgoProfile{}, err
	}
	out, err := s.svc.Get(ctx, id, workspaceID)
	return out, argoErr("get argocd profile", err)
}

// SaveProfile creates or updates a profile.
func (s *ArgoCDService) SaveProfile(ctx context.Context, principal string, in *ArgoSaveInput) (ArgoProfile, error) {
	if err := requireArgoAppPrincipal(principal); err != nil {
		return ArgoProfile{}, err
	}
	out, err := s.svc.Save(ctx, in)
	return out, argoErr("save argocd profile", err)
}

// DeleteProfile removes a profile with its secret and session.
func (s *ArgoCDService) DeleteProfile(ctx context.Context, principal, id, workspaceID string) error {
	if err := requireArgoAppPrincipal(principal); err != nil {
		return err
	}
	return argoErr("delete argocd profile", s.svc.Delete(ctx, id, workspaceID))
}

// ProvideSecret hands the secret of a save_mode NEVER profile to its next Connect.
func (s *ArgoCDService) ProvideSecret(ctx context.Context, principal, id, workspaceID string, secret redact.Secret) error {
	if err := requireArgoAppPrincipal(principal); err != nil {
		return err
	}
	return argoErr("provide argocd secret", s.svc.ProvideSecret(ctx, id, workspaceID, secret))
}

// ProbeServer reads the public endpoints of a server.
func (s *ArgoCDService) ProbeServer(ctx context.Context, principal, baseURL string, tlsInsecure bool) (ArgoProbeResult, error) {
	if err := requireArgoAppPrincipal(principal); err != nil {
		return ArgoProbeResult{}, err
	}
	out, err := s.svc.ProbeServer(ctx, baseURL, tlsInsecure)
	return out, argoErr("probe argocd server", err)
}

// Connect logs a local or api_token profile in. The Host API sends only the error
// code of a failed Connect, so a client calls GetAuthStatus to show why the
// profile needs the user.
func (s *ArgoCDService) Connect(ctx context.Context, principal, id, workspaceID string) (ArgoAuthStatus, error) {
	if err := requireArgoAppPrincipal(principal); err != nil {
		return ArgoAuthStatus{}, err
	}
	out, err := s.svc.Connect(ctx, id, workspaceID)
	return out, argoErr("connect argocd profile", err)
}

// SignOut ends the session of a profile.
func (s *ArgoCDService) SignOut(ctx context.Context, principal, id, workspaceID string) error {
	if err := requireArgoAppPrincipal(principal); err != nil {
		return err
	}
	return argoErr("sign out argocd profile", s.svc.SignOut(ctx, id, workspaceID))
}

// GetAuthStatus reports the session state of a profile.
func (s *ArgoCDService) GetAuthStatus(ctx context.Context, principal, id, workspaceID string) (ArgoAuthStatus, error) {
	if err := requireArgoAppPrincipal(principal); err != nil {
		return ArgoAuthStatus{}, err
	}
	out, err := s.svc.GetAuthStatus(ctx, id, workspaceID)
	return out, argoErr("get argocd auth status", err)
}

// ArgoCDService returns the ArgoCD service the Host API serves.
func (rt *HostRuntime) ArgoCDService() (*ArgoCDService, error) {
	if rt.argocdService == nil {
		return nil, errcode.New(errcode.Unavailable, "the argocd service is unavailable")
	}
	return rt.argocdService, nil
}

// argoSecretPort adapts the secret service to argocd.SecretPort, so the
// redactor refresh and the secrets topic see the writes and the records stay
// owned by the argocd service.
type argoSecretPort struct{ svc *SecretService }

func (p argoSecretPort) PutSecret(ctx context.Context, scope argocd.Scope, name string, value []byte) (string, error) {
	meta, err := p.svc.store.PutOwnedSecret(ctx, secretstore.OwnerArgoCD, string(scope.Kind), scope.WorkspaceID, name, argoRecordNote, value)
	if err != nil {
		return "", argoErr("store argocd secret", err)
	}
	p.svc.notifyMutated(ctx)
	return meta.SecretID, nil
}

func (p argoSecretPort) ReadSecret(ctx context.Context, secretID string) ([]byte, error) {
	v, err := p.svc.store.OpenOwnedSecretValue(ctx, secretstore.OwnerArgoCD, secretID)
	if err != nil {
		return nil, argoErr("read argocd secret", err)
	}
	return v, nil
}

func (p argoSecretPort) DeleteSecret(ctx context.Context, secretID string) error {
	if err := p.svc.store.DeleteOwnedSecret(ctx, secretstore.OwnerArgoCD, secretID); err != nil {
		return argoErr("delete argocd secret", err)
	}
	p.svc.notifyMutated(ctx)
	return nil
}
