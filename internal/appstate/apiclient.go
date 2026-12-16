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
