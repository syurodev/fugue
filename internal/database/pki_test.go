package database

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/pem"
	"math/big"
	"net"
	"os"
	"path/filepath"
	"testing"
	"time"

	"golang.org/x/crypto/ssh"
)

// pki is a throwaway CA with a server certificate for names and a client
// certificate, written to a directory.
type pki struct {
	dir        string
	caPEM      []byte
	caPath     string
	serverCert tls.Certificate
	clientPath string
	clientKey  string
	clientCert tls.Certificate
	encKeyPath string
}

func newPKI(t *testing.T, serverNames ...string) *pki {
	t.Helper()
	p := &pki{dir: t.TempDir()}
	caKey, caCert, caDER := makeCert(t, nil, nil, "fugue test CA", nil, true)
	p.caPEM = pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: caDER})
	p.caPath = writeFile(t, p.dir, "ca.pem", p.caPEM)
	srvKey, _, srvDER := makeCert(t, caCert, caKey, "server", serverNames, false)
	p.serverCert = tls.Certificate{Certificate: [][]byte{srvDER}, PrivateKey: srvKey}
	cliKey, _, cliDER := makeCert(t, caCert, caKey, "client", nil, false)
	p.clientCert = tls.Certificate{Certificate: [][]byte{cliDER}, PrivateKey: cliKey}
	p.clientPath = writeFile(t, p.dir, "client.pem", pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: cliDER}))
	keyDER, err := x509.MarshalPKCS8PrivateKey(cliKey)
	if err != nil {
		t.Fatal(err)
	}
	p.clientKey = writeFile(t, p.dir, "client.key", pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: keyDER}))
	enc, err := ssh.MarshalPrivateKeyWithPassphrase(cliKey, "", []byte("key-pass"))
	if err != nil {
		t.Fatal(err)
	}
	p.encKeyPath = writeFile(t, p.dir, "client-enc.key", pem.EncodeToMemory(enc))
	return p
}

func makeCert(t *testing.T, parent *x509.Certificate, parentKey *ecdsa.PrivateKey, cn string, names []string, isCA bool) (*ecdsa.PrivateKey, *x509.Certificate, []byte) {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	serial, err := rand.Int(rand.Reader, big.NewInt(1<<62))
	if err != nil {
		t.Fatal(err)
	}
	tpl := &x509.Certificate{
		SerialNumber: serial, Subject: pkix.Name{CommonName: cn},
		NotBefore: time.Date(2020, 1, 1, 0, 0, 0, 0, time.UTC), NotAfter: time.Date(2099, 1, 1, 0, 0, 0, 0, time.UTC),
		KeyUsage: x509.KeyUsageDigitalSignature, ExtKeyUsage: []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth, x509.ExtKeyUsageClientAuth},
		BasicConstraintsValid: true, IsCA: isCA, DNSNames: names,
	}
	if isCA {
		tpl.KeyUsage |= x509.KeyUsageCertSign
	}
	signer, signerKey := tpl, key
	if parent != nil {
		signer, signerKey = parent, parentKey
	}
	der, err := x509.CreateCertificate(rand.Reader, tpl, signer, &key.PublicKey, signerKey)
	if err != nil {
		t.Fatal(err)
	}
	cert, err := x509.ParseCertificate(der)
	if err != nil {
		t.Fatal(err)
	}
	return key, cert, der
}

func writeFile(t *testing.T, dir, name string, data []byte) string {
	t.Helper()
	path := filepath.Join(dir, name)
	if err := os.WriteFile(path, data, 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

// listenTLS accepts one connection, handshakes with cfg and reports the result.
func (p *pki) serverConfig(clientCAs bool) *tls.Config {
	// No session tickets: on a synchronous pipe the server would block writing one.
	cfg := &tls.Config{Certificates: []tls.Certificate{p.serverCert}, MinVersion: tls.VersionTLS12, SessionTicketsDisabled: true}
	if clientCAs {
		pool := x509.NewCertPool()
		pool.AppendCertsFromPEM(p.caPEM)
		cfg.ClientCAs, cfg.ClientAuth = pool, tls.RequireAndVerifyClientCert
	}
	return cfg
}

// loopbackListener listens on 127.0.0.1 like the loopback end of a tunnel.
func loopbackListener(t *testing.T) net.Listener {
	t.Helper()
	var lc net.ListenConfig
	ln, err := lc.Listen(t.Context(), "tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { closeQuietly(ln) })
	return ln
}
