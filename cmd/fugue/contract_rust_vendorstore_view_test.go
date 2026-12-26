package main

import (
	"testing"

	"github.com/syurodev/fugue/internal/vendorstore"
)

// The view is everything the reads return, in the shape the probe prints it,
// with each payload ID replaced by what it opens to.

const viewPage = 1000

const (
	keyContent, keyRevision                 = "content", "revision"
	keySequence, keyState, keyWaitingReason = "sequence", "state", "waiting_reason"
)

func must[T any](t *testing.T) func(T, error) T {
	t.Helper()
	return func(value T, err error) T {
		t.Helper()
		if err != nil {
			t.Fatalf("read: %v", err)
		}
		return value
	}
}

func openedPayload(t *testing.T, store *vendorstore.Store, session, id string) string {
	t.Helper()
	if id == "" {
		return ""
	}
	return string(must[[]byte](t)(store.OpenPayload(t.Context(), session, id)))
}

func viewItems(t *testing.T, store *vendorstore.Store, session string, items []vendorstore.StoredItem) []any {
	t.Helper()
	out := make([]any, 0, len(items))
	for i := range items {
		item := &items[i]
		out = append(out, map[string]any{
			"id": item.ID, keyTurnID: item.TurnID, "kind": item.Kind, keySequence: item.Sequence,
			keyRevision: item.Revision, keyCreatedAtJSON: item.CreatedAt, keyUpdatedAtJSON: item.UpdatedAt,
			"turn_origin": item.TurnOrigin, "metadata": &item.Metadata,
			keyContent: openedPayload(t, store, session, item.PayloadID),
			"raw":      openedPayload(t, store, session, item.RawPayloadID),
		})
	}
	return out
}

func viewEvent(t *testing.T, store *vendorstore.Store, session string, event *vendorstore.RecordedEvent) any {
	t.Helper()
	data := &event.Metadata
	return map[string]any{
		keySequence: event.Sequence, "type": event.Type, keyRecordedAt: event.RecordedAt,
		"turn_origin": event.TurnOrigin, keyPayload: openedPayload(t, store, session, event.PayloadID),
		keyContent: openedPayload(t, store, session, data.ContentID),
		"raw":      openedPayload(t, store, session, data.RawID),
		"item_id":  data.ItemID, keyState: data.State, keyWaitingReason: data.WaitingReason,
		"turn_id": data.TurnID, "metadata_origin": data.TurnOrigin, "outcome": data.Outcome,
		"failure_code": data.FailureCode, "stop_proof": data.StopProof, "item_kind": data.ItemKind,
		"item_turn_id": data.ItemTurnID, "item_revision": data.ItemRevision, "item_metadata": data.ItemMetadata,
	}
}

func viewTurns(turns []vendorstore.TurnState) []any {
	out := make([]any, 0, len(turns))
	for _, turn := range turns {
		out = append(out, map[string]any{"id": turn.ID, "origin": turn.Origin, keyState: turn.State, "outcome": turn.Outcome})
	}
	return out
}

func viewSession(t *testing.T, store *vendorstore.Store, info *vendorstore.Session) any {
	t.Helper()
	ctx, id := t.Context(), info.ID
	recorded := must[[]vendorstore.RecordedEvent](t)(store.EventsSince(ctx, id, 0, viewPage))
	events := make([]any, 0, len(recorded))
	for i := range recorded {
		events = append(events, viewEvent(t, store, id, &recorded[i]))
	}
	_, openTurns, open, err := store.Overview(ctx, id)
	if err != nil {
		t.Fatalf("Overview: %v", err)
	}
	read := must[[]vendorstore.StoredItem](t)
	return map[string]any{
		"id": info.ID, "vendor": info.Vendor, "account_id": info.AccountID, "role": info.Role, keyState: info.State,
		"last_sequence": info.LastSequence, "team_id": info.TeamID, "task_id": info.TaskID,
		"resume_handle": info.ResumeHandle, keyWaitingReason: info.WaitingReason,
		"approval_mode": info.ApprovalMode, "close_reason": info.CloseReason, "stop_proof": info.StopProof,
		keyProcessPID: info.ProcessPID, keyProcessToken: info.ProcessStartToken,
		"process_scope_unit": info.ProcessScopeUnit, "policy_revision": info.PolicyRevision,
		keyCreatedAtJSON: info.CreatedAt, keyUpdatedAtJSON: info.UpdatedAt, "workspace_id": info.WorkspaceID,
		"workspace_root": info.WorkspaceRoot, "model": info.Model, "effort": info.Effort,
		"permission_mode": info.PermissionMode, "branch": info.Branch, "worktree_path": info.WorktreePath,
		"title": store.SessionTitle(ctx, info), "events": events,
		"items":            viewItems(t, store, id, read(store.Transcript(ctx, id, 0, viewPage))),
		"open_turns":       viewTurns(openTurns),
		"open_items":       viewItems(t, store, id, open),
		"turns":            viewTurns(must[[]vendorstore.TurnState](t)(store.SessionTurns(ctx, id))),
		"last_outcome":     must[string](t)(store.LastTurnOutcome(ctx, id)),
		"unsettled":        viewItems(t, store, id, read(store.UnsettledItems(ctx, id))),
		"subagent_related": viewItems(t, store, id, read(store.SubagentRelated(ctx, id, viewPage))),
		keyRevision:        must[int64](t)(store.CommandRevision(ctx, id)),
	}
}

func goView(t *testing.T, dataDir string) any {
	t.Helper()
	store, done := goVendor(t, dataDir)
	defer done()
	found, last, err := store.SessionList(t.Context())
	if err != nil {
		t.Fatalf("SessionList: %v", err)
	}
	sessions := make([]any, 0, len(found))
	for i := range found {
		sessions = append(sessions, viewSession(t, store, &found[i]))
	}
	journal := must[[]vendorstore.SessionChange](t)(store.SessionChangesSince(t.Context(), 0, viewPage))
	changes := make([]any, 0, len(journal))
	for _, change := range journal {
		changes = append(changes, map[string]any{
			keySequence: change.Sequence, keySessionID: change.SessionID, "kind": change.Kind, keyState: change.State,
			keyWaitingReason: change.WaitingReason, "permission_mode": change.PermissionMode, "effort": change.Effort,
		})
	}
	return decodedJSON(t, map[string]any{"sessions": sessions, "changes": changes, "last_change": last})
}
