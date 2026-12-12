package sshconn

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/pem"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"log/slog"
	"net"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

// env is a configuration pointing at a fake SSH server whose host key is
// trusted, with an echo server as the tunnel's far end.
type env struct {
	*fixture
	srv     *fakeSSH
	echo    *echoServer
	signer  ssh.Signer
	keyPath string
	cfg     Config
	logs    *testutil.SyncBuffer
}

// writeKey writes a new ed25519 private key, optionally protected by a
// passphrase, and returns its path and signer.
func writeKey(t *testing.T, dir, name, passphrase string) (string, ssh.Signer) {
	t.Helper()
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	var block *pem.Block
	if passphrase == "" {
		block, err = ssh.MarshalPrivateKey(priv, "")
	} else {
		block, err = ssh.MarshalPrivateKeyWithPassphrase(priv, "", []byte(passphrase))
	}
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, name)
	writeFileT(t, path, pem.EncodeToMemory(block))
	signer, err := ssh.NewSignerFromKey(priv)
	if err != nil {
		t.Fatal(err)
	}
	if signer.PublicKey().Type() != ssh.KeyAlgoED25519 || len(pub) == 0 {
		t.Fatal("unexpected key")
	}
	return path, signer
}

func authorizing(keys ...ssh.Signer) func(string, ssh.PublicKey) bool {
	return func(_ string, k ssh.PublicKey) bool {
		for _, s := range keys {
			if bytes.Equal(s.PublicKey().Marshal(), k.Marshal()) {
				return true
			}
		}
		return false
	}
}

// newEnv saves a key-file configuration for a fake server and trusts the
// server's host key.
func newEnv(t *testing.T) *env {
	t.Helper()
	return newEnvWith(t, "")
}

func newEnvWith(t *testing.T, passphrase string) *env {
	t.Helper()
	e := newEnvUntrusted(t, passphrase)
	e.trust(e.cfg.ID, e.srv)
	return e
}

// newEnvUntrusted is newEnv without the Trust: the host key is unknown.
func newEnvUntrusted(t *testing.T, passphrase string) *env {
	t.Helper()
	logs := &testutil.SyncBuffer{}
	f := newFixture(t)
	f.opts.Logger = slog.New(slog.NewTextHandler(logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	f.svc = f.build()
	keyPath, signer := writeKey(t, t.TempDir(), "id_ed25519", passphrase)
	srv := startFakeSSH(t, newHostSigner(t), authorizing(signer))
	e := &env{fixture: f, srv: srv, echo: startEcho(t), signer: signer, keyPath: keyPath, logs: logs}
	e.cfg = f.save(&Config{
		Name: "bastion", Host: loopback, Port: srv.port, User: testSSHUser, Auth: AuthKeyFile,
		KeyPath: keyPath, SaveMode: SaveForever, Scope: Scope{Kind: ScopeGlobal},
	})
	return e
}

func (e *env) trust(id string, srv *fakeSSH) {
	e.t.Helper()
	if _, err := e.svc.TrustHostKey(e.t.Context(), id, "", ssh.FingerprintSHA256(srv.hostKey.PublicKey())); err != nil {
		e.t.Fatal(err)
	}
}

// forward opens a forward to the echo server through configuration id.
func (e *env) forward(id string) (string, func(), error) {
	return e.svc.Forward(e.t.Context(), id, "", loopback, e.echo.port)
}

func (e *env) mustForward(id string) (string, func()) {
	e.t.Helper()
	addr, rel, err := e.forward(id)
	if err != nil {
		e.t.Fatalf("Forward: %v", err)
	}
	return addr, rel
}

// roundTrip sends msg through the forward and reads the echo, failing the test
// rather than hanging.
func roundTrip(t *testing.T, addr, msg string) error {
	t.Helper()
	var d net.Dialer
	conn, err := d.DialContext(t.Context(), "tcp", addr)
	if err != nil {
		return fmt.Errorf("dial the forward: %w", err)
	}
	defer closeQuietly(conn)
	done := make(chan error, 1)
	supervise.Go(t.Context(), "test.roundtrip", func(context.Context) error {
		done <- echoOnce(conn, msg)
		return nil
	})
	if err = testutil.Await(t, done); err != nil {
		return fmt.Errorf("round trip: %w", err)
	}
	return nil
}

func echoOnce(conn net.Conn, msg string) error {
	if _, err := conn.Write([]byte(msg)); err != nil {
		return fmt.Errorf("write: %w", err)
	}
	buf := make([]byte, len(msg))
	if _, err := io.ReadFull(conn, buf); err != nil {
		return fmt.Errorf("read: %w", err)
	}
	if string(buf) != msg {
		return io.ErrUnexpectedEOF
	}
	return nil
}

func (e *env) waitEnded() {
	e.t.Helper()
	testutil.Poll(e.t, "the server saw the client go", func() bool { return e.srv.ended.Load() >= 1 })
}

// startTask runs fn as a supervised task that ends with the test.
func startTask(t *testing.T, fn func()) {
	t.Helper()
	supervise.Go(t.Context(), "test.task", func(context.Context) error {
		fn()
		return nil
	})
}

func (m *manager) hubCount() int {
	m.mu.Lock()
	defer m.mu.Unlock()
	return len(m.hubs)
}

func splitHostPort(t *testing.T, addr string) (string, string) {
	t.Helper()
	h, p, err := net.SplitHostPort(addr)
	if err != nil {
		t.Fatal(err)
	}
	return h, p
}

// The file helpers go through os.Root so the tests read and write only what
// they name.
func inDir(t *testing.T, path string, fn func(root *os.Root, name string) error) {
	t.Helper()
	root, err := os.OpenRoot(filepath.Dir(path))
	if err != nil {
		t.Fatal(err)
	}
	defer closeQuietly(root)
	if err = fn(root, filepath.Base(path)); err != nil {
		t.Fatal(err)
	}
}

func readFileT(t *testing.T, path string) []byte {
	t.Helper()
	var data []byte
	inDir(t, path, func(root *os.Root, name string) (err error) {
		data, err = root.ReadFile(name)
		if err != nil {
			return fmt.Errorf("read: %w", err)
		}
		return nil
	})
	return data
}

func writeFileT(t *testing.T, path string, data []byte) {
	t.Helper()
	inDir(t, path, func(root *os.Root, name string) error {
		if err := root.WriteFile(name, data, 0o600); err != nil {
			return fmt.Errorf("write: %w", err)
		}
		return nil
	})
}

func chmodT(t *testing.T, path string, mode os.FileMode) {
	t.Helper()
	inDir(t, path, func(root *os.Root, name string) error { return root.Chmod(name, mode) })
}

// mkdirAllT makes the directory path, whose parent must exist; an existing
// directory is fine.
func mkdirAllT(t *testing.T, path string) {
	t.Helper()
	inDir(t, path, func(root *os.Root, name string) error {
		if err := root.Mkdir(name, 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
			return fmt.Errorf("mkdir: %w", err)
		}
		return nil
	})
}
