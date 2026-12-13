package database

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

func (f *fixture) runTest(in *TestInput) (TestResult, []StepEvent, error) {
	f.t.Helper()
	return f.runTestCtx(f.t.Context(), in)
}

func (f *fixture) runTestCtx(ctx context.Context, in *TestInput) (TestResult, []StepEvent, error) {
	f.t.Helper()
	var events []StepEvent
	res, err := f.svc.Test(ctx, in, func(ev StepEvent) { events = append(events, ev) })
	return res, events, err
}

func ok(steps ...Step) []StepEvent {
	out := make([]StepEvent, 0, len(steps))
	for _, s := range steps {
		out = append(out, StepEvent{Step: s, Status: StatusOK})
	}
	return out
}

func withPassword() Secrets { return Secrets{Password: redact.NewSecret(testPassword)} }

// DB-E01: the test walks the tunnel, TCP, SSL, auth, database and SELECT 1 in
// order and returns the server version.
func TestDBE01TestConnectionWalksEveryStepThroughATunnel(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	res, events, err := f.runTest(&TestInput{Config: tunneledConn(), Secrets: withPassword()})
	if err != nil || !res.OK || res.Failed != nil || res.ServerVersion != "17.2" {
		t.Fatalf("Test = %+v, %v", res, err)
	}
	if diff := cmp.Diff(ok(StepTunnel, StepTCP, StepSSL, StepAuth, StepDatabase, StepQuery), events); diff != "" {
		t.Fatalf("steps (-want +got):\n%s", diff)
	}
	if fw, rel := f.tunnels.stats(); fw != 1 || rel != 1 {
		t.Fatalf("forwards %d released %d: a test must release its tunnel", fw, rel)
	}
	awaitClosed(t, f.driver.handle(0))
	if string(f.driver.specs[0].Password) == testPassword {
		t.Error("the test left its password in the spec")
	}
}

func TestDBE01TestConnectionDirectHasNoTunnelStep(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	res, events, err := f.runTest(&TestInput{Config: pgConn("direct"), Secrets: withPassword()})
	if err != nil || !res.OK {
		t.Fatalf("direct Test = %+v, %v", res, err)
	}
	if diff := cmp.Diff(ok(StepTCP, StepSSL, StepAuth, StepDatabase, StepQuery), events); diff != "" {
		t.Fatalf("direct steps (-want +got):\n%s", diff)
	}
	awaitClosed(t, f.driver.handle(0))
}

// The form need not be saved, so it may lack a name and a label.
func TestTestConnectionAcceptsAnUnsavedForm(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	form := Connection{Engine: EngineMySQL, Host: testLoopbackIP, User: testRoot, Auth: AuthNone, SaveMode: SaveNever}
	if res, _, err := f.runTest(&TestInput{Config: form}); err != nil || !res.OK {
		t.Fatalf("an unsaved form = %+v, %v", res, err)
	}
	if f.driver.specs[0].Password != nil || f.driver.specs[0].TLS != nil {
		t.Fatalf("auth none on loopback: %+v", f.driver.specs[0])
	}
}

type stepCase struct {
	name string
	code errcode.Code
	step Step
}

func TestTestConnectionMapsFailuresToSteps(t *testing.T) {
	t.Parallel()
	for _, tc := range []stepCase{
		{"tls", errcode.DatabaseTLSFailed, StepSSL},
		{"file", errcode.DatabaseFileInvalid, StepSSL},
		{"auth", errcode.DatabaseAuthFailed, StepAuth},
		{"database", errcode.DatabaseDBNotFound, StepDatabase},
		{"timeout", errcode.DatabaseTimeout, StepTCP},
		{"unreachable", errcode.DatabaseUnreachable, StepTCP},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			assertFailedStep(t, &tc)
		})
	}
}

func assertFailedStep(t *testing.T, tc *stepCase) {
	t.Helper()
	f := newFixture(t)
	ce := newConnectError(tc.code, "role "+testUser+" rejected "+testPassword, &Spec{User: testUser, Password: []byte(testPassword)})
	ce.err = errcode.New(tc.code, "x")
	f.driver.openErr = ce
	res, events, err := f.runTest(&TestInput{Config: pgConn("a"), Secrets: withPassword()})
	if err != nil || res.OK || res.Failed == nil || res.Failed.Step != tc.step || res.Failed.Code != tc.code {
		t.Fatalf("Test = %+v, %v", res, err)
	}
	want := append(ok(StepTCP), StepEvent{Step: tc.step, Status: StatusFailed, Code: tc.code})
	if diff := cmp.Diff(want, events); diff != "" {
		t.Fatalf("steps (-want +got):\n%s", diff)
	}
	if strings.Contains(res.ServerMessage, testPassword) || strings.Contains(res.ServerMessage, testUser) {
		t.Fatalf("server message leaks: %q", res.ServerMessage)
	}
	if res.ServerMessage != "role  rejected " {
		t.Fatalf("server message = %q", res.ServerMessage)
	}
}

func TestTestConnectionTunnelFailure(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.tunnels.errs = []error{errcode.New(errcode.SSHHostKeyChanged, "changed")}
	res, events, err := f.runTest(&TestInput{Config: tunneledConn(), Secrets: withPassword()})
	if err != nil || res.OK || res.Failed.Step != StepTunnel || res.Failed.Code != errcode.DatabaseTunnelFailed || res.Failed.TunnelCode != string(errcode.SSHHostKeyChanged) {
		t.Fatalf("tunnel failure = %+v, %v", res, err)
	}
	if len(events) != 1 {
		t.Fatalf("events after a failed tunnel: %+v", events)
	}
	if f.driver.opened() != 0 {
		t.Fatal("the driver ran after the tunnel failed")
	}
}

var errPlainDial = errors.New("tls: handshake looks like TLS")

// TCP: refused and timed out are told apart; anything else from the dial is
// still the TCP step and never a TLS verdict.
func TestTestConnectionTCPFailures(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	for want, dialErr := range map[errcode.Code]error{
		errcode.DatabaseUnreachable: errcode.New(errcode.DatabaseUnreachable, "refused"),
		errcode.DatabaseTimeout:     context.DeadlineExceeded,
	} {
		f.net.err = dialErr
		res, _, err := f.runTest(&TestInput{Config: pgConn("a"), Secrets: withPassword()})
		if err != nil || res.Failed == nil || res.Failed.Step != StepTCP || res.Failed.Code != want {
			t.Fatalf("TCP failure %v = %+v, %v", dialErr, res, err)
		}
	}
	f.net.err = errPlainDial
	res, _, err := f.runTest(&TestInput{Config: pgConn("a"), Secrets: withPassword()})
	if err != nil || res.Failed.Step != StepTCP || res.Failed.Code != errcode.DatabaseUnreachable {
		t.Fatalf("a dial failure = %+v, %v", res, err)
	}
}

func TestTestConnectionQueryFailure(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.driver.pingErr = newConnectError(errcode.DatabaseUnreachable, "boom "+testUser, &Spec{User: testUser})
	res, events, err := f.runTest(&TestInput{Config: pgConn("a"), Secrets: Secrets{Password: redact.NewSecret(testPassword)}})
	if err != nil || res.OK || res.Failed.Step != StepQuery || res.ServerMessage != "boom " {
		t.Fatalf("Test = %+v, %v", res, err)
	}
	if events[len(events)-1].Step != StepQuery || events[len(events)-1].Status != StatusFailed {
		t.Fatalf("events = %+v", events)
	}
}

func TestTestConnectionNeedsAPasswordForPasswordAuth(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	res, events, err := f.runTest(&TestInput{Config: pgConn("a")})
	if err != nil || res.OK || res.Failed.Step != StepAuth || res.Failed.Code != errcode.DatabasePasswordRequired || len(events) != 1 {
		t.Fatalf("Test = %+v, %+v, %v", res, events, err)
	}
	if f.driver.opened() != 0 || len(f.net.dialed) != 0 {
		t.Fatal("a connection was attempted without a password")
	}
}

// A saved connection's test falls back to its stored secrets; a password from
// the form or from a parsed URL wins.
func TestTestConnectionStoredAndTypedSecrets(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	if res, _, err := f.runTest(&TestInput{Config: saved}); err != nil || !res.OK {
		t.Fatalf("stored password: %+v, %v", res, err)
	}
	if got := string(f.driver.specs[0].Password); got != "" && got == testPassword {
		t.Fatal("the stored password was left in the spec")
	}
	awaitClosed(t, f.driver.handle(0))
	if res, _, err := f.runTest(&TestInput{Config: saved, Secrets: Secrets{Password: redact.NewSecret("typed")}}); err != nil || !res.OK {
		t.Fatalf("typed password: %+v, %v", res, err)
	}
	awaitClosed(t, f.driver.handle(1))
}

func TestTestConnectionPendingPasswordSurvivesTheTest(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	parsed, err := f.svc.ParseURL("postgres://u:from-url@h/db")
	if err != nil {
		t.Fatal(err)
	}
	if res, _, testErr := f.runTest(&TestInput{Config: hostH(), PendingID: parsed.PendingID}); testErr != nil || !res.OK {
		t.Fatalf("pending password: %+v, %v", res, testErr)
	}
	if mustPending(f, parsed.PendingID, testShortHost) == nil {
		t.Fatal("a test consumed the pending password; the Save that follows needs it")
	}
	awaitClosed(t, f.driver.handle(0))
}

func TestTestConnectionNeverModeUsesTheProvidedPassword(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	n := pgConn("never")
	n.SaveMode = SaveNever
	ns := f.save(&n)
	if err := f.svc.ProvideSecret(t.Context(), ns.ID, "", Secrets{Password: redact.NewSecret("provided")}); err != nil {
		t.Fatal(err)
	}
	if res, _, err := f.runTest(&TestInput{Config: ns}); err != nil || !res.OK {
		t.Fatalf("provided password: %+v, %v", res, err)
	}
	awaitClosed(t, f.driver.handle(0))
}

// An id the caller cannot see is not found.
func TestTestConnectionOfAnotherWorkspacesConnection(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	w := wsConn("w", testWS)
	ws := f.saveWithPassword(&w)
	_, _, err := f.runTest(&TestInput{Config: ws, WorkspaceID: "ws-2"})
	if code := errcode.CodeOf(err); code != errcode.DatabaseNotFound && code != errcode.DatabaseInvalidConnection {
		t.Fatalf("a foreign workspace's connection: %v", err)
	}
}

func TestTestConnectionRefusals(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	bad := pgConn("a")
	bad.Host = "a b"
	_, _, err := f.runTest(&TestInput{Config: bad})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
	ssh := pgConn("a")
	ssh.SSHConfigID = testNope
	_, _, err = f.runTest(&TestInput{Config: ssh, Secrets: Secrets{Password: redact.NewSecret("x")}})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
	// A workspace form takes the caller's workspace.
	res, _, err := f.runTest(&TestInput{Config: pgConn("w"), WorkspaceID: testWS, Secrets: Secrets{Password: redact.NewSecret("x")}})
	if err != nil || !res.OK {
		t.Fatalf("workspace test = %+v, %v", res, err)
	}
	f.vault.Lock()
	_, _, err = f.runTest(&TestInput{Config: pgConn("a")})
	wantCode(t, err, errcode.FailedPrecondition)
}

// A lock cancels a test that is still connecting.
func TestTestConnectionIsCancelledByALock(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.driver.openGate = make(chan struct{})
	f.driver.opening = make(chan struct{})
	type outcome struct {
		res TestResult
		err error
	}
	out := make(chan outcome, 1)
	supervise.Go(t.Context(), "test.run", func(ctx context.Context) error {
		res, _, err := f.runTestCtx(ctx, &TestInput{Config: pgConn("a"), Secrets: withPassword()})
		out <- outcome{res, err}
		return nil
	})
	testutil.Await(t, f.driver.opening)
	f.vault.Lock()
	got := testutil.Await(t, out)
	wantCode(t, got.err, errcode.FailedPrecondition)
}

func TestTestResultNeverHoldsThePassword(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.driver.openErr = newConnectError(errcode.DatabaseAuthFailed, "FATAL password "+testPassword, &Spec{Password: []byte(testPassword)})
	res, events, err := f.runTest(&TestInput{Config: pgConn("a"), Secrets: Secrets{Password: redact.NewSecret(testPassword)}})
	if err != nil {
		t.Fatal(err)
	}
	if s := fmt.Sprintf("%+v %+v", res, events); strings.Contains(s, testPassword) {
		t.Fatalf("the result holds the password: %s", s)
	}
}

// hostH is a form for the host testShortHost of the URLs the tests parse.
func hostH() Connection {
	c := pgConn("b")
	c.Host = testShortHost
	return c
}
