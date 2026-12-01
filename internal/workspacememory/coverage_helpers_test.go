package workspacememory

import (
	"errors"
	"testing"
)

const (
	testCovWorkspace = "ws1"
	testCovSummary   = "sum"
)

var (
	errCovOther  = errors.New("other")
	errCovUnique = errors.New("UNIQUE constraint failed: idx")
)

func TestWorkspaceMemoryErrorAndSQLHelpers(t *testing.T) {
	t.Parallel()
	revErr := newRevisionConflict(&Entry{ID: "e1", Revision: 7})
	if revErr.Error() == "" || revErr.CurrentRevision() != 7 || revErr.CurrentEntry().ID != "e1" || revErr.Unwrap() == nil {
		t.Fatalf("unexpected RevisionConflictError: %+v", revErr)
	}
	if (&rawConflictError{}).Error() == "" {
		t.Fatal("rawConflictError.Error() should be non-empty")
	}
	if errInvalidArg("bad").Error() == "" {
		t.Fatal("errInvalidArg should be non-empty")
	}
	if isUniqueConstraintErr(nil) || isUniqueConstraintErr(errCovOther) || !isUniqueConstraintErr(errCovUnique) {
		t.Fatal("isUniqueConstraintErr mismatch")
	}
}

func TestSearchValidationAndLimitHelpers(t *testing.T) {
	t.Parallel()
	for _, in := range []*SearchInput{
		nil,
		{WorkspaceID: " "},
		{WorkspaceID: testCovWorkspace, Kind: Kind("bad")},
		{WorkspaceID: testCovWorkspace, Author: Author("bad")},
		{WorkspaceID: testCovWorkspace, Validity: Validity("bad")},
	} {
		if err := validateSearchInput(in); err == nil {
			t.Fatalf("validateSearchInput(%+v) = nil, want error", in)
		}
	}
	if err := validateSearchInput(&SearchInput{WorkspaceID: testCovWorkspace, Kind: KindFact, Author: AuthorUser, Validity: ValidityValid}); err != nil {
		t.Fatalf("valid SearchInput failed: %v", err)
	}
	if normalizeSearchLimit(0) != DefaultSearchLimit || normalizeSearchLimit(MaxSearchLimit+5) != MaxSearchLimit || normalizeSearchLimit(3) != 3 {
		t.Fatal("normalizeSearchLimit mismatch")
	}
}

func TestSearchFilterAndSortHelpers(t *testing.T) {
	t.Parallel()
	tr := true
	cand := &rawSearchCandidate{row: entryRow{verified: true, author: AuthorUser, validity: ValidityValid}}
	if !searchCandidateMatchesFilter(cand, &SearchInput{Verified: &tr, Author: AuthorUser, Validity: ValidityValid}) {
		t.Fatal("expected candidate to match")
	}
	for _, miss := range []*SearchInput{
		{Author: AuthorAgent},
		{Validity: ValidityInvalid},
	} {
		if searchCandidateMatchesFilter(cand, miss) {
			t.Fatalf("expected candidate not to match %+v", miss)
		}
	}

	items := []scoredSearchResult{
		{result: SearchResult{ID: "a", Score: 1, Verified: false}, updatedAtMs: 10},
		{result: SearchResult{ID: "b", Score: 2, Verified: false}, updatedAtMs: 5},
		{result: SearchResult{ID: "c", Score: 1, Verified: true}, updatedAtMs: 1},
		{result: SearchResult{ID: "d", Score: 1, Verified: false}, updatedAtMs: 20},
	}
	sortScoredResults(items)
	if items[0].result.ID != "b" || items[1].result.ID != "c" || items[2].result.ID != "d" || items[3].result.ID != "a" {
		t.Fatalf("unexpected sort order: %+v", items)
	}
}

func TestOverviewTrimForTail(t *testing.T) {
	t.Parallel()
	pinned := []Entry{{Label: "p1", Summary: testCovSummary, Body: "body-long-text"}}
	coll := []Entry{{Label: "c1", Summary: testCovSummary}, {Label: "c2", Summary: testCovSummary}}
	pUsed := pinnedEntryBytes(&pinned[0])
	cUsed := indexEntryBytes(&coll[0]) + indexEntryBytes(&coll[1])
	budget := pUsed + len(formatOverviewTail(len(coll)))
	pc, cc, _, _ := trimForTail(pinned, coll, 1, 2, pUsed, cUsed, budget)
	if pc != 1 || cc != 0 {
		t.Fatalf("trimForTail partially trimmed = (%d, %d), want (1, 0)", pc, cc)
	}
	pc, cc, pu, cu := trimForTail(pinned, coll, 1, 2, pUsed, cUsed, 1)
	if pc != 0 || cc != 0 || pu != 0 || cu != 0 {
		t.Fatalf("trimForTail tight budget = (%d,%d,%d,%d), want all 0", pc, cc, pu, cu)
	}
}
