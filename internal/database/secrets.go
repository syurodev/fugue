package database

import (
	"bytes"
	"context"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vault"
)

const (
	// providedTTL is how long a password from ProvideSecret waits for a
	// connection attempt before it is dropped.
	providedTTL = 2 * time.Minute
	// pendingTTL is how long the password of a parsed URL waits for the Save or
	// Test that follows it.
	pendingTTL = 5 * time.Minute
	// maxPending and maxProvided bound the secrets held only in memory.
	maxPending  = 8
	maxProvided = 64
)

// secretKind names one of the two secrets of a connection.
type secretKind string

const (
	kindPassword    secretKind = "password"
	kindKeyPassword secretKind = "keypass"
)

type memKey struct {
	id   string
	kind secretKind
}

type timedSecret struct {
	value []byte
	at    time.Time
}

func secretName(id string, kind secretKind) string { return "database." + id + "." + string(kind) }

// refOf returns the secret store reference a body holds for kind.
func refOf(b *body, kind secretKind) string {
	if kind == kindKeyPassword {
		return b.KeyPasswordRef
	}
	return b.PasswordRef
}

// clearSecrets zeroes every secret the service holds only in memory: the
// UNTIL_RESTART ones, the provided ones and the parsed URL passwords.
func (s *Service) clearSecrets() {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	for k, v := range s.memory {
		clear(v)
		delete(s.memory, k)
	}
	for k, p := range s.provided {
		clear(p.value)
		delete(s.provided, k)
	}
	for k, p := range s.pending {
		clear(p.value)
		delete(s.pending, k)
	}
}

func (s *Service) dropMemory(id string, kind secretKind) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	k := memKey{id, kind}
	clear(s.memory[k])
	delete(s.memory, k)
}

// dropAllFor forgets everything held in memory for a connection.
func (s *Service) dropAllFor(id string) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	for _, kind := range []secretKind{kindPassword, kindKeyPassword} {
		k := memKey{id, kind}
		clear(s.memory[k])
		delete(s.memory, k)
		clear(s.provided[k].value)
		delete(s.provided, k)
	}
}

// setMemory keeps a copy of value. If the vault changed state since snap was
// taken the copy is dropped again, so no secret outlives a lock.
func (s *Service) setMemory(id string, kind secretKind, value []byte, snap vault.Snapshot) {
	s.memMu.Lock()
	k := memKey{id, kind}
	clear(s.memory[k])
	s.memory[k] = bytes.Clone(value)
	s.memMu.Unlock()
	if s.vault.Snapshot() != snap {
		s.dropMemory(id, kind)
	}
}

// hasSecrets reports which secrets a connection has, by where its save mode
// keeps them.
func (s *Service) hasSecrets(c *Connection, b *body) (password, keyPassword bool) {
	switch c.SaveMode {
	case SaveForever:
		return b.PasswordRef != "", b.KeyPasswordRef != ""
	case SaveUntilRestart:
		s.memMu.Lock()
		defer s.memMu.Unlock()
		_, password = s.memory[memKey{c.ID, kindPassword}]
		_, keyPassword = s.memory[memKey{c.ID, kindKeyPassword}]
		return password, keyPassword
	case SaveNever:
		return false, false
	}
	return false, false
}

// secretPlan is what Save decides about one secret before it writes anything.
type secretPlan struct {
	put        []byte // write to the secret store
	memory     []byte // keep in RAM
	dropMemory bool
	deleteRef  string // stored secret to remove after the commit
	ref        string // reference to record
}

// planSecret decides where one secret goes. unwanted is true when the
// connection takes no such secret at all (auth none, or no client key).
func planSecret(c *Connection, secret []byte, clearIt, unwanted bool, prevRef string) (secretPlan, error) {
	if len(secret) > MaxSecretBytes {
		return secretPlan{}, invalid("a secret must be at most 4096 bytes")
	}
	if len(secret) > 0 && clearIt {
		return secretPlan{}, invalid("a secret and its clear flag cannot be combined")
	}
	if len(secret) > 0 && unwanted {
		return secretPlan{}, invalid("this connection takes no such secret")
	}
	p := secretPlan{ref: prevRef}
	switch {
	case clearIt || unwanted || c.SaveMode == SaveNever:
		p.deleteRef, p.ref, p.dropMemory = prevRef, "", true
	case c.SaveMode == SaveUntilRestart:
		p.deleteRef, p.ref = prevRef, ""
		p.memory = secret
	default:
		p.dropMemory = true
		p.put = secret
	}
	return p, nil
}

// ProvideSecret hands the password or key password of a save_mode NEVER
// connection to its next connection attempt. The host keeps it in memory for
// two minutes at most, and a lock drops it at once.
func (s *Service) ProvideSecret(ctx context.Context, id, workspaceID string, in Secrets) error {
	pw, kp := []byte(in.Password.Reveal()), []byte(in.KeyPassword.Reveal())
	defer clear(pw)
	defer clear(kp)
	if len(pw)+len(kp) == 0 || len(pw) > MaxSecretBytes || len(kp) > MaxSecretBytes {
		return invalid("a secret must be between 1 and 4096 bytes")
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
	if c.SaveMode != SaveNever || c.Auth == AuthNone {
		return invalid("only a connection with save_mode NEVER takes a provided secret")
	}
	s.keepProvided(id, kindPassword, pw)
	s.keepProvided(id, kindKeyPassword, kp)
	// A lock since the check must not leave the secret behind.
	if s.vault.Snapshot() != snap {
		s.clearSecrets()
		return errcode.New(errcode.FailedPrecondition, "vault is locked")
	}
	return nil
}

// keepProvided holds a copy of a secret the user provided, oldest evicted first
// once maxProvided are held. An empty value is not kept.
func (s *Service) keepProvided(id string, kind secretKind, value []byte) {
	if len(value) == 0 {
		return
	}
	s.memMu.Lock()
	defer s.memMu.Unlock()
	k := memKey{id, kind}
	clear(s.provided[k].value)
	if _, ok := s.provided[k]; !ok && len(s.provided) >= maxProvided {
		s.evictOldestLocked(s.provided)
	}
	s.provided[k] = timedSecret{value: bytes.Clone(value), at: s.clk.Now()}
}

// evictOldestLocked drops the oldest entry of m. The caller holds memMu.
func (s *Service) evictOldestLocked(m map[memKey]timedSecret) {
	var oldest memKey
	var at time.Time
	first := true
	for k, v := range m {
		if first || v.at.Before(at) {
			oldest, at, first = k, v.at, false
		}
	}
	clear(m[oldest].value)
	delete(m, oldest)
}

// takeProvided removes and returns the provided secret, or nil when none is
// waiting or it is older than providedTTL. The caller zeroes it.
func (s *Service) takeProvided(id string, kind secretKind) []byte {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	k := memKey{id, kind}
	p, ok := s.provided[k]
	if !ok {
		return nil
	}
	delete(s.provided, k)
	if s.clk.Now().Sub(p.at) > providedTTL {
		clear(p.value)
		return nil
	}
	return p.value
}

// resolveSecret returns one secret of a stored connection from where its save
// mode keeps it, or nil. The caller zeroes it. It is called with no transaction
// open: the secret store opens its own.
func (s *Service) resolveSecret(ctx context.Context, c *Connection, b *body, kind secretKind) ([]byte, error) {
	switch c.SaveMode {
	case SaveForever:
		ref := refOf(b, kind)
		if ref == "" {
			return nil, nil
		}
		v, err := s.secrets.ReadSecret(ctx, ref)
		if err != nil {
			// Only the code: the cause is another package's text.
			return nil, errcode.New(errcode.CodeOf(err), "read database secret failed")
		}
		return v, nil
	case SaveUntilRestart:
		s.memMu.Lock()
		defer s.memMu.Unlock()
		return bytes.Clone(s.memory[memKey{c.ID, kind}]), nil
	case SaveNever:
		return s.takeProvided(c.ID, kind), nil
	}
	return nil, nil
}

// pendingSecret is the password of a parsed URL with the endpoint it was parsed
// for: it is released only to a Save or Test of that same host and port.
type pendingSecret struct {
	value []byte
	at    time.Time
	host  string
	port  int
	// sslMode is the mode the URL asked for; empty when it said nothing.
	sslMode SSLMode
}

// keepPending stores the password of a parsed URL and returns its handle.
func (s *Service) keepPending(value []byte, host string, port int, sslMode SSLMode) (string, error) {
	id, err := s.ids.NewID()
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "generate pending id", err)
	}
	s.memMu.Lock()
	defer s.memMu.Unlock()
	now := s.clk.Now()
	for k, p := range s.pending {
		if now.Sub(p.at) > pendingTTL {
			clear(p.value)
			delete(s.pending, k)
		}
	}
	if len(s.pending) >= maxPending {
		var oldest string
		var at time.Time
		for k, p := range s.pending {
			if oldest == "" || p.at.Before(at) {
				oldest, at = k, p.at
			}
		}
		clear(s.pending[oldest].value)
		delete(s.pending, oldest)
	}
	s.pending[id] = pendingSecret{value: bytes.Clone(value), at: now, host: host, port: port, sslMode: sslMode}
	return id, nil
}

// peekPending returns a copy of the password held for id, or nil when it is
// unknown or expired. A password parsed for another endpoint than c (host,
// port), for a weaker SSL mode than the URL asked for, or for a connection that
// adds an SSH tunnel the URL did not name, is refused, never released. The
// caller zeroes the copy.
func (s *Service) peekPending(id string, c *Connection) ([]byte, error) {
	if id == "" {
		return nil, nil
	}
	s.memMu.Lock()
	defer s.memMu.Unlock()
	p, ok := s.pending[id]
	if !ok {
		return nil, nil
	}
	if s.clk.Now().Sub(p.at) > pendingTTL {
		clear(p.value)
		delete(s.pending, id)
		return nil, nil
	}
	if p.host != c.Host || p.port != c.Port || c.SSHConfigID != "" ||
		(p.sslMode != "" && sslRank(c.SSL.Mode) < sslRank(p.sslMode)) {
		return nil, invalid("the password of the parsed URL belongs to another endpoint, a weaker SSL mode or a tunnel it did not name")
	}
	return bytes.Clone(p.value), nil
}

func (s *Service) dropPending(id string) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	clear(s.pending[id].value)
	delete(s.pending, id)
}
