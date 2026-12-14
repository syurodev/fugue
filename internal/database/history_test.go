package database

import (
	"bytes"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const historySecretSQL = "UPDATE accounts SET token = 'tok-9f3a-unique' WHERE id = 1"

// runAs runs sql in a session with a source, failing the test on an RPC error.
func (f *fixture) runAs(sessionID, sql string, source HistorySource) {
	f.t.Helper()
	if _, err := f.svc.RunQuery(f.t.Context(), &RunInput{SessionID: sessionID, WorkspaceID: testWS, SQL: sql, Source: source}); err != nil {
		f.t.Fatalf("RunQuery(%q): %v", sql, err)
	}
}

func (f *fixture) history(connID, search string, limit int) []HistoryEntry {
	f.t.Helper()
	list, err := f.svc.ListHistory(f.t.Context(), connID, testWS, search, limit)
	if err != nil {
		f.t.Fatalf("ListHistory: %v", err)
	}
	return list
}

// historyCount counts the stored rows of a connection, entries that cannot be
// opened included.
func (f *fixture) historyCount(connID string) int {
	f.t.Helper()
	var n int
	if err := f.db.QueryRowContext(f.t.Context(), `SELECT COUNT(*) FROM database_history WHERE connection_id = ?`, connID).Scan(&n); err != nil {
		f.t.Fatal(err)
	}
	return n
}

// DB-E10: every statement lands in the history with its connection, SQL, start,
// duration, row count, error code and source, newest first.
func TestDBE10HistoryRecordsEveryStatement(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	sess := f.openSession(c.ID)
	f.scripted(historySecretSQL, &fakeScript{done: Done{RowsAffected: 3, HasRowsAffected: true}})
	f.scripted("boom", &fakeScript{err: newQueryError(errcode.DatabaseQueryFailed, "42601", "x", 0, &Spec{})})
	f.run(sess.ID, historySecretSQL)
	f.clk.Advance(time.Minute)
	f.run(sess.ID, "boom")
	f.clk.Advance(time.Minute)
	f.runAs(sess.ID, sqlSelect1, SourceAgent)
	list := f.history(c.ID, "", 10)
	if len(list) != 3 {
		t.Fatalf("%d entries, want 3", len(list))
	}
	newest, mid, oldest := list[0], list[1], list[2]
	if newest.SQL != sqlSelect1 || newest.Source != SourceAgent || newest.Rows != 1 || newest.ConnectionID != c.ID {
		t.Fatalf("newest = %+v", newest)
	}
	if mid.ErrorCode != string(errcode.DatabaseQueryFailed) || mid.Source != SourceUser {
		t.Fatalf("failed entry = %+v", mid)
	}
	if oldest.SQL != historySecretSQL || oldest.Rows != 3 || !oldest.StartedAt.Equal(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC)) {
		t.Fatalf("oldest = %+v", oldest)
	}
}

// DB-E10: the SQL of an entry is sealed at rest, and a search finds it.
func TestDBE10HistorySQLIsSealedAndSearchable(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	sess := f.openSession(c.ID)
	f.run(sess.ID, historySecretSQL)
	rows, err := f.db.QueryContext(t.Context(), `SELECT sealed_body FROM database_history`)
	if err != nil {
		t.Fatal(err)
	}
	defer closeRows(rows)
	n := 0
	for rows.Next() {
		var sealed []byte
		if err := rows.Scan(&sealed); err != nil {
			t.Fatal(err)
		}
		if bytes.Contains(sealed, []byte("accounts")) || bytes.Contains(sealed, []byte("tok-9f3a-unique")) {
			t.Fatal("history SQL is stored in the clear")
		}
		n++
	}
	if err := rows.Err(); err != nil || n != 1 {
		t.Fatalf("%d sealed rows (%v)", n, err)
	}
	found := f.history(c.ID, "TOK-9F3A", 10)
	if len(found) != 1 || found[0].SQL != historySecretSQL {
		t.Fatalf("search = %+v", found)
	}
}

// DB-E10: ClearHistory deletes for real, and only that connection's.
func TestDBE10ClearHistoryDeletes(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	a, b := f.sessionConn("a"), f.sessionConn("b")
	sa, sb := f.openSession(a.ID), f.openSession(b.ID)
	f.run(sa.ID, sqlSelect1)
	f.run(sa.ID, "SELECT 2")
	f.run(sb.ID, "SELECT 3")
	n, err := f.svc.ClearHistory(t.Context(), a.ID, testWS)
	if err != nil || n != 2 || f.historyCount(a.ID) != 0 {
		t.Fatalf("ClearHistory = %d, %v, %d rows remain", n, err, f.historyCount(a.ID))
	}
	if other := f.history(b.ID, "", 10); len(other) != 1 {
		t.Fatalf("the other connection's history = %d entries", len(other))
	}
}

// History RPCs are workspace-scoped like the connection they belong to.
func TestHistoryHonoursWorkspaceVisibility(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	ws := wsConn("w", testWS)
	saved := f.saveWithPassword(&ws)
	_, err := f.svc.ClearHistory(t.Context(), saved.ID, "ws-2")
	wantCode(t, err, errcode.DatabaseNotFound)
	_, err = f.svc.ListHistory(t.Context(), saved.ID, "ws-2", "", 10)
	wantCode(t, err, errcode.DatabaseNotFound)
}

// DB-16, DB-E10: entries older than 30 days go, never those of another
// connection.
func TestDBE10RetentionPrunesByAge(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c, other := f.sessionConn("a"), f.sessionConn("b")
	otherSess := f.openSession(other.ID)
	sess := f.openSession(c.ID)
	f.run(otherSess.ID, "SELECT 'old other'")
	f.run(sess.ID, "SELECT 'old'")
	f.clk.Advance(HistoryMaxAge - time.Hour)
	sess = f.openSession(c.ID) // the old one idled out
	f.run(sess.ID, "SELECT 'fresh'")
	if n := f.historyCount(c.ID); n != 2 {
		t.Fatalf("%d entries, want 2 inside the age limit", n)
	}
	f.clk.Advance(2 * time.Hour) // the first entry is now older than 30 days
	sess = f.openSession(c.ID)
	f.run(sess.ID, "SELECT 'newest'")
	list := f.history(c.ID, "", 10)
	if len(list) != 2 || strings.Contains(list[1].SQL, "'old'") {
		t.Fatalf("after the age limit: %+v", list)
	}
	if f.historyCount(other.ID) != 1 {
		t.Fatal("pruning one connection removed another's history")
	}
}

// DB-16: a connection keeps its newest 10,000 entries.
func TestDBE10RetentionPrunesByCount(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	sess := f.openSession(c.ID)
	// One statement fills the table: the rows are older than the next entry.
	if _, err := f.db.ExecContext(t.Context(), `INSERT INTO database_history
		WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < ?)
		SELECT 'fill-' || n, ?, ? - n, 'v1', x'00' FROM c`, HistoryMaxEntries+5, c.ID, f.clk.Now().UnixMilli()); err != nil {
		t.Fatal(err)
	}
	f.run(sess.ID, "SELECT 'trigger'")
	if n := f.historyCount(c.ID); n != HistoryMaxEntries {
		t.Fatalf("%d entries after the count limit, want %d", n, HistoryMaxEntries)
	}
	if newest := f.history(c.ID, "", 1); len(newest) != 1 || newest[0].SQL != "SELECT 'trigger'" {
		t.Fatalf("the newest entry did not survive: %+v", newest)
	}
}

// DB-16: a connection at exactly 10,000 entries keeps all of them, and one more
// removes only the oldest. The cut is a boundary row, so this is the off-by-one
// check of the count rule.
func TestDBE10RetentionCountBoundaryIsExact(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	fill := func(rows int) {
		t.Helper()
		if _, err := f.db.ExecContext(t.Context(), `DELETE FROM database_history WHERE connection_id = ?`, c.ID); err != nil {
			t.Fatal(err)
		}
		if _, err := f.db.ExecContext(t.Context(), `INSERT INTO database_history
			WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < ?)
			SELECT 'row-' || n, ?, ? - n, 'v1', x'00' FROM c`, rows, c.ID, f.clk.Now().UnixMilli()); err != nil {
			t.Fatal(err)
		}
		if err := pruneHistory(t.Context(), f.db, c.ID, f.clk.Now()); err != nil {
			t.Fatal(err)
		}
	}
	fill(HistoryMaxEntries)
	if n := f.historyCount(c.ID); n != HistoryMaxEntries {
		t.Fatalf("%d entries at the limit, want all %d kept", n, HistoryMaxEntries)
	}
	fill(HistoryMaxEntries + 1)
	var oldest string
	if err := f.db.QueryRowContext(t.Context(), `SELECT history_id FROM database_history WHERE connection_id = ? ORDER BY started_at ASC LIMIT 1`, c.ID).Scan(&oldest); err != nil {
		t.Fatal(err)
	}
	if n := f.historyCount(c.ID); n != HistoryMaxEntries || oldest != "row-"+strconv.Itoa(HistoryMaxEntries) {
		t.Fatalf("%d entries, oldest %q after one over the limit; want %d entries, oldest row-%d", n, oldest, HistoryMaxEntries, HistoryMaxEntries)
	}
}

func TestHistoryCutsLongSQL(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	sess := f.openSession(c.ID)
	f.run(sess.ID, "SELECT '"+strings.Repeat("é", MaxHistorySQLBytes)+"'")
	list := f.history(c.ID, "", 10)
	if len(list) != 1 || !list[0].SQLTruncated || len(list[0].SQL) > MaxHistorySQLBytes {
		t.Fatalf("long SQL = %+v", list)
	}
}
