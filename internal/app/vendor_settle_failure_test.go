package app

// FUG-593: a write that fails on the way to stopping a session must not leave
// the session half recorded.

import (
	"bytes"
	"context"
	"fmt"
	"log/slog"
	"sync/atomic"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// repairingLog runs repair when the actor reports its failure, which is after
// the failed write and before the writes that record the stopped session.
type repairingLog func()

func (repair repairingLog) Write(line []byte) (int, error) {
	if bytes.Contains(line, []byte("vendor session actor stopped after a persistence failure")) {
		repair()
	}
	return len(line), nil
}

// repairsTopic installs the repairing log before the session starts.
func repairsTopic(t *testing.T) (*unsolicitedFixture, func()) {
	t.Helper()
	var service atomic.Pointer[Transcripts]
	u := newUnsolicitedFixture(t, func(deps *VendorSessionDeps) {
		deps.Logger = slog.New(slog.NewTextHandler(repairingLog(func() {
			if err := service.Load().RegisterSession(testActorSessionID); err != nil {
				t.Error(err)
			}
		}), nil))
	})
	service.Store(u.f.service)
	// The session's topic goes away until the actor has failed: the next write
	// commits and its publish fails, and only that one.
	return u, func() { u.f.service.UnregisterSession(testActorSessionID) }
}

// failingSettleStore fails the first read a settle starts with, once armed.
type failingSettleStore struct {
	vendorSessionStore
	armed atomic.Bool
}

func (s *failingSettleStore) UnsettledItems(ctx context.Context, session string) ([]vendorstore.StoredItem, error) {
	if s.armed.CompareAndSwap(true, false) {
		return nil, errcode.New(errcode.Unavailable, "injected")
	}
	items, err := s.vendorSessionStore.UnsettledItems(ctx, session)
	if err != nil {
		return nil, fmt.Errorf("read unsettled items: %w", err)
	}
	return items, nil
}

func TestSessionIsRecordedStoppedWhenAPublishFailsAfterTheCommit(t *testing.T) {
	t.Parallel()
	u, failPublishOnce := repairsTopic(t)
	startSubagent(t, u)
	failPublishOnce()
	if err := u.manager.Close(t.Context(), testActorSessionID, vendor.CloseUserRequest); err != nil {
		t.Fatal(err)
	}
	assertLostRunsSettled(t, u, vendorstore.StateClosed)
}

// The turn's end commits, its publish fails, and the actor still counts the
// turn as open: ending it again must not stop the failure record.
func TestSessionIsRecordedStoppedWhenATurnEndCannotBePublished(t *testing.T) {
	t.Parallel()
	u, failPublishOnce := repairsTopic(t)
	u.norm.BeginTurn(testFugueTurnID)
	mustSendActorInput(t, u.manager, "first")
	awaitActor(t, func() bool {
		items, err := u.f.store.Transcript(t.Context(), testActorSessionID, 0, 10)
		return err == nil && len(items) == 1
	})
	failPublishOnce()
	u.feed(t, frameResumeResult)
	assertSessionState(t, u, vendorstore.StateClosed)
}

// The process exits with a turn open and the settle fails after that turn was
// ended: the failure path still records the stop and settles.
func TestSessionIsRecordedStoppedWhenTheSettleFailsAfterTheTurnEnded(t *testing.T) {
	t.Parallel()
	store := &failingSettleStore{}
	u := newUnsolicitedFixture(t, func(deps *VendorSessionDeps) {
		store.vendorSessionStore, deps.Store = deps.Store, store
	})
	u.norm.BeginTurn(testFugueTurnID)
	mustSendActorInput(t, u.manager, "start a subagent")
	u.feed(t, frameAgentCall, frameAgentStarted, frameAgentReceipt, frameAgentToolUse)
	awaitActor(t, func() bool {
		_, err := u.f.store.StoredItemMeta(t.Context(), testActorSessionID, nestedCallID)
		return err == nil
	})
	store.armed.Store(true)
	close(u.session.observations)
	assertLostRunsSettled(t, u, vendorstore.StateClosed)
}

func assertSessionState(t *testing.T, u *unsolicitedFixture, want string) {
	t.Helper()
	awaitActor(t, func() bool { return u.manager.actor(testActorSessionID) == nil })
	snap, err := u.f.store.Snapshot(t.Context(), testActorSessionID)
	if err != nil {
		t.Fatal(err)
	}
	if snap.State != want {
		t.Fatalf("session state = %q, want %q", snap.State, want)
	}
}
