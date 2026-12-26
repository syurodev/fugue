package workitems

import (
	"encoding/base64"
	"testing"

	"github.com/syurodev/fugue/internal/vault"
)

// rpTable is one table: how its rows are read in order and written back, and the
// record type of its sealed column, which is the last one.
type rpTable struct{ name, record, query, insert string }

// rpTables are the eight tables of work items.
func rpTables() []rpTable {
	return []rpTable{
		{
			"work_items", recordTypeItem,
			"SELECT item_id, kind, external_key, external_site, board_key, workspace_id, status_category, archived_at, revision, created_at, updated_at, sealed FROM work_items ORDER BY item_id",
			"INSERT INTO work_items (item_id, kind, external_key, external_site, board_key, workspace_id, status_category, archived_at, revision, created_at, updated_at, sealed) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
		},
		{
			"work_item_roots", "",
			"SELECT item_id, root_name FROM work_item_roots ORDER BY item_id, root_name",
			"INSERT INTO work_item_roots (item_id, root_name) VALUES (?, ?)",
		},
		{
			"work_item_snapshots", recordTypeSnapshot,
			"SELECT item_id, source, status_name, status_category, fetched_at, sealed FROM work_item_snapshots ORDER BY item_id",
			"INSERT INTO work_item_snapshots (item_id, source, status_name, status_category, fetched_at, sealed) VALUES (?, ?, ?, ?, ?, ?)",
		},
		{
			"work_item_links", "",
			"SELECT link_id, item_id, target_kind, target_ref, source, state, first_at, last_at FROM work_item_links ORDER BY link_id",
			"INSERT INTO work_item_links (link_id, item_id, target_kind, target_ref, source, state, first_at, last_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
		},
		{
			"work_item_steps", recordTypeStep,
			"SELECT step_id, item_id, position, done, sealed FROM work_item_steps ORDER BY step_id",
			"INSERT INTO work_item_steps (step_id, item_id, position, done, sealed) VALUES (?, ?, ?, ?, ?)",
		},
		{
			"work_item_notes", recordTypeNote,
			"SELECT item_id, revision, sealed FROM work_item_notes ORDER BY item_id",
			"INSERT INTO work_item_notes (item_id, revision, sealed) VALUES (?, ?, ?)",
		},
		{
			"work_item_boards", "",
			"SELECT workspace_id, key_prefix, next_number, revision FROM work_item_boards ORDER BY workspace_id",
			"INSERT INTO work_item_boards (workspace_id, key_prefix, next_number, revision) VALUES (?, ?, ?, ?)",
		},
		{
			"work_item_events", "",
			"SELECT seq, item_id, workspace_id, kind, at FROM work_item_events ORDER BY seq",
			"INSERT INTO work_item_events (seq, item_id, workspace_id, kind, at) VALUES (?, ?, ?, ?, ?)",
		},
	}
}

// dump reads every row; a sealed column is its bytes and its plaintext.
func (h *rpHarness) dump(t *testing.T) map[string][][]any {
	t.Helper()
	out := map[string][][]any{}
	for _, table := range rpTables() {
		out[table.name] = h.dumpTable(t, table)
	}
	return out
}

func (h *rpHarness) dumpTable(t *testing.T, table rpTable) [][]any {
	t.Helper()
	rows, err := h.db.QueryContext(t.Context(), table.query)
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if closeErr := rows.Close(); closeErr != nil {
			t.Error(closeErr)
		}
	}()
	names, err := rows.Columns()
	if err != nil {
		t.Fatal(err)
	}
	out := [][]any{}
	for rows.Next() {
		values := make([]any, len(names))
		into := make([]any, len(names))
		for i := range values {
			into[i] = &values[i]
		}
		if err := rows.Scan(into...); err != nil {
			t.Fatal(err)
		}
		if names[len(names)-1] == "sealed" {
			values[len(names)-1] = h.open(t, table.record, values[0], values[len(names)-1])
		}
		out = append(out, values)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return out
}

// open is a sealed column with its plaintext; the record id is the first column.
func (h *rpHarness) open(t *testing.T, record string, id, column any) map[string]any {
	t.Helper()
	recordID, isText := id.(string)
	sealed, isBytes := column.([]byte)
	if !isText || (column != nil && !isBytes) {
		t.Fatalf("a sealed row of %T and %T", id, column)
	}
	plain := []byte{}
	if len(sealed) > 0 {
		opened, err := h.vault.OpenRecord(vault.RecordBinding{RecordType: record, RecordID: recordID, KeyID: recordKeyID}, sealed)
		if err != nil {
			t.Fatalf("open %s %s: %v", record, recordID, err)
		}
		plain = opened
	}
	return map[string]any{"sealed": base64.StdEncoding.EncodeToString(sealed), "plain": string(plain)}
}

// load writes rows read from a vector into an empty database.
func (h *rpHarness) load(t *testing.T, rows map[string][][]any) {
	t.Helper()
	for _, table := range rpTables() {
		for _, row := range rows[table.name] {
			values := make([]any, len(row))
			for i, value := range row {
				values[i] = rpCell(t, value)
			}
			if _, err := h.db.ExecContext(t.Context(), table.insert, values...); err != nil {
				t.Fatal(err)
			}
		}
	}
}

func rpCell(t *testing.T, value any) any {
	t.Helper()
	switch v := value.(type) {
	case map[string]any:
		text, ok := v["sealed"].(string)
		if !ok {
			t.Fatal("a sealed cell without its bytes")
		}
		sealed, err := base64.StdEncoding.DecodeString(text)
		if err != nil {
			t.Fatal(err)
		}
		return append([]byte{}, sealed...)
	case float64:
		return int64(v)
	default:
		return v
	}
}
