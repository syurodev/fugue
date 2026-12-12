package sshconn

import (
	"context"
	"strconv"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Duplicate copies a configuration under a new id. The copy has no secret and
// no trusted host keys: neither follows a copy. An empty name derives a free
// "<name> (copy)".
func (s *Service) Duplicate(ctx context.Context, id, workspaceID, name string) (Config, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return Config{}, err
	}
	if name != "" {
		if err := ValidateName(name); err != nil {
			return Config{}, err
		}
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return Config{}, errcode.Wrap(errcode.Internal, "begin duplicate ssh configuration", err)
	}
	defer s.rollback(ctx, tx)
	r, err := loadVisible(ctx, tx, id, workspaceID)
	if err != nil {
		return Config{}, err
	}
	src, _, err := s.open(&r)
	if err != nil {
		return Config{}, err
	}
	c := src
	c.TrustedHostKeys, c.HasSecret = nil, false
	if c.Name, err = s.copyName(ctx, tx, &src, name); err != nil {
		return Config{}, err
	}
	if err := s.prepareNew(ctx, tx, &c); err != nil {
		return Config{}, err
	}
	if err := s.insert(ctx, tx, &c, &body{
		Host: c.Host, Port: c.Port, User: c.User, Auth: c.Auth, KeyPath: c.KeyPath, SaveMode: c.SaveMode,
	}); err != nil {
		return Config{}, err
	}
	if err := tx.Commit(); err != nil {
		return Config{}, errcode.Wrap(errcode.Internal, "commit duplicate ssh configuration", err)
	}
	return c, nil
}

// copyName returns the requested name or the first free "<name> (copy)",
// "<name> (copy 2)" and so on, trimmed to fit the name limit.
func (s *Service) copyName(ctx context.Context, q queryer, src *Config, requested string) (string, error) {
	if requested != "" {
		taken, err := nameTaken(ctx, q, src.Scope, requested, "")
		if err != nil {
			return "", err
		}
		if taken {
			return "", errcode.New(errcode.SSHNameTaken, "another configuration in this scope already uses this name")
		}
		return requested, nil
	}
	for n := 1; n <= MaxConfigs+1; n++ {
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
	return "", errcode.New(errcode.SSHNameTaken, "no free copy name")
}

func trimRunes(s string, n int) string {
	if utf8.RuneCountInString(s) <= n {
		return s
	}
	r := []rune(s)
	return string(r[:n])
}
