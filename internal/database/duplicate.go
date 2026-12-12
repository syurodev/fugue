package database

import (
	"context"
	"strconv"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Duplicate copies a connection under a new id. The copy has no password and no
// key password: neither follows a copy (owner decision 2026-12-13). An empty
// name derives a free "<name> (copy)".
func (s *Service) Duplicate(ctx context.Context, id, workspaceID, name string) (Connection, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return Connection{}, err
	}
	if name != "" {
		if err := ValidateName(name); err != nil {
			return Connection{}, err
		}
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return Connection{}, errcode.Wrap(errcode.Internal, "begin duplicate database connection", err)
	}
	defer s.rollback(ctx, tx)
	r, err := loadVisible(ctx, tx, id, workspaceID)
	if err != nil {
		return Connection{}, err
	}
	src, _, err := s.open(&r)
	if err != nil {
		return Connection{}, err
	}
	c := src
	c.HasPassword, c.HasKeyPassword = false, false
	if c.Name, err = s.copyName(ctx, tx, &src, name); err != nil {
		return Connection{}, err
	}
	if err := s.prepareNew(ctx, tx, &c); err != nil {
		return Connection{}, err
	}
	b := bodyOf(&c, "", "")
	if err := s.insert(ctx, tx, &c, &b); err != nil {
		return Connection{}, err
	}
	if err := tx.Commit(); err != nil {
		return Connection{}, errcode.Wrap(errcode.Internal, "commit duplicate database connection", err)
	}
	return c, nil
}

// copyName returns the requested name or the first free "<name> (copy)",
// "<name> (copy 2)" and so on, trimmed to fit the name limit.
func (s *Service) copyName(ctx context.Context, q queryer, src *Connection, requested string) (string, error) {
	if requested != "" {
		taken, err := nameTaken(ctx, q, src.Scope, requested, "")
		if err != nil {
			return "", err
		}
		if taken {
			return "", errcode.New(errcode.DatabaseNameTaken, "another connection in this scope already uses this name")
		}
		return requested, nil
	}
	for n := 1; n <= MaxConnections+1; n++ {
		suffix := " (copy)"
		if n > 1 {
			suffix = " (copy " + strconv.Itoa(n) + ")"
		}
		cand := trimRunes(src.Name, MaxNameRunes-utf8.RuneCountInString(suffix)) + suffix
		taken, err := nameTaken(ctx, q, src.Scope, cand, "")
		if err != nil {
			return "", err
		}
		if !taken {
			return cand, nil
		}
	}
	return "", errcode.New(errcode.DatabaseNameTaken, "no free copy name")
}

func trimRunes(s string, n int) string {
	if utf8.RuneCountInString(s) <= n {
		return s
	}
	return string([]rune(s)[:n])
}
