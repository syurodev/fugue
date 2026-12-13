package sshconn

import (
	"context"
	"crypto/rand"
	"errors"
	"net"
	"strings"
	"testing"

	"golang.org/x/crypto/ssh"
	"golang.org/x/crypto/ssh/knownhosts"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/sshfake"
)

// A server whose key changed from one trusted in Fugue (which never writes
// known_hosts) is a change with the trusted fingerprint shown, not a new host.
func TestSSHE06ChangedFromFugueTrustedKey(t *testing.T) {
	t.Parallel()
	e := newEnvUntrusted(t, "")
	old := "SHA256:" + strings.Repeat("Q", 43)
	if _, err := e.svc.TrustHostKey(t.Context(), e.cfg.ID, "", old); err != nil {
		t.Fatal(err)
	}
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.SSHHostKeyChanged)
	ce := connectErrOf(t, err)
	if len(ce.Known) != 1 || ce.Known[0] != old || ce.Fingerprint != ssh.FingerprintSHA256(e.srv.HostKey.PublicKey()) {
		t.Fatalf("changed error = %+v, want the trusted %s on file", ce, old)
	}
}

// certChecker builds a checker over a known_hosts holding lines for the host
// at 127.0.0.1:2222.
func certChecker(t *testing.T, lines ...string) *hostKeyChecker {
	t.Helper()
	home := t.TempDir()
	mkdirAllT(t, home+"/.ssh")
	writeFileT(t, home+"/.ssh/known_hosts", []byte(strings.Join(lines, "\n")+"\n"))
	ck, cerr := newHostKeyChecker(home, nil, HopTarget)
	if cerr != nil {
		t.Fatal(cerr)
	}
	return ck
}

func hostCert(t *testing.T, host ssh.PublicKey) *ssh.Certificate {
	t.Helper()
	cert := &ssh.Certificate{Key: host, CertType: ssh.HostCert, ValidBefore: ssh.CertTimeInfinity}
	if err := cert.SignCert(rand.Reader, sshfake.NewHostSigner(t)); err != nil {
		t.Fatal(err)
	}
	return cert
}

const certHost = "[127.0.0.1]:2222"

// A certificate host key is judged by the key under it: revoked stays revoked
// and a different key stays a change.
func TestSSHE06CertificateHostKeyCannotBypassKnownHosts(t *testing.T) {
	t.Parallel()
	host := sshfake.NewHostSigner(t).PublicKey()
	remote := &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 2222}
	t.Run("revoked", func(t *testing.T) {
		t.Parallel()
		ck := certChecker(t, "@revoked "+knownhosts.Line([]string{certHost}, host))
		if err := ck.callback("127.0.0.1:2222", remote, hostCert(t, host)); err == nil {
			t.Fatal("a certificate over a revoked key was accepted")
		}
		verdict, _ := ck.result()
		if errcode.CodeOf(verdict) != errcode.SSHHostKeyRevoked {
			t.Fatalf("verdict = %v, want host_key_revoked", verdict)
		}
	})
	t.Run("changed", func(t *testing.T) {
		t.Parallel()
		old := sshfake.NewHostSigner(t).PublicKey()
		ck := certChecker(t, knownhosts.Line([]string{certHost}, old))
		if err := ck.callback("127.0.0.1:2222", remote, hostCert(t, host)); err == nil {
			t.Fatal("a certificate over another key was accepted")
		}
		verdict, _ := ck.result()
		if errcode.CodeOf(verdict) != errcode.SSHHostKeyChanged || len(verdict.Known) != 1 || verdict.Known[0] != ssh.FingerprintSHA256(old) {
			t.Fatalf("verdict = %+v, want host_key_changed from the old key", verdict)
		}
	})
	t.Run("algorithms", func(t *testing.T) {
		t.Parallel()
		for _, a := range certChecker(t).algorithms("127.0.0.1:2222", false) {
			if strings.HasSuffix(a, "-cert-v01@openssh.com") {
				t.Fatalf("certificate algorithm %s is offered", a)
			}
		}
	})
}

// A workspace configuration is not usable from another workspace.
func TestForwardNeedsAVisibleConfig(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	cfg := e.cfg
	cfg.ID, cfg.Name, cfg.Scope = "", "ws-config", Scope{Kind: ScopeWorkspace, WorkspaceID: "ws-1"}
	ws := e.save(&cfg)
	if _, err := e.svc.TrustHostKey(t.Context(), ws.ID, "ws-1", ssh.FingerprintSHA256(e.srv.HostKey.PublicKey())); err != nil {
		t.Fatal(err)
	}
	_, _, err := e.svc.Forward(t.Context(), ws.ID, "ws-2", sshfake.Loopback, e.echo.Port)
	wantCode(t, err, errcode.SSHNotFound)
	_, release, err := e.svc.Forward(t.Context(), ws.ID, "ws-1", sshfake.Loopback, e.echo.Port)
	if err != nil {
		t.Fatal(err)
	}
	release()
}

func (e *env) listenerClosed(addr string) {
	e.t.Helper()
	testutil.Poll(e.t, "the forward listener closes", func() bool { return roundTrip(e.t, addr, "x") != nil })
}

// Editing a connection field closes the open client; a rename does not.
func TestEditingTheTargetClosesItsClient(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	addr, release := e.mustForward(e.cfg.ID)
	defer release()
	renamed := e.cfg
	renamed.Name = "renamed"
	e.cfg = e.save(&renamed)
	if err := roundTrip(t, addr, "still up"); err != nil {
		t.Fatalf("a rename closed the client: %v", err)
	}
	edited := e.cfg
	edited.User = otherUser
	e.save(&edited)
	e.listenerClosed(addr)
}

func TestEditingTheJumpClosesTheTargetClient(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	target := e.jumpEnv()
	addr, release := e.mustForward(target.ID)
	defer release()
	jump := e.cfg
	jump.User = otherUser
	e.save(&jump)
	e.listenerClosed(addr)
}

func TestDeletingTheConfigClosesItsClient(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	addr, release := e.mustForward(e.cfg.ID)
	defer release()
	if res, err := e.svc.Delete(t.Context(), e.cfg.ID, "", true); err != nil || !res.Deleted {
		t.Fatalf("Delete = %+v, %v", res, err)
	}
	e.listenerClosed(addr)
}

// A vault lock ends a Test that is waiting on a server, with no clock advance.
func TestLockCancelsARunningTest(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	e.srv.HangHandshake.Store(true)
	handshaking := make(chan struct{}, 8)
	done := make(chan TestResult, 1)
	startTask(t, func() {
		res, err := e.svc.Test(t.Context(), e.cfg.ID, "", func(ev StepEvent) {
			if ev.Step == StepHandshake && ev.Status == StepRunning {
				handshaking <- struct{}{}
			}
		})
		if err != nil {
			t.Error(err)
		}
		done <- res
	})
	testutil.Await(t, handshaking)
	e.vault.Lock()
	res := testutil.Await(t, done)
	if res.Failed == nil || res.Failed.Code != errcode.Canceled {
		t.Fatalf("result = %+v, want a canceled step", res.Failed)
	}
}

// A provided secret is dropped when its time is up on the clock, even if no
// attempt ever asks for it.
func TestProvidedSecretExpiresOnItsOwn(t *testing.T) {
	t.Parallel()
	e := newEnvWith(t, keyPassphrase)
	e.cfg = e.neverConfig()
	e.provide()
	count := func() int {
		e.svc.memMu.Lock()
		defer e.svc.memMu.Unlock()
		return len(e.svc.provided)
	}
	if count() != 1 {
		t.Fatal("the secret was not kept")
	}
	e.clk.Advance(providedTTL)
	testutil.Poll(t, "the provided secret is dropped", func() bool { return count() == 0 })
}

// A trusted fingerprint belongs to the host and port it was trusted for.
func TestSavingAnotherHostDropsTrustedKeys(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	renamed := e.cfg
	renamed.Name = "renamed"
	if got := e.save(&renamed); len(got.TrustedHostKeys) != 1 {
		t.Fatalf("a rename dropped the trusted keys: %v", got.TrustedHostKeys)
	}
	moved := e.cfg
	moved.Host = "other.example.internal"
	if got := e.save(&moved); len(got.TrustedHostKeys) != 0 {
		t.Fatalf("a new host kept the trusted keys: %v", got.TrustedHostKeys)
	}
	back, err := e.svc.Get(t.Context(), e.cfg.ID, "")
	if err != nil || len(back.TrustedHostKeys) != 0 {
		t.Fatalf("stored trusted keys = %v, %v", back.TrustedHostKeys, err)
	}
}

// A server that completes the handshake and drops every time is reconnected
// once, not chased; a new forward gets a new try.
func TestSSHE13DropLoopReconnectsOnce(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	_, release := e.mustForward(e.cfg.ID)
	defer release()
	e.srv.DropAfterAuth.Store(true)
	e.srv.DropAll()
	testutil.Poll(t, "the one reconnect", func() bool { return e.srv.Accepted.Load() == 2 })
	testutil.Poll(t, "the actor gives up", func() bool { return strings.Contains(e.logs.String(), "not reconnecting") })
	if got := e.srv.Accepted.Load(); got != 2 {
		t.Fatalf("server connections = %d, want 2", got)
	}
	e.srv.DropAfterAuth.Store(false)
	_, rel2, err := e.forward(e.cfg.ID)
	if err != nil {
		t.Fatalf("a new forward after the loop: %v", err)
	}
	rel2()
	if got := e.srv.Accepted.Load(); got != 3 {
		t.Fatalf("server connections = %d, want 3 after a new forward", got)
	}
}

// An actor that is being stopped answers a new request with errHubClosed so
// Forward starts over on a fresh one.
func TestAcquireOnAStoppingHubRetries(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	h := &hub{m: e.svc.tunnels, id: e.cfg.ID}
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	req := &acquireReq{host: sshfake.Loopback, port: 1, reply: make(chan acquireRes, 1)}
	h.onAcquire(ctx, &hubState{}, req)
	if got := (<-req.reply).err; !errors.Is(got, errHubClosed) {
		t.Fatalf("reply = %v, want errHubClosed", got)
	}
}

// Editing the jump while the target is still connecting stops that connect.
func TestEditingTheJumpDuringTheFirstConnectStopsIt(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	target := e.jumpEnv()
	e.srv.HangHandshake.Store(true)
	done := make(chan error, 1)
	startTask(t, func() {
		_, rel, err := e.svc.Forward(t.Context(), target.ID, "", sshfake.Loopback, e.echo.Port)
		if err == nil {
			rel()
		}
		done <- err
	})
	testutil.Poll(t, "the bastion saw the connect", func() bool { return e.srv.Accepted.Load() == 1 })
	jump := e.cfg
	jump.User = otherUser
	e.save(&jump)
	// The stopped connect is abandoned and Forward retries on a fresh actor;
	// with the bastion answering again that retry succeeds.
	e.srv.HangHandshake.Store(false)
	if err := testutil.Await(t, done); err != nil {
		t.Fatalf("the retry after the jump edit failed: %v", err)
	}
	if got := e.srv.Accepted.Load(); got < 2 {
		t.Fatalf("bastion connections = %d, want a second after the edit", got)
	}
}

const otherUser = "someone-else"
