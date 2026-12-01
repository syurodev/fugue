package workitems

import (
	"context"
	"testing"
	"time"
)

func TestWorkitemsErrorsAndLatinHelpers(t *testing.T) {
	t.Parallel()
	rev := newRevisionConflict("item", 4)
	if rev.Error() == "" || rev.CurrentRevision() != 4 || rev.Unwrap() == nil {
		t.Fatalf("unexpected RevisionConflictError: %+v", rev)
	}
	if errNotFound("missing").Error() == "" {
		t.Fatal("errNotFound should be non-empty")
	}
	for _, tc := range []struct {
		in   rune
		want rune
	}{
		{'đ', 'D'}, {'á', 'A'}, {'ê', 'E'}, {'ị', 'I'}, {'ơ', 'O'}, {'ư', 'U'}, {'ỹ', 'Y'}, {'z', 'Z'}, {'€', 0},
	} {
		if got := foldLatinUpper(tc.in); got != tc.want {
			t.Fatalf("foldLatinUpper(%q) = %q, want %q", tc.in, got, tc.want)
		}
	}
}

func TestWorkitemsPRHelpers(t *testing.T) {
	t.Parallel()
	if site, key, ok := ParseBrowseURL("https://acme.atlassian.net/browse/FUG-135"); !ok || site != testJiraSite || key != "FUG-135" {
		t.Fatalf("ParseBrowseURL valid = (%q, %q, %v)", site, key, ok)
	}
	for _, bad := range []string{"http://acme.atlassian.net/browse/FUG-1", "https://acme.atlassian.net:8443/browse/FUG-1", "https://acme.atlassian.net/issues/FUG-1", "https://acme.atlassian.net/browse/bad"} {
		if _, _, ok := ParseBrowseURL(bad); ok {
			t.Fatalf("ParseBrowseURL(%q) = ok, want false", bad)
		}
	}
	if len(GHEnvAllowlist()) == 0 || PRTargetRef("owner/repo", 42) != "owner/repo#42" {
		t.Fatal("GHEnvAllowlist or PRTargetRef mismatch")
	}
	if PRReaderHint(PRReaderStateGHMissing) == "" || PRReaderHint(PRReaderStateGHLoggedOut) == "" || PRReaderHint(PRReaderStateOK) != "" || PRReaderHint("other") != "" {
		t.Fatal("PRReaderHint mismatch")
	}
}

func TestWorkitemsSummaryKeyAndSequence(t *testing.T) {
	t.Parallel()
	if (&WorkItemSummary{Kind: KindJira, ExternalKey: "FUG-1"}).Key() != "FUG-1" || (&WorkItemSummary{Kind: KindLocal, BoardKey: "LOC-1"}).Key() != "LOC-1" {
		t.Fatal("WorkItemSummary.Key mismatch")
	}
	if _, err := ChangeSequence(-1); err == nil {
		t.Fatal("expected error for negative ChangeSequence")
	}
	if got, err := ChangeSequence(5); err != nil || got != 5 {
		t.Fatalf("ChangeSequence(5) = (%d, %v)", got, err)
	}
}

func TestWorkitemsCursorDecode(t *testing.T) {
	t.Parallel()
	if cur, err := decodeListCursor(""); err != nil || cur.ItemID != "" {
		t.Fatalf("decode empty cursor = (%+v, %v)", cur, err)
	}
	tok, err := encodeListCursor(1234, "item-1")
	if err != nil {
		t.Fatalf("encodeListCursor: %v", err)
	}
	cur, err := decodeListCursor(tok)
	if err != nil || cur.UpdatedAtMS != 1234 || cur.ItemID != "item-1" {
		t.Fatalf("decodeListCursor = (%+v, %v)", cur, err)
	}
	for _, bad := range []string{"!!!", "e30"} {
		if _, decErr := decodeListCursor(bad); decErr == nil {
			t.Fatalf("decodeListCursor(%q) = nil, want error", bad)
		}
	}
}

func TestWorkitemsListLookupAndSnapshot(t *testing.T) {
	t.Parallel()
	fx := newWorkitemsFixture(t)
	ctx := t.Context()
	first, cErr := fx.store.CreateLocalItem(ctx, &CreateLocalInput{WorkspaceID: testWS1, Title: "First local"})
	if cErr != nil {
		t.Fatalf("CreateLocalItem 1: %v", cErr)
	}
	if matches, fErr := fx.store.FindLocalByKey(ctx, testWS1, first.BoardKey); fErr != nil || len(matches) != 1 {
		t.Fatalf("FindLocalByKey(%q) = (%+v, %v)", first.BoardKey, matches, fErr)
	}
	fx.clk.Advance(time.Second)
	if _, cErr := fx.store.CreateLocalItem(ctx, &CreateLocalInput{WorkspaceID: testWS1, Title: "Second local"}); cErr != nil {
		t.Fatalf("CreateLocalItem 2: %v", cErr)
	}
	if _, _, jErr := fx.store.GetOrCreateJiraItem(ctx, testWS1, testJiraSite, "PROJ-9"); jErr != nil {
		t.Fatalf("GetOrCreateJiraItem: %v", jErr)
	}

	p1, err := fx.store.ListWorkItemsPage(ctx, &ListFilter{WorkspaceID: testWS1, Limit: 1})
	if err != nil || len(p1.Items) != 1 || p1.NextCursor == "" {
		t.Fatalf("page 1 = (%+v, %v)", p1, err)
	}
	if p2, p2Err := fx.store.ListWorkItemsPage(ctx, &ListFilter{WorkspaceID: testWS1, Limit: 1, Cursor: p1.NextCursor}); p2Err != nil || len(p2.Items) != 1 {
		t.Fatalf("page 2 = (%+v, %v)", p2, p2Err)
	}
	assertWorkitemsKeyLookups(t, ctx, fx)
	assertWorkitemsTopicAndPR(t, ctx, fx, p1.Items[0].ItemID)
}

func assertWorkitemsKeyLookups(t *testing.T, ctx context.Context, fx *workitemsFixture) {
	t.Helper()
	if matches, fErr := fx.store.FindLocalByKey(ctx, testWS1, ""); fErr != nil || matches != nil {
		t.Fatalf("FindLocalByKey empty = (%+v, %v)", matches, fErr)
	}
	if matches, fErr := fx.store.FindJiraByKey(ctx, "PROJ-9"); fErr != nil || len(matches) != 1 {
		t.Fatalf("FindJiraByKey = (%+v, %v)", matches, fErr)
	}
	if matches, fErr := fx.store.FindJiraByKey(ctx, ""); fErr != nil || matches != nil {
		t.Fatalf("FindJiraByKey empty = (%+v, %v)", matches, fErr)
	}
}

func assertWorkitemsTopicAndPR(t *testing.T, ctx context.Context, fx *workitemsFixture, itemID string) {
	t.Helper()
	snap, err := fx.store.TopicSnapshot(ctx)
	if err != nil || len(snap.Items) != 3 || snap.Sequence == 0 || snap.VaultLocked {
		t.Fatalf("TopicSnapshot = (%+v, %v)", snap, err)
	}
	if prErr := fx.store.RecordPRUpdated(ctx, itemID); prErr != nil {
		t.Fatalf("RecordPRUpdated: %v", prErr)
	}
	if prErr := fx.store.RecordPRUpdated(ctx, "missing-id"); prErr == nil {
		t.Fatal("expected NotFound for RecordPRUpdated on missing item")
	}
}

func TestWorkitemsBoundedWriterAndValidation(t *testing.T) {
	t.Parallel()
	overflows := 0
	bw := newBoundedWriter(4, func() { overflows++ })
	for _, chunk := range [][]byte{[]byte("ab"), []byte("cdef"), []byte("gh")} {
		if _, err := bw.Write(chunk); err != nil {
			t.Fatalf("Write: %v", err)
		}
	}
	if bw.buf.String() != "abcd" || overflows != 1 {
		t.Fatalf("boundedWriter = (%q, %d), want (abcd, 1)", bw.buf.String(), overflows)
	}
	if wrapGHContextErr(context.DeadlineExceeded) == nil || wrapGHContextErr(context.Canceled) == nil {
		t.Fatal("expected wrapped context errors")
	}
	for _, bad := range []string{"http://github.com/a/b/pull/1", "https://github.com/a/b/issues/1", "https://github.com/a/b/pull/abc"} {
		if _, ok := ParseRepoFromPRURL(bad); ok {
			t.Fatalf("ParseRepoFromPRURL(%q) = ok, want false", bad)
		}
	}
	for _, badPrefix := range []string{"", "1A", "ABCDEFGHIJKLMNOP"} {
		if err := ValidateKeyPrefix(badPrefix); err == nil {
			t.Fatalf("ValidateKeyPrefix(%q) = nil, want error", badPrefix)
		}
	}
}

func TestWorkitemsArchiveAndRestoreFlow(t *testing.T) {
	t.Parallel()
	fx := newWorkitemsFixture(t)
	ctx := t.Context()
	item, err := fx.store.CreateLocalItem(ctx, &CreateLocalInput{WorkspaceID: testWS1, Title: "Archive me"})
	if err != nil {
		t.Fatalf("CreateLocalItem: %v", err)
	}
	if item, err = fx.store.SetLocalStatus(ctx, item.ItemID, item.Revision, StatusInProgress); err != nil {
		t.Fatalf("SetLocalStatus: %v", err)
	}
	if item, err = fx.store.SetRoots(ctx, item.ItemID, item.Revision, []string{testRepoA}); err != nil {
		t.Fatalf("SetRoots: %v", err)
	}
	if _, err = fx.store.UpdateNote(ctx, item.ItemID, 0, "updated note"); err != nil {
		t.Fatalf("UpdateNote: %v", err)
	}
	if item, err = fx.store.ArchiveWorkItem(ctx, item.ItemID, item.Revision); err != nil {
		t.Fatalf("ArchiveWorkItem: %v", err)
	}
	if _, err = fx.store.RestoreWorkItem(ctx, item.ItemID, item.Revision); err != nil {
		t.Fatalf("RestoreWorkItem: %v", err)
	}
	if list, lErr := fx.store.ListWorkItems(ctx, &ListFilter{WorkspaceID: testWS1}); lErr != nil || len(list) != 1 {
		t.Fatalf("ListWorkItems = (%+v, %v)", list, lErr)
	}
}

func TestSnapshotParseHelpers(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		key  string
		want StatusCategory
		ok   bool
	}{
		{"new", StatusTodo, true},
		{"indeterminate", StatusInProgress, true},
		{"done", StatusDone, true},
		{"other", "", false},
	} {
		got, ok := mapJiraStatusCategoryKey(tc.key)
		if got != tc.want || ok != tc.ok {
			t.Fatalf("mapJiraStatusCategoryKey(%q) = (%q, %v)", tc.key, got, ok)
		}
	}
	if parseJiraAssigneeField(nil) != "" || parseJiraAssigneeField(make(chan int)) != "" || parseJiraAssigneeField("bad") != "" {
		t.Fatal("expected empty assignee for invalid inputs")
	}
	if got := parseJiraAssigneeField(map[string]any{"displayName": " Ada "}); got != "Ada" {
		t.Fatalf("parseJiraAssigneeField = %q", got)
	}
}

func TestExtractConfiguredFieldsHelper(t *testing.T) {
	t.Parallel()
	if got := extractConfiguredFields(nil, nil, nil); got != nil {
		t.Fatalf("expected nil, got %+v", got)
	}
	fields := map[string]any{
		"f1": "  hello  ",
		"f2": float64(42),
		"f3": true,
		"f4": map[string]any{"value": "val"},
		"f5": map[string]any{"other": "ignored"},
		"f6": []string{"unsupported"},
		"f7": nil,
	}
	names := map[string]string{"f1": "S", "f2": "N", "f3": "B", "f4": "M", "f5": "E", "f6": "A", "f7": "Nil"}
	got := extractConfiguredFields(fields, names, []string{"Missing", "S", "N", "B", "M", "E", "A", "Nil"})
	if len(got) != 4 || got["S"] != "hello" || got["N"] != "42" || got["B"] != "true" || got["M"] != "val" {
		t.Fatalf("extractConfiguredFields = %+v", got)
	}
}
