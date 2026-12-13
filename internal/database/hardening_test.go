package database

import (
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
)

// myConnWith saves a MySQL connection of the fake driver.
func (f *fixture) myConnWith(name, label string) Connection {
	f.t.Helper()
	c := pgConn(name)
	c.Engine, c.EnvLabel, c.Port = EngineMySQL, label, 3306
	return f.saveWithPassword(&c)
}

// DB-E08: a statement that reaches beyond the session is never exempt from the
// prod warning, whatever its first word; the session-scoped ones are.
func TestDBE08ServerWideStatementsNeedTheWarning(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	my, pg := f.myConnWith("my-prod", labelProd), f.connWith("pg-prod", labelProd, true)
	for _, sql := range []string{
		"SET GLOBAL max_connections = 1", "SET PERSIST max_connections = 1", "SET PERSIST_ONLY a = 1", "SET @@global.sql_mode = ''",
		"SET PASSWORD = 'x'", "SET PASSWORD FOR u = 'x'", "SET DEFAULT ROLE ALL TO u", "SET RESOURCE GROUP g",
		"RESET MASTER", "RESET REPLICA", "START REPLICA", "START SLAVE", "START GROUP_REPLICATION",
		// FUG-310: they change how the server reads the next statement.
		"SET NAMES utf8mb4", "SET NAMES latin1", "SET CHARACTER SET sjis", "SET character_set_client = latin1", "SET SESSION sql_mode = ''",
	} {
		f.wantWarning(&my, sql, true)
	}
	for _, sql := range []string{"COMMIT PREPARED 'x'", "ROLLBACK PREPARED 'x'", "START something"} {
		f.wantWarning(&pg, sql, true)
	}
	for _, sql := range []string{"SET x = 1", "SET @a = 1", sqlBegin, sqlStartTx, sqlCommit, sqlRollback, "SAVEPOINT a", "RELEASE a", "USE db", sqlSelect1} {
		f.wantWarning(&my, sql, false)
	}
	for _, sql := range []string{"SET search_path = x", "RESET ALL", "END", sqlCommit, sqlRollback} {
		f.wantWarning(&pg, sql, false)
	}
}

const (
	historyPassword = "hunter2-history-secret"
	historyAWSKey   = "AKIA" + "IOSFODNN7EXAMPLE"
)

// DB-16: secrets in a statement never reach the sealed history; the entry says it
// was redacted. The statements the tokenizer cannot prove are withheld.
func TestHistoryRedactsSecretsBeforeSealing(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	my := f.myConnWith("my", labelDev)
	sess := f.openSession(my.ID)
	for _, sql := range []string{
		"CREATE USER u IDENTIFIED BY '" + historyPassword + "'",
		"SET PASSWORD = PASSWORD('" + historyPassword + "')",
		"SELECT '" + historyAWSKey + "', 'plain'",
		"CREATE USER v IDENTIFIED BY '" + historyPassword,
		"SELECT 'host=h password=" + historyPassword + "'",
	} {
		f.run(sess.ID, sql)
		f.clk.Advance(time.Second)
	}
	list := f.history(my.ID, "", 10)
	if len(list) != 5 {
		t.Fatalf("%d entries", len(list))
	}
	want := []string{
		"SELECT '«redacted»'",
		"-- statement withheld: it may hold a password",
		"SELECT '«redacted»', 'plain'",
		"SET PASSWORD = PASSWORD('«redacted»')",
		"CREATE USER u IDENTIFIED BY '«redacted»'",
	}
	for i, e := range list {
		if e.SQL != want[i] || !e.Redacted || strings.Contains(e.SQL, historyPassword) || strings.Contains(e.SQL, historyAWSKey) {
			t.Errorf("entry %d = %q (redacted %v), want %q", i, e.SQL, e.Redacted, want[i])
		}
	}
	f.run(sess.ID, sqlSelect1)
	if plain := f.history(my.ID, "", 1); plain[0].Redacted || plain[0].SQL != sqlSelect1 {
		t.Fatalf("a clean statement = %+v", plain[0])
	}
}

// insertOldHistory adds a row past the age limit directly.
func (f *fixture) insertOldHistory(connID, id string) {
	f.t.Helper()
	old := f.clk.Now().Add(-HistoryMaxAge - time.Hour).UnixMilli()
	if _, err := f.db.ExecContext(f.t.Context(), `INSERT INTO database_history VALUES (?, ?, ?, 'v1', x'00')`, id, connID, old); err != nil {
		f.t.Fatal(err)
	}
}

func (f *fixture) waitHistoryCount(connID string, want int) {
	f.t.Helper()
	testutil.Poll(f.t, "history retention to run", func() bool { return f.historyCount(connID) == want })
}

// DB-16: retention is applied to every connection when the service starts, when
// the vault unlocks, and once a day, not only when a statement is written.
func TestHistoryRetentionRunsWithoutWrites(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("quiet")
	f.insertOldHistory(c.ID, "old-1")
	f.svc = f.build() // a service start
	f.waitHistoryCount(c.ID, 0)
	f.insertOldHistory(c.ID, "old-2")
	f.vault.Lock()
	cheapvault.Unlock(t, f.vault) // an unlock
	f.waitHistoryCount(c.ID, 0)
	f.insertOldHistory(c.ID, "old-3")
	if err := f.clk.BlockUntilPending(t.Context(), 2); err != nil {
		t.Fatal(err)
	}
	f.clk.Advance(HistoryPruneEvery) // the daily task
	f.waitHistoryCount(c.ID, 0)
}

// A cursor that was looked up and then replaced is cursor_expired for the fetch
// that holds it; ending a cursor twice is harmless.
func TestFetchOfAReplacedCursorExpires(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlSelectN, &fakeScript{cols: []ResultColumn{{Name: "n"}}, rows: intRows(50)})
	first, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlSelectN, PageRows: 10})
	if err != nil {
		t.Fatal(err)
	}
	s, ok := f.svc.sessions.get(sess.ID)
	if !ok {
		t.Fatal("no session")
	}
	stale, err := s.cursorFor(first.QueryID)
	if err != nil {
		t.Fatal(err)
	}
	f.run(sess.ID, sqlSelect1) // a newer run replaces the cursor
	_, err = f.svc.fetchFrom(t.Context(), s, stale, first.QueryID, 10)
	wantCode(t, err, errcode.DatabaseCursorExpired)
	stale.end()
	stale.end()
	f.run(sess.ID, sqlSelect1) // and the session is not left running
}

// A vault lock that lands while the session's connection opens must not leave the
// session open.
func TestVaultLockDuringOpenSessionClosesIt(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	f.driver.mu.Lock()
	f.driver.script = func(*fakeConn) { f.vault.Lock() }
	f.driver.mu.Unlock()
	_, err := f.svc.OpenSession(t.Context(), c.ID, testWS)
	wantCode(t, err, errcode.FailedPrecondition)
	testutil.Await(t, f.driver.conn(0).discarded)
	if left := f.svc.sessions.forConn(c.ID); len(left) != 0 {
		t.Fatalf("%d sessions left open", len(left))
	}
}

// The service-wide budget of retained cells: a cut cell is not copied when the
// budget is spent, and what a cleared store held is given back.
func TestRetainedBudget(t *testing.T) {
	t.Parallel()
	b := &byteBudget{limit: 100}
	m := ScanMode{TextLimit: 10, Retain: 80, Reserve: b.reserve}
	raw := []byte(strings.Repeat("x", 200))
	first := textValue(KindText, raw, m)
	second := textValue(KindText, raw, m)
	if len(first.full) != 80 || second.full != nil || !second.Truncated || b.inUse() != 80 {
		t.Fatalf("first kept %d, second kept %d, in use %d", len(first.full), len(second.full), b.inUse())
	}
	store := cellStore{budget: b}
	store.keep(cellKey{"q", 0, 0, 0}, &first)
	store.clear()
	if b.inUse() != 0 {
		t.Fatalf("%d bytes still reserved after the store was cleared", b.inUse())
	}
	third := textValue(KindText, raw, m)
	if len(third.full) != 80 {
		t.Fatal("the budget was not given back")
	}
	p := pager{pending: []Value{third}, hasRow: true}
	p.discard(b)
	if b.inUse() != 0 || p.hasRow {
		t.Fatalf("a discarded read-ahead row kept %d bytes", b.inUse())
	}
}

// Sessions share one budget: it is the service's, not each session's.
func TestSessionsShareTheRetainedBudget(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.sessionConn("a")
	a, b := f.openSession(c.ID), f.openSession(c.ID)
	sa, _ := f.svc.sessions.get(a.ID)
	sb, _ := f.svc.sessions.get(b.ID)
	if sa.cells.budget != f.svc.retain || sb.cells.budget != f.svc.retain || f.svc.retain.limit != MaxServiceRetainedBytes {
		t.Fatal("a session has a budget of its own")
	}
	if !f.svc.retain.reserve(MaxServiceRetainedBytes) || sa.pageMode().Reserve(1) {
		t.Fatal("a session retained beyond the service's budget")
	}
}

func TestMarkdownEscapesLinksAndImages(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlSelectT, &fakeScript{cols: []ResultColumn{{Name: "[c]"}}, rows: [][]Value{{{Kind: KindText, Text: "![x](http://e/x.png) `code` [l](u)"}}}})
	path := t.TempDir() + "/o.md"
	if _, err := f.exportTo(sess.ID, path, &ExportInput{SQL: sqlSelectT, Format: FormatMarkdown}); err != nil {
		t.Fatal(err)
	}
	want := "| \\[c\\] |\n| --- |\n| \\!\\[x\\](http://e/x.png) \\`code\\` \\[l\\](u) |\n"
	if got := readFile(t, path); got != want {
		t.Fatalf("markdown = %q, want %q", got, want)
	}
}

func TestJSONKeysNeverCollideWithRealColumns(t *testing.T) {
	t.Parallel()
	var sb strings.Builder
	w := &jsonWriter{w: &sb}
	if err := w.header([]ResultColumn{{Name: "a"}, {Name: "a"}, {Name: "a_2"}, {Name: "a"}}); err != nil {
		t.Fatal(err)
	}
	want := []string{`"a"`, `"a_3"`, `"a_2"`, `"a_4"`}
	if !cmp.Equal(w.keys, want) {
		t.Fatalf("keys = %v, want %v", w.keys, want)
	}
}

func TestCSVNumberExemptionIsStrict(t *testing.T) {
	t.Parallel()
	for text, want := range map[string]bool{
		"1": true, "-1": true, "+1.5": true, "-.5": true, "1e10": true, "1.5E-3": true, "-0": true,
		"": false, "-": false, ".": false, textNaN: false, "-Infinity": false, "0x10": false, "1_0": false, "1e": false, "-1+2": false, "=1": false, "1\t": false, "--1": false,
	} {
		if got := isDecimal(text); got != want {
			t.Errorf("isDecimal(%q) = %v, want %v", text, got, want)
		}
	}
	if neutralize(KindDecimal, "-1+2") != "'-1+2" || neutralize(KindDecimal, "-1.5") != "-1.5" || neutralize(KindFloat, "-NaN") != "'-NaN" {
		t.Fatal("a numeric cell was neutralized wrongly")
	}
}

// A statement that is not the last of its run is cut; the row read ahead of it was
// never handed out, and its reservation must go back to the budget. Run after
// run, nothing may accumulate.
func TestCutResultReturnsItsRetainedBudget(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	cell := Value{Kind: KindText, Text: "x", Len: 100_000, Truncated: true, full: make([]byte, 100_000)}
	rows := make([][]Value, 30)
	for i := range rows {
		rows[i] = []Value{cell}
	}
	f.scripted(sqlSelectN, &fakeScript{cols: []ResultColumn{{Name: "n"}}, rows: rows})
	for range 20 {
		if _, err := f.svc.RunQuery(t.Context(), &RunInput{SessionID: sess.ID, WorkspaceID: testWS, SQL: sqlSelectN + "; " + sqlSelect1, PageRows: 10}); err != nil {
			t.Fatal(err)
		}
	}
	if err := f.svc.CloseSession(t.Context(), sess.ID, testWS); err != nil {
		t.Fatal(err)
	}
	if used := f.svc.retain.inUse(); used != 0 {
		t.Fatalf("%d bytes of the retained budget leaked", used)
	}
}
