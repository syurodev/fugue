package sshconn

import (
	"context"
	"database/sql"
	"log/slog"
	"sync"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vault"
)

// SecretPort stores a passphrase or password in the secret store. The app
// composes it over the secret store; sshconn never reads a secret back here.
type SecretPort interface {
	// PutSecret writes value under name in scope and returns the secret id.
	// Writing an existing name updates it.
	PutSecret(ctx context.Context, scope Scope, name string, value []byte) (string, error)
	// DeleteSecret removes the secret with that id.
	DeleteSecret(ctx context.Context, secretID string) error
	// ReadSecret returns the value of the secret with that id. The caller
	// zeroes it. It is called only with no transaction open.
	ReadSecret(ctx context.Context, secretID string) ([]byte, error)
}

// UsageSource lists what uses a configuration besides other configurations,
// for example Database connections. It may be nil.
//
// ConfigUsers is called under the service's mutex and before any transaction
// is open, so an implementation may query the same *sql.DB. It must never be
// called, or call back into the service, from inside a transaction: the host
// database serves one at a time and the call would deadlock.
//
// workspaceID is the caller's workspace. The source returns the users the
// caller may see and the number of others, which are never named.
type UsageSource interface {
	ConfigUsers(ctx context.Context, configID, workspaceID string) (visible []User, hidden int, err error)
}

// Options are the dependencies of a Service.
type Options struct {
	DB      *sql.DB
	Vault   *vault.Service
	Secrets SecretPort
	Usage   UsageSource
	Clock   clock.Clock
	IDs     ids.Generator
	// Logger receives warnings; nil uses slog.Default. It is only ever given
	// error codes, never a value of a configuration or a secret.
	Logger *slog.Logger
	// Home is the user's home directory and LocalUser the local account name;
	// the importer reads <Home>/.ssh/config and expands %d and %u with them.
	Home      string
	LocalUser string
	// Go starts a supervised goroutine on the host's lifetime (the host's
	// goTask); the tunnel manager starts nothing any other way. Required.
	Go func(name string, fn func(context.Context) error) *supervise.Task
	// Net resolves and dials; nil uses the operating system's. Tests use it to
	// fail a step on demand.
	Net Network
	// AgentSocket returns the ssh-agent socket path (SSH_AUTH_SOCK), or empty;
	// nil means no agent. It is a function so the host reads its environment
	// where it may.
	AgentSocket func() string
}

// Service is the single write path for SSH configurations.
type Service struct {
	db      *sql.DB
	vault   *vault.Service
	secrets SecretPort
	usage   UsageSource
	clk     clock.Clock
	ids     ids.Generator
	home    string
	user    string
	log     *slog.Logger
	goTask  func(name string, fn func(context.Context) error) *supervise.Task
	net     Network
	agent   func() string
	tunnels *manager

	// mu serializes mutations; it is never held while the lock guard runs.
	mu sync.Mutex
	// memMu guards memory, the UNTIL_RESTART secrets by config id. It is held
	// only for map operations and never while calling the vault.
	memMu  sync.Mutex
	memory map[string][]byte
	// provided holds the secrets ProvideSecret supplied for NEVER
	// configurations, until the next connection attempt takes them. Guarded by
	// memMu.
	provided map[string]providedSecret
	// tests are the cancel functions of the Tests running now, by sequence
	// number; a lock calls them all. Guarded by memMu.
	tests   map[uint64]context.CancelFunc
	testSeq uint64

	unregisterGuard func()
}

// New builds the service and registers the vault lock guard that drops the
// UNTIL_RESTART secrets (SSH-03).
func New(opts *Options) (*Service, error) {
	if opts == nil || opts.DB == nil || opts.Vault == nil || opts.Secrets == nil || opts.IDs == nil || opts.Go == nil {
		return nil, errcode.New(errcode.InvalidArgument, "ssh configuration service dependencies are required")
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
		log: logger,
		db:  opts.DB, vault: opts.Vault, secrets: opts.Secrets, usage: opts.Usage, clk: clk, ids: opts.IDs,
		home: opts.Home, user: opts.LocalUser, memory: make(map[string][]byte), provided: make(map[string]providedSecret), tests: make(map[uint64]context.CancelFunc),
		goTask: opts.Go, net: opts.Net, agent: opts.AgentSocket,
	}
	if s.net == nil {
		s.net = osNetwork{}
	}
	s.tunnels = newManager(s)
	s.unregisterGuard = opts.Vault.RegisterLockGuard(func(snap vault.Snapshot) {
		if snap.State != vault.StateUnlocked {
			s.clearMemory()
			s.clearProvided()
			s.cancelTests()
			// Every client closes at once on a lock (SSH-10). The guard only
			// cancels: it must not block or do I/O.
			s.tunnels.stopAll()
		}
	})
	return s, nil
}

// Close removes the lock guard, closes every tunnel and drops the
// UNTIL_RESTART and provided secrets.
func (s *Service) Close() {
	s.unregisterGuard()
	s.cancelTests()
	s.tunnels.stopAll()
	s.tunnels.wait()
	s.clearMemory()
	s.clearProvided()
}

func (s *Service) clearMemory() {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	for id, b := range s.memory {
		clear(b)
		delete(s.memory, id)
	}
}

func (s *Service) dropMemory(id string) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	clear(s.memory[id])
	delete(s.memory, id)
}

// setMemory keeps a copy of value for id. If the vault changed state since snap
// was taken the copy is dropped again, so no secret outlives a lock.
func (s *Service) setMemory(id string, value []byte, snap vault.Snapshot) {
	s.memMu.Lock()
	clear(s.memory[id])
	s.memory[id] = append([]byte(nil), value...)
	s.memMu.Unlock()
	// A lock and unlock since the save began changes the snapshot too, and
	// that must drop the secret: the lock guard ran before it was stored.
	if s.vault.Snapshot() != snap {
		s.dropMemory(id)
	}
}

func (s *Service) hasSecret(c *Config, b *body) bool {
	switch c.SaveMode {
	case SaveForever:
		return b.SecretRef != ""
	case SaveUntilRestart:
		s.memMu.Lock()
		defer s.memMu.Unlock()
		_, ok := s.memory[c.ID]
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

// List returns the global configurations and, when workspaceID is set, that
// workspace's. While the vault is locked it returns only id, name and scope.
func (s *Service) List(ctx context.Context, workspaceID string) (Listing, error) {
	rows, err := s.db.QueryContext(ctx,
		`SELECT `+rowColumns+` FROM ssh_configs
		 WHERE scope_kind = 'global' OR (scope_kind = 'workspace' AND scope_id = ? AND scope_id <> '')
		 ORDER BY scope_kind, name, config_id`, workspaceID)
	if err != nil {
		return Listing{}, errcode.Wrap(errcode.Internal, "list ssh configurations", err)
	}
	defer s.closeRows(ctx, rows)
	locked := s.vault.Snapshot().State != vault.StateUnlocked
	out := Listing{Configs: []Config{}, DetailsWithheld: locked}
	for rows.Next() {
		r, scanErr := scanRow(rows)
		if scanErr != nil {
			return Listing{}, errcode.Wrap(errcode.Internal, "scan ssh configuration", scanErr)
		}
		if locked {
			out.Configs = append(out.Configs, Config{ID: r.id, Name: r.name, Scope: r.scope()})
			continue
		}
		c, _, openErr := s.open(&r)
		if openErr != nil {
			return Listing{}, openErr
		}
		out.Configs = append(out.Configs, c)
	}
	if err := rows.Err(); err != nil {
		return Listing{}, errcode.Wrap(errcode.Internal, "iterate ssh configurations", err)
	}
	return out, nil
}

// Get returns one configuration. A workspace configuration of another
// workspace is reported as not found.
func (s *Service) Get(ctx context.Context, id, workspaceID string) (Config, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return Config{}, err
	}
	r, err := loadVisible(ctx, s.db, id, workspaceID)
	if err != nil {
		return Config{}, err
	}
	c, _, err := s.open(&r)
	return c, err
}

// secretPlan is what Save decides about the secret before it writes anything.
type secretPlan struct {
	put        []byte // write to the secret store
	memory     []byte // keep in RAM
	dropMemory bool
	deleteRef  string // stored secret to remove after the commit
	ref        string // secret_ref to record
}

func planSecret(c *Config, in *SaveInput, prev *body, secret []byte) (secretPlan, error) {
	if len(secret) > MaxSecretBytes {
		return secretPlan{}, invalid("secret must be at most 4096 bytes")
	}
	if len(secret) > 0 && in.ClearSecret {
		return secretPlan{}, invalid("secret and clear_secret cannot be combined")
	}
	if len(secret) > 0 && c.Auth == AuthAgent {
		return secretPlan{}, invalid("ssh-agent authentication takes no secret")
	}
	p := secretPlan{ref: prev.SecretRef}
	switch {
	case in.ClearSecret || c.Auth == AuthAgent || c.SaveMode == SaveNever:
		p.deleteRef, p.ref, p.dropMemory = prev.SecretRef, "", true
	case c.SaveMode == SaveUntilRestart:
		p.deleteRef, p.ref = prev.SecretRef, ""
		p.memory = secret
	default:
		p.dropMemory = true
		p.put = secret
	}
	return p, nil
}

func secretName(id string) string { return "ssh." + id }

// Save creates or updates a configuration. The passphrase or password in
// in.Secret is handled by the save mode: FOREVER writes the secret store,
// UNTIL_RESTART keeps it in RAM, NEVER drops it (SSH-03).
func (s *Service) Save(ctx context.Context, in *SaveInput) (Config, error) {
	secret := []byte(in.Secret.Reveal())
	defer clear(secret)
	c := in.Config
	if err := normalize(&c); err != nil {
		return Config{}, err
	}
	snap, err := s.requireUnlocked()
	if err != nil {
		return Config{}, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	isNew := c.ID == ""
	prev, plan, err := s.prepareSave(ctx, &c, isNew, in, secret)
	if err != nil {
		return Config{}, err
	}
	// The secret is written outside any transaction: the secret store opens
	// its own, and the host database serves one at a time.
	if len(plan.put) > 0 {
		ref, putErr := s.secrets.PutSecret(ctx, c.Scope, secretName(c.ID), plan.put)
		if putErr != nil {
			// Only the code: the cause is another package's text and must not
			// travel next to a secret.
			return Config{}, errcode.New(errcode.CodeOf(putErr), "store ssh secret failed")
		}
		plan.ref = ref
	}
	trusted := keepTrusted(&prev, &c)
	b := body{
		Host: c.Host, Port: c.Port, User: c.User, Auth: c.Auth, KeyPath: c.KeyPath, SecretRef: plan.ref,
		SaveMode: c.SaveMode, TrustedHostKeys: trusted,
	}
	if commitErr := s.commitSave(ctx, isNew, &c, &b); commitErr != nil {
		s.discardStored(ctx, &plan, prev.SecretRef)
		return Config{}, commitErr
	}
	s.applyPlan(ctx, c.ID, &plan, snap)
	s.stopStaleClient(c.ID, isNew, &prev, &b, in)
	c.TrustedHostKeys = trusted
	c.HasSecret = s.hasSecret(&c, &b)
	return c, nil
}

// prepareSave runs every check of Save in a read-only transaction: it loads or
// numbers the configuration, then checks the name, the jump and the secret.
func (s *Service) prepareSave(ctx context.Context, c *Config, isNew bool, in *SaveInput, secret []byte) (body, secretPlan, error) {
	tx, err := s.db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return body{}, secretPlan{}, errcode.Wrap(errcode.Internal, "begin save ssh configuration", err)
	}
	defer s.rollback(ctx, tx)
	var prev body
	if isNew {
		err = s.prepareNew(ctx, tx, c)
	} else {
		prev, err = s.prepareUpdate(ctx, tx, c)
	}
	if err != nil {
		return body{}, secretPlan{}, err
	}
	if taken, nameErr := nameTaken(ctx, tx, c.Scope, c.Name, c.ID); nameErr != nil {
		return body{}, secretPlan{}, nameErr
	} else if taken {
		return body{}, secretPlan{}, errcode.New(errcode.SSHNameTaken, "another configuration in this scope already uses this name")
	}
	if jumpErr := checkJump(ctx, tx, c.ID, c.Scope, c.ProxyJumpID); jumpErr != nil {
		return body{}, secretPlan{}, jumpErr
	}
	plan, planErr := planSecret(c, in, &prev, secret)
	return prev, plan, planErr
}

func (s *Service) commitSave(ctx context.Context, isNew bool, c *Config, b *body) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "begin write ssh configuration", err)
	}
	defer s.rollback(ctx, tx)
	if err := s.write(ctx, tx, isNew, c, b); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return errcode.Wrap(errcode.Internal, "commit save ssh configuration", err)
	}
	return nil
}

func (s *Service) write(ctx context.Context, tx *sql.Tx, isNew bool, c *Config, b *body) error {
	if isNew {
		return s.insert(ctx, tx, c, b)
	}
	return s.update(ctx, tx, c, b)
}

// prepareNew assigns the id and timestamps of a new configuration.
func (s *Service) prepareNew(ctx context.Context, tx *sql.Tx, c *Config) error {
	n, err := countInScope(ctx, tx, c.Scope)
	if err != nil {
		return err
	}
	if n >= MaxConfigs {
		return invalid("the scope already holds the maximum number of configurations")
	}
	id, err := s.ids.NewID()
	if err != nil {
		return errcode.Wrap(errcode.Internal, "generate ssh configuration id", err)
	}
	now := s.clk.Now().UTC()
	c.ID, c.CreatedAt, c.UpdatedAt = id, now, now
	return nil
}

// prepareUpdate loads the stored configuration, keeps what the host owns
// (created_at, trusted host keys, secret ref) and refuses a scope change.
func (s *Service) prepareUpdate(ctx context.Context, tx *sql.Tx, c *Config) (body, error) {
	r, err := loadVisible(ctx, tx, c.ID, c.Scope.WorkspaceID)
	if err != nil {
		return body{}, err
	}
	if r.scope() != c.Scope {
		return body{}, invalid("the scope of a configuration cannot change")
	}
	old, prev, err := s.open(&r)
	if err != nil {
		return body{}, err
	}
	c.CreatedAt, c.UpdatedAt = old.CreatedAt, s.clk.Now().UTC()
	return prev, nil
}

// discardStored removes a secret record written for a save that did not
// commit. A record the configuration already referenced (same name, rewritten
// in place) stays.
func (s *Service) discardStored(ctx context.Context, plan *secretPlan, prevRef string) {
	if len(plan.put) > 0 && plan.ref != "" && plan.ref != prevRef {
		s.deleteSecret(ctx, plan.ref)
	}
}

func (s *Service) applyPlan(ctx context.Context, id string, plan *secretPlan, snap vault.Snapshot) {
	if plan.dropMemory {
		s.dropMemory(id)
	}
	if len(plan.memory) > 0 {
		s.setMemory(id, plan.memory, snap)
	}
	if plan.deleteRef != "" {
		s.deleteSecret(ctx, plan.deleteRef)
	}
}

func (s *Service) deleteSecret(ctx context.Context, secretID string) {
	if err := s.secrets.DeleteSecret(ctx, secretID); err != nil && errcode.CodeOf(err) != errcode.StoreRecordNotFound {
		s.log.WarnContext(ctx, "delete ssh secret", "error_code", string(errcode.CodeOf(err)))
	}
}

// ImportCandidates reads ~/.ssh/config, read-only, and lists its hosts as
// candidates (ssh.mdx §6). It saves nothing and never runs anything.
func (s *Service) ImportCandidates(ctx context.Context) (ImportResult, error) {
	return ImportConfig(ctx, s.log, s.home, s.user)
}
