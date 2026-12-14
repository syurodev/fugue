package database

import (
	"context"
	"database/sql"
	"errors"
	"log/slog"
	"net"
	"sync"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vault"
)

// SecretPort stores a password in the secret store. The app composes it over
// the secret store (owner "database").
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

// Tunnels is the SSH side of a connection (H-62). The app composes it over the
// SSH configuration service.
type Tunnels interface {
	// ConfigScope returns the scope of the SSH configuration, or a not-found
	// error when it does not exist or is not visible from workspaceID.
	ConfigScope(ctx context.Context, configID, workspaceID string) (Scope, error)
	// Forward opens a loopback port forwarding to host:port through the
	// configuration's tunnel. release closes it; it is safe to call twice.
	Forward(ctx context.Context, configID, workspaceID, host string, port int) (addr string, release func(), err error)
}

// Network dials. It is a port so a test can fail a step without a real network.
type Network interface {
	DialContext(ctx context.Context, network, addr string) (net.Conn, error)
}

type osNetwork struct{}

func (osNetwork) DialContext(ctx context.Context, network, addr string) (net.Conn, error) {
	var d net.Dialer
	c, err := d.DialContext(ctx, network, addr)
	if err != nil {
		code := errcode.DatabaseUnreachable
		var netErr net.Error
		if errors.Is(err, context.DeadlineExceeded) || (errors.As(err, &netErr) && netErr.Timeout()) {
			code = errcode.DatabaseTimeout
		}
		return nil, errcode.Wrap(code, "dial", err)
	}
	return c, nil
}

// Options are the dependencies of a Service.
type Options struct {
	DB      *sql.DB
	Vault   *vault.Service
	Secrets SecretPort
	// Tunnels may be nil: a connection with an SSH configuration then fails
	// with database.tunnel_failed.
	Tunnels Tunnels
	Clock   clock.Clock
	IDs     ids.Generator
	// Logger receives warnings; nil uses slog.Default. It is only ever given
	// error codes, never a value of a connection or a secret.
	Logger *slog.Logger
	// Home is the user's home directory; "~/" in a certificate path means it.
	Home string
	// Go starts a supervised goroutine on the host's lifetime (the host's
	// goTask). Required.
	Go func(name string, fn func(context.Context) error) *supervise.Task
	// OnDDLFinished, when set, is called with the connection id after every
	// statement classified as DDL, whether it succeeded or failed.
	OnDDLFinished func(connID string)
	// Net dials; nil uses the operating system's.
	Net Network
	// Drivers overrides the engines' drivers; nil uses PostgreSQL and MySQL.
	Drivers map[Engine]Driver
	// Random feeds the export grant tokens; nil uses the operating system's.
	Random ids.Random
	// MaskSecrets hides the values the host knows are secret (vault entries,
	// credentials) in text that goes to an agent. The scanner of token shapes
	// always runs as well; nil leaves only that.
	MaskSecrets func(string) string
}

// Service is the single write path for database connections and the owner of
// their pools.
type Service struct {
	db      *sql.DB
	vault   *vault.Service
	secrets SecretPort
	tunnels Tunnels
	clk     clock.Clock
	ids     ids.Generator
	home    string
	log     *slog.Logger
	goTask  func(name string, fn func(context.Context) error) *supervise.Task
	net     Network
	drivers map[Engine]Driver
	pools   *pools
	random  ids.Random
	// grants are the save-dialog export grants not yet spent.
	grants  *exportGrants
	catalog *catalogCache
	// dbNames is the brief cache of each connection's database list (FUG-316).
	dbNames *dbNameCache
	// sessions are the open query sessions (DB-11).
	sessions *sessionManager
	// retain is the service-wide budget of cut cells kept for FetchCell.
	retain *byteBudget
	// agentSlots bounds the agent statements running at once; agentCfg holds the
	// limits tests lower; agentMask hides the values of the host's known secrets.
	agentSlots chan struct{}
	agentCfg   agentLimits
	agentMask  func(string) string
	// stopped is closed when Close starts, to end the retention task.
	stopped  chan struct{}
	stopOnce sync.Once
	onDDL    func(connID string)

	// mu serializes mutations; it is never held while the lock guard runs.
	mu sync.Mutex
	// memMu guards memory, provided, pending and tests. It is held only for map
	// operations and never while calling the vault.
	memMu sync.Mutex
	// memory holds the UNTIL_RESTART secrets, provided the NEVER secrets the
	// user gave for the next attempt, pending the passwords of parsed URLs.
	memory   map[memKey][]byte
	provided map[memKey]timedSecret
	pending  map[string]pendingSecret
	// tests are the cancel functions of the tests running now, by sequence
	// number; a lock calls them all.
	tests   map[uint64]context.CancelFunc
	testSeq uint64

	unregisterGuard func()
}

// New builds the service, starts the pool manager and registers the vault lock
// guard that closes every pool and drops the secrets held only in memory.
func New(opts *Options) (*Service, error) {
	if opts == nil || opts.DB == nil || opts.Vault == nil || opts.Secrets == nil || opts.IDs == nil || opts.Go == nil {
		return nil, errcode.New(errcode.InvalidArgument, "database service dependencies are required")
	}
	s := &Service{
		db: opts.DB, vault: opts.Vault, secrets: opts.Secrets, tunnels: opts.Tunnels, clk: opts.Clock, ids: opts.IDs,
		home: opts.Home, log: opts.Logger, goTask: opts.Go, net: opts.Net, drivers: opts.Drivers,
		memory: make(map[memKey][]byte), provided: make(map[memKey]timedSecret), pending: make(map[string]pendingSecret),
		tests: make(map[uint64]context.CancelFunc), sessions: newSessionManager(), retain: &byteBudget{limit: MaxServiceRetainedBytes}, agentSlots: make(chan struct{}, AgentMaxConcurrent), agentMask: opts.MaskSecrets, stopped: make(chan struct{}), onDDL: opts.OnDDLFinished,
	}
	if s.clk == nil {
		s.clk = clock.Real{}
	}
	if s.log == nil {
		s.log = slog.Default()
	}
	if s.net == nil {
		s.net = osNetwork{}
	}
	if s.drivers == nil {
		s.drivers = map[Engine]Driver{EnginePostgres: postgresDriver{}, EngineMySQL: mysqlDriver{}}
	}
	s.random = newRandom(opts.Random)
	s.grants = newExportGrants()
	s.pools = newPools(s)
	s.catalog = newCatalogCache()
	s.dbNames = newDBNameCache()
	s.startHistoryRetention()
	s.unregisterGuard = opts.Vault.RegisterLockGuard(func(snap vault.Snapshot) {
		if snap.State != vault.StateUnlocked {
			s.clearSecrets()
			s.cancelTests()
			s.closeAllSessions()
			s.grants.clear()
			// The guard only signals: it must not block or do I/O.
			s.pools.lock()
			s.catalog.clear()
			s.dbNames.clear()
			return
		}
		s.pruneOnUnlock()
	})
	return s, nil
}

// Close removes the lock guard, closes every pool and drops the secrets held in
// memory.
func (s *Service) Close() {
	s.unregisterGuard()
	s.stopOnce.Do(func() { close(s.stopped) })
	s.cancelTests()
	s.stopSessions()
	s.pools.stop()
	s.clearSecrets()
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

// List returns the global connections and, when workspaceID is set, that
// workspace's. While the vault is locked it returns only id, name and scope.
func (s *Service) List(ctx context.Context, workspaceID string) (Listing, error) {
	rows, err := s.db.QueryContext(ctx,
		`SELECT `+rowColumns+` FROM database_connections
		 WHERE scope_kind = 'global' OR (scope_kind = 'workspace' AND scope_id = ? AND scope_id <> '')
		 ORDER BY scope_kind, name, connection_id`, workspaceID)
	if err != nil {
		return Listing{}, errcode.Wrap(errcode.Internal, "list database connections", err)
	}
	defer s.closeRows(ctx, rows)
	locked := s.vault.Snapshot().State != vault.StateUnlocked
	out := Listing{Connections: []Connection{}, DetailsWithheld: locked}
	for rows.Next() {
		r, scanErr := scanRow(rows)
		if scanErr != nil {
			return Listing{}, scanErr
		}
		if locked {
			out.Connections = append(out.Connections, Connection{ID: r.id, Name: r.name, Scope: r.scope()})
			continue
		}
		c, _, openErr := s.open(&r)
		if openErr != nil {
			return Listing{}, openErr
		}
		out.Connections = append(out.Connections, c)
	}
	if err := rows.Err(); err != nil {
		return Listing{}, errcode.Wrap(errcode.Internal, "iterate database connections", err)
	}
	return out, nil
}

// Get returns one connection. A workspace connection of another workspace is
// reported as not found.
func (s *Service) Get(ctx context.Context, id, workspaceID string) (Connection, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return Connection{}, err
	}
	r, err := loadVisible(ctx, s.db, id, workspaceID)
	if err != nil {
		return Connection{}, err
	}
	c, _, err := s.open(&r)
	return c, err
}

// ConfigUsers lists the connections that tunnel through an SSH configuration,
// for the SSH delete check. It returns those the caller may see and counts the
// rest, which are never named. It runs no transaction.
func (s *Service) ConfigUsers(ctx context.Context, configID, workspaceID string) ([]User, int, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+rowColumns+` FROM database_connections WHERE ssh_config_id = ? ORDER BY name, connection_id`, configID)
	if err != nil {
		return nil, 0, errcode.Wrap(errcode.Internal, "list database connection users", err)
	}
	defer s.closeRows(ctx, rows)
	var users []User
	hidden := 0
	for rows.Next() {
		r, scanErr := scanRow(rows)
		if scanErr != nil {
			return nil, 0, scanErr
		}
		if visibleIn(r.scopeKind, r.scopeID, workspaceID) {
			users = append(users, User{Kind: UserKindDatabase, ID: r.id, Name: r.name})
		} else {
			hidden++
		}
	}
	if err := rows.Err(); err != nil {
		return nil, 0, errcode.Wrap(errcode.Internal, "iterate database connection users", err)
	}
	return users, hidden, nil
}
