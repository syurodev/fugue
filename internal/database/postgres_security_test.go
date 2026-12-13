package database

import (
	"bytes"
	"context"
	"crypto/tls"
	"errors"
	"fmt"
	"io"
	"net"
	"strings"
	"sync"
	"testing"

	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgproto3"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

// pgStub is a hostile or merely odd PostgreSQL server. It records every byte
// the client sends after the startup message.
type pgStub struct {
	ln        net.Listener
	tlsConfig *tls.Config
	// auth is stubCleartext (ask for the password in cleartext), "md5", stubError
	// (answer with an error response of errText) or "ok".
	auth    string
	errText string

	mu       sync.Mutex
	password []byte
}

func startPGStub(t *testing.T, s *pgStub) *pgStub {
	t.Helper()
	s.ln = loopbackListener(t)
	supervise.Go(t.Context(), "test.pg-stub", func(ctx context.Context) error {
		for {
			conn, err := s.ln.Accept()
			if errors.Is(err, net.ErrClosed) {
				return nil
			}
			if err != nil {
				return fmt.Errorf("accept: %w", err)
			}
			supervise.Go(ctx, "test.pg-stub-conn", func(ctx context.Context) error {
				defer closeQuietly(conn)
				s.serve(ctx, conn)
				return nil
			})
		}
	})
	return s
}

func (s *pgStub) addr() string { return s.ln.Addr().String() }

func (s *pgStub) receivedPassword() []byte {
	s.mu.Lock()
	defer s.mu.Unlock()
	return bytes.Clone(s.password)
}

// negotiate reads the startup message, upgrading to TLS first when the client
// asks and the stub offers it. It returns the backend to talk on, or nil.
func (s *pgStub) negotiate(ctx context.Context, conn net.Conn) *pgproto3.Backend {
	backend := pgproto3.NewBackend(conn, conn)
	msg, err := backend.ReceiveStartupMessage()
	if err != nil {
		return nil
	}
	if _, isSSL := msg.(*pgproto3.SSLRequest); !isSSL {
		return backend
	}
	answer, rw := []byte("N"), io.ReadWriter(conn)
	if s.tlsConfig != nil {
		answer = []byte("S")
	}
	if _, err = conn.Write(answer); err != nil {
		return nil
	}
	if s.tlsConfig != nil {
		tc := tls.Server(conn, s.tlsConfig)
		if tc.HandshakeContext(ctx) != nil {
			return nil
		}
		rw = tc
	}
	backend = pgproto3.NewBackend(rw, rw)
	if _, err = backend.ReceiveStartupMessage(); err != nil {
		return nil
	}
	return backend
}

func (s *pgStub) serve(ctx context.Context, conn net.Conn) {
	backend := s.negotiate(ctx, conn)
	if backend == nil {
		return
	}
	switch s.auth {
	case stubCleartext:
		backend.Send(&pgproto3.AuthenticationCleartextPassword{})
	case "md5":
		backend.Send(&pgproto3.AuthenticationMD5Password{Salt: [4]byte{1, 2, 3, 4}})
	case stubError:
		backend.Send(&pgproto3.ErrorResponse{Severity: "FATAL", Code: "28P01", Message: s.errText})
	default:
		backend.Send(&pgproto3.AuthenticationOk{})
		backend.Send(&pgproto3.ReadyForQuery{TxStatus: 'I'})
	}
	if backend.Flush() != nil || s.auth == stubError || s.auth == "ok" {
		return
	}
	if pw, ok := receivePassword(backend); ok {
		s.mu.Lock()
		s.password = []byte(pw)
		s.mu.Unlock()
	}
}

func receivePassword(backend *pgproto3.Backend) (string, bool) {
	msg, err := backend.Receive()
	if err != nil {
		return "", false
	}
	pw, ok := msg.(*pgproto3.PasswordMessage)
	if !ok {
		return "", false
	}
	return pw.Password, true
}

func pgSpec(addr string) *Spec {
	return &Spec{Dial: dialTo(addr), User: testUser, Password: []byte(testPassword), Database: testDB}
}

// connectOnly connects with the driver's configuration and returns at the first
// ReadyForQuery, so a stub need not answer queries.
func connectOnly(t *testing.T, spec *Spec, mutate func(*pgconn.Config)) error {
	t.Helper()
	cfg, err := pgConfig(spec)
	if err != nil {
		t.Fatal(err)
	}
	if mutate != nil {
		mutate(&cfg.ConnConfig.Config)
	}
	conn, err := pgconn.ConnectConfig(t.Context(), &cfg.ConnConfig.Config)
	if err != nil {
		return classifyPg(err, spec)
	}
	// The stub hangs up after the greeting: a failed goodbye is expected.
	if err := conn.Close(t.Context()); err != nil {
		t.Logf("close: %v", err)
	}
	return nil
}

// A server that asks for the password in cleartext never gets it (DB-E02, the
// PostgreSQL side of "cleartext or old-style authentication").
func TestDBE02PostgresCleartextAuthenticationIsRefused(t *testing.T) {
	t.Parallel()
	s := startPGStub(t, &pgStub{auth: stubCleartext})
	err := connectOnly(t, pgSpec(s.addr()), nil)
	if err == nil {
		t.Fatal("the connection succeeded after a cleartext request")
	}
	if got := s.receivedPassword(); len(got) != 0 {
		t.Fatalf("the server received a password of %d bytes", len(got))
	}
	if strings.Contains(err.Error(), testPassword) {
		t.Fatalf("the error holds the password: %v", err)
	}
}

// The control: without the guard the same stub gets the password.
func TestDBE02ControlPostgresCleartextIsSentWhenTheGuardIsOff(t *testing.T) {
	t.Parallel()
	s := startPGStub(t, &pgStub{auth: stubCleartext})
	if err := connectOnly(t, pgSpec(s.addr()), func(c *pgconn.Config) { c.RequireAuth = "" }); err != nil {
		t.Logf("connect: %v", err) // the stub never finishes the exchange
	}
	if got := s.receivedPassword(); string(got) != testPassword {
		t.Fatalf("with RequireAuth off the stub received %q: the test above proves nothing", got)
	}
}

func TestPostgresRequireAuthAllowsNoneOnlyForAuthNone(t *testing.T) {
	t.Parallel()
	ok := startPGStub(t, &pgStub{auth: "ok"})
	// A server that lets a password-authenticated connection in with no
	// authentication at all is refused ...
	if err := connectOnly(t, pgSpec(ok.addr()), nil); err == nil {
		t.Fatal("a password connection was accepted without authentication")
	}
	// ... and accepted for a connection that asked for none.
	spec := pgSpec(ok.addr())
	spec.Password = nil
	if err := connectOnly(t, spec, nil); err != nil {
		t.Fatalf("auth none: %v", err)
	}
	// MD5 stays allowed; only the exchange of a hash happens.
	md5 := startPGStub(t, &pgStub{auth: "md5"})
	if err := connectOnly(t, pgSpec(md5.addr()), nil); err != nil {
		t.Logf("connect: %v", err) // the stub never finishes the exchange
	}
	if got := md5.receivedPassword(); strings.Contains(string(got), testPassword) || len(got) == 0 {
		t.Fatalf("md5 exchange sent %q", got)
	}
}

func TestPostgresServerErrorTextIsScrubbed(t *testing.T) {
	t.Parallel()
	s := startPGStub(t, &pgStub{auth: stubError, errText: "password authentication failed for user \"" + testUser + "\" (" + testPassword + ")\u202e"})
	_, err := postgresDriver{}.Open(t.Context(), pgSpec(s.addr()))
	wantCode(t, err, errcode.DatabaseAuthFailed)
	var ce *ConnectError
	if !asConnectErrorOf(err, &ce) || ce.ServerMessage == "" {
		t.Fatalf("error %T has no server message", err)
	}
	if strings.Contains(ce.ServerMessage, testPassword) || strings.Contains(ce.ServerMessage, testUser) || strings.Contains(ce.ServerMessage, "\u202e") {
		t.Fatalf("server message = %q", ce.ServerMessage)
	}
	if strings.Contains(err.Error(), testPassword) || strings.Contains(err.Error(), testUser) {
		t.Fatalf("the error leaks: %v", err)
	}
}

func TestPostgresMissingDatabaseIsDBNotFound(t *testing.T) {
	t.Parallel()
	ce := classifyPg(&pgconn.PgError{Code: "3D000", Message: "database \"x\" does not exist"}, &Spec{})
	if errcode.CodeOf(ce) != errcode.DatabaseDBNotFound || ce.ServerMessage == "" {
		t.Fatalf("3D000 = %v", ce)
	}
	if got := errcode.CodeOf(classifyPg(&pgconn.PgError{Code: "57P03", Message: "starting up"}, &Spec{})); got != errcode.DatabaseUnreachable {
		t.Fatalf("57P03 = %q", got)
	}
	if got := errcode.CodeOf(classifyPg(context.DeadlineExceeded, &Spec{})); got != errcode.DatabaseTimeout {
		t.Fatalf("deadline = %q", got)
	}
}

// DB-E02: verify-full through the tunnel checks the real host for PostgreSQL too.
func TestDBE02PostgresVerifyFullThroughTheTunnelChecksTheRealHost(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, testHost)
	s := startPGStub(t, &pgStub{auth: "ok", tlsConfig: p.serverConfig(false)})
	connect := func(host string, password bool) error {
		c := sslConn(SSLVerifyFull, p)
		c.Host = host
		tlsCfg, err := f.svc.tlsConfig(c, nil)
		if err != nil {
			t.Fatal(err)
		}
		spec := pgSpec(s.addr())
		if !password {
			spec.Password = nil
		}
		spec.TLS = tlsCfg
		return connectOnly(t, spec, nil)
	}
	if err := connect(testHost, false); err != nil {
		t.Fatalf("verify-full against the real host failed: %v", err)
	}
	err := connect(testOtherHost, false)
	if err == nil {
		t.Fatal("verify-full accepted a certificate for another host")
	}
	wantCode(t, err, errcode.DatabaseTLSFailed)
}

func TestPostgresServerWithoutTLSIsRefusedNotDowngraded(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	s := startPGStub(t, &pgStub{auth: "ok"}) // answers N to the SSL request
	tlsCfg, err := f.svc.tlsConfig(sslConn(SSLRequire, nil), nil)
	if err != nil {
		t.Fatal(err)
	}
	spec := pgSpec(s.addr())
	spec.Password, spec.TLS = nil, tlsCfg
	err = connectOnly(t, spec, nil)
	wantCode(t, err, errcode.DatabaseTLSFailed)
}

func TestPostgresUnreachableServer(t *testing.T) {
	t.Parallel()
	ln := loopbackListener(t)
	addr := ln.Addr().String()
	closeQuietly(ln)
	_, err := postgresDriver{}.Open(t.Context(), pgSpec(addr))
	wantCode(t, err, errcode.DatabaseUnreachable)
}

func asConnectErrorOf(err error, target **ConnectError) bool { return errors.As(err, target) }

// pgx reads the PG* variables while it parses; a stray or malformed one must
// neither fail the connection nor change it. Not parallel: it sets the process
// environment.
func TestPostgresIgnoresTheProcessEnvironment(t *testing.T) {
	t.Setenv("PGSSLMODE", "definitely-not-a-mode")
	t.Setenv("PGSERVICEFILE", "/nonexistent/pg_service.conf")
	t.Setenv("PGCONNECT_TIMEOUT", "not-a-number")
	t.Setenv("PGTARGETSESSIONATTRS", "primary-maybe")
	t.Setenv("PGSSLNEGOTIATION", "bogus")
	t.Setenv("PGSSLCERTMODE", "bogus")
	t.Setenv("PGCHANNELBINDING", "bogus")
	t.Setenv("PGMINPROTOCOLVERSION", "9.9")
	t.Setenv("PGPASSWORD", "env-password-must-not-be-used")
	t.Setenv("PGHOST", testEvilHost)
	t.Setenv("PGPASSFILE", "/nonexistent/pgpass")
	s := startPGStub(t, &pgStub{auth: "ok"})
	spec := pgSpec(s.addr())
	spec.Password = nil
	if err := connectOnly(t, spec, nil); err != nil {
		t.Fatalf("a malformed PG* environment broke the connection: %v", err)
	}
	cfg, err := pgConfig(pgSpec(s.addr()))
	if err != nil {
		t.Fatal(err)
	}
	if cfg.ConnConfig.Password != testPassword || cfg.ConnConfig.Host == testEvilHost || cfg.ConnConfig.TLSConfig != nil {
		t.Fatalf("the environment leaked into the configuration: host %q tls %v", cfg.ConnConfig.Host, cfg.ConnConfig.TLSConfig)
	}
}
