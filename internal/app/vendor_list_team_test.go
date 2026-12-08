package app

import (
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	listTeamID     = "list-team"
	listLeadTask   = "list-lead"
	listLeadSess   = "lead"
	listMemberSess = "member"
)

// startListSession starts a session that carries the stored branch and worktree.
func (h *modeHarness) startListSession(t *testing.T, id, branch, worktree string) {
	t.Helper()
	sess := &vendorstore.Session{
		ID: id, Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole,
		WorkspaceID: modeHarnessWorkspace, WorkspaceRoot: tRootMain, Branch: branch, WorktreePath: worktree,
	}
	if err := h.m.Start(t.Context(), sess, &vendor.StartSpec{SessionID: id}); err != nil {
		t.Fatalf("Start(%s): %v", id, err)
	}
}

// linkListTeam records a started team whose lead and one member run in the two sessions.
func linkListTeam(t *testing.T, store *vendorstore.Store) {
	t.Helper()
	task := func(id, parent string, role vendorstore.TeamRole, catalog string) vendorstore.NewTaskInput {
		return vendorstore.NewTaskInput{
			TaskID: id, ParentTaskID: parent, HierarchyRole: role, CatalogRole: catalog,
			Deliverable: vendorstore.DeliverableReport, CreatedEventID: "c-" + id, ProtectedSpec: []byte(`{"goal":"g"}`),
		}
	}
	rec, _, err := store.CreateTeam(t.Context(), &vendorstore.NewTeamInput{
		TeamID: listTeamID, WorkspaceID: modeHarnessWorkspace, SessionID: listLeadSess, ProposedEventID: "p",
		ProposedPayload: []byte(`{"title":"t","brief":"b"}`),
		Tasks: []vendorstore.NewTaskInput{
			task(listLeadTask, "", vendorstore.RoleLead, "research"),
			task("list-m", listLeadTask, vendorstore.RoleMember, "coder"),
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	seq := rec.LastSeq
	events := []vendorstore.AppendTeamEventInput{
		{EventID: "s", EventType: vendorstore.EventTeamStarted},
		{EventID: "a0", TaskID: listLeadTask, EventType: vendorstore.EventTaskAssigned, SessionID: listLeadSess},
		{EventID: "a1", TaskID: "list-m", EventType: vendorstore.EventTaskAssigned, SessionID: listMemberSess},
	}
	for i := range events {
		if seq, err = store.AppendTeamEvent(t.Context(), listTeamID, seq, &events[i]); err != nil {
			t.Fatal(err)
		}
	}
}

// TestListCarriesTheTeamTreeFields covers FUG-230: the session list names a
// team session's team, lead and role and every session's stored branch, and a
// session without them stays a lone one, from the store alone with no git call.
func TestListCarriesTheTeamTreeFields(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.startListSession(t, listLeadSess, tRootMain, "")
	h.startListSession(t, listMemberSess, "fugue/task/m1", "/data/wt/m1")
	h.startListSession(t, "lone", "feature/x", "/work/feature-x")
	h.startListSession(t, "old", "", "")
	linkListTeam(t, h.f.store)

	views, _, err := h.svc.List(t.Context(), testAppPrincipal)
	if err != nil {
		t.Fatal(err)
	}
	type tree struct{ Team, Lead, Role, Branch, Worktree string }
	got := map[string]tree{}
	for i := range views {
		v := &views[i]
		got[v.ID] = tree{v.TeamID, v.LeadSessionID, v.RoleName, v.Branch, v.WorktreePath}
	}
	want := map[string]tree{
		listLeadSess:   {listTeamID, listLeadSess, "research", tRootMain, ""},
		listMemberSess: {listTeamID, listLeadSess, "coder", "fugue/task/m1", "/data/wt/m1"},
		"lone":         {"", "", "", "feature/x", "/work/feature-x"},
		"old":          {},
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Errorf("session tree fields (-want +got):\n%s", diff)
	}
}
