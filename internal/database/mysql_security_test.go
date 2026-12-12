package database

import (
	"bytes"
	"context"
	"database/sql"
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
	cfg := mysqlConfig(&Spec{User: "u", Password: []byte("p")})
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
	cfg := mysqlConfig(mysqlSpec(stub.addr()))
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
	cfg := mysqlConfig(mysqlSpec(s.addr()))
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
		connector, err := mysql.NewConnector(mysqlConfig(spec))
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
