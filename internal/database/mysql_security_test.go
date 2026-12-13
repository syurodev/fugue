package database

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/rsa"
	"database/sql"
	"encoding/binary"
	"errors"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/go-sql-driver/mysql"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
)

const infileCanary = "TOP-SECRET-FILE-CONTENT-8814"

// dialTo returns a DialFunc that connects to addr whatever it is asked: the
// loopback end of a tunnel.
func dialTo(addr string) DialFunc {
	return func(ctx context.Context) (net.Conn, error) {
		var d net.Dialer
		return d.DialContext(ctx, "tcp4", addr)
	}
}

func mysqlSpec(addr string) *Spec {
	return &Spec{Dial: dialTo(addr), User: testUser, Password: []byte(testPassword), Database: testDB}
}

// The configuration spells out every guard even where it is the default.
func TestMySQLConfigRefusesTheDangerousFeatures(t *testing.T) {
	t.Parallel()
	cfg := mysqlConfig(&Spec{User: "u", Password: []byte("p")}, nil)
	if cfg.AllowAllFiles || cfg.AllowCleartextPasswords || cfg.AllowOldPasswords || cfg.AllowFallbackToPlaintext ||
		cfg.MultiStatements || cfg.InterpolateParams {
		t.Fatalf("a guard is off: %+v", cfg)
	}
	if cfg.Timeout <= 0 || cfg.DialFunc == nil {
		t.Fatalf("no connect timeout or dial function: %+v", cfg)
	}
}

// DB-E02: a malicious server that answers a query with LOCAL INFILE gets no
// file: the client sends an empty answer, never the content, and the call fails.
func TestDBE02MaliciousServerCannotStealAFileWithLocalInfile(t *testing.T) {
	t.Parallel()
	secretFile := filepath.Join(t.TempDir(), "id_secret")
	if err := os.WriteFile(secretFile, []byte(infileCanary), 0o600); err != nil {
		t.Fatal(err)
	}
	stub := startMySQLStub(t, &mysqlStub{localInfile: secretFile})
	h, err := mysqlDriver{}.Open(t.Context(), mysqlSpec(stub.addr()))
	if err == nil {
		h.Close()
		t.Fatal("a query that the server answered with LOCAL INFILE succeeded")
	}
	testutil.Await(t, stub.acked) // the server saw the client's (empty) answer
	if stub.sentFileData() {
		t.Fatal("the client sent file content to the server")
	}
	if bytes.Contains(stub.clientSent(), []byte(infileCanary)) {
		t.Fatal("the file content reached the server")
	}
	if strings.Contains(err.Error(), infileCanary) || strings.Contains(err.Error(), secretFile) {
		t.Fatalf("the error echoes the server's request: %v", err)
	}
}

// The control of the test above: with the guard switched off the same stub does
// get the file, so the test really is a file-theft attempt.
func TestDBE02ControlLocalInfileWorksWhenTheGuardIsOff(t *testing.T) {
	t.Parallel()
	secretFile := filepath.Join(t.TempDir(), "id_secret")
	if err := os.WriteFile(secretFile, []byte(infileCanary), 0o600); err != nil {
		t.Fatal(err)
	}
	stub := startMySQLStub(t, &mysqlStub{localInfile: secretFile})
	cfg := mysqlConfig(mysqlSpec(stub.addr()), nil)
	cfg.AllowAllFiles = true
	connector, err := mysql.NewConnector(cfg)
	if err != nil {
		t.Fatal(err)
	}
	db := sql.OpenDB(connector)
	defer closeQuietly(db)
	var one int
	if scanErr := db.QueryRowContext(t.Context(), "SELECT 1").Scan(&one); scanErr == nil {
		t.Fatal("a query answered with LOCAL INFILE returned a row")
	}
	testutil.Await(t, stub.acked)
	if !stub.sentFileData() || !bytes.Contains(stub.clientSent(), []byte(infileCanary)) {
		t.Fatal("with AllowAllFiles the stub did not receive the file: the test above proves nothing")
	}
}

// DB-E02: a server that asks for the password in cleartext, in its greeting or
// as an authentication switch, never receives it.
func TestDBE02CleartextAuthenticationIsRefused(t *testing.T) {
	t.Parallel()
	// In the greeting the client falls back to the hashed native exchange; on a
	// switch request it has no fallback and fails. Either way no cleartext.
	for name, tc := range map[string]struct {
		stub     *mysqlStub
		wantCode errcode.Code
	}{
		"greeting": {&mysqlStub{plugin: stubClearPlugin}, ""},
		"switch":   {&mysqlStub{switchTo: stubClearPlugin}, errcode.DatabaseAuthFailed},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			s := startMySQLStub(t, tc.stub)
			h, err := mysqlDriver{}.Open(t.Context(), mysqlSpec(s.addr()))
			if err == nil {
				h.Close()
				t.Fatal("the connection succeeded after a cleartext request")
			}
			if tc.wantCode != "" {
				wantCode(t, err, tc.wantCode)
			}
			if bytes.Contains(s.clientSent(), []byte(testPassword)) {
				t.Fatal("the password reached a server that asked for it in cleartext")
			}
			if strings.Contains(err.Error(), testPassword) {
				t.Fatalf("the error holds the password: %v", err)
			}
		})
	}
}

func TestDBE02ControlCleartextIsSentWhenTheGuardIsOff(t *testing.T) {
	t.Parallel()
	s := startMySQLStub(t, &mysqlStub{plugin: stubClearPlugin})
	cfg := mysqlConfig(mysqlSpec(s.addr()), nil)
	cfg.AllowCleartextPasswords = true
	connector, err := mysql.NewConnector(cfg)
	if err != nil {
		t.Fatal(err)
	}
	conn, err := connector.Connect(t.Context())
	if err != nil {
		t.Fatalf("connect: %v", err)
	}
	closeQuietly(conn)
	if !bytes.Contains(s.clientSent(), []byte(testPassword)) {
		t.Fatal("with AllowCleartextPasswords the stub did not receive the password: the test above proves nothing")
	}
}

// A server's error text is untrusted: the user and the password are removed
// before it leaves, and the code is the typed one.
func TestMySQLServerErrorTextIsScrubbed(t *testing.T) {
	t.Parallel()
	s := startMySQLStub(t, &mysqlStub{reject: "Access denied for user '" + testUser + "' (using password: " + testPassword + ")\u202e\x00"})
	_, err := mysqlDriver{}.Open(t.Context(), mysqlSpec(s.addr()))
	wantCode(t, err, errcode.DatabaseAuthFailed)
	var ce *ConnectError
	if !errors.As(err, &ce) {
		t.Fatalf("error %T is not a ConnectError", err)
	}
	if strings.Contains(ce.ServerMessage, testPassword) || strings.Contains(ce.ServerMessage, testUser) || ce.ServerMessage == "" {
		t.Fatalf("server message = %q", ce.ServerMessage)
	}
	if strings.Contains(err.Error(), testPassword) || strings.Contains(err.Error(), testUser) {
		t.Fatalf("the error leaks: %v", err)
	}
}

// DB-E02: verify-full against a MySQL server through a tunnel: the certificate
// must name the real host, not 127.0.0.1, and a wrong host fails as tls_failed.
func TestDBE02MySQLVerifyFullThroughTheTunnelChecksTheRealHost(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, testHost)
	stub := startMySQLStub(t, &mysqlStub{tlsConfig: p.serverConfig(false)})
	connect := func(host string) error {
		c := sslConn(SSLVerifyFull, p)
		c.Host = host
		tlsCfg, err := f.svc.tlsConfig(c, nil)
		if err != nil {
			t.Fatal(err)
		}
		spec := mysqlSpec(stub.addr()) // dials the stub's 127.0.0.1 port
		spec.TLS = tlsCfg
		connector, err := mysql.NewConnector(mysqlConfig(spec, nil))
		if err != nil {
			t.Fatal(err)
		}
		conn, err := connector.Connect(t.Context())
		if err == nil {
			closeQuietly(conn)
			return nil
		}
		return classifyMy(err, spec)
	}
	if err := connect(testHost); err != nil {
		t.Fatalf("verify-full against the real host failed: %v", err)
	}
	err := connect(testOtherHost)
	if err == nil {
		t.Fatal("verify-full accepted a certificate for another host")
	}
	wantCode(t, err, errcode.DatabaseTLSFailed)
}

// A server without TLS, asked for TLS, is a tls_failed, never a silent
// plaintext connection.
func TestMySQLNeverFallsBackToPlaintext(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	stub := startMySQLStub(t, &mysqlStub{}) // offers no SSL
	tlsCfg, err := f.svc.tlsConfig(sslConn(SSLRequire, nil), nil)
	if err != nil {
		t.Fatal(err)
	}
	spec := mysqlSpec(stub.addr())
	spec.TLS = tlsCfg
	_, err = mysqlDriver{}.Open(t.Context(), spec)
	wantCode(t, err, errcode.DatabaseTLSFailed)
	if bytes.Contains(stub.clientSent(), []byte(testUser)) {
		t.Fatal("the client sent its credentials in the clear")
	}
}

func TestMySQLUnreachableAndClosedServers(t *testing.T) {
	t.Parallel()
	ln := loopbackListener(t)
	addr := ln.Addr().String()
	closeQuietly(ln)
	_, err := mysqlDriver{}.Open(t.Context(), mysqlSpec(addr))
	wantCode(t, err, errcode.DatabaseUnreachable)
}

// A server that wants "full authentication" of a caching_sha2_password user
// over a connection without TLS is not given the chance to hand out an RSA key
// to encrypt the password under: the client refuses (the key is
// unauthenticated). The default driver asks for the key (0x02).
func TestMySQLFullAuthWithoutTLSIsRefusedAndNeverRequestsAKey(t *testing.T) {
	t.Parallel()
	s := startMySQLStub(t, &mysqlStub{plugin: stubCachingSha2, fullAuth: true})
	h, err := mysqlDriver{}.Open(t.Context(), mysqlSpec(s.addr()))
	if err == nil {
		h.Close()
		t.Fatal("the connection succeeded without TLS")
	}
	wantCode(t, err, errcode.DatabaseAuthFailed)
	var ce *ConnectError
	if !errors.As(err, &ce) || !strings.Contains(ce.ServerMessage, "SSL mode") {
		t.Fatalf("the refusal does not say what to change: %+v", err)
	}
	if got := s.afterFullAuth(); len(got) != 0 {
		t.Fatalf("the client sent %v after full authentication was asked: it requested the server key", got)
	}
	if bytes.Contains(s.clientSent(), []byte(testPassword)) {
		t.Fatal("the password reached the server")
	}
}

// Over TLS the same exchange sends the password inside the channel and works.
func TestMySQLFullAuthOverTLSSendsThePasswordInsideTheChannel(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, testHost)
	s := startMySQLStub(t, &mysqlStub{plugin: stubCachingSha2, fullAuth: true, tlsConfig: p.serverConfig(false)})
	tlsCfg, err := f.svc.tlsConfig(sslConn(SSLRequire, nil), nil)
	if err != nil {
		t.Fatal(err)
	}
	spec := mysqlSpec(s.addr())
	spec.TLS = tlsCfg
	connector, err := mysql.NewConnector(mysqlConfig(spec, nil))
	if err != nil {
		t.Fatal(err)
	}
	conn, err := connector.Connect(t.Context())
	if err != nil {
		t.Fatalf("connect over TLS: %v", err)
	}
	closeQuietly(conn)
	if got := s.afterFullAuth(); string(got) != testPassword+"\x00" {
		t.Fatalf("the stub got %q inside the channel", got)
	}
	if bytes.Contains(s.clientSent(), []byte(testPassword)) {
		t.Fatal("the password crossed the wire in the clear")
	}
}

func TestScrambleSHA256MatchesTheDriversDefinition(t *testing.T) {
	t.Parallel()
	if got := scrambleSHA256([]byte("abcdefghijklmnopqrst"), ""); len(got) != 0 {
		t.Fatalf("empty password scrambled to %x", got)
	}
	a, b := scrambleSHA256([]byte("abcdefghijklmnopqrst"), "pw"), scrambleSHA256([]byte("abcdefghijklmnopqrsu"), "pw")
	if len(a) != 32 || bytes.Equal(a, b) {
		t.Fatalf("scramble = %x / %x", a, b)
	}
}

// mysqlConnectOnly connects and returns at the end of the handshake.
func mysqlConnectOnly(t *testing.T, spec *Spec) error {
	t.Helper()
	connector, err := mysql.NewConnector(mysqlConfig(spec, nil))
	if err != nil {
		t.Fatal(err)
	}
	conn, err := connector.Connect(t.Context())
	if err != nil {
		return classifyMy(err, spec)
	}
	closeQuietly(conn)
	return nil
}

// The product rule: the unauthenticated RSA key fetch is allowed only for a
// direct connection to a loopback host, so a local MySQL 8 with SSL disabled
// works. The client then encrypts the password under the key the server gave.
func TestMySQLDirectLoopbackMayFetchTheServerKey(t *testing.T) {
	t.Parallel()
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	s := startMySQLStub(t, &mysqlStub{plugin: stubCachingSha2, fullAuth: true, rsaKey: key})
	spec := mysqlSpec(s.addr())
	spec.DirectLoopback = true
	if err := mysqlConnectOnly(t, spec); err != nil {
		t.Fatalf("direct loopback: %v", err)
	}
	if got := s.recoveredPassword(); string(got) != testPassword {
		t.Fatalf("the stub recovered %q from the encrypted answer", got)
	}
	if bytes.Contains(s.clientSent(), []byte(testPassword)) {
		t.Fatal("the password crossed the wire in the clear")
	}
}

// The rule's three cases, as the service builds the spec: direct loopback is
// allowed; a tunnel to a loopback host, and a direct non-loopback host, are not.
func TestMySQLKeyFetchRuleFollowsTheConnection(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	cases := []struct {
		name   string
		host   string
		ssh    string
		tunnel bool
		want   bool
	}{
		{"direct localhost", testLocalhost, "", false, true},
		{"direct 127.0.0.1", testLoopbackIP, "", false, true},
		{"direct ::1", "::1", "", false, true},
		{"direct remote", testHost, "", false, false},
		{"direct private", "10.0.0.5", "", false, false},
		{"tunnel to loopback", testLoopbackIP, testSSHGlobal, true, false},
		{"tunnel to remote", testHost, testSSHGlobal, true, false},
	}
	for _, tc := range cases {
		c := pgConn("a")
		c.Engine, c.Host, c.SSHConfigID = EngineMySQL, tc.host, tc.ssh
		spec, err := f.svc.spec(&c, &target{addr: "127.0.0.1:1", tunneled: tc.tunnel}, []byte("x"), nil, nil)
		if err != nil {
			t.Fatal(err)
		}
		if spec.DirectLoopback != tc.want {
			t.Errorf("%s: DirectLoopback = %v, want %v", tc.name, spec.DirectLoopback, tc.want)
		}
		if got := mysqlConfig(spec, nil).Net == "unix"; got != tc.want {
			t.Errorf("%s: the driver is told unix = %v, want %v", tc.name, got, tc.want)
		}
	}
}

// After an authentication switch the challenge is 21 bytes (NUL included); the
// nonce that encrypts the password is the first 20. A password of 20 characters
// or more shows the difference: with the NUL in, the stub could not decrypt it.
func TestMySQLAuthSwitchWithALongPasswordUsesTheTwentyByteNonce(t *testing.T) {
	t.Parallel()
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	long := "a-long-password-of-24-ch"
	s := startMySQLStub(t, &mysqlStub{switchTo: stubCachingSha2, fullAuth: true, rsaKey: key})
	spec := mysqlSpec(s.addr())
	spec.Password, spec.DirectLoopback = []byte(long), true
	if err := mysqlConnectOnly(t, spec); err != nil {
		t.Fatalf("auth switch: %v", err)
	}
	if got := s.recoveredPassword(); string(got) != long {
		t.Fatalf("the stub recovered %q, want the %d-character password", got, len(long))
	}
}

// Once the password was sent, a second "full authentication needed" ends the
// exchange instead of starting another round.
func TestMySQLRepeatedFullAuthIsMalformed(t *testing.T) {
	t.Parallel()
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	s := startMySQLStub(t, &mysqlStub{plugin: stubCachingSha2, fullAuth: true, rsaKey: key, repeatFull: true})
	spec := mysqlSpec(s.addr())
	spec.DirectLoopback = true
	if err := mysqlConnectOnly(t, spec); err == nil {
		t.Fatal("the exchange continued after the password was sent")
	}
	testutil.Await(t, s.acked) // the stub saw what the client did after the repeat
	if got := s.afterFullAuth(); len(got) != 0 {
		t.Fatalf("the client answered the repeated request with %v", got)
	}
}

// A testLocalhost that is not on loopback does not get the key fetch: the dial
// refuses it. A pipe has no IP at all.
func TestDirectLoopbackDialRefusesANonLoopbackPeer(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	c.Engine, c.Host = EngineMySQL, testLocalhost
	spec, err := f.svc.spec(&c, &target{addr: "127.0.0.1:1"}, []byte("x"), nil, nil)
	if err != nil || !spec.DirectLoopback {
		t.Fatalf("spec = %+v, %v", spec, err)
	}
	_, err = spec.Dial(t.Context()) // fakeNet hands out a pipe: no loopback IP
	wantCode(t, err, errcode.DatabaseUnreachable)
	ln := loopbackListener(t)
	f.net.err = nil
	real := &Service{net: osNetwork{}}
	spec2, err := real.spec(&c, &target{addr: ln.Addr().String()}, []byte("x"), nil, nil)
	if err != nil {
		t.Fatal(err)
	}
	conn, err := spec2.Dial(t.Context())
	if err != nil {
		t.Fatalf("a real loopback peer: %v", err)
	}
	closeQuietly(conn)
}

// A server that never ends a split packet must fail the connection once the
// logical packet passes the limit, instead of growing the host's memory.
func TestMySQLEndlessSplitPacketFailsTheConnection(t *testing.T) {
	t.Parallel()
	stub := startMySQLStub(t, &mysqlStub{endless: true})
	h, err := mysqlDriver{}.Open(t.Context(), mysqlSpec(stub.addr()))
	if err == nil {
		h.Close()
		t.Fatal("a statement answered with an endless packet succeeded")
	}
	testutil.Await(t, stub.endlessDone)
	if sent := stub.sent.Load(); sent < mysqlMaxPacketBytes/2 || sent > 2*mysqlMaxPacketBytes {
		t.Fatalf("the stub sent %d bytes before the connection failed, want about %d", sent, mysqlMaxPacketBytes)
	}
}

// The limiter follows packet framing without TLS: many packets are fine, one
// logical packet in pieces is not; with TLS it counts a command's response.
func TestLimitedConnFramingAndResponses(t *testing.T) {
	t.Parallel()
	frame := func(n uint32, seq byte) []byte {
		header := binary.LittleEndian.AppendUint32(nil, n&0xFFFFFF)
		header[3] = seq
		return append(header, make([]byte, n)...)
	}
	plain := &limitedConn{parse: true, packetLimit: 100}
	for i := range 50 { // 50 separate packets of 10 bytes: 500 bytes, none above the limit
		if !plain.account(frame(10, byte(i))) {
			t.Fatal("separate small packets were refused")
		}
	}
	// A header and a body in odd pieces still count.
	whole := frame(60, 0)
	if !plain.account(whole[:2]) || !plain.account(whole[2:7]) || !plain.account(whole[7:]) {
		t.Fatal("a packet read in pieces was refused")
	}
	max := &limitedConn{parse: true, packetLimit: 100}
	piece := frame(1<<24-1, 0)[:4] // a maximum-size packet continues the logical one
	if max.account(piece) {
		t.Fatal("a maximum-size packet above the limit was accepted")
	}
	tls := &limitedConn{responseLimit: 100}
	if !tls.account(make([]byte, 60)) || tls.account(make([]byte, 60)) {
		t.Fatal("the response limit did not apply")
	}
	tls.read = 0 // what a write does
	if !tls.account(make([]byte, 60)) {
		t.Fatal("a new command did not reset the count")
	}
}
