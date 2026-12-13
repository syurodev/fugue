package database

import (
	"errors"
	"fmt"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

const urlCanary = "pw-canary-7391!"

// DB-E03: every accepted form, with and without a password.
func TestDBE03ParseConnectionURLForms(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name, url string
		want      Connection
		pw        bool
	}{
		{"postgres", "postgres://alice:" + urlCanary + "@db.example.internal:6432/shop", Connection{Engine: EnginePostgres, Host: testHost, Port: 6432, Database: testShop, User: "alice"}, true},
		{"postgresql default port", "postgresql://alice@db.example.internal/shop", Connection{Engine: EnginePostgres, Host: testHost, Port: 5432, Database: testShop, User: "alice"}, false},
		{"mysql", "mysql://bob:" + urlCanary + "@db.example.internal/shop", Connection{Engine: EngineMySQL, Host: testHost, Port: 3306, Database: testShop, User: "bob"}, true},
		{"mariadb", "mariadb://bob@db.example.internal:3307/shop", Connection{Engine: EngineMySQL, Host: testHost, Port: 3307, Database: testShop, User: "bob"}, false},
		{"jdbc postgresql", "jdbc:postgresql://db.example.internal:5433/shop?user=carol&password=" + urlCanary, Connection{Engine: EnginePostgres, Host: testHost, Port: 5433, Database: testShop, User: "carol"}, true},
		{"jdbc mysql", "jdbc:mysql://db.example.internal/shop?user=dave", Connection{Engine: EngineMySQL, Host: testHost, Port: 3306, Database: testShop, User: "dave"}, false},
		{"jdbc upper", "JDBC:MYSQL://db.example.internal/shop", Connection{Engine: EngineMySQL, Host: testHost, Port: 3306, Database: testShop}, false},
		{
			"sslmode verify-full", "postgres://a@db.example.internal/x?sslmode=verify-full&sslrootcert=/etc/ca.pem&sslcert=/etc/c.pem&sslkey=/etc/k.pem",
			Connection{Engine: EnginePostgres, Host: testHost, Port: 5432, Database: "x", User: "a", SSL: SSL{Mode: SSLVerifyFull, CAPath: testCAPath, CertPath: testCertPath, KeyPath: testKeyPath}},
			false,
		},
		{"sslmode disable", "postgres://a@h/x?sslmode=disable", Connection{Engine: EnginePostgres, Host: testShortHost, Port: 5432, Database: "x", User: "a", SSL: SSL{Mode: SSLDisable}}, false},
		{"sslmode prefer is require", "postgres://a@h/x?sslmode=prefer", Connection{Engine: EnginePostgres, Host: testShortHost, Port: 5432, Database: "x", User: "a", SSL: SSL{Mode: SSLRequire}}, false},
		{"sslmode verify-ca", "postgres://a@h/x?sslmode=verify-ca", Connection{Engine: EnginePostgres, Host: testShortHost, Port: 5432, Database: "x", User: "a", SSL: SSL{Mode: SSLVerifyCA}}, false},
		{"unknown sslmode is require", "postgres://a@h/x?sslmode=whatever", Connection{Engine: EnginePostgres, Host: testShortHost, Port: 5432, Database: "x", User: "a", SSL: SSL{Mode: SSLRequire}}, false},
		{"mysql ssl-mode", "mysql://a@h/x?ssl-mode=VERIFY_IDENTITY", Connection{Engine: EngineMySQL, Host: testShortHost, Port: 3306, Database: "x", User: "a", SSL: SSL{Mode: SSLVerifyFull}}, false},
		{"mysql useSSL false", "jdbc:mysql://h/x?useSSL=false", Connection{Engine: EngineMySQL, Host: testShortHost, Port: 3306, Database: "x", SSL: SSL{Mode: SSLDisable}}, false},
		{"mysql useSSL true", "jdbc:mysql://h/x?useSSL=true", Connection{Engine: EngineMySQL, Host: testShortHost, Port: 3306, Database: "x", SSL: SSL{Mode: SSLRequire}}, false},
		{"mysql sslMode", "jdbc:mysql://h/x?sslMode=DISABLED", Connection{Engine: EngineMySQL, Host: testShortHost, Port: 3306, Database: "x", SSL: SSL{Mode: SSLDisable}}, false},
		{"ipv6 host", "postgres://a@[2001:db8::1]:5432/x", Connection{Engine: EnginePostgres, Host: "2001:db8::1", Port: 5432, Database: "x", User: "a"}, false},
		{"escaped password", "postgres://a:p%40ss%2Fw@h/x", Connection{Engine: EnginePostgres, Host: testShortHost, Port: 5432, Database: "x", User: "a"}, true},
		{"no database", "postgres://a@h", Connection{Engine: EnginePostgres, Host: testShortHost, Port: 5432, User: "a"}, false},
	}
	f := newFixture(t)
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got, err := f.svc.ParseURL(tc.url)
			if err != nil {
				t.Fatal(err)
			}
			if diff := cmp.Diff(tc.want, got.Connection); diff != "" {
				t.Errorf("fields mismatch (-want +got):\n%s", diff)
			}
			if got.PasswordPresent != tc.pw || (got.PendingID != "") != tc.pw {
				t.Errorf("password_present = %v, pending = %q, want %v", got.PasswordPresent, got.PendingID, tc.pw)
			}
			if strings.Contains(fmt.Sprintf("%+v", got), urlCanary) {
				t.Errorf("the result holds the password: %+v", got)
			}
		})
	}
}

// DB-E03: the password never appears in an error, not even when the URL does
// not parse, and a URL over 8 KiB is refused.
func TestDBE03ParseErrorsNeverEchoThePassword(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	bad := []string{
		"postgres://u:" + urlCanary + "@host:notaport/db",
		"postgres://u:" + urlCanary + "@host:99999/db",
		"postgres://u:" + urlCanary + "@/db",
		"postgres://u:" + urlCanary + "@ho st/db",
		"postgres://u:" + urlCanary + "@host/db/extra",
		"postgres://u:" + urlCanary + "@host:5432/db%zz",
		"postgres://u:" + urlCanary + "@host,host2/db",
		"ftp://u:" + urlCanary + "@host/db",
		"://u:" + urlCanary + "@host/db",
		"jdbc:oracle:thin:u/" + urlCanary + "@host",
		"mysql://u:" + urlCanary + "@-oProxy/db",
		"postgres://u:" + urlCanary + "@host/db\x00",
		urlCanary,
		"",
		"postgres://u:" + strings.Repeat("x", MaxURLBytes),
	}
	for _, raw := range bad {
		_, err := f.svc.ParseURL(raw)
		wantCode(t, err, errcode.DatabaseInvalidURL)
		if strings.Contains(err.Error(), urlCanary) || strings.Contains(err.Error(), "host") {
			t.Errorf("the error echoes its input: %v", err)
		}
		var coded *errcode.Error
		if errors.As(err, &coded) && coded.Unwrap() != nil {
			t.Errorf("the error keeps the parser's cause: %v", coded.Unwrap())
		}
	}
	if mustPending(f, "anything", testShortHost) != nil {
		t.Error("a failed parse left a pending password")
	}
}

func TestParseURLRefusesAHugePassword(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	_, err := f.svc.ParseURL("postgres://u:" + strings.Repeat("p", MaxSecretBytes+1) + "@h/db")
	wantCode(t, err, errcode.DatabaseInvalidURL)
}

// The password moves into the pending save: Save and Test take it by handle,
// once, and a lock drops it.
func TestParsedPasswordMovesIntoThePendingSave(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	parsed, err := f.svc.ParseURL("postgres://alice:" + urlCanary + "@db.example.internal/shop")
	if err != nil || parsed.PendingID == "" {
		t.Fatalf("ParseURL = %+v, %v", parsed, err)
	}
	c := parsed.Connection
	c.Name, c.EnvLabel, c.Auth, c.SaveMode = testShop, labelDev, AuthUserPassword, SaveForever
	c.Scope = Scope{Kind: ScopeGlobal}
	saved, err := f.svc.Save(t.Context(), &SaveInput{Config: c, PendingID: parsed.PendingID})
	if err != nil || !saved.HasPassword {
		t.Fatalf("Save = %+v, %v", saved, err)
	}
	got, err := f.secrets.ReadSecret(t.Context(), "secret-1")
	if err != nil || string(got) != urlCanary {
		t.Fatalf("stored password = %q, %v", got, err)
	}
	if mustPending(f, parsed.PendingID, testHost) != nil {
		t.Error("the pending password survived its Save")
	}
	// An explicit password wins over the pending one.
	p2, err := f.svc.ParseURL("postgres://alice:" + urlCanary + "@db.example.internal/shop")
	if err != nil {
		t.Fatal(err)
	}
	c.Name = "shop2"
	c.ID = ""
	if _, err = f.svc.Save(t.Context(), &SaveInput{Config: c, PendingID: p2.PendingID, Secrets: Secrets{Password: redact.NewSecret("explicit")}}); err != nil {
		t.Fatal(err)
	}
	if got, readErr := f.secrets.ReadSecret(t.Context(), "secret-2"); readErr != nil || string(got) != "explicit" {
		t.Fatalf("the explicit password lost to the pending one: %q, %v", got, readErr)
	}
}

// A lock drops a pending password and refuses to hold a new one.
func TestLockDropsPendingPasswords(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p3, err := f.svc.ParseURL("postgres://alice:" + urlCanary + "@db.example.internal/shop")
	if err != nil {
		t.Fatal(err)
	}
	f.vault.Lock()
	if mustPending(f, p3.PendingID, testHost) != nil {
		t.Error("a pending password survived a vault lock")
	}
	_, err = f.svc.ParseURL("postgres://alice:" + urlCanary + "@db.example.internal/shop")
	wantCode(t, err, errcode.FailedPrecondition)
	// While locked a URL without a password still parses: no secret is held.
	if _, err := f.svc.ParseURL("postgres://alice@db.example.internal/shop"); err != nil {
		t.Errorf("a URL without a password failed while locked: %v", err)
	}
}

func TestPendingPasswordsExpireAndAreBounded(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	first, err := f.svc.ParseURL("postgres://a:p1@h/x")
	if err != nil {
		t.Fatal(err)
	}
	f.clk.Advance(pendingTTL + 1)
	if mustPending(f, first.PendingID, testShortHost) != nil {
		t.Error("an expired pending password was served")
	}
	ids := make([]string, 0, maxPending+2)
	for i := range maxPending + 2 {
		p, err := f.svc.ParseURL(fmt.Sprintf("postgres://a:p%d@h/x", i))
		if err != nil {
			t.Fatal(err)
		}
		ids = append(ids, p.PendingID)
		f.clk.Advance(1)
	}
	f.svc.memMu.Lock()
	n := len(f.svc.pending)
	f.svc.memMu.Unlock()
	if n != maxPending {
		t.Errorf("%d pending passwords held, want at most %d", n, maxPending)
	}
	if mustPending(f, ids[0], testShortHost) != nil || mustPending(f, ids[len(ids)-1], testShortHost) == nil {
		t.Error("eviction did not drop the oldest")
	}
}

// DB-E03: the URL parser fuzz target. Whatever the input, the password never
// shows in a field or an error, and the parser never panics.
func FuzzParseConnectionURL(f *testing.F) {
	for _, seed := range []string{
		"postgres://u:" + urlCanary + "@h:5432/db?sslmode=require",
		"jdbc:mysql://h/db?user=u&password=" + urlCanary,
		"mysql://u:" + urlCanary + "@[::1]:3306/db",
		"postgres://u:" + urlCanary + "@h:notaport/db",
		"jdbc:postgresql://h/db?password=" + urlCanary + "&sslmode=verify-full",
		"://" + urlCanary,
		"postgres://" + urlCanary + "@",
		"%zz" + urlCanary,
	} {
		f.Add(seed)
	}
	f.Fuzz(checkParsedURL)
}

// checkParsedURL is the fuzz property: an error is the fixed coded one and never
// echoes the password, and an accepted URL gives a usable host and port without
// the userinfo leaking into a field.
func checkParsedURL(t *testing.T, raw string) {
	t.Helper()
	got, err := parseURL(raw)
	if err != nil {
		if strings.Contains(err.Error(), urlCanary) || errcode.CodeOf(err) != errcode.DatabaseInvalidURL {
			t.Fatalf("a refused URL gave %q (code %q)", err, errcode.CodeOf(err))
		}
		return
	}
	// The canary may legitimately sit in the path (the database name); what must
	// never happen is the userinfo's password leaking into a field.
	if got.password != "" && (strings.Contains(got.conn.User, ":"+got.password) || strings.Contains(got.conn.Host, got.password+"@")) {
		t.Fatalf("the userinfo leaked into a field: %+v", got.conn)
	}
	if got.conn.Host == "" || got.conn.Port < 1 || got.conn.Port > 65535 {
		t.Fatalf("an accepted URL gave host %q port %d", got.conn.Host, got.conn.Port)
	}
}

// mustPending is the pending password for an endpoint, or nil.
func mustPending(f *fixture, id, host string) []byte {
	c := pgConn("a")
	c.Host = host
	pw, err := f.svc.peekPending(id, &c)
	if err != nil {
		return nil
	}
	return pw
}

// The pending password goes only to the host and port it was parsed for.
func TestPendingPasswordIsBoundToItsEndpoint(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	parsed, err := f.svc.ParseURL("postgres://u:" + urlCanary + "@db.example.internal:5433/x")
	if err != nil {
		t.Fatal(err)
	}
	for name, mut := range map[string]func(*Connection){
		"another host": func(c *Connection) { c.Host = testEvilHost },
		"port":         func(c *Connection) { c.Port = 5432 },
	} {
		c := pgConn("a")
		c.Port = 5433
		mut(&c)
		if _, err := f.svc.Save(t.Context(), &SaveInput{Config: c, PendingID: parsed.PendingID}); errcode.CodeOf(err) != errcode.DatabaseInvalidConnection {
			t.Errorf("Save with another %s = %v", name, err)
		}
		res, _, err := f.runTest(&TestInput{Config: c, PendingID: parsed.PendingID})
		if err != nil || res.OK || res.Failed.Code != errcode.DatabasePasswordRequired {
			t.Errorf("Test with another %s = %+v, %v", name, res, err)
		}
	}
	if f.driver.opened() != 0 || len(f.net.dialed) != 0 {
		t.Fatal("a connection was attempted with a password parsed for another endpoint")
	}
	same := pgConn("a")
	same.Port = 5433
	if _, err := f.svc.Save(t.Context(), &SaveInput{Config: same, PendingID: parsed.PendingID}); err != nil {
		t.Fatalf("the parsed endpoint: %v", err)
	}
}

// A saved connection's password is not sent to another endpoint by a test.
func TestStoredPasswordIsNotSentToAnotherEndpoint(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, testHost)
	c := pgConn("a")
	c.SSL = SSL{Mode: SSLVerifyCA, CAPath: p.caPath, CertPath: p.clientPath, KeyPath: p.clientKey}
	saved := f.saveWithPassword(&c)
	cases := map[string]func(*Connection){
		"host":                func(c *Connection) { c.Host = testEvilHost },
		"port":                func(c *Connection) { c.Port = 6000 },
		"user":                func(c *Connection) { c.User = testRoot },
		"engine":              func(c *Connection) { c.Engine = EngineMySQL },
		"tunnel":              func(c *Connection) { c.SSHConfigID = testSSHGlobal },
		"weaker":              func(c *Connection) { c.SSL.Mode = SSLRequire },
		"another CA":          func(c *Connection) { c.SSL.CAPath = "/tmp/attacker-ca.pem" },
		"another certificate": func(c *Connection) { c.SSL.CertPath = "/tmp/other.pem" },
		"no CA":               func(c *Connection) { c.SSL.CAPath = "" },
		"off":                 func(c *Connection) { c.SSL = SSL{Mode: SSLDisable} },
	}
	for name, mut := range cases {
		form := saved
		mut(&form)
		res, _, err := f.runTest(&TestInput{Config: form})
		if err != nil || res.OK || res.Failed.Code != errcode.DatabasePasswordRequired {
			t.Errorf("%s: %+v, %v", name, res, err)
		}
	}
	if f.driver.opened() != 0 {
		t.Fatal("the stored password was used for another endpoint")
	}
	// The same endpoint, or a stronger SSL mode, still works.
	for name, mut := range map[string]func(*Connection){"same": func(*Connection) {}, "stronger": func(c *Connection) { c.SSL.Mode = SSLVerifyFull }} {
		form := saved
		mut(&form)
		if res, _, err := f.runTest(&TestInput{Config: form}); err != nil || !res.OK {
			t.Errorf("%s: %+v, %v", name, res, err)
		}
	}
}

// A parsed password is released only for an SSL mode at least as strong as the
// URL's and only when no tunnel is added that the URL did not name.
func TestPendingPasswordIsBoundToItsSSLModeAndTunnel(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	parsed, err := f.svc.ParseURL("postgres://u:" + urlCanary + "@db.example.internal/x?sslmode=verify-full")
	if err != nil {
		t.Fatal(err)
	}
	form := func(mut func(*Connection)) *Connection {
		c := pgConn("a")
		c.SSL.Mode = SSLVerifyFull
		mut(&c)
		return &c
	}
	for name, c := range map[string]*Connection{
		"weaker":   form(func(c *Connection) { c.SSL.Mode = SSLVerifyCA }),
		"disabled": form(func(c *Connection) { c.SSL = SSL{Mode: SSLDisable} }),
		"a tunnel": form(func(c *Connection) { c.SSHConfigID = testSSHGlobal }),
		"require":  form(func(c *Connection) { c.SSL.Mode = SSLRequire }),
	} {
		if pw, pendErr := f.svc.peekPending(parsed.PendingID, c); pw != nil || errcode.CodeOf(pendErr) != errcode.DatabaseInvalidConnection {
			t.Errorf("%s: released %v, %v", name, pw != nil, pendErr)
		}
	}
	if pw, pendErr := f.svc.peekPending(parsed.PendingID, form(func(*Connection) {})); pw == nil || pendErr != nil {
		t.Fatalf("the URL's own endpoint and mode: %v", pendErr)
	}
	// A URL that said nothing about SSL puts no floor under it.
	open, err := f.svc.ParseURL("postgres://u:x@db.example.internal/x")
	if err != nil {
		t.Fatal(err)
	}
	if pw, pendErr := f.svc.peekPending(open.PendingID, form(func(c *Connection) { c.SSL.Mode = SSLRequire })); pw == nil || pendErr != nil {
		t.Fatalf("a URL without sslmode: %v", pendErr)
	}
}
