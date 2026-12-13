package sshconn

import (
	"context"
	"errors"
	"net"
	"slices"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil/sshfake"
)

var errNoSuchHost = errors.New("no such host")

// hookNet resolves every name to sshfake.Loopback unless told to fail.
type hookNet struct {
	lookupErr error
}

func (h hookNet) LookupHost(context.Context, string) ([]string, error) {
	if h.lookupErr != nil {
		return nil, h.lookupErr
	}
	return []string{sshfake.Loopback}, nil
}

func (hookNet) DialContext(ctx context.Context, network, addr string) (net.Conn, error) {
	var d net.Dialer
	c, err := d.DialContext(ctx, network, addr)
	if err != nil {
		return nil, errcode.Wrap(errcode.Unavailable, "dial", err)
	}
	return c, nil
}

func collect(events *[]StepEvent) func(StepEvent) {
	return func(e StepEvent) { *events = append(*events, e) }
}

// SSH-E14: a good Test reports every step in order.
func TestSSHE14StepsInOrder(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	e.opts.Net = hookNet{}
	e.svc = e.build()
	cfg := e.cfg
	cfg.Host = "bastion.example.internal"
	e.cfg = e.save(&cfg)
	// A new host forgets the keys trusted for the old one.
	e.trust(e.cfg.ID, e.srv)
	var events []StepEvent
	res, err := e.svc.Test(t.Context(), e.cfg.ID, "", collect(&events))
	if err != nil || !res.OK {
		t.Fatalf("Test: %v %+v", err, res.Failed)
	}
	var oks []Step
	for _, ev := range events {
		if ev.Status == StepOK {
			oks = append(oks, ev.Step)
		}
	}
	want := []Step{StepDNS, StepTCP, StepHandshake, StepHostKey, StepAuth, StepChannel}
	if len(oks) != len(want) {
		t.Fatalf("steps ok = %v, want %v", oks, want)
	}
	for i := range want {
		if oks[i] != want[i] {
			t.Fatalf("steps ok = %v, want %v", oks, want)
		}
	}
}

// SSH-E14: each failure names its step.
func TestSSHE14NamesTheFailingStep(t *testing.T) {
	t.Parallel()
	t.Run("DNS", func(t *testing.T) {
		t.Parallel()
		e := newEnv(t)
		e.opts.Net = hookNet{lookupErr: errNoSuchHost}
		e.svc = e.build()
		cfg := e.cfg
		cfg.Host = "bastion.example.internal"
		e.cfg = e.save(&cfg)
		wantFailure(t, e.testResult(), StepDNS, errcode.SSHConnectFailed)
	})
	t.Run("TCP", func(t *testing.T) {
		t.Parallel()
		e := newEnv(t)
		e.srv.Stop()
		wantFailure(t, e.testResult(), StepTCP, errcode.SSHConnectFailed)
	})
	t.Run("handshake", func(t *testing.T) {
		t.Parallel()
		e := newEnv(t)
		e.srv.RefuseAll.Store(true)
		wantFailure(t, e.testResult(), StepHandshake, errcode.SSHConnectFailed)
	})
	t.Run("host key", func(t *testing.T) {
		t.Parallel()
		e := newEnvUntrusted(t, "")
		res := e.testResult()
		wantFailure(t, res, StepHostKey, errcode.SSHHostKeyUnknown)
		if res.Failed.Fingerprint == "" {
			t.Fatal("the host key step has no fingerprint")
		}
	})
	t.Run("auth", func(t *testing.T) {
		t.Parallel()
		e := newEnv(t)
		_, other := writeKey(t, t.TempDir(), "k", "")
		e.srv.Allow(other)
		wantFailure(t, e.testResult(), StepAuth, errcode.SSHAuthFailed)
	})
	t.Run("channel", func(t *testing.T) {
		t.Parallel()
		e := newEnv(t)
		e.srv.RefuseSession.Store(true)
		wantFailure(t, e.testResult(), StepChannel, errcode.SSHConnectFailed)
	})
}

// jumpEnv saves a target configuration behind e's bastion.
func (e *env) jumpEnv() Config {
	targetKey, targetSigner := writeKey(e.t, e.t.TempDir(), "target", "")
	target := sshfake.Start(e.t, sshfake.NewHostSigner(e.t), sshfake.Authorizing(targetSigner))
	cfg := e.save(&Config{
		Name: "target", Host: sshfake.Loopback, Port: target.Port, User: testSSHUser, Auth: AuthKeyFile,
		KeyPath: targetKey, SaveMode: SaveForever, Scope: Scope{Kind: ScopeGlobal}, ProxyJumpID: e.cfg.ID,
	})
	e.trust(cfg.ID, target)
	return cfg
}

// SSH-E14 with a jump: the bastion's own steps carry the jump hop, then JUMP,
// then the target's steps.
func TestSSHE14JumpSteps(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	cfg := e.jumpEnv()
	var events []StepEvent
	res, err := e.svc.Test(t.Context(), cfg.ID, "", collect(&events))
	if err != nil || !res.OK {
		t.Fatalf("Test: %v %+v", err, res.Failed)
	}
	var order []string
	for _, ev := range events {
		if ev.Status == StepOK && ev.Step == StepAuth || ev.Status == StepOK && ev.Step == StepJump {
			order = append(order, string(ev.Hop)+"/"+string(ev.Step))
		}
	}
	want := []string{"jump/AUTH", "target/JUMP", "target/AUTH"}
	if !slices.Equal(order, want) {
		t.Fatalf("auth and jump steps = %v, want %v", order, want)
	}
}

// A bastion that refuses the channel fails the JUMP step, on the target hop.
func TestSSHE14JumpRefused(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	cfg := e.jumpEnv()
	e.srv.RefuseChannel.Store(true)
	res, err := e.svc.Test(t.Context(), cfg.ID, "", nil)
	if err != nil {
		t.Fatal(err)
	}
	wantFailure(t, res, StepJump, errcode.SSHConnectFailed)
	if res.Failed.Hop != HopTarget {
		t.Fatalf("hop = %s", res.Failed.Hop)
	}
}

func TestTestNeedsAVisibleConfig(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	ws := e.save(newWS("only-ws", "ws-1"))
	_, err := e.svc.Test(t.Context(), ws.ID, "ws-2", nil)
	wantCode(t, err, errcode.SSHNotFound)
	e.vault.Lock()
	_, err = e.svc.Test(t.Context(), e.cfg.ID, "", nil)
	wantCode(t, err, errcode.FailedPrecondition)
}
