package workitems

import (
	"encoding/json"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"
)

const (
	testSnapJiraKey = "PROJ-123"
	testSnapSprint  = "Sprint"
)

// TODO(FUG-75): replace with a real redacted Atlassian MCP capture once spike FUG-75 runs.
const testRedactedJiraIssueJSON = `{
  "key": "PROJ-123",
  "names": {
    "customfield_10042": "Vendor Assignee",
    "customfield_10020": "Sprint"
  },
  "fields": {
    "summary": "Harden webhook signature check",
    "status": {
      "name": "In Review",
      "statusCategory": {
        "key": "indeterminate"
      }
    },
    "assignee": {
      "displayName": "Ada Lovelace"
    },
    "customfield_10042": {
      "displayName": "Grace Hopper"
    },
    "customfield_10020": "Sprint 14"
  }
}`

func TestTHE03TranscriptSnapshotParserAndPrecedence(t *testing.T) {
	t.Parallel()
	fetched := time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC)
	configured := []string{"Vendor Assignee", testSnapSprint, "MissingField"}

	key, snap, ok := ParseTranscriptSnapshot(testRedactedJiraIssueJSON, configured, fetched)
	if !ok || key != testSnapJiraKey {
		t.Fatalf("ParseTranscriptSnapshot(raw) = (%q, %+v, %v)", key, snap, ok)
	}
	want := &Snapshot{
		Source:         SourceTranscript,
		StatusName:     "In Review",
		StatusCategory: StatusInProgress,
		FetchedAt:      fetched,
		Title:          "Harden webhook signature check",
		Assignee:       "Ada Lovelace",
		Fields: map[string]string{
			"Vendor Assignee": "Grace Hopper",
			testSnapSprint:    "Sprint 14",
		},
	}
	if diff := cmp.Diff(want, snap); diff != "" {
		t.Fatalf("snapshot mismatch (-want +got):\n%s", diff)
	}

	mcpWrapped, err := json.Marshal(map[string]any{
		"content": []map[string]string{{"type": "text", "text": testRedactedJiraIssueJSON}},
	})
	if err != nil {
		t.Fatal(err)
	}
	key2, snap2, ok2 := ParseTranscriptSnapshot(string(mcpWrapped), configured, fetched)
	if !ok2 || key2 != testSnapJiraKey || cmp.Diff(want, snap2) != "" {
		t.Fatalf("ParseTranscriptSnapshot(mcp) = (%q, %+v, %v)", key2, snap2, ok2)
	}

	for _, bad := range []string{
		"",
		"not json",
		`{"key":"BAD","fields":{"summary":"x","status":{"name":"Todo","statusCategory":{"key":"new"}}}}`,
		`{"key":"PROJ-1","fields":{"summary":"","status":{"name":"Todo","statusCategory":{"key":"new"}}}}`,
		`{"key":"PROJ-1","fields":{"summary":"x","status":{"name":"Todo","statusCategory":{"key":"unknown"}}}}`,
	} {
		if _, _, badOK := ParseTranscriptSnapshot(bad, configured, fetched); badOK {
			t.Fatalf("ParseTranscriptSnapshot(%q) succeeded, want false", bad)
		}
	}

	assertSnapshotPrecedenceOAuthVsTranscript(t, snap, fetched)
}

func assertSnapshotPrecedenceOAuthVsTranscript(t *testing.T, trSnap *Snapshot, fetched time.Time) {
	t.Helper()
	f := newWorkitemsFixture(t)
	ctx := t.Context()
	item, _, err := f.store.GetOrCreateJiraItem(ctx, testWS1, "acme.atlassian.net", testSnapJiraKey)
	if err != nil {
		t.Fatalf("GetOrCreateJiraItem: %v", err)
	}
	if uErr := f.store.UpsertSnapshot(ctx, item.ItemID, trSnap); uErr != nil {
		t.Fatalf("UpsertSnapshot(transcript): %v", uErr)
	}
	oauthSnap := &Snapshot{
		Source:         SourceOAuth,
		StatusName:     "Done",
		StatusCategory: StatusDone,
		FetchedAt:      fetched.Add(time.Minute),
		Title:          "OAuth title",
	}
	if uErr := f.store.UpsertSnapshot(ctx, item.ItemID, oauthSnap); uErr != nil {
		t.Fatalf("UpsertSnapshot(oauth): %v", uErr)
	}
	olderTranscript := &Snapshot{
		Source:         SourceTranscript,
		StatusName:     "Todo",
		StatusCategory: StatusTodo,
		FetchedAt:      fetched,
		Title:          "Stale transcript",
	}
	if uErr := f.store.UpsertSnapshot(ctx, item.ItemID, olderTranscript); uErr != nil {
		t.Fatalf("UpsertSnapshot(older transcript): %v", uErr)
	}
	got, err := f.store.GetWorkItem(ctx, item.ItemID)
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	if got.Snapshot == nil || got.Snapshot.Source != SourceOAuth || got.Snapshot.StatusCategory != StatusDone {
		t.Fatalf("snapshot after precedence = %+v, want oauth/done", got.Snapshot)
	}
}
