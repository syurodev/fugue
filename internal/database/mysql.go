package database

import (
	"context"
	"database/sql"
	"database/sql/driver"
	"errors"
	"net"
	"time"

	"github.com/go-sql-driver/mysql"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	// myMaxOpen is every session, every count that may run beside them, and four connections that only cancel a statement (a KILL), so a
	// canceling connection is never refused because sessions and counts hold the pool.
	myMaxOpen       = MaxSessionsPerConnection + MaxCountsPerConnection + 4
	myMaxIdle       = 2
	myMaxIdleTime   = 5 * time.Minute
	myConnectBudget = 15 * time.Second
)

// myCollation is the collation (and so the character set, utf8mb4) every
// connection is opened with.
const myCollation = "utf8mb4_general_ci"

// MySQL server error numbers Fugue maps to a code.
const (
	myErrAccessDeniedDB = 1044
	myErrAccessDenied   = 1045
	myErrUnknownDB      = 1049
	myErrHostNotAllowed = 1130
)

// mysqlDriver opens MySQL and MariaDB pools on go-sql-driver/mysql (DB-02).
type mysqlDriver struct{}

// mysqlConfig builds the driver configuration as a struct (database.mdx §3).
// Every setting that guards against a hostile server is spelled out even where
// it is also the driver's default, so a change of the default cannot weaken it:
// no LOCAL INFILE (and no handler is ever registered), no cleartext or old
// password authentication, one statement per call, server-side placeholders.
// tap, when set, is given the limiter of every connection the driver dials.
func mysqlConfig(spec *Spec, tap func(*limitedConn)) *mysql.Config {
	registerAuthGuards()
	cfg := mysql.NewConfig()
	cfg.User, cfg.Passwd, cfg.DBName = spec.User, string(spec.Password), spec.Database
	cfg.Net, cfg.Addr = "tcp", "localhost:3306"
	if spec.DirectLoopback {
		// Read by the auth guards as "nobody is on the path" (mysql_auth.go); the
		// dial function below still opens the TCP connection.
		cfg.Net = "unix"
	}
	cfg.DialFunc = func(ctx context.Context, _, _ string) (net.Conn, error) {
		conn, err := spec.Dial(ctx)
		if err != nil {
			return nil, err
		}
		wrapped, lc := wrapLimited(conn, spec.TLS != nil)
		if tap != nil {
			tap(lc)
		}
		return wrapped, nil
	}
	cfg.TLS = spec.TLS
	cfg.Timeout = myConnectBudget
	// The driver would log, to stderr, text the server chose (a plugin name).
	cfg.Logger = &mysql.NopLogger{}
	cfg.AllowAllFiles = false
	cfg.AllowCleartextPasswords = false
	cfg.AllowOldPasswords = false
	cfg.AllowFallbackToPlaintext = false
	cfg.MultiStatements = false
	// The classifier reads SQL as UTF-8. The handshake names utf8mb4; the session
	// state is read back (mysqlState) before a classification is trusted, because
	// init_connect or a SET NAMES can change it (FUG-310).
	cfg.Collation = myCollation
	cfg.InterpolateParams = false
	// MaxAllowedPacket bounds what the driver writes only; reads are bounded by
	// limitedConn (my_limit.go). 64 MiB is the driver's default, spelled out so
	// a change of the default cannot raise it.
	cfg.MaxAllowedPacket = 64 << 20
	return cfg
}

func (mysqlDriver) Open(ctx context.Context, spec *Spec) (Handle, error) {
	connector, err := mysql.NewConnector(mysqlConfig(spec, nil))
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "build mysql configuration", err)
	}
	db := sql.OpenDB(connector)
	db.SetMaxOpenConns(myMaxOpen)
	db.SetMaxIdleConns(myMaxIdle)
	db.SetConnMaxIdleTime(myMaxIdleTime)
	h := &myHandle{db: db, spec: spec}
	if _, err := h.Ping(ctx); err != nil {
		h.Close()
		return nil, err
	}
	return h, nil
}

type myHandle struct {
	db   *sql.DB
	spec *Spec
}

func (h *myHandle) Ping(ctx context.Context) (Info, error) {
	return ping(ctx, h.spec, func(ctx context.Context, query string, dest any) error {
		if err := h.db.QueryRowContext(ctx, query).Scan(dest); err != nil {
			return errcode.Wrap(errcode.Unavailable, "query mysql", err)
		}
		return nil
	}, "SELECT VERSION()", classifyMy)
}

func (h *myHandle) ListDatabases(ctx context.Context) ([]string, error) {
	rows, err := h.db.QueryContext(ctx, "SELECT schema_name FROM information_schema.schemata ORDER BY schema_name")
	if err != nil {
		return nil, classifyMy(err, h.spec)
	}
	defer closeRows(rows)
	var out nameList
	for rows.Next() {
		var name string
		if err := rows.Scan(&name); err != nil {
			return nil, classifyMy(err, h.spec)
		}
		if !out.add(name) {
			break
		}
	}
	if err := rows.Err(); err != nil {
		return nil, classifyMy(err, h.spec)
	}
	return out.names, nil
}

func (h *myHandle) Close() { closeQuietly(h.db) }

// classifyMy maps a driver failure to a coded error. Only the message of a
// server error response is kept, and only after scrubbing.
func classifyMy(err error, spec *Spec) *ConnectError {
	var myErr *mysql.MySQLError
	if errors.As(err, &myErr) {
		switch myErr.Number {
		case myErrUnknownDB:
			return newConnectError(errcode.DatabaseDBNotFound, myErr.Message, spec)
		case myErrAccessDenied, myErrAccessDeniedDB, myErrHostNotAllowed:
			return newConnectError(errcode.DatabaseAuthFailed, myErr.Message, spec)
		}
		return newConnectError(errcode.DatabaseUnreachable, myErr.Message, spec)
	}
	switch {
	case errors.Is(err, errAuthNeedsTLS):
		return newConnectError(errcode.DatabaseAuthFailed, "this server's authentication needs SSL mode require or stronger", spec)
	case errors.Is(err, mysql.ErrCleartextPassword), errors.Is(err, mysql.ErrNativePassword), errors.Is(err, mysql.ErrOldPassword):
		// The server asked for a credential exchange Fugue refuses.
		return newConnectError(errcode.DatabaseAuthFailed, "", spec)
	case errors.Is(err, mysql.ErrNoTLS):
		return newConnectError(errcode.DatabaseTLSFailed, "", spec)
	case errors.Is(err, driver.ErrBadConn):
		return newConnectError(errcode.DatabaseUnreachable, "", spec)
	}
	if code, ok := classifyTransport(err); ok {
		return newConnectError(code, "", spec)
	}
	return newConnectError(errcode.DatabaseUnreachable, "", spec)
}

// closeRows closes a result set where nothing can act on a failure.
func closeRows(rows *sql.Rows) {
	if err := rows.Close(); err != nil {
		return
	}
}
