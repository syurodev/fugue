package workitems

import (
	"context"
	"database/sql"
	"errors"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// GetBoard returns the board key-numbering state for workspaceID.
func (s *Store) GetBoard(ctx context.Context, workspaceID string) (Board, error) {
	var b Board
	err := s.db.QueryRowContext(ctx,
		`SELECT workspace_id, key_prefix, next_number, revision FROM work_item_boards WHERE workspace_id = ?`,
		workspaceID,
	).Scan(&b.WorkspaceID, &b.KeyPrefix, &b.NextNumber, &b.Revision)
	if errors.Is(err, sql.ErrNoRows) {
		return Board{}, errNotFound("work item board not found")
	}
	if err != nil {
		return Board{}, errcode.Wrap(errcode.Internal, "get work item board", err)
	}
	return b, nil
}

// GetWorkItem loads a single work item. While the vault is locked, sealed
// fields (Title, Snapshot, Steps, Note) are omitted (TH-11, TH-E05).
func (s *Store) GetWorkItem(ctx context.Context, itemID string) (WorkItem, error) {
	tx, err := s.db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "begin get work item", err)
	}
	defer rollbackQuietly(tx)
	return s.loadWorkItemTx(ctx, tx, itemID)
}

func (s *Store) loadWorkItemTx(ctx context.Context, tx *sql.Tx, itemID string) (WorkItem, error) {
	item, sealedTitle, err := scanWorkItemRowTx(ctx, tx, itemID)
	if err != nil {
		return WorkItem{}, err
	}
	roots, rootsErr := s.loadRootsTx(ctx, tx, itemID)
	if rootsErr != nil {
		return WorkItem{}, rootsErr
	}
	item.Roots = roots
	links, linksErr := s.loadLinksTx(ctx, tx, itemID)
	if linksErr != nil {
		return WorkItem{}, linksErr
	}
	item.Links = links

	if !s.isUnlocked() {
		item.VaultLocked = true
		return item, nil
	}
	return s.hydrateSealedItemTx(ctx, tx, &item, sealedTitle)
}

func scanWorkItemRowTx(ctx context.Context, tx *sql.Tx, itemID string) (WorkItem, []byte, error) {
	var item WorkItem
	var kindStr, statusStr string
	var archivedMS sql.NullInt64
	var createdMS, updatedMS int64
	var sealedTitle []byte

	err := tx.QueryRowContext(ctx,
		`SELECT item_id, kind, external_key, external_site, board_key, workspace_id,
		        status_category, archived_at, revision, created_at, updated_at, sealed
		 FROM work_items WHERE item_id = ?`,
		itemID,
	).Scan(
		&item.ItemID, &kindStr, &item.ExternalKey, &item.ExternalSite, &item.BoardKey,
		&item.WorkspaceID, &statusStr, &archivedMS, &item.Revision, &createdMS, &updatedMS, &sealedTitle,
	)
	if errors.Is(err, sql.ErrNoRows) {
		return WorkItem{}, nil, errNotFound("work item not found")
	}
	if err != nil {
		return WorkItem{}, nil, errcode.Wrap(errcode.Internal, "query work item", err)
	}
	item.Kind = Kind(kindStr)
	item.StatusCategory = StatusCategory(statusStr)
	item.CreatedAt = time.UnixMilli(createdMS).UTC()
	item.UpdatedAt = time.UnixMilli(updatedMS).UTC()
	if archivedMS.Valid {
		t := time.UnixMilli(archivedMS.Int64).UTC()
		item.ArchivedAt = &t
	}
	return item, sealedTitle, nil
}

func (s *Store) hydrateSealedItemTx(ctx context.Context, tx *sql.Tx, item *WorkItem, sealedTitle []byte) (WorkItem, error) {
	if item.Kind == KindLocal && len(sealedTitle) > 0 {
		title, openErr := s.openString(itemBinding(item.ItemID), sealedTitle)
		if openErr != nil {
			return WorkItem{}, openErr
		}
		item.Title = title
	}
	snap, hasSnap, snapErr := s.loadSnapshotTx(ctx, tx, item.ItemID)
	if snapErr != nil {
		return WorkItem{}, snapErr
	}
	if hasSnap {
		item.Snapshot = &snap
	}
	steps, stepsErr := s.loadStepsTx(ctx, tx, item.ItemID)
	if stepsErr != nil {
		return WorkItem{}, stepsErr
	}
	item.Steps = steps
	note, hasNote, noteErr := s.loadNoteTx(ctx, tx, item.ItemID)
	if noteErr != nil {
		return WorkItem{}, noteErr
	}
	if hasNote {
		item.Note = &note
	}
	return *item, nil
}

// ListWorkItems returns work item summaries matching filter. While the vault
// is locked, only metadata (key, kind, status_category, archived, times) is returned.
func (s *Store) ListWorkItems(ctx context.Context, filter ListFilter) ([]WorkItemSummary, error) {
	if filter.StatusCategory != "" && !isValidStatusCategory(filter.StatusCategory) {
		return nil, errInvalidArg("invalid status_category filter")
	}
	limit := filter.Limit
	if limit <= 0 || limit > DefaultListLimit {
		limit = DefaultListLimit
	}
	includeArchived := 0
	if filter.IncludeArchived {
		includeArchived = 1
	}

	tx, txErr := s.db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if txErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "begin list work items", txErr)
	}
	defer rollbackQuietly(tx)

	rows, qErr := tx.QueryContext(ctx,
		`SELECT item_id, kind, external_key, external_site, board_key, workspace_id,
		        status_category, archived_at, revision, created_at, updated_at, sealed
		 FROM work_items
		 WHERE (? = '' OR workspace_id = ?)
		   AND (? != 0 OR archived_at IS NULL)
		   AND (? = '' OR status_category = ?)
		 ORDER BY updated_at DESC, item_id ASC
		 LIMIT ?`,
		filter.WorkspaceID, filter.WorkspaceID,
		includeArchived,
		string(filter.StatusCategory), string(filter.StatusCategory),
		limit,
	)
	if qErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "query work items", qErr)
	}
	defer closeRows(ctx, s.log, rows)

	unlocked := s.isUnlocked()
	raw, scanErr := scanSummaryRows(rows, unlocked)
	if scanErr != nil {
		return nil, scanErr
	}
	return s.hydrateSummaryRowsTx(ctx, tx, raw, unlocked)
}

type rawSummaryRow struct {
	summary WorkItemSummary
	sealed  []byte
}

func scanSummaryRows(rows *sql.Rows, unlocked bool) ([]rawSummaryRow, error) {
	var raw []rawSummaryRow
	for rows.Next() {
		var w WorkItemSummary
		var kindStr, statusStr string
		var archivedMS sql.NullInt64
		var createdMS, updatedMS int64
		var sealed []byte
		if scanErr := rows.Scan(
			&w.ItemID, &kindStr, &w.ExternalKey, &w.ExternalSite, &w.BoardKey,
			&w.WorkspaceID, &statusStr, &archivedMS, &w.Revision, &createdMS, &updatedMS, &sealed,
		); scanErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "scan work item", scanErr)
		}
		w.Kind = Kind(kindStr)
		w.StatusCategory = StatusCategory(statusStr)
		w.CreatedAt = time.UnixMilli(createdMS).UTC()
		w.UpdatedAt = time.UnixMilli(updatedMS).UTC()
		if archivedMS.Valid {
			t := time.UnixMilli(archivedMS.Int64).UTC()
			w.ArchivedAt = &t
		}
		w.VaultLocked = !unlocked
		raw = append(raw, rawSummaryRow{summary: w, sealed: sealed})
	}
	if err := rows.Err(); err != nil {
		return nil, errcode.Wrap(errcode.Internal, "iterate work items", err)
	}
	return raw, nil
}

func (s *Store) hydrateSummaryRowsTx(ctx context.Context, tx *sql.Tx, raw []rawSummaryRow, unlocked bool) ([]WorkItemSummary, error) {
	out := make([]WorkItemSummary, 0, len(raw))
	for i := range raw {
		w := raw[i].summary
		if unlocked {
			if err := s.hydrateOneSummaryTx(ctx, tx, &w, raw[i].sealed); err != nil {
				return nil, err
			}
		}
		out = append(out, w)
	}
	return out, nil
}

func (s *Store) hydrateOneSummaryTx(ctx context.Context, tx *sql.Tx, w *WorkItemSummary, sealed []byte) error {
	if w.Kind == KindLocal && len(sealed) > 0 {
		title, openErr := s.openString(itemBinding(w.ItemID), sealed)
		if openErr != nil {
			return openErr
		}
		w.Title = title
	}
	if w.Kind == KindJira {
		snap, hasSnap, snapErr := s.loadSnapshotTx(ctx, tx, w.ItemID)
		if snapErr != nil {
			return snapErr
		}
		if hasSnap {
			w.Snapshot = &snap
		}
	}
	return nil
}

// KnownProjects returns the union of configured projects and project prefixes
// of existing Jira items in the store (§5.1).
func (s *Store) KnownProjects(ctx context.Context, configured []string) (*KnownProjects, error) {
	kp := NewKnownProjects(configured...)
	rows, err := s.db.QueryContext(ctx, `SELECT DISTINCT external_key FROM work_items WHERE kind = 'jira' AND external_key != ''`)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "query jira project keys", err)
	}
	defer closeRows(ctx, s.log, rows)
	for rows.Next() {
		var key string
		if scanErr := rows.Scan(&key); scanErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "scan jira key", scanErr)
		}
		kp.Add(ProjectFromKey(key))
	}
	if iterErr := rows.Err(); iterErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "iterate jira keys", iterErr)
	}
	return kp, nil
}

func (s *Store) loadRootsTx(ctx context.Context, tx *sql.Tx, itemID string) ([]string, error) {
	rows, err := tx.QueryContext(ctx, `SELECT root_name FROM work_item_roots WHERE item_id = ? ORDER BY root_name`, itemID)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "query work item roots", err)
	}
	defer closeRows(ctx, s.log, rows)
	out := []string{}
	for rows.Next() {
		var r string
		if scanErr := rows.Scan(&r); scanErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "scan work item root", scanErr)
		}
		out = append(out, r)
	}
	if iterErr := rows.Err(); iterErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "iterate work item roots", iterErr)
	}
	return out, nil
}

func (s *Store) loadLinksTx(ctx context.Context, tx *sql.Tx, itemID string) ([]Link, error) {
	rows, err := tx.QueryContext(ctx,
		`SELECT link_id, item_id, target_kind, target_ref, source, state, first_at, last_at
		 FROM work_item_links WHERE item_id = ? ORDER BY first_at ASC, link_id ASC`,
		itemID,
	)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "query work item links", err)
	}
	defer closeRows(ctx, s.log, rows)
	out := []Link{}
	for rows.Next() {
		var l Link
		var tk, src, st string
		var firstMS, lastMS int64
		if scanErr := rows.Scan(&l.LinkID, &l.ItemID, &tk, &l.TargetRef, &src, &st, &firstMS, &lastMS); scanErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "scan work item link", scanErr)
		}
		l.TargetKind = LinkTargetKind(tk)
		l.Source = LinkSource(src)
		l.State = LinkState(st)
		l.FirstAt = time.UnixMilli(firstMS).UTC()
		l.LastAt = time.UnixMilli(lastMS).UTC()
		out = append(out, l)
	}
	if iterErr := rows.Err(); iterErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "iterate work item links", iterErr)
	}
	return out, nil
}

func (s *Store) loadSnapshotTx(ctx context.Context, tx *sql.Tx, itemID string) (Snapshot, bool, error) {
	var src, statusName, statusCat string
	var fetchedMS int64
	var sealed []byte
	err := tx.QueryRowContext(ctx,
		`SELECT source, status_name, status_category, fetched_at, sealed FROM work_item_snapshots WHERE item_id = ?`,
		itemID,
	).Scan(&src, &statusName, &statusCat, &fetchedMS, &sealed)
	if errors.Is(err, sql.ErrNoRows) {
		return Snapshot{}, false, nil
	}
	if err != nil {
		return Snapshot{}, false, errcode.Wrap(errcode.Internal, "query work item snapshot", err)
	}
	p, openErr := s.openSnapshotPayload(itemID, sealed)
	if openErr != nil {
		return Snapshot{}, false, openErr
	}
	return Snapshot{
		Source:         SnapshotSource(src),
		StatusName:     statusName,
		StatusCategory: StatusCategory(statusCat),
		FetchedAt:      time.UnixMilli(fetchedMS).UTC(),
		Title:          p.Title,
		Assignee:       p.Assignee,
		Fields:         p.Fields,
	}, true, nil
}

func (s *Store) loadStepsTx(ctx context.Context, tx *sql.Tx, itemID string) ([]Step, error) {
	rows, err := tx.QueryContext(ctx,
		`SELECT step_id, position, done, sealed FROM work_item_steps WHERE item_id = ? ORDER BY position ASC`,
		itemID,
	)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "query work item steps", err)
	}
	defer closeRows(ctx, s.log, rows)
	type rawStep struct {
		step   Step
		sealed []byte
	}
	var raw []rawStep
	for rows.Next() {
		var st Step
		var doneInt int
		var sealed []byte
		if scanErr := rows.Scan(&st.StepID, &st.Position, &doneInt, &sealed); scanErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "scan work item step", scanErr)
		}
		st.Done = doneInt != 0
		raw = append(raw, rawStep{step: st, sealed: sealed})
	}
	if iterErr := rows.Err(); iterErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "iterate work item steps", iterErr)
	}
	out := make([]Step, 0, len(raw))
	for _, r := range raw {
		content, openErr := s.openString(stepBinding(r.step.StepID), r.sealed)
		if openErr != nil {
			return nil, openErr
		}
		r.step.Content = content
		out = append(out, r.step)
	}
	return out, nil
}

func (s *Store) loadNoteTx(ctx context.Context, tx *sql.Tx, itemID string) (Note, bool, error) {
	var rev uint64
	var sealed []byte
	err := tx.QueryRowContext(ctx,
		`SELECT revision, sealed FROM work_item_notes WHERE item_id = ?`, itemID,
	).Scan(&rev, &sealed)
	if errors.Is(err, sql.ErrNoRows) {
		return Note{}, false, nil
	}
	if err != nil {
		return Note{}, false, errcode.Wrap(errcode.Internal, "query work item note", err)
	}
	md, openErr := s.openString(noteBinding(itemID), sealed)
	if openErr != nil {
		return Note{}, false, openErr
	}
	return Note{Revision: rev, Markdown: md}, true, nil
}
