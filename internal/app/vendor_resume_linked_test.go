package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	resumeCallID    = "toolu-sm-1"
	frameResumeDone = `{"type":"system","subtype":"task_notification","task_id":"task-ag-1","tool_use_id":"toolu-sm-1","status":"completed","summary":"done again","usage":{"tool_uses":1,"duration_ms":1000}}`
)

// FUG-592: the lead resumes a subagent after its own turn ended. The call's row
// names the run, the session counts it while no turn runs, and both settle when
// it ends.
func TestResumedSubagentIsNamedAndCountedAfterTheLeadsTurnEnded(t *testing.T) {
	t.Parallel()
	u := newUnsolicitedFixture(t)
	defer mustCloseActorSessions(t, u.manager)
	u.norm.BeginTurn(testFugueTurnID)
	mustSendActorInput(t, u.manager, "start a subagent")
	u.feed(t, frameAgentCall, frameAgentStarted, frameAgentReceipt, frameAgentEnded, frameResumeResult)
	u.awaitSubagent(t, func(m *vendorstore.ItemMetadata) bool { return m.Status == vendorstore.ToolSucceeded })
	awaitActor(t, func() bool { return u.manager.Activity(testActorSessionID).BackgroundAgents == 0 })

	u.feed(t, frameResumeCall, frameResumeStarted, frameResumeResult)
	awaitActor(t, func() bool { return u.manager.Activity(testActorSessionID).BackgroundAgents == 1 })
	awaitActor(t, func() bool {
		call, err := u.f.store.StoredItemMeta(t.Context(), testActorSessionID, resumeCallID)
		return err == nil && call.Metadata.Resumes == subagentItemID
	})
	assertResumedRow(t, u.f.service, "scan the repo", "In background")

	u.feed(t, frameResumeDone)
	awaitActor(t, func() bool { return u.manager.Activity(testActorSessionID).BackgroundAgents == 0 })
	u.awaitSubagent(t, func(m *vendorstore.ItemMetadata) bool { return m.Status == vendorstore.ToolSucceeded })
	// A page that holds only the newest turn still finds the run, far above it.
	assertResumedRow(t, u.f.service, "scan the repo", "Finished")
}

// assertResumedRow reads the newest window and checks the SendMessage row.
func assertResumedRow(t *testing.T, service *Transcripts, title, state string) {
	t.Helper()
	rows, err := service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testActorSessionID, Limit: 1})
	if err != nil {
		t.Fatal(err)
	}
	for i := range rows.Items {
		if rows.Items[i].ID != resumeCallID {
			continue
		}
		spec := rows.Items[i].Spec
		if spec.ResumedRunID != subagentItemID || spec.Object != title || len(spec.StatusLine) < len(state) || spec.StatusLine[:len(state)] != state {
			t.Fatalf("SendMessage row = %+v, want run %s %q %q", spec, subagentItemID, title, state)
		}
		return
	}
	t.Fatalf("no SendMessage row in %+v", rows.Items)
}

// FUG-592: after a host restart the vault is locked. Nothing can resume then,
// so no stored subagent content is read and no vendor process starts; once it
// is unlocked the resume carries the subagent and a SendMessage reopens it.
func TestResumeAfterARestartWithALockedVaultReadsNothingUntilUnlocked(t *testing.T) {
	t.Parallel()
	session := newActorTestSession()
	f := newResumeFixture(t, withTestAdapter(session))
	seedDetachedSubagent(t, f)

	f.vault.Lock()
	if err := f.resume(t.Context()); errcode.CodeOf(err) != errcode.VendorVaultLocked {
		t.Fatalf("Resume while locked = %v, want %s", err, errcode.VendorVaultLocked)
	}
	select {
	case <-f.started:
		t.Fatal("a vendor process started while the vault was locked")
	default:
	}

	cheapvault.Unlock(t, f.vault)
	if err := f.resume(t.Context()); err != nil {
		t.Fatalf("Resume: %v", err)
	}
	defer mustCloseActorSessions(t, f.manager)
	spec := <-f.started
	norm := claude.NewNormalizer(resumeClosedID)
	norm.SeedSubagents(spec.Subagents)
	norm.BeginTurn(resumeSecondTurn)
	session.turnID = resumeSecondTurn
	if err := f.manager.Send(t.Context(), resumeClosedID, vendor.Input{Text: "resume it", Origin: vendor.OriginUser}); err != nil {
		t.Fatal(err)
	}
	feedActor(t, norm, session, frameResumeCall, frameResumeStarted, frameResumeResult)
	awaitActor(t, func() bool {
		sub, subErr := f.store.StoredItemMeta(t.Context(), resumeClosedID, resumeRunItem)
		call, callErr := f.store.StoredItemMeta(t.Context(), resumeClosedID, resumeCallID)
		return subErr == nil && callErr == nil && sub.Metadata.Status == vendorstore.ToolRunning && call.Metadata.Resumes == resumeRunItem
	})
	awaitActor(t, func() bool { return f.manager.Activity(resumeClosedID).BackgroundAgents == 1 })
}

// seedDetachedSubagent stores a session a restart left detached, with one
// subagent a turn had started.
func seedDetachedSubagent(t *testing.T, f *resumeFixture) {
	t.Helper()
	f.seed(t, vendorstore.StateDetached, "", "", testResumeHandleUUID)
	if err := f.service.RegisterSession(resumeClosedID); err != nil {
		t.Fatal(err)
	}
	if _, err := f.store.Append(t.Context(), resumeClosedID, 1, &vendorstore.Event{
		Type: vendorstore.VendorTurnStarted, TurnID: testTurn, State: vendorstore.StateRunning,
	}); err != nil {
		t.Fatal(err)
	}
	item := subagentTestItem(resumeRunItem, "task-ag-1")
	item.SessionID = resumeClosedID
	if err := f.service.RecordItem(t.Context(), resumeClosedID, 2, &item, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := f.store.Append(t.Context(), resumeClosedID, 3, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: vendorstore.StateDetached,
	}); err != nil {
		t.Fatal(err)
	}
}
