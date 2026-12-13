package database

import (
	"context"
	"fmt"
	"hash/fnv"
	"os"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil"
)

// The table workbench against real servers (FUG-292). Every table carries a name
// unique to the process and is dropped when the test ends.

type browseLive struct {
	*live
	schema string
	prefix string
}

func newBrowseLive(t *testing.T, srv liveServer) *browseLive {
	t.Helper()
	// The test's name keeps tests that run in parallel on one server apart.
	h := fnv.New32a()
	if _, err := h.Write([]byte(t.Name())); err != nil {
		t.Fatal(err)
	}
	b := &browseLive{live: newLive(t, srv), schema: "public", prefix: fmt.Sprintf("fug292_%d_%08x_", os.Getpid(), h.Sum32())}
	if srv.engine == EngineMySQL {
		b.schema = itDatabase
	}
	return b
}

func (b *browseLive) q(name string) string { return quoteIdent(b.srv.engine, name) }

// mk drops and creates a table by its quoted name and registers the drop.
func (b *browseLive) mk(sess, name, columns string) string {
	b.t.Helper()
	full := b.prefix + name
	b.run(sess, "DROP TABLE IF EXISTS "+b.q(full))
	b.run(sess, "CREATE TABLE "+b.q(full)+" ("+columns+")")
	b.t.Cleanup(func() { b.run(sess, "DROP TABLE IF EXISTS "+b.q(full)) })
	return full
}

// numbers makes a table of n rows: id, name.
func (b *browseLive) numbers(sess string, n int) string {
	b.t.Helper()
	name := b.mk(sess, "n", "id int PRIMARY KEY, name varchar(20)")
	b.run(sess, "INSERT INTO "+b.q(name)+" (id, name) SELECT s.g, concat('n', s.g) FROM ("+b.series(n)+") s")
	return name
}

func (b *browseLive) browse(sess string, in *BrowseInput) BrowseOutput {
	b.t.Helper()
	in.SessionID, in.WorkspaceID, in.Schema = sess, testWS, b.schema
	out, err := b.f.svc.BrowseTable(context.WithoutCancel(b.t.Context()), in)
	if err != nil {
		b.t.Fatalf("BrowseTable: %v", err)
	}
	return out
}

func (b *browseLive) browseErr(sess string, in *BrowseInput) error {
	b.t.Helper()
	in.SessionID, in.WorkspaceID, in.Schema = sess, testWS, b.schema
	_, err := b.f.svc.BrowseTable(context.WithoutCancel(b.t.Context()), in)
	return err
}

func eachServer(t *testing.T, fn func(b *browseLive)) {
	t.Helper()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			fn(newBrowseLive(t, srv))
		})
	}
}

func firstInt(t *testing.T, r *Result) int64 {
	t.Helper()
	if len(r.Rows) == 0 {
		t.Fatal("no rows")
	}
	return r.Rows[0][0].Int
}

func TestBrowseTablePagesFiltersAndSorts(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		sess := b.session()
		name := b.numbers(sess, 1200)
		out := b.browse(sess, &BrowseInput{Table: name, SortColumn: -1, PageRows: 500})
		if len(out.Result.Rows) != 500 || !out.Result.HasMore || len(out.Result.Columns) != 2 || out.AppliedFilter != "" {
			t.Fatalf("first page: %d rows, more %v, filter %q", len(out.Result.Rows), out.Result.HasMore, out.AppliedFilter)
		}
		next, err := b.f.svc.FetchPage(t.Context(), sess, testWS, out.QueryID, 5000)
		if err != nil || len(next.Rows) != 700 || next.HasMore {
			t.Fatalf("FetchPage: %d rows, %v", len(next.Rows), err)
		}
		desc := b.browse(sess, &BrowseInput{Table: name, SortColumn: 0, SortDesc: true, PageRows: 10})
		if got := firstInt(t, &desc.Result); got != 1200 {
			t.Fatalf("descending sort starts at %d", got)
		}
		// A trailing line comment in the filter must not eat the closing parenthesis.
		filtered := b.browse(sess, &BrowseInput{Table: name, Filter: "id > 1000 -- the last ones", SortColumn: 1, PageRows: 500})
		if len(filtered.Result.Rows) != 200 || filtered.Result.HasMore || filtered.AppliedFilter != "id > 1000 -- the last ones" {
			t.Fatalf("filtered: %d rows, filter %q", len(filtered.Result.Rows), filtered.AppliedFilter)
		}
	})
}

func TestBrowseTableFilterCannotEndTheStatement(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		sess := b.session()
		name := b.numbers(sess, 5)
		for _, filter := range []string{
			"1=1; DROP TABLE " + b.q(name),
			"1=1) ; DELETE FROM " + b.q(name) + " WHERE (1=1",
			"1=1;",
			"id = 1; SELECT 2",
		} {
			wantCode(t, b.browseErr(sess, &BrowseInput{Table: name, Filter: filter, SortColumn: -1}), errcode.DatabaseInvalidFilter)
			_, err := b.f.svc.CountRows(t.Context(), &CountInput{SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: name, Filter: filter})
			wantCode(t, err, errcode.DatabaseInvalidFilter)
		}
		if got := b.scalar(sess, "SELECT count(*) FROM "+b.q(name)).Int; got != 5 {
			t.Fatalf("a refused filter changed the table: %d rows left", got)
		}
		// A semicolon inside a string or a comment is not a second statement.
		ok := b.browse(sess, &BrowseInput{Table: name, Filter: "name <> 'a;b' /* ; */", SortColumn: -1})
		if len(ok.Result.Rows) != 5 {
			t.Fatalf("%d rows", len(ok.Result.Rows))
		}
		wantCode(t, b.browseErr(sess, &BrowseInput{Table: name, Filter: strings.Repeat("a", MaxFilterBytes+1), SortColumn: -1}), errcode.DatabaseSQLTooLarge)
	})
}

func TestBrowseTableChecksTheSortIndexAndTheTable(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		sess := b.session()
		name := b.numbers(sess, 3)
		for _, idx := range []int{2, 99, -2} {
			wantCode(t, b.browseErr(sess, &BrowseInput{Table: name, SortColumn: idx}), errcode.InvalidArgument)
		}
		if err := b.browseErr(sess, &BrowseInput{Table: name + "_missing", SortColumn: -1}); err == nil {
			t.Fatal("a table that does not exist was browsed")
		}
		if err := b.browseErr(sess, &BrowseInput{Table: "x\" ; DROP TABLE " + name + " --", SortColumn: -1}); err == nil {
			t.Fatal("a hostile table name was browsed")
		}
		if got := b.scalar(sess, "SELECT count(*) FROM "+b.q(name)).Int; got != 3 {
			t.Fatalf("%d rows left", got)
		}
		_, err := b.f.svc.BrowseTable(t.Context(), &BrowseInput{SessionID: "nope", WorkspaceID: testWS, Schema: b.schema, Table: name, SortColumn: -1})
		wantCode(t, err, errcode.DatabaseSessionNotFound)
	})
}

func TestBrowseTableQuotesHostileNames(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		sess := b.session()
		hostile := `t"q` + "`b;--"
		col := `c"x` + "`y"
		name := b.mk(sess, hostile, b.q("id")+" int, "+b.q(col)+" int")
		b.run(sess, "INSERT INTO "+b.q(name)+" VALUES (1, 30), (2, 10), (3, 20)")
		out := b.browse(sess, &BrowseInput{Table: name, SortColumn: 1, PageRows: 10})
		if out.Result.Err != nil || len(out.Result.Rows) != 3 || out.Result.Rows[0][0].Int != 2 || out.Result.Columns[1].Name != col {
			t.Fatalf("%+v", out.Result)
		}
		n, err := b.f.svc.CountRows(t.Context(), &CountInput{SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: name, Filter: b.q(col) + " > 10"})
		if err != nil || n.Err != nil || n.Rows != 2 {
			t.Fatalf("CountRows = %+v, %v", n, err)
		}
	})
}

func TestCountRowsIsExactBesideAnOpenCursorAndReportsServerErrors(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		sess := b.session()
		name := b.numbers(sess, 1200)
		out := b.browse(sess, &BrowseInput{Table: name, SortColumn: -1, PageRows: 100})
		count := func(filter string) CountOutput {
			t.Helper()
			n, err := b.f.svc.CountRows(t.Context(), &CountInput{SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: name, Filter: filter})
			if err != nil {
				t.Fatalf("CountRows: %v", err)
			}
			return n
		}
		if n := count(""); n.Rows != 1200 || n.Err != nil {
			t.Fatalf("count = %+v", n)
		}
		if n := count("id <= 250"); n.Rows != 250 {
			t.Fatalf("filtered count = %+v", n)
		}
		if n := count("no_such_column = 1"); n.Err == nil || n.Err.Code != errcode.DatabaseQueryFailed {
			t.Fatalf("a refused count = %+v", n)
		}
		// The count ran on a connection of its own: the cursor is still open.
		next, err := b.f.svc.FetchPage(t.Context(), sess, testWS, out.QueryID, 100)
		if err != nil || len(next.Rows) != 100 || next.Rows[0][0].Int != 101 {
			t.Fatalf("FetchPage after a count: %d rows, %v", len(next.Rows), err)
		}
		b.run(sess, "SELECT 1")
	})
}

// startCount runs a count in the background and returns what it will report.
func (b *browseLive) startCount(ctx context.Context, sess, table, filter string) <-chan countOutcome {
	done := make(chan countOutcome, 1)
	b.f.opts.Go("test.count", func(context.Context) error {
		out, err := b.f.svc.CountRows(ctx, &CountInput{SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: table, Filter: filter})
		done <- countOutcome{out, err}
		return nil
	})
	return done
}

// counting says the session has a count running.
func (b *browseLive) counting(sess string) bool {
	s, ok := b.f.svc.sessions.get(sess)
	if !ok {
		return false
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.count != nil
}

type countOutcome struct {
	out CountOutput
	err error
}

func TestCountRowsCanBeCanceled(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		sess := b.session()
		name := b.numbers(sess, 3)
		sleep := "sleep(60) = 0"
		if b.pg() {
			sleep = "length(pg_sleep(60)::text) >= 0"
		}
		callCtx, cancelCall := context.WithCancel(t.Context())
		defer cancelCall()
		done := b.startCount(callCtx, sess, name, sleep)
		testutil.Poll(t, "the count to run", func() bool { return b.counting(sess) })
		_, err := b.f.svc.CountRows(t.Context(), &CountInput{SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: name})
		wantCode(t, err, errcode.DatabaseSessionBusy)
		// CancelQuery stops the session's statement, not its count.
		if ok, cancelErr := b.f.svc.CancelQuery(t.Context(), sess, testWS); cancelErr != nil || ok {
			t.Fatalf("CancelQuery = %v, %v", ok, cancelErr)
		}
		cancelCall()
		got := testutil.Await(t, done)
		// MySQL's SLEEP returns 1 when it is killed, so the count is 0 without an error.
		stopped := (got.out.Err != nil && got.out.Err.Code == errcode.Canceled) || (got.out.Err == nil && got.out.Rows == 0)
		if got.err != nil || !stopped {
			t.Fatalf("%+v, %v", got.out, got.err)
		}
		if n, err := b.f.svc.CountRows(t.Context(), &CountInput{SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: name}); err != nil || n.Rows != 3 {
			t.Fatalf("a count after the cancel = %+v, %v", n, err)
		}
	})
}

func TestBrowseTableFollowsTheProdRules(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			b := newBrowseLive(t, srv)
			sess := b.session()
			name := b.numbers(sess, 3)
			c := srv.conn()
			c.Name, c.EnvLabel = "prod-live", labelProd
			saved, err := b.f.svc.Save(t.Context(), &SaveInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(itPhrase)}})
			if err != nil {
				t.Fatal(err)
			}
			info, err := b.f.svc.OpenSession(t.Context(), saved.ID, testWS)
			if err != nil {
				t.Fatal(err)
			}
			// A browse is a read: no acknowledgement is needed, and the filter still
			// cannot carry a write.
			out := b.browse(info.ID, &BrowseInput{Table: name, SortColumn: -1})
			if len(out.Result.Rows) != 3 {
				t.Fatalf("%d rows", len(out.Result.Rows))
			}
			wantCode(t, b.browseErr(info.ID, &BrowseInput{Table: name, Filter: "1=1; DELETE FROM " + b.q(name), SortColumn: -1}), errcode.DatabaseInvalidFilter)
			if got := b.scalar(sess, "SELECT count(*) FROM "+b.q(name)).Int; got != 3 {
				t.Fatalf("%d rows left", got)
			}
		})
	}
}

func TestBrowseTableFKJumpBuildsTheFilterFromTheKey(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		sess := b.session()
		parent := b.mk(sess, "p", "code varchar(40) PRIMARY KEY, label varchar(20)")
		child := b.mk(sess, "c", "id int PRIMARY KEY, code varchar(40), CONSTRAINT "+b.q(b.prefix+"fk")+" FOREIGN KEY (code) REFERENCES "+b.q(parent)+" (code)")
		// The key holds a quote and a backslash: it must stay a value.
		hostile := `it's "x" \ ; --`
		lit := strings.ReplaceAll(strings.ReplaceAll(hostile, `\`, `\\`), "'", "''")
		if b.pg() {
			lit = strings.ReplaceAll(hostile, "'", "''")
		}
		b.run(sess, "INSERT INTO "+b.q(parent)+" VALUES ('plain', 'a'), ('"+lit+"', 'b'), ('x'' OR ''1''=''1', 'c')")
		b.run(sess, "INSERT INTO "+b.q(child)+" VALUES (1, '"+lit+"')")
		jump := func(fk, target string, v Value) (BrowseOutput, error) {
			return b.f.svc.BrowseTable(t.Context(), &BrowseInput{
				SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: target, SortColumn: -1,
				FK: &FKJump{SourceSchema: b.schema, SourceTable: child, Name: fk, Values: []Value{v}},
			})
		}
		fk := b.prefix + "fk"
		out, err := jump(fk, parent, textOf(KindText, hostile))
		if err != nil || len(out.Result.Rows) != 1 || out.Result.Rows[0][1].Text != "b" || !strings.Contains(out.AppliedFilter, "code") {
			t.Fatalf("jump = %+v, %v", out, err)
		}
		// A value that looks like SQL stays a value.
		inj, err := jump(fk, parent, textOf(KindText, "x' OR '1'='1"))
		if err != nil || len(inj.Result.Rows) != 1 || inj.Result.Rows[0][1].Text != "c" {
			t.Fatalf("injection-shaped value: %+v, %v", inj, err)
		}
		for name, tc := range map[string]struct {
			fk, target string
			v          Value
		}{
			"unknown key":   {"no_such_fk", parent, textOf(KindText, "plain")},
			"wrong target":  {fk, child, textOf(KindText, "plain")},
			"null value":    {fk, parent, Value{}},
			"cut value":     {fk, parent, Value{Kind: KindText, Text: "pl", Truncated: true}},
			"incoming side": {"", parent, textOf(KindText, "plain")},
		} {
			if _, err := jump(tc.fk, tc.target, tc.v); err == nil {
				t.Fatalf("%s: the jump was accepted", name)
			}
		}
		if _, err := b.f.svc.BrowseTable(t.Context(), &BrowseInput{
			SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: parent, SortColumn: -1,
			FK: &FKJump{SourceSchema: b.schema, SourceTable: child, Name: fk},
		}); err == nil {
			t.Fatal("a jump with no values was accepted")
		}
	})
}
