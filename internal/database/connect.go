package database

import (
	"context"
	"net"
	"strconv"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	// ConnectTimeout bounds one connection attempt: the tunnel, the TCP
	// connect, TLS and authentication together.
	ConnectTimeout = 15 * time.Second
	// forwardAttempts is how many times a pool opens a tunnel forward before it
	// gives up, with forwardBackoff doubling between attempts. A new Forward
	// clears the tunnel's reconnect guard, so a tight loop against a server
	// that keeps dropping would reconnect without limit.
	forwardAttempts = 3
	forwardBackoff  = time.Second
)

// target is where a connection attempt dials: the database host itself, or the
// loopback end of an SSH tunnel.
type target struct {
	addr string
	// tunneled says the address is a tunnel's loopback port; a failure to dial
	// it means the tunnel is gone and the pool must not be kept.
	tunneled bool
	release  func()
}

// closeTunnel releases the forward of a tunneled target; a direct one holds
// nothing.
func (t *target) closeTunnel() {
	if t.release != nil {
		t.release()
	}
}

// forward opens the tunnel of a connection, or returns the direct address.
// Every Forward gets a new local port: a released one is never reused.
func (s *Service) forward(ctx context.Context, c *Connection, workspaceID string, attempts int) (target, error) {
	direct := net.JoinHostPort(c.Host, strconv.Itoa(c.Port))
	if c.SSHConfigID == "" {
		return target{addr: direct}, nil
	}
	if s.tunnels == nil {
		return target{}, newTunnelError("")
	}
	var lastCode errcode.Code
	for attempt := range attempts {
		if attempt > 0 {
			if err := clock.Sleep(ctx, s.clk, forwardBackoff<<(attempt-1)); err != nil {
				return target{}, newTunnelError(lastCode)
			}
		}
		addr, release, err := s.tunnels.Forward(ctx, c.SSHConfigID, workspaceID, c.Host, c.Port)
		if err == nil {
			return target{addr: addr, tunneled: true, release: release}, nil
		}
		lastCode = errcode.CodeOf(err)
		if !retryableTunnel(lastCode) || ctx.Err() != nil {
			break
		}
	}
	return target{}, newTunnelError(lastCode)
}

// retryableTunnel says whether another Forward may succeed: a host key or an
// authentication problem will not go away by asking again.
func retryableTunnel(code errcode.Code) bool {
	return code == errcode.SSHConnectFailed || code == errcode.Unavailable
}

// newTunnelError is the failure to open a tunnel; ssh is the code the SSH
// service gave, kept so the client can send the user to the right fix.
func newTunnelError(ssh errcode.Code) *ConnectError {
	e := newConnectError(errcode.DatabaseTunnelFailed, "", &Spec{})
	e.TunnelCode = string(ssh)
	return e
}

// spec assembles the driver's input. The password is owned by the spec from
// here on: the caller zeroes it when the pool or the test is done.
func (s *Service) spec(c *Connection, t *target, password, keyPassword []byte, onTunnelFail func()) (*Spec, error) {
	tlsCfg, err := s.tlsConfig(c, keyPassword)
	if err != nil {
		return nil, err
	}
	sp := &Spec{User: c.User, Database: c.Database, TLS: tlsCfg, DirectLoopback: !t.tunneled && c.SSHConfigID == "" && isLoopbackHost(c.Host)}
	if c.Auth == AuthUserPassword {
		sp.Password = password
	}
	addr, tunneled := t.addr, t.tunneled
	sp.Dial = func(ctx context.Context) (net.Conn, error) {
		conn, dialErr := s.net.DialContext(ctx, "tcp", addr)
		switch {
		case dialErr == nil && sp.DirectLoopback && !isLoopbackConn(conn):
			// "localhost" resolved somewhere else: the key fetch is allowed only
			// on a loopback connection, whatever the name said.
			closeQuietly(conn)
			return nil, errcode.New(errcode.DatabaseUnreachable, "the host did not resolve to a loopback address")
		case dialErr == nil:
			return conn, nil
		case tunneled:
			if onTunnelFail != nil {
				onTunnelFail()
			}
			return nil, errcode.Wrap(errcode.DatabaseTunnelFailed, "dial the tunnel", dialErr)
		default:
			return nil, errcode.Wrap(errcode.CodeOf(dialErr), "dial the database", dialErr)
		}
	}
	return sp, nil
}

// driverFor returns the driver of an engine.
func (s *Service) driverFor(e Engine) (Driver, error) {
	d, ok := s.drivers[e]
	if !ok {
		return nil, invalid("engine must be postgres or mysql")
	}
	return d, nil
}

// openPool loads a stored connection and opens its pool (for key.db, when set, instead of the connection's own database): it resolves the
// secrets, forwards the tunnel, builds the TLS configuration and connects once.
// It runs in the pool manager's open task and holds no transaction while it
// calls the SSH service, the secret store or the network.
func (s *Service) openPool(ctx context.Context, key poolKey, workspaceID string, onTunnelFail func()) (Handle, *Spec, func(), error) {
	if _, err := s.requireUnlocked(); err != nil {
		return nil, nil, nil, err
	}
	r, err := loadVisible(ctx, s.db, key.conn, workspaceID)
	if err != nil {
		return nil, nil, nil, err
	}
	c, b, err := s.open(&r)
	if err != nil {
		return nil, nil, nil, err
	}
	if key.db != "" && (c.Engine != EnginePostgres || c.Database != "") {
		// A Save since the request pinned a database or changed the engine.
		return nil, nil, nil, errcode.New(errcode.InvalidArgument, "the connection no longer reads other databases")
	}
	extra := key.db
	if extra != "" {
		// An extra pool is the stored connection with another database: the
		// endpoint, tunnel, TLS and secrets are resolved the same way.
		c.Database = extra
	}
	password, keyPassword, err := s.storedSecrets(ctx, &c, &b)
	if err != nil {
		return nil, nil, nil, err
	}
	defer clear(keyPassword)
	// The tunnel is asked for in the connection's own scope, never the caller's.
	h, spec, release, err := s.connect(ctx, &c, r.scopeID, password, keyPassword, extra != "", onTunnelFail)
	if err != nil || extra == "" {
		return h, spec, release, err
	}
	// The name is checked again against the server this row reaches.
	if verr := verifyExtra(ctx, h, extra); verr != nil {
		closeHandle(h, spec, release)
		return nil, nil, nil, verr
	}
	return h, spec, release, nil
}

// storedSecrets resolves both secrets of a stored connection. A connection with
// user_password auth and no password fails with password_required.
func (s *Service) storedSecrets(ctx context.Context, c *Connection, b *body) (password, keyPassword []byte, err error) {
	if c.Auth == AuthUserPassword {
		if password, err = s.resolveSecret(ctx, c, b, kindPassword); err != nil {
			return nil, nil, err
		}
		if len(password) == 0 {
			return nil, nil, errcode.New(errcode.DatabasePasswordRequired, "the connection needs a password")
		}
	}
	if c.SSL.KeyPath != "" {
		if keyPassword, err = s.resolveSecret(ctx, c, b, kindKeyPassword); err != nil {
			clear(password)
			return nil, nil, err
		}
	}
	return password, keyPassword, nil
}

// connect opens a pool for c. On success the handle owns password (through the
// spec) and release closes the tunnel; on failure both are cleaned up.
func (s *Service) connect(ctx context.Context, c *Connection, workspaceID string, password, keyPassword []byte, readOnly bool, onTunnelFail func()) (Handle, *Spec, func(), error) {
	drv, err := s.driverFor(c.Engine)
	if err != nil {
		clear(password)
		return nil, nil, nil, err
	}
	t, err := s.forward(ctx, c, workspaceID, forwardAttempts)
	if err != nil {
		clear(password)
		return nil, nil, nil, err
	}
	spec, err := s.spec(c, &t, password, keyPassword, onTunnelFail)
	if err != nil {
		clear(password)
		t.closeTunnel()
		return nil, nil, nil, err
	}
	spec.ReadOnly = readOnly
	octx, cancel := context.WithTimeout(ctx, ConnectTimeout)
	defer cancel()
	h, err := drv.Open(octx, spec)
	if err != nil {
		clear(password)
		t.closeTunnel()
		return nil, nil, nil, errcode.Wrap(errcode.CodeOf(err), "open the database pool", err)
	}
	return h, spec, t.release, nil
}

// isLoopbackConn reports whether the far end of conn is a loopback IP.
func isLoopbackConn(conn net.Conn) bool {
	addr, ok := conn.RemoteAddr().(*net.TCPAddr)
	return ok && addr.IP.IsLoopback()
}
