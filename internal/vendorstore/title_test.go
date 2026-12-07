package vendorstore

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vault"
)

// titleText is a title made from the user's prompt: it must never reach a
// plaintext row, the journal or an error.
const titleText = "Rotate the prod signing key for acme-billing"

func setTitle(t *testing.T, s *Store, seq int64, title string) {
	t.Helper()
	_, err := s.Append(t.Context(), "s", seq, &Event{Type: VendorSessionStateChanged, State: StateReady, Title: title})
	requireNoError(t, err)
}

// databaseBytes checkpoints the write-ahead log and returns the whole database
// file, so a test can look for a string anywhere the store holds it in the clear.
func databaseBytes(t *testing.T, s *Store, path string) []byte {
	t.Helper()
	_, err := s.db.ExecContext(t.Context(), `PRAGMA wal_checkpoint(TRUNCATE)`)
	requireNoError(t, err)
	raw, err := os.ReadFile(filepath.Clean(path))
	requireNoError(t, err)
	return raw
}

// FUG-215 / INV-09: the title is sealed. The session row keeps only the id of
// the payload, no table holds the title in the clear, and the journal says only
// that the session changed.
func TestSessionTitleIsSealedAndNeverStoredInTheClear(t *testing.T) {
	t.Parallel()
	s, _, path := protectedStore(t)
	_, last, err := s.SessionList(t.Context())
	requireNoError(t, err)
	setTitle(t, s, 1, titleText)

	snap, err := s.Snapshot(t.Context(), "s")
	requireNoError(t, err)
	if snap.TitlePayloadID == "" || strings.Contains(snap.TitlePayloadID, "Rotate") {
		t.Fatalf("title payload id = %q, want an opaque id", snap.TitlePayloadID)
	}
	if got := s.SessionTitle(t.Context(), &snap); got != titleText {
		t.Fatalf("SessionTitle = %q", got)
	}
	if bytes.Contains(databaseBytes(t, s, path), []byte("signing key")) {
		t.Fatal("the database file holds the title in the clear")
	}
	changes, err := s.SessionChangesSince(t.Context(), last, 10)
	requireNoError(t, err)
	if len(changes) != 1 || changes[0].Kind != ChangeStateChanged {
		t.Fatalf("changes = %+v, want one state change", changes)
	}
}

// A locked vault returns no title, refuses to write one (the actor then keeps it
// in memory), and after the unlock the stored title comes back.
func TestSessionTitleIsHiddenWhileTheVaultIsLockedAndReturnsAfterUnlock(t *testing.T) {
	t.Parallel()
	s, v, _ := protectedStore(t)
	setTitle(t, s, 1, titleText)
	snap, err := s.Snapshot(t.Context(), "s")
	requireNoError(t, err)

	v.Lock()
	if got := s.SessionTitle(t.Context(), &snap); got != "" {
		t.Fatalf("a locked vault returned the title %q", got)
	}
	_, err = s.Append(t.Context(), "s", 2, &Event{Type: VendorSessionStateChanged, State: StateReady, Title: "new title"})
	if !errors.Is(err, vault.ErrLocked) || strings.Contains(err.Error(), "new title") {
		t.Fatalf("append of a title while locked = %v, want a vault-locked error without the title", err)
	}

	cheapvault.Unlock(t, v)
	if got := s.SessionTitle(t.Context(), &snap); got != titleText {
		t.Fatalf("after unlock SessionTitle = %q", got)
	}
	setTitle(t, s, 2, "Replacing title")
	snap, err = s.Snapshot(t.Context(), "s")
	requireNoError(t, err)
	if got := s.SessionTitle(t.Context(), &snap); got != "Replacing title" {
		t.Fatalf("replaced title = %q", got)
	}
}

// An event without a title, and one with an empty title, keep the stored one,
// and the title survives the store being reopened.
func TestSessionTitleIsKeptAcrossEventsAndARestart(t *testing.T) {
	t.Parallel()
	s, v, path := protectedStore(t)
	setTitle(t, s, 1, titleText)
	_, err := s.Append(t.Context(), "s", 2, &Event{Type: UsageObserved})
	requireNoError(t, err)
	setTitle(t, s, 3, "")
	requireNoError(t, s.Close())

	s2 := reopenStoreLocked(t, s, v, path)
	list, _, err := s2.SessionList(t.Context())
	requireNoError(t, err)
	if len(list) != 1 || s2.SessionTitle(t.Context(), &list[0]) != titleText {
		t.Fatalf("session list after a restart = %+v, want the sealed title", list)
	}
}

func TestSessionTitleRefusesWhatIsNotOnePlainLine(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	for _, bad := range []string{"two\nlines", "bell\x07", strings.Repeat("a", maxTitleRunes+1), "bad\xffutf8"} {
		_, err := s.Append(t.Context(), "s", 1, &Event{Type: VendorSessionStateChanged, State: StateReady, Title: bad})
		if got := errcode.CodeOf(err); got != errcode.InvalidArgument {
			t.Fatalf("title %q: error code = %q, want invalid_argument", bad, got)
		}
	}
	snap, err := s.Snapshot(t.Context(), "s")
	requireNoError(t, err)
	if snap.TitlePayloadID != "" {
		t.Fatalf("a refused title was recorded: %q", snap.TitlePayloadID)
	}
	setTitle(t, s, 1, strings.Repeat("é", maxTitleRunes))
}
