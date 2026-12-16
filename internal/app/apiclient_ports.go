package app

import (
	"context"
	"io"

	"github.com/syurodev/fugue/internal/apiclient"
	"github.com/syurodev/fugue/internal/appstate"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/workspace"
)

type apiClientSecretPort struct{ svc *SecretService }

func (p apiClientSecretPort) OpenSecret(ctx context.Context, workspaceID, scope, ref string) (redact.Secret, error) {
	if err := p.svc.RequireUnlocked(); err != nil {
		return redact.Secret{}, errcode.New(errcode.APIClientVaultLocked, "vault is locked")
	}
	for _, sc := range secretSearchScopes(workspaceID, scope) {
		sec, found, err := p.openSecretInScope(ctx, sc[0], sc[1], ref)
		if err != nil {
			return redact.Secret{}, err
		}
		if found {
			return sec, nil
		}
	}
	return redact.Secret{}, errcode.New(errcode.APIClientSecretNotFound, "secret not found")
}

func secretSearchScopes(workspaceID, scope string) [][2]string {
	if scope == secretstore.ScopeGlobal {
		return [][2]string{{secretstore.ScopeGlobal, ""}}
	}
	if scope == secretstore.ScopeWorkspace {
		return [][2]string{{secretstore.ScopeWorkspace, workspaceID}}
	}
	var scopes [][2]string
	if workspaceID != "" {
		scopes = append(scopes, [2]string{secretstore.ScopeWorkspace, workspaceID})
	}
	return append(scopes, [2]string{secretstore.ScopeGlobal, ""})
}

func (p apiClientSecretPort) openSecretInScope(ctx context.Context, scopeKind, scopeID, ref string) (redact.Secret, bool, error) {
	list, err := p.svc.store.ListSecrets(ctx, scopeKind, scopeID)
	if err != nil {
		return redact.Secret{}, false, apiErr("list secrets for api client", err)
	}
	for i := range list {
		if list[i].Name != ref {
			continue
		}
		raw, oerr := p.svc.store.OpenSecretValue(ctx, list[i].SecretID)
		if oerr != nil {
			if errcode.CodeOf(oerr) == errcode.FailedPrecondition {
				return redact.Secret{}, false, errcode.New(errcode.APIClientVaultLocked, "vault is locked")
			}
			return redact.Secret{}, false, errcode.New(errcode.APIClientSecretNotFound, "secret could not be opened")
		}
		sec := redact.NewSecret(string(raw))
		clear(raw)
		return sec, true, nil
	}
	return redact.Secret{}, false, nil
}

type apiClientActiveEnvPort struct {
	store *appstate.Store
	clk   clock.Clock
}

func (p apiClientActiveEnvPort) GetActiveEnvironment(ctx context.Context, workspaceID string) (string, error) {
	name, err := p.store.GetAPIActiveEnvironment(ctx, workspaceID)
	return name, apiErr("get active API environment", err)
}

func (p apiClientActiveEnvPort) SetActiveEnvironment(ctx context.Context, workspaceID, envName string) error {
	clk := p.clk
	if clk == nil {
		clk = clock.Real{}
	}
	return apiErr("set active API environment", p.store.SetAPIActiveEnvironment(ctx, workspaceID, envName, clk.Now().UTC()))
}

func (p apiClientActiveEnvPort) ClearActiveEnvironmentIf(ctx context.Context, workspaceID, expected string) error {
	return apiErr("clear active API environment", p.store.ClearAPIActiveEnvironmentIf(ctx, workspaceID, expected))
}

type apiClientWorkspaceFilePort struct{ ws *workspace.Service }

func (p apiClientWorkspaceFilePort) OpenWorkspaceFile(ctx context.Context, workspaceID, rootName, relPath string, maxBytes int64) (io.ReadCloser, int64, error) {
	rc, size, err := p.ws.OpenWorkspaceFile(ctx, workspaceID, rootName, relPath, maxBytes)
	if err != nil {
		return nil, 0, wrapWorkspaceAPIError(err)
	}
	return rc, size, nil
}

type apiClientSecretBindingPort struct {
	store *appstate.Store
	clk   clock.Clock
}

func (p apiClientSecretBindingPort) ListSecretBindings(ctx context.Context, workspaceID, rootName, envName string) ([]apiclient.SecretBinding, error) {
	rows, err := p.store.ListAPISecretBindings(ctx, workspaceID, rootName, envName)
	if err != nil {
		return nil, apiErr("list API secret bindings", err)
	}
	out := make([]apiclient.SecretBinding, len(rows))
	for i, r := range rows {
		out[i] = apiclient.SecretBinding{
			WorkspaceID:     r.WorkspaceID,
			RootName:        r.RootName,
			EnvironmentName: r.EnvironmentName,
			VariableName:    r.VariableName,
			SecretRef:       r.SecretRef,
			SecretScope:     r.SecretScope,
			ApprovedAt:      r.ApprovedAt,
		}
	}
	return out, nil
}

func (p apiClientSecretBindingPort) ApproveSecretBinding(ctx context.Context, b *apiclient.SecretBinding) error {
	clk := p.clk
	if clk == nil {
		clk = clock.Real{}
	}
	return apiErr("approve API secret binding", p.store.ApproveAPISecretBinding(ctx, &appstate.APISecretBinding{
		WorkspaceID:     b.WorkspaceID,
		RootName:        b.RootName,
		EnvironmentName: b.EnvironmentName,
		VariableName:    b.VariableName,
		SecretRef:       b.SecretRef,
		SecretScope:     b.SecretScope,
	}, clk.Now().UTC()))
}

func (p apiClientSecretBindingPort) IsSecretBindingApproved(ctx context.Context, workspaceID, rootName, envName, varName, secretRef, secretScope string) (bool, error) {
	ok, err := p.store.IsAPISecretBindingApproved(ctx, workspaceID, rootName, envName, varName, secretRef, secretScope)
	return ok, apiErr("check API secret binding approval", err)
}
