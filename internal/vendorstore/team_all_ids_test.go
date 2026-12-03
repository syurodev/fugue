package vendorstore

import (
	"testing"

	"github.com/google/go-cmp/cmp"
)

// TestAllTeamIDsListsEveryTeamOldestFirst covers the startup listing the host
// uses to register one channel topic per team.
func TestAllTeamIDsListsEveryTeamOldestFirst(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	if none, err := s.AllTeamIDs(t.Context()); err != nil || len(none) != 0 {
		t.Fatalf("no teams = (%v, %v), want empty", none, err)
	}
	seedChannelTeam(t, s, "all-ids-a", nil)
	seedChannelTeam(t, s, "all-ids-b", nil)
	got, err := s.AllTeamIDs(t.Context())
	requireNoError(t, err)
	if diff := cmp.Diff([]string{"all-ids-a", "all-ids-b"}, got); diff != "" {
		t.Fatalf("team ids (-want +got):\n%s", diff)
	}
}
