//go:build linux || darwin

package client_test

import (
	"errors"
	"io"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/pkg/client"
)

// The session token is a credential: a socket that fails the trust check must
// not even be connected to (FUG-605).
func TestDialSessionSendsNothingToAnUntrustedSocket(t *testing.T) {
	t.Parallel()
	for name, spoil := range map[string]func(t *testing.T, dir, socket string) string{
		"directory 0755": func(t *testing.T, dir, socket string) string {
			t.Helper()
			testSetMode(t, dir, 0o755)
			return socket
		},
		"socket 0666": func(t *testing.T, _, socket string) string {
			t.Helper()
			testSetMode(t, socket, 0o666)
			return socket
		},
		"symlinked directory": func(t *testing.T, dir, _ string) string {
			t.Helper()
			alias := dir + "-alias"
			mustClientTest(t, os.Symlink(dir, alias))
			t.Cleanup(func() { removeQuietly(alias) })
			return filepath.Join(alias, "socket")
		},
		// Cleaned, the directory checked is the private one; the kernel
		// applies ".." to the link's target and reaches the open one.
		"dot-dot behind a symlink": func(t *testing.T, dir, _ string) string {
			t.Helper()
			private, sub := shortDir(t), filepath.Join(dir, "sub")
			mustClientTest(t, os.Mkdir(sub, 0o700))
			t.Cleanup(func() { removeQuietly(sub) })
			link := filepath.Join(private, "up")
			mustClientTest(t, os.Symlink(sub, link))
			t.Cleanup(func() { removeQuietly(link) })
			testSetMode(t, dir, 0o755)
			return link + "/../socket"
		},
		"symlinked socket": func(t *testing.T, dir, socket string) string {
			t.Helper()
			link := filepath.Join(dir, "link")
			mustClientTest(t, os.Symlink(socket, link))
			t.Cleanup(func() { removeQuietly(link) })
			return link
		},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			dir := shortDir(t)
			socket := filepath.Join(dir, "socket")
			listener, err := new(net.ListenConfig).Listen(t.Context(), "unix", socket)
			mustClientTest(t, err)
			t.Cleanup(func() { closeQuietly(listener) })
			testSetMode(t, socket, 0o600)
			dialled := spoil(t, dir, socket)

			_, err = client.DialSession(testCtx(t), dialled, client.NewSessionToken(sessionTestValue))
			if !errors.Is(err, client.ErrUntrustedHost) {
				t.Fatalf("DialSession = %v, want ErrUntrustedHost", err)
			}
			if strings.Contains(err.Error(), sessionTestValue) {
				t.Fatal("the error contains the token")
			}
			assertNeverDialled(t, listener, socket)
		})
	}
}

// assertNeverDialled proves no earlier connection reached the listener, without
// a timeout: unix connections are accepted in the order they were made, so the
// first one accepted must be this function's own.
func assertNeverDialled(t *testing.T, listener net.Listener, socket string) {
	t.Helper()
	const marker = "sentinel"
	own, err := new(net.Dialer).DialContext(t.Context(), "unix", socket)
	mustClientTest(t, err)
	_, err = io.WriteString(own, marker)
	mustClientTest(t, err)
	mustClientTest(t, own.Close())
	first, err := listener.Accept()
	mustClientTest(t, err)
	t.Cleanup(func() { closeQuietly(first) })
	got, err := io.ReadAll(first)
	mustClientTest(t, err)
	if string(got) != marker {
		t.Fatalf("the refused socket was dialled: the first connection carried %d bytes", len(got))
	}
}
