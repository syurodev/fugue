package database

import (
	"bytes"
	"io"
	"testing"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/testutil"
)

// checkPgAmbiguity: with standard_conforming_strings off the statement writes a
// table on the server, and the classifier calls it unknown.
func (l *live) checkPgAmbiguity() {
	l.t.Helper()
	sess := l.session()
	sql := `SELECT 'a\' , ' INTO TEMP it_amb --'`
	l.run(sess, "SET standard_conforming_strings = off")
	l.run(sess, sql)
	if l.count(sess, "it_amb") != 1 {
		l.t.Fatal("the statement did not write on the server")
	}
	if got := classify.Classify(sql, classify.Postgres); got != classify.Unknown {
		l.t.Fatalf("classified %s", got)
	}
}

// checkMyAmbiguity does the same for NO_BACKSLASH_ESCAPES and ANSI_QUOTES, with
// a user variable as the effect.
func (l *live) checkMyAmbiguity() {
	l.t.Helper()
	sess := l.session()
	slash, quotes := "SELECT '\\' INTO @v -- ", `SELECT 1 "\" INTO @v -- "`
	l.run(sess, "SET sql_mode = 'NO_BACKSLASH_ESCAPES'")
	l.run(sess, slash)
	if l.scalar(sess, "SELECT @v").Text != `\` {
		l.t.Fatal("the NO_BACKSLASH_ESCAPES statement did not write")
	}
	l.run(sess, "SET sql_mode = 'ANSI_QUOTES'")
	l.run(sess, quotes)
	if l.scalar(sess, "SELECT @v").Int != 1 {
		l.t.Fatal("the ANSI_QUOTES statement did not write")
	}
	for _, sql := range []string{slash, quotes} {
		if got := classify.Classify(sql, classify.MySQL); got != classify.Unknown {
			l.t.Fatalf("classified %q as %s", sql, got)
		}
	}
}

// The statements below are what the classifier used to call read: with the server
// switched to another reading of its quotes, they do write. Each is shown to do
// so here (safely: a temp table or a user variable) and to be unknown now.
func TestLiveQuoteAmbiguityIsUnknownAndReallyWrites(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			if l.pg() {
				l.checkPgAmbiguity()
				return
			}
			l.checkMyAmbiguity()
		})
	}
}

// MySQL's autocommit off means a transaction is open, even though no statement
// said BEGIN.
func TestLiveMySQLAutocommitReportsATransaction(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EngineMySQL {
			continue
		}
		t.Run("autocommit", func(t *testing.T) {
			t.Parallel()
			l := newLive(t, srv)
			sess := l.session()
			l.run(sess, "SET autocommit = 0")
			if !l.txState(sess).Open {
				t.Fatal("autocommit 0 is not reported as a transaction")
			}
			l.run(sess, "SET autocommit = 1")
			if l.txState(sess).Open {
				t.Fatal("autocommit 1 with no transaction is reported as open")
			}
			l.run(sess, "BEGIN")
			if !l.txState(sess).Open {
				t.Fatal("BEGIN is not reported")
			}
		})
	}
}

// checkKillIdentity makes the session believe it is on another server than its
// side connections reach, and cancels a long statement.
func (l *live) checkKillIdentity() {
	l.t.Helper()
	sess := l.session()
	s, ok := l.f.svc.sessions.get(sess)
	if !ok {
		l.t.Fatal("no session")
	}
	link, ok := s.conn.(*myLink)
	if !ok || link.ident == "" {
		l.t.Fatalf("connection %T has no server identity", s.conn)
	}
	link.ident = "another-server"
	done := l.f.runAsync(sess, "SELECT sleep(60)")
	l.waitRunning(sess)
	if cancelled, err := l.f.svc.CancelQuery(l.t.Context(), sess, testWS); err != nil || !cancelled {
		l.t.Fatalf("CancelQuery = %v, %v", cancelled, err)
	}
	got := testutil.Await(l.t, done)
	if got.err != nil || got.out.Results[0].Err == nil {
		l.t.Fatalf("the statement ended as %+v, %v; the context should have failed it", got.out.Results, got.err)
	}
}

// A KILL is sent only to the server that holds the statement: when the side
// connection's server is not the session's, the statement's context ends instead
// and nothing is killed.
func TestLiveMySQLKillChecksTheServerIdentity(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EngineMySQL {
			continue
		}
		t.Run("identity", func(t *testing.T) {
			t.Parallel()
			newLive(t, srv).checkKillIdentity()
		})
	}
}

// A server message past the limit ends the connection instead of being buffered.
func TestPostgresRefusesAnOversizedServerMessage(t *testing.T) {
	t.Parallel()
	cfg, err := pgConfig(&Spec{})
	if err != nil {
		t.Fatal(err)
	}
	// A DataRow whose body is declared as 300 MiB.
	header := []byte{'D', 0x12, 0xC0, 0x00, 0x04}
	fe := cfg.ConnConfig.BuildFrontend(bytes.NewReader(header), io.Discard)
	if _, err := fe.Receive(); err == nil {
		t.Fatal("a 300 MiB message was accepted")
	}
}
