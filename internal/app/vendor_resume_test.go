package app

import (
	"context"
	"errors"
	"os"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const resumeClosedID = "closed-resume"

// noResumeAdapter is a vendor that declares no resume (vendor-runtime §6).
type noResumeAdapter struct{ actorTestAdapter }

func (noResumeAdapter) Capability() vendor.Capability { return vendor.Capability{} }

type resumeFixture struct {
	*transcriptFixture
	manager *VendorSessions
	started chan *vendor.StartSpec
}

func newResumeFixture(t *testing.T, adapter func(started chan *vendor.StartSpec) vendor.Adapter) *resumeFixture {
	t.Helper()
	f := newTranscriptFixtureWithVault(t, cheapvault.Unlocked(t), nil)
	started := make(chan *vendor.StartSpec, 4)
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapter: adapter(started), Vault: f.vault,
		Clock: f.clock, IDs: ids.NewSequence("resume-item-"),
	})
	return &resumeFixture{transcriptFixture: f, manager: manager, started: started}
}

func withTestAdapter(session *actorTestSession) func(chan *vendor.StartSpec) vendor.Adapter {
	return func(started chan *vendor.StartSpec) vendor.Adapter {
		return actorTestAdapter{session: session, started: started}
	}
}

func (f *resumeFixture) seed(t *testing.T, state, closeReason, proof, handle string) {
	t.Helper()
	err := f.store.CreateSession(t.Context(), &vendorstore.Session{
		ID: resumeClosedID, Vendor: testVendorName, AccountID: testAccountID, Role: testActorRole,
		State: state, CloseReason: closeReason, StopProof: proof, ResumeHandle: handle,
	})
	if err != nil {
		t.Fatal(err)
	}
}

func (f *resumeFixture) resume(ctx context.Context) error {
	return f.manager.Resume(ctx, resumeClosedID, &vendor.StartSpec{SessionID: resumeClosedID})
}

func TestResumeClosedSessionByCloseReason(t *testing.T) {
	t.Parallel()
	for _, reason := range []vendor.CloseReason{vendor.CloseUserRequest, vendor.CloseVendorExit, vendor.CloseHostStop, vendor.CloseActorFailure} {
		t.Run(string(reason), func(t *testing.T) {
			t.Parallel()
			f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
			f.seed(t, vendorstore.StateClosed, string(reason), vendorstore.StopProved, testResumeHandleUUID)
			if err := f.resume(t.Context()); err != nil {
				t.Fatalf("Resume: %v", err)
			}
			if spec := <-f.started; spec.ResumeSessionID != testResumeHandleUUID {
				t.Fatalf("resume id passed to the adapter = %q, want the stored id", spec.ResumeSessionID)
			}
			snap, err := f.store.Snapshot(t.Context(), resumeClosedID)
			if err != nil || snap.State != vendorstore.StateReady || snap.StopProof != "" || snap.CloseReason != "" {
				t.Fatalf("resumed session = %+v, %v; want ready with no stop proof or close reason", snap, err)
			}
			mustCloseActorSessions(t, f.manager)
		})
	}
}

func TestResumeDetachedSession(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	f.seed(t, vendorstore.StateDetached, "", "", testResumeHandleUUID)
	if err := f.resume(t.Context()); err != nil {
		t.Fatalf("Resume: %v", err)
	}
	if spec := <-f.started; spec.ResumeSessionID != testResumeHandleUUID {
		t.Fatalf("resume id passed to the adapter = %q, want the stored id", spec.ResumeSessionID)
	}
	if snap, err := f.store.Snapshot(t.Context(), resumeClosedID); err != nil || snap.State != vendorstore.StateReady {
		t.Fatalf("resumed session = %+v, %v; want ready", snap, err)
	}
	mustCloseActorSessions(t, f.manager)
}

// A process that died mid-turn leaves a closed session and an unknown turn;
// resume starts a process on the stored id and never reruns that turn.
func TestResumeAfterProcessDiedMidTurnKeepsTheTurnUnknown(t *testing.T) {
	t.Parallel()
	first, second := newActorTestSession(), newActorTestSession()
	f := newResumeFixture(t, func(started chan *vendor.StartSpec) vendor.Adapter {
		return &sequenceAdapter{sessions: []*actorTestSession{first, second}, started: started}
	})
	mustStartActorSession(t, f.manager)
	first.observations <- claude.Observation{Init: &claude.Init{SessionID: testResumeHandleUUID}}
	awaitActor(t, func() bool {
		snap, err := f.store.Snapshot(t.Context(), testActorSessionID)
		return err == nil && snap.ResumeHandle == testResumeHandleUUID
	})
	mustSendActorInput(t, f.manager, "running at process exit")
	close(first.observations)
	awaitActor(t, func() bool {
		snap, err := f.store.Snapshot(t.Context(), testActorSessionID)
		return err == nil && snap.State == vendorstore.StateClosed && f.manager.actor(testActorSessionID) == nil
	})
	before := turnOutcomes(t, f.transcriptFixture)
	<-f.started
	if err := f.manager.Resume(t.Context(), testActorSessionID, &vendor.StartSpec{SessionID: testActorSessionID}); err != nil {
		t.Fatalf("Resume: %v", err)
	}
	if spec := <-f.started; spec.ResumeSessionID != testResumeHandleUUID {
		t.Fatalf("resume id passed to the adapter = %q, want the id of the died session", spec.ResumeSessionID)
	}
	if after := turnOutcomes(t, f.transcriptFixture); !equalStrings(before, after) {
		t.Fatalf("turns after resume = %v, want %v: resume must not rerun or settle a turn", after, before)
	}
	if second.sent != 0 {
		t.Fatalf("resumed process received %d prompts, want none", second.sent)
	}
	for _, outcome := range before {
		if outcome != vendorstore.OutcomeUnknown {
			t.Fatalf("turn outcomes = %v, want every turn unknown", before)
		}
	}
	mustCloseActorSessions(t, f.manager)
}

func turnOutcomes(t *testing.T, f *transcriptFixture) []string {
	t.Helper()
	_, turns, _, err := f.store.Overview(t.Context(), testActorSessionID)
	if err != nil {
		t.Fatal(err)
	}
	out := make([]string, 0, len(turns))
	for i := range turns {
		out = append(out, turns[i].Outcome)
	}
	return out
}

func equalStrings(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

// sequenceAdapter hands out one fake process per start, in order.
type sequenceAdapter struct {
	actorTestAdapter
	sessions []*actorTestSession
	started  chan *vendor.StartSpec
}

func (a *sequenceAdapter) Capability() vendor.Capability { return vendor.Capability{Resume: true} }

func (a *sequenceAdapter) Start(_ context.Context, spec *vendor.StartSpec) (vendor.Session, error) {
	copySpec := *spec
	a.started <- &copySpec
	next := a.sessions[0]
	a.sessions = a.sessions[1:]
	return next, nil
}

func TestResumeRefusalsKeepTheSessionAndSpawnNothing(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name    string
		adapter func(chan *vendor.StartSpec) vendor.Adapter
		state   string
		proof   string
		handle  string
		prep    func(*testing.T, *resumeFixture)
		want    string
		code    errcode.Code
	}{
		{name: "no resume id", state: vendorstore.StateClosed, proof: vendorstore.StopProved, handle: "", want: "has not reported a session id"},
		{
			name: "vendor cannot resume", state: vendorstore.StateClosed, proof: vendorstore.StopProved, handle: testResumeHandleUUID,
			adapter: func(started chan *vendor.StartSpec) vendor.Adapter {
				return noResumeAdapter{actorTestAdapter{session: newActorTestSession(), started: started}}
			},
			want: "cannot resume a session",
		},
		{name: "stop proof unknown", state: vendorstore.StateClosed, proof: vendorstore.StopUnknown, handle: testResumeHandleUUID, want: "Restart the Fugue host"},
		{name: "session still active", state: vendorstore.StateReady, handle: testResumeHandleUUID, want: "still active"},
		{
			name: "vault locked", state: vendorstore.StateClosed, proof: vendorstore.StopProved, handle: testResumeHandleUUID,
			prep: func(_ *testing.T, f *resumeFixture) { f.vault.Lock() },
			want: "the vault is locked", code: errcode.VendorVaultLocked,
		},
	}
	for _, test := range tests {
		t.Run(test.name, func(t *testing.T) {
			t.Parallel()
			adapter := test.adapter
			if adapter == nil {
				adapter = withTestAdapter(newActorTestSession())
			}
			requireResumeRefused(t, adapter, test.state, test.proof, test.handle, test.prep, test.want, test.code)
		})
	}
}

func TestResumeRefusedWhenTheHostIsFull(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixtureWithVault(t, cheapvault.Unlocked(t), nil)
	started := make(chan *vendor.StartSpec, 4)
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapter: actorTestAdapter{session: newActorTestSession(), started: started}, Vault: f.vault,
		HostResources: fakeHostResources{ramBytes: 4<<30 + 800<<20, cores: 4},
		Clock:         f.clock, IDs: ids.NewSequence("resume-item-"),
	})
	mustStartActorSession(t, manager)
	<-started
	rf := &resumeFixture{transcriptFixture: f, manager: manager, started: started}
	rf.seed(t, vendorstore.StateClosed, string(vendor.CloseUserRequest), vendorstore.StopProved, testResumeHandleUUID)
	if err := rf.resume(t.Context()); !errors.Is(err, ErrVendorSessionCapacity) {
		t.Fatalf("Resume error = %v, want the capacity error", err)
	}
	if len(started) != 0 {
		t.Fatal("refused resume spawned a process")
	}
	if snap, err := f.store.Snapshot(t.Context(), resumeClosedID); err != nil || snap.State != vendorstore.StateClosed {
		t.Fatalf("refused resume changed the session: %+v, %v", snap, err)
	}
	mustCloseActorSessions(t, manager)
}

func TestResumableAndResumeBlockFollowHandleCapabilityAndStopProof(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	closed := func(vendorName, proof, handle string) vendorstore.Session {
		return vendorstore.Session{Vendor: vendorName, State: vendorstore.StateClosed, StopProof: proof, ResumeHandle: handle}
	}
	for _, test := range []struct {
		name  string
		info  vendorstore.Session
		want  bool
		block string
	}{
		{"closed with handle and proof", closed(testVendorName, vendorstore.StopProved, "h"), true, ""},
		{"detached with handle", vendorstore.Session{Vendor: testVendorName, State: vendorstore.StateDetached, ResumeHandle: "h"}, true, ""},
		{"no handle", closed(testVendorName, vendorstore.StopProved, ""), false, resumeBlockNoHandle},
		{"unsupported vendor", closed("nobody", vendorstore.StopProved, "h"), false, resumeBlockVendorCannot},
		{"unknown proof", closed(testVendorName, vendorstore.StopUnknown, "h"), false, resumeBlockStopUnproved},
		{"no handle wins over the other two", closed("nobody", vendorstore.StopUnknown, ""), false, resumeBlockNoHandle},
		{"vendor wins over the proof", closed("nobody", vendorstore.StopUnknown, "h"), false, resumeBlockVendorCannot},
		{"a running session has no block", vendorstore.Session{Vendor: testVendorName, State: vendorstore.StateReady}, false, ""},
	} {
		if got := f.manager.Resumable(t.Context(), &test.info); got != test.want {
			t.Errorf("%s: Resumable = %v, want %v", test.name, got, test.want)
		}
		if got := f.manager.ResumeBlock(t.Context(), &test.info); got != test.block {
			t.Errorf("%s: ResumeBlock = %q, want %q", test.name, got, test.block)
		}
	}
}

// Vendor text from a failed start never reaches the wire; the refusals of
// vendor-runtime §10.1 keep their fixed messages.
func TestServiceResumeStartFailureHidesVendorText(t *testing.T) {
	t.Parallel()
	f := newClosedServiceFixture(t)
	f.seedClosed(t, "reject-start", string(vendor.CloseUserRequest), vendorstore.StopProved, fakeRejectResumeID)
	_, err := f.svc.Resume(t.Context(), testAppPrincipal, &ResumeVendorSession{CommandID: "r-reject", SessionID: "reject-start"})
	if err == nil {
		t.Fatal("Resume succeeded against a vendor that rejects the handshake")
	}
	if strings.Contains(err.Error(), fakeVendorMarker) {
		t.Fatalf("vendor text reached the caller: %v", err)
	}
	if got := f.listed(t, "reject-start"); got.State != vendorstore.StateClosed {
		t.Errorf("a failed resume left state %q, want closed", got.State)
	}
}

func newClosedServiceFixture(t *testing.T) *vendorServiceFixture {
	t.Helper()
	return newVendorServiceFixture(t)
}

func (f *vendorServiceFixture) seedClosed(t *testing.T, id, closeReason, proof, handle string) {
	t.Helper()
	err := f.hp.vendorStore.CreateSession(t.Context(), &vendorstore.Session{
		ID: id, Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole,
		State: vendorstore.StateClosed, CloseReason: closeReason, StopProof: proof, ResumeHandle: handle,
		WorkspaceID: f.ws, WorkspaceRoot: testRootName,
	})
	if err != nil {
		t.Fatal(err)
	}
}

func (f *vendorServiceFixture) listed(t *testing.T, id string) VendorSessionView {
	t.Helper()
	views, _, err := f.svc.List(t.Context(), testAppPrincipal)
	if err != nil {
		t.Fatal(err)
	}
	for i := range views {
		if views[i].ID == id {
			return views[i]
		}
	}
	t.Fatalf("session %s not listed", id)
	return VendorSessionView{}
}

// The list carries the reason a session closed and whether Resume could work;
// a resumed session starts a new process and drops the old reason.
func TestListShowsCloseReasonAndResumableAndResumeContinuesTheSession(t *testing.T) {
	t.Parallel()
	f := newClosedServiceFixture(t)
	f.seedClosed(t, "closed-ok", string(vendor.CloseVendorExit), vendorstore.StopProved, seedResumeHandle)
	f.seedClosed(t, "closed-no-id", string(vendor.CloseUserRequest), vendorstore.StopProved, "")
	f.seedClosed(t, "closed-unknown", string(vendor.CloseHostStop), vendorstore.StopUnknown, seedResumeHandle)
	for _, want := range []struct {
		id        string
		reason    string
		resumable bool
		block     string
	}{
		{"closed-ok", string(vendor.CloseVendorExit), true, ""},
		{"closed-no-id", "user_request", false, resumeBlockNoHandle},
		{"closed-unknown", "host_stop", false, resumeBlockStopUnproved},
	} {
		got := f.listed(t, want.id)
		if got.CloseReason != want.reason || got.Resumable != want.resumable || got.ResumeBlock != want.block {
			t.Errorf("%s: close_reason=%q resumable=%v resume_block=%q, want %q %v %q", want.id, got.CloseReason, got.Resumable, got.ResumeBlock, want.reason, want.resumable, want.block)
		}
	}
	view, err := f.svc.Resume(t.Context(), testAppPrincipal, &ResumeVendorSession{CommandID: "resume-closed", SessionID: "closed-ok"})
	if err != nil || view.State != vendorstore.StateReady || view.CloseReason != "" {
		t.Fatalf("Resume = %+v, %v; want a ready session without a close reason", view, err)
	}
	resumed, err := f.hp.vendorStore.Snapshot(t.Context(), "closed-ok")
	if err != nil || resumed.ProcessPID <= 0 || resumed.ResumeHandle == "" {
		t.Fatalf("resume did not start a process on the stored conversation: %+v, %v", resumed, err)
	}
}

func TestServiceResumeRefusalsAreTypedWithAnActionableMessage(t *testing.T) {
	t.Parallel()
	f := newClosedServiceFixture(t)
	f.seedClosed(t, "refuse-no-id", string(vendor.CloseUserRequest), vendorstore.StopProved, "")
	f.seedClosed(t, "refuse-unknown", string(vendor.CloseUserRequest), vendorstore.StopUnknown, seedResumeHandle)
	for _, test := range []struct{ id, want string }{
		{"refuse-no-id", "Start a new session"},
		{"refuse-unknown", "Restart the Fugue host"},
	} {
		_, err := f.svc.Resume(t.Context(), testAppPrincipal, &ResumeVendorSession{CommandID: "r-" + test.id, SessionID: test.id})
		requireCode(t, err, errcode.VendorSessionState)
		if !strings.Contains(err.Error(), test.want) {
			t.Errorf("%s: error %q does not say %q", test.id, err, test.want)
		}
		if got := f.listed(t, test.id); got.State != vendorstore.StateClosed {
			t.Errorf("%s: a refused resume left state %q", test.id, got.State)
		}
	}
}

func TestServiceResumeRefusesAMissingWorkingDirectory(t *testing.T) {
	t.Parallel()
	f := newClosedServiceFixture(t)
	f.seedClosed(t, "refuse-cwd", string(vendor.CloseUserRequest), vendorstore.StopProved, seedResumeHandle)
	ws, err := f.svc.workspaces.GetWorkspace(t.Context(), f.ws)
	if err != nil || len(ws.Roots) != 1 {
		t.Fatalf("GetWorkspace = %+v, %v", ws, err)
	}
	if err = os.RemoveAll(ws.Roots[0].Path); err != nil {
		t.Fatal(err)
	}
	_, err = f.svc.Resume(t.Context(), testAppPrincipal, &ResumeVendorSession{CommandID: "r-cwd", SessionID: "refuse-cwd"})
	requireCode(t, err, errcode.VendorSessionState)
	if !strings.Contains(err.Error(), "working directory") {
		t.Errorf("error %q does not name the working directory", err)
	}
	if got := f.listed(t, "refuse-cwd"); got.State != vendorstore.StateClosed {
		t.Errorf("a refused resume left state %q", got.State)
	}
}

func requireResumeRefused(t *testing.T, adapter func(chan *vendor.StartSpec) vendor.Adapter, state, proof, handle string, prep func(*testing.T, *resumeFixture), want string, code errcode.Code) {
	t.Helper()
	if code == "" {
		code = errcode.VendorSessionState
	}
	f := newResumeFixture(t, adapter)
	f.seed(t, state, string(vendor.CloseUserRequest), proof, handle)
	if prep != nil {
		prep(t, f)
	}
	before, err := f.store.Snapshot(t.Context(), resumeClosedID)
	if err != nil {
		t.Fatal(err)
	}
	resumeErr := f.resume(t.Context())
	if errcode.CodeOf(resumeErr) != code || !strings.Contains(resumeErr.Error(), want) {
		t.Fatalf("Resume error = %v, want %s mentioning %q", resumeErr, code, want)
	}
	after, err := f.store.Snapshot(t.Context(), resumeClosedID)
	if err != nil {
		t.Fatal(err)
	}
	if after.State != before.State || after.LastSequence != before.LastSequence || after.CloseReason != before.CloseReason || after.StopProof != before.StopProof {
		t.Fatalf("refused resume changed the session: before %+v, after %+v", before, after)
	}
	if len(f.started) != 0 {
		t.Fatal("refused resume spawned a process")
	}
}

func TestCloseDetachedSessionRecordsUserRequestAndKeepsItResumable(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	f.seed(t, vendorstore.StateDetached, "", "", testResumeHandleUUID)
	if err := f.manager.CloseByUser(t.Context(), resumeClosedID, vendor.CloseUserRequest); err != nil {
		t.Fatalf("Close: %v", err)
	}
	snap, err := f.store.Snapshot(t.Context(), resumeClosedID)
	if err != nil || snap.State != vendorstore.StateClosed || snap.CloseReason != string(vendor.CloseUserRequest) || snap.ResumeHandle != testResumeHandleUUID {
		t.Fatalf("closed session = %+v, %v; want closed by user_request with its handle kept", snap, err)
	}
	if err := f.manager.CloseByUser(t.Context(), resumeClosedID, vendor.CloseUserRequest); err != nil {
		t.Fatalf("a second Close of a closed session: %v", err)
	}
	if err := f.resume(t.Context()); err != nil {
		t.Fatalf("Resume after Close: %v", err)
	}
	if spec := <-f.started; spec.ResumeSessionID != testResumeHandleUUID {
		t.Fatalf("resume id = %q, want the stored id", spec.ResumeSessionID)
	}
	mustCloseActorSessions(t, f.manager)
}

func TestCloseAfterHostRestartDetachesThenClosesTheSession(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	f.seed(t, vendorstore.StateReady, "", "", testResumeHandleUUID)
	if _, err := f.store.Recover(t.Context()); err != nil {
		t.Fatalf("Recover: %v", err)
	}
	if snap, err := f.store.Snapshot(t.Context(), resumeClosedID); err != nil || snap.State != vendorstore.StateDetached {
		t.Fatalf("after the restart = %+v, %v; want detached", snap, err)
	}
	if err := f.manager.CloseByUser(t.Context(), resumeClosedID, vendor.CloseUserRequest); err != nil {
		t.Fatalf("Close: %v", err)
	}
	if snap, err := f.store.Snapshot(t.Context(), resumeClosedID); err != nil || snap.State != vendorstore.StateClosed || snap.CloseReason != string(vendor.CloseUserRequest) {
		t.Fatalf("closed session = %+v, %v", snap, err)
	}
}

func TestCloseOfASessionThatIsNeitherLiveNorStoppedIsNotFound(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	f.seed(t, vendorstore.StateReady, "", "", testResumeHandleUUID)
	if err := f.manager.CloseByUser(t.Context(), resumeClosedID, vendor.CloseUserRequest); !errors.Is(err, vendorstore.ErrSessionNotFound) {
		t.Fatalf("Close = %v, want not found", err)
	}
}

func TestTheTeamCloseLeavesADetachedSessionDetached(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	f.seed(t, vendorstore.StateDetached, "", "", testResumeHandleUUID)
	if err := f.manager.Close(t.Context(), resumeClosedID, vendor.CloseHostStop); !errors.Is(err, vendorstore.ErrSessionNotFound) {
		t.Fatalf("team Close of a detached session = %v, want not found", err)
	}
	if snap, err := f.store.Snapshot(t.Context(), resumeClosedID); err != nil || snap.State != vendorstore.StateDetached {
		t.Fatalf("session = %+v, %v; want still detached (team wake resumes only those)", snap, err)
	}
}

func TestClosingADetachedSessionWhoseProcessCannotBeConfirmedGoneRecordsAnUnknownStop(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	// PID 999999 with a scope unit no host made: the reap cannot confirm the tree gone.
	err := f.store.CreateSession(t.Context(), &vendorstore.Session{
		ID: resumeClosedID, Vendor: testVendorName, AccountID: testAccountID, Role: testActorRole,
		State: vendorstore.StateDetached, ResumeHandle: testResumeHandleUUID,
		ProcessPID: 999999, ProcessStartToken: "1796877318.451407", ProcessScopeUnit: "fugue-vendor-unreapable.scope",
	})
	if err != nil {
		t.Fatal(err)
	}
	if err = f.manager.CloseByUser(t.Context(), resumeClosedID, vendor.CloseUserRequest); err != nil {
		t.Fatalf("CloseByUser: %v", err)
	}
	snap, err := f.store.Snapshot(t.Context(), resumeClosedID)
	if err != nil || snap.State != vendorstore.StateClosed || snap.StopProof != vendorstore.StopUnknown {
		t.Fatalf("closed session = %+v, %v; want closed with an unknown stop", snap, err)
	}
	if err := f.resume(t.Context()); err == nil || !strings.Contains(err.Error(), "Restart the Fugue host") {
		t.Fatalf("Resume = %v, want the stop-unproved refusal", err)
	}
}

func TestACloseThatLostTheRaceToAWriteFailsCleanlyAndChangesNothing(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	f.seed(t, vendorstore.StateDetached, "", "", testResumeHandleUUID)
	before, err := f.store.Snapshot(t.Context(), resumeClosedID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.store.Append(t.Context(), resumeClosedID, before.LastSequence, &vendorstore.Event{Type: vendorstore.VendorSessionStateChanged, State: vendorstore.StateDetached}); err != nil {
		t.Fatal(err)
	}
	stale := &vendorstore.Event{Type: vendorstore.VendorSessionClosed, StopProof: vendorstore.StopProved, CloseReason: string(vendor.CloseUserRequest)}
	if _, err := f.store.Append(t.Context(), resumeClosedID, before.LastSequence, stale); !errors.Is(err, vendorstore.ErrSequenceConflict) {
		t.Fatalf("close at a stale sequence = %v, want a sequence conflict", err)
	}
	if snap, err := f.store.Snapshot(t.Context(), resumeClosedID); err != nil || snap.State != vendorstore.StateDetached {
		t.Fatalf("session = %+v, %v; the losing close must change nothing", snap, err)
	}
}
