package app

// Transcript paging reports whether older items remain (transcript §6), so a
// client stops at the oldest page without sending a request that comes back
// empty.

import (
	"fmt"
	"testing"
)

func TestTranscriptPageHasMoreAtTheLimitBoundary(t *testing.T) {
	t.Parallel()
	const total = 7
	f := newTranscriptFixture(t, nil)
	recordPageItems(t, f, total)

	for _, tc := range []struct {
		name     string
		limit    int
		wantLen  int
		wantMore bool
	}{
		{name: "limit below the item count", limit: total - 1, wantLen: total - 1, wantMore: true},
		{name: "limit equal to the item count", limit: total, wantLen: total, wantMore: false},
		{name: "limit one above the item count", limit: total + 1, wantLen: total, wantMore: false},
		{name: "limit one", limit: 1, wantLen: 1, wantMore: true},
	} {
		page, hasMore, err := f.service.TranscriptPage(t.Context(), TranscriptPageParams{Session: testSession, Limit: tc.limit})
		if err != nil {
			t.Fatalf("%s: %v", tc.name, err)
		}
		if len(page) != tc.wantLen || hasMore != tc.wantMore {
			t.Fatalf("%s: got %d entries, has_more=%v; want %d, %v", tc.name, len(page), hasMore, tc.wantLen, tc.wantMore)
		}
		// The extra row read to detect more is the oldest of the window and
		// never leaks into the page: the page is the newest items.
		if want := fmt.Sprintf("item-%06d", total); page[0].ID != want {
			t.Fatalf("%s: newest entry = %q, want %q", tc.name, page[0].ID, want)
		}
	}
}

func TestTranscriptPageHasMoreFollowsTheBeforeCursor(t *testing.T) {
	t.Parallel()
	const total = 7
	f := newTranscriptFixture(t, nil)
	recordPageItems(t, f, total)

	// Seven items in pages of three: 7-5 (more), 4-2 (more), then 1 (last).
	wantLens := []int{3, 3, 1}
	before := int64(0)
	for i, wantLen := range wantLens {
		page, hasMore, err := f.service.TranscriptPage(t.Context(), TranscriptPageParams{Session: testSession, Before: before, Limit: 3})
		if err != nil {
			t.Fatal(err)
		}
		last := i == len(wantLens)-1
		if len(page) != wantLen || hasMore == last {
			t.Fatalf("page %d: got %d entries, has_more=%v; want %d, %v", i, len(page), hasMore, wantLen, !last)
		}
		before = pageCursor(t, page)
	}

	// Exactly limit items remain older than the cursor: no more.
	page, hasMore, err := f.service.TranscriptPage(t.Context(), TranscriptPageParams{Session: testSession, Before: pageSequenceOf(t, f, 3), Limit: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(page) != 2 || hasMore {
		t.Fatalf("exact-remaining page: got %d entries, has_more=%v; want 2, false", len(page), hasMore)
	}
}

// pageSequenceOf returns the sequence of item-<n> from the full page.
func pageSequenceOf(t *testing.T, f *transcriptFixture, n int) int64 {
	t.Helper()
	page, _, err := f.service.TranscriptPage(t.Context(), TranscriptPageParams{Session: testSession, Limit: 500})
	if err != nil {
		t.Fatal(err)
	}
	want := fmt.Sprintf("item-%06d", n)
	for i := range page {
		if page[i].ID == want {
			return pageCursor(t, page[i:i+1])
		}
	}
	t.Fatalf("item %q is not on the page", want)
	return 0
}
