package app

import (
	"sync/atomic"
	"testing"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// TestASessionUnlockedAfterTheVaultNotifiesTheWake pins the trigger of held
// mail: the unlock notifies the wake while actors are still waiting, so each
// actor notifies again once it is ready (FUG-585).
func TestASessionUnlockedAfterTheVaultNotifiesTheWake(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	session := newActorTestSession()
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapter: actorTestAdapter{session: session}, Vault: f.vault,
		Clock: f.clock, IDs: ids.NewSequence("actor-item-"),
	})
	var readyWakes atomic.Int64
	manager.SetWakeHook(func(sessionID string) {
		snap, err := f.store.Snapshot(t.Context(), sessionID)
		if err == nil && snap.State == vendorstore.StateReady {
			readyWakes.Add(1)
		}
	})
	mustStartActorSession(t, manager)
	defer mustCloseActorSessions(t, manager)
	awaitActor(t, func() bool { return readyWakes.Load() == 1 })

	f.vault.Lock()
	awaitActor(t, func() bool {
		snap, err := f.store.Snapshot(t.Context(), testActorSessionID)
		return err == nil && snap.State == vendorstore.StateWaiting && snap.WaitingReason == string(vendor.WaitingVaultLocked)
	})
	if err := f.vault.Unlock(t.Context(), redact.NewSecret(testMasterPW)); err != nil {
		t.Fatal(err)
	}
	awaitActor(t, func() bool { return readyWakes.Load() == 2 })
}
