package sshconn

import (
	"errors"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"golang.org/x/crypto/ssh"
	"golang.org/x/crypto/ssh/knownhosts"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil/sshfake"
)

func (e *env) knownHostsPath() string { return filepath.Join(e.opts.Home, ".ssh", "known_hosts") }

func (e *env) writeKnownHosts(lines ...string) {
	e.t.Helper()
	mkdirAllT(e.t, filepath.Dir(e.knownHostsPath()))
	writeFileT(e.t, e.knownHostsPath(), []byte(strings.Join(lines, "\n")+"\n"))
}

func (e *env) hostPattern() string { return "[127.0.0.1]:" + strconv.Itoa(e.srv.Port) }

func connectErrOf(t *testing.T, err error) *ConnectError {
	t.Helper()
	var ce *ConnectError
	if !errors.As(err, &ce) {
		t.Fatalf("error %v is not a ConnectError", err)
	}
	return ce
}

// SSH-E06: an unknown host key ends the attempt with its fingerprint; Trust
// lets the retry through and never touches known_hosts.
func TestSSHE06UnknownHostKeyThenTrust(t *testing.T) {
	t.Parallel()
	e := newEnvUntrusted(t, "")
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.SSHHostKeyUnknown)
	ce := connectErrOf(t, err)
	want := ssh.FingerprintSHA256(e.srv.HostKey.PublicKey())
	if ce.Fingerprint != want || !strings.Contains(err.Error(), want) || ce.Step != StepHostKey {
		t.Fatalf("unknown host key error = %+v, want fingerprint %s at HOST_KEY", ce, want)
	}
	e.trust(e.cfg.ID, e.srv)
	addr, release := e.mustForward(e.cfg.ID)
	defer release()
	if err = roundTrip(t, addr, "trusted"); err != nil {
		t.Fatal(err)
	}
	if _, statErr := os.Stat(e.knownHostsPath()); !errors.Is(statErr, os.ErrNotExist) {
		t.Fatalf("Trust created known_hosts: %v", statErr)
	}
	got, err := e.svc.Get(t.Context(), e.cfg.ID, "")
	if err != nil || len(got.TrustedHostKeys) != 1 || got.TrustedHostKeys[0] != want {
		t.Fatalf("trusted keys = %v (%v), want [%s]", got.TrustedHostKeys, err, want)
	}
}

// SSH-E06: a key on file in known_hosts, plain or hashed, matches.
func TestSSHE06KnownHostsMatchPlainAndHashed(t *testing.T) {
	t.Parallel()
	for name, host := range map[string]func(*env) string{
		"plain":  func(e *env) string { return e.hostPattern() },
		"hashed": func(e *env) string { return knownhosts.HashHostname(e.hostPattern()) },
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			e := newEnvUntrusted(t, "")
			e.writeKnownHosts(knownhosts.Line([]string{host(e)}, e.srv.HostKey.PublicKey()))
			before := readFileT(t, e.knownHostsPath())
			_, release := e.mustForward(e.cfg.ID)
			release()
			after := readFileT(t, e.knownHostsPath())
			if string(before) != string(after) {
				t.Fatal("the connection changed known_hosts")
			}
		})
	}
}

// SSH-E06: a different key than the one on file is host_key_changed, with the
// old and the new fingerprint; only a deliberate Trust gets past it, and
// known_hosts keeps its bytes.
func TestSSHE06ChangedHostKey(t *testing.T) {
	t.Parallel()
	e := newEnvUntrusted(t, "")
	old := sshfake.NewHostSigner(t).PublicKey()
	e.writeKnownHosts(knownhosts.Line([]string{e.hostPattern()}, old))
	before := readFileT(t, e.knownHostsPath())
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.SSHHostKeyChanged)
	ce := connectErrOf(t, err)
	oldFP, newFP := ssh.FingerprintSHA256(old), ssh.FingerprintSHA256(e.srv.HostKey.PublicKey())
	if ce.Fingerprint != newFP || len(ce.Known) != 1 || ce.Known[0] != oldFP {
		t.Fatalf("changed error = %+v, want old %s new %s", ce, oldFP, newFP)
	}
	if !strings.Contains(err.Error(), oldFP) || !strings.Contains(err.Error(), newFP) {
		t.Fatalf("message %q lacks a fingerprint", err)
	}
	e.trust(e.cfg.ID, e.srv)
	_, release := e.mustForward(e.cfg.ID)
	release()
	after := readFileT(t, e.knownHostsPath())
	if string(before) != string(after) {
		t.Fatal("Trust changed known_hosts")
	}
}

// A revoked key is refused even when it was trusted in Fugue.
func TestRevokedHostKeyCannotBeTrusted(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	e.writeKnownHosts("@revoked " + knownhosts.Line([]string{e.hostPattern()}, e.srv.HostKey.PublicKey()))
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.SSHHostKeyRevoked)
}

// A known_hosts that is a FIFO fails the attempt without blocking the host.
func TestKnownHostsMustBeAFile(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	mkdirAllT(t, filepath.Dir(e.knownHostsPath()))
	mkdirAllT(t, e.knownHostsPath())
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.SSHConnectFailed)
	if ce := connectErrOf(t, err); ce.Step != StepHostKey {
		t.Fatalf("step = %s, want HOST_KEY", ce.Step)
	}
}

func TestTrustHostKeyValidation(t *testing.T) {
	t.Parallel()
	e := newEnvUntrusted(t, "")
	for _, fp := range []string{"", "SHA256:short", "MD5:aa:bb", "SHA256:" + strings.Repeat("!", 43), "SHA256:" + strings.Repeat("A", 43) + "\n"} {
		_, err := e.svc.TrustHostKey(t.Context(), e.cfg.ID, "", fp)
		wantCode(t, err, errcode.SSHInvalidConfig)
	}
	_, err := e.svc.TrustHostKey(t.Context(), "nope", "", "SHA256:"+strings.Repeat("A", 43))
	wantCode(t, err, errcode.SSHNotFound)
	// Trusting twice stores once.
	good := "SHA256:" + strings.Repeat("B", 43)
	for range 2 {
		if _, trustErr := e.svc.TrustHostKey(t.Context(), e.cfg.ID, "", good); trustErr != nil {
			t.Fatal(trustErr)
		}
	}
	got, err := e.svc.Get(t.Context(), e.cfg.ID, "")
	if err != nil || len(got.TrustedHostKeys) != 1 {
		t.Fatalf("trusted keys = %v, want one", got.TrustedHostKeys)
	}
	e.vault.Lock()
	_, err = e.svc.TrustHostKey(t.Context(), e.cfg.ID, "", good)
	wantCode(t, err, errcode.FailedPrecondition)
}

func TestTrustHostKeyIsBoundedAndScoped(t *testing.T) {
	t.Parallel()
	e := newEnvUntrusted(t, "")
	ws := e.save(newWS("ws-only", "ws-1"))
	_, err := e.svc.TrustHostKey(t.Context(), ws.ID, "ws-2", "SHA256:"+strings.Repeat("A", 43))
	wantCode(t, err, errcode.SSHNotFound)
	for i := range maxTrustedHostKeys {
		fp := "SHA256:" + strings.Repeat("A", 42) + string(rune('A'+i%26))
		if i >= 26 {
			fp = "SHA256:" + strings.Repeat("B", 41) + string(rune('A'+i/26)) + string(rune('A'+i%26))
		}
		if _, trustErr := e.svc.TrustHostKey(t.Context(), e.cfg.ID, "", fp); trustErr != nil {
			t.Fatalf("trust %d: %v", i, trustErr)
		}
	}
	_, err = e.svc.TrustHostKey(t.Context(), e.cfg.ID, "", "SHA256:"+strings.Repeat("C", 43))
	wantCode(t, err, errcode.SSHInvalidConfig)
}
