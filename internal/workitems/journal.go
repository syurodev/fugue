package workitems

import (
	"context"
	"database/sql"
	"errors"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	// JournalRetention bounds the number of retained work_item_events rows.
	JournalRetention = 4096
	// SnapshotMaxItems is the maximum number of items included in a topic snapshot (§9).
	SnapshotMaxItems = 200

	// EventCreated is emitted when a local or Jira work item is created.
	EventCreated = "work_item_created"
	// EventSnapshotUpdated is emitted when a Jira snapshot is inserted or updated.
	EventSnapshotUpdated = "work_item_snapshot_updated"
	// EventLinked is emitted when a soft link is created or updated.
	EventLinked = "work_item_linked"
	// EventLinkDismissed is emitted when a soft link is dismissed.
	EventLinkDismissed = "work_item_link_dismissed"
	// EventRootsUpdated is emitted when a work item's roots are replaced.
	EventRootsUpdated = "work_item_roots_updated"
	// EventStepsUpdated is emitted when a work item's checklist is replaced.
	EventStepsUpdated = "work_item_steps_updated"
	// EventNoteUpdated is emitted when a work item's note is updated.
	EventNoteUpdated = "work_item_note_updated"
	// EventStatusUpdated is emitted when a local work item's status changes.
	EventStatusUpdated = "work_item_status_updated"
	// EventArchived is emitted when a work item is archived.
	EventArchived = "work_item_archived"
	// EventRestored is emitted when an archived work item is restored.
	EventRestored = "work_item_restored"
	// EventPRUpdated is emitted when a work item's cached GitHub PR list is refreshed.
	EventPRUpdated = "work_item_pr_updated"
)

// ErrChangeCursorTooOld signals that the requested sequence was pruned.
var ErrChangeCursorTooOld = errors.New("work item change cursor is older than the retained journal")

// Change is one metadata-only entry in the work_item_events journal.
type Change struct {
	Sequence    int64
	ItemID      string
	WorkspaceID string
	Kind        string
	At          time.Time
}

// TopicSnapshot is a consistent read of up to 200 recent work items and the journal sequence.
type TopicSnapshot struct {
	Items       []WorkItemSummary
	Sequence    int64
	VaultLocked bool
}

// ChangeSequence converts a committed journal sequence to uint64.
func ChangeSequence(n int64) (uint64, error) {
	if n < 0 {
		return 0, errcode.New(errcode.Internal, "negative work item change sequence")
	}
	return uint64(n), nil
}

func appendEventTx(ctx context.Context, tx *sql.Tx, itemID, workspaceID, kind string, now time.Time) (Change, error) {
	at := now.UTC()
	res, err := tx.ExecContext(ctx,
		`INSERT INTO work_item_events (item_id, workspace_id, kind, at) VALUES (?, ?, ?, ?)`,
		itemID, workspaceID, kind, at.UnixMilli(),
	)
	if err != nil {
		return Change{}, errcode.Wrap(errcode.Internal, "append work item event", err)
	}
	if _, pruneErr := tx.ExecContext(ctx,
		`DELETE FROM work_item_events WHERE seq NOT IN (SELECT seq FROM work_item_events ORDER BY seq DESC LIMIT ?)`,
		JournalRetention,
	); pruneErr != nil {
		return Change{}, errcode.Wrap(errcode.Internal, "prune work item events", pruneErr)
	}
	seq, lastErr := res.LastInsertId()
	if lastErr != nil {
		return Change{}, errcode.Wrap(errcode.Internal, "read work item event sequence", lastErr)
	}
	return Change{
		Sequence:    seq,
		ItemID:      itemID,
		WorkspaceID: workspaceID,
		Kind:        kind,
		At:          at,
	}, nil
}

// TopicSnapshot reads the 200 most recently updated work items and the latest
// journal sequence in a single read-only transaction.
func (s *Store) TopicSnapshot(ctx context.Context) (TopicSnapshot, error) {
	tx, err := s.db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return TopicSnapshot{}, errcode.Wrap(errcode.Internal, "begin work items snapshot", err)
	}
	defer rollbackQuietly(tx)

	var maxSeq sql.NullInt64
	if scanErr := tx.QueryRowContext(ctx, `SELECT MAX(seq) FROM work_item_events`).Scan(&maxSeq); scanErr != nil {
		return TopicSnapshot{}, errcode.Wrap(errcode.Internal, "read work items snapshot sequence", scanErr)
	}

	rows, qErr := tx.QueryContext(ctx,
		`SELECT item_id, kind, external_key, external_site, board_key, workspace_id,
		        status_category, archived_at, revision, created_at, updated_at, sealed
		 FROM work_items
		 ORDER BY updated_at DESC, item_id ASC
		 LIMIT ?`,
		SnapshotMaxItems,
	)
	if qErr != nil {
		return TopicSnapshot{}, errcode.Wrap(errcode.Internal, "query work items snapshot", qErr)
	}
	defer closeRows(ctx, s.log, rows)

	unlocked := s.isUnlocked()
	raw, scanErr := scanSummaryRows(rows, unlocked)
	if scanErr != nil {
		return TopicSnapshot{}, scanErr
	}
	items, hydErr := s.hydrateSummaryRowsTx(ctx, tx, raw, unlocked)
	if hydErr != nil {
		return TopicSnapshot{}, hydErr
	}
	return TopicSnapshot{
		Items:       items,
		Sequence:    maxSeq.Int64,
		VaultLocked: !unlocked,
	}, nil
}

// ChangesSince returns every metadata-only journal row with seq > afterSeq, oldest first.
func (s *Store) ChangesSince(ctx context.Context, afterSeq int64) ([]Change, error) {
	tx, err := s.db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "begin work items catch-up", err)
	}
	defer rollbackQuietly(tx)

	var oldest sql.NullInt64
	if scanErr := tx.QueryRowContext(ctx, `SELECT MIN(seq) FROM work_item_events`).Scan(&oldest); scanErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "read work item journal oldest row", scanErr)
	}
	if oldest.Valid && afterSeq > 0 && afterSeq < oldest.Int64-1 {
		return nil, ErrChangeCursorTooOld
	}

	rows, qErr := tx.QueryContext(ctx,
		`SELECT seq, item_id, workspace_id, kind, at
		 FROM work_item_events WHERE seq > ? ORDER BY seq ASC`,
		afterSeq,
	)
	if qErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "query work item events", qErr)
	}
	defer closeRows(ctx, s.log, rows)

	var out []Change
	for rows.Next() {
		var c Change
		var atMS int64
		if scanErr := rows.Scan(&c.Sequence, &c.ItemID, &c.WorkspaceID, &c.Kind, &atMS); scanErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "scan work item event", scanErr)
		}
		c.At = time.UnixMilli(atMS).UTC()
		out = append(out, c)
	}
	if iterErr := rows.Err(); iterErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "iterate work item events", iterErr)
	}
	return out, nil
}

// RecordPRUpdated appends a metadata-only work_item_pr_updated event to the
// durable work_item_events journal and notifies the event sink.
func (s *Store) RecordPRUpdated(ctx context.Context, itemID string) error {
	s.mu.Lock()
	defer s.mu.Unlock()

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return errcode.Wrap(errcode.Internal, "begin record pr updated", txErr)
	}
	defer rollbackQuietly(tx)

	workspaceID, existErr := ensureItemExistsTx(ctx, tx, itemID)
	if existErr != nil {
		return existErr
	}
	ch, evErr := appendEventTx(ctx, tx, itemID, workspaceID, EventPRUpdated, s.clk.Now().UTC())
	if evErr != nil {
		return evErr
	}
	if commitErr := tx.Commit(); commitErr != nil {
		return errcode.Wrap(errcode.Internal, "commit record pr updated", commitErr)
	}
	s.emitChange(&ch)
	return nil
}
