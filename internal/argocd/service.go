package argocd

import (
	"context"
	"crypto/x509"
	"database/sql"
	"errors"
	"log/slog"
	"sync"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/vault"
)

// SecretPort stores a password or token in the secret store. The app composes it
// over the secret store; argocd never lists secrets.
type SecretPort interface {
	// PutSecret writes value under name in scope and returns the secret id.
	// Writing an existing name updates it.
	PutSecret(ctx context.Context, scope Scope, name string, value []byte) (string, error)
	// DeleteSecret removes the secret with that id.
	DeleteSecret(ctx context.Context, secretID string) error
	// ReadSecret returns the value of the secret with that id. The caller zeroes
	// it. It is called only with no transaction open.
	ReadSecret(ctx context.Context, secretID string) ([]byte, error)
}

// Options are the dependencies of a Service.
type Options struct {
	DB      *sql.DB
	Vault   *vault.Service
	Secrets SecretPort
	Clock   clock.Clock
	IDs     ids.Generator
	// Logger receives warnings and debug lines; nil uses slog.Default. It is only
	// ever given error codes and names, never a value or a header.
	Logger *slog.Logger
	// RootCAs replaces the system roots when verifying a server; nil keeps them.
	RootCAs *x509.CertPool
}

// Service is the single write path for profiles and the owner of their
// sessions.
type Service struct {
	db      *sql.DB
	vault   *vault.Service
	secrets SecretPort
	clk     clock.Clock
	ids     ids.Generator
	log     *slog.Logger
	roots   *x509.CertPool
	red     *Redactor

	// mu serializes profile mutations; it is never held while the lock guard runs.
	mu sync.Mutex
	// memMu guards everything below. It is held only for map operations and never
	// while calling the vault, the secret store or a server.
	memMu sync.Mutex
	// memory holds the UNTIL_RESTART secrets by profile id.
	memory map[string][]byte
	// provided holds the secrets ProvideSecret supplied for NEVER profiles, until
	// the next Connect takes them.
	provided map[string][]byte
	sessions map[string]*session
	inflight map[uint64]inflightCall
	seq      uint64

	unregisterGuard func()
	// afterLoad is a test seam: Connect calls it right after loading the profile.
	afterLoad func()
	// beforeSecret is a test seam: Connect calls it before reading the secret.
	beforeSecret func()
}

// New builds the service and registers the vault lock guard that wipes tokens
// and secrets held in RAM (§5.2).
func New(opts *Options) (*Service, error) {
	if opts == nil || opts.DB == nil || opts.Vault == nil || opts.Secrets == nil || opts.IDs == nil {
		return nil, errcode.New(errcode.InvalidArgument, "argocd service dependencies are required")
	}
	clk := opts.Clock
	if clk == nil {
		clk = clock.Real{}
	}
	logger := opts.Logger
	if logger == nil {
		logger = slog.Default()
	}
	s := &Service{
		db: opts.DB, vault: opts.Vault, secrets: opts.Secrets, clk: clk, ids: opts.IDs, log: logger, roots: opts.RootCAs,
		red: NewRedactor(), memory: make(map[string][]byte), provided: make(map[string][]byte),
		sessions: make(map[string]*session), inflight: make(map[uint64]inflightCall),
	}
	s.unregisterGuard = opts.Vault.RegisterLockGuard(func(snap vault.Snapshot) {
		if snap.State != vault.StateUnlocked {
			s.wipe()
		}
	})
	return s, nil
}

// Close removes the lock guard and drops every token and secret held in RAM.
func (s *Service) Close() {
	s.unregisterGuard()
	s.wipe()
}

// Redactor returns the redactor that knows the tokens and passwords this
// service currently holds; the host runs every string from ArgoCD through it.
func (s *Service) Redactor() *Redactor { return s.red }

func (s *Service) hasMemory(id string) bool {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	_, ok := s.memory[id]
	return ok
}

func (s *Service) hasSecret(p *Profile, b *body) bool {
	switch p.SaveMode {
	case SaveForever:
		return b.SecretRef != ""
	case SaveUntilRestart:
		s.memMu.Lock()
		defer s.memMu.Unlock()
		_, ok := s.memory[p.ID]
		return ok
	case SaveNever:
		return false
	}
	return false
}

// requireUnlocked fails closed while the vault is locked and returns the
// snapshot it saw, for checks that the vault stayed as it was.
func (s *Service) requireUnlocked() (vault.Snapshot, error) {
	snap := s.vault.Snapshot()
	if snap.State != vault.StateUnlocked {
		return snap, errcode.New(errcode.FailedPrecondition, "vault is locked")
	}
	return snap, nil
}

// List returns the global profiles and, when workspaceID is set, that
// workspace's. While the vault is locked it returns only id, name, label, group
// and scope.
func (s *Service) List(ctx context.Context, workspaceID string) (Listing, error) {
	rows, err := s.db.QueryContext(ctx,
		`SELECT `+rowColumns+` FROM argocd_profiles
		 WHERE scope_kind = 'global' OR (scope_kind = 'workspace' AND scope_id = ? AND scope_id <> '')
		 ORDER BY scope_kind, profile_group, name, profile_id`, workspaceID)
	if err != nil {
		return Listing{}, errcode.Wrap(errcode.Internal, "list argocd profiles", err)
	}
	defer s.closeRows(ctx, rows)
	locked := s.vault.Snapshot().State != vault.StateUnlocked
	out := Listing{Profiles: []Profile{}, DetailsWithheld: locked}
	for rows.Next() {
		r, scanErr := scanRow(rows)
		if scanErr != nil {
			return Listing{}, scanErr
		}
		if locked {
			out.Profiles = append(out.Profiles, Profile{ID: r.id, Name: r.name, EnvLabel: r.envLabel, Group: r.group, Scope: r.scope()})
			continue
		}
		p, _, openErr := s.open(&r)
		if openErr != nil {
			return Listing{}, openErr
		}
		out.Profiles = append(out.Profiles, p)
	}
	if err := rows.Err(); err != nil {
		return Listing{}, errcode.Wrap(errcode.Internal, "iterate argocd profiles", err)
	}
	return out, nil
}

func (s *Service) closeRows(ctx context.Context, rows *sql.Rows) {
	if err := rows.Close(); err != nil {
		s.log.WarnContext(ctx, "close argocd rows", "error_code", string(errcode.Internal))
	}
}

func (s *Service) rollback(ctx context.Context, tx *sql.Tx) {
	if err := tx.Rollback(); err != nil && !errors.Is(err, sql.ErrTxDone) {
		s.log.WarnContext(ctx, "roll back argocd transaction", "error_code", string(errcode.Internal))
	}
}

// Get returns one profile. A workspace profile of another workspace is reported
// as not found.
func (s *Service) Get(ctx context.Context, id, workspaceID string) (Profile, error) {
	p, _, err := s.load(ctx, id, workspaceID)
	return p, err
}

// load opens a visible profile; it needs the vault unlocked.
func (s *Service) load(ctx context.Context, id, workspaceID string) (Profile, body, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return Profile{}, body{}, err
	}
	r, err := loadVisible(ctx, s.db, id, workspaceID)
	if err != nil {
		return Profile{}, body{}, err
	}
	return s.open(&r)
}

// ProvideSecret hands the password or token of a save_mode NEVER profile to its
// next Connect. It is kept in RAM, once, and wiped by a vault lock.
func (s *Service) ProvideSecret(ctx context.Context, id, workspaceID string, secret redact.Secret) error {
	value := []byte(secret.Reveal())
	defer clear(value)
	if len(value) == 0 || len(value) > MaxSecretBytes {
		return invalid("secret must be 1 to 8192 bytes")
	}
	snap, err := s.requireUnlocked()
	if err != nil {
		return err
	}
	p, _, err := s.load(ctx, id, workspaceID)
	if err != nil {
		return err
	}
	if p.SaveMode != SaveNever {
		return invalid("only a profile with save_mode NEVER takes a provided secret")
	}
	s.memMu.Lock()
	clear(s.provided[id])
	s.provided[id] = append([]byte(nil), value...)
	s.red.Learn(id, kindProvided, secret)
	s.memMu.Unlock()
	// A lock and unlock since the call began changes the snapshot too, and that
	// must drop the secret: the lock guard ran before it was stored.
	if s.vault.Snapshot() != snap {
		s.dropProvided(id)
		return errcode.New(errcode.FailedPrecondition, "vault is locked")
	}
	return nil
}

// ProbeServer asks the public settings and version endpoints what a server
// offers, to suggest an auth mode before a profile exists.
func (s *Service) ProbeServer(ctx context.Context, baseURL string, tlsInsecure bool) (ProbeResult, error) {
	base, err := normalizeBaseURL(baseURL)
	if err != nil {
		return ProbeResult{}, err
	}
	return newClient(base, tlsInsecure, s.roots, s.red, s.log, s.clk).probe(ctx)
}
