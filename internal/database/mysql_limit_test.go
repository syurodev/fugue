package database

import (
	"net"
	"syscall"
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
)

// FUG-305: the wrapper of a socket must keep the driver's liveness probe working,
// and the wrapper of anything else must not break it.
func TestLimitedConnKeepsTheSyscallConnOfASocket(t *testing.T) {
	t.Parallel()
	ln := loopbackListener(t)
	sock, err := dialTo(ln.Addr().String())(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	defer closeQuietly(sock)

	wrapped, lc := wrapLimited(sock, false)
	sc, ok := wrapped.(syscall.Conn)
	if !ok {
		t.Fatalf("%T over a socket has no SyscallConn: the driver skips its liveness probe", wrapped)
	}
	raw, err := sc.SyscallConn()
	if err != nil {
		t.Fatal(err)
	}
	if err := raw.Control(func(fd uintptr) {
		if fd == 0 {
			t.Error("no file descriptor under the wrapper")
		}
	}); err != nil {
		t.Fatal(err)
	}
	if lc == nil || lc.Conn != sock {
		t.Fatal("the limiter is not the one over the socket")
	}

	pipe, other := net.Pipe()
	defer closeQuietly(pipe)
	defer closeQuietly(other)
	if wrapped, _ = wrapLimited(pipe, false); wrapped == nil {
		t.Fatal("no wrapper")
	} else if _, ok := wrapped.(syscall.Conn); ok {
		t.Fatal("a conn with no socket got a SyscallConn: the driver would count it dead")
	}
}

// openTLSSession opens a session connection to a stub that answers every query
// with one row, over TLS in mode require (no certificate check).
func openTLSSession(t *testing.T, stub *mysqlStub) *myLink {
	t.Helper()
	f := newFixture(t)
	tlsCfg, err := f.svc.tlsConfig(sslConn(SSLRequire, nil), nil)
	if err != nil {
		t.Fatal(err)
	}
	spec := mysqlSpec(stub.addr())
	spec.TLS = tlsCfg
	h, err := mysqlDriver{}.Open(t.Context(), spec)
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	t.Cleanup(h.Close)
	conn, err := h.OpenConn(t.Context())
	if err != nil {
		t.Fatalf("OpenConn: %v", err)
	}
	link, ok := conn.(*myLink)
	if !ok {
		t.Fatalf("OpenConn returned %T", conn)
	}
	return link
}

// FUG-305: under TLS the host sees only ciphertext, so the bound is a count of the
// bytes of one row. A row that never ends fails the connection at about the
// bound, and the host does not read on.
func TestMySQLSessionUnderTLSBoundsOneEndlessRow(t *testing.T) {
	t.Parallel()
	p := newPKI(t, testHost)
	stub := startMySQLStub(t, &mysqlStub{tlsConfig: p.serverConfig(false), oneRow: "1"})
	link := openTLSSession(t, stub)
	defer link.Discard(t.Context())
	rs, err := link.Query(t.Context(), "SELECT 'ENDLESS'")
	if err == nil {
		for rs.Next() {
		}
		err = rs.Err()
		rs.Close(t.Context())
	}
	if err == nil {
		t.Fatal("a row that never ends was read to its end")
	}
	testutil.Await(t, stub.endlessDone)
	limit := int64(mysqlMaxPacketBytes + mysqlTLSRowSlack)
	// The socket buffers hold some more of what the stub wrote before the close.
	if sent := stub.sent.Load(); sent < limit/2 || sent > limit+64<<20 {
		t.Fatalf("the stub sent %d bytes before the connection failed, want about %d", sent, limit)
	}
}

// FUG-305: many small rows are not one big one: the count restarts at each row.
func TestLimitedConnRowResetUnderTLS(t *testing.T) {
	t.Parallel()
	lc := (&limitedConn{responseLimit: 100}).perRow()
	lc.responseLimit = 100
	for range 10 {
		lc.resetRow()
		if !lc.account(make([]byte, 60)) {
			t.Fatal("a row under the limit was refused")
		}
	}
	if lc.account(make([]byte, 60)) {
		t.Fatal("60 more bytes in the same row passed the limit")
	}
}

// FUG-305: the pool of a session closes with the session, so one connection is
// all a session ever holds.
func TestMySQLSessionPoolClosesWithTheSession(t *testing.T) {
	t.Parallel()
	p := newPKI(t, testHost)
	stub := startMySQLStub(t, &mysqlStub{tlsConfig: p.serverConfig(false), oneRow: "1"})
	link := openTLSSession(t, stub)
	if got := link.own.Stats(); got.MaxOpenConnections != 1 || got.OpenConnections != 1 {
		t.Fatalf("the session pool = %+v, want one connection", got)
	}
	link.Discard(t.Context())
	if got := link.own.Stats().OpenConnections; got != 0 {
		t.Fatalf("%d connections stay open after Discard", got)
	}
	if err := link.own.PingContext(t.Context()); err == nil {
		t.Fatal("the pool of a discarded session is still open")
	}
}
