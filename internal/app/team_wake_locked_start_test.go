package app

import (
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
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
	var logs syncLogBuffer
	previous := slog.Default()
	slog.SetDefault(slog.New(redact.NewJSONHandler(&logs, slog.LevelDebug)))
	t.Cleanup(func() { slog.SetDefault(previous) })

	f := newWakeFixture(t)
	team := f.newWakeTeam(t, vendorstore.StateReady)
	f.endMember(t, team, team.a, failWorktree)
	f.clk.Advance(digestWait + time.Second)
	claimed, err := f.hp.vendorStore.ClaimMailbox(t.Context(), team.teamID, team.lead)
	if err != nil || len(claimed) != 1 {
		t.Fatalf("ClaimMailbox: %v, %d rows", err, len(claimed))
	}
	f.hp.vault.Lock()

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

	if err := f.hp.vault.Unlock(t.Context(), redact.NewSecret(testMasterPW)); err != nil {
		t.Fatalf("Unlock: %v", err)
	}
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
	var logs syncLogBuffer
	previous := slog.Default()
	slog.SetDefault(slog.New(redact.NewJSONHandler(&logs, slog.LevelDebug)))
	t.Cleanup(func() { slog.SetDefault(previous) })

	w := &teamWake{}
	w.logWake(t.Context(), errcode.New(errcode.VendorVaultLocked, "the vault is locked"))
	if strings.Contains(logs.String(), mailboxFailedMsg) {
		t.Fatalf("a locked vault warned:\n%s", logs.String())
	}
	w.logWake(t.Context(), errcode.New(errcode.Internal, "boom"))
	if !strings.Contains(logs.String(), mailboxFailedMsg) {
		t.Fatalf("an internal failure did not warn:\n%s", logs.String())
	}
}
