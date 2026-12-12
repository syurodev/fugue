package sshconn

import (
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
)

func (e *env) neverConfig() Config {
	cfg := e.cfg
	cfg.SaveMode = SaveNever
	return e.save(&cfg)
}

func (e *env) provide(secret string) {
	e.t.Helper()
	if err := e.svc.ProvideSecret(e.t.Context(), e.cfg.ID, "", redact.NewSecret(secret)); err != nil {
		e.t.Fatal(err)
	}
}

// SSH-03: NEVER asks every time; ProvideSecret answers the next attempt, and
// the client keeps it only for its own life, so its one reconnect works.
func TestProvideSecretAnswersTheNextAttempt(t *testing.T) {
	t.Parallel()
	e := newEnvWith(t, keyPassphrase)
	e.cfg = e.neverConfig()
	_, _, err := e.forward(e.cfg.ID)
	wantCode(t, err, errcode.SSHKeyUnlockRequired)

	e.provide(keyPassphrase)
	addr, release := e.mustForward(e.cfg.ID)
	defer release()
	// The secret was taken: another attempt asks again.
	wantFailure(t, e.testResult(), StepAuth, errcode.SSHKeyUnlockRequired)

	// The live client reconnects once without asking.
	e.srv.dropAll()
	testutil.Poll(t, "the forward works after the reconnect", func() bool { return roundTrip(t, addr, "again") == nil })
}

func TestProvideSecretExpires(t *testing.T) {
	t.Parallel()
	e := newEnvWith(t, keyPassphrase)
	e.cfg = e.neverConfig()
	e.provide(keyPassphrase)
	e.clk.Advance(providedTTL + time.Second)
	wantFailure(t, e.testResult(), StepAuth, errcode.SSHKeyUnlockRequired)
}

func TestProvideSecretIsDroppedOnLock(t *testing.T) {
	t.Parallel()
	e := newEnvWith(t, keyPassphrase)
	e.cfg = e.neverConfig()
	e.provide(keyPassphrase)
	e.vault.Lock()
	if err := e.vault.Unlock(t.Context(), redact.NewSecret(cheapvault.MasterPassword)); err != nil {
		t.Fatal(err)
	}
	wantFailure(t, e.testResult(), StepAuth, errcode.SSHKeyUnlockRequired)
}

func TestProvideSecretValidation(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	// FOREVER takes no provided secret.
	wantCode(t, e.svc.ProvideSecret(t.Context(), e.cfg.ID, "", redact.NewSecret("x")), errcode.SSHInvalidConfig)
	e.cfg = e.neverConfig()
	wantCode(t, e.svc.ProvideSecret(t.Context(), e.cfg.ID, "", redact.NewSecret("")), errcode.SSHInvalidConfig)
	wantCode(t, e.svc.ProvideSecret(t.Context(), e.cfg.ID, "", redact.NewSecret(strings.Repeat("x", MaxSecretBytes+1))), errcode.SSHInvalidConfig)
	wantCode(t, e.svc.ProvideSecret(t.Context(), "nope", "", redact.NewSecret("x")), errcode.SSHNotFound)
	e.vault.Lock()
	wantCode(t, e.svc.ProvideSecret(t.Context(), e.cfg.ID, "", redact.NewSecret("x")), errcode.FailedPrecondition)
}

// SSH-E12: an UNTIL_RESTART secret works and is gone after a lock.
func TestSSHE12UntilRestartSecretLostOnLock(t *testing.T) {
	t.Parallel()
	e := newEnvWith(t, keyPassphrase)
	cfg := e.cfg
	cfg.SaveMode = SaveUntilRestart
	e.cfg = e.resave(&cfg, keyPassphrase)
	if res := e.testResult(); !res.OK {
		t.Fatalf("Test with the in-memory secret: %+v", res.Failed)
	}
	e.vault.Lock()
	if err := e.vault.Unlock(t.Context(), redact.NewSecret(cheapvault.MasterPassword)); err != nil {
		t.Fatal(err)
	}
	wantFailure(t, e.testResult(), StepAuth, errcode.SSHKeyUnlockRequired)
}

// SSH-E15: no passphrase, key content, key directory or private text from the
// server appears in a log line or an error across successes and failures.
func TestSSHE15NothingSecretInLogsOrErrors(t *testing.T) {
	t.Parallel()
	e := newEnvWith(t, keyPassphrase)
	raw := readFileT(t, e.keyPath)
	var texts []string
	note := func(err error) {
		if err != nil {
			texts = append(texts, err.Error())
		}
	}
	// Failures: no passphrase, wrong passphrase, unknown host key, bad file.
	_, _, err := e.forward(e.cfg.ID)
	note(err)
	e.resave(&e.cfg, "wrong-"+keyPassphrase)
	_, _, err = e.forward(e.cfg.ID)
	note(err)
	e.cfg = e.resave(&e.cfg, keyPassphrase)
	cfg := e.cfg
	cfg.KeyPath = filepath.Join(filepath.Dir(e.keyPath), "missing-key")
	e.save(&cfg)
	_, _, err = e.forward(e.cfg.ID)
	note(err)
	cfg.KeyPath = e.keyPath
	e.save(&cfg)
	// Success, with a failing refresh in between.
	addr, release := e.mustForward(e.cfg.ID)
	if err := roundTrip(t, addr, "ok"); err != nil {
		t.Fatal(err)
	}
	e.srv.dropAll()
	release()
	e.vault.Lock()
	all := e.logs.String() + "\n" + strings.Join(texts, "\n")
	body := strings.Split(strings.TrimSpace(string(raw)), "\n")
	for _, needle := range []string{keyPassphrase, "wrong-" + keyPassphrase, filepath.Dir(e.keyPath), body[1], e.srv.hostKey.PublicKey().Type() + " "} {
		if needle != "" && strings.Contains(all, needle) {
			t.Fatalf("logs or errors contain a forbidden text (%d bytes of it)", len(needle))
		}
	}
}

// The secret store is read with no transaction open: the fake store opens one
// on the same single connection and would hang the test if Forward held one.
func TestForwardReadsSecretOutsideTransactions(t *testing.T) {
	t.Parallel()
	e := newEnvWith(t, keyPassphrase)
	e.cfg = e.resave(&e.cfg, keyPassphrase)
	if e.secrets.db == nil {
		t.Fatal("the fake secret store does not use the database")
	}
	if res := e.testResult(); !res.OK {
		t.Fatalf("Test: %+v", res.Failed)
	}
}

// A secret store failure surfaces its code only.
func TestSecretReadFailureKeepsTheCodeOnly(t *testing.T) {
	t.Parallel()
	e := newEnvWith(t, keyPassphrase)
	e.cfg = e.resave(&e.cfg, keyPassphrase)
	e.secrets.mu.Lock()
	for id := range e.secrets.byName {
		delete(e.secrets.byName, id)
	}
	e.secrets.mu.Unlock()
	_, err := e.svc.Test(t.Context(), e.cfg.ID, "", nil)
	wantCode(t, err, errcode.StoreRecordNotFound)
	if got := err.Error(); got != "secrets.not_found: read ssh secret failed" {
		t.Fatalf("error = %q, want the code and a fixed message", got)
	}
}
