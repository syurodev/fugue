//go:build linux || darwin

package client

import (
	"errors"
	"io"
	"net"
	"os"
	"path/filepath"
	"testing"
)

// A second user cannot be created in a test, so the expected uid is moved
// instead of the peer's: the listener is then a foreign peer (FUG-605). The
// name is short because t.TempDir puts it into the socket path (sun_path).
func TestDialPeerForeignUID(t *testing.T) {
	t.Parallel()
	listener, err := new(net.ListenConfig).Listen(t.Context(), "unix", filepath.Join(t.TempDir(), "s"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { closeBestEffort(listener) })

	conn, err := dialPeer(t.Context(), listener.Addr().String(), os.Getuid()+1)
	if !errors.Is(err, ErrUntrustedHost) || conn != nil {
		t.Fatalf("a foreign peer = %v, %v, want ErrUntrustedHost and no connection", conn, err)
	}
	accepted, err := listener.Accept()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { closeBestEffort(accepted) })
	if got, err := io.ReadAll(accepted); err != nil || len(got) != 0 {
		t.Fatalf("the refused peer received %d bytes, %v", len(got), err)
	}
}
