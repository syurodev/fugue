package database

import (
	"context"
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/x509"
	"encoding/pem"
	"errors"
	"fmt"

	"github.com/go-sql-driver/mysql"
)

// errAuthNeedsTLS is the refusal of the two SHA-256 password exchanges over a
// connection without TLS.
var errAuthNeedsTLS = errors.New("the server's authentication needs TLS or a configured server public key")

// MySQL's caching_sha2_password and sha256_password, without TLS, ask the server
// for its RSA public key and encrypt the password under it. That key is
// unauthenticated, so anyone on the path can hand out their own and read the
// password. Fugue never configures a server public key, so the exchange is
// allowed only where nobody is on the path: a direct connection (no SSH tunnel)
// to a loopback host. Everywhere else, without TLS, it is refused; over TLS the
// password travels inside the verified channel.
//
// The decision reaches the plugin through the driver's own transport flag: for
// such a connection the configuration says Net "unix" (the dial function still
// opens the TCP connection to loopback), which the plugin sees as UnixSocket().
//
// The driver's built-in plugins cannot be wrapped (the registry hands out no
// originals), so the exchanges are written out here.
const (
	cachingSha2RequestKey     = 2
	cachingSha2FastAuth       = 3
	cachingSha2FullAuthNeeded = 4
	sha256RequestKey          = 1
	cachingSha2NonceLen       = 20
)

// registerAuthGuards replaces the driver's two RSA-fetching plugins. It is
// idempotent; the registry is guarded by its own lock.
func registerAuthGuards() {
	mysql.RegisterAuthPlugin("caching_sha2_password", func() mysql.AuthPlugin { return &guardedCachingSha2{} })
	mysql.RegisterAuthPlugin("sha256_password", func() mysql.AuthPlugin { return &guardedSha256{} })
}

// cachingSha2State is where a caching_sha2_password exchange stands.
type cachingSha2State uint8

const (
	cachingSha2Start cachingSha2State = iota
	cachingSha2AwaitingKey
	cachingSha2Done
)

type guardedCachingSha2 struct{ state cachingSha2State }

// nonceOf returns the 20-byte nonce of an authentication challenge, which is 21
// bytes (NUL included) after an authentication switch.
func nonceOf(authData []byte) ([]byte, error) {
	if len(authData) != cachingSha2NonceLen && (len(authData) != cachingSha2NonceLen+1 || authData[cachingSha2NonceLen] != 0) {
		return nil, mysql.ErrMalformPkt
	}
	return authData[:cachingSha2NonceLen], nil
}

func (p *guardedCachingSha2) InitAuth(_ context.Context, authData []byte, auth *mysql.AuthContext) ([]byte, error) {
	p.state = cachingSha2Start
	nonce, err := nonceOf(authData)
	if err != nil {
		return nil, err
	}
	return scrambleSHA256(nonce, auth.Password()), nil
}

func (p *guardedCachingSha2) ContinuationAuth(_ context.Context, packet, authData []byte, auth *mysql.AuthContext) ([]byte, error) {
	nonce, err := nonceOf(authData)
	if err != nil {
		return nil, err
	}
	if p.state == cachingSha2AwaitingKey {
		p.state = cachingSha2Done
		return encryptWithServerKey(packet, auth.Password(), nonce)
	}
	if p.state != cachingSha2Start {
		// Anything after the exchange is over, a repeated 0x04 included.
		return nil, mysql.ErrMalformPkt
	}
	if len(packet) != 1 {
		return nil, mysql.ErrMalformPkt
	}
	switch packet[0] {
	case cachingSha2FastAuth:
		p.state = cachingSha2Done
		return nil, nil
	case cachingSha2FullAuthNeeded:
		if auth.TLS() {
			p.state = cachingSha2Done
			return append([]byte(auth.Password()), 0), nil
		}
		if auth.UnixSocket() { // direct loopback, see above
			p.state = cachingSha2AwaitingKey
			return []byte{cachingSha2RequestKey}, nil
		}
		return nil, errAuthNeedsTLS
	default:
		return nil, fmt.Errorf("%w: unknown auth state %d", mysql.ErrMalformPkt, packet[0])
	}
}

type guardedSha256 struct{ awaitingKey bool }

func (p *guardedSha256) InitAuth(_ context.Context, _ []byte, auth *mysql.AuthContext) ([]byte, error) {
	p.awaitingKey = false
	switch {
	case auth.Password() == "":
		return []byte{0}, nil
	case auth.TLS():
		return append([]byte(auth.Password()), 0), nil
	case auth.UnixSocket(): // direct loopback, see above
		p.awaitingKey = true
		return []byte{sha256RequestKey}, nil
	}
	return nil, errAuthNeedsTLS
}

func (p *guardedSha256) ContinuationAuth(_ context.Context, packet, authData []byte, auth *mysql.AuthContext) ([]byte, error) {
	if !p.awaitingKey {
		return nil, mysql.ErrMalformPkt
	}
	p.awaitingKey = false
	nonce, err := nonceOf(authData)
	if err != nil {
		return nil, err
	}
	return encryptWithServerKey(packet, auth.Password(), nonce)
}

// encryptWithServerKey parses the PEM public key the server sent and encrypts
// the password with it: (password NUL) XOR nonce, under RSA-OAEP with SHA-1, as
// the protocol defines.
func encryptWithServerKey(pemKey []byte, password string, nonce []byte) ([]byte, error) {
	block, _ := pem.Decode(pemKey)
	if block == nil || block.Type != "PUBLIC KEY" || len(nonce) == 0 {
		return nil, mysql.ErrMalformPkt
	}
	parsed, err := x509.ParsePKIXPublicKey(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("%w: server public key", mysql.ErrMalformPkt)
	}
	pub, ok := parsed.(*rsa.PublicKey)
	if !ok {
		return nil, fmt.Errorf("%w: server public key type", mysql.ErrMalformPkt)
	}
	plain := make([]byte, len(password)+1)
	copy(plain, password)
	defer clear(plain)
	for i := range plain {
		plain[i] ^= nonce[i%len(nonce)]
	}
	// SHA-1 is what the server's OAEP expects; the driver links it in.
	enc, err := rsa.EncryptOAEP(crypto.SHA1.New(), rand.Reader, pub, plain, nil)
	if err != nil {
		return nil, fmt.Errorf("encrypt the password: %w", err)
	}
	return enc, nil
}

// scrambleSHA256 is MySQL 8's password scrambling: SHA256(password) XOR
// SHA256(SHA256(SHA256(password)) || nonce).
func scrambleSHA256(nonce []byte, password string) []byte {
	if password == "" {
		return []byte{}
	}
	h1 := sha256.Sum256([]byte(password))
	h2 := sha256.Sum256(h1[:])
	h3 := sha256.Sum256(append(h2[:], nonce...))
	out := make([]byte, len(h1))
	for i := range out {
		out[i] = h1[i] ^ h3[i]
	}
	return out
}
