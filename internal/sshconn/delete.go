package sshconn

import (
	"context"
	"database/sql"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Delete removes a configuration. When it has users and confirm is false it
// is kept and the users the caller may see are returned, with a count of the
// ones it may not. A confirmed delete clears the jump of every configuration
// that named it, in any scope, so none is left pointing at nothing.
func (s *Service) Delete(ctx context.Context, id, workspaceID string, confirm bool) (DeleteResult, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return DeleteResult{}, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if _, err := loadVisible(ctx, s.db, id, workspaceID); err != nil {
		return DeleteResult{}, err
	}
	// Outside any transaction: the usage source may use the same database.
	external, hidden, err := s.externalUsers(ctx, id, workspaceID)
	if err != nil {
		return DeleteResult{}, err
	}
	return s.deleteInTx(ctx, id, workspaceID, confirm, external, hidden)
}

// deleteInTx does the database part of Delete in one transaction. No call to
// another component may happen in here.
func (s *Service) deleteInTx(ctx context.Context, id, workspaceID string, confirm bool, external []User, hidden int) (DeleteResult, error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return DeleteResult{}, errcode.Wrap(errcode.Internal, "begin delete ssh configuration", err)
	}
	defer s.rollback(ctx, tx)
	r, err := loadVisible(ctx, tx, id, workspaceID)
	if err != nil {
		return DeleteResult{}, err
	}
	_, b, err := s.open(&r)
	if err != nil {
		return DeleteResult{}, err
	}
	referrers, err := s.jumpReferrers(ctx, tx, id)
	if err != nil {
		return DeleteResult{}, err
	}
	users, hiddenJumps := splitReferrers(referrers, workspaceID)
	users, hidden = append(users, external...), hidden+hiddenJumps
	if len(users)+hidden > 0 && !confirm {
		return DeleteResult{Users: users, HiddenUsers: hidden}, nil
	}
	if err := s.clearJumps(ctx, tx, referrers); err != nil {
		return DeleteResult{}, err
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM ssh_configs WHERE config_id = ?`, id); err != nil {
		return DeleteResult{}, errcode.Wrap(errcode.Internal, "delete ssh configuration", err)
	}
	if err := tx.Commit(); err != nil {
		return DeleteResult{}, errcode.Wrap(errcode.Internal, "commit delete ssh configuration", err)
	}
	s.dropMemory(id)
	// A client made from the deleted configuration, or through it as a jump,
	// must not outlive it.
	s.tunnels.stopUsing(id)
	if b.SecretRef != "" {
		s.deleteSecret(ctx, b.SecretRef)
	}
	return DeleteResult{Deleted: true, Users: users, HiddenUsers: hidden}, nil
}

// externalUsers asks the usage source, if any, who else uses id.
func (s *Service) externalUsers(ctx context.Context, id, workspaceID string) ([]User, int, error) {
	if s.usage == nil {
		return nil, 0, nil
	}
	users, hidden, err := s.usage.ConfigUsers(ctx, id, workspaceID)
	if err != nil {
		return nil, 0, errcode.Wrap(errcode.CodeOf(err), "list ssh configuration users", err)
	}
	return users, hidden, nil
}

// clearJumps removes the jump from each row and reseals it, so the sealed copy
// of the reference stays equal to the column.
func (s *Service) clearJumps(ctx context.Context, tx *sql.Tx, rows []row) error {
	now := s.clk.Now().UTC()
	for i := range rows {
		c, b, err := s.open(&rows[i])
		if err != nil {
			return err
		}
		c.ProxyJumpID, c.UpdatedAt = "", now
		if err := s.update(ctx, tx, &c, &b); err != nil {
			return err
		}
	}
	return nil
}

// splitReferrers returns the referrers the caller may see as users and counts
// the rest.
func splitReferrers(rows []row, workspaceID string) ([]User, int) {
	var users []User
	hidden := 0
	for i := range rows {
		if visibleIn(rows[i].scopeKind, rows[i].scopeID, workspaceID) {
			users = append(users, User{Kind: UserKindSSHConfig, ID: rows[i].id, Name: rows[i].name})
		} else {
			hidden++
		}
	}
	return users, hidden
}
