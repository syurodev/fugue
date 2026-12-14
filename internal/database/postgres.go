package database

import (
	"context"
	"errors"
	"io"
	"net"

	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgconn/ctxwatch"
	"github.com/jackc/pgx/v5/pgproto3"
	"github.com/jackc/pgx/v5/pgxpool"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// pgMaxMessageBytes is the largest protocol message accepted from a server.
const pgMaxMessageBytes = 256 << 20

// pgMaxConns bounds the pool of one connection.
const pgMaxConns = 4

// postgresDriver opens PostgreSQL pools on pgx v5 (DB-02).
type postgresDriver struct{}

// Open opens the pool and proves it by connecting once.
func (postgresDriver) Open(ctx context.Context, spec *Spec) (Handle, error) {
	cfg, err := pgConfig(spec)
	if err != nil {
		return nil, err
	}
	pool, err := pgxpool.NewWithConfig(ctx, cfg)
	if err != nil {
		return nil, classifyPg(err, spec)
	}
	h := &pgHandle{pool: pool, spec: spec}
	if _, err := h.Ping(ctx); err != nil {
		pool.Close()
		return nil, err
	}
	return h, nil
}

// pgBaseDSN is the only text given to pgx's parser: constants without a secret.
// pgx reads the PG* environment variables, the service file and .pgpass while it
// parses, and a malformed value there fails the parse, so every key that can
// come from the environment is pinned here (a connection string wins over the
// environment). The fields that matter are then set directly on the struct.
const pgBaseDSN = "host=localhost port=5432 dbname=postgres user=postgres sslmode=disable sslcertmode=disable " +
	"sslnegotiation=postgres sslsni=0 target_session_attrs=any connect_timeout=15 " +
	"min_protocol_version=3.0 max_protocol_version=3.0 channel_binding=prefer application_name=fugue"

// pgConfig builds the pgx configuration as a struct (database.mdx §3): no DSN that
// holds the password is ever formatted, because pgx parse errors can echo their
// input. Nothing from the process environment reaches the connection: the
// connection string pins what the environment could set, and the host, user,
// password, database, TLS, dial, timeout and protocol fields are overwritten
// below. A PGSERVICE variable still makes the parser read that service file,
// which is the one thing it cannot be told to skip.
func pgConfig(spec *Spec) (*pgxpool.Config, error) {
	cfg, err := pgxpool.ParseConfig(pgBaseDSN)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "build postgres configuration", err)
	}
	cc := cfg.ConnConfig
	cc.Host, cc.Port = "localhost", 5432
	cc.User, cc.Password, cc.Database = spec.User, string(spec.Password), spec.Database
	cc.TLSConfig = spec.TLS
	// ParseConfig's default tries TLS and then plaintext; a fallback would
	// downgrade a connection the user asked to encrypt.
	cc.Fallbacks = nil
	cc.ValidateConnect, cc.AfterConnect = nil, nil
	cc.ConnectTimeout = 0 // the context bounds the attempt
	cc.SSLNegotiation, cc.SSLCertMode, cc.ChannelBinding = "postgres", "allow", "prefer"
	cc.MinProtocolVersion, cc.MaxProtocolVersion = "3.0", "3.0"
	// client_encoding is pinned: the classifier reads SQL as UTF-8, and a startup
	// parameter wins over ALTER ROLE/DATABASE ... SET (FUG-310).
	cc.RuntimeParams = map[string]string{"application_name": "fugue", "client_encoding": "UTF8"}
	if spec.ReadOnly {
		cc.RuntimeParams["default_transaction_read_only"] = "on"
	}
	// A canceled statement is stopped on the server with a cancel request and the
	// connection stays usable; the default would break the connection instead.
	cc.BuildContextWatcherHandler = func(pc *pgconn.PgConn) ctxwatch.Handler {
		return &pgconn.CancelRequestContextWatcherHandler{Conn: pc, DeadlineDelay: pgCancelTimeout}
	}
	cc.OnNotice = onPgNotice
	// A message from the server longer than this ends the connection: a row or a
	// cell cannot fill the host's memory.
	cc.BuildFrontend = func(r io.Reader, w io.Writer) *pgproto3.Frontend {
		f := pgproto3.NewFrontend(r, w)
		f.SetMaxBodyLen(pgMaxMessageBytes)
		return f
	}
	cc.DialFunc = func(ctx context.Context, _, _ string) (net.Conn, error) { return spec.Dial(ctx) }
	cc.LookupFunc = func(_ context.Context, host string) ([]string, error) { return []string{host}, nil }
	// A server that asks for the password in cleartext, or for anything but a
	// SCRAM or MD5 exchange, is refused: it could be an impostor.
	cc.RequireAuth = "scram-sha-256,md5"
	if spec.Password == nil {
		cc.RequireAuth = "none"
	}
	cfg.MaxConns = pgMaxConns
	cfg.MinConns = 0
	return cfg, nil
}

type pgHandle struct {
	pool *pgxpool.Pool
	spec *Spec
}

func (h *pgHandle) Ping(ctx context.Context) (Info, error) {
	return ping(ctx, h.spec, func(ctx context.Context, query string, dest any) error {
		if err := h.pool.QueryRow(ctx, query).Scan(dest); err != nil {
			return errcode.Wrap(errcode.Unavailable, "query postgres", err)
		}
		return nil
	}, "SHOW server_version", classifyPg)
}

func (h *pgHandle) ListDatabases(ctx context.Context) ([]string, error) {
	rows, err := h.pool.Query(ctx, "SELECT datname FROM pg_database WHERE datallowconn AND NOT datistemplate ORDER BY datname")
	if err != nil {
		return nil, classifyPg(err, h.spec)
	}
	defer rows.Close()
	var out nameList
	for rows.Next() {
		var name string
		if err := rows.Scan(&name); err != nil {
			return nil, classifyPg(err, h.spec)
		}
		if !out.add(name) {
			break
		}
	}
	if err := rows.Err(); err != nil {
		return nil, classifyPg(err, h.spec)
	}
	return out.names, nil
}

func (h *pgHandle) Close() { h.pool.Close() }

// classifyPg maps a pgx failure to a coded error. The text of the error itself
// is never used: pgx formats the user and host into it. Only the message the
// server sent in an error response is kept, and only after scrubbing.
func classifyPg(err error, spec *Spec) *ConnectError {
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) {
		switch {
		case pgErr.Code == "3D000":
			return newConnectError(errcode.DatabaseDBNotFound, pgErr.Message, spec)
		case len(pgErr.Code) >= 2 && pgErr.Code[:2] == "28":
			return newConnectError(errcode.DatabaseAuthFailed, pgErr.Message, spec)
		}
		return newConnectError(errcode.DatabaseUnreachable, pgErr.Message, spec)
	}
	if code, ok := classifyTransport(err); ok {
		return newConnectError(code, "", spec)
	}
	// require_auth refusals and malformed replies: the server's behavior, not
	// a credential problem Fugue can fix.
	return newConnectError(errcode.DatabaseAuthFailed, "", spec)
}
