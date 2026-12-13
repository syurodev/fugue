package database

import (
	"context"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// CatalogTimeout bounds one catalog read.
const CatalogTimeout = 30 * time.Second

// catalogCtx is one introspection call: the connection as the caller may see
// it, the pool lease the reads run on and the cache key parts.
type catalogCtx struct {
	conn        Connection
	workspaceID string
	db          string
	// rev is the revision of the connection settings this call read.
	rev   int64
	lease *Lease
	cat   Catalog
	epoch cacheEpoch
}

// catalogFor checks that the caller may see the connection and leases its pool.
// Reads run on that pool, never on a user's session.
func (s *Service) catalogFor(ctx context.Context, id, workspaceID, database string) (*catalogCtx, error) {
	// The epoch is taken before the connection is read: a Save that commits
	// between the two invalidates, and this call's results are then not stored.
	epoch := s.catalog.epoch(id)
	conn, err := s.Get(ctx, id, workspaceID)
	if err != nil {
		return nil, err
	}
	if s.catalog.afterGet != nil {
		s.catalog.afterGet()
	}
	db, err := catalogDatabase(&conn, database)
	if err != nil {
		return nil, err
	}
	lease, err := s.Acquire(ctx, id, workspaceID)
	if err != nil {
		return nil, err
	}
	cat, ok := lease.Handle().(Catalog)
	if !ok {
		lease.Release()
		return nil, errcode.New(errcode.FailedPrecondition, "the database driver cannot read the catalog")
	}
	return &catalogCtx{conn: conn, workspaceID: workspaceID, db: db, rev: conn.UpdatedAt.UnixNano(), lease: lease, cat: cat, epoch: epoch}, nil
}

// catalogDatabase resolves the database of a request. A PostgreSQL pool is
// bound to one database, so another one needs its own connection; in MySQL the
// "database" level is the schema level and the argument means nothing.
func catalogDatabase(c *Connection, database string) (string, error) {
	if c.Engine == EngineMySQL {
		return "", nil
	}
	if database != "" && database != c.Database {
		return "", errcode.New(errcode.InvalidArgument, "a connection reads the catalog of its own database; open a connection to that database")
	}
	return c.Database, nil
}

func (cc *catalogCtx) key(schema string) catalogKey {
	return catalogKey{conn: cc.conn.ID, database: cc.db, schema: schema}
}

// requireSchema refuses a schema the connection's schema filter hides.
func (cc *catalogCtx) requireSchema(schema string) error {
	if !schemaAllowed(cc.conn.SchemaFilter, cc.db, schema) {
		return errcode.New(errcode.NotFound, "the schema is hidden by the connection's schema filter")
	}
	return nil
}

// checkNames refuses a request name the catalog could not hold: it is bound as
// a parameter, but a NUL or bad UTF-8 can never match.
func checkNames(names ...string) error {
	for _, n := range names {
		if n == "" || len(n) > MaxCatalogNameBytes || !utf8.ValidString(n) || strings.ContainsRune(n, 0) {
			return errcode.New(errcode.InvalidArgument, "a schema or object name is empty, too long or not valid text")
		}
	}
	return nil
}

// setOnce stores v in *p unless a value is already there, and says whether it did.
func setOnce[T any](p **T, v *T) bool {
	if *p != nil {
		return false
	}
	*p = v
	return true
}

// catalogErr wraps a failed read with its code; the driver's errors carry no
// secret or host.
func catalogErr(err error, op string) error {
	return errcode.Wrap(errcode.CodeOf(err), op, err)
}

// cachedRead returns the cached value of a key, or loads it and caches it.
func cachedRead[T comparable](ctx context.Context, s *Service, cc *catalogCtx, k catalogKey,
	get func(*catalogEntry) T, set func(*catalogEntry, T) bool, size func(T) int, load func(context.Context) (T, error),
) (T, error) {
	var zero, hit T
	s.catalog.read(k, cc.lease.gen, cc.rev, func(e *catalogEntry) { hit = get(e) })
	if hit != zero {
		return hit, nil
	}
	qctx, cancel := context.WithTimeout(ctx, CatalogTimeout)
	defer cancel()
	v, err := load(qctx)
	if err != nil {
		return zero, err
	}
	s.catalog.store(k, cc.lease.gen, cc.rev, cc.epoch, size(v), func(e *catalogEntry) bool { return set(e, v) })
	return v, nil
}

// ListSchemas lists the schemas of a database that the connection's schema
// filter shows. A schema the role may not use is listed, marked, and reported in
// the warnings.
func (s *Service) ListSchemas(ctx context.Context, id, workspaceID, database string) (*SchemaList, error) {
	cc, err := s.catalogFor(ctx, id, workspaceID, database)
	if err != nil {
		return nil, err
	}
	defer cc.lease.Release()
	return cachedRead(ctx, s, cc, cc.key(""), func(e *catalogEntry) *SchemaList { return e.schemas },
		func(e *catalogEntry, v *SchemaList) bool { return setOnce(&e.schemas, v) }, schemaListSize,
		func(ctx context.Context) (*SchemaList, error) {
			raw, err := cc.cat.ReadSchemas(ctx)
			if err != nil {
				return nil, catalogErr(err, "list schemas")
			}
			return cleanSchemas(raw, &cc.conn, cc.db), nil
		})
}

// ListSchemasUnfiltered lists every schema the server has, ignoring the
// connection's schema filter, so the connection form can offer a schema the
// filter hides. The result is not cached: the cache holds only the filtered
// list, which is what the tree and completion show.
func (s *Service) ListSchemasUnfiltered(ctx context.Context, id, workspaceID, database string) (*SchemaList, error) {
	cc, err := s.catalogFor(ctx, id, workspaceID, database)
	if err != nil {
		return nil, err
	}
	defer cc.lease.Release()
	raw, err := cc.cat.ReadSchemas(ctx)
	if err != nil {
		return nil, catalogErr(err, "list schemas")
	}
	open := cc.conn
	open.SchemaFilter = nil
	return cleanSchemas(raw, &open, cc.db), nil
}

// ListObjects lists the tables, views, materialized views, sequences and
// functions of a schema; names only.
func (s *Service) ListObjects(ctx context.Context, id, workspaceID, database, schema string) (*ObjectList, error) {
	if err := checkNames(schema); err != nil {
		return nil, err
	}
	cc, err := s.catalogFor(ctx, id, workspaceID, database)
	if err != nil {
		return nil, err
	}
	defer cc.lease.Release()
	if err = cc.requireSchema(schema); err != nil {
		return nil, err
	}
	return cachedRead(ctx, s, cc, cc.key(schema), func(e *catalogEntry) *ObjectList { return e.objects },
		func(e *catalogEntry, v *ObjectList) bool { return setOnce(&e.objects, v) }, objectListSize,
		func(ctx context.Context) (*ObjectList, error) {
			raw, err := cc.cat.ReadObjects(ctx, schema)
			if err != nil {
				return nil, catalogErr(err, "list objects")
			}
			return cleanObjects(raw, schema), nil
		})
}

// DescribeTable describes a table, view or materialized view: columns, keys,
// indexes, foreign keys in both directions and the estimated row count.
func (s *Service) DescribeTable(ctx context.Context, id, workspaceID, database, schema, table string) (*TableDescription, error) {
	if err := checkNames(schema, table); err != nil {
		return nil, err
	}
	cc, err := s.catalogFor(ctx, id, workspaceID, database)
	if err != nil {
		return nil, err
	}
	defer cc.lease.Release()
	if err = cc.requireSchema(schema); err != nil {
		return nil, err
	}
	k := cc.key(schema)
	var hit *TableDescription
	s.catalog.read(k, cc.lease.gen, cc.rev, func(e *catalogEntry) { hit = e.tables[table] })
	if hit != nil {
		return hit, nil
	}
	qctx, cancel := context.WithTimeout(ctx, CatalogTimeout)
	defer cancel()
	raw, err := cc.cat.ReadTable(qctx, schema, table)
	if err != nil {
		return nil, catalogErr(err, "describe table")
	}
	d := cleanTable(raw, &cc.conn)
	size := tableSize(d)
	s.catalog.store(k, cc.lease.gen, cc.rev, cc.epoch, size, func(e *catalogEntry) bool {
		if _, ok := e.tables[table]; ok {
			return false
		}
		if len(e.tables) >= maxCachedTables {
			e.resetTables()
		}
		e.tables[table] = d
		e.tablesSize += size
		return true
	})
	return d, nil
}

// TableDdl returns the CREATE statement of a table, view or materialized view.
// It is not cached: it is asked for rarely and the server may have changed it.
func (s *Service) TableDdl(ctx context.Context, id, workspaceID, database, schema, table string) (*DDL, error) {
	if err := checkNames(schema, table); err != nil {
		return nil, err
	}
	cc, err := s.catalogFor(ctx, id, workspaceID, database)
	if err != nil {
		return nil, err
	}
	defer cc.lease.Release()
	if err = cc.requireSchema(schema); err != nil {
		return nil, err
	}
	qctx, cancel := context.WithTimeout(ctx, CatalogTimeout)
	defer cancel()
	raw, err := cc.cat.ReadDDL(qctx, schema, table)
	if err != nil {
		return nil, catalogErr(err, "read table ddl")
	}
	return cleanDDL(raw, schema, table), nil
}

// RefreshSchema drops what is cached for a schema, or for the whole database
// when schema is empty, so the next read asks the server again.
func (s *Service) RefreshSchema(ctx context.Context, id, workspaceID, database, schema string) error {
	conn, err := s.Get(ctx, id, workspaceID)
	if err != nil {
		return err
	}
	db, err := catalogDatabase(&conn, database)
	if err != nil {
		return err
	}
	if schema != "" {
		if err = checkNames(schema); err != nil {
			return err
		}
	}
	s.catalog.invalidate(id, db, schema, false)
	return nil
}

// InvalidateCatalog drops everything cached for a connection. The query flow
// calls it after any DDL statement finishes (database.mdx §8), and a DDL
// statement may touch any schema through a foreign key.
func (s *Service) InvalidateCatalog(id string) {
	s.catalog.invalidate(id, "", "", true)
}
