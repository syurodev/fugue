package app

// The subagent runs a window's SendMessage rows brought back (FUG-592). A resumed run keeps its first place in
// the transcript, often far above the window, so it is read by the id the adapter recorded on the call. Only an
// item of this session is read, and nothing is read for a window that holds no such call.

import (
	"context"
	"errors"
	"fmt"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// resumedRunsCap bounds the runs outside its window one projection reads, the newest calls first.
const resumedRunsCap = 32

// resumedStored reads the stored Subagent items outside items that a SendMessage call of items brought back.
// It reads no content: the caller decides what the vault allows.
func (t *Transcripts) resumedStored(ctx context.Context, session string, items []transcript.RowItem) ([]vendorstore.StoredItem, error) {
	wanted := resumedIDs(items)
	stored := make([]vendorstore.StoredItem, 0, len(wanted))
	for _, id := range wanted {
		item, err := t.deps.Store.StoredItemMeta(ctx, session, id)
		switch {
		case errors.Is(err, vendorstore.ErrItemNotFound):
		case err != nil:
			return nil, fmt.Errorf("read a resumed subagent: %w", err)
		case item.Kind == string(transcript.Subagent):
			stored = append(stored, item)
		}
	}
	return stored, nil
}

func rowsByID(items []transcript.RowItem) map[string]transcript.RowItem {
	byID := make(map[string]transcript.RowItem, len(items))
	for i := range items {
		byID[items[i].ID] = items[i]
	}
	return byID
}

// resumedIDs are the distinct runs the calls of items name that items do not hold, newest call first.
func resumedIDs(items []transcript.RowItem) []string {
	var named []string
	for i := len(items) - 1; i >= 0; i-- {
		if id := items[i].Meta.Resumes; id != "" && items[i].Kind == transcript.ToolCall {
			named = append(named, id)
		}
	}
	if len(named) == 0 {
		return nil
	}
	seen := make(map[string]bool, len(items))
	for i := range items {
		seen[items[i].ID] = true
	}
	var wanted []string
	for _, id := range named {
		if !seen[id] && len(wanted) < resumedRunsCap {
			seen[id] = true
			wanted = append(wanted, id)
		}
	}
	return wanted
}
