package sshconn

import (
	"context"
	"fmt"
	"net"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

// SSH-E05: a tunnel carries traffic both ways, and the listener is sshfake.Loopback
// only (SSH-E11).
func TestSSHE05ForwardCarriesTrafficBothWays(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	addr, release := e.mustForward(e.cfg.ID)
	defer release()
	if !strings.HasPrefix(addr, "127.0.0.1:") {
		t.Fatalf("local address = %q, want 127.0.0.1:<port>", addr)
	}
	if err := roundTrip(t, addr, "ping through the tunnel"); err != nil {
		t.Fatal(err)
	}
	if err := roundTrip(t, addr, "a second connection"); err != nil {
		t.Fatal(err)
	}
}

// SSH-E05: through a bastion with one jump.
func TestSSHE05ForwardThroughOneJump(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	cfg := e.jumpEnv()
	addr, release := e.mustForward(cfg.ID)
	defer release()
	if err := roundTrip(t, addr, "through bastion and target"); err != nil {
		t.Fatal(err)
	}
	if got := e.srv.Accepted.Load(); got != 1 {
		t.Fatalf("bastion connections = %d, want 1", got)
	}
}

// SSH-01: forwards of one configuration share one client.
func TestForwardsShareOneClient(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	a1, r1 := e.mustForward(e.cfg.ID)
	a2, r2 := e.mustForward(e.cfg.ID)
	defer r2()
	if a1 == a2 {
		t.Fatal("two forwards got the same local address")
	}
	if got := e.srv.Accepted.Load(); got != 1 {
		t.Fatalf("server connections = %d, want 1", got)
	}
	// Releasing one keeps the other working.
	r1()
	r1() // a second release is harmless
	if err := roundTrip(t, a2, "still up"); err != nil {
		t.Fatal(err)
	}
}

// SSH-E12: the last release closes the client after the idle time on the fake
// clock, not before.
func TestSSHE12IdleClosesTheClient(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	_, release := e.mustForward(e.cfg.ID)
	release()
	testutil.Spin(t, "idle and keepalive timers armed", func() bool { return e.clk.Pending() >= 2 })
	e.clk.Advance(IdleTimeout - time.Second)
	if got := e.srv.Ended.Load(); got != 0 {
		t.Fatalf("the client closed %d connection(s) before the idle time", got)
	}
	e.clk.Advance(time.Second)
	e.waitEnded()
}

// SSH-E12: a new forward before the idle time cancels the countdown.
func TestForwardBeforeIdleKeepsTheClient(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	_, release := e.mustForward(e.cfg.ID)
	release()
	testutil.Spin(t, "idle timer armed", func() bool { return e.clk.Pending() >= 2 })
	e.clk.Advance(IdleTimeout - time.Second)
	addr, r2 := e.mustForward(e.cfg.ID)
	defer r2()
	e.clk.Advance(time.Hour)
	if err := roundTrip(t, addr, "still here"); err != nil {
		t.Fatal(err)
	}
	if got := e.srv.Accepted.Load(); got != 1 {
		t.Fatalf("server connections = %d, want 1", got)
	}
}

// SSH-E12: a vault lock closes the client at once, with forwards open, and the
// forwards stop listening.
func TestSSHE12VaultLockClosesEverything(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	addr, release := e.mustForward(e.cfg.ID)
	defer release()
	if err := roundTrip(t, addr, "before the lock"); err != nil {
		t.Fatal(err)
	}
	e.vault.Lock()
	e.waitEnded()
	testutil.Poll(t, "the forward listener closes", func() bool {
		return roundTrip(t, addr, "x") != nil
	})
	if _, _, err := e.forward(e.cfg.ID); errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("Forward while locked: %v, want failed_precondition", err)
	}
}

// SSH-E13: the server drops mid-stream. The open connection errors, the actor
// reconnects exactly once and the forward works again.
func TestSSHE13DropReconnectsOnce(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	addr, release := e.mustForward(e.cfg.ID)
	defer release()
	var d net.Dialer
	open, err := d.DialContext(t.Context(), "tcp", addr)
	if err != nil {
		t.Fatal(err)
	}
	defer closeQuietly(open)
	if err = echoWithin(t, open, "first"); err != nil {
		t.Fatal(err)
	}
	e.srv.DropAll()
	if err = echoWithin(t, open, "second"); err == nil {
		t.Fatal("the connection open at the drop kept working")
	}
	testutil.Poll(t, "one reconnect", func() bool { return e.srv.Accepted.Load() == 2 })
	testutil.Poll(t, "the forward works again", func() bool { return roundTrip(t, addr, "again") == nil })
	if got := e.srv.Accepted.Load(); got != 2 {
		t.Fatalf("server connections = %d, want 2 (one reconnect)", got)
	}
}

// echoWithin runs one echo on conn and waits for its result.
func echoWithin(t *testing.T, conn net.Conn, msg string) error {
	t.Helper()
	done := make(chan error, 1)
	supervise.Go(t.Context(), "test.echo", func(context.Context) error {
		done <- echoOnce(conn, msg)
		return nil
	})
	if err := testutil.Await(t, done); err != nil {
		return fmt.Errorf("echo: %w", err)
	}
	return nil
}

// SSH-E13: when the reconnect fails there is no second try.
func TestSSHE13FailedReconnectIsNotRetried(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	addr, release := e.mustForward(e.cfg.ID)
	defer release()
	e.srv.RefuseAll.Store(true)
	e.srv.DropAll()
	testutil.Poll(t, "the reconnect attempt", func() bool { return e.srv.Accepted.Load() == 2 })
	e.clk.Advance(5 * time.Minute)
	if err := roundTrip(t, addr, "no client"); err == nil {
		t.Fatal("a connection through a dead client succeeded")
	}
	if got := e.srv.Accepted.Load(); got != 2 {
		t.Fatalf("server connections = %d, want 2", got)
	}
}

// SSH-E13: three missed keepalives on the fake clock end the client.
func TestSSHE13KeepaliveMissesEndTheClient(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	_, release := e.mustForward(e.cfg.ID)
	defer release()
	e.srv.MuteKeepalive.Store(true)
	// The first tick sends a probe, the next three find it unanswered.
	for range 4 {
		testutil.Spin(t, "keepalive timer armed", func() bool { return e.clk.Pending() >= 1 })
		e.clk.Advance(KeepaliveInterval)
	}
	e.waitEnded()
}

// SSH-E13: more than 64 forwards on one configuration are refused.
func TestSSHE13ForwardLimit(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	releases := make([]func(), 0, MaxForwards)
	for range MaxForwards {
		_, rel := e.mustForward(e.cfg.ID)
		releases = append(releases, rel)
	}
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.SSHForwardLimit)
	releases[0]()
	_, rel, err := e.forward(e.cfg.ID)
	if err != nil {
		t.Fatalf("Forward after a release: %v", err)
	}
	rel()
	for _, r := range releases {
		r()
	}
}

// SSH-E13: a server that never answers the handshake fails the step at 15 s.
func TestSSHE13HandshakeTimeout(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	e.srv.HangHandshake.Store(true)
	var res TestResult
	done := make(chan error, 1)
	handshaking := make(chan struct{}, 8)
	startTask(t, func() {
		r, err := e.svc.Test(t.Context(), e.cfg.ID, "", func(ev StepEvent) {
			if ev.Step == StepHandshake && ev.Status == StepRunning {
				handshaking <- struct{}{}
			}
		})
		res = r
		done <- err
	})
	// The deadline is armed before the step is reported.
	testutil.Await(t, handshaking)
	e.clk.Advance(DialTimeout)
	if err := testutil.Await(t, done); err != nil {
		t.Fatal(err)
	}
	if res.OK || res.Failed == nil || res.Failed.Step != StepHandshake || res.Failed.Code != errcode.DeadlineExceeded {
		t.Fatalf("result = %+v failed=%+v, want a deadline_exceeded at HANDSHAKE", res, res.Failed)
	}
}

func TestForwardRejectsBadTargets(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	for _, tc := range []struct {
		host string
		port int
	}{{"-oProxyCommand=x", 5432}, {"db host", 5432}, {"db.internal", 0}, {"db.internal", 70000}} {
		_, _, err := e.svc.Forward(t.Context(), e.cfg.ID, "", tc.host, tc.port)
		wantCode(t, err, errcode.SSHInvalidConfig)
	}
	_, _, err := e.svc.Forward(t.Context(), "no-such-config", "", "db.internal", 5432)
	wantCode(t, err, errcode.SSHNotFound)
	testutil.Poll(t, "the actor of a failed forward ends", func() bool { return e.svc.tunnels.hubCount() == 0 })
}
