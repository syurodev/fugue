package appstate

import (
	"context"
	"database/sql"
	"errors"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// GetAPIActiveEnvironment returns the active API client environment name for
// workspaceID, or "" if none has been selected.
func (s *Store) GetAPIActiveEnvironment(ctx context.Context, workspaceID string) (string, error) {
	if workspaceID == "" {
		return "", errcode.New(errcode.InvalidArgument, "workspace_id is required")
	}
	var name string
	err := s.db.QueryRowContext(ctx,
		`SELECT environment_name FROM apiclient_active_environments WHERE workspace_id = ?`,
		workspaceID,
	).Scan(&name)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	if err != nil {
		return "", readFailed("get the active API environment", err)
	}
	return name, nil
}

// SetAPIActiveEnvironment sets the active API client environment name for
// workspaceID in app state. An empty envName clears the selection.
func (s *Store) SetAPIActiveEnvironment(ctx context.Context, workspaceID, envName string, now time.Time) error {
	if workspaceID == "" {
		return errcode.New(errcode.InvalidArgument, "workspace_id is required")
	}
	if envName == "" {
		if _, err := s.db.ExecContext(ctx,
			`DELETE FROM apiclient_active_environments WHERE workspace_id = ?`,
			workspaceID,
		); err != nil {
			return errcode.Wrap(errcode.Internal, "clear the active API environment", err)
		}
		return nil
	}
	if _, err := s.db.ExecContext(ctx,
		`INSERT INTO apiclient_active_environments (workspace_id, environment_name, updated_at)
		 VALUES (?, ?, ?)
		 ON CONFLICT(workspace_id) DO UPDATE SET
		   environment_name = excluded.environment_name,
		   updated_at = excluded.updated_at`,
		workspaceID, envName, now.UnixMilli(),
	); err != nil {
		return errcode.Wrap(errcode.Internal, "set the active API environment", err)
	}
	return nil
}

// ClearAPIActiveEnvironmentIf clears the active API client environment name for
// workspaceID only when the stored value still equals expected.
func (s *Store) ClearAPIActiveEnvironmentIf(ctx context.Context, workspaceID, expected string) error {
	if workspaceID == "" {
		return errcode.New(errcode.InvalidArgument, "workspace_id is required")
	}
	if _, err := s.db.ExecContext(ctx,
		`DELETE FROM apiclient_active_environments WHERE workspace_id = ? AND environment_name = ?`,
		workspaceID, expected,
	); err != nil {
		return errcode.Wrap(errcode.Internal, "clear the active API environment", err)
	}
	return nil
}

// APISecretBinding is an approved (workspace, root, environment, variable,
// secret_ref, secret_scope) binding stored in app state (api-client.mdx AC-21).
type APISecretBinding struct {
	WorkspaceID     string
	RootName        string
	EnvironmentName string
	VariableName    string
	SecretRef       string
	SecretScope     string
	ApprovedAt      time.Time
}

// ListAPISecretBindings returns all approved secret bindings for workspaceID.
// When rootName or envName is non-empty, results are filtered to match.
func (s *Store) ListAPISecretBindings(ctx context.Context, workspaceID, rootName, envName string) ([]APISecretBinding, error) {
	if workspaceID == "" {
		return nil, errcode.New(errcode.InvalidArgument, "workspace_id is required")
	}
	query := `SELECT workspace_id, root_name, environment_name, variable_name, secret_ref, secret_scope, approved_at
		FROM apiclient_secret_bindings WHERE workspace_id = ?`
	args := []any{workspaceID}
	if rootName != "" {
		query += ` AND root_name = ?`
		args = append(args, rootName)
	}
	if envName != "" {
		query += ` AND environment_name = ?`
		args = append(args, envName)
	}
	query += ` ORDER BY root_name, environment_name, variable_name`
	rows, err := s.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, readFailed("list approved API secret bindings", err)
	}
	defer func() {
		if cerr := rows.Close(); cerr != nil {
			return
		}
	}()
	var out []APISecretBinding
	for rows.Next() {
		var b APISecretBinding
		var ms int64
		if scanErr := rows.Scan(&b.WorkspaceID, &b.RootName, &b.EnvironmentName, &b.VariableName, &b.SecretRef, &b.SecretScope, &ms); scanErr != nil {
			return nil, readFailed("scan approved API secret binding", scanErr)
		}
		b.ApprovedAt = time.UnixMilli(ms).UTC()
		out = append(out, b)
	}
	if iterErr := rows.Err(); iterErr != nil {
		return nil, readFailed("iterate approved API secret bindings", iterErr)
	}
	return out, nil
}

// ApproveAPISecretBinding records user approval for a secret variable binding.
// Changing secret_ref or secret_scope overwrites the prior approval.
func (s *Store) ApproveAPISecretBinding(ctx context.Context, b *APISecretBinding, now time.Time) error {
	if b == nil || b.WorkspaceID == "" || b.EnvironmentName == "" || b.VariableName == "" || b.SecretRef == "" {
		return errcode.New(errcode.InvalidArgument, "workspace_id, environment_name, variable_name and secret_ref are required")
	}
	if _, err := s.db.ExecContext(ctx,
		`INSERT INTO apiclient_secret_bindings (workspace_id, root_name, environment_name, variable_name, secret_ref, secret_scope, approved_at)
		 VALUES (?, ?, ?, ?, ?, ?, ?)
		 ON CONFLICT(workspace_id, root_name, environment_name, variable_name) DO UPDATE SET
		   secret_ref = excluded.secret_ref,
		   secret_scope = excluded.secret_scope,
		   approved_at = excluded.approved_at`,
		b.WorkspaceID, b.RootName, b.EnvironmentName, b.VariableName, b.SecretRef, b.SecretScope, now.UnixMilli(),
	); err != nil {
		return errcode.Wrap(errcode.Internal, "approve API secret binding", err)
	}
	return nil
}

// IsAPISecretBindingApproved reports whether the exact (workspace, root,
// environment, variable, secret_ref, secret_scope) binding is approved in app state.
func (s *Store) IsAPISecretBindingApproved(ctx context.Context, workspaceID, rootName, envName, varName, secretRef, secretScope string) (bool, error) {
	if workspaceID == "" || envName == "" || varName == "" || secretRef == "" {
		return false, nil
	}
	var gotRef, gotScope string
	err := s.db.QueryRowContext(ctx,
		`SELECT secret_ref, secret_scope FROM apiclient_secret_bindings
		 WHERE workspace_id = ? AND root_name = ? AND environment_name = ? AND variable_name = ?`,
		workspaceID, rootName, envName, varName,
	).Scan(&gotRef, &gotScope)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, readFailed("check API secret binding approval", err)
	}
	return gotRef == secretRef && gotScope == secretScope, nil
}
