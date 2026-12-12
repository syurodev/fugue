package database

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// ListDatabases lists the databases the connection's user can connect to,
// through the connection's pool.
func (s *Service) ListDatabases(ctx context.Context, id, workspaceID string) ([]string, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return nil, err
	}
	lease, err := s.Acquire(ctx, id, workspaceID)
	if err != nil {
		return nil, err
	}
	defer lease.Release()
	qctx, cancel := context.WithTimeout(ctx, ConnectTimeout)
	defer cancel()
	names, err := lease.Handle().ListDatabases(qctx)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "list databases", err)
	}
	return names, nil
}
