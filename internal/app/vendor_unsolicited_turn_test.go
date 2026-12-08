package app

import (
	"errors"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	promptCanary  = "prompt-canary-7731"
	frameBgSystem = `{"type":"system","subtype":"task_notification","uuid":"11111111-1111-4111-8111-111111111111"}`
	frameToolUse  = `{"type":"assistant","uuid":"22222222-2222-4222-8222-222222222222","message":{"id":"msg-bg-1","model":"m","role":"assistant","content":[{"type":"tool_use","id":"toolu-bg-1","name":"Bash","input":{"command":"true"}}]}}`
	frameToolDone = `{"type":"user","uuid":"33333333-3333-4333-8333-333333333333","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu-bg-1","content":"ok"}]}}`
	frameBgText   = `{"type":"assistant","uuid":"44444444-4444-4444-8444-444444444444","message":{"id":"msg-bg-2","model":"m","role":"assistant","content":[{"type":"text","text":"done"}]}}`
	frameBgStream = `{"type":"stream_event","uuid":"55555555-5555-4555-8555-555555555555","event":{"type":"message_stop"}}`
)

// unsolicitedFixture drives a session whose vendor output comes from the real
// stream-json normalizer, so the test feeds wire frames and not hand-built
// observations.
type unsolicitedFixture struct {
	f       *transcriptFixture
	session *actorTestSession
	manager *VendorSessions
	norm    *claude.Normalizer
}

func newUnsolicitedFixture(t *testing.T) *unsolicitedFixture {
	t.Helper()
	f := newTranscriptFixture(t, nil)
	session := newActorTestSession()
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapter: actorTestAdapter{session: session}, Vault: f.vault,
		Clock: f.clock, IDs: ids.NewSequence("actor-item-"),
	})
	mustStartActorSession(t, manager)
	return &unsolicitedFixture{f: f, session: session, manager: manager, norm: claude.NewNormalizer(testActorSessionID)}
}

// feed normalizes each frame and hands the observation to the actor.
func (u *unsolicitedFixture) feed(t *testing.T, frames ...string) {
	t.Helper()
	for _, frame := range frames {
		obs, err := u.norm.Normalize([]byte(frame))
		if err != nil {
			t.Fatal(err)
		}
		u.session.observations <- obs
	}
}

// completeFugueTurn runs one send to its result frame.
func (u *unsolicitedFixture) completeFugueTurn(t *testing.T) {
	t.Helper()
	u.norm.BeginTurn(testFugueTurnID)
	mustSendActorInput(t, u.manager, "first")
	u.feed(t, `{"type":"result","subtype":"success","is_error":false,"uuid":"r-1","usage":{}}`)
	u.awaitIdle(t)
}

// awaitIdle waits until the store shows the session ready with no open turn.
func (u *unsolicitedFixture) awaitIdle(t *testing.T) {
	t.Helper()
	awaitActor(t, func() bool {
		snap, err := u.f.store.Snapshot(t.Context(), testActorSessionID)
		_, turns, _, ovErr := u.f.store.Overview(t.Context(), testActorSessionID)
		return err == nil && ovErr == nil && snap.State == vendorstore.StateReady && len(turns) == 0
	})
}

func (u *unsolicitedFixture) feedBackgroundTurn(t *testing.T) {
	t.Helper()
	u.feed(t, frameBgSystem, frameToolUse, frameToolDone, frameBgText, frameBgStream)
}

// A turn the vendor starts by itself after a finished turn must not stop the
// actor: the tool call and its result are stored under a vendor-origin turn.
func TestUnsolicitedVendorOutputAfterFinishedTurnKeepsActorAlive(t *testing.T) {
	t.Parallel()
	u := newUnsolicitedFixture(t)
	u.completeFugueTurn(t)
	u.feedBackgroundTurn(t)
	u.feed(t, `{"type":"result","subtype":"success","is_error":false,"uuid":"r-2","usage":{}}`)
	awaitActor(t, func() bool {
		item, err := u.f.store.StoredItemMeta(t.Context(), testActorSessionID, "toolu-bg-1")
		return err == nil && item.TurnID != ""
	})
	item, err := u.f.store.StoredItemMeta(t.Context(), testActorSessionID, "toolu-bg-1")
	if err != nil || item.Metadata.Origin != vendorstore.TurnOriginVendor {
		t.Fatalf("tool call = %+v, %v; want a vendor-origin turn item", item, err)
	}
	u.awaitIdle(t)
	if u.manager.actor(testActorSessionID) == nil {
		t.Fatal("actor stopped after unsolicited vendor output")
	}
	u.session.turnID = "fugue-turn-2"
	if err := u.manager.Send(t.Context(), testActorSessionID, vendor.Input{Text: "next"}); err != nil {
		t.Fatalf("send after the vendor turn: %v", err)
	}
	mustCloseActorSessions(t, u.manager)
}

// failedActorFixture runs a session whose result-frame turn end cannot be
// stored, so the actor fails. The store refuses that one append only; the
// writes that record the failure go through.
func newFailedActorFixture(t *testing.T, withHandle bool) (*transcriptFixture, *VendorSessions, *vaultLogBuffer) {
	t.Helper()
	f := newTranscriptFixture(t, nil)
	logger, logs := scanLogger()
	session := newActorTestSession()
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: &failAppendVendorStore{Store: f.store, eventType: vendorstore.VendorTurnEnded}, Transcripts: f.service,
		Adapter: actorTestAdapter{session: session}, Vault: f.vault, Clock: f.clock, IDs: ids.NewSequence("actor-item-"), Logger: logger,
	})
	mustStartActorSession(t, manager)
	if withHandle {
		session.observations <- claude.Observation{Init: &vendor.Init{SessionID: testResumeHandleUUID}}
		awaitActor(t, func() bool {
			snap, err := f.store.Snapshot(t.Context(), testActorSessionID)
			return err == nil && snap.ResumeHandle == testResumeHandleUUID
		})
	}
	mustSendActorInput(t, manager, promptCanary)
	session.observations <- claude.Observation{TurnEnd: &claude.TurnEnd{TurnID: testFugueTurnID, Outcome: claude.OutcomeCompleted}}
	awaitActor(t, func() bool {
		snap, err := f.store.Snapshot(t.Context(), testActorSessionID)
		return err == nil && snap.State != vendorstore.StateRunning && manager.actor(testActorSessionID) == nil
	})
	return f, manager, logs
}

func assertTurnEndedUnknown(t *testing.T, f *transcriptFixture) {
	t.Helper()
	events, err := f.store.EventsSince(t.Context(), testActorSessionID, 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	for i := range events {
		if events[i].Type == vendorstore.VendorTurnEnded && events[i].Metadata.Outcome == vendorstore.OutcomeUnknown {
			return
		}
	}
	t.Fatal("the open turn did not end as unknown after the actor failure")
}

// When the actor fails, a session with a resume handle and a proved stop is
// stored as detached, so the UI shows it stopped and a resume can follow.
func TestActorFailureDetachesAResumableSession(t *testing.T) {
	t.Parallel()
	f, manager, _ := newFailedActorFixture(t, true)
	snap, err := f.store.Snapshot(t.Context(), testActorSessionID)
	if err != nil || snap.State != vendorstore.StateDetached || !manager.Resumable(t.Context(), &snap) {
		t.Fatalf("session = %+v, %v; want detached and resumable", snap, err)
	}
	assertTurnEndedUnknown(t, f)
	if got := manager.Send(t.Context(), testActorSessionID, vendor.Input{Text: "again"}); !errors.Is(got, vendorstore.ErrSessionNotFound) {
		t.Fatalf("manager send = %v, want the internal not-found", got)
	}
	svc := &VendorService{store: f.store}
	got := svc.stoppedSessionError(t.Context(), testActorSessionID, vendorstore.ErrSessionNotFound)
	if errcode.CodeOf(got) != errcode.VendorSessionState || errcode.CodeOf(publicVendorError(got)) == errcode.VendorSessionNotFound {
		t.Fatalf("send to the stopped session = %v, want the typed session-state error", got)
	}
	unknown := svc.stoppedSessionError(t.Context(), "no-such-session", vendorstore.ErrSessionNotFound)
	if !errors.Is(unknown, vendorstore.ErrSessionNotFound) {
		t.Fatalf("send to a session that does not exist = %v, want not found", unknown)
	}
}

// Without a handle to resume, the failed actor's session is closed with the
// actor_failure reason instead of staying ready.
func TestActorFailureClosesASessionWithoutResumeHandle(t *testing.T) {
	t.Parallel()
	f, _, _ := newFailedActorFixture(t, false)
	snap, err := f.store.Snapshot(t.Context(), testActorSessionID)
	if err != nil || snap.State != vendorstore.StateClosed || snap.CloseReason != string(vendor.CloseActorFailure) {
		t.Fatalf("session = %+v, %v; want closed with reason actor_failure", snap, err)
	}
	assertTurnEndedUnknown(t, f)
}

// The failure log names the operation, the event kind and the store code, and
// carries nothing the vendor wrote.
func TestActorFailureLogNamesOperationKindAndCode(t *testing.T) {
	t.Parallel()
	_, _, logs := newFailedActorFixture(t, false)
	var line string
	for _, l := range strings.Split(logs.String(), "\n") {
		if strings.Contains(l, "stopped after a persistence failure") {
			line = l
		}
	}
	for _, want := range []string{"operation=append", "kind=" + vendorstore.VendorTurnEnded, "error_code=internal", "session_id=" + testActorSessionID} {
		if !strings.Contains(line, want) {
			t.Fatalf("failure log %q misses %q", line, want)
		}
	}
	if strings.Contains(logs.String(), promptCanary) {
		t.Fatal("the logs carry the prompt")
	}
}
