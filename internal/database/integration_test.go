package database

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"strconv"
	"strings"
	"sync"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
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
	return c
}

// proxyTunnels is a Tunnels whose Forward opens a loopback listener that copies
// to the real server: the loopback end of an SSH tunnel, without the SSH.
type proxyTunnels struct {
	t      *testing.T
	target string
	mu     sync.Mutex
	conns  []net.Conn
	ports  []string
}

func (p *proxyTunnels) ConfigScope(context.Context, string, string) (Scope, error) {
	return Scope{Kind: ScopeGlobal}, nil
}

func (p *proxyTunnels) Forward(ctx context.Context, _, _, _ string, _ int) (string, func(), error) {
	var lc net.ListenConfig
	ln, err := lc.Listen(ctx, "tcp4", "127.0.0.1:0")
	if err != nil {
		return "", nil, errcode.Wrap(errcode.Unavailable, "listen", err)
	}
	p.mu.Lock()
	p.ports = append(p.ports, ln.Addr().String())
	p.mu.Unlock()
	task := supervise.Go(ctx, "test.proxy-accept", func(ctx context.Context) error { return p.acceptLoop(ctx, ln) })
	return ln.Addr().String(), func() {
		closeQuietly(ln)
		p.mu.Lock()
		for _, c := range p.conns {
			closeQuietly(c)
		}
		p.mu.Unlock()
		if waitErr := task.Wait(); waitErr != nil {
			p.t.Error(waitErr)
		}
	}, nil
}

func (p *proxyTunnels) acceptLoop(ctx context.Context, ln net.Listener) error {
	for {
		local, err := ln.Accept()
		if errors.Is(err, net.ErrClosed) {
			return nil
		}
		if err != nil {
			return fmt.Errorf("accept: %w", err)
		}
		var d net.Dialer
		remote, err := d.DialContext(ctx, "tcp", p.target)
		if err != nil {
			closeQuietly(local)
			continue
		}
		p.mu.Lock()
		p.conns = append(p.conns, local, remote)
		p.mu.Unlock()
		supervise.Go(ctx, "test.proxy-copy", func(context.Context) error { return copyThrough(remote, local) })
		supervise.Go(ctx, "test.proxy-copy-back", func(context.Context) error { return copyThrough(local, remote) })
	}
}

// copyThrough copies until either end closes; that is how a tunnel ends, and
// the error of the closed end is reported to the task log only.
func copyThrough(dst, src net.Conn) error {
	if _, err := io.Copy(dst, src); err != nil {
		return fmt.Errorf("copy through the proxy: %w", err)
	}
	return nil
}

// liveFixture is a fixture with the real drivers and the real network.
func liveFixture(t *testing.T, tunnels Tunnels) *fixture {
	t.Helper()
	f := newFixture(t)
	f.opts.Drivers, f.opts.Net, f.opts.Tunnels = nil, nil, tunnels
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
			f := liveFixture(t, nil)
			c := srv.conn()
			res, events := f.liveTest(&c)
			if !res.OK || res.ServerVersion == "" {
				t.Fatalf("Test = %+v", res)
			}
			if diff := cmp.Diff(ok(StepTCP, StepSSL, StepAuth, StepDatabase, StepQuery), events); diff != "" {
				t.Fatalf("steps (-want +got):\n%s", diff)
			}
			wantMajor := map[Engine]string{EnginePostgres: "17", EngineMySQL: "8"}[srv.engine]
			if !strings.HasPrefix(res.ServerVersion, wantMajor) {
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
			tun := &proxyTunnels{t: t, target: net.JoinHostPort(srv.host, strconv.Itoa(srv.port))}
			f := liveFixture(t, tun)
			c := srv.conn()
			c.SSHConfigID = "ssh-any"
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
			tun := &proxyTunnels{t: t, target: net.JoinHostPort(srv.host, strconv.Itoa(srv.port))}
			f := liveFixture(t, tun)
			c := srv.conn()
			c.SSHConfigID = "ssh-any"
			saved := f.saveWithPasswordValue(&c, itPhrase)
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
			if len(tun.ports) != 1 {
				t.Fatalf("%d forwards for one pool", len(tun.ports))
			}
		})
	}
}

func (f *fixture) saveWithPasswordValue(c *Connection, pw string) Connection {
	f.t.Helper()
	out, err := f.svc.Save(f.t.Context(), &SaveInput{Config: *c, Secrets: Secrets{Password: redact.NewSecret(pw)}})
	if err != nil {
		f.t.Fatal(err)
	}
	return out
}

// A wrong password fails at the AUTH step with the typed code, and nothing the
// server says carries the password or the user.
func TestLiveWrongPasswordIsAuthFailedAndScrubbed(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			f := liveFixture(t, nil)
			c := srv.conn()
			const wrong = "definitely-not-the-password-5521"
			res, _, err := f.runTest(&TestInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(wrong)}})
			if err != nil || res.OK || res.Failed.Step != StepAuth || res.Failed.Code != errcode.DatabaseAuthFailed {
				t.Fatalf("Test = %+v, %v", res, err)
			}
			if strings.Contains(res.ServerMessage, wrong) || strings.Contains(res.ServerMessage, itUser) {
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
			f := liveFixture(t, nil)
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
		f := liveFixture(t, nil)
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
