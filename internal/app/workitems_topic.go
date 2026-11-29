package app

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"
	"math"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/workitems"
)

// TopicWorkitems is the durable Host API topic for work item metadata changes.
const TopicWorkitems = "workitems"

type workItemEventWire struct {
	ItemID      string    `json:"item_id"`
	WorkspaceID string    `json:"workspace_id"`
	Kind        string    `json:"kind"`
	At          time.Time `json:"at"`
}

type workItemSnapshotItemWire struct {
	ItemID         string    `json:"item_id"`
	Kind           string    `json:"kind"`
	Key            string    `json:"key"`
	WorkspaceID    string    `json:"workspace_id"`
	StatusCategory string    `json:"status_category"`
	Archived       bool      `json:"archived"`
	UpdatedAt      time.Time `json:"updated_at"`
	Title          string    `json:"title,omitempty"`
}

type workItemSnapshotWire struct {
	VaultLocked bool                       `json:"vault_locked"`
	Items       []workItemSnapshotItemWire `json:"items"`
}

func marshalWorkItemEvent(ch *workitems.Change) ([]byte, error) {
	encoded, err := json.Marshal(workItemEventWire{
		ItemID:      ch.ItemID,
		WorkspaceID: ch.WorkspaceID,
		Kind:        ch.Kind,
		At:          ch.At,
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "marshal work item event", err)
	}
	return encoded, nil
}

type workitemsTopic struct {
	store *workitems.Store
}

func (t *workitemsTopic) Snapshot(ctx context.Context) ([]byte, EventSeq, error) {
	snap, err := t.store.TopicSnapshot(ctx)
	if err != nil {
		return nil, 0, errcode.Wrap(errcode.CodeOf(err), "read work items snapshot", err)
	}
	seq, seqErr := workitems.ChangeSequence(snap.Sequence)
	if seqErr != nil {
		return nil, 0, errcode.Wrap(errcode.Internal, "convert work items snapshot sequence", seqErr)
	}
	wire := workItemSnapshotWire{
		VaultLocked: snap.VaultLocked,
		Items:       make([]workItemSnapshotItemWire, 0, len(snap.Items)),
	}
	for i := range snap.Items {
		m := &snap.Items[i]
		title := ""
		if !snap.VaultLocked {
			title = m.Title
			if title == "" && m.Snapshot != nil {
				title = m.Snapshot.Title
			}
		}
		wire.Items = append(wire.Items, workItemSnapshotItemWire{
			ItemID:         m.ItemID,
			Kind:           string(m.Kind),
			Key:            m.Key(),
			WorkspaceID:    m.WorkspaceID,
			StatusCategory: string(m.StatusCategory),
			Archived:       m.ArchivedAt != nil,
			UpdatedAt:      m.UpdatedAt,
			Title:          title,
		})
	}
	payload, err := json.Marshal(wire)
	if err != nil {
		return nil, 0, errcode.Wrap(errcode.Internal, "marshal work items snapshot", err)
	}
	return payload, seq, nil
}

func (t *workitemsTopic) Since(ctx context.Context, seq EventSeq) ([]Event, error) {
	if seq > math.MaxInt64 {
		return nil, nil
	}
	changes, err := t.store.ChangesSince(ctx, int64(seq))
	if err != nil {
		if errors.Is(err, workitems.ErrChangeCursorTooOld) {
			return nil, ErrEventSeqTooOld
		}
		return nil, errcode.Wrap(errcode.CodeOf(err), "read work item changes", err)
	}
	out := make([]Event, 0, len(changes))
	for i := range changes {
		c := changes[i]
		cSeq, cErr := workitems.ChangeSequence(c.Sequence)
		if cErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "convert work item change sequence", cErr)
		}
		payload, pErr := marshalWorkItemEvent(&c)
		if pErr != nil {
			return nil, pErr
		}
		out = append(out, Event{Seq: cSeq, Type: c.Kind, Key: c.ItemID, Payload: payload})
	}
	return out, nil
}

type workitemsEventSink struct {
	hub *EventHub
}

func (s *workitemsEventSink) OnWorkItemChange(ch *workitems.Change) {
	if s.hub == nil || ch == nil {
		return
	}
	seq, err := workitems.ChangeSequence(ch.Sequence)
	if err != nil {
		slog.Warn("convert work item change sequence", "error_code", string(errcode.CodeOf(err)))
		return
	}
	payload, err := marshalWorkItemEvent(ch)
	if err != nil {
		slog.Warn("marshal work item event", "error_code", string(errcode.CodeOf(err)))
		return
	}
	if _, pubErr := s.hub.Publish(TopicWorkitems, Event{
		Seq:     seq,
		Type:    ch.Kind,
		Key:     ch.ItemID,
		Payload: payload,
	}); pubErr != nil {
		slog.Warn("publish work item event", "error_code", string(errcode.CodeOf(pubErr)))
	}
}
