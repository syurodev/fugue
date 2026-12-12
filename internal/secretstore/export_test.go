package secretstore

import (
	"context"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// ListOwnedSecrets returns the metadata of every record owned by owner. Tests
// use it; no production path lists a service's records.
func (s *Store) ListOwnedSecrets(ctx context.Context, owner Owner) ([]Meta, error) {
	if _, known := reservedPrefixes()[owner]; !known {
		return nil, errcode.New(errcode.InvalidArgument, "unknown secret owner")
	}
	rows, err := s.db.QueryContext(ctx,
		`SELECT secret_id, scope_kind, scope_id, name, description, created_at, updated_at
		 FROM secret_records WHERE owner = ? ORDER BY scope_kind, scope_id, name`, string(owner))
	if err != nil {
		return nil, readFailed("query owned secret metadata", err)
	}
	defer closeRows(ctx, rows)
	var out []Meta
	for rows.Next() {
		var m Meta
		var createdMS, updatedMS int64
		if scanErr := rows.Scan(&m.SecretID, &m.ScopeKind, &m.ScopeID, &m.Name, &m.Description, &createdMS, &updatedMS); scanErr != nil {
			return nil, readFailed("scan owned secret metadata", scanErr)
		}
		m.CreatedAt, m.UpdatedAt = time.UnixMilli(createdMS).UTC(), time.UnixMilli(updatedMS).UTC()
		out = append(out, m)
	}
	if err := rows.Err(); err != nil {
		return nil, readFailed("iterate owned secret metadata", err)
	}
	return out, nil
}
