package sshconn

import (
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil"
)

var errBackend = errors.New("secret store backend failed")

func (f *fixture) memorySecret(id string) (string, bool) {
	f.svc.memMu.Lock()
	defer f.svc.memMu.Unlock()
	v, ok := f.svc.memory[id]
	return string(v), ok
}

func TestSSHE01SaveModeForeverWritesSecretStore(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c, err := f.saveSecret(newKey("a"), testPassphrase)
	if err != nil || !c.HasSecret {
		t.Fatalf("Save = %+v, %v", c, err)
	}
	if f.secrets.count() != 1 {
		t.Fatalf("secret store holds %d, want 1", f.secrets.count())
	}
	if _, inRAM := f.memorySecret(c.ID); inRAM {
		t.Fatal("FOREVER secret also sits in RAM")
	}
	// An update without a secret keeps the stored one.
	c.Host = "other.example.internal"
	again, err := f.svc.Save(t.Context(), &SaveInput{Config: c})
	if err != nil || !again.HasSecret || f.secrets.count() != 1 {
		t.Fatalf("update = %+v, %v; stored %d", again, err, f.secrets.count())
	}
	// Survives a restart: the reference is in the sealed record.
	if got, getErr := f.build().Get(t.Context(), c.ID, ""); getErr != nil || !got.HasSecret {
		t.Fatalf("after restart = %+v, %v", got, getErr)
	}
}

func TestSSHE01SaveModeUntilRestartKeepsSecretInRAMOnly(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	cfg := keyConfig("a")
	cfg.SaveMode = SaveUntilRestart
	c, err := f.saveSecret(&cfg, testPassphrase)
	if err != nil || !c.HasSecret {
		t.Fatalf("Save = %+v, %v", c, err)
	}
	if f.secrets.count() != 0 {
		t.Fatal("UNTIL_RESTART secret reached the secret store")
	}
	if v, ok := f.memorySecret(c.ID); !ok || v != testPassphrase {
		t.Fatalf("RAM secret = %q, %v", v, ok)
	}
	// A restart drops it: a new Service has an empty map.
	if got, getErr := f.build().Get(t.Context(), c.ID, ""); getErr != nil || got.HasSecret {
		t.Fatalf("after restart = %+v, %v; has_secret must be false", got, getErr)
	}
}

func TestSSHE12VaultLockClearsUntilRestartSecrets(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	cfg := keyConfig("a")
	cfg.SaveMode = SaveUntilRestart
	c := f.saveWithSecret(&cfg)
	buf := f.svc.memory[c.ID] // the live buffer, to prove it is zeroed
	f.vault.Lock()
	if _, ok := f.memorySecret(c.ID); ok {
		t.Fatal("UNTIL_RESTART secret survived a vault lock")
	}
	if strings.Trim(string(buf), "\x00") != "" {
		t.Fatal("the RAM buffer was dropped but not zeroed")
	}
}

func TestSSHE12CloseClearsUntilRestartSecrets(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	cfg := keyConfig("a")
	cfg.SaveMode = SaveUntilRestart
	c := f.saveWithSecret(&cfg)
	f.svc.Close()
	if _, ok := f.memorySecret(c.ID); ok {
		t.Fatal("UNTIL_RESTART secret survived Close")
	}
}

func TestSSHE01SaveModeNeverDropsSecret(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	cfg := keyConfig("a")
	cfg.SaveMode = SaveNever
	c, err := f.saveSecret(&cfg, testPassphrase)
	if err != nil || c.HasSecret {
		t.Fatalf("Save = %+v, %v; has_secret must be false", c, err)
	}
	if _, ok := f.memorySecret(c.ID); ok || f.secrets.count() != 0 {
		t.Fatal("NEVER secret was kept")
	}
}

func TestSSHSaveModeChangeMovesOrDropsSecret(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.saveWithSecret(newKey("a"))
	c.SaveMode = SaveUntilRestart
	moved, err := f.saveSecret(&c, "new-"+testPassphrase)
	if err != nil || !moved.HasSecret || f.secrets.count() != 0 {
		t.Fatalf("FOREVER to UNTIL_RESTART = %+v, %v; stored %d", moved, err, f.secrets.count())
	}
	moved.SaveMode = SaveForever
	back, err := f.svc.Save(t.Context(), &SaveInput{Config: moved})
	if err != nil || back.HasSecret {
		t.Fatalf("UNTIL_RESTART to FOREVER without a secret = %+v, %v; the RAM secret must not be promoted", back, err)
	}
	if _, ok := f.memorySecret(c.ID); ok {
		t.Fatal("RAM secret stayed after the mode left UNTIL_RESTART")
	}
}

func TestSSHClearSecretAndAgentTakeNoSecret(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.saveWithSecret(newKey("a"))
	cleared, err := f.svc.Save(t.Context(), &SaveInput{Config: c, ClearSecret: true})
	if err != nil || cleared.HasSecret || f.secrets.count() != 0 {
		t.Fatalf("clear = %+v, %v; stored %d", cleared, err, f.secrets.count())
	}
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: c, Secret: redact.NewSecret("x"), ClearSecret: true})
	wantCode(t, err, errcode.SSHInvalidConfig)
	agent := keyConfig("agent")
	agent.Auth = AuthAgent
	_, err = f.saveSecret(&agent, testPassphrase)
	wantCode(t, err, errcode.SSHInvalidConfig)
	_, err = f.saveSecret(newKey("big"), strings.Repeat("s", MaxSecretBytes+1))
	wantCode(t, err, errcode.SSHInvalidConfig)
}

func TestSSHE01SecretIsNeverReturned(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	for _, mode := range []SaveMode{SaveForever, SaveUntilRestart, SaveNever} {
		cfg := keyConfig("m-" + string(mode))
		cfg.SaveMode = mode
		saved, err := f.saveSecret(&cfg, testPassphrase)
		if err != nil {
			t.Fatal(err)
		}
		got, getErr := f.svc.Get(t.Context(), saved.ID, "")
		dup, dupErr := f.svc.Duplicate(t.Context(), saved.ID, "", "")
		listing, listErr := f.svc.List(t.Context(), "")
		if getErr != nil || dupErr != nil || listErr != nil {
			t.Fatalf("reads failed: %v %v %v", getErr, dupErr, listErr)
		}
		for _, v := range []any{saved, got, dup, listing} {
			raw, marshalErr := json.Marshal(v)
			if marshalErr != nil || strings.Contains(string(raw), testPassphrase) || strings.Contains(fmt.Sprintf("%+v", v), testPassphrase) {
				t.Fatalf("%s: a response carries the secret: %s (%v)", mode, raw, marshalErr)
			}
		}
	}
}

func TestSSHE15LogsAndErrorsNeverCarryTheSecret(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	var logs testutil.SyncBuffer
	f.opts.Logger = slog.New(slog.NewTextHandler(&logs, nil))
	f.svc = f.build()

	// A secret store that fails with the secret in its own error text.
	f.secrets.putErr = fmt.Errorf("%w for %s", errBackend, testPassphrase)
	_, err := f.saveSecret(newKey("a"), testPassphrase)
	if err == nil || strings.Contains(err.Error(), testPassphrase) {
		t.Fatalf("Save error = %v; it must fail without the secret text", err)
	}
	f.secrets.putErr = nil
	// A secret store whose delete fails and says so with the secret.
	c := f.saveWithSecret(newKey("b"))
	f.secrets.delErr = fmt.Errorf("%w for %s", errBackend, testPassphrase)
	if _, delErr := f.svc.Delete(t.Context(), c.ID, "", false); delErr != nil {
		t.Fatal(delErr)
	}
	// Refused input carrying the secret next to a hostile host.
	bad := keyConfig("c")
	bad.Host = "-oProxyCommand=" + testPassphrase
	_, err = f.saveSecret(&bad, testPassphrase)
	if err == nil || strings.Contains(err.Error(), testPassphrase) {
		t.Fatalf("validation error = %v", err)
	}
	if logs.Len() == 0 {
		t.Fatal("expected the failed secret delete to be logged by code")
	}
	if strings.Contains(logs.String(), testPassphrase) {
		t.Fatalf("log contains the secret: %s", logs.String())
	}
}
