package database

import (
	"context"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
)

// The security review of the table workbench (FUG-292): the count slots that keep a
// canceling connection available, the literals of a foreign key jump, and the
// filters that are one statement but not a read.

func (b *browseLive) sleepFilter() string {
	if b.pg() {
		return "length(pg_sleep(60)::text) >= 0"
	}
	return "sleep(60) = 0"
}

// takeCountSlots starts a count that runs long on each of a connection's count slots, the first on sess.
func (b *browseLive) takeCountSlots(sess, table string) ([]<-chan countOutcome, context.CancelFunc) {
	b.t.Helper()
	ctx, stop := context.WithCancel(b.t.Context())
	running := make([]<-chan countOutcome, 0, MaxCountsPerConnection)
	for i := range MaxCountsPerConnection {
		s := sess
		if i > 0 {
			s = b.session()
		}
		running = append(running, b.startCount(ctx, s, table, b.sleepFilter()))
		testutil.Poll(b.t, "the count to run", func() bool { return b.counting(s) })
	}
	return running, stop
}

// A connection's counts are capped, and the pool keeps a connection for the KILL of a
// statement: cancel stays quick with every count slot taken, and sessions still open.
func TestCountRowsAreCappedAndCancelStaysQuick(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		first := b.session()
		table := b.numbers(first, 3)
		running, stop := b.takeCountSlots(first, table)
		defer stop()
		// The next count is refused at once, whichever session asks.
		extra := b.session()
		_, err := b.f.svc.CountRows(t.Context(), &CountInput{SessionID: extra, WorkspaceID: testWS, Schema: b.schema, Table: table})
		wantCode(t, err, errcode.DatabaseSessionBusy)
		// A statement that runs long on another session is canceled in well under a second, and the session works afterwards.
		sleep := "SELECT sleep(30)"
		if b.pg() {
			sleep = "SELECT pg_sleep(30)"
		}
		done := b.f.runAsync(extra, sleep)
		b.waitRunning(extra)
		if ok, cancelErr := b.f.svc.CancelQuery(t.Context(), extra, testWS); cancelErr != nil || !ok {
			t.Fatalf("CancelQuery = %v, %v", ok, cancelErr)
		}
		testutil.Await(t, done)
		// With no connection left for the KILL, the cancel falls back to dropping the session's connection after seconds, and the session is
		// gone: a session that still works proves the statement was stopped on the server, through a connection the pool kept free.
		if b.scalar(extra, sqlSelect1).Int != 1 {
			t.Fatal("the session does not work after the cancel")
		}
		if _, err = b.f.svc.OpenSession(t.Context(), b.conn.ID, testWS); err != nil {
			t.Fatalf("OpenSession while counts run: %v", err)
		}
		stop()
		for _, c := range running {
			testutil.Await(t, c)
		}
		// Every slot is given back.
		if n, countErr := b.f.svc.CountRows(t.Context(), &CountInput{SessionID: extra, WorkspaceID: testWS, Schema: b.schema, Table: table}); countErr != nil || n.Rows != 3 {
			t.Fatalf("a count after the others ended = %+v, %v", n, countErr)
		}
	})
}

// Closing a session cancels the count it started.
func TestClosingASessionCancelsItsCount(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		// The table and its cleanup live on another session: this one is closed.
		table := b.numbers(b.session(), 3)
		sess := b.session()
		done := b.startCount(context.WithoutCancel(t.Context()), sess, table, b.sleepFilter())
		testutil.Poll(t, "the count to run", func() bool { return b.counting(sess) })
		if err := b.f.svc.CloseSession(t.Context(), sess, testWS); err != nil {
			t.Fatal(err)
		}
		got := testutil.Await(t, done)
		stopped := (got.out.Err != nil && got.out.Err.Code == errcode.Canceled) || (got.out.Err == nil && got.out.Rows == 0)
		if !stopped {
			t.Fatalf("the count was not stopped: %+v, %v", got.out, got.err)
		}
	})
}

// A filter that is one statement but not a read is refused: the built statement is checked, not only the filter.
func TestBrowseTableRefusesAFilterThatMakesTheStatementNotARead(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		sess := b.session()
		name := b.numbers(sess, 3)
		filters := []string{"1=1) FOR UPDATE --"}
		if !b.pg() {
			filters = append(filters, "1=1) INTO OUTFILE '/tmp/fug292_out' --", "1=1) INTO DUMPFILE '/tmp/fug292_out' --")
		}
		for _, f := range filters {
			wantCode(t, b.browseErr(sess, &BrowseInput{Table: name, Filter: f, SortColumn: -1}), errcode.DatabaseInvalidFilter)
		}
	})
}

// fkSetup makes a parent and a child with a foreign key on a text column and returns their names and the key's.
func (b *browseLive) fkSetup(sess string) (parent, child, fk string) {
	parent = b.mk(sess, "p", "code varchar(40) PRIMARY KEY, label varchar(20)")
	fk = b.prefix + "fk"
	child = b.mk(sess, "c", "id int PRIMARY KEY, code varchar(40), CONSTRAINT "+b.q(fk)+" FOREIGN KEY (code) REFERENCES "+b.q(parent)+" (code)")
	return parent, child, fk
}

func (b *browseLive) jump(sess, source, target, fk string, v Value) error {
	_, err := b.f.svc.BrowseTable(b.t.Context(), &BrowseInput{
		SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: target, SortColumn: -1,
		FK: &FKJump{SourceSchema: b.schema, SourceTable: source, Name: fk, Values: []Value{v}},
	})
	return err
}

func TestBrowseTableFKJumpRefusesBinaryThatIsNotHexAndKeysThatLeadElsewhere(t *testing.T) {
	t.Parallel()
	eachServer(t, func(b *browseLive) {
		t := b.t
		sess := b.session()
		parent, child, fk := b.fkSetup(sess)
		hostile := Value{Kind: KindBinary, Text: "01' OR '1'='1", Len: 8}
		wantCode(t, b.jump(sess, child, parent, fk, hostile), errcode.InvalidArgument)
		// A binary key cut at the preview is refused too.
		wantCode(t, b.jump(sess, child, parent, fk, Value{Kind: KindBinary, Text: "00", Len: BinaryPreviewBytes + 1}), errcode.InvalidArgument)
		// The key is looked up on the table that holds it: the referenced table does not hold it.
		wantCode(t, b.jump(sess, parent, parent, fk, textOf(KindText, "x")), errcode.InvalidArgument)
		// Hex is accepted as a literal.
		if err := b.jump(sess, child, parent, fk, Value{Kind: KindBinary, Text: "0a0b", Len: 2}); err != nil && errcode.CodeOf(err) == errcode.InvalidArgument {
			t.Fatalf("valid hex was refused: %v", err)
		}
	})
}

// With NO_BACKSLASH_ESCAPES a backslash is an ordinary character: the literal of a jump must not double it, and the answer tells the
// client, which writes literals of its own for a copied INSERT.
func TestBrowseTableFKJumpFollowsNoBackslashEscapes(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EngineMySQL {
			continue
		}
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			b := newBrowseLive(t, srv)
			sess := b.session()
			parent, child, fk := b.fkSetup(sess)
			b.run(sess, "SET sql_mode = 'NO_BACKSLASH_ESCAPES'")
			b.run(sess, "INSERT INTO "+b.q(parent)+" VALUES ('a\\b', 'one'), ('a\\\\b', 'two')")
			b.run(sess, "INSERT INTO "+b.q(child)+" VALUES (1, 'a\\b')")
			out, err := b.f.svc.BrowseTable(t.Context(), &BrowseInput{
				SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: parent, SortColumn: -1,
				FK: &FKJump{SourceSchema: b.schema, SourceTable: child, Name: fk, Values: []Value{textOf(KindText, "a\\b")}},
			})
			if err != nil || !out.NoBackslashEscapes || len(out.Result.Rows) != 1 || out.Result.Rows[0][1].Text != "one" {
				t.Fatalf("jump = %+v, %v", out, err)
			}
			if !strings.Contains(out.AppliedFilter, "'a\\b'") {
				t.Fatalf("the literal was escaped for another mode: %s", out.AppliedFilter)
			}
			b.run(sess, "SET sql_mode = ''")
			plain, err := b.f.svc.BrowseTable(t.Context(), &BrowseInput{SessionID: sess, WorkspaceID: testWS, Schema: b.schema, Table: parent, SortColumn: -1})
			if err != nil || plain.NoBackslashEscapes {
				t.Fatalf("browse after the mode ended = %+v, %v", plain, err)
			}
		})
	}
}
