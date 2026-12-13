package database

import (
	"crypto"
	"crypto/ed25519"
	"crypto/tls"
	"crypto/x509"
	"encoding/pem"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"syscall"

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func fileInvalid(msg string) error { return errcode.New(errcode.DatabaseFileInvalid, msg) }

// expandPath resolves a stored path: absolute, or starting with ~/ and then
// relative to home.
func expandPath(path, home string) (string, error) {
	switch {
	case strings.HasPrefix(path, "~/"):
		if home == "" {
			return "", fileInvalid("the file path cannot be resolved")
		}
		return filepath.Join(home, path[2:]), nil
	case filepath.IsAbs(path):
		return filepath.Clean(path), nil
	default:
		return "", fileInvalid("the file path is not absolute")
	}
}

// readConfined reads a certificate or key file the renderer named. The file
// must be a regular file of at most MaxFileBytes. It is opened with O_NONBLOCK
// so a FIFO planted at the path cannot block the host, and type and size are
// checked on the open descriptor, not on the path, so nothing can be swapped in
// between. The caller zeroes the bytes.
func readConfined(path string) ([]byte, error) {
	f, err := os.OpenFile(filepath.Clean(path), os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return nil, fileInvalid("a certificate or key file was not found: " + safeBase(path))
		}
		return nil, fileInvalid("a certificate or key file cannot be opened")
	}
	defer closeQuietly(f)
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() {
		return nil, fileInvalid("a certificate or key path is not a regular file")
	}
	if info.Size() > MaxFileBytes {
		return nil, fileInvalid("a certificate or key file is larger than 1 MiB")
	}
	return readExact(f, info.Size())
}

// readExact reads a file of the size its descriptor reported into one buffer of
// size+1, so no copy of the bytes is left behind by a growing read. A file that
// grew past its size is refused. The caller zeroes the bytes.
func readExact(r io.Reader, size int64) ([]byte, error) {
	buf := make([]byte, size+1)
	n, err := io.ReadFull(r, buf)
	switch {
	case err == nil:
		// The extra byte was filled: the file grew after the stat.
		clear(buf)
		return nil, fileInvalid("a certificate or key file changed while it was read")
	case !errors.Is(err, io.ErrUnexpectedEOF) && !errors.Is(err, io.EOF):
		clear(buf)
		return nil, fileInvalid("a certificate or key file cannot be read")
	}
	return buf[:n], nil
}

func closeQuietly(c io.Closer) {
	if err := c.Close(); err != nil {
		return
	}
}

// safeBase is the file name only, with control and bidi characters removed.
func safeBase(path string) string {
	return strings.Map(func(r rune) rune {
		if r < 0x20 || r == 0x7f || (r >= 0x80 && r < 0xa0) || r == 0x200e || r == 0x200f || (r >= 0x202a && r <= 0x202e) || (r >= 0x2066 && r <= 0x2069) {
			return -1
		}
		return r
	}, filepath.Base(path))
}

var errNoPeerCertificate = errors.New("the server sent no certificate")

// tlsConfig builds the TLS configuration of a connection; cfg is nil for SSL
// disabled (database.mdx §3). The files are read now, fresh, and zeroed after
// use. The server name is the real database host: with a tunnel the dial goes
// to 127.0.0.1 but verify-full checks the certificate against the real host.
func (s *Service) tlsConfig(c *Connection, keyPassword []byte) (cfg *tls.Config, err error) {
	if c.SSL.Mode == SSLDisable {
		return cfg, nil
	}
	cfg = &tls.Config{MinVersion: tls.VersionTLS12, ServerName: c.Host}
	roots, err := s.loadRoots(c)
	if err != nil {
		return nil, err
	}
	switch c.SSL.Mode {
	case SSLRequire:
		// As libpq's require: encryption without verification, unless a CA file
		// is given, which makes it verify the chain (not the name).
		cfg.InsecureSkipVerify = true
		if roots != nil {
			cfg.VerifyConnection = verifyChainOnly(roots)
		}
	case SSLVerifyCA:
		// Check the chain but not the host name (libpq verify-ca): the standard
		// verification is replaced by one without a DNS name.
		cfg.InsecureSkipVerify = true
		cfg.VerifyConnection = verifyChainOnly(roots)
	case SSLVerifyFull:
		cfg.RootCAs = roots
	case SSLDisable:
		return nil, invalid("ssl mode disable takes no configuration")
	}
	if c.SSL.CertPath != "" {
		cert, certErr := s.loadClientCert(c, keyPassword)
		if certErr != nil {
			return nil, certErr
		}
		cfg.Certificates = []tls.Certificate{cert}
	}
	return cfg, nil
}

// loadRoots reads the CA file; pool is nil when none is configured, which
// verifies against the operating system's store.
func (s *Service) loadRoots(c *Connection) (pool *x509.CertPool, err error) {
	if c.SSL.CAPath == "" {
		return pool, nil
	}
	path, err := expandPath(c.SSL.CAPath, s.home)
	if err != nil {
		return nil, err
	}
	pemBytes, err := readConfined(path)
	if err != nil {
		return nil, err
	}
	defer clear(pemBytes)
	pool = x509.NewCertPool()
	if !pool.AppendCertsFromPEM(pemBytes) {
		return nil, fileInvalid("the CA file holds no certificate")
	}
	return pool, nil
}

// verifyChainOnly verifies the server's chain against roots (the system store
// when nil) without checking its name.
func verifyChainOnly(roots *x509.CertPool) func(tls.ConnectionState) error {
	return func(cs tls.ConnectionState) error {
		if len(cs.PeerCertificates) == 0 {
			return errNoPeerCertificate
		}
		opts := x509.VerifyOptions{Roots: roots, Intermediates: x509.NewCertPool()}
		for _, ic := range cs.PeerCertificates[1:] {
			opts.Intermediates.AddCert(ic)
		}
		if _, err := cs.PeerCertificates[0].Verify(opts); err != nil {
			return fmt.Errorf("verify the server chain: %w", err)
		}
		return nil
	}
}

func (s *Service) loadClientCert(c *Connection, keyPassword []byte) (tls.Certificate, error) {
	certPath, err := expandPath(c.SSL.CertPath, s.home)
	if err != nil {
		return tls.Certificate{}, err
	}
	keyPath, err := expandPath(c.SSL.KeyPath, s.home)
	if err != nil {
		return tls.Certificate{}, err
	}
	certPEM, err := readConfined(certPath)
	if err != nil {
		return tls.Certificate{}, err
	}
	defer clear(certPEM)
	keyPEM, err := readConfined(keyPath)
	if err != nil {
		return tls.Certificate{}, err
	}
	defer clear(keyPEM)
	if len(keyPassword) > 0 {
		return encryptedPair(certPEM, keyPEM, keyPassword)
	}
	cert, err := tls.X509KeyPair(certPEM, keyPEM)
	if err != nil {
		return tls.Certificate{}, fileInvalid("the client certificate and key do not form a pair, or the key needs its password")
	}
	return cert, nil
}

// encryptedPair parses a client key protected by a password. The key is
// decrypted by the SSH library's PEM and OpenSSH key parser, which is already a
// dependency; the standard library no longer decrypts keys.
func encryptedPair(certPEM, keyPEM, password []byte) (tls.Certificate, error) {
	raw, err := ssh.ParseRawPrivateKeyWithPassphrase(keyPEM, password)
	if err != nil {
		return tls.Certificate{}, fileInvalid("the client key could not be decrypted with its password")
	}
	if p, ok := raw.(*ed25519.PrivateKey); ok {
		raw = *p
	}
	signer, ok := raw.(crypto.Signer)
	if !ok {
		return tls.Certificate{}, fileInvalid("the client key type is not supported")
	}
	var chain [][]byte
	for rest := certPEM; ; {
		var block *pem.Block
		if block, rest = pem.Decode(rest); block == nil {
			break
		}
		if block.Type == "CERTIFICATE" {
			chain = append(chain, block.Bytes)
		}
	}
	if len(chain) == 0 {
		return tls.Certificate{}, fileInvalid("the client certificate file holds no certificate")
	}
	leaf, err := x509.ParseCertificate(chain[0])
	if err != nil {
		return tls.Certificate{}, fileInvalid("the client certificate cannot be parsed")
	}
	pub, ok := leaf.PublicKey.(interface{ Equal(crypto.PublicKey) bool })
	if !ok || !pub.Equal(signer.Public()) {
		return tls.Certificate{}, fileInvalid("the client certificate and key do not form a pair")
	}
	return tls.Certificate{Certificate: chain, PrivateKey: signer, Leaf: leaf}, nil
}
