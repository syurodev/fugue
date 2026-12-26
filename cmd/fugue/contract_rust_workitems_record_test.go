package main

import (
	"encoding/json"
	"slices"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/testutil"
)

// The volatile values of the work item answers, topic and rows. A time is not
// numbered: one host may stamp two changes in one millisecond where the other
// does not.

const keyItemID = "itemId"

// workItemValue replaces the ids and times a host makes and the sealed bytes,
// each only when it is what it should be.
func (v *volatile) workItemValue(name string, value any, text string) (any, bool) {
	switch name {
	case keyItemID, "item_id", "linkId", "link_id", "stepId", "step_id":
		return v.madeID(text)
	case "createdAt", "created_at", "updatedAt", "updated_at", "archivedAt", "archived_at",
		"firstAt", "first_at", "lastAt", "last_at", "at":
		if number, ok := value.(json.Number); ok {
			return v.within("<millis>", number.String(), time.UnixMilli)
		}
		at, err := time.Parse(time.RFC3339Nano, text)
		// A stored time is a whole millisecond, which may lie just before since.
		return "<during>", err == nil && len(text) > 0 && text[len(text)-1] == 'Z' && v.during(at)
	case "sealed":
		// Random nonces: the bytes are read back through the answers.
		return "<sealed>", len(text) > 0
	case "nextCursor":
		// It holds the time and the id of the last item.
		return "<cursor>", text != ""
	}
	return nil, false
}

func TestRustContractWorkItemValuesAreReplacedOnlyWhenTheyAreWhatTheyShouldBe(t *testing.T) {
	t.Parallel()
	v := volatile{workitems: true, since: testutil.OSClock().Now().Add(-time.Minute)}
	now := testutil.OSClock().Now().UTC().Format(time.RFC3339Nano)
	kept := []string{"", noSuchItem, "1970-01-01T00:00:00Z"}
	for _, name := range []string{keyItemID, "updatedAt", "at"} {
		for _, text := range kept {
			if out, ok := v.workItemValue(name, text, text); ok {
				t.Errorf("%s %q was replaced by %v", name, text, out)
			}
		}
	}
	replaced := []any{}
	for _, name := range []string{"at", "sealed", "nextCursor"} {
		out, ok := v.workItemValue(name, now, now)
		if ok {
			replaced = append(replaced, out)
		}
	}
	if !slices.Equal(replaced, []any{"<during>", "<sealed>", "<cursor>"}) {
		t.Errorf("replaced %v", replaced)
	}
}
