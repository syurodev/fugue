package database

import (
	"context"
	"database/sql"
	"fmt"
	"hash/fnv"
	"os"
	"strings"
	"testing"

	"github.com/go-sql-driver/mysql"
	"github.com/jackc/pgx/v5"
)

// The catalog tests that run against the service containers of the PR workflow
// (DB-E11). Every object a test makes carries a name unique to the run, so the
// tests that share a server never meet, and is dropped when the test ends.

// netTCP is the network of every test connection.
const netTCP = "tcp"

// liveAdmin runs setup statements on the server as the CI user.
type liveAdmin struct {
	t    *testing.T
	exec func(statement string)
	// one returns the first column of the first row of a query.
	one func(query string) string
}

func newLiveAdmin(t *testing.T, srv liveServer) *liveAdmin {
	t.Helper()
	if srv.engine == EnginePostgres {
		return newPGAdmin(t, srv)
	}
	return newMyAdmin(t, srv)
}

// newAdmin builds a liveAdmin from the two operations that differ per engine.
func newAdmin(t *testing.T, exec func(ctx context.Context, statement string) error, one func(ctx context.Context, query string) (string, error)) *liveAdmin {
	t.Helper()
	// Setup and cleanup both run through it, and a cleanup runs after the
	// test's own context ended.
	ctx := context.WithoutCancel(t.Context())
	return &liveAdmin{
		t: t,
		exec: func(statement string) {
			t.Helper()
			if err := exec(ctx, statement); err != nil {
				t.Fatalf("setup %.60q: %v", statement, err)
			}
		},
		one: func(query string) string {
			t.Helper()
			v, err := one(ctx, query)
			if err != nil {
				t.Fatalf("query %.60q: %v", query, err)
			}
			return v
		},
	}
}

func newPGAdmin(t *testing.T, srv liveServer) *liveAdmin {
	t.Helper()
	cfg, err := pgx.ParseConfig(fmt.Sprintf("host=%s port=%d user=%s password=%s dbname=%s sslmode=disable", srv.host, srv.port, itUser, itPhrase, itDatabase))
	if err != nil {
		t.Fatal(err)
	}
	conn, err := pgx.ConnectConfig(t.Context(), cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := conn.Close(context.WithoutCancel(t.Context())); closeErr != nil {
			t.Error(closeErr)
		}
	})
	return newAdmin(t,
		func(ctx context.Context, statement string) error {
			if _, execErr := conn.Exec(ctx, statement); execErr != nil {
				return fmt.Errorf("exec: %w", execErr)
			}
			return nil
		},
		func(ctx context.Context, query string) (string, error) {
			var v string
			if scanErr := conn.QueryRow(ctx, query).Scan(&v); scanErr != nil {
				return "", fmt.Errorf("query: %w", scanErr)
			}
			return v, nil
		})
}

func newMyAdmin(t *testing.T, srv liveServer) *liveAdmin {
	t.Helper()
	return newMyAdminAs(t, srv, itUser, itPhrase)
}

// newMyAdminAs runs setup statements as another account of the MySQL family.
func newMyAdminAs(t *testing.T, srv liveServer, user, phrase string) *liveAdmin {
	t.Helper()
	cfg := mysql.NewConfig()
	cfg.User, cfg.Passwd, cfg.DBName = user, phrase, itDatabase
	cfg.Net, cfg.Addr = netTCP, fmt.Sprintf("%s:%d", srv.host, srv.port)
	cfg.TLSConfig = "skip-verify"
	connector, err := mysql.NewConnector(cfg)
	if err != nil {
		t.Fatal(err)
	}
	db := sql.OpenDB(connector)
	t.Cleanup(func() {
		if closeErr := db.Close(); closeErr != nil {
			t.Error(closeErr)
		}
	})
	return newAdmin(t,
		func(ctx context.Context, statement string) error {
			if _, execErr := db.ExecContext(ctx, statement); execErr != nil {
				return fmt.Errorf("exec: %w", execErr)
			}
			return nil
		},
		func(ctx context.Context, query string) (string, error) {
			var v string
			if scanErr := db.QueryRowContext(ctx, query).Scan(&v); scanErr != nil {
				return "", fmt.Errorf("query: %w", scanErr)
			}
			return v, nil
		})
}

// catalogLive is one live server with a fixture of its own.
type catalogLive struct {
	t      *testing.T
	srv    liveServer
	admin  *liveAdmin
	f      *fixture
	flavor string
	// prefix starts every schema (PostgreSQL) or table (MySQL) name of the run.
	prefix string
}

func newCatalogLive(t *testing.T, srv liveServer) *catalogLive {
	t.Helper()
	// The test's name is unique in its process and the process id among runs.
	h := fnv.New32a()
	if _, err := h.Write([]byte(t.Name())); err != nil {
		t.Fatal(err)
	}
	l := &catalogLive{t: t, srv: srv, admin: newLiveAdmin(t, srv), f: liveFixture(t), prefix: fmt.Sprintf("fug290_%d_%08x_", os.Getpid(), h.Sum32())}
	l.flavor = string(srv.engine)
	if srv.engine == EngineMySQL && strings.Contains(l.admin.one("SELECT VERSION()"), "MariaDB") {
		l.flavor = "mariadb"
	}
	return l
}

// schema returns the schema a logical name lives in: PostgreSQL gets a schema of
// its own per name; MySQL has only the CI database.
func (l *catalogLive) schema(logical string) string {
	if l.srv.engine == EngineMySQL {
		return itDatabase
	}
	return l.prefix + logical
}

// table returns the real name of a logical table.
func (l *catalogLive) table(logical string) string {
	if l.srv.engine == EngineMySQL {
		return l.prefix + logical
	}
	return logical
}

// cleanup runs statements when the test ends, whatever its outcome.
func (l *catalogLive) cleanup(statements ...string) {
	l.t.Helper()
	l.t.Cleanup(func() {
		for _, s := range statements {
			l.admin.exec(s)
		}
	})
}

// save stores the connection as the given user, whose password is the CI
// password, and returns its id.
func (l *catalogLive) save(user string) string {
	l.t.Helper()
	return l.saveWith(user, nil, nil)
}

// saveWith is save with a schema filter and sensitive column patterns.
func (l *catalogLive) saveWith(user string, filter, sensitive []string) string {
	l.t.Helper()
	c := l.srv.conn()
	c.User, c.SchemaFilter, c.SensitiveColumns = user, filter, sensitive
	return l.f.saveLive(&c).ID
}

// golden replaces the run's unique prefix, so the text is the same on every run.
func (l *catalogLive) golden(text string) string {
	return strings.ReplaceAll(text, l.prefix, "P_")
}
