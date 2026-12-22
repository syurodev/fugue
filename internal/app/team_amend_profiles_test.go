package app

// FUG-577: an approved amendment writes a role's new model and effort into the
// records of the sessions that hold the role; a later switch writes over it.

import (
	"testing"

	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	amendRecordOpen   = "sess-mem"
	amendRecordClosed = "sess-sib"
	amendRecordManual = "picked-by-user"
)

func requireRecord(t *testing.T, f *activeTeamFixture, sessionID, model, effort string) {
	t.Helper()
	info, err := f.hp.vendorStore.Snapshot(t.Context(), sessionID)
	if err != nil {
		t.Fatal(err)
	}
	if info.Model != model || info.Effort != effort {
		t.Fatalf("%s record = (%q, %q), want (%q, %q)", sessionID, info.Model, info.Effort, model, effort)
	}
}

func amendRole(t *testing.T, f *activeTeamFixture) {
	t.Helper()
	f.amendThroughTool(t, map[string]any{
		amendArgTeamID: f.teamID,
		amendArgRoles: []map[string]any{{
			amendArgRoleName: teamTestRole, amendArgModel: teamTestAmendModel, "effort": string(teams.EffortLow),
		}},
	})
}

func TestAmendedRoleProfileAndALaterSwitchWinInOrder(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	ctx := t.Context()
	sessions := f.svc.sessions
	info, err := f.hp.vendorStore.Snapshot(ctx, amendRecordClosed)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = f.hp.vendorStore.Append(ctx, amendRecordClosed, info.LastSequence, &vendorstore.Event{
		Type: vendorstore.VendorSessionClosed, StopProof: vendorstore.StopProved, CloseReason: closeUser,
	}); err != nil {
		t.Fatal(err)
	}
	manual, high := amendRecordManual, string(teams.EffortHigh)

	// The user switched first: the amendment is the later decision.
	if err = sessions.recordProfile(ctx, amendRecordOpen, &manual, &high); err != nil {
		t.Fatal(err)
	}
	amendRole(t, f)
	requireRecord(t, f, amendRecordOpen, teamTestAmendModel, string(teams.EffortLow))
	requireRecord(t, f, amendRecordClosed, teamTestAmendModel, string(teams.EffortLow))

	// A switch after the amendment wins over it.
	if err = sessions.recordProfile(ctx, amendRecordOpen, &manual, &high); err != nil {
		t.Fatal(err)
	}
	requireRecord(t, f, amendRecordOpen, amendRecordManual, high)
	model, effort, err := f.svc.resumeProfile(ctx, &vendorstore.Session{Model: manual, Effort: high})
	if err != nil || model != manual || effort != high {
		t.Fatalf("resume profile = (%q, %q, %v)", model, effort, err)
	}
}
