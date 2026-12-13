package sshconn

import (
	"context"
	"crypto/rand"
	"crypto/rsa"
	"net"
	"testing"

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/sshfake"
)

// SSH-15: a server whose only host key algorithm is ssh-rsa (SHA-1) is
// reached with a warning, not refused; a server that offers better is never
// asked for SHA-1.
func TestSSHE15Sha1OnlyHostKeyWarns(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	rsaKey, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	base, err := ssh.NewSignerFromKey(rsaKey)
	if err != nil {
		t.Fatal(err)
	}
	algSigner, ok := base.(ssh.AlgorithmSigner)
	if !ok {
		t.Fatal("rsa signer is not an AlgorithmSigner")
	}
	sha1Only, err := ssh.NewSignerWithAlgorithms(algSigner, []string{ssh.KeyAlgoRSA})
	if err != nil {
		t.Fatal(err)
	}
	srv := sshfake.Start(t, sha1Only, sshfake.Authorizing(e.signer))
	cfg := e.cfg
	cfg.Port = srv.Port
	cfg.Name = "legacy"
	cfg.ID = ""
	cfg = e.save(&cfg)
	e.trust(cfg.ID, srv)
	res, err := e.svc.Test(t.Context(), cfg.ID, "", nil)
	if err != nil || !res.OK {
		t.Fatalf("Test: %v %+v", err, res.Failed)
	}
	if len(res.Warnings) != 1 || res.Warnings[0] != WarningSHA1HostKey {
		t.Fatalf("warnings = %v, want %s", res.Warnings, WarningSHA1HostKey)
	}
	// The modern server of the env never triggers it.
	if res := e.testResult(); !res.OK || len(res.Warnings) != 0 {
		t.Fatalf("modern server: ok %v warnings %v", res.OK, res.Warnings)
	}
}

// A caller that gives up while the connection is being made leaves no actor
// and no forward behind.
func TestForwardCanceledWhileConnecting(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	e.srv.HangHandshake.Store(true)
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	done := make(chan error, 1)
	startTask(t, func() {
		_, _, err := e.svc.Forward(ctx, e.cfg.ID, "", sshfake.Loopback, e.echo.Port)
		done <- err
	})
	testutil.Poll(t, "the server accepted the connection", func() bool { return e.srv.Accepted.Load() == 1 })
	cancel()
	wantCode(t, testutil.Await(t, done), errcode.Canceled)
	testutil.Poll(t, "the actor ends", func() bool { return e.svc.tunnels.hubCount() == 0 })
}

// Close closes every open client and refuses new forwards.
func TestCloseClosesTunnels(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	_, release := e.mustForward(e.cfg.ID)
	defer release()
	e.svc.Close()
	e.waitEnded()
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.Unavailable)
}

// SSH-E11: whatever the server or the configuration says, the listener of a
// forward is on 127.0.0.1.
func TestSSHE11ListenerIsLoopback(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	for range 3 {
		addr, release := e.mustForward(e.cfg.ID)
		host, _ := splitHostPort(t, addr)
		if host != sshfake.Loopback {
			t.Fatalf("listener host = %q, want 127.0.0.1", host)
		}
		release()
	}
}

// Releasing a forward whose connection is still opening its channel does not
// wait for the server: a stalled direct-tcpip cannot hang the caller.
func TestReleaseDoesNotWaitForAStalledChannel(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	e.srv.StallChannel.Store(true)
	addr, release := e.mustForward(e.cfg.ID)
	var d net.Dialer
	conn, err := d.DialContext(t.Context(), "tcp", addr)
	if err != nil {
		t.Fatal(err)
	}
	defer closeQuietly(conn)
	testutil.Poll(t, "the channel open reached the server", func() bool { return e.srv.ChannelOpens.Load() == 1 })
	done := make(chan struct{})
	startTask(t, func() {
		release()
		close(done)
	})
	testutil.Await(t, done)
}

// An actor that left the manager's map but is still shutting down (a connect
// attempt in flight cannot be interrupted) is still waited for by Close: the
// stress run caught one outliving its test.
func TestManagerWaitOutlastsAnActorThatIsShuttingDown(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	m := newManager(f.svc)
	release := make(chan struct{})
	h := &hub{id: "x"}
	h.task = supervise.Go(t.Context(), "test.slow-shutdown", func(context.Context) error {
		<-release
		return nil
	})
	m.mu.Lock()
	m.hubs["x"] = h
	m.mu.Unlock()
	m.remove(h)
	m.mu.Lock()
	dying := len(m.dying)
	m.mu.Unlock()
	if dying != 1 {
		t.Fatalf("%d actors tracked as shutting down, want 1", dying)
	}
	waited := make(chan struct{})
	supervise.Go(t.Context(), "test.wait", func(context.Context) error {
		m.wait()
		close(waited)
		return nil
	})
	close(release)
	testutil.Await(t, waited)
}
