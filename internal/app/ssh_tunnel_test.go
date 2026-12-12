package app

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/pem"
	"errors"
	"io"
	"net"
	"os"
	"path/filepath"
	"testing"
	"time"

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

var errMiniRefused = errors.New("refused")

func closeMini(c io.Closer) {
	if err := c.Close(); err != nil {
		return
	}
}

// miniSSH is an SSH server on loopback that accepts one key and echoes on
// direct-tcpip channels, enough to prove the app wires the tunnel manager to
// the real secret store.
type miniSSH struct {
	port int
	host ssh.Signer
}

func startMiniSSH(t *testing.T, client ssh.PublicKey) *miniSSH {
	t.Helper()
	_, hostPriv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	host, err := ssh.NewSignerFromKey(hostPriv)
	if err != nil {
		t.Fatal(err)
	}
	cfg := &ssh.ServerConfig{PublicKeyCallback: func(_ ssh.ConnMetadata, k ssh.PublicKey) (*ssh.Permissions, error) {
		if string(k.Marshal()) == string(client.Marshal()) {
			return &ssh.Permissions{}, nil
		}
		return nil, errMiniRefused
	}}
	cfg.AddHostKey(host)
	var lc net.ListenConfig
	ln, err := lc.Listen(t.Context(), "tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan struct{})
	supervise.Go(t.Context(), "minissh.accept", func(ctx context.Context) error {
		defer close(done)
		for {
			c, aerr := ln.Accept()
			if aerr != nil {
				return nil
			}
			supervise.Go(ctx, "minissh.conn", func(ctx context.Context) error {
				serveMini(ctx, c, cfg)
				return nil
			})
		}
	})
	t.Cleanup(func() {
		closeMini(ln)
		<-done
	})
	addr, ok := ln.Addr().(*net.TCPAddr)
	if !ok {
		t.Fatalf("listener address %v is not TCP", ln.Addr())
	}
	return &miniSSH{port: addr.Port, host: host}
}

func echoMini(ch ssh.Channel) {
	if _, err := io.Copy(ch, ch); err != nil {
		return
	}
}

func serveMini(ctx context.Context, raw net.Conn, cfg *ssh.ServerConfig) {
	sc, chans, reqs, err := ssh.NewServerConn(raw, cfg)
	if err != nil {
		closeMini(raw)
		return
	}
	defer closeMini(sc)
	supervise.Go(ctx, "minissh.reqs", func(context.Context) error {
		ssh.DiscardRequests(reqs)
		return nil
	})
	for nc := range chans {
		ch, creqs, aerr := nc.Accept()
		if aerr != nil {
			continue
		}
		supervise.Go(ctx, "minissh.discard", func(context.Context) error {
			ssh.DiscardRequests(creqs)
			return nil
		})
		supervise.Go(ctx, "minissh.chan", func(context.Context) error {
			if nc.ChannelType() == "direct-tcpip" {
				echoMini(ch)
			}
			closeMini(ch)
			return nil
		})
	}
}

// writeProtectedKey writes a passphrase-protected ed25519 key and returns its
// path and public key.
func writeProtectedKey(t *testing.T, passphrase string) (string, ssh.PublicKey) {
	t.Helper()
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	block, err := ssh.MarshalPrivateKeyWithPassphrase(priv, "", []byte(passphrase))
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "id_test")
	root, err := os.OpenRoot(filepath.Dir(path))
	if err != nil {
		t.Fatal(err)
	}
	defer closeMini(root)
	if err = root.WriteFile(filepath.Base(path), pem.EncodeToMemory(block), 0o600); err != nil {
		t.Fatal(err)
	}
	key, err := ssh.NewPublicKey(pub)
	if err != nil {
		t.Fatal(err)
	}
	return path, key
}

// echoThrough sends a word through addr and returns what comes back.
func echoThrough(t *testing.T, addr string) string {
	t.Helper()
	var d net.Dialer
	conn, err := d.DialContext(t.Context(), "tcp", addr)
	if err != nil {
		t.Fatal(err)
	}
	defer closeMini(conn)
	got := make(chan string, 1)
	supervise.Go(t.Context(), "test.echo", func(context.Context) error {
		buf := make([]byte, 4)
		if _, werr := conn.Write([]byte("echo")); werr == nil {
			if _, rerr := io.ReadFull(conn, buf); rerr != nil {
				buf = nil
			}
		}
		got <- string(buf)
		return nil
	})
	return testutil.Await(t, got)
}

// The host composes the tunnel manager with the real secret store: a key
// passphrase saved FOREVER is read back through OwnedSecretValue, Test and
// Forward both work, and a vault lock closes the tunnel.
func TestSSHTunnelUsesTheSecretStore(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	ctx := t.Context()
	unlockCheapVault(t, hp)
	svc, err := hp.rt.SSHConfigService()
	if err != nil {
		t.Fatal(err)
	}
	keyPath, clientKey := writeProtectedKey(t, testSSHCanary)
	srv := startMiniSSH(t, clientKey)

	cfg := sshTestConfig("tunnel")
	cfg.Host, cfg.Port, cfg.KeyPath = "127.0.0.1", srv.port, keyPath
	saved, err := svc.Save(ctx, testAppPrincipal, &SSHSaveInput{Config: cfg, Secret: redact.NewSecret(testSSHCanary)})
	if err != nil {
		t.Fatal(err)
	}
	if _, err = svc.TrustHostKey(ctx, testAppPrincipal, saved.ID, "", ssh.FingerprintSHA256(srv.host.PublicKey())); err != nil {
		t.Fatal(err)
	}
	res, err := svc.Test(ctx, testAppPrincipal, saved.ID, "", nil)
	if err != nil || !res.OK {
		t.Fatalf("Test = %+v, %v", res, err)
	}
	addr, release, err := svc.Forward(ctx, saved.ID, "", "127.0.0.1", srv.port)
	if err != nil {
		t.Fatal(err)
	}
	defer release()
	if reply := echoThrough(t, addr); reply != "echo" {
		t.Fatalf("echo = %q", reply)
	}
	hp.Vault().Lock()
	testutil.Poll(t, "the tunnel closes on lock", func() bool {
		var d net.Dialer
		c, derr := d.DialContext(ctx, "tcp", addr)
		if derr != nil {
			return true
		}
		closeMini(c)
		return false
	})
}
