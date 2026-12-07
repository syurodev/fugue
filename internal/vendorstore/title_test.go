package vendorstore

import (
	"database/sql"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/storage"
)

// openTitleStore opens the store at path, migrated, for a test that reopens it.
func openTitleStore(t *testing.T, path string, clk clock.Clock) (*Store, *sql.DB) {
	t.Helper()
	db, err := storage.Open(t.Context(), path)
	requireNoError(t, err)
	requireNoError(t, storage.Migrate(t.Context(), db, clk))
	s, err := New(t.Context(), db, nil, clk, nil)
	requireNoError(t, err)
	return s, db
}

// FUG-215: the title the vendor gave a session is stored with it, replaced by
// a newer one, kept by an unrelated event and an empty one, journaled as a
// state change, and survives the store being reopened.
func TestSessionTitleRoundTripsReplacesAndSurvivesARestart(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	clk := clock.NewFake(time.Date(2026, 12, 7, 0, 0, 0, 0, time.UTC))
	path := filepath.Join(t.TempDir(), "title.db")
	s, db := openTitleStore(t, path, clk)
	requireNoError(t, s.CreateSession(ctx, &Session{ID: "s", Vendor: journalTestVendor, AccountID: "a", Role: "r", State: StateStarting}))
	_, last, err := s.SessionList(ctx)
	requireNoError(t, err)

	_, err = s.Append(ctx, "s", 1, &Event{Type: VendorSessionStateChanged, State: StateReady, Title: "Bloom filter false positives"})
	requireNoError(t, err)
	changes, err := s.SessionChangesSince(ctx, last, 10)
	requireNoError(t, err)
	if len(changes) != 1 || changes[0].Kind != ChangeStateChanged {
		t.Fatalf("changes after a title = %+v, want one state change that publishes it", changes)
	}

	// An event without a title, and one with an empty title, keep it.
	_, err = s.Append(ctx, "s", 2, &Event{Type: UsageObserved})
	requireNoError(t, err)
	_, err = s.Append(ctx, "s", 3, &Event{Type: VendorSessionStateChanged, State: StateReady, Title: ""})
	requireNoError(t, err)
	snap, err := s.Snapshot(ctx, "s")
	requireNoError(t, err)
	if snap.Title != "Bloom filter false positives" {
		t.Fatalf("title after unrelated events = %q", snap.Title)
	}

	_, err = s.Append(ctx, "s", 4, &Event{Type: VendorSessionStateChanged, State: StateReady, Title: "Sizing a bloom filter"})
	requireNoError(t, err)
	requireNoError(t, s.Close())
	requireNoError(t, db.Close())

	s2, db2 := openTitleStore(t, path, clk)
	t.Cleanup(func() { requireNoError(t, db2.Close()) })
	t.Cleanup(func() { requireNoError(t, s2.Close()) })
	list, _, err := s2.SessionList(ctx)
	requireNoError(t, err)
	if len(list) != 1 || list[0].Title != "Sizing a bloom filter" {
		t.Fatalf("session list after a restart = %+v, want the replacing title", list)
	}
}

func TestSessionTitleRefusesWhatIsNotOnePlainLine(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	requireNoError(t, s.CreateSession(t.Context(), &Session{ID: "s", Vendor: journalTestVendor, AccountID: "a", Role: "r", State: StateStarting}))
	for _, bad := range []string{"two\nlines", "bell\x07", strings.Repeat("a", maxTitleRunes+1), "bad\xffutf8"} {
		_, err := s.Append(t.Context(), "s", 1, &Event{Type: VendorSessionStateChanged, State: StateReady, Title: bad})
		if got := errcode.CodeOf(err); got != errcode.InvalidArgument {
			t.Fatalf("title %q: error code = %q, want invalid_argument", bad, got)
		}
	}
	snap, err := s.Snapshot(t.Context(), "s")
	requireNoError(t, err)
	if snap.Title != "" {
		t.Fatalf("a refused title was recorded: %q", snap.Title)
	}
	_, err = s.Append(t.Context(), "s", 1, &Event{Type: VendorSessionStateChanged, State: StateReady, Title: strings.Repeat("é", maxTitleRunes)})
	requireNoError(t, err)
}
