package client_test

import (
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"testing"

	"github.com/syurodev/fugue/pkg/client"
)

// Linux dials a path starting with "@" as an abstract socket, which anyone may
// bind, while the file of that name is what would be checked (FUG-605). Both
// exist here, so only the refusal of a relative path keeps the token home.
// Not parallel: it changes the working directory.
func TestDialRefusesAnAbstractSocketDisguisedAsAFile(t *testing.T) {
	name := fmt.Sprintf("@fg605-%d", os.Getpid())
	dir := shortDir(t)
	file, err := new(net.ListenConfig).Listen(t.Context(), "unix", filepath.Join(dir, name))
	mustClientTest(t, err)
	t.Cleanup(func() { closeQuietly(file) })
	testSetMode(t, filepath.Join(dir, name), 0o600)
	abstract, err := new(net.ListenConfig).Listen(t.Context(), "unix", name)
	mustClientTest(t, err)
	t.Cleanup(func() { closeQuietly(abstract) })
	t.Chdir(dir)

	_, err = client.DialSession(testCtx(t), name, client.NewSessionToken(sessionTestValue))
	if !errors.Is(err, client.ErrUntrustedHost) {
		t.Fatalf("DialSession = %v, want ErrUntrustedHost", err)
	}
	assertNeverDialled(t, abstract, name)
}
