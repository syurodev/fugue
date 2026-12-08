package vendorstore

import (
	"testing"

	"github.com/google/go-cmp/cmp"
)

const (
	linksTeamID   = "links-team"
	linksLeadSess = "sess-lead"
	linksMemSess  = "sess-a"
	linksLeadTask = "links-lead"
)

// TestSessionTeamLinks covers FUG-230: a session that runs a team task reports
// its team, the lead's session and its role name; a session without a task has
// no entry, and the single-session read returns only that one.
func TestSessionTeamLinks(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	ctx := t.Context()
	rec, _, err := s.CreateTeam(ctx, &NewTeamInput{
		TeamID: linksTeamID, WorkspaceID: testWorkspaceID, SessionID: linksLeadSess, ProposedEventID: "p-links",
		ProposedPayload: []byte(`{"title":"links","brief":"Build the widget."}`),
		Tasks: []NewTaskInput{
			{TaskID: linksLeadTask, HierarchyRole: RoleLead, CatalogRole: testRoleResearch, Deliverable: DeliverableReport, CreatedEventID: "c-lead", ProtectedSpec: []byte(`{"goal":"lead"}`)},
			{TaskID: "links-a", ParentTaskID: linksLeadTask, HierarchyRole: RoleMember, CatalogRole: testRoleCoder, Deliverable: DeliverableReport, CreatedEventID: "c-a", ProtectedSpec: []byte(`{"goal":"a"}`)},
			{TaskID: "links-b", ParentTaskID: linksLeadTask, HierarchyRole: RoleMember, CatalogRole: testRoleCoder, Deliverable: DeliverableReport, CreatedEventID: "c-b", ProtectedSpec: []byte(`{"goal":"b"}`)},
		},
	})
	requireNoError(t, err)
	appendSeq(t, s, linksTeamID, rec.LastSeq, []AppendTeamEventInput{
		{EventID: "start", EventType: EventTeamStarted},
		{EventID: "as-lead", TaskID: linksLeadTask, EventType: EventTaskAssigned, SessionID: linksLeadSess},
		{EventID: "as-a", TaskID: "links-a", EventType: EventTaskAssigned, SessionID: linksMemSess},
	})

	got, err := s.SessionTeamLinks(ctx, "")
	requireNoError(t, err)
	want := map[string]TeamLink{
		linksLeadSess: {TeamID: linksTeamID, LeadSessionID: linksLeadSess, RoleName: testRoleResearch},
		linksMemSess:  {TeamID: linksTeamID, LeadSessionID: linksLeadSess, RoleName: testRoleCoder},
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("links (-want +got):\n%s", diff)
	}
	one, err := s.SessionTeamLinks(ctx, linksMemSess)
	requireNoError(t, err)
	if diff := cmp.Diff(map[string]TeamLink{linksMemSess: want[linksMemSess]}, one); diff != "" {
		t.Fatalf("one link (-want +got):\n%s", diff)
	}
	none, err := s.SessionTeamLinks(ctx, "lone")
	requireNoError(t, err)
	if len(none) != 0 {
		t.Fatalf("a lone session has links %v, want none", none)
	}
}
