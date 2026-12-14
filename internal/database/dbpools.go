package database

import (
	"context"
	"slices"
	"strings"
	"sync"
	"time"
	"unicode"

	"github.com/syurodev/fugue/internal/database/classify"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// DatabaseListTTL is how long the list of databases a server offers is reused
// when a request names a database (FUG-316).
const DatabaseListTTL = 30 * time.Second

// dbNameCache holds the ListDatabases result of each connection briefly, so a
// tree that opens several databases does not list them again for each one.
type dbNameCache struct {
	mu      sync.Mutex
	entries map[string]dbNames
	// gen is bumped by every drop: a listing that began before one is not stored.
	gen uint64
}

type dbNames struct {
	names []string
	// own is the database the server opens for the login, "" when unknown.
	own string
	at  time.Time
}

func newDBNameCache() *dbNameCache { return &dbNameCache{entries: make(map[string]dbNames)} }

func (c *dbNameCache) get(conn string, now time.Time) (dbNames, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	e, ok := c.entries[conn]
	if !ok || now.Sub(e.at) >= DatabaseListTTL {
		return dbNames{}, false
	}
	return e, true
}

func (c *dbNameCache) generation() uint64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.gen
}

func (c *dbNameCache) put(conn string, gen uint64, e dbNames) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.gen == gen {
		c.entries[conn] = e
	}
}

// drop forgets one connection's list, for a Save or a Delete.
func (c *dbNameCache) drop(conn string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.gen++
	delete(c.entries, conn)
}

// clear forgets every list, for a vault lock.
func (c *dbNameCache) clear() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.gen++
	c.entries = make(map[string]dbNames)
}

// resolveDatabase decides which pool serves a request for a database. The
// connection's own database (or none named) is its own pool. Another database
// is served only for a PostgreSQL connection saved with no database, and only
// when the name passes the identifier rules and is one the server lists for the
// connection's user.
func (s *Service) resolveDatabase(ctx context.Context, c *Connection, workspaceID, database string) (poolKey, error) {
	own := poolKey{conn: c.ID}
	if c.Engine == EngineMySQL || database == "" || database == c.Database {
		return own, nil
	}
	if c.Database != "" {
		return own, errcode.New(errcode.InvalidArgument, "a connection with a database reads the catalog of that database only")
	}
	if err := validateIdent("database", database, true); err != nil {
		return own, errcode.New(errcode.InvalidArgument, "the database name is not valid")
	}
	info, err := s.listedDatabases(ctx, c.ID, workspaceID)
	if err != nil {
		return own, err
	}
	if !slices.Contains(info.names, database) {
		return own, errcode.New(errcode.InvalidArgument, "the server does not list that database for this connection")
	}
	// The database the server opens for this login is the connection's own pool:
	// it takes no extra slot and keeps what only the own database may do.
	if info.own == database {
		return poolKey{conn: c.ID}, nil
	}
	return poolKey{conn: c.ID, db: database}, nil
}

func (s *Service) listedDatabases(ctx context.Context, id, workspaceID string) (dbNames, error) {
	if info, ok := s.dbNames.get(id, s.clk.Now()); ok {
		return info, nil
	}
	gen := s.dbNames.generation()
	names, err := s.ListDatabases(ctx, id, workspaceID)
	if err != nil {
		return dbNames{}, err
	}
	info := dbNames{names: names, at: s.clk.Now()}
	// The name of the database the server opens for this login; unknown (for
	// example when that database does not exist) just means an extra pool.
	if own, ownErr := s.ListSchemas(ctx, id, workspaceID, ""); ownErr == nil {
		info.own = own.Database
	}
	s.dbNames.put(id, gen, info)
	return info, nil
}

// verifyExtra is the check an extra pool's own open makes against the stored
// connection as it is now, not as the request saw it: a Save between the
// request and the open may have moved the endpoint (openPool refuses a pinned
// database or another engine itself). The server the new pool reaches must list
// the name.
func verifyExtra(ctx context.Context, h Handle, database string) error {
	qctx, cancel := context.WithTimeout(ctx, ConnectTimeout)
	defer cancel()
	names, err := h.ListDatabases(qctx)
	if err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "list databases", err)
	}
	if !slices.Contains(names, database) {
		return errcode.New(errcode.InvalidArgument, "the server does not list that database for this connection")
	}
	return nil
}

// acquireFor leases the pool that serves a database of a connection.
func (s *Service) acquireFor(ctx context.Context, c *Connection, workspaceID, database string) (*Lease, error) {
	key, err := s.resolveDatabase(ctx, c, workspaceID, database)
	if err != nil {
		return nil, err
	}
	return s.acquirePool(ctx, key, workspaceID)
}

// sessionOwnDB is sessionFor for what runs SQL on the session's own database: a
// session bound to another database of the connection (the table workbench,
// FUG-316) only browses, so it never runs SQL, a transaction or an export.
func (s *Service) sessionOwnDB(ctx context.Context, sessionID, workspaceID string) (*session, *Connection, error) {
	sess, c, err := s.sessionFor(ctx, sessionID, workspaceID)
	if err != nil {
		return nil, nil, err
	}
	if sess.database != "" {
		return nil, nil, errcode.New(errcode.FailedPrecondition, "a session on another database of the connection only browses tables; SQL, transactions and exports run on the connection's own database")
	}
	return sess, c, nil
}

// refuseOnBrowseOnly refuses a browse filter on another database of the
// connection that names a function with a side effect or one the agent path
// denies (set_config, lo_*, dblink*, pg_terminate_*, ...). The pool is read-only
// at the server too, but a filter that turned that setting off would unlock the
// next statement of the session, so the names are refused before anything runs.
// nextval and setval are not on the agent list (its transaction is read-only):
// they are refused here by name, blunt on purpose (fail closed).
func refuseOnBrowseOnly(filter string, engine Engine) error {
	if classify.Denied(filter, kindDialect(engine)) != "" || namesSequenceWrite(filter) {
		return errcode.New(errcode.FailedPrecondition, "a filter on another database of the connection may not call functions with side effects")
	}
	return nil
}

func errReadOnlyLost() error {
	return errcode.New(errcode.FailedPrecondition, "the session on another database lost its read-only state and was closed; open the table again")
}

func (sess *session) isBroken() bool {
	sess.mu.Lock()
	defer sess.mu.Unlock()
	return sess.broken
}

// requireReadOnly checks that a session bound to another database still runs
// read-only at the server. A filter can call an existing function that turns
// default_transaction_read_only off, and the host-side name checks cannot see
// inside it, so the setting the server reports is the guard: when it is not on,
// the session is marked unusable and closed. The caller holds the run slot.
// canQuery says the connection is free for a SHOW on a server that does not
// report the setting.
func (s *Service) requireReadOnly(ctx context.Context, sess *session, canQuery bool) error {
	rep, ok := sess.conn.(interface {
		ReadOnlyState(ctx context.Context, canQuery bool) (on, known bool)
	})
	if !ok {
		return nil
	}
	if on, known := rep.ReadOnlyState(ctx, canQuery); !known || on {
		return nil
	}
	sess.mu.Lock()
	sess.broken = true
	sess.mu.Unlock()
	// Closing waits for the run slot, which the caller still holds: it runs on.
	s.goTask("database.session-close", func(taskCtx context.Context) error {
		s.closeSession(context.WithoutCancel(taskCtx), sess)
		return nil
	})
	return errReadOnlyLost()
}

// namesSequenceWrite reports a whole word nextval or setval in the filter, so a
// column such as nextval_count is not refused. A quoted identifier is compared
// without its quotes.
func namesSequenceWrite(filter string) bool {
	words := strings.FieldsFunc(strings.ToLower(filter), func(r rune) bool {
		return r != '_' && r != '$' && !unicode.IsLetter(r) && !unicode.IsDigit(r)
	})
	return slices.Contains(words, "nextval") || slices.Contains(words, "setval")
}

// guardBrowse is requireReadOnly for the browse of a session bound to another
// database; any other run is not checked.
func (s *Service) guardBrowse(ctx context.Context, p *preparedRun, canQuery bool) error {
	if !p.in.browse || p.sess.database == "" {
		return nil
	}
	return s.requireReadOnly(ctx, p.sess, canQuery)
}

// endRun ends a run: with no cursor holding the connection the statement's
// context is released, and a statement that switched the setting off is seen
// now, before anything reads the result or runs next.
func (s *Service) endRun(ctx context.Context, p *preparedRun, rr *runner, cancel context.CancelFunc) error {
	if rr.kept {
		return nil
	}
	cancel()
	return s.guardBrowse(ctx, p, false)
}
