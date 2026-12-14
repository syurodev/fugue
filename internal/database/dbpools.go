package database

import (
	"context"
	"slices"
	"sync"
	"time"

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
	at    time.Time
}

func newDBNameCache() *dbNameCache { return &dbNameCache{entries: make(map[string]dbNames)} }

func (c *dbNameCache) get(conn string, now time.Time) ([]string, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	e, ok := c.entries[conn]
	if !ok || now.Sub(e.at) >= DatabaseListTTL {
		return nil, false
	}
	return e.names, true
}

func (c *dbNameCache) generation() uint64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.gen
}

func (c *dbNameCache) put(conn string, gen uint64, names []string, now time.Time) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.gen == gen {
		c.entries[conn] = dbNames{names: names, at: now}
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
	names, err := s.listedDatabases(ctx, c.ID, workspaceID)
	if err != nil {
		return own, err
	}
	if !slices.Contains(names, database) {
		return own, errcode.New(errcode.InvalidArgument, "the server does not list that database for this connection")
	}
	return poolKey{conn: c.ID, db: database}, nil
}

func (s *Service) listedDatabases(ctx context.Context, id, workspaceID string) ([]string, error) {
	if names, ok := s.dbNames.get(id, s.clk.Now()); ok {
		return names, nil
	}
	gen := s.dbNames.generation()
	names, err := s.ListDatabases(ctx, id, workspaceID)
	if err != nil {
		return nil, err
	}
	s.dbNames.put(id, gen, names, s.clk.Now())
	return names, nil
}

// acquireFor leases the pool that serves a database of a connection.
func (s *Service) acquireFor(ctx context.Context, c *Connection, workspaceID, database string) (*Lease, error) {
	key, err := s.resolveDatabase(ctx, c, workspaceID, database)
	if err != nil {
		return nil, err
	}
	return s.acquirePool(ctx, key, workspaceID)
}
