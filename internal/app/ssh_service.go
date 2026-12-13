package app

import (
	"context"
	"os"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/sshconn"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/vault"
)

// The SSH configuration types are the sshconn types; the transport maps proto
// to them and never sees the store's.
type (
	// SSHConfig is one SSH configuration.
	SSHConfig = sshconn.Config
	// SSHSaveInput is a Save request.
	SSHSaveInput = sshconn.SaveInput
	// SSHListing is the result of a List.
	SSHListing = sshconn.Listing
	// SSHDeleteResult is the outcome of a Delete.
	SSHDeleteResult = sshconn.DeleteResult
	// SSHImportResult is the result of reading ~/.ssh/config.
	SSHImportResult = sshconn.ImportResult
	// SSHTestResult is the outcome of an SSH connection test.
	SSHTestResult = sshconn.TestResult
	// SSHStepEvent is the progress of one step of a connection test.
	SSHStepEvent = sshconn.StepEvent
	// SSHScope is Global, or a Workspace with its id.
	SSHScope = sshconn.Scope
	// SSHAuth is the authentication kind of a configuration.
	SSHAuth = sshconn.Auth
	// SSHSaveMode says where a passphrase or password is kept.
	SSHSaveMode = sshconn.SaveMode
	// SSHScopeKind is global or workspace.
	SSHScopeKind = sshconn.ScopeKind
)

const (
	sshRecordNote         = "Used by an SSH configuration"
	sshServiceDisplayName = "ssh configuration service"
)

// SSHConfigService serves the reusable SSH configurations behind the
// SshConfigService Host API (ssh.mdx §8) with app-only principal enforcement.
type SSHConfigService struct {
	svc *sshconn.Service
	hub *EventHub
}

// newSSHConfigService composes the sshconn service over the host database, the
// vault and the secret store.
func newSSHConfigService(store *storage.Store, v *vault.Service, secrets *SecretService, deps *HostDeps,
	goTask func(name string, fn func(context.Context) error) *supervise.Task, usage sshconn.UsageSource,
	hub *EventHub,
) (*SSHConfigService, error) {
	if hub == nil {
		return nil, errcode.New(errcode.InvalidArgument, "the ssh configuration service needs the event hub")
	}
	if err := registerSSHTopic(hub); err != nil {
		return nil, err
	}
	env := deps.WorkspaceEnv
	if env == nil {
		env = config.ProcessEnv{}
	}
	home, homeErr := os.UserHomeDir()
	if homeErr != nil {
		home = ""
	}
	localUser, _ := env.Lookup("USER")
	agentSocket := func() string {
		sock, _ := env.Lookup("SSH_AUTH_SOCK")
		return sock
	}
	svc, err := sshconn.New(&sshconn.Options{
		DB: store.DB(), Vault: v, Secrets: sshSecretPort{svc: secrets}, Usage: usage, Clock: deps.Clock, IDs: deps.IDs,
		Home: home, LocalUser: localUser, Go: goTask, AgentSocket: agentSocket,
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "create "+sshServiceDisplayName, err)
	}
	return &SSHConfigService{svc: svc, hub: hub}, nil
}

// Close drops the UNTIL_RESTART secrets and the vault lock guard.
func (s *SSHConfigService) Close() { s.svc.Close() }

func requireSSHAppPrincipal(principal string) error {
	if !IsAppPrincipal(principal) {
		return errcode.New(errcode.PermissionDenied, "only the app client may manage SSH configurations")
	}
	return nil
}

// List returns the global configurations and those of workspaceID.
func (s *SSHConfigService) List(ctx context.Context, principal, workspaceID string) (SSHListing, error) {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return SSHListing{}, err
	}
	out, err := s.svc.List(ctx, workspaceID)
	return out, sshErr("list ssh configurations", err)
}

// Get returns one configuration.
func (s *SSHConfigService) Get(ctx context.Context, principal, id, workspaceID string) (SSHConfig, error) {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return SSHConfig{}, err
	}
	out, err := s.svc.Get(ctx, id, workspaceID)
	return out, sshErr("get ssh configuration", err)
}

// Save creates or updates a configuration.
func (s *SSHConfigService) Save(ctx context.Context, principal string, in *SSHSaveInput) (SSHConfig, error) {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return SSHConfig{}, err
	}
	out, err := s.svc.Save(ctx, in)
	if err == nil {
		publishSSH(s.hub, EventSSHSaved, out.ID, out.Scope.WorkspaceID)
	}
	return out, sshErr("save ssh configuration", err)
}

// Delete removes a configuration, or returns its users when it has any and
// confirm is false.
func (s *SSHConfigService) Delete(ctx context.Context, principal, id, workspaceID string, confirm bool) (SSHDeleteResult, error) {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return SSHDeleteResult{}, err
	}
	out, err := s.svc.Delete(ctx, id, workspaceID, confirm)
	if err == nil && out.Deleted {
		publishSSH(s.hub, EventSSHDeleted, id, workspaceID)
	}
	return out, sshErr("delete ssh configuration", err)
}

// Duplicate copies a configuration without its secret.
func (s *SSHConfigService) Duplicate(ctx context.Context, principal, id, workspaceID, name string) (SSHConfig, error) {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return SSHConfig{}, err
	}
	out, err := s.svc.Duplicate(ctx, id, workspaceID, name)
	if err == nil {
		publishSSH(s.hub, EventSSHDuplicated, out.ID, out.Scope.WorkspaceID)
	}
	return out, sshErr("duplicate ssh configuration", err)
}

// ImportCandidates reads ~/.ssh/config, read-only.
func (s *SSHConfigService) ImportCandidates(ctx context.Context, principal string) (SSHImportResult, error) {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return SSHImportResult{}, err
	}
	out, err := s.svc.ImportCandidates(ctx)
	return out, sshErr("import ssh candidates", err)
}

// Test connects to a configuration, reports each step to emit and returns the
// result. A failed step is in the result, not an error.
func (s *SSHConfigService) Test(ctx context.Context, principal, id, workspaceID string, emit func(SSHStepEvent)) (SSHTestResult, error) {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return SSHTestResult{}, err
	}
	out, err := s.svc.Test(ctx, id, workspaceID, emit)
	return out, sshErr("test ssh configuration", err)
}

// TrustHostKey records a host key fingerprint as trusted for a configuration.
func (s *SSHConfigService) TrustHostKey(ctx context.Context, principal, id, workspaceID, fingerprint string) (SSHConfig, error) {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return SSHConfig{}, err
	}
	out, err := s.svc.TrustHostKey(ctx, id, workspaceID, fingerprint)
	// Committed before any later vault lock: the event only says "read again",
	// and a locked vault shows the withheld list, which refreshVault re-reads.
	if err == nil {
		publishSSH(s.hub, EventSSHHostTrusted, id, out.Scope.WorkspaceID)
	}
	return out, sshErr("trust ssh host key", err)
}

// ProvideSecret hands the secret of a save_mode NEVER configuration to its
// next connection attempt.
func (s *SSHConfigService) ProvideSecret(ctx context.Context, principal, id, workspaceID string, secret redact.Secret) error {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return err
	}
	return sshErr("provide ssh secret", s.svc.ProvideSecret(ctx, id, workspaceID, secret))
}

// Forward opens a loopback port that forwards to remoteHost:remotePort through
// the SSH client of a configuration. It is the host-internal entry other
// modules (Database) use, so it takes no principal: callers are host code.
func (s *SSHConfigService) Forward(ctx context.Context, configID, workspaceID, remoteHost string, remotePort int) (string, func(), error) {
	addr, release, err := s.svc.Forward(ctx, configID, workspaceID, remoteHost, remotePort)
	return addr, release, sshErr("forward ssh port", err)
}

// SSHConfigService returns the SSH configuration service the Host API serves.
func (rt *HostRuntime) SSHConfigService() (*SSHConfigService, error) {
	if rt.sshService == nil {
		return nil, errcode.New(errcode.Unavailable, "the ssh configuration service is unavailable")
	}
	return rt.sshService, nil
}

// sshSecretPort adapts the secret service to sshconn.SecretPort, so the
// redactor refresh and the secrets topic see the writes.
type sshSecretPort struct{ svc *SecretService }

func (p sshSecretPort) PutSecret(ctx context.Context, scope sshconn.Scope, name string, value []byte) (string, error) {
	meta, err := p.svc.store.PutOwnedSecret(ctx, secretstore.OwnerSSH, string(scope.Kind), scope.WorkspaceID, name, sshRecordNote, value)
	if err != nil {
		return "", sshErr("store ssh secret", err)
	}
	// The redactor must learn the value; the secrets topic must not hear of it.
	p.svc.notifyMutated(ctx)
	return meta.SecretID, nil
}

func (p sshSecretPort) ReadSecret(ctx context.Context, secretID string) ([]byte, error) {
	v, err := p.svc.store.OpenOwnedSecretValue(ctx, secretstore.OwnerSSH, secretID)
	if err != nil {
		return nil, sshErr("read ssh secret", err)
	}
	return v, nil
}

func (p sshSecretPort) DeleteSecret(ctx context.Context, secretID string) error {
	if err := p.svc.store.DeleteOwnedSecret(ctx, secretstore.OwnerSSH, secretID); err != nil {
		return sshErr("delete ssh secret", err)
	}
	p.svc.notifyMutated(ctx)
	return nil
}

// sshErr keeps the code of err and names the operation.
func sshErr(op string, err error) error {
	if err == nil {
		return nil
	}
	return errcode.Wrap(errcode.CodeOf(err), op, err)
}
