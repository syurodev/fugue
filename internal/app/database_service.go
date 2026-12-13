package app

import (
	"context"
	"os"
	"sync"

	"github.com/syurodev/fugue/internal/database"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/sshconn"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/vault"
)

// The database connection types are the database types; the transport maps proto
// to them and never sees the store's.
type (
	// DBConnection is one database connection.
	DBConnection = database.Connection
	// DBSaveInput is a Save request.
	DBSaveInput = database.SaveInput
	// DBListing is the result of a List.
	DBListing = database.Listing
	// DBParsedURL is the result of reading a connection URL.
	DBParsedURL = database.ParsedURL
	// DBTestInput is a connection test request.
	DBTestInput = database.TestInput
	// DBTestResult is the outcome of a connection test.
	DBTestResult = database.TestResult
	// DBStepEvent is the progress of one step of a connection test.
	DBStepEvent = database.StepEvent
	// DBSecrets are the password and the key password of a request.
	DBSecrets = database.Secrets
	// DBScope is Global, or a Workspace with its id.
	DBScope = database.Scope
	// DBScopeKind is global or workspace.
	DBScopeKind = database.ScopeKind
	// DBEngine is postgres or mysql.
	DBEngine = database.Engine
	// DBAuth is the authentication kind of a connection.
	DBAuth = database.Auth
	// DBSaveMode says where a password is kept.
	DBSaveMode = database.SaveMode
	// DBSSLMode is the SSL mode of a connection.
	DBSSLMode = database.SSLMode
	// DBSSL holds the SSL settings of a connection.
	DBSSL = database.SSL
)

const (
	databaseRecordNote         = "Used by a database connection"
	databaseServiceDisplayName = "database service"
)

// DatabaseService serves the database connections behind the DatabaseService
// Host API with app-only principal enforcement.
type DatabaseService struct {
	svc *database.Service
}

func newDatabaseService(store *storage.Store, v *vault.Service, secrets *SecretService, ssh *SSHConfigService, deps *HostDeps,
	goTask func(name string, fn func(context.Context) error) *supervise.Task, mask func(string) string,
) (*DatabaseService, error) {
	home, homeErr := os.UserHomeDir()
	if homeErr != nil {
		home = ""
	}
	svc, err := database.New(&database.Options{
		DB: store.DB(), Vault: v, Secrets: databaseSecretPort{svc: secrets}, Tunnels: databaseTunnels{ssh: ssh},
		Clock: deps.Clock, IDs: deps.IDs, Home: home, Go: goTask, MaskSecrets: mask,
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "create "+databaseServiceDisplayName, err)
	}
	return &DatabaseService{svc: svc}, nil
}

// Close closes every pool and drops the passwords held in memory.
func (s *DatabaseService) Close() { s.svc.Close() }

func requireDatabaseAppPrincipal(principal string) error {
	if !IsAppPrincipal(principal) {
		return errcode.New(errcode.PermissionDenied, "only the app client may manage database connections")
	}
	return nil
}

// CheckPrincipal refuses a caller that is not the app. The transport calls it
// before it reads a request body, so a refused caller learns nothing about how
// its request parsed.
func (s *DatabaseService) CheckPrincipal(principal string) error {
	return requireDatabaseAppPrincipal(principal)
}

// List returns the global connections and those of workspaceID.
func (s *DatabaseService) List(ctx context.Context, principal, workspaceID string) (DBListing, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBListing{}, err
	}
	out, err := s.svc.List(ctx, workspaceID)
	return out, dbErr("list database connections", err)
}

// Get returns one connection.
func (s *DatabaseService) Get(ctx context.Context, principal, id, workspaceID string) (DBConnection, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBConnection{}, err
	}
	out, err := s.svc.Get(ctx, id, workspaceID)
	return out, dbErr("get database connection", err)
}

// Save creates or updates a connection.
func (s *DatabaseService) Save(ctx context.Context, principal string, in *DBSaveInput) (DBConnection, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBConnection{}, err
	}
	out, err := s.svc.Save(ctx, in)
	return out, dbErr("save database connection", err)
}

// Delete removes a connection.
func (s *DatabaseService) Delete(ctx context.Context, principal, id, workspaceID string) error {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return err
	}
	return dbErr("delete database connection", s.svc.Delete(ctx, id, workspaceID))
}

// Duplicate copies a connection without its passwords.
func (s *DatabaseService) Duplicate(ctx context.Context, principal, id, workspaceID, name string) (DBConnection, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBConnection{}, err
	}
	out, err := s.svc.Duplicate(ctx, id, workspaceID, name)
	return out, dbErr("duplicate database connection", err)
}

// ParseURL reads a connection URL; its password stays on the host.
func (s *DatabaseService) ParseURL(principal, raw string) (DBParsedURL, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBParsedURL{}, err
	}
	out, err := s.svc.ParseURL(raw)
	// The error is the host's own fixed text; wrapping it again could not add
	// the URL, but the cause is dropped anyway to keep that certain.
	return out, dbErr("parse database url", err)
}

// Test connects step by step, reports each step to emit and returns the result.
// A failed step is in the result, not an error.
func (s *DatabaseService) Test(ctx context.Context, principal string, in *DBTestInput, emit func(DBStepEvent)) (DBTestResult, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBTestResult{}, err
	}
	out, err := s.svc.Test(ctx, in, emit)
	return out, dbErr("test database connection", err)
}

// ListDatabases lists the databases a connection's user can connect to.
func (s *DatabaseService) ListDatabases(ctx context.Context, principal, id, workspaceID string) ([]string, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return nil, err
	}
	out, err := s.svc.ListDatabases(ctx, id, workspaceID)
	return out, dbErr("list databases", err)
}

// ProvidePassword hands the secrets of a save_mode NEVER connection to its next
// connection attempt.
func (s *DatabaseService) ProvidePassword(ctx context.Context, principal, id, workspaceID string, secrets DBSecrets) error {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return err
	}
	return dbErr("provide database password", s.svc.ProvideSecret(ctx, id, workspaceID, secrets))
}

// DatabaseService returns the database service the Host API serves.
func (rt *HostRuntime) DatabaseService() (*DatabaseService, error) {
	if rt.databaseService == nil {
		return nil, errcode.New(errcode.Unavailable, "the database service is unavailable")
	}
	return rt.databaseService, nil
}

// databaseSecretPort adapts the secret service to database.SecretPort, so the
// redactor refresh and the secrets topic see the writes.
type databaseSecretPort struct{ svc *SecretService }

func (p databaseSecretPort) PutSecret(ctx context.Context, scope database.Scope, name string, value []byte) (string, error) {
	meta, err := p.svc.store.PutOwnedSecret(ctx, secretstore.OwnerDatabase, string(scope.Kind), scope.WorkspaceID, name, databaseRecordNote, value)
	if err != nil {
		return "", dbErr("store database secret", err)
	}
	// The redactor must learn the value; the secrets topic must not hear of it.
	p.svc.notifyMutated(ctx)
	return meta.SecretID, nil
}

func (p databaseSecretPort) ReadSecret(ctx context.Context, secretID string) ([]byte, error) {
	v, err := p.svc.store.OpenOwnedSecretValue(ctx, secretstore.OwnerDatabase, secretID)
	if err != nil {
		return nil, dbErr("read database secret", err)
	}
	return v, nil
}

func (p databaseSecretPort) DeleteSecret(ctx context.Context, secretID string) error {
	if err := p.svc.store.DeleteOwnedSecret(ctx, secretstore.OwnerDatabase, secretID); err != nil {
		return dbErr("delete database secret", err)
	}
	p.svc.notifyMutated(ctx)
	return nil
}

// databaseTunnels adapts the SSH configuration service to database.Tunnels.
type databaseTunnels struct{ ssh *SSHConfigService }

func (t databaseTunnels) ConfigScope(ctx context.Context, configID, workspaceID string) (database.Scope, error) {
	c, err := t.ssh.svc.Get(ctx, configID, workspaceID)
	if err != nil {
		return database.Scope{}, sshErr("get ssh configuration", err)
	}
	return database.Scope{Kind: database.ScopeKind(c.Scope.Kind), WorkspaceID: c.Scope.WorkspaceID}, nil
}

func (t databaseTunnels) Forward(ctx context.Context, configID, workspaceID, host string, port int) (string, func(), error) {
	return t.ssh.Forward(ctx, configID, workspaceID, host, port)
}

// sshUsageRelay lets the SSH service ask the database service who tunnels
// through a configuration. The SSH service is built first, so the relay is
// connected once the database service exists.
type sshUsageRelay struct {
	mu  sync.RWMutex
	src *DatabaseService
}

func (r *sshUsageRelay) set(src *DatabaseService) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.src = src
}

// ConfigUsers implements sshconn.UsageSource.
func (r *sshUsageRelay) ConfigUsers(ctx context.Context, configID, workspaceID string) ([]sshconn.User, int, error) {
	r.mu.RLock()
	src := r.src
	r.mu.RUnlock()
	if src == nil {
		return nil, 0, nil
	}
	users, hidden, err := src.svc.ConfigUsers(ctx, configID, workspaceID)
	if err != nil {
		return nil, 0, dbErr("list database connection users", err)
	}
	out := make([]sshconn.User, 0, len(users))
	for _, u := range users {
		out = append(out, sshconn.User{Kind: u.Kind, ID: u.ID, Name: u.Name})
	}
	return out, hidden, nil
}

// dbErr keeps the code of err and names the operation. The cause stays
// attached for logs; clients see only the coded message.
func dbErr(op string, err error) error {
	if err == nil {
		return nil
	}
	return errcode.Wrap(errcode.CodeOf(err), op, err)
}
