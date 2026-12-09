package app

import (
	"context"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// mailboxFailedMsg is the warning of a failed delivery pass; the default logger is process-wide, so the tests
// look for this message rather than any warning another parallel test may write.
const mailboxFailedMsg = "delivering the team mailbox failed"

// TestLockedStartLogsNoWarnAndRecoversAfterUnlock pins that a locked vault at
// start is quiet (the normal state) and that the crash recovery, which the
// locked pass skipped, runs on the first pass after the unlock (Q-122).
func TestLockedStartLogsNoWarnAndRecoversAfterUnlock(t *testing.T) {
	t.Parallel()
	var logs testutil.SyncBuffer
	logger := slog.New(redact.NewJSONHandler(&logs, slog.LevelDebug))

	f := newWakeFixture(t)
	f.wake.deps.Logger = logger
	team := f.newWakeTeam(t, vendorstore.StateReady)
	f.endMember(t, team, team.a, failWorktree)
	f.clk.Advance(digestWait + time.Second)
	claimed, err := f.hp.vendorStore.ClaimMailbox(t.Context(), team.teamID, team.lead)
	if err != nil || len(claimed) != 1 {
		t.Fatalf("ClaimMailbox: %v, %d rows", err, len(claimed))
	}
	// The wake gets a vault of its own: unlocking the host's vault would fire the
	// host's unlock recovery, which resolves the same batch from another goroutine.
	lockedVault, err := vault.NewService(t.Context(), vault.NewMemoryKeyringStore(cheapvault.Keyring(t)), ids.NewSequence("wake-vault-"))
	if err != nil {
		t.Fatalf("NewService: %v", err)
	}
	f.wake.deps.Vault = lockedVault

	recovered := false
	f.wake.pass(t.Context(), &recovered)
	if recovered {
		t.Fatal("recovery ran while the vault was locked")
	}
	if strings.Contains(logs.String(), mailboxFailedMsg) {
		t.Fatalf("a locked start logged a warning:\n%s", logs.String())
	}
	if got := f.sentTexts(team.leadSession); len(got) != 0 {
		t.Fatalf("sent while locked: %v", got)
	}

	cheapvault.Unlock(t, lockedVault)
	f.wake.pass(t.Context(), &recovered)
	if !recovered {
		t.Fatal("recovery did not run after the unlock")
	}
	sent := f.sentTexts(team.leadSession)
	if len(sent) != 1 || !strings.HasPrefix(sent[0], mailboxBatchPrefix(claimed[0].BatchID)) {
		t.Fatalf("after unlock sent %v, want one resend of batch %s", sent, claimed[0].BatchID)
	}
}

// TestLogWakeKeepsRealFailuresAtWarn pins that only the locked vault is
// demoted: any other delivery failure still warns.
func TestLogWakeKeepsRealFailuresAtWarn(t *testing.T) {
	t.Parallel()
	var logs testutil.SyncBuffer
	logger := slog.New(redact.NewJSONHandler(&logs, slog.LevelDebug))

	w := &teamWake{deps: teamWakeDeps{Logger: logger}}
	w.logWake(t.Context(), errcode.New(errcode.VendorVaultLocked, "the vault is locked"))
	if strings.Contains(logs.String(), mailboxFailedMsg) {
		t.Fatalf("a locked vault warned:\n%s", logs.String())
	}
	w.logWake(t.Context(), errcode.New(errcode.Internal, "boom"))
	if !strings.Contains(logs.String(), mailboxFailedMsg) {
		t.Fatalf("an internal failure did not warn:\n%s", logs.String())
	}
}

// TestFailedRecoveryDoesNotPumpAndIsRetried pins Q-122: recovery comes before
// the pump, so a recovery that fails stops the pass and the next one retries.
// The pump is observed through the lead-recovery hook it runs first.
func TestFailedRecoveryDoesNotPumpAndIsRetried(t *testing.T) {
	t.Parallel()
	f := newWakeFixture(t)
	pumped := 0
	f.wake.deps.RecoverLead = func(context.Context, string) error { pumped++; return nil }
	team := f.newWakeTeam(t, vendorstore.StateReady)
	f.endMember(t, team, team.a, failWorktree)
	f.clk.Advance(digestWait + time.Second)
	if claimed, err := f.hp.vendorStore.ClaimMailbox(t.Context(), team.teamID, team.lead); err != nil || len(claimed) != 1 {
		t.Fatalf("ClaimMailbox: %v, %d rows", err, len(claimed))
	}
	f.wake.NotifySessionReady(team.aSession)

	cancelled, cancel := context.WithCancel(t.Context())
	cancel()
	recovered := false
	f.wake.pass(cancelled, &recovered)
	if recovered || pumped != 0 {
		t.Fatalf("after a failed recovery: recovered=%v pumps=%d, want false and 0", recovered, pumped)
	}

	f.wake.pass(t.Context(), &recovered)
	if !recovered || pumped != 1 {
		t.Fatalf("after the retry: recovered=%v pumps=%d, want true and 1", recovered, pumped)
	}
}
