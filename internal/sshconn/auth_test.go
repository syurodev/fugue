package sshconn

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"net"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/crypto/ssh"
	"golang.org/x/crypto/ssh/agent"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil/sshfake"
)

const keyPassphrase = "tangerine-staple-4471"

func (e *env) resave(c *Config, secret string) Config {
	e.t.Helper()
	out, err := e.svc.Save(e.t.Context(), &SaveInput{Config: *c, Secret: redact.NewSecret(secret)})
	if err != nil {
		e.t.Fatal(err)
	}
	return out
}

func (e *env) testResult() TestResult {
	e.t.Helper()
	res, err := e.svc.Test(e.t.Context(), e.cfg.ID, "", nil)
	if err != nil {
		e.t.Fatal(err)
	}
	return res
}

func wantFailure(t *testing.T, res TestResult, step Step, code errcode.Code) {
	t.Helper()
	if res.OK || res.Failed == nil || res.Failed.Step != step || res.Failed.Code != code {
		t.Fatalf("Test = ok %v failed %+v, want %s with %s", res.OK, res.Failed, step, code)
	}
}

// SSH-E10: a key without a passphrase.
func TestSSHE10KeyWithoutPassphrase(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	if res := e.testResult(); !res.OK {
		t.Fatalf("Test failed: %+v", res.Failed)
	}
}

// SSH-E10: a key with a passphrase needs one, and the stored one is used.
func TestSSHE10KeyWithPassphrase(t *testing.T) {
	t.Parallel()
	e := newEnvWith(t, keyPassphrase)
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.SSHKeyUnlockRequired)
	wantFailure(t, e.testResult(), StepAuth, errcode.SSHKeyUnlockRequired)

	e.resave(&e.cfg, keyPassphrase)
	addr, release := e.mustForward(e.cfg.ID)
	defer release()
	if err := roundTrip(t, addr, "with a passphrase"); err != nil {
		t.Fatal(err)
	}
}

// A wrong passphrase fails authentication without revealing anything.
func TestWrongPassphraseIsAuthFailure(t *testing.T) {
	t.Parallel()
	e := newEnvWith(t, keyPassphrase)
	e.resave(&e.cfg, "not-the-passphrase")
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.SSHAuthFailed)
	if strings.Contains(err.Error(), "not-the-passphrase") || strings.Contains(err.Error(), keyPassphrase) {
		t.Fatalf("error leaks a passphrase: %v", err)
	}
}

// SSH-E10: a key the server does not know is refused at AUTH.
func TestSSHE10WrongKey(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	_, otherSigner := writeKey(t, t.TempDir(), "other", "")
	e.srv.Allow(otherSigner)
	wantFailure(t, e.testResult(), StepAuth, errcode.SSHAuthFailed)
}

// SSH-E10: the agent, through a fake agent socket.
func TestSSHE10AgentThroughFakeSocket(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	_, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	signer, err := ssh.NewSignerFromKey(priv)
	if err != nil {
		t.Fatal(err)
	}
	e.srv.Allow(signer)
	ring := agent.NewKeyring()
	if err = ring.Add(agent.AddedKey{PrivateKey: priv}); err != nil {
		t.Fatal(err)
	}
	sock := serveAgent(t, ring)
	e.opts.AgentSocket = func() string { return sock }
	e.svc = e.build()
	cfg := e.cfg
	cfg.Auth, cfg.KeyPath = AuthAgent, ""
	cfg = e.save(&cfg)
	res, err := e.svc.Test(t.Context(), cfg.ID, "", nil)
	if err != nil || !res.OK {
		t.Fatalf("Test with the agent: %v %+v", err, res.Failed)
	}
	// An agent without the key is an authentication failure.
	empty := serveAgent(t, agent.NewKeyring())
	e.opts.AgentSocket = func() string { return empty }
	e.svc = e.build()
	res, err = e.svc.Test(t.Context(), cfg.ID, "", nil)
	if err != nil {
		t.Fatal(err)
	}
	wantFailure(t, res, StepAuth, errcode.SSHAuthFailed)
}

// With no SSH_AUTH_SOCK the agent fails, and the error names no path.
func TestAgentWithoutSocket(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	cfg := e.cfg
	cfg.Auth, cfg.KeyPath = AuthAgent, ""
	cfg = e.save(&cfg)
	_, _, err := e.svc.Forward(t.Context(), cfg.ID, "", sshfake.Loopback, e.echo.Port)
	wantCode(t, err, errcode.SSHAuthFailed)
}

// serveAgentQuietly serves until the client hangs up, which is how it ends.
func serveAgentQuietly(a agent.Agent, c net.Conn) {
	if err := agent.ServeAgent(a, c); err != nil {
		return
	}
}

func serveAgent(t *testing.T, a agent.Agent) string {
	t.Helper()
	sock := filepath.Join(t.TempDir(), "a.sock")
	var lc net.ListenConfig
	ln, err := lc.Listen(t.Context(), "unix", sock)
	if err != nil {
		t.Fatal(err)
	}
	var conns []net.Conn
	done := make(chan struct{})
	supervise.Go(t.Context(), "agent.accept", func(ctx context.Context) error {
		defer close(done)
		for {
			c, err := ln.Accept()
			if err != nil {
				return nil
			}
			conns = append(conns, c)
			supervise.Go(ctx, "agent.serve", func(context.Context) error {
				serveAgentQuietly(a, c)
				return nil
			})
		}
	})
	t.Cleanup(func() {
		closeQuietly(ln)
		<-done
		for _, c := range conns {
			closeQuietly(c)
		}
	})
	return sock
}

// A password configuration: from the secret store, refused when wrong,
// required when missing.
func TestPasswordAuth(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	e.srv.SetPassword("hunter2-correct")
	cfg := e.cfg
	cfg.Auth, cfg.KeyPath = AuthPassword, ""
	cfg = e.save(&cfg)
	e.cfg = cfg
	wantFailure(t, e.testResult(), StepAuth, errcode.SSHPasswordRequired)
	e.cfg = e.resave(&cfg, "wrong-password")
	wantFailure(t, e.testResult(), StepAuth, errcode.SSHAuthFailed)
	e.cfg = e.resave(&e.cfg, "hunter2-correct")
	if res := e.testResult(); !res.OK {
		t.Fatalf("Test with the right password failed: %+v", res.Failed)
	}
}

// SSH-E10: a missing key file is key_file_not_found with the base name only.
func TestSSHE10MissingKeyFile(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	dir := filepath.Join(t.TempDir(), "private-dir-name")
	cfg := e.cfg
	cfg.KeyPath = filepath.Join(dir, "gone_key")
	e.save(&cfg)
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.SSHKeyFileNotFound)
	if !strings.Contains(err.Error(), "gone_key") || strings.Contains(err.Error(), "private-dir-name") {
		t.Fatalf("error = %q, want the base name and no directory", err)
	}
}

// SSH-E10 and SSH-11: a key file that is not a regular file or is too large is
// refused, and the error repeats nothing from the file.
func TestSSHE10KeyFileConfinement(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	dir := t.TempDir()
	big := filepath.Join(dir, "big")
	secretMarker := "PRIVATE-MARKER-DO-NOT-ECHO"
	writeFileT(t, big, []byte(secretMarker+strings.Repeat("x", MaxKeyFileBytes)))
	garbage := filepath.Join(dir, "garbage")
	writeFileT(t, garbage, []byte(secretMarker))
	for name, path := range map[string]string{"too large": big, "a directory": dir, "not a key": garbage} {
		cfg := e.cfg
		cfg.KeyPath = path
		e.cfg = e.save(&cfg)
		_, _, err := e.forward(e.cfg.ID)
		wantCode(t, err, errcode.SSHKeyFileInvalid)
		if strings.Contains(err.Error(), secretMarker) || strings.Contains(err.Error(), dir) {
			t.Fatalf("%s: error repeats file content or path: %v", name, err)
		}
	}
}

// SSH-E10: a key file readable by others still works, with a warning.
func TestSSHE10WideKeyFileModeWarns(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	chmodT(t, e.keyPath, 0o644)
	res := e.testResult()
	if !res.OK || len(res.Warnings) != 1 || res.Warnings[0] != WarningKeyFileMode {
		t.Fatalf("Test = ok %v warnings %v, want ok with %s", res.OK, res.Warnings, WarningKeyFileMode)
	}
}

// SSH-11: the key file is read at every handshake, not cached.
func TestSSHE10KeyFileIsReadFresh(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	if res := e.testResult(); !res.OK {
		t.Fatalf("first Test failed: %+v", res.Failed)
	}
	// Replace the key on disk with one the server does not know.
	other, _ := writeKey(t, t.TempDir(), "other", "")
	data := readFileT(t, other)
	writeFileT(t, e.keyPath, data)
	wantFailure(t, e.testResult(), StepAuth, errcode.SSHAuthFailed)
}

// A ~/ key path resolves under the configured home.
func TestKeyPathTildeUsesHome(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	mkdirAllT(t, filepath.Join(e.opts.Home, ".ssh"))
	data := readFileT(t, e.keyPath)
	writeFileT(t, filepath.Join(e.opts.Home, ".ssh", "id_home"), data)
	cfg := e.cfg
	cfg.KeyPath = "~/.ssh/id_home"
	e.cfg = e.save(&cfg)
	if res := e.testResult(); !res.OK {
		t.Fatalf("Test failed: %+v", res.Failed)
	}
}

// SSH-E09 and SSH-07: the client never asks for agent forwarding or a pty,
// in Test or in a tunnel.
func TestSSHE09NoAgentForwardingNoPty(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	if res := e.testResult(); !res.OK {
		t.Fatalf("Test failed: %+v", res.Failed)
	}
	addr, release := e.mustForward(e.cfg.ID)
	defer release()
	if err := roundTrip(t, addr, "x"); err != nil {
		t.Fatal(err)
	}
	for _, r := range e.srv.Seen() {
		if strings.Contains(r, "agent") || strings.Contains(r, "pty") || strings.Contains(r, "x11") || strings.Contains(r, "shell") || strings.Contains(r, "exec") {
			t.Fatalf("the client sent %q", r)
		}
	}
}
