package workitems

import (
	"context"
	"database/sql"
	"encoding/base64"
	"encoding/json"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// ListWorkItems returns work item summaries matching filter. While the vault
// is locked, only metadata (key, kind, status_category, archived, times) is returned.
func (s *Store) ListWorkItems(ctx context.Context, filter *ListFilter) ([]WorkItemSummary, error) {
	page, err := s.ListWorkItemsPage(ctx, filter)
	if err != nil {
		return nil, err
	}
	return page.Items, nil
}

type listCursor struct {
	UpdatedAtMS int64  `json:"u"`
	ItemID      string `json:"i"`
}

func encodeListCursor(updatedAtMS int64, itemID string) (string, error) {
	raw, err := json.Marshal(listCursor{UpdatedAtMS: updatedAtMS, ItemID: itemID})
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "encode list cursor", err)
	}
	return base64.RawURLEncoding.EncodeToString(raw), nil
}

func decodeListCursor(token string) (listCursor, error) {
	if token == "" {
		return listCursor{}, nil
	}
	raw, err := base64.RawURLEncoding.DecodeString(token)
	if err != nil {
		return listCursor{}, errInvalidArg("invalid cursor")
	}
	var c listCursor
	if uErr := json.Unmarshal(raw, &c); uErr != nil || c.ItemID == "" {
		return listCursor{}, errInvalidArg("invalid cursor")
	}
	return c, nil
}

type preparedListQuery struct {
	workspaceID     string
	statusCategory  string
	includeArchived int
	mineOnly        int
	hasCursor       int
	cursor          listCursor
	limit           int
}

func prepareListQuery(filter *ListFilter) (preparedListQuery, error) {
	if filter == nil {
		return preparedListQuery{limit: DefaultListLimit}, nil
	}
	if filter.StatusCategory != "" && !isValidStatusCategory(filter.StatusCategory) {
		return preparedListQuery{}, errInvalidArg("invalid status_category filter")
	}
	if filter.View != "" && filter.View != ViewAll && filter.View != ViewMine {
		return preparedListQuery{}, errInvalidArg("invalid view filter")
	}
	cur, curErr := decodeListCursor(filter.Cursor)
	if curErr != nil {
		return preparedListQuery{}, curErr
	}
	limit := filter.Limit
	if limit <= 0 || limit > DefaultListLimit {
		limit = DefaultListLimit
	}
	return preparedListQuery{
		workspaceID:     filter.WorkspaceID,
		statusCategory:  string(filter.StatusCategory),
		includeArchived: boolToInt(filter.IncludeArchived),
		mineOnly:        boolToInt(filter.View == ViewMine),
		hasCursor:       boolToInt(filter.Cursor != ""),
		cursor:          cur,
		limit:           limit,
	}, nil
}

func boolToInt(v bool) int {
	if v {
		return 1
	}
	return 0
}

// ListWorkItemsPage returns one page of work item summaries matching filter.
// Order is stable: updated_at DESC, item_id ASC.
func (s *Store) ListWorkItemsPage(ctx context.Context, filter *ListFilter) (ListPage, error) {
	q, qErr := prepareListQuery(filter)
	if qErr != nil {
		return ListPage{}, qErr
	}

	tx, txErr := s.db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if txErr != nil {
		return ListPage{}, errcode.Wrap(errcode.Internal, "begin list work items", txErr)
	}
	defer rollbackQuietly(tx)

	rows, err := tx.QueryContext(ctx,
		`SELECT item_id, kind, external_key, external_site, board_key, workspace_id,
		        status_category, archived_at, revision, created_at, updated_at, sealed
		 FROM work_items
		 WHERE (? = '' OR workspace_id = ?)
		   AND (? != 0 OR archived_at IS NULL)
		   AND (? = '' OR status_category = ?)
		   AND (? = 0 OR kind = 'local' OR EXISTS (
		       SELECT 1 FROM work_item_links l
		       WHERE l.item_id = work_items.item_id AND l.state = 'linked'
		   ))
		   AND (? = 0 OR updated_at < ? OR (updated_at = ? AND item_id > ?))
		 ORDER BY updated_at DESC, item_id ASC
		 LIMIT ?`,
		q.workspaceID, q.workspaceID,
		q.includeArchived,
		q.statusCategory, q.statusCategory,
		q.mineOnly,
		q.hasCursor, q.cursor.UpdatedAtMS, q.cursor.UpdatedAtMS, q.cursor.ItemID,
		q.limit+1,
	)
	if err != nil {
		return ListPage{}, errcode.Wrap(errcode.Internal, "query work items", err)
	}
	defer closeRows(ctx, s.log, rows)

	unlocked := s.isUnlocked()
	raw, scanErr := scanSummaryRows(rows, unlocked)
	if scanErr != nil {
		return ListPage{}, scanErr
	}
	var nextCursor string
	if len(raw) > q.limit {
		raw = raw[:q.limit]
		last := raw[q.limit-1].summary
		var encErr error
		nextCursor, encErr = encodeListCursor(last.UpdatedAt.UnixMilli(), last.ItemID)
		if encErr != nil {
			return ListPage{}, encErr
		}
	}
	items, hydErr := s.hydrateSummaryRowsTx(ctx, tx, raw, unlocked)
	if hydErr != nil {
		return ListPage{}, hydErr
	}
	return ListPage{Items: items, NextCursor: nextCursor}, nil
}

// ItemRefMatch identifies an existing work item matched by key lookup.
type ItemRefMatch struct {
	ItemID       string
	WorkspaceID  string
	ExternalSite string
}

// FindLocalByKey returns local work items matching boardKey, optionally filtered by workspaceID.
func (s *Store) FindLocalByKey(ctx context.Context, workspaceID, boardKey string) ([]ItemRefMatch, error) {
	boardKey = strings.TrimSpace(boardKey)
	if boardKey == "" {
		return nil, nil
	}
	rows, err := s.db.QueryContext(ctx,
		`SELECT item_id, workspace_id FROM work_items
		 WHERE kind = 'local' AND board_key = ? AND (? = '' OR workspace_id = ?)`,
		boardKey, workspaceID, workspaceID,
	)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "lookup local work item by key", err)
	}
	defer closeRows(ctx, s.log, rows)
	var out []ItemRefMatch
	for rows.Next() {
		var m ItemRefMatch
		if scanErr := rows.Scan(&m.ItemID, &m.WorkspaceID); scanErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "scan local work item match", scanErr)
		}
		out = append(out, m)
	}
	if iterErr := rows.Err(); iterErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "iterate local work item matches", iterErr)
	}
	return out, nil
}

// FindJiraByKey returns existing Jira work items matching external_key across sites.
func (s *Store) FindJiraByKey(ctx context.Context, key string) ([]ItemRefMatch, error) {
	key = strings.TrimSpace(key)
	if key == "" {
		return nil, nil
	}
	rows, err := s.db.QueryContext(ctx,
		`SELECT item_id, workspace_id, external_site FROM work_items
		 WHERE kind = 'jira' AND external_key = ?`,
		key,
	)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "lookup jira work item by key", err)
	}
	defer closeRows(ctx, s.log, rows)
	var out []ItemRefMatch
	for rows.Next() {
		var m ItemRefMatch
		if scanErr := rows.Scan(&m.ItemID, &m.WorkspaceID, &m.ExternalSite); scanErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "scan jira work item match", scanErr)
		}
		out = append(out, m)
	}
	if iterErr := rows.Err(); iterErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "iterate jira work item matches", iterErr)
	}
	return out, nil
}
