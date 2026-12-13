package database

import (
	"bytes"
	"context"
	"crypto/tls"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

func sslConn(mode SSLMode, p *pki) *Connection {
	c := pgConn("tls")
	c.SSL = SSL{Mode: mode}
	if p != nil {
		c.SSL.CAPath = p.caPath
	}
	return &c
}

// handshake runs a TLS client with cfg against a server over a loopback socket,
// the way a driver upgrades a connection to a tunnel's 127.0.0.1 port, and
// returns the client's result. A socket buffers, which a synchronous pipe does
// not: both ends may write an alert at once.
func handshake(t *testing.T, cfg, server *tls.Config) (*tls.Conn, error) {
	t.Helper()
	ln := loopbackListener(t)
	serverDone := make(chan error, 1)
	task := supervise.Go(t.Context(), "test.tls-server", func(ctx context.Context) error {
		sc, err := ln.Accept()
		if err != nil {
			return fmt.Errorf("accept: %w", err)
		}
		defer closeQuietly(sc)
		// The client may reject the server; either end's error is expected.
		serverDone <- tls.Server(sc, server).HandshakeContext(ctx)
		return nil
	})
	var d net.Dialer
	cc, err := d.DialContext(t.Context(), "tcp4", ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	client := tls.Client(cc, cfg)
	hsErr := client.HandshakeContext(t.Context())
	closeQuietly(cc)
	closeQuietly(ln)
	if waitErr := task.Wait(); waitErr != nil {
		t.Fatal(waitErr)
	}
	if hsErr != nil {
		return client, fmt.Errorf("client handshake: %w", hsErr)
	}
	return client, nil
}

func TestTLSConfigDisableAndRequire(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	if cfg, err := f.svc.tlsConfig(sslConn(SSLDisable, nil), nil); cfg != nil || err != nil {
		t.Fatalf("disable = %v, %v; want no TLS", cfg, err)
	}
	req, err := f.svc.tlsConfig(sslConn(SSLRequire, nil), nil)
	if err != nil || !req.InsecureSkipVerify || req.MinVersion != tls.VersionTLS12 || req.ServerName != testHost {
		t.Fatalf("require = %+v, %v", req, err)
	}
}

func TestTLSConfigVerifyModes(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, testHost)
	ca, err := f.svc.tlsConfig(sslConn(SSLVerifyCA, p), nil)
	if err != nil || ca.VerifyConnection == nil || !ca.InsecureSkipVerify {
		t.Fatalf("verify-ca = %+v, %v", ca, err)
	}
	full, err := f.svc.tlsConfig(sslConn(SSLVerifyFull, p), nil)
	if err != nil || full.InsecureSkipVerify || full.RootCAs == nil || full.ServerName != testHost {
		t.Fatalf("verify-full = %+v, %v", full, err)
	}
	// No CA file: the system store, which is a nil pool.
	sys, err := f.svc.tlsConfig(sslConn(SSLVerifyFull, nil), nil)
	if err != nil || sys.RootCAs != nil || sys.InsecureSkipVerify {
		t.Fatalf("verify-full without a CA = %+v, %v", sys, err)
	}
}

// verify-full checks the certificate against the real database host even when
// the connection dials a tunnel's 127.0.0.1 (DB-E02).
func TestDBE02VerifyFullChecksTheRealHostNotTheTunnelAddress(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, testHost)
	good, err := f.svc.tlsConfig(sslConn(SSLVerifyFull, p), nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = handshake(t, good, p.serverConfig(false)); err != nil {
		t.Fatalf("verify-full against the right host: %v", err)
	}
	// The same certificate for another host fails, though the dial is local.
	wrong := sslConn(SSLVerifyFull, p)
	wrong.Host = testOtherHost
	cfg, err := f.svc.tlsConfig(wrong, nil)
	if err != nil {
		t.Fatal(err)
	}
	_, err = handshake(t, cfg, p.serverConfig(false))
	if err == nil {
		t.Fatal("verify-full accepted a certificate for another host")
	}
	if code, ok := classifyTransport(err); !ok || code != errcode.DatabaseTLSFailed {
		t.Fatalf("a hostname mismatch is classified %q, %v", code, ok)
	}
	// A server certificate for 127.0.0.1 only does not satisfy the real host.
	loop := newPKI(t, "127.0.0.1")
	cfg, err = f.svc.tlsConfig(sslConn(SSLVerifyFull, loop), nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := handshake(t, cfg, loop.serverConfig(false)); err == nil {
		t.Fatal("verify-full accepted a certificate that names only the tunnel address")
	}
}

func TestVerifyCACheckesTheChainButNotTheName(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, "something.else.internal")
	cfg, err := f.svc.tlsConfig(sslConn(SSLVerifyCA, p), nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := handshake(t, cfg, p.serverConfig(false)); err != nil {
		t.Fatalf("verify-ca refused a trusted chain with another name: %v", err)
	}
	stranger := newPKI(t, testHost)
	if _, err := handshake(t, cfg, stranger.serverConfig(false)); err == nil {
		t.Fatal("verify-ca accepted a chain of an unknown CA")
	}
}

func TestRequireEncryptsWithoutVerifying(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, "unrelated.example.internal")
	cfg, err := f.svc.tlsConfig(sslConn(SSLRequire, nil), nil)
	if err != nil {
		t.Fatal(err)
	}
	client, err := handshake(t, cfg, p.serverConfig(false))
	if err != nil || !client.ConnectionState().HandshakeComplete {
		t.Fatalf("require: %v", err)
	}
}

func TestClientCertificatePlainAndEncrypted(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, testHost)
	c := sslConn(SSLVerifyFull, p)
	c.SSL.CertPath, c.SSL.KeyPath = p.clientPath, p.clientKey
	cfg, err := f.svc.tlsConfig(c, nil)
	if err != nil || len(cfg.Certificates) != 1 {
		t.Fatalf("plain pair = %+v, %v", cfg, err)
	}
	if _, err = handshake(t, cfg, p.serverConfig(true)); err != nil {
		t.Fatalf("the server did not accept the client certificate: %v", err)
	}
	// The key protected by a password: the right one works, no password and a
	// wrong one are refused without a hint of the content.
	c.SSL.KeyPath = p.encKeyPath
	cfg, err = f.svc.tlsConfig(c, []byte("key-pass"))
	if err != nil {
		t.Fatalf("encrypted pair: %v", err)
	}
	if _, err = handshake(t, cfg, p.serverConfig(true)); err != nil {
		t.Fatalf("the server did not accept the decrypted client key: %v", err)
	}
	_, err = f.svc.tlsConfig(c, nil)
	wantCode(t, err, errcode.DatabaseFileInvalid)
	_, err = f.svc.tlsConfig(c, []byte("wrong"))
	wantCode(t, err, errcode.DatabaseFileInvalid)
	// A key that does not belong to the certificate.
	other := newPKI(t, testHost)
	c.SSL.KeyPath = other.encKeyPath
	_, err = f.svc.tlsConfig(c, []byte("key-pass"))
	wantCode(t, err, errcode.DatabaseFileInvalid)
}

func TestTLSFileFailuresAreFileInvalid(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, testHost)
	for name, mut := range map[string]func(*Connection){
		"missing ca":        func(c *Connection) { c.SSL.CAPath = filepath.Join(p.dir, "nope.pem") },
		"not a certificate": func(c *Connection) { c.SSL.CAPath = writeFile(t, p.dir, "junk.pem", []byte("junk")) },
		"missing cert":      func(c *Connection) { c.SSL.CertPath, c.SSL.KeyPath = filepath.Join(p.dir, "nope.pem"), p.clientKey },
		"missing key":       func(c *Connection) { c.SSL.CertPath, c.SSL.KeyPath = p.clientPath, filepath.Join(p.dir, "nope.key") },
		"cert and key mismatch": func(c *Connection) {
			c.SSL.CertPath, c.SSL.KeyPath = p.clientPath, writeFile(t, p.dir, "other.key", []byte("not a key"))
		},
	} {
		c := sslConn(SSLVerifyFull, p)
		mut(c)
		_, err := f.svc.tlsConfig(c, nil)
		if errcode.CodeOf(err) != errcode.DatabaseFileInvalid {
			t.Errorf("%s: code = %q (%v)", name, errcode.CodeOf(err), err)
		}
	}
	// The home directory expands "~/".
	home := sslConn(SSLVerifyFull, nil)
	if err := os.WriteFile(filepath.Join(f.home, "ca.pem"), p.caPEM, 0o600); err != nil {
		t.Fatal(err)
	}
	home.SSL.CAPath = "~/ca.pem"
	if cfg, err := f.svc.tlsConfig(home, nil); err != nil || cfg.RootCAs == nil {
		t.Fatalf("~/ path = %+v, %v", cfg, err)
	}
	f.svc.home = ""
	_, err := f.svc.tlsConfig(home, nil)
	wantCode(t, err, errcode.DatabaseFileInvalid)
}

func TestExpandPath(t *testing.T) {
	t.Parallel()
	if got, err := expandPath("/etc/../etc/ca.pem", "/home/u"); err != nil || got != testCAPath {
		t.Errorf("absolute = %q, %v", got, err)
	}
	if got, err := expandPath("~/x/ca.pem", "/home/u"); err != nil || got != "/home/u/x/ca.pem" {
		t.Errorf("home = %q, %v", got, err)
	}
	if _, err := expandPath("rel/ca.pem", "/home/u"); err == nil {
		t.Error("a relative path was accepted")
	}
}

// The files are confined: regular, at most 1 MiB, never a directory, never a
// FIFO that would block the host, and a file that grew is refused.
func TestReadConfinedRefusals(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	ok := writeFile(t, dir, "ok.pem", []byte("data"))
	if got, err := readConfined(ok); err != nil || string(got) != "data" {
		t.Fatalf("regular file = %q, %v", got, err)
	}
	exact := writeFile(t, dir, "exact.pem", bytes.Repeat([]byte("a"), MaxFileBytes))
	if got, err := readConfined(exact); err != nil || len(got) != MaxFileBytes {
		t.Fatalf("a file of exactly 1 MiB = %d bytes, %v", len(got), err)
	}
	big := writeFile(t, dir, "big.pem", bytes.Repeat([]byte("a"), MaxFileBytes+1))
	_, err := readConfined(big)
	wantCode(t, err, errcode.DatabaseFileInvalid)
	_, err = readConfined(dir)
	wantCode(t, err, errcode.DatabaseFileInvalid)
	_, err = readConfined(filepath.Join(dir, "missing\u202e.pem"))
	wantCode(t, err, errcode.DatabaseFileInvalid)
	if strings.Contains(err.Error(), "\u202e") || strings.Contains(err.Error(), dir) {
		t.Errorf("the error carries a bidi character or the directory: %q", err)
	}
	fifo := filepath.Join(dir, "fifo")
	if err = syscall.Mkfifo(fifo, 0o600); err != nil {
		t.Fatal(err)
	}
	_, err = readConfined(fifo)
	wantCode(t, err, errcode.DatabaseFileInvalid)
}

func TestReadExactRefusesAFileThatGrew(t *testing.T) {
	t.Parallel()
	if _, err := readExact(strings.NewReader("123456"), 5); errcode.CodeOf(err) != errcode.DatabaseFileInvalid {
		t.Errorf("a grown file: %v", err)
	}
	if got, err := readExact(strings.NewReader("12345"), 5); err != nil || string(got) != "12345" {
		t.Errorf("exact = %q, %v", got, err)
	}
	if got, err := readExact(strings.NewReader("123"), 5); err != nil || string(got) != "123" {
		t.Errorf("a shrunk file = %q, %v", got, err)
	}
	if _, err := readExact(errReader{}, 5); errcode.CodeOf(err) != errcode.DatabaseFileInvalid {
		t.Errorf("a read error: %v", err)
	}
}

type errReader struct{}

var errDisk = errors.New("disk")

func (errReader) Read([]byte) (int, error) { return 0, errDisk }

// With a CA file, require verifies the chain like libpq does, but not the name.
func TestRequireWithACAVerifiesTheChain(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, "something.else.internal")
	cfg, err := f.svc.tlsConfig(sslConn(SSLRequire, p), nil)
	if err != nil || cfg.VerifyConnection == nil {
		t.Fatalf("require with a CA = %+v, %v", cfg, err)
	}
	if _, err := handshake(t, cfg, p.serverConfig(false)); err != nil {
		t.Fatalf("a trusted chain with another name: %v", err)
	}
	stranger := newPKI(t, testHost)
	if _, err := handshake(t, cfg, stranger.serverConfig(false)); err == nil {
		t.Fatal("require with a CA accepted a chain of an unknown CA")
	}
}
