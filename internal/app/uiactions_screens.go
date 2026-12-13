package app

import (
	"context"
	"fmt"
	"strconv"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/sshconn"
	"github.com/syurodev/fugue/internal/uiactions"
)

// The screens the first modules register (agent-ui §3.3). The Database
// connection screen is registered by its own module (D1d).
const (
	uiScreenSSHConfig  = "ssh.config"
	uiScreenSecretList = "secrets.list"

	uiFieldScope = "scope"
)

// sshUIScreen is the SSH configuration screen, new or edit. Its fields are the
// ones an agent may prefill: no passphrase, no password (UIA-05), a scope of
// Workspace only and a save mode that never keeps a secret for good (UIA-16).
func sshUIScreen(svc *SSHConfigService) uiactions.Screen {
	return uiactions.Screen{
		ID: uiScreenSSHConfig, Title: "SSH configuration", Module: "ssh", ItemKind: "ssh_config", NeedsVault: true,
		Fields: []uiactions.Field{
			{Name: "name", Type: uiactions.TypeText, MaxBytes: sshconn.MaxNameRunes * 4, Validate: sshconn.ValidateName},
			{Name: "host", Type: uiactions.TypeText, MaxBytes: sshconn.MaxHostBytes, Host: true, Validate: sshconn.ValidateHost},
			{Name: "port", Type: uiactions.TypeInt, Min: 1, Max: 65535},
			{Name: "user", Type: uiactions.TypeText, MaxBytes: sshconn.MaxUserBytes, Validate: sshconn.ValidateUser},
			{Name: "auth", Type: uiactions.TypeEnum, Enum: []string{string(sshconn.AuthKeyFile), string(sshconn.AuthAgent), string(sshconn.AuthPassword)}},
			{Name: "key_path", Type: uiactions.TypePath, MaxBytes: sshconn.MaxKeyPathBytes, Validate: sshconn.ValidateKeyPath},
			{Name: "save_mode", Type: uiactions.TypeEnum, Enum: []string{string(sshconn.SaveNever), string(sshconn.SaveUntilRestart)}},
			{Name: "proxy_jump", Type: uiactions.TypeRef, MaxBytes: sshconn.MaxNameRunes * 4, Resolve: svc.resolveUIJump},
			{Name: uiFieldScope, Type: uiactions.TypeEnum, Enum: []string{"Workspace"}},
		},
		Item:           svc.uiItem,
		DraftValidator: validateSSHDraft,
	}
}

// secretsUIScreen is the secret store screen: open only, no field.
func secretsUIScreen() uiactions.Screen {
	return uiactions.Screen{ID: uiScreenSecretList, Title: "Secrets", Module: "secrets"}
}

// uiItem reads the saved configuration the host validates a draft against. A
// configuration of another workspace and a deleted one are the same answer.
func (s *SSHConfigService) uiItem(ctx context.Context, workspaceID, itemID string) (uiactions.Snapshot, error) {
	c, err := s.svc.Get(ctx, itemID, workspaceID)
	if errcode.CodeOf(err) == errcode.SSHNotFound {
		return nil, uiactions.ErrNotVisible
	}
	if err != nil {
		return nil, sshErr("read the ssh configuration for a ui request", err)
	}
	scope := "Global"
	if c.Scope.Kind == sshconn.ScopeWorkspace {
		scope = "Workspace"
	}
	return uiactions.Snapshot{
		"name": c.Name, "host": c.Host, "port": strconv.Itoa(c.Port), "user": c.User, "auth": string(c.Auth),
		"key_path": c.KeyPath, "save_mode": string(c.SaveMode), uiFieldScope: scope,
	}, nil
}

// resolveUIJump finds the jump by name in the workspace. A name that is not
// found, belongs to nobody visible, names two configurations or names one that
// has a jump itself (SSH-06, one level) all answer the same.
func (s *SSHConfigService) resolveUIJump(ctx context.Context, workspaceID, name string) error {
	listing, err := s.svc.List(ctx, workspaceID)
	if err != nil {
		return sshErr("list ssh configurations for a ui request", err)
	}
	var found *sshconn.Config
	for i := range listing.Configs {
		if listing.Configs[i].Name != name {
			continue
		}
		if found != nil {
			return uiactions.ErrNotResolved
		}
		found = &listing.Configs[i]
	}
	if found == nil || found.ProxyJumpID != "" {
		return uiactions.ErrNotResolved
	}
	return nil
}

// validateSSHDraft is the cross-field rule of the SSH screen: a key path only
// belongs to key file authentication. The effective auth is the draft's, then
// the saved item's; a new form with neither stays open for the user to choose.
func validateSSHDraft(draft map[string]string, saved uiactions.Snapshot) error {
	if _, hasPath := draft["key_path"]; !hasPath {
		return nil
	}
	auth, ok := draft["auth"]
	if !ok {
		auth = saved["auth"]
	}
	if auth != "" && auth != string(sshconn.AuthKeyFile) {
		return fmt.Errorf("key_path: %w", uiactions.InvalidField("key_path"))
	}
	return nil
}
