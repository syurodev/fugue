package session

import (
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/pkg/client"
)

const (
	modeAuto  = "auto"
	modePlan  = "plan"
	vendorCld = "claude"
)

// FUG-134: the sidebar keeps the permission mode the vendor reported, from the
// snapshot, the list and every state change, and the per-session mode list agy
// advertises.
func TestSidebarKeepsThePermissionModeFromSnapshotListAndChanges(t *testing.T) {
	t.Parallel()
	s := NewSidebar()
	snap := []byte(`{"sessions":[{"session_id":"s1","vendor":"agy","state":"ready","permission_mode":"default","available_permission_modes":["default","plan"]},
		{"session_id":"s2","vendor":"claude","state":"ready"}]}`)
	if err := s.ApplySnapshot(snap); err != nil {
		t.Fatal(err)
	}
	got, _ := s.Lookup("s1")
	if got.PermissionMode != "default" || cmp.Diff([]string{"default", "plan"}, got.AvailablePermissionModes) != "" {
		t.Fatalf("s1 after the snapshot = %+v", got)
	}
	if err := s.ApplyEvent(EventSessionStateChanged, []byte(`{"session_id":"s1","state":"ready","permission_mode":"plan"}`)); err != nil {
		t.Fatal(err)
	}
	if got, _ = s.Lookup("s1"); got.PermissionMode != modePlan {
		t.Fatalf("mode after a change that carried one = %q, want plan", got.PermissionMode)
	}
	// A change without a mode (the vendor has not reported one) keeps the last.
	if err := s.ApplyEvent(EventSessionStateChanged, []byte(`{"session_id":"s1","state":"running"}`)); err != nil {
		t.Fatal(err)
	}
	if got, _ = s.Lookup("s1"); got.PermissionMode != modePlan || got.State != "running" {
		t.Fatalf("s1 after a change without a mode = %+v", got)
	}
	s.ApplyList(client.SessionList{Sessions: []client.Session{{ID: "s3", Vendor: vendorCld, PermissionMode: modeAuto, AvailablePermissionModes: []string{modeAuto}}}})
	if got, _ = s.Lookup("s3"); got.PermissionMode != modeAuto || len(got.AvailablePermissionModes) != 1 {
		t.Fatalf("s3 after the list = %+v", got)
	}
}

func TestSidebarUpsertTakesTheModeOnlyForANewSession(t *testing.T) {
	t.Parallel()
	s := NewSidebar()
	s.Upsert(&Session{ID: "n1", Vendor: vendorCld, PermissionMode: modePlan})
	if got, _ := s.Lookup("n1"); got.PermissionMode != modePlan {
		t.Fatalf("new session mode = %q", got.PermissionMode)
	}
	if err := s.ApplyEvent(EventSessionStateChanged, []byte(`{"session_id":"n1","state":"ready","permission_mode":"auto"}`)); err != nil {
		t.Fatal(err)
	}
	// A start result older than the topic event must not roll the mode back.
	s.Upsert(&Session{ID: "n1", Vendor: vendorCld, PermissionMode: modePlan})
	if got, _ := s.Lookup("n1"); got.PermissionMode != modeAuto {
		t.Fatalf("mode after a stale upsert = %q, want auto", got.PermissionMode)
	}
}

func TestPosterSetsTheModeAsItsOwnCommandAndReturnsTheAnswer(t *testing.T) {
	t.Parallel()
	c, fake := posterHost(t)
	p := NewPoster(func() *client.Client { return c })
	p.Start(t.Context())
	defer p.Stop()
	cmdID := p.SetSessionMode("s1", modePlan)
	res := <-p.Results()
	assertSetModeResult(t, &res, cmdID)
	calls := recorded(fake)
	if len(calls) != 1 || calls[0].method != "set_mode" || calls[0].session != "s1" || calls[0].text != modePlan || calls[0].commandID != cmdID {
		t.Fatalf("calls = %+v", calls)
	}
}

func assertSetModeResult(t *testing.T, res *PostResult, cmdID string) {
	t.Helper()
	if res.Err != nil || res.Kind != PostSetMode || res.Session != "s1" || res.CommandID != cmdID || res.Mode != modePlan {
		t.Fatalf("result = %+v", res)
	}
	if res.StartedSession.PermissionMode != modePlan || res.StartedSession.PendingPermissionMode != "" {
		t.Fatalf("answer session = %+v, want the confirmed mode", res.StartedSession)
	}
}
