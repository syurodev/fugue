package sshconn

import (
	"bytes"
	"context"
	"slices"
	"time"

	"github.com/syurodev/fugue/internal/platform/supervise"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// providedTTL is how long a secret from ProvideSecret waits for a connection
// attempt before it is dropped.
const providedTTL = 2 * time.Minute

type providedSecret struct {
	value []byte
	at    time.Time
	// expiry clears the entry when its time is up; it is stopped with the entry.
	expiry *supervise.Task
}

func (s *Service) clearProvided() {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	for id, p := range s.provided {
		clear(p.value)
		p.expiry.Stop()
		delete(s.provided, id)
	}
}

// TrustHostKey records fingerprint as trusted for the configuration. It never
// writes known_hosts or ~/.ssh/config (SSH-05). Trusting is a deliberate act:
// it is the only way past host_key_unknown and host_key_changed.
func (s *Service) TrustHostKey(ctx context.Context, id, workspaceID, fingerprint string) (Config, error) {
	if !validFingerprint(fingerprint) {
		return Config{}, invalid("fingerprint must be a SHA256 host key fingerprint")
	}
	snap, err := s.requireUnlocked()
	if err != nil {
		return Config{}, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	c, err := s.trust(ctx, id, workspaceID, fingerprint)
	if err != nil {
		return Config{}, err
	}
	if s.vault.Snapshot() != snap {
		return Config{}, errcode.New(errcode.FailedPrecondition, "vault is locked")
	}
	return c, nil
}

func (s *Service) trust(ctx context.Context, id, workspaceID, fingerprint string) (Config, error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return Config{}, errcode.Wrap(errcode.Internal, "begin trust ssh host key", err)
	}
	defer s.rollback(ctx, tx)
	r, err := loadVisible(ctx, tx, id, workspaceID)
	if err != nil {
		return Config{}, err
	}
	c, b, err := s.open(&r)
	if err != nil {
		return Config{}, err
	}
	if !slices.Contains(b.TrustedHostKeys, fingerprint) {
		if len(b.TrustedHostKeys) >= maxTrustedHostKeys {
			return Config{}, invalid("the configuration already trusts the maximum number of host keys")
		}
		b.TrustedHostKeys = append(b.TrustedHostKeys, fingerprint)
		c.UpdatedAt = s.clk.Now().UTC()
		if err := s.update(ctx, tx, &c, &b); err != nil {
			return Config{}, err
		}
	}
	if err := tx.Commit(); err != nil {
		return Config{}, errcode.Wrap(errcode.Internal, "commit trust ssh host key", err)
	}
	c.TrustedHostKeys = b.TrustedHostKeys
	return c, nil
}

// ProvideSecret hands the passphrase or password of a save_mode NEVER
// configuration to the next connection attempt. The host keeps it in memory
// for two minutes at most, and a lock drops it at once.
func (s *Service) ProvideSecret(ctx context.Context, id, workspaceID string, secret redact.Secret) error {
	value := []byte(secret.Reveal())
	defer clear(value)
	if len(value) == 0 || len(value) > MaxSecretBytes {
		return invalid("secret must be between 1 and 4096 bytes")
	}
	snap, err := s.requireUnlocked()
	if err != nil {
		return err
	}
	r, err := loadVisible(ctx, s.db, id, workspaceID)
	if err != nil {
		return err
	}
	c, _, err := s.open(&r)
	if err != nil {
		return err
	}
	if c.SaveMode != SaveNever || c.Auth == AuthAgent {
		return invalid("only a configuration with save_mode NEVER takes a provided secret")
	}
	s.memMu.Lock()
	old := s.provided[id]
	clear(old.value)
	if old.expiry != nil {
		old.expiry.Stop()
	}
	at := s.clk.Now()
	s.provided[id] = providedSecret{value: append([]byte(nil), value...), at: at, expiry: s.expireProvided(id, at)}
	s.memMu.Unlock()
	// A lock since the check must not leave the secret behind.
	if s.vault.Snapshot() != snap {
		s.clearProvided()
		return errcode.New(errcode.FailedPrecondition, "vault is locked")
	}
	return nil
}

// expireProvided starts the task that drops the secret provided at time at
// once providedTTL has passed on the clock, unless it was replaced or taken.
// The caller holds memMu, so the timer exists before anything can advance it.
func (s *Service) expireProvided(id string, at time.Time) *supervise.Task {
	timer := s.clk.NewTimer(providedTTL)
	return s.goTask("sshconn.provided-expiry", func(ctx context.Context) error {
		defer timer.Stop()
		select {
		case <-timer.C():
		case <-ctx.Done():
			return nil
		}
		s.memMu.Lock()
		defer s.memMu.Unlock()
		if p, ok := s.provided[id]; ok && p.at.Equal(at) {
			clear(p.value)
			delete(s.provided, id)
		}
		return nil
	})
}

// takeProvided removes and returns the provided secret of id, or nil when none
// is waiting or it is older than providedTTL. The caller zeroes it.
func (s *Service) takeProvided(id string) []byte {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	p, ok := s.provided[id]
	if !ok {
		return nil
	}
	delete(s.provided, id)
	p.expiry.Stop()
	if s.clk.Now().Sub(p.at) > providedTTL {
		clear(p.value)
		return nil
	}
	return p.value
}

// resolveSecret returns the passphrase or password of a configuration from
// where its save mode keeps it, or nil. The caller zeroes it. It is called with
// no transaction open: the secret store opens its own.
func (s *Service) resolveSecret(ctx context.Context, c *Config, b *body, kept map[string][]byte) ([]byte, error) {
	switch c.SaveMode {
	case SaveForever:
		if b.SecretRef == "" {
			return nil, nil
		}
		v, err := s.secrets.ReadSecret(ctx, b.SecretRef)
		if err != nil {
			// Only the code: the cause is another package's text.
			return nil, errcode.New(errcode.CodeOf(err), "read ssh secret failed")
		}
		return v, nil
	case SaveUntilRestart:
		s.memMu.Lock()
		defer s.memMu.Unlock()
		if v, ok := s.memory[c.ID]; ok {
			return append([]byte(nil), v...), nil
		}
		return nil, nil
	case SaveNever:
		if v := s.takeProvided(c.ID); v != nil {
			// Kept for the life of this attempt's client, so the one automatic
			// reconnect does not ask again; the owner zeroes it.
			clear(kept[c.ID])
			kept[c.ID] = bytes.Clone(v)
			return v, nil
		}
		if v, ok := kept[c.ID]; ok {
			return append([]byte(nil), v...), nil
		}
	}
	return nil, nil
}
