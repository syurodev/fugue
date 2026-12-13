package database

import (
	"bytes"
	"context"
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/tls"
	"crypto/x509"
	"encoding/binary"
	"encoding/pem"
	"errors"
	"fmt"
	"io"
	"net"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/syurodev/fugue/internal/platform/supervise"
)

// The MySQL client capability flags a stub server offers.
const (
	capLongPassword = 1 << 0
	capLongFlag     = 1 << 2
	capConnectDB    = 1 << 3
	capLocalFiles   = 1 << 7
	capProtocol41   = 1 << 9
	capSSL          = 1 << 11
	capTransactions = 1 << 13
	capSecureConn   = 1 << 15
	capPluginAuth   = 1 << 19
)

// mysqlStub is a hostile or merely odd MySQL server for the driver tests. It
// speaks just enough of the protocol to get a client through the handshake and
// then misbehaves as configured. It records every byte the client sends.
type mysqlStub struct {
	t  *testing.T
	ln net.Listener
	// plugin is the authentication plugin the greeting names.
	plugin string
	// switchTo, when set, makes the server answer the client's response with an
	// authentication switch request for that plugin.
	switchTo string
	// tlsConfig, when set, offers SSL and upgrades the connection.
	tlsConfig *tls.Config
	// localInfile, when set, answers the first query with a LOCAL INFILE
	// request for that path.
	localInfile string
	// fullAuth, when set, answers the client's response with "full
	// authentication needed" (caching_sha2_password) and records what comes next.
	fullAuth bool
	// repeatFull makes the stub send "full authentication needed" a second time
	// after it got the encrypted password.
	repeatFull bool
	// rsaKey, when set, is the key the stub hands out when the client asks for it.
	rsaKey *rsa.PrivateKey
	// decrypted is the password the stub recovered from the client's answer.
	decrypted []byte
	// reject, when set, answers the client's response with an error packet of
	// that text.
	reject string
	// endless, when set, answers the first query with packets of the maximum
	// size that never end, until the client closes the connection; sent counts
	// the bytes written and endlessDone is closed when the stub gave up.
	endless bool
	// oneRow, when set, answers every query with a result set of one column and
	// one row holding that text; a query that contains "ENDLESS" gets a row that
	// never ends instead (mysqlstub_rows_test.go).
	oneRow      string
	sent        atomic.Int64
	endlessDone chan struct{}

	mu       sync.Mutex
	next     []byte
	received bytes.Buffer
	fileData bool
	acked    chan struct{}
}

func startMySQLStub(t *testing.T, s *mysqlStub) *mysqlStub {
	t.Helper()
	s.t = t
	s.ln = loopbackListener(t)
	s.acked = make(chan struct{}, 4)
	s.endlessDone = make(chan struct{})
	if s.plugin == "" {
		s.plugin = "mysql_native_password"
	}
	supervise.Go(t.Context(), "test.mysql-stub", func(ctx context.Context) error {
		for {
			conn, err := s.ln.Accept()
			if errors.Is(err, net.ErrClosed) {
				return nil
			}
			if err != nil {
				return fmt.Errorf("accept: %w", err)
			}
			supervise.Go(ctx, "test.mysql-stub-conn", func(ctx context.Context) error {
				defer closeQuietly(conn)
				s.serve(ctx, conn)
				return nil
			})
		}
	})
	return s
}

func (s *mysqlStub) addr() string { return s.ln.Addr().String() }

func (s *mysqlStub) clientSent() []byte {
	s.mu.Lock()
	defer s.mu.Unlock()
	return bytes.Clone(s.received.Bytes())
}

func (s *mysqlStub) sentFileData() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.fileData
}

func readPacket(r io.Reader) (seq byte, payload []byte, err error) {
	var head [4]byte
	if _, err = io.ReadFull(r, head[:]); err != nil {
		return 0, nil, fmt.Errorf("read packet header: %w", err)
	}
	n := int(head[0]) | int(head[1])<<8 | int(head[2])<<16
	payload = make([]byte, n)
	if _, err = io.ReadFull(r, payload); err != nil {
		return 0, nil, fmt.Errorf("read packet payload: %w", err)
	}
	return head[3], payload, nil
}

// writePacket sends one packet and reports whether it was written.
func writePacket(w io.Writer, seq byte, payload []byte) bool {
	n := binary.LittleEndian.AppendUint32(nil, uint32(len(payload)&0xffffff))
	_, err := w.Write(append(append(n[:3], seq), payload...))
	return err == nil
}

func (s *mysqlStub) greeting() []byte {
	caps := uint32(capLongPassword | capLongFlag | capConnectDB | capLocalFiles | capProtocol41 | capTransactions | capSecureConn | capPluginAuth)
	if s.tlsConfig != nil {
		caps |= capSSL
	}
	salt := []byte("abcdefghijklmnopqrst")
	var b bytes.Buffer
	b.WriteByte(10)
	b.WriteString("8.0.99-stub\x00")
	b.Write([]byte{1, 0, 0, 0})
	b.Write(salt[:8])
	b.WriteByte(0)
	b.Write(binary.LittleEndian.AppendUint32(nil, caps)[:2])
	b.WriteByte(45)
	b.Write([]byte{2, 0})
	b.Write(binary.LittleEndian.AppendUint32(nil, caps)[2:])
	b.WriteByte(21)
	b.Write(make([]byte, 10))
	b.Write(salt[8:])
	b.WriteByte(0)
	b.WriteString(s.plugin + "\x00")
	return b.Bytes()
}

// okPacket is a bare OK: no affected rows, no insert id, no warnings.
func okPacket() []byte { return []byte{0, 0, 0, 2, 0, 0, 0} }

// serve runs one client connection. Everything read from the client is
// recorded, before any TLS, as the wire shows it.
func (s *mysqlStub) serve(ctx context.Context, conn net.Conn) {
	rec := io.TeeReader(conn, &lockedWriter{s})
	if !writePacket(conn, 0, s.greeting()) {
		return
	}
	seq, payload, err := readPacket(rec)
	if err != nil {
		return
	}
	var rw io.ReadWriter = struct {
		io.Reader
		io.Writer
	}{rec, conn}
	if s.tlsConfig != nil && len(payload) == 32 {
		tc := tls.Server(conn, s.tlsConfig)
		if tc.HandshakeContext(ctx) != nil {
			return
		}
		rw = tc
		if seq, _, err = readPacket(tc); err != nil {
			return
		}
	}
	s.afterResponse(rw, seq)
}

func (s *mysqlStub) afterResponse(rw io.ReadWriter, seq byte) {
	if s.reject != "" {
		msg := append([]byte{0xff, 0x15, 0x04, '#'}, []byte("28000"+s.reject)...)
		writePacket(rw, seq+1, msg)
		return
	}
	if s.switchTo != "" {
		sw := append([]byte{0xfe}, []byte(s.switchTo+"\x00abcdefghijklmnopqrst\x00")...)
		if !writePacket(rw, seq+1, sw) {
			return
		}
		var err error
		if seq, _, err = readPacket(rw); err != nil {
			return
		}
	}
	if s.fullAuth {
		if !writePacket(rw, seq+1, []byte{0x01, 0x04}) {
			return
		}
		_, next, err := readPacket(rw)
		s.mu.Lock()
		s.next = next
		s.mu.Unlock()
		if err != nil {
			return
		}
		if len(next) == 1 && next[0] == 0x02 && s.rsaKey != nil {
			s.answerKeyRequest(rw, seq)
			return
		}
		writePacket(rw, seq+3, okPacket())
		return
	}
	if !writePacket(rw, seq+1, okPacket()) {
		return
	}
	s.commands(rw)
}

// commands answers what a client sends after it is in.
func (s *mysqlStub) commands(rw io.ReadWriter) {
	for {
		_, payload, err := readPacket(rw)
		if err != nil || len(payload) == 0 {
			return
		}
		switch payload[0] {
		case 0x01: // COM_QUIT
			return
		case 0x03: // COM_QUERY
			if !s.query(rw, payload[1:]) {
				return
			}
		default: // COM_PING and the rest
			writePacket(rw, 1, okPacket())
		}
	}
}

// query answers a COM_QUERY and reports whether the client's connection goes on.
func (s *mysqlStub) query(rw io.ReadWriter, query []byte) bool {
	switch {
	case s.endless:
		s.sendEndless(rw)
		return false
	case s.oneRow != "":
		return s.answerRow(rw, query)
	case s.localInfile == "":
		writePacket(rw, 1, okPacket())
		return true
	case !writePacket(rw, 1, append([]byte{0xfb}, s.localInfile...)):
		return false
	}
	s.collectFile(rw)
	return false
}

// sendEndless writes packets of the maximum size, one logical packet that never
// ends, until a write fails.
func (s *mysqlStub) sendEndless(w io.Writer) {
	defer close(s.endlessDone)
	chunk := make([]byte, 1<<24-1)
	for seq := byte(1); s.sent.Load() < stubEndlessCeiling; seq++ {
		if !writePacket(w, seq, chunk) {
			return
		}
		s.sent.Add(int64(len(chunk)))
	}
}

// collectFile reads what a client answers a LOCAL INFILE request with: a
// refusing client sends one empty packet; a compliant one sends the file.
func (s *mysqlStub) collectFile(rw io.ReadWriter) {
	for {
		seq, payload, err := readPacket(rw)
		if err != nil {
			return
		}
		if len(payload) == 0 {
			s.acked <- struct{}{}
			writePacket(rw, seq+1, okPacket())
			return
		}
		s.mu.Lock()
		s.fileData = true
		s.mu.Unlock()
	}
}

type lockedWriter struct{ s *mysqlStub }

func (w *lockedWriter) Write(p []byte) (int, error) {
	w.s.mu.Lock()
	defer w.s.mu.Unlock()
	n, err := w.s.received.Write(p)
	if err != nil {
		return n, fmt.Errorf("record: %w", err)
	}
	return n, nil
}

// afterFullAuth is the packet the client sent after "full authentication needed".
func (s *mysqlStub) afterFullAuth() []byte {
	s.mu.Lock()
	defer s.mu.Unlock()
	return bytes.Clone(s.next)
}

// answerKeyRequest sends the stub's RSA public key and decrypts what the client
// answers with: (password NUL) XOR nonce under RSA-OAEP with SHA-1.
func (s *mysqlStub) answerKeyRequest(rw io.ReadWriter, seq byte) {
	der, err := x509.MarshalPKIXPublicKey(&s.rsaKey.PublicKey)
	if err != nil {
		return
	}
	pemKey := pem.EncodeToMemory(&pem.Block{Type: "PUBLIC KEY", Bytes: der})
	if !writePacket(rw, seq+3, append([]byte{0x01}, pemKey...)) {
		return
	}
	_, enc, err := readPacket(rw)
	if err != nil {
		return
	}
	plain, err := rsa.DecryptOAEP(crypto.SHA1.New(), rand.Reader, s.rsaKey, enc, nil)
	if err != nil {
		return
	}
	nonce := []byte("abcdefghijklmnopqrst")
	for i := range plain {
		plain[i] ^= nonce[i%len(nonce)]
	}
	s.mu.Lock()
	s.decrypted = bytes.TrimRight(plain, "\x00")
	s.mu.Unlock()
	if s.repeatFull {
		writePacket(rw, seq+5, []byte{0x01, 0x04})
		_, again, readErr := readPacket(rw)
		if readErr != nil {
			again = nil
		}
		s.mu.Lock()
		s.next = again
		s.mu.Unlock()
		s.acked <- struct{}{}
		return
	}
	writePacket(rw, seq+5, okPacket())
}

func (s *mysqlStub) recoveredPassword() []byte {
	s.mu.Lock()
	defer s.mu.Unlock()
	return bytes.Clone(s.decrypted)
}
