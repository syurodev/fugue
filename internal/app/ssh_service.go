package app

import (
	"context"
	"os"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/errcode"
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
}

// newSSHConfigService composes the sshconn service over the host database, the
// vault and the secret store.
func newSSHConfigService(store *storage.Store, v *vault.Service, secrets *SecretService, deps *HostDeps) (*SSHConfigService, error) {
	env := deps.WorkspaceEnv
	if env == nil {
		env = config.ProcessEnv{}
	}
	home, homeErr := os.UserHomeDir()
	if homeErr != nil {
		home = ""
	}
	localUser, _ := env.Lookup("USER")
	svc, err := sshconn.New(&sshconn.Options{
		DB: store.DB(), Vault: v, Secrets: sshSecretPort{svc: secrets}, Clock: deps.Clock, IDs: deps.IDs,
		Home: home, LocalUser: localUser,
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "create "+sshServiceDisplayName, err)
	}
	return &SSHConfigService{svc: svc}, nil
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
	return out, sshErr("save ssh configuration", err)
}

// Delete removes a configuration, or returns its users when it has any and
// confirm is false.
func (s *SSHConfigService) Delete(ctx context.Context, principal, id, workspaceID string, confirm bool) (SSHDeleteResult, error) {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return SSHDeleteResult{}, err
	}
	out, err := s.svc.Delete(ctx, id, workspaceID, confirm)
	return out, sshErr("delete ssh configuration", err)
}

// Duplicate copies a configuration without its secret.
func (s *SSHConfigService) Duplicate(ctx context.Context, principal, id, workspaceID, name string) (SSHConfig, error) {
	if err := requireSSHAppPrincipal(principal); err != nil {
		return SSHConfig{}, err
	}
	out, err := s.svc.Duplicate(ctx, id, workspaceID, name)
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

func (p sshSecretPort) DeleteSecret(ctx context.Context, secretID string) error {
	if err := p.svc.store.DeleteOwnedSecret(ctx, secretstore.OwnerSSH, secretID); err != nil {
		return sshErr("delete ssh secret", err)
	}
	p.svc.notifyMutated(ctx)
	return nil
}

// OpenSecret returns the stored passphrase or password. Only this port, owned
// by the SSH service, can read an SSH record; callers must clear the result.
func (p sshSecretPort) OpenSecret(ctx context.Context, secretID string) ([]byte, error) {
	val, err := p.svc.store.OpenOwnedSecretValue(ctx, secretstore.OwnerSSH, secretID)
	return val, sshErr("open ssh secret", err)
}

// sshErr keeps the code of err and names the operation.
func sshErr(op string, err error) error {
	if err == nil {
		return nil
	}
	return errcode.Wrap(errcode.CodeOf(err), op, err)
}
