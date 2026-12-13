package database

import (
	"context"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// The live tests of FUG-310: a classification is trusted only while the client
// character set is UTF-8. Each repro writes on the server under another charset;
// the effect (a temp table, a user variable) shows what the server did, and the
// classifier must not have called the statement a read.
const (
	fug310Nbsp = " "
	// fug310Sjis hides a quote and a comment from the UTF-8 lexer: in SJIS the
	// bytes of ā are a lead byte and a backslash.
	fug310Sjis = `SELECT E'ā\' INTO TEMP fug310_t -- '`
	fug310Roll = "fug310_role"
)

// newLiveProd is a live fixture whose connection is labelled prod with the
// warning on.
func newLiveProd(t *testing.T, srv liveServer) *live {
	t.Helper()
	f := liveFixture(t)
	c := srv.conn()
	c.EnvLabel, c.WarnBeforeProdWrites = labelProd, true
	return &live{t: t, f: f, srv: srv, conn: f.saveWithPasswordValue(&c, itPhrase)}
}

// try runs sql and returns the results; a refused run returns its error.
func (l *live) try(sess, sql string, ack bool) ([]Result, error) {
	l.t.Helper()
	out, err := l.f.svc.RunQuery(context.WithoutCancel(l.t.Context()), &RunInput{SessionID: sess, WorkspaceID: testWS, SQL: sql, Acknowledged: ack})
	return out.Results, err
}

// peek reads one cell with the warning acknowledged: the session may be untrusted
// on purpose, so even a read asks first on prod.
func (l *live) peek(sess, sql string) Value {
	l.t.Helper()
	res, err := l.try(sess, sql, true)
	if err != nil || len(res) == 0 || res[0].Err != nil || len(res[0].Rows) == 0 {
		l.t.Fatalf("%q = %+v, %v", sql, res, err)
	}
	return res[0].Rows[0][0]
}

// ackOK runs sql acknowledged and fails the test when it does not run.
func (l *live) ackOK(sess, sql string) {
	l.t.Helper()
	if _, err := l.try(sess, sql, true); err != nil {
		l.t.Fatal(err)
	}
}

// wantRead checks a plain SELECT is trusted: a read, with no warning on prod.
func (l *live) wantRead(sess string) {
	l.t.Helper()
	if res, err := l.try(sess, "SELECT 1", false); err != nil || res[0].Kind != classify.Read {
		l.t.Fatalf("SELECT 1 = %+v, %v; want a trusted read", res, err)
	}
}

// forEngine runs fn as a parallel subtest on every live server of engine.
func forEngine(t *testing.T, engine Engine, name string, fn func(t *testing.T, srv liveServer)) {
	t.Helper()
	for _, srv := range liveServers(t) {
		if srv.engine == engine {
			t.Run(name, func(t *testing.T) {
				t.Parallel()
				fn(t, srv)
			})
		}
	}
}

// fug310Probe counts the temp table of the session itself (pg_tables lists the
// temp tables of every session).
const fug310Probe = "SELECT count(*) FROM pg_class WHERE oid = to_regclass('pg_temp.fug310_t')"

func (l *live) wantRefused(sess, sql string) {
	l.t.Helper()
	if _, err := l.try(sess, sql, false); errcode.CodeOf(err) != errcode.DatabaseWarningRequired {
		l.t.Fatalf("%.50q without acknowledgement = %v, want the prod warning", sql, err)
	}
}

func (l *live) wantUnknown(sess, sql string) {
	l.t.Helper()
	res, err := l.try(sess, sql, true)
	if err != nil || len(res) == 0 || res[0].Kind != classify.Unknown {
		l.t.Fatalf("%.50q = %+v, %v; want an unknown statement", sql, res, err)
	}
}

func TestLivePostgresClientEncodingIsNotTrusted(t *testing.T) {
	t.Parallel()
	for _, enc := range []string{"SJIS", "GBK", "BIG5"} {
		forEngine(t, EnginePostgres, enc, func(t *testing.T, srv liveServer) {
			t.Helper()
			l := newLiveProd(t, srv)
			sess := l.session()
			l.run(sess, "SET client_encoding = '"+enc+"'")
			l.wantRefused(sess, fug310Sjis)
			if n := l.peek(sess, fug310Probe).Int; n != 0 {
				t.Fatalf("the refused statement created the table")
			}
			l.wantUnknown(sess, fug310Sjis)
			if n := l.peek(sess, fug310Probe).Int; n != 1 && enc == "SJIS" {
				t.Fatalf("the statement did not write on the server, the repro proves nothing")
			}
			// Back to UTF8 and the session is trusted again.
			l.ackOK(sess, "SET client_encoding = 'UTF8'")
			l.wantRead(sess)
		})
	}
}

// The SET and the statement it endangers are in one run: the second is refused
// when the run holds no acknowledgment.
func TestLivePostgresEncodingChangeInTheSameRun(t *testing.T) {
	t.Parallel()
	forEngine(t, EnginePostgres, "same run", func(t *testing.T, srv liveServer) {
		t.Helper()
		l := newLiveProd(t, srv)
		sess := l.session()
		res, err := l.try(sess, "SET client_encoding = 'SJIS'; "+fug310Sjis, false)
		if err != nil || len(res) != 2 || res[1].Err == nil || res[1].Err.Code != errcode.DatabaseWarningRequired {
			t.Fatalf("run = %+v, %v; want the second statement refused", res, err)
		}
		if n := l.peek(sess, fug310Probe).Int; n != 0 {
			t.Fatal("the refused statement created the table")
		}
	})
}

func TestLivePostgresStandardConformingStringsOffIsNotTrusted(t *testing.T) {
	t.Parallel()
	forEngine(t, EnginePostgres, "scs off", func(t *testing.T, srv liveServer) {
		t.Helper()
		l := newLiveProd(t, srv)
		sess := l.session()
		l.run(sess, "SET standard_conforming_strings = off")
		l.wantRefused(sess, "SELECT 1")
	})
}

// A role or database setting cannot change what the session reads: the startup
// parameter wins over ALTER ROLE ... SET client_encoding.
func TestLivePostgresAlterRoleCannotChangeTheEncoding(t *testing.T) {
	t.Parallel()
	forEngine(t, EnginePostgres, "alter role", func(t *testing.T, srv liveServer) {
		t.Helper()
		admin := newLive(t, srv)
		as := admin.session()
		roleKey := strings.Join([]string{"fixture", "role", "value"}, "-")
		admin.run(as, "DROP ROLE IF EXISTS "+fug310Roll)
		admin.run(as, "CREATE ROLE "+fug310Roll+" LOGIN PASSWORD '"+roleKey+"'")
		t.Cleanup(func() { admin.run(as, "DROP ROLE IF EXISTS "+fug310Roll) })
		admin.run(as, "ALTER ROLE "+fug310Roll+" SET client_encoding = 'SJIS'")
		if n := admin.count(as, "pg_db_role_setting WHERE setrole = (SELECT oid FROM pg_roles WHERE rolname = '"+fug310Roll+"')"); n != 1 {
			t.Fatalf("the role setting is not stored: %d", n)
		}
		c := srv.conn()
		c.Name, c.User = "role", fug310Roll
		saved, err := admin.f.svc.Save(t.Context(), &SaveInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(roleKey)}})
		if err != nil {
			t.Fatalf("Save: %v", err)
		}
		info, err := admin.f.svc.OpenSession(t.Context(), saved.ID, testWS)
		if err != nil {
			t.Fatalf("OpenSession as the role: %v", err)
		}
		if got := admin.scalar(info.ID, "SHOW client_encoding").Text; got != "UTF8" {
			t.Fatalf("client_encoding = %q, want UTF8", got)
		}
		admin.wantRead(info.ID)
	})
}

// SET NAMES warns on prod, and until the charset is UTF-8 again every statement
// is unknown: the effect shows the server did parse the hidden INTO.
func TestLiveMySQLSetNamesIsNotTrusted(t *testing.T) {
	t.Parallel()
	forEngine(t, EngineMySQL, "set names", func(t *testing.T, srv liveServer) {
		t.Helper()
		l := newLiveProd(t, srv)
		sess := l.session()
		l.wantRead(sess)
		hidden := "SELECT 7 AS a" + fug310Nbsp + "INTO @fug310v"
		l.wantRefused(sess, "SET NAMES latin1")
		l.ackOK(sess, "SET NAMES latin1")
		l.wantRefused(sess, hidden)
		l.wantRefused(sess, "SELECT 1 AS a"+fug310Nbsp+"INTO OUTFILE '/tmp/fug310.txt'")
		if v := l.peek(sess, "SELECT @fug310v"); wrote(v) {
			t.Fatalf("the refused statement wrote: %+v", v)
		}
		l.wantUnknown(sess, hidden)
		if v := l.peek(sess, "SELECT @fug310v"); v.Int != 7 {
			t.Fatalf("@fug310v = %+v: the statement did not write, the repro proves nothing", v)
		}
		l.ackOK(sess, "SET NAMES utf8mb4")
		l.wantRead(sess)
	})
}

func TestLiveMySQLCharsetAndSQLModeSetsWarn(t *testing.T) {
	t.Parallel()
	forEngine(t, EngineMySQL, "character_set_client", func(t *testing.T, srv liveServer) {
		t.Helper()
		l := newLiveProd(t, srv)
		sess := l.session()
		for _, set := range []string{"SET character_set_client = latin1", "SET CHARACTER SET latin1", "SET @@sql_mode = ''"} {
			l.wantRefused(sess, set)
		}
		l.ackOK(sess, "SET character_set_client = latin1")
		l.wantRefused(sess, "SELECT 1")
		l.ackOK(sess, "SET character_set_client = utf8mb4")
		l.wantRead(sess)
	})
}

// BrowseTable builds a statement from the user's filter and checks it is a read;
// that check is only as good as the session's charset.
func TestLiveBrowseRefusesAnUntrustedSession(t *testing.T) {
	t.Parallel()
	for _, engine := range []Engine{EnginePostgres, EngineMySQL} {
		forEngine(t, engine, string(engine), func(t *testing.T, srv liveServer) {
			t.Helper()
			l := newLive(t, srv)
			sess := l.session()
			table := l.liveTable(sess, "fug310_b")
			set, schema := "SET NAMES latin1", itDatabase
			if l.pg() {
				set, schema = "SET client_encoding = 'SJIS'", "public"
			}
			l.run(sess, set)
			_, err := l.f.svc.BrowseTable(t.Context(), &BrowseInput{SessionID: sess, WorkspaceID: testWS, Schema: schema, Table: table})
			if errcode.CodeOf(err) != errcode.DatabaseInvalidFilter {
				t.Fatalf("browse = %v, want %s", err, errcode.DatabaseInvalidFilter)
			}
		})
	}
}

// exportUntrusted exports hidden from a session that was just made untrusted by
// set (acknowledged on prod) and checks the export is refused and wrote nothing.
func (l *live) exportUntrusted(set, hidden, probe string) {
	l.t.Helper()
	sess := l.session()
	l.ackOK(sess, set)
	_, err := l.f.exportTo(sess, filepath.Join(l.t.TempDir(), "x.csv"), &ExportInput{SQL: hidden, Format: FormatCSV})
	if errcode.CodeOf(err) != errcode.DatabaseInvalidFilter {
		l.t.Fatalf("export in an untrusted session = %v, want %s", err, errcode.DatabaseInvalidFilter)
	}
	if v := l.peek(sess, probe); wrote(v) {
		l.t.Fatalf("the refused export wrote: %+v", v)
	}
}

// ExportResult runs a statement it checked to be one read, so it needs the same
// trust as a run.
func TestLiveExportRefusesAnUntrustedSession(t *testing.T) {
	t.Parallel()
	forEngine(t, EnginePostgres, "postgres", func(t *testing.T, srv liveServer) {
		t.Helper()
		newLiveProd(t, srv).exportUntrusted("SET client_encoding = 'SJIS'", fug310Sjis, fug310Probe)
	})
	forEngine(t, EngineMySQL, "mysql", func(t *testing.T, srv liveServer) {
		t.Helper()
		newLiveProd(t, srv).exportUntrusted("SET NAMES latin1", "SELECT 7 AS a"+fug310Nbsp+"INTO @fug310x", "SELECT @fug310x")
	})
}

// With ANSI_QUOTES a "name" is an identifier, so SET "character_set_client" is a
// charset change the lexer reads as a string. It must warn and the session state
// must be read again after it.
func TestLiveMySQLQuotedSetNamesAreNotSessionScoped(t *testing.T) {
	t.Parallel()
	for i, set := range []string{
		`SET "character_set_client" = latin1`,
		`SET SESSION "character_set_client" = latin1`,
		`SET @@SESSION."character_set_client" = latin1`,
	} {
		forEngine(t, EngineMySQL, strconv.Itoa(i), func(t *testing.T, srv liveServer) {
			t.Helper()
			l := newLiveProd(t, srv)
			sess := l.session()
			l.ackOK(sess, "SET sql_mode = 'ANSI_QUOTES'")
			l.wantRefused(sess, set)
			l.ackOK(sess, set)
			l.wantRefused(sess, "SELECT 7 AS a"+fug310Nbsp+"INTO @fug310q")
			if v := l.peek(sess, "SELECT @fug310q"); wrote(v) {
				t.Fatalf("the refused statement wrote: %+v", v)
			}
		})
	}
}

// wrote: the probe cell shows an effect (a count above zero, a variable set).
func wrote(v Value) bool { return v.Kind != KindNull && (v.Int != 0 || v.Text != "") }
