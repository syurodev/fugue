package client

import (
	"encoding/json"
	"fmt"
	"time"
)

// WorkItemsSnapshotItem is one item in the `workitems` topic snapshot.
type WorkItemsSnapshotItem struct {
	ItemID         string    `json:"item_id"`
	Kind           string    `json:"kind"`
	Key            string    `json:"key"`
	WorkspaceID    string    `json:"workspace_id"`
	StatusCategory string    `json:"status_category"`
	Archived       bool      `json:"archived"`
	UpdatedAt      time.Time `json:"updated_at"`
	Title          string    `json:"title,omitempty"`
}

// WorkItemsSnapshot is the `workitems` topic snapshot payload.
type WorkItemsSnapshot struct {
	VaultLocked bool                    `json:"vault_locked"`
	Items       []WorkItemsSnapshotItem `json:"items"`
}

// WorkItemsEvent is the metadata-only payload of a `workitems` topic event.
type WorkItemsEvent struct {
	ItemID      string    `json:"item_id"`
	WorkspaceID string    `json:"workspace_id"`
	Kind        string    `json:"kind"`
	At          time.Time `json:"at"`
}

// DecodeWorkItemsSnapshot decodes a `workitems` topic snapshot JSON payload.
func DecodeWorkItemsSnapshot(payload []byte) (WorkItemsSnapshot, error) {
	var out WorkItemsSnapshot
	if err := json.Unmarshal(payload, &out); err != nil {
		return WorkItemsSnapshot{}, fmt.Errorf("decode workitems snapshot: %w", err)
	}
	return out, nil
}

// DecodeWorkItemsEvent decodes a `workitems` topic event JSON payload.
func DecodeWorkItemsEvent(payload []byte) (WorkItemsEvent, error) {
	var out WorkItemsEvent
	if err := json.Unmarshal(payload, &out); err != nil {
		return WorkItemsEvent{}, fmt.Errorf("decode workitems event: %w", err)
	}
	return out, nil
}
