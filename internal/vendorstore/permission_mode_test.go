package vendorstore

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// FUG-134: the session records the permission mode the vendor confirmed.
const codexWorkspaceMode = "on-request/workspace-write"

func TestPermissionModeIsRecordedAndKeptAcrossLaterEvents(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	requireNoError(t, s.CreateSession(t.Context(), &Session{ID: "s", Vendor: journalTestVendor, AccountID: "a", Role: "r", State: StateStarting, PermissionMode: "plan"}))
	snap, err := s.Snapshot(t.Context(), "s")
	requireNoError(t, err)
	if snap.PermissionMode != "plan" {
		t.Fatalf("mode after create = %q, want plan", snap.PermissionMode)
	}

	_, err = s.Append(t.Context(), "s", 1, &Event{Type: VendorSessionStateChanged, State: StateReady, PermissionMode: codexWorkspaceMode})
	requireNoError(t, err)
	_, err = s.Append(t.Context(), "s", 2, &Event{Type: UsageObserved})
	requireNoError(t, err)
	snap, err = s.Snapshot(t.Context(), "s")
	requireNoError(t, err)
	if snap.PermissionMode != codexWorkspaceMode {
		t.Fatalf("mode after an update and an unrelated event = %q", snap.PermissionMode)
	}

	list, _, err := s.SessionList(t.Context())
	requireNoError(t, err)
	if len(list) != 1 || list[0].PermissionMode != codexWorkspaceMode {
		t.Fatalf("session list = %+v, want the mode on the list shape", list)
	}
}

func TestPermissionModeRefusesFreeText(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	requireNoError(t, s.CreateSession(t.Context(), &Session{ID: "s", Vendor: journalTestVendor, AccountID: "a", Role: "r", State: StateStarting}))
	for _, bad := range []string{"plan; DROP TABLE", "a b", "plan\n", strings.Repeat("a", 65), "\x00"} {
		_, err := s.Append(t.Context(), "s", 1, &Event{Type: VendorSessionStateChanged, State: StateReady, PermissionMode: bad})
		if got := errcode.CodeOf(err); got != errcode.InvalidArgument {
			t.Fatalf("mode %q: error code = %q, want invalid_argument", bad, got)
		}
	}
	snap, err := s.Snapshot(t.Context(), "s")
	requireNoError(t, err)
	if snap.PermissionMode != "" {
		t.Fatalf("a refused mode was recorded: %q", snap.PermissionMode)
	}
}
