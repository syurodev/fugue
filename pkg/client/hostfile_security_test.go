package client_test

import (
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/pkg/client"
)

func TestReadHostFileRejectsWritableDiscovery(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	testSetMode(t, dir, 0o700)
	path := filepath.Join(dir, "host.json")
	if err := os.WriteFile(path, []byte(`{"socket_path":"/tmp/socket"}`), 0o600); err != nil {
		t.Fatal(err)
	}
	testSetMode(t, path, 0o622)
	if _, err := client.ReadTrustedHostFile(dir); err == nil || errors.Is(err, client.ErrHostNotRunning) {
		t.Fatalf("writable discovery accepted or classified as absent: %v", err)
	}
}

func TestDialTrustedRejectsWritableSocket(t *testing.T) {
	t.Parallel()
	dir := shortDir(t)
	testSetMode(t, dir, 0o700)
	socket := filepath.Join(dir, "socket")
	listener, err := new(net.ListenConfig).Listen(t.Context(), "unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { closeQuietly(listener) })
	testSetMode(t, socket, 0o777)
	_, err = client.DialTrusted(t.Context(), socket, client.Params{Kind: client.KindApp})
	if !errors.Is(err, client.ErrUntrustedHost) {
		t.Fatalf("writable socket: %v", err)
	}
}

func TestDialTrustedAcceptsSameUserHost(t *testing.T) {
	t.Parallel()
	socket := serveHost(t, &fakeHandler{})
	testSetMode(t, filepath.Dir(socket), 0o700)
	testSetMode(t, socket, 0o600)
	conn, err := client.DialTrusted(t.Context(), socket, appParams())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(conn.Close)
}

func testSetMode(t *testing.T, path string, mode os.FileMode) {
	t.Helper()
	if err := os.Chmod(path, mode); err != nil {
		t.Fatal(err)
	}
}

func TestReadTrustedHostFileRejectsSymlink(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	testSetMode(t, dir, 0o700)
	target := filepath.Join(dir, "target")
	if err := os.WriteFile(target, []byte(`{"socket_path":"/tmp/socket"}`), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("target", filepath.Join(dir, "host.json")); err != nil {
		t.Fatal(err)
	}
	if _, err := client.ReadTrustedHostFile(dir); err == nil {
		t.Fatal("symlinked discovery accepted")
	}
}

func TestTrustedDiscoveryParsesAndRejectsInvalidContents(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	testSetMode(t, dir, 0o700)
	path := filepath.Join(dir, "host.json")
	if _, err := client.ReadTrustedHostFile(dir); !errors.Is(err, client.ErrHostNotRunning) {
		t.Fatalf("missing discovery: %v", err)
	}
	for _, tc := range []struct {
		content string
		valid   bool
	}{
		{`{"socket_path":"/some/socket"}`, true},
		{`{`, false},
		{`{}`, false},
		{strings.Repeat("a", 65537), false},
	} {
		if err := os.WriteFile(path, []byte(tc.content), 0o600); err != nil {
			t.Fatal(err)
		}
		hf, err := client.ReadTrustedHostFile(dir)
		if tc.valid && (err != nil || hf.SocketPath != "/some/socket") {
			t.Fatalf("valid discovery: %v, %v", hf, err)
		}
		if !tc.valid && err == nil {
			t.Fatal("invalid discovery accepted")
		}
	}
}

func TestTrustedDialRejectsUnsafeOrMissingSocketPaths(t *testing.T) {
	t.Parallel()
	dir := shortDir(t)
	testSetMode(t, dir, 0o700)
	socket := filepath.Join(dir, "socket")
	_, err := client.DialTrusted(t.Context(), socket, appParams())
	if !hostAbsentOrUnavailable(err) {
		t.Fatalf("missing socket: %v", err)
	}
	_, err = client.DialTrusted(t.Context(), filepath.Join(dir, "missing", "socket"), appParams())
	if !errors.Is(err, client.ErrHostNotRunning) {
		t.Fatalf("missing socket directory: %v", err)
	}
	testSetMode(t, dir, 0o777)
	_, err = client.DialTrusted(t.Context(), socket, appParams())
	if !errors.Is(err, client.ErrUntrustedHost) {
		t.Fatalf("unsafe socket directory: %v", err)
	}
	testSetMode(t, dir, 0o700)
	listener, err := new(net.ListenConfig).Listen(t.Context(), "unix", socket)
	mustClientTest(t, err)
	unixListener, ok := listener.(*net.UnixListener)
	if !ok {
		t.Fatal("expected a Unix listener")
	}
	unixListener.SetUnlinkOnClose(false)
	mustClientTest(t, listener.Close())
	testSetMode(t, socket, 0o600)
	_, err = client.DialTrusted(t.Context(), socket, appParams())
	if !hostAbsentOrUnavailable(err) {
		t.Fatalf("stale socket: %v", err)
	}
}

// A host that dies while a client probes it reads as "unavailable", whether it
// closes the connection before replying, with or without unread bytes (FUG-438).
func TestTrustedDialMapsAHostDyingMidProbeToHostUnavailable(t *testing.T) {
	t.Parallel()
	for name, drain := range map[string]bool{"closed before reading": false, "closed after reading the preface": true} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			dir := shortDir(t)
			testSetMode(t, dir, 0o700)
			socket := filepath.Join(dir, "socket")
			listener, err := new(net.ListenConfig).Listen(t.Context(), "unix", socket)
			mustClientTest(t, err)
			testSetMode(t, socket, 0o600)
			// httptest runs and stops the serve loop itself, so the test needs no
			// bare go (fuguevet); the loop never receives a connection.
			var protos http.Protocols
			protos.SetHTTP2(true)
			protos.SetUnencryptedHTTP2(true)
			srv := httptest.NewUnstartedServer(http.NotFoundHandler())
			logClose(t, srv.Listener)
			srv.Listener = &droppingListener{Listener: listener, drain: drain}
			srv.Config.Protocols = &protos
			srv.Start()
			t.Cleanup(srv.Close)
			_, err = client.DialTrusted(t.Context(), socket, appParams())
			if !errors.Is(err, client.ErrHostUnavailable) || errors.Is(err, client.ErrHostNotRunning) {
				t.Fatalf("host that drops the probe: %v, want ErrHostUnavailable", err)
			}
		})
	}
}

// droppingListener accepts connections and closes each one without replying;
// it never hands one to the server, so Accept blocks until the listener closes.
type droppingListener struct {
	net.Listener
	drain bool
}

func (l *droppingListener) Accept() (net.Conn, error) {
	for {
		conn, err := l.Listener.Accept()
		if err != nil {
			return nil, fmt.Errorf("accept: %w", err)
		}
		if l.drain {
			if _, err = conn.Read(make([]byte, 1)); err != nil {
				logCloseQuiet(conn)
				continue
			}
		}
		logCloseQuiet(conn)
	}
}

// logCloseQuiet closes a connection from the serve goroutine, where the test's
// logger must not be used; a close error has nothing to act on.
func logCloseQuiet(c io.Closer) {
	if err := c.Close(); err != nil {
		return
	}
}

func logClose(t *testing.T, c io.Closer) {
	t.Helper()
	if err := c.Close(); err != nil {
		t.Logf("close: %v", err)
	}
}

// hostAbsentOrUnavailable accepts either "host is there-not" answer: on a
// closed listener the kernel may report a refusal or a reset (FUG-438). Trust
// errors are never accepted.
func hostAbsentOrUnavailable(err error) bool {
	return errors.Is(err, client.ErrHostNotRunning) || errors.Is(err, client.ErrHostUnavailable)
}
