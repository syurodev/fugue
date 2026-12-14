package database

import (
	"crypto/tls"
	"database/sql"
	"net"
	"strconv"
	"strings"
	"testing"

	"github.com/go-sql-driver/mysql"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// The service containers of the PR workflow (DB-E01). Their addresses come from
// the environment; without them (a machine with no Docker, the stress job) the
// tests return early, and with FUGUE_TEST_REQUIRE_DB set (the CI test job) they
// fail instead, so that job cannot pass by testing nothing.
const (
	itUser     = "fugue"
	itPhrase   = "fugue-ci-only-password"
	itDatabase = "fugue_test"
)

type liveServer struct {
	engine Engine
	host   string
	port   int
}

func liveServers(t *testing.T) []liveServer {
	t.Helper()
	env := config.ProcessEnv{}
	var out []liveServer
	for _, s := range []struct {
		engine Engine
		key    string
	}{{EnginePostgres, "FUGUE_TEST_POSTGRES_ADDR"}, {EngineMySQL, "FUGUE_TEST_MYSQL_ADDR"}} {
		addr, ok := env.Lookup(s.key)
		if !ok || addr == "" {
			if _, required := env.Lookup("FUGUE_TEST_REQUIRE_DB"); required {
				t.Fatalf("%s is not set but FUGUE_TEST_REQUIRE_DB is: the integration tests would test nothing", s.key)
			}
			continue
		}
		host, portText, err := net.SplitHostPort(addr)
		if err != nil {
			t.Fatalf("%s: %v", s.key, err)
		}
		port, err := strconv.Atoi(portText)
		if err != nil {
			t.Fatalf("%s: %v", s.key, err)
		}
		out = append(out, liveServer{engine: s.engine, host: host, port: port})
	}
	return out
}

func (s liveServer) conn() Connection {
	c := pgConn("live")
	c.Engine, c.Host, c.Port, c.Database, c.User = s.engine, s.host, s.port, itDatabase, itUser
	c.SSL = SSL{Mode: SSLDisable}
	if s.engine == EngineMySQL {
		// MySQL 8's default exchange needs TLS (an unauthenticated key fetch is
		// refused); its service container serves a self-signed certificate.
		c.SSL.Mode = SSLRequire
	}
	return c
}

// liveFixture is a fixture with the real drivers and the real network; a test
// that tunnels calls useRealTunnel.
func liveFixture(t *testing.T) *fixture {
	t.Helper()
	f := newFixture(t)
	f.opts.Drivers, f.opts.Net = nil, nil
	f.svc = f.build()
	return f
}

func (f *fixture) liveTest(c *Connection) (TestResult, []StepEvent) {
	f.t.Helper()
	res, events, err := f.runTest(&TestInput{Config: *c, Secrets: Secrets{Password: redact.NewSecret(itPhrase)}})
	if err != nil {
		f.t.Fatalf("Test: %v", err)
	}
	return res, events
}

// DB-E01: a real PostgreSQL 17 and MySQL 8, directly: TestConnection goes
// through every step and reports the server's version.
func TestDBE01LiveTestConnectionDirect(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			f := liveFixture(t)
			c := srv.conn()
			res, events := f.liveTest(&c)
			if !res.OK || res.ServerVersion == "" {
				t.Fatalf("Test = %+v", res)
			}
			if diff := cmp.Diff(ok(StepTCP, StepSSL, StepAuth, StepDatabase, StepQuery), events); diff != "" {
				t.Fatalf("steps (-want +got):\n%s", diff)
			}
			wantMajor := map[Engine]string{EnginePostgres: "17", EngineMySQL: "8"}[srv.engine]
			// The MySQL family also covers MariaDB, which reports its own version.
			if !strings.HasPrefix(res.ServerVersion, wantMajor) && !strings.Contains(res.ServerVersion, "MariaDB") {
				t.Fatalf("server version %q, want %s.x", res.ServerVersion, wantMajor)
			}
		})
	}
}

// DB-E01: the same through a tunnel's loopback port.
func TestDBE01LiveTestConnectionThroughATunnel(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			f := liveFixture(t)
			rt := f.useRealTunnel()
			c := srv.conn()
			c.SSHConfigID = rt.configID
			res, events := f.liveTest(&c)
			if !res.OK {
				t.Fatalf("Test = %+v (events %+v)", res, events)
			}
			if diff := cmp.Diff(ok(StepTunnel, StepTCP, StepSSL, StepAuth, StepDatabase, StepQuery), events); diff != "" {
				t.Fatalf("steps (-want +got):\n%s", diff)
			}
		})
	}
}

// The saved connection's pool, ListDatabases and the idle close, on a real
// server and through a tunnel.
func TestLiveSavedConnectionListsDatabases(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			f := liveFixture(t)
			rt := f.useRealTunnel()
			c := srv.conn()
			c.SSHConfigID = rt.configID
			saved := f.saveLive(&c)
			names, err := f.svc.ListDatabases(t.Context(), saved.ID, "")
			if err != nil {
				t.Fatal(err)
			}
			found := false
			for _, n := range names {
				found = found || n == itDatabase
			}
			if !found {
				t.Fatalf("ListDatabases = %v, want %q among them", names, itDatabase)
			}
			if opens := rt.srv.ChannelOpens.Load(); opens < 1 {
				t.Fatalf("%d SSH channels opened: the pool did not go through the tunnel", opens)
			}
		})
	}
}

// saveLive saves a connection with the password of the CI database containers.
func (f *fixture) saveLive(c *Connection) Connection {
	f.t.Helper()
	out, err := f.svc.Save(f.t.Context(), &SaveInput{Config: *c, Secrets: Secrets{Password: redact.NewSecret(itPhrase)}})
	if err != nil {
		f.t.Fatal(err)
	}
	return out
}

// A wrong password fails at the AUTH step with the typed code, and nothing the
// server says carries the password; the user name stays in the text.
func TestLiveWrongPasswordIsAuthFailedAndScrubbed(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			f := liveFixture(t)
			c := srv.conn()
			const wrong = "definitely-not-the-password-5521"
			res, _, err := f.runTest(&TestInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(wrong)}})
			if err != nil || res.OK || res.Failed.Step != StepAuth || res.Failed.Code != errcode.DatabaseAuthFailed {
				t.Fatalf("Test = %+v, %v", res, err)
			}
			if strings.Contains(res.ServerMessage, wrong) || !strings.Contains(res.ServerMessage, itUser) {
				t.Fatalf("server message = %q", res.ServerMessage)
			}
		})
	}
}

// A database that does not exist: PostgreSQL says so (db_not_found); MySQL
// answers a user without global privileges with "access denied to database".
func TestLiveUnknownDatabase(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			f := liveFixture(t)
			c := srv.conn()
			c.Database = "no_such_database_9"
			res, _ := f.liveTest(&c)
			if res.OK || res.Failed == nil {
				t.Fatalf("Test = %+v", res)
			}
			want := map[Engine][]errcode.Code{
				EnginePostgres: {errcode.DatabaseDBNotFound},
				EngineMySQL:    {errcode.DatabaseDBNotFound, errcode.DatabaseAuthFailed},
			}[srv.engine]
			found := false
			for _, code := range want {
				found = found || res.Failed.Code == code
			}
			if !found {
				t.Fatalf("failed = %+v, want one of %v", res.Failed, want)
			}
		})
	}
}

// MySQL 8 serves TLS with a self-signed certificate: require connects,
// verify-full refuses it (the certificate names no host).
func TestLiveMySQLTLSModes(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EngineMySQL {
			continue
		}
		f := liveFixture(t)
		c := srv.conn()
		c.SSL.Mode = SSLRequire
		if res, _ := f.liveTest(&c); !res.OK {
			t.Fatalf("require: %+v", res)
		}
		c.SSL.Mode = SSLVerifyFull
		res, _ := f.liveTest(&c)
		if res.OK || res.Failed.Step != StepSSL || res.Failed.Code != errcode.DatabaseTLSFailed {
			t.Fatalf("verify-full against a self-signed certificate = %+v", res)
		}
	}
}

// A local MySQL 8 with SSL disabled still logs in when the connection is direct
// to loopback (the key-fetch rule). The refusal elsewhere is covered with a stub
// server: a live server's password cache can skip the full exchange.
func TestLiveMySQLWithoutSSLDirectLoopback(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EngineMySQL || !isLoopbackHost(srv.host) {
			continue
		}
		f := liveFixture(t)
		c := srv.conn()
		c.SSL = SSL{Mode: SSLDisable}
		// An empty caching_sha2 cache makes the server ask for the full exchange,
		// so the RSA key fetch really runs.
		flushAuthCache(t, srv)
		res, _ := f.liveTest(&c)
		if !res.OK {
			t.Fatalf("direct loopback without SSL: %+v", res)
		}
	}
}

// flushAuthCache empties the server's caching_sha2_password cache with FLUSH
// PRIVILEGES, as the root user over TLS (the throwaway root password of the CI
// service container).
func flushAuthCache(t *testing.T, srv liveServer) {
	t.Helper()
	cfg := mysql.NewConfig()
	cfg.User, cfg.Passwd = testRoot, "fugue-ci-only-root-password"
	cfg.Net, cfg.Addr = "tcp", net.JoinHostPort(srv.host, strconv.Itoa(srv.port))
	cfg.TLS = &tls.Config{MinVersion: tls.VersionTLS12}
	cfg.TLS.InsecureSkipVerify = true
	connector, err := mysql.NewConnector(cfg)
	if err != nil {
		t.Fatal(err)
	}
	db := sql.OpenDB(connector)
	defer closeQuietly(db)
	if _, err := db.ExecContext(t.Context(), "FLUSH PRIVILEGES"); err != nil {
		t.Fatalf("flush the authentication cache: %v", err)
	}
}
