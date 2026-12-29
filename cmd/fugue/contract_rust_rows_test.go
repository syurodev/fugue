package main

import (
	"errors"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/storage"
)

// The stored rows of a host's database, so that a case compares what each host
// wrote. Virtual tables and their shadow tables index rows that are compared
// where they are stored.

type rowSet map[string][]map[string]any

// The fields of one change.
const fieldTable, fieldAdded, fieldRemoved = "table", "added", "removed"

// columnName is the name field of a row and of the socket observation.
const columnName = "name"

// readableDataDir is where the database of dataDir can be read with the Go store.
// The Go store sets its rollback journal as it opens, which SQLite refuses while
// another process has the database open with a write-ahead log, as a running
// fugue-hostd has. Reading must change no mode, so where there is a log, the
// database and its log are copied and the copy is read.
func readableDataDir(t *testing.T, dataDir string) string {
	t.Helper()
	log := storage.DBPath(dataDir) + "-wal"
	if _, err := os.Stat(log); errors.Is(err, fs.ErrNotExist) {
		return dataDir
	} else if err != nil {
		t.Fatalf("stat the log: %v", err)
	}
	copied := t.TempDir()
	from, to := openRoot(t, dataDir), openRoot(t, copied)
	for _, path := range []string{storage.DBPath(dataDir), log} {
		name := filepath.Base(path)
		content, err := from.ReadFile(name)
		if err != nil {
			t.Fatalf("read the database to copy it: %v", err)
		}
		if err := to.WriteFile(name, content, 0o600); err != nil {
			t.Fatalf("copy the database: %v", err)
		}
	}
	return copied
}

// openRoot opens dir for files by name, until the test ends.
func openRoot(t *testing.T, dir string) *os.Root {
	t.Helper()
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatalf("open the directory: %v", err)
	}
	t.Cleanup(func() {
		if closeErr := root.Close(); closeErr != nil {
			t.Errorf("close the directory: %v", closeErr)
		}
	})
	return root
}

// storedRows reads every table of the database in dataDir, which a host may be
// running on.
func storedRows(t *testing.T, dataDir string) rowSet {
	t.Helper()
	db, err := storage.OpenDataDir(t.Context(), readableDataDir(t, dataDir))
	if err != nil {
		t.Fatalf("open the database: %v", err)
	}
	defer func() {
		if closeErr := db.Close(); closeErr != nil {
			t.Errorf("close the database: %v", closeErr)
		}
	}()
	out := rowSet{}
	for _, table := range collect(t)(db.QueryContext(t.Context(), "SELECT name FROM pragma_table_list WHERE schema = 'main' AND type = 'table'")) {
		name, ok := table[columnName].(string)
		if !ok {
			t.Fatalf("a table name is %T", table["name"])
		}
		out[name] = collect(t)(db.QueryContext(t.Context(), `SELECT * FROM "`+name+`"`))
	}
	return out
}

// resultRows is what reading a query result takes. Only the owner of a table
// may import database/sql, so the type is not named.
type resultRows interface {
	Columns() ([]string, error)
	Next() bool
	Scan(into ...any) error
	Err() error
	Close() error
}

// collect reads a query result to the end: each row a map of column to value.
func collect(t *testing.T) func(resultRows, error) []map[string]any {
	t.Helper()
	return func(rows resultRows, err error) []map[string]any {
		t.Helper()
		if err != nil {
			t.Fatalf("query: %v", err)
		}
		defer func() {
			if closeErr := errors.Join(rows.Err(), rows.Close()); closeErr != nil {
				t.Errorf("rows: %v", closeErr)
			}
		}()
		return scanRows(t, rows)
	}
}

func scanRows(t *testing.T, rows resultRows) []map[string]any {
	t.Helper()
	columns, err := rows.Columns()
	if err != nil {
		t.Fatalf("columns: %v", err)
	}
	var out []map[string]any
	for rows.Next() {
		values, into := make([]any, len(columns)), make([]any, len(columns))
		for i := range values {
			into[i] = &values[i]
		}
		if err := rows.Scan(into...); err != nil {
			t.Fatalf("scan: %v", err)
		}
		row := map[string]any{}
		for i, column := range columns {
			row[column] = values[i]
		}
		out = append(out, row)
	}
	return out
}

// rowChanges lists the rows that appeared in after and those that left before,
// table by table in name order, each in the order the database returns them.
func rowChanges(t *testing.T, before, after rowSet) []any {
	t.Helper()
	tables := maps.Clone(before)
	maps.Copy(tables, after)
	changes := []any{}
	for _, name := range slices.Sorted(maps.Keys(tables)) {
		for _, row := range rowsNotIn(before[name], after[name]) {
			changes = append(changes, map[string]any{fieldTable: name, fieldRemoved: decoded(t, row)})
		}
		for _, row := range rowsNotIn(after[name], before[name]) {
			changes = append(changes, map[string]any{fieldTable: name, fieldAdded: decoded(t, row)})
		}
	}
	return changes
}

// rowsNotIn is the rows of from that other does not hold, counting repeats.
func rowsNotIn(from, other []map[string]any) []map[string]any {
	left := map[string]int{}
	for _, row := range other {
		left[encoded(row)]++
	}
	var out []map[string]any
	for _, row := range from {
		if key := encoded(row); left[key] > 0 {
			left[key]--
		} else {
			out = append(out, row)
		}
	}
	return out
}

// comparedChanges is the changes of a host of kind as they are compared: without
// the rows the Rust host adds to the two tables that only it writes, the pull
// requests of a session and the mark that its stored calls were looked through,
// which has a time of its own (FUG-685, docs/ports.md). What the Go host shows
// is kept whole, so a row of its own in these tables still differs.
func comparedChanges(kind string, changes []any) []any {
	if kind != probeRustHost {
		return changes
	}
	return slices.DeleteFunc(changes, func(change any) bool {
		fields, ok := change.(map[string]any)
		if !ok {
			return false
		}
		_, added := fields[fieldAdded]
		table := fields[fieldTable]
		return added && (table == "vendor_session_pulls" || table == "vendor_session_pull_scans" ||
			table == "vendor_session_pull_candidates")
	})
}

func TestRustContractLeavesOutOnlyWhatTheRustHostAddsForPullRequests(t *testing.T) {
	t.Parallel()
	change := func(table, field string) any { return map[string]any{fieldTable: table, field: map[string]any{}} }
	all := func() []any {
		return []any{
			change("vendor_session_pulls", fieldAdded), change("vendor_session_pull_scans", fieldAdded),
			change("vendor_session_pull_scans", fieldRemoved), change("vendor_sessions", fieldAdded),
		}
	}
	if got, want := encoded(comparedChanges(probeRustHost, all())), encoded(all()[2:]); got != want {
		t.Fatalf("got %s\nwant %s", got, want)
	}
	if got, want := encoded(comparedChanges(probeGoHost, all())), encoded(all()); got != want {
		t.Fatalf("got %s\nwant %s", got, want)
	}
}

// dropSealedRows leaves the vendor tables, and those whose names have one of
// the further prefixes, out of both readings.
func dropSealedRows(before, after rowSet, more ...string) {
	prefixes := append([]string{"vendor_"}, more...)
	for _, rows := range []rowSet{before, after} {
		maps.DeleteFunc(rows, func(table string, _ []map[string]any) bool {
			return slices.ContainsFunc(prefixes, func(prefix string) bool { return strings.HasPrefix(table, prefix) })
		})
	}
}
