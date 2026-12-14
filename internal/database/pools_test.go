package database

import (
	"bytes"
	"context"
	"errors"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
)

// barrier returns once the pool actor handled everything posted before it.
func (f *fixture) barrier() {
	f.t.Helper()
	done := make(chan struct{})
	if !f.svc.pools.post(func(context.Context, *poolState) { close(done) }) {
		f.t.Fatal("the pool actor is gone")
	}
	testutil.Await(f.t, done)
}

func (f *fixture) acquire(id string) *Lease {
	f.t.Helper()
	l, err := f.svc.Acquire(f.t.Context(), id, "")
	if err != nil {
		f.t.Fatalf("Acquire: %v", err)
	}
	return l
}

func (f *fixture) assertOpen(h *fakeHandle) {
	f.t.Helper()
	select {
	case <-h.closed:
		f.t.Fatal("the pool was closed")
	default:
	}
}

type acquireOutcome struct {
	lease *Lease
	err   error
}

// acquireAsync runs Acquire in a supervised task and delivers its outcome.
func (f *fixture) acquireAsync(ctx context.Context, id string) <-chan acquireOutcome {
	out := make(chan acquireOutcome, 1)
	supervise.Go(ctx, "test.acquire", func(ctx context.Context) error {
		l, err := f.svc.Acquire(ctx, id, "")
		out <- acquireOutcome{l, err}
		return nil
	})
	return out
}

func TestPoolOpensOnFirstUseAndIsShared(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	if f.driver.opened() != 0 {
		t.Fatal("a pool was opened before first use")
	}
	l1, l2 := f.acquire(saved.ID), f.acquire(saved.ID)
	if f.driver.opened() != 1 || l1.Handle() != l2.Handle() {
		t.Fatalf("%d pools opened for one connection", f.driver.opened())
	}
	spec := f.driver.specs[0]
	if string(spec.Password) != testPassword || spec.User != testUser || spec.Database != testDB {
		t.Fatalf("spec = user %q db %q", spec.User, spec.Database)
	}
	if spec.TLS == nil || spec.TLS.ServerName != testHost {
		t.Fatalf("a non-loopback host did not default to TLS: %+v", spec.TLS)
	}
	names, err := f.svc.ListDatabases(t.Context(), saved.ID, "")
	if err != nil || len(names) != 2 {
		t.Fatalf("ListDatabases = %v, %v", names, err)
	}
	l1.Release()
	l1.Release() // harmless twice
	l2.Release()
}

// DB-10: a pool closes ten minutes after its last use, and a new use opens a
// fresh one.
func TestDB10PoolClosesAfterTenMinutesIdle(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	f.acquire(saved.ID).Release()
	f.barrier()
	h := f.driver.handle(0)
	f.clk.Advance(PoolIdleTimeout - time.Second)
	f.barrier()
	f.assertOpen(h)
	f.clk.Advance(time.Second)
	awaitClosed(t, h)
	if string(f.driver.specs[0].Password) == testPassword || !bytes.Equal(f.driver.specs[0].Password, make([]byte, len(testPassword))) {
		t.Error("the password was not zeroed when the pool closed")
	}
	f.acquire(saved.ID).Release()
	if f.driver.opened() != 2 {
		t.Fatalf("%d pools opened, want a fresh one after the idle close", f.driver.opened())
	}
}

// DB-E28: a pool is never idle while any session on it is open.
func TestDBE28PoolIsNeverIdleWhileALeaseIsOpen(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	session := f.acquire(saved.ID)
	f.acquire(saved.ID).Release() // a short use next to the open session
	f.barrier()
	h := f.driver.handle(0)
	f.clk.Advance(3 * PoolIdleTimeout)
	f.barrier()
	f.assertOpen(h)
	session.Release()
	f.barrier()
	f.clk.Advance(PoolIdleTimeout)
	awaitClosed(t, h)
}

// A use that comes back before the timer fires keeps the pool.
func TestPoolReuseStopsTheIdleTimer(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	f.acquire(saved.ID).Release()
	f.barrier()
	f.clk.Advance(PoolIdleTimeout - time.Second)
	again := f.acquire(saved.ID)
	f.clk.Advance(time.Hour)
	f.barrier()
	f.assertOpen(f.driver.handle(0))
	if f.driver.opened() != 1 {
		t.Fatalf("%d pools opened", f.driver.opened())
	}
	again.Release()
}

// DB-E02: a vault lock closes every pool, ends an open that is in flight and
// zeroes the passwords held in memory.
func TestDBE02VaultLockClosesEveryPool(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	a, b := pgConn("a"), pgConn("b")
	sa, sb := f.saveWithPassword(&a), f.saveWithPassword(&b)
	la, lb := f.acquire(sa.ID), f.acquire(sb.ID)
	ha, hb := f.driver.handle(0), f.driver.handle(1)
	held := f.driver.specs[0]
	f.vault.Lock()
	awaitClosed(t, ha)
	awaitClosed(t, hb)
	if !bytes.Equal(held.Password, make([]byte, len(testPassword))) {
		t.Error("a lock left a password in a pool's spec")
	}
	la.Release()
	lb.Release()
	_, err := f.svc.Acquire(t.Context(), sa.ID, "")
	wantCode(t, err, errcode.FailedPrecondition)
	cheapvault.Unlock(t, f.vault)
	f.acquire(sa.ID).Release()
	if f.driver.opened() != 3 {
		t.Fatalf("%d pools opened, want a new one after the unlock", f.driver.opened())
	}
}

func TestDBE02VaultLockEndsAnOpenInFlight(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.driver.openGate = make(chan struct{})
	f.driver.opening = make(chan struct{})
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	res := f.acquireAsync(t.Context(), saved.ID)
	testutil.Await(t, f.driver.opening) // the driver is mid-open
	f.vault.Lock()
	got := testutil.Await(t, res)
	if got.err == nil || got.lease != nil {
		t.Fatalf("an open that a lock cancelled returned %+v", got)
	}
	if f.driver.opened() != 0 {
		t.Fatal("a pool opened after the lock")
	}
}

// A pool that finishes opening for a vault that locked meanwhile is closed, even
// when the lock request has not been handled yet.
func TestPoolOpenedAfterALockIsClosed(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	h := &fakeHandle{d: f.driver, closed: make(chan struct{})}
	spec := &Spec{Password: []byte("pw")}
	reply := make(chan acquireResult, 1)
	done := make(chan struct{})
	f.svc.pools.post(func(ctx context.Context, st *poolState) {
		_, cancel := context.WithCancel(ctx)
		st.entries[poolKey{conn: "c"}] = &poolEntry{gen: 1, waiters: []chan acquireResult{reply}, cancelOpen: cancel}
		// The lock only signals the actor, which is busy here: the open finishes
		// first and must notice the lock itself.
		f.vault.Lock()
		f.svc.pools.finishOpen(st, poolKey{conn: "c"}, 1, h, spec, nil, nil)
		close(done)
	})
	testutil.Await(t, done)
	got := testutil.Await(t, reply)
	if errcode.CodeOf(got.err) != errcode.FailedPrecondition || got.lease != nil {
		t.Fatalf("waiter got %+v", got)
	}
	awaitClosed(t, h)
}

func TestSavingAConnectionClosesItsPool(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	l := f.acquire(saved.ID)
	h := f.driver.handle(0)
	saved.Host = "new.example.internal"
	if _, err := f.svc.Save(t.Context(), &SaveInput{Config: saved}); err != nil {
		t.Fatal(err)
	}
	awaitClosed(t, h)
	l.Release()
	f.acquire(saved.ID).Release()
	if f.driver.opened() != 2 || f.driver.specs[1].TLS.ServerName != "new.example.internal" {
		t.Fatal("the new settings were not used")
	}
}

func TestAcquireFailureReachesEveryWaiterAndIsNotCached(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	f.driver.mu.Lock()
	f.driver.openGate = make(chan struct{})
	f.driver.opening = make(chan struct{}, 2)
	f.driver.openErr = newConnectError(errcode.DatabaseAuthFailed, "", &Spec{})
	gate := f.driver.openGate
	f.driver.mu.Unlock()
	one, two := f.acquireAsync(t.Context(), saved.ID), f.acquireAsync(t.Context(), saved.ID)
	testutil.Await(t, f.driver.opening)
	close(gate)
	for _, r := range []acquireOutcome{testutil.Await(t, one), testutil.Await(t, two)} {
		if errcode.CodeOf(r.err) != errcode.DatabaseAuthFailed {
			t.Fatalf("waiter got %+v", r)
		}
	}
	f.driver.mu.Lock()
	f.driver.openErr, f.driver.openGate, f.driver.opening = nil, nil, nil
	f.driver.mu.Unlock()
	f.acquire(saved.ID).Release()
	if f.driver.opened() != 1 {
		t.Fatalf("%d pools opened after the failure, want a fresh attempt", f.driver.opened())
	}
}

// A caller that gave up on Acquire must not leave a lease behind: the pool
// still goes idle.
func TestAbandonedAcquireReleasesItsLease(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.driver.openGate = make(chan struct{})
	f.driver.opening = make(chan struct{})
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	ctx, cancel := context.WithCancel(t.Context())
	res := f.acquireAsync(ctx, saved.ID)
	testutil.Await(t, f.driver.opening)
	cancel()
	if got := testutil.Await(t, res); got.err == nil {
		t.Fatal("a cancelled Acquire succeeded")
	}
	close(f.driver.openGate)
	// The drained lease is released, the idle timer arms and closes the pool.
	if err := f.clk.BlockUntilPending(t.Context(), 1+retentionTimers); err != nil {
		t.Fatal(err)
	}
	h := f.driver.handle(0)
	f.clk.Advance(PoolIdleTimeout)
	awaitClosed(t, h)
}

func TestMissingPasswordIsReportedAndNothingIsOpened(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.save(&c)
	_, err := f.svc.Acquire(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.DatabasePasswordRequired)
	if f.driver.opened() != 0 {
		t.Fatal("a pool opened without a password")
	}
	none := pgConn("none")
	none.Auth = AuthNone
	ns := f.save(&none)
	f.acquire(ns.ID).Release()
	if f.driver.specs[0].Password != nil {
		t.Fatal("an auth none connection carried a password")
	}
}

func TestNeverPasswordIsProvidedOnceAndExpires(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	c.SaveMode = SaveNever
	saved := f.save(&c)
	_, err := f.svc.Acquire(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.DatabasePasswordRequired)
	if err = f.svc.ProvideSecret(t.Context(), saved.ID, "", Secrets{Password: redact.NewSecret(testPassword)}); err != nil {
		t.Fatal(err)
	}
	f.acquire(saved.ID).Release()
	if string(f.driver.specs[0].Password) != testPassword {
		t.Fatal("the provided password did not reach the driver")
	}
	// It was taken: the next attempt (after the pool closes) asks again.
	f.svc.pools.closeConn(saved.ID)
	f.barrier()
	_, err = f.svc.Acquire(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.DatabasePasswordRequired)
	// A provided password older than its TTL is dropped.
	if err = f.svc.ProvideSecret(t.Context(), saved.ID, "", Secrets{Password: redact.NewSecret(testPassword)}); err != nil {
		t.Fatal(err)
	}
	f.clk.Advance(providedTTL + time.Second)
	_, err = f.svc.Acquire(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.DatabasePasswordRequired)
	// A lock drops a provided password.
	if err = f.svc.ProvideSecret(t.Context(), saved.ID, "", Secrets{Password: redact.NewSecret(testPassword)}); err != nil {
		t.Fatal(err)
	}
	f.vault.Lock()
	cheapvault.Unlock(t, f.vault)
	_, err = f.svc.Acquire(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.DatabasePasswordRequired)
}

func TestProvideSecretRefusals(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	forever := pgConn("a")
	fs := f.save(&forever)
	for name, in := range map[string]Secrets{"empty": {}, "huge": {Password: redact.NewSecret(string(make([]byte, MaxSecretBytes+1)))}} {
		if err := f.svc.ProvideSecret(t.Context(), fs.ID, "", in); errcode.CodeOf(err) != errcode.DatabaseInvalidConnection {
			t.Errorf("%s: %v", name, err)
		}
	}
	err := f.svc.ProvideSecret(t.Context(), fs.ID, "", Secrets{Password: redact.NewSecret("x")})
	wantCode(t, err, errcode.DatabaseInvalidConnection) // not a NEVER connection
	f.vault.Lock()
	err = f.svc.ProvideSecret(t.Context(), fs.ID, "", Secrets{Password: redact.NewSecret("x")})
	wantCode(t, err, errcode.FailedPrecondition)
}

func TestProvidedSecretsAreBounded(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	var first string
	for i := range maxProvided + 3 {
		c := pgConn("n" + string(rune('a'+i%26)) + string(rune('a'+i/26)))
		c.SaveMode = SaveNever
		saved := f.save(&c)
		if first == "" {
			first = saved.ID
		}
		if err := f.svc.ProvideSecret(t.Context(), saved.ID, "", Secrets{Password: redact.NewSecret("x")}); err != nil {
			t.Fatal(err)
		}
		f.clk.Advance(time.Second)
	}
	f.svc.memMu.Lock()
	n := len(f.svc.provided)
	_, firstKept := f.svc.provided[memKey{first, kindPassword}]
	f.svc.memMu.Unlock()
	if n != maxProvided || firstKept {
		t.Fatalf("%d provided secrets held, oldest kept = %v", n, firstKept)
	}
}

// ---- Tunnel (DB-E01, DB-19) ----

func tunneledConn() Connection {
	c := pgConn("a")
	c.SSHConfigID = testSSHGlobal
	return c
}

func TestPoolForwardsThroughTheTunnelAndReleasesIt(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := tunneledConn()
	saved := f.saveWithPassword(&c)
	l := f.acquire(saved.ID)
	if fw, rel := f.tunnels.stats(); fw != 1 || rel != 0 {
		t.Fatalf("forwards %d, released %d", fw, rel)
	}
	if f.tunnels.hosts[0] != testHost {
		t.Fatalf("forwarded to %q, want the real host", f.tunnels.hosts[0])
	}
	// The driver dials the tunnel's loopback port; verify-full would still check
	// the real host.
	conn, err := f.driver.specs[0].Dial(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	closeQuietly(conn)
	if got := f.net.dialed[0]; got != "127.0.0.1:40001" {
		t.Fatalf("dialed %q", got)
	}
	if f.driver.specs[0].TLS.ServerName != testHost {
		t.Fatalf("ServerName = %q, want the real host", f.driver.specs[0].TLS.ServerName)
	}
	l.Release()
	f.svc.pools.closeConn(saved.ID)
	awaitClosed(t, f.driver.handle(0))
	testutil.Await(t, f.tunnels.relCh)
	if _, rel := f.tunnels.stats(); rel != 1 {
		t.Fatalf("released %d forwards", rel)
	}
}

// A dial that fails through the tunnel drops the pool, so the next use opens a
// new forward (a new local port) instead of redialing a dead one.
func TestTunnelDialFailureDropsThePool(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := tunneledConn()
	saved := f.saveWithPassword(&c)
	f.acquire(saved.ID).Release()
	f.net.err = errcode.New(errcode.DatabaseUnreachable, "refused")
	_, err := f.driver.specs[0].Dial(t.Context())
	wantCode(t, err, errcode.DatabaseTunnelFailed)
	awaitClosed(t, f.driver.handle(0))
	f.net.err = nil
	f.acquire(saved.ID).Release()
	if fw, _ := f.tunnels.stats(); fw != 2 || f.tunnels.hosts[1] != testHost {
		t.Fatalf("%d forwards, want a second one", fw)
	}
	// A direct connection's dial failure is the plain code.
	d := pgConn("direct")
	ds := f.saveWithPassword(&d)
	f.acquire(ds.ID).Release()
	f.net.err = errcode.New(errcode.DatabaseUnreachable, "refused")
	_, err = f.driver.specs[2].Dial(t.Context())
	wantCode(t, err, errcode.DatabaseUnreachable)
}

// A tunnel that keeps dropping is retried with a growing delay on the clock,
// never in a tight loop.
func TestForwardRetriesBackOff(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.tunnels.errs = []error{errcode.New(errcode.SSHConnectFailed, "down"), errcode.New(errcode.SSHConnectFailed, "down")}
	c := tunneledConn()
	saved := f.saveWithPassword(&c)
	res := f.acquireAsync(t.Context(), saved.ID)
	if err := f.clk.BlockUntilPending(t.Context(), 1+retentionTimers); err != nil {
		t.Fatal(err)
	}
	if fw, _ := f.tunnels.stats(); fw != 1 {
		t.Fatalf("%d forwards before the first delay passed", fw)
	}
	f.clk.Advance(forwardBackoff - time.Nanosecond)
	if fw, _ := f.tunnels.stats(); fw != 1 {
		t.Fatalf("%d forwards before the delay was over", fw)
	}
	f.clk.Advance(time.Nanosecond)
	if err := f.clk.BlockUntilPending(t.Context(), 1+retentionTimers); err != nil {
		t.Fatal(err)
	}
	f.clk.Advance(2*forwardBackoff - time.Nanosecond)
	if fw, _ := f.tunnels.stats(); fw != 2 {
		t.Fatalf("%d forwards, want the delay to double", fw)
	}
	f.clk.Advance(time.Nanosecond)
	got := testutil.Await(t, res)
	if got.err != nil {
		t.Fatalf("Acquire: %v", got.err)
	}
	if fw, _ := f.tunnels.stats(); fw != 3 {
		t.Fatalf("%d forwards", fw)
	}
	got.lease.Release()
}

func TestForwardGivesUpAfterTheAttemptsAndOnPermanentErrors(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := tunneledConn()
	saved := f.saveWithPassword(&c)
	// A host key problem is not retried at all, and its code reaches the client.
	f.tunnels.errs = []error{errcode.New(errcode.SSHHostKeyUnknown, "unknown")}
	_, err := f.svc.Acquire(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.DatabaseTunnelFailed)
	var ce *ConnectError
	if !errors.As(err, &ce) || ce.TunnelCode != string(errcode.SSHHostKeyUnknown) {
		t.Fatalf("tunnel code = %+v", ce)
	}
	if fw, _ := f.tunnels.stats(); fw != 1 {
		t.Fatalf("%d forwards for a permanent error", fw)
	}
	// Without a tunnel service the connection cannot open.
	f.opts.Tunnels = nil
	svc := f.build()
	_, err = svc.Acquire(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.DatabaseTunnelFailed)
}

func TestForwardIsStoppedByTheContext(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.tunnels.errs = []error{errcode.New(errcode.SSHConnectFailed, "down"), errcode.New(errcode.SSHConnectFailed, "down"), errcode.New(errcode.SSHConnectFailed, "down")}
	c := tunneledConn()
	saved := f.saveWithPassword(&c)
	res := f.acquireAsync(t.Context(), saved.ID)
	if err := f.clk.BlockUntilPending(t.Context(), 1+retentionTimers); err != nil {
		t.Fatal(err)
	}
	f.vault.Lock() // cancels the open, which is sleeping between attempts
	got := testutil.Await(t, res)
	if got.err == nil {
		t.Fatal("a cancelled open succeeded")
	}
	if fw, _ := f.tunnels.stats(); fw != 1 {
		t.Fatalf("%d forwards after the cancel", fw)
	}
}

// An open pool serves only the workspaces that can see its connection, and its
// tunnel is asked for in the connection's own scope.
func TestOpenPoolDoesNotServeAnotherWorkspace(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := wsConn("w", testWS)
	c.SSHConfigID = testSSHWorkspace
	saved := f.saveWithPassword(&c)
	lease, err := f.svc.Acquire(t.Context(), saved.ID, testWS)
	if err != nil {
		t.Fatal(err)
	}
	defer lease.Release()
	_, err = f.svc.Acquire(t.Context(), saved.ID, "ws-2")
	wantCode(t, err, errcode.DatabaseNotFound)
	_, err = f.svc.ListDatabases(t.Context(), saved.ID, "ws-2")
	wantCode(t, err, errcode.DatabaseNotFound)
	if names, listErr := f.svc.ListDatabases(t.Context(), saved.ID, testWS); listErr != nil || len(names) == 0 {
		t.Fatalf("the owner workspace: %v, %v", names, listErr)
	}
	if got := f.tunnels.workspaces; len(got) != 1 || got[0] != testWS {
		t.Fatalf("Forward asked in workspaces %v, want the connection's own", got)
	}
	// A Global connection is asked for with an empty workspace, whoever opened it.
	g := pgConn("g")
	g.SSHConfigID = testSSHGlobal
	gs := f.saveWithPassword(&g)
	gl, err := f.svc.Acquire(t.Context(), gs.ID, "ws-2")
	if err != nil {
		t.Fatal(err)
	}
	gl.Release()
	if got := f.tunnels.workspaces; got[len(got)-1] != "" {
		t.Fatalf("Forward asked in workspace %q for a Global connection", got[len(got)-1])
	}
}
