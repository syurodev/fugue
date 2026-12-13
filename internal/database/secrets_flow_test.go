package database

import (
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
)

// An UNTIL_RESTART password is read from RAM at connect time, and a lock takes
// it away: the next connect asks for it again.
func TestUntilRestartPasswordServesTheNextConnectUntilALock(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	c.SaveMode = SaveUntilRestart
	saved := f.saveWithPassword(&c)
	f.acquire(saved.ID).Release()
	if string(f.driver.specs[0].Password) != testPassword {
		t.Fatal("the RAM password did not reach the driver")
	}
	f.vault.Lock()
	awaitClosed(t, f.driver.handle(0))
	cheapvault.Unlock(t, f.vault)
	_, err := f.svc.Acquire(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.DatabasePasswordRequired)
}

// A secret store that fails is reported by code alone.
func TestStoredPasswordReadFailureCarriesOnlyTheCode(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	f.secrets.mu.Lock()
	clear(f.secrets.values["secret-1"])
	delete(f.secrets.values, "secret-1")
	f.secrets.mu.Unlock()
	_, err := f.svc.Acquire(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.StoreRecordNotFound)
	if err.Error() == "" || len(err.Error()) > 200 {
		t.Fatalf("error = %q", err)
	}
}

// The client key's password is resolved like the password and unlocks the key.
func TestKeyPasswordUnlocksTheClientKeyAtConnect(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := newPKI(t, testHost)
	c := pgConn("a")
	c.SSL = SSL{Mode: SSLVerifyFull, CAPath: p.caPath, CertPath: p.clientPath, KeyPath: p.encKeyPath}
	saved, err := f.svc.Save(t.Context(), &SaveInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(testPassword), KeyPassword: redact.NewSecret("key-pass")}})
	if err != nil {
		t.Fatal(err)
	}
	f.acquire(saved.ID).Release()
	if got := f.driver.specs[0].TLS; got == nil || len(got.Certificates) != 1 {
		t.Fatalf("the client certificate was not loaded: %+v", got)
	}
	// Without the key password the connect is refused with the file code.
	if _, err = f.svc.Save(t.Context(), &SaveInput{Config: saved, ClearKeyPassword: true}); err != nil {
		t.Fatal(err)
	}
	_, err = f.svc.Acquire(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.DatabaseFileInvalid)
}

func TestTestConnectionFileFailureIsTheSSLStep(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	c.SSL = SSL{Mode: SSLVerifyFull, CAPath: "/nonexistent/ca.pem"}
	res, events, err := f.runTest(&TestInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(testPassword)}})
	if err != nil || res.OK || res.Failed.Step != StepSSL || res.Failed.Code != errcode.DatabaseFileInvalid {
		t.Fatalf("Test = %+v, %v", res, err)
	}
	if last := events[len(events)-1]; last.Step != StepSSL || last.Status != StatusFailed {
		t.Fatalf("events = %+v", events)
	}
	if f.driver.opened() != 0 {
		t.Fatal("the driver ran with an unreadable CA file")
	}
}

func TestOSNetworkDialsAndReportsRefusal(t *testing.T) {
	t.Parallel()
	ln := loopbackListener(t)
	addr := ln.Addr().String()
	conn, err := osNetwork{}.DialContext(t.Context(), "tcp4", addr)
	if err != nil {
		t.Fatal(err)
	}
	closeQuietly(conn)
	closeQuietly(ln)
	_, err = osNetwork{}.DialContext(t.Context(), "tcp4", addr)
	wantCode(t, err, errcode.DatabaseUnreachable)
}
