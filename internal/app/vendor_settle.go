package app

// What a vendor process leaves running when it goes (FUG-593). Its subagents
// and their tool calls died with it and no later process reports them, so the
// host marks them unknown from what it stored. The write is metadata only: it
// reads and writes no content, so a locked vault does not hold it back.

import (
	"context"
	"fmt"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// appendEvent writes one event to a session at its next sequence and publishes it.
type appendEvent func(context.Context, *vendorstore.Event) error

// settleLostRuns marks unknown every run the session's gone process left not
// ended. The caller must know that no live process serves them.
func (m *VendorSessions) settleLostRuns(ctx context.Context, sessionID string, write appendEvent) error {
	ctx = context.WithoutCancel(ctx)
	items, err := m.deps.Store.UnsettledItems(ctx, sessionID)
	if err != nil {
		return fmt.Errorf("read the runs the process left: %w", err)
	}
	for i := range items {
		stored := &items[i]
		metadata := stored.Metadata
		metadata.Status = vendorstore.ToolUnknown
		if err := write(ctx, &vendorstore.Event{Type: vendorstore.TranscriptItemUpdated, Item: &vendorstore.Item{
			ID: stored.ID, TurnID: stored.TurnID, Kind: stored.Kind, Revision: stored.Revision, Metadata: metadata,
		}}); err != nil {
			return err
		}
	}
	return nil
}

// settle is settleLostRuns on the actor's own sequence.
func (a *vendorSessionActor) settle(ctx context.Context) error {
	if err := a.manager.settleLostRuns(ctx, a.info.ID, a.append); err != nil {
		return actorWriteFailure(opSettle, "", err)
	}
	return nil
}

// asSettled is the stored subagents as a resume's settle will leave them. The
// spec is built before the new actor can write that settle, and the adapter
// must continue from the status and revision it writes.
func asSettled(items []transcript.Item) []transcript.Item {
	for i := range items {
		meta, ok := items[i].Metadata.(transcript.SubagentMetadata)
		if !ok || (meta.Status != vendorstore.ToolPending && meta.Status != vendorstore.ToolRunning) {
			continue
		}
		meta.Status = vendorstore.ToolUnknown
		items[i].Metadata = meta
		items[i].Revision++
	}
	return items
}
