package vendorstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"fmt"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// collectItems reads the rows of an item query (the shared column list) into stored items, metadata decoded.
func collectItems(ctx context.Context, rows *sql.Rows) ([]StoredItem, error) {
	defer closeRows(ctx, rows)
	result := []StoredItem{}
	for rows.Next() {
		var item StoredItem
		var metadata string
		if err := scanItem(rows, &item, &metadata); err != nil {
			return nil, fmt.Errorf("%w: %w", ErrUnavailable, err)
		}
		if err := json.Unmarshal([]byte(metadata), &item.Metadata); err != nil {
			return nil, fmt.Errorf("%w: %w", ErrUnavailable, err)
		}
		result = append(result, item)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("%w: %w", ErrUnavailable, err)
	}
	return result, nil
}

// TranscriptAfter returns the items after the cursor (sequence above it), oldest first, at most limit of
// them. Like Transcript it reads metadata only.
func (s *Store) TranscriptAfter(ctx context.Context, session string, after int64, limit int) ([]StoredItem, error) {
	if after < 0 || limit < 1 || limit > 1000 {
		return nil, errcode.New(errcode.InvalidArgument, "invalid page limit")
	}
	rows, err := s.db.QueryContext(ctx,
		`SELECT `+qualifiedItemColumns+`
		FROM vendor_transcript_items i LEFT JOIN vendor_turns t ON t.session_id=i.session_id AND t.turn_id=i.turn_id
		WHERE i.session_id=? AND i.sequence>? ORDER BY i.sequence LIMIT ?`,
		session, after, limit)
	if err != nil {
		return nil, fmt.Errorf("%w: %w", ErrUnavailable, err)
	}
	return collectItems(ctx, rows)
}
