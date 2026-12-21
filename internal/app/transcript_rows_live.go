package app

// The rows of items still streaming: the host holds their latest text in memory, and a client that asks for
// the rows must see them without joining the delta stream first.

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"slices"
	"time"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// liveView is the latest delta the host holds for one item, at the revision it was published for.
type liveView struct {
	view     transcript.View
	revision uint64
	kind     transcript.Kind
	arrival  uint64
	// arrivedAt is when the first view of the item arrived.
	arrivedAt time.Time
}

// rowItems builds the projection input of stored items, oldest first. A live view replaces a durable item's
// text only when it is not older than the durable revision: the durable state supersedes an older delta.
func (t *Transcripts) rowItems(ctx context.Context, session string, stored []vendorstore.StoredItem) ([]transcript.RowItem, error) {
	locked := !t.unlocked()
	items, err := t.rowItemsAt(ctx, session, stored, locked)
	if err != nil {
		return nil, err
	}
	if !locked && !t.unlocked() {
		// The vault locked while the views were read: nothing decrypted goes out, the whole response is
		// rebuilt from metadata.
		return t.rowItemsAt(ctx, session, stored, true)
	}
	return items, nil
}

// rowItemsAt builds the items with the content as the given lock state allows.
func (t *Transcripts) rowItemsAt(ctx context.Context, session string, stored []vendorstore.StoredItem, locked bool) ([]transcript.RowItem, error) {
	live := t.liveViews(session, locked)
	items := make([]transcript.RowItem, 0, len(stored))
	for i := range stored {
		entry, err := t.rowEntry(ctx, session, &stored[i], locked)
		if err != nil {
			return nil, err
		}
		item := rowItemOf(&entry)
		if current, streaming := live[entry.ID]; streaming && current.revision >= entry.Revision {
			item.Streaming = true
			item.View.Text = current.view.Text
			item.View.Truncated, item.View.OmittedBytes = current.view.Truncated, int64(current.view.OmittedBytes)
		}
		items = append(items, item)
	}
	return items, nil
}

// rowEntry is entryWithView with the view served from the (item, revision) cache while the vault is open: only
// an item whose revision changed is read, decrypted, decoded and redacted again.
func (t *Transcripts) rowEntry(ctx context.Context, session string, stored *vendorstore.StoredItem, locked bool) (TranscriptEntry, error) {
	entry, err := entryFromStored(stored, locked)
	if err != nil || locked {
		return entry, err
	}
	key := viewKey{session: session, item: stored.ID, revision: stored.Revision}
	generation := t.redactor.generation.Load()
	view, epoch, hit := t.views.get(key, generation)
	if t.afterViewGet != nil {
		t.afterViewGet()
	}
	if !t.unlocked() {
		// The vault locked after the cache answered: a hit must not outlive the lock.
		return entryFromStored(stored, true)
	}
	if !hit {
		if view, err = t.storedView(ctx, session, stored); err != nil {
			return TranscriptEntry{}, err
		}
		// A lock that came while the view was decoded moved the epoch: the view is served once, not kept.
		t.views.put(key, generation, epoch, &view)
	}
	entry.View = view
	return entry, nil
}

// liveViews is the latest delta view per item the host holds in memory. While the vault is locked no delta
// flows and there is none.
func (t *Transcripts) liveViews(session string, locked bool) map[string]liveView {
	out := map[string]liveView{}
	if locked {
		return out
	}
	t.mu.Lock()
	st := t.sessions[session]
	t.mu.Unlock()
	if st == nil {
		return out
	}
	st.mu.Lock()
	defer st.mu.Unlock()
	for id, view := range st.views {
		if st.revisions[id] < st.completed[id] {
			continue // the item completed: its durable state supersedes this view
		}
		out[id] = liveView{view: view, revision: st.revisions[id], kind: st.kinds[id], arrival: st.arrival[id], arrivedAt: st.arrivedAt[id]}
	}
	return out
}

// liveItems are the items that stream and are not durable yet, as streaming items after the window, in
// the order their first view arrived. They belong to the turn the window ends in: a stream starts after its turn's
// items, and the turn is still open. Their sequence is zero (they have none yet).
func (t *Transcripts) liveItems(ctx context.Context, session string, window []transcript.RowItem) ([]transcript.RowItem, error) {
	live := t.liveViews(session, !t.unlocked())
	if len(live) == 0 {
		return nil, nil
	}
	inWindow := make(map[string]bool, len(window))
	for i := range window {
		inWindow[window[i].ID] = true
	}
	turn := "live"
	if len(window) > 0 {
		turn = window[len(window)-1].TurnID
	}
	ids := make([]string, 0, len(live))
	for id := range live {
		if !inWindow[id] && live[id].kind != "" {
			ids = append(ids, id)
		}
	}
	slices.SortFunc(ids, func(a, b string) int { return cmp.Compare(live[a].arrival, live[b].arrival) })
	var out []transcript.RowItem
	for _, id := range ids {
		_, err := t.deps.Store.StoredItemMeta(ctx, session, id)
		switch {
		case err == nil:
			continue // durable already: the stored row has it
		case !errors.Is(err, vendorstore.ErrItemNotFound):
			return nil, fmt.Errorf("check whether the streaming item is durable: %w", err)
		}
		view := live[id]
		out = append(out, transcript.RowItem{
			ID: id, TurnID: turn, Kind: view.kind, Revision: view.revision, Streaming: true, CreatedAt: view.arrivedAt, UpdatedAt: view.arrivedAt,
			View: transcript.RowView{
				Text: view.view.Text, Files: view.view.Files,
				Truncated: view.view.Truncated, OmittedBytes: int64(view.view.OmittedBytes),
			},
		})
	}
	return out, nil
}
