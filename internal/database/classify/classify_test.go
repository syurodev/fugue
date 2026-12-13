package classify

import (
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"
)

type kindCase struct {
	name string
	sql  string
	d    Dialect
	want Kind
}

const (
	sqlSelect1  = "SELECT 1"
	sqlSelect2  = "SELECT 2"
	sqlInsert   = "INSERT INTO t VALUES (1)"
	sqlDelete   = "DELETE FROM t"
	sqlUnclosed = "SELECT 'abc"
)

func plainCases() []kindCase {
	return []kindCase{
		{"select", sqlSelect1, Postgres, Read},
		{"lower case", "select * from t", MySQL, Read},
		{"values", "VALUES (1), (2)", Postgres, Read},
		{"table", "TABLE t", Postgres, Read},
		{"show", "SHOW search_path", Postgres, Read},
		{"describe", "DESCRIBE t", MySQL, Read},
		{"paren select", "(SELECT 1) UNION (SELECT 2)", Postgres, Read},
		{"insert", sqlInsert, Postgres, Write},
		{"update", "update t set a = 1", MySQL, Write},
		{"delete", sqlDelete, Postgres, Write},
		{"merge", "MERGE INTO t USING s ON true WHEN MATCHED THEN DELETE", Postgres, Write},
		{"replace", "REPLACE INTO t VALUES (1)", MySQL, Write},
		{"copy", "COPY t FROM '/x'", Postgres, Write},
		{"load data", "LOAD DATA INFILE '/x' INTO TABLE t", MySQL, Write},
		{"create", "CREATE VIEW v AS SELECT 1", Postgres, DDL},
		{"drop", "DROP TABLE t", MySQL, DDL},
		{"truncate", "TRUNCATE t", Postgres, DDL},
		{"grant", "GRANT ALL ON t TO u", Postgres, DDL},
		{"vacuum", "VACUUM t", Postgres, DDL},
		{"call", callP, MySQL, Unknown},
		{"do", "DO $$ BEGIN PERFORM 1; END $$", Postgres, Unknown},
		{"set", "SET ROLE admin", Postgres, Unknown},
		{"empty", "", Postgres, Unknown},
		{"only a comment", "-- nothing", Postgres, Unknown},
		{"leading garbage", "1 + 1", Postgres, Unknown},
	}
}

func cteAndLockCases() []kindCase {
	return []kindCase{
		{"cte with insert", "WITH x AS (INSERT INTO t VALUES (1) RETURNING *) SELECT * FROM x", Postgres, Write},
		{"cte with delete", "WITH x AS (DELETE FROM t RETURNING *) SELECT 1", Postgres, Write},
		{"cte with update after select", "WITH x AS (SELECT 1) UPDATE t SET a = 1", MySQL, Write},
		{"cte with merge", "WITH x AS (SELECT 1) MERGE INTO t USING x ON true WHEN MATCHED THEN DELETE", Postgres, Write},
		{"cte read", "WITH x AS (SELECT 1) SELECT * FROM x", Postgres, Read},
		{"cte without select", "WITH x AS (SELECT 1) FOO", Postgres, Read},
		{"select into", "SELECT * INTO copy FROM t", Postgres, Write},
		{"select into outfile", "SELECT 1 INTO OUTFILE '/tmp/x'", MySQL, Write},
		{"for update", "SELECT * FROM t FOR UPDATE", Postgres, Write},
		{"for no key update", "SELECT * FROM t FOR NO KEY UPDATE", Postgres, Write},
		{"for share", "SELECT * FROM t FOR SHARE", Postgres, Write},
		{"lock in share mode", "SELECT * FROM t LOCK IN SHARE MODE", MySQL, Write},
	}
}

func commentAndQuoteCases() []kindCase {
	return []kindCase{
		{"keyword in a string", "SELECT 'INTO; DELETE FROM t'", Postgres, Read},
		{"keyword in an identifier", `SELECT "into", "update" FROM t`, Postgres, Read},
		{"keyword in a backtick identifier", "SELECT `into` FROM t", MySQL, Read},
		{"update after block comment", "/* hi */ UPDATE t SET a = 1", Postgres, Write},
		{"comment between words", "SELECT 1 /* x */ INTO /* y */ t", Postgres, Write},
		{"line comment hides nothing", "SELECT 1 -- INTO\nINTO t", Postgres, Write},
		{"nested postgres comment", "SELECT 1 /* a /* b */ INTO t */", Postgres, Read},
		{"nested comment end is not a comment end in mysql", "SELECT 1 /* a /* b */ INTO t", MySQL, Write},
		{"mysql hash comment", "SELECT 1 # INTO t\n", MySQL, Read},
		{"hash is an operator in postgres", "SELECT 1 #> 2 INTO t", Postgres, Write},
		{"mysql double dash needs a space", "SELECT 1--1 INTO t", MySQL, Write},
		{"mysql double dash with space", "SELECT 1-- INTO t", MySQL, Read},
		{"mysql executable comment", "SELECT 1 /*! ; DROP TABLE t */", MySQL, Unknown},
		{"mariadb executable comment", "/*M!100100 DROP TABLE t */ SELECT 1", MySQL, Unknown},
		{"mysql executable comment alone", "/*!50000 DELETE FROM t */", MySQL, Unknown},
		{"optimizer hint is a comment", "SELECT /*+ NO_RANGE_OPTIMIZATION(t) */ 1", MySQL, Read},
		{"executable comment is plain in postgres", "SELECT /*! x */ 1", Postgres, Read},
		{"unterminated string", sqlUnclosed, Postgres, Unknown},
		{"unterminated comment", "SELECT 1 /* abc", Postgres, Unknown},
		{"unterminated dollar quote", "SELECT $$abc", Postgres, Unknown},
		{"escaped quote", "SELECT 'it''s; DELETE FROM t'", Postgres, Read},
		{"backslash quote in mysql is ambiguous with NO_BACKSLASH_ESCAPES", `SELECT 'a\'; DELETE FROM t; --'`, MySQL, Unknown},
		{"e string in postgres", `SELECT E'a\'; DELETE FROM t; --'`, Postgres, Read},
		{"dollar quote hides semicolon", "SELECT $$a; DELETE FROM t$$", Postgres, Read},
		{"tagged dollar quote", "SELECT $f$ $$; DELETE $$ $f$", Postgres, Read},
		{"dollar sign in identifier", "SELECT a$b$ FROM t", Postgres, Read},
		{"positional parameter", "SELECT $1, $2", Postgres, Read},
	}
}

// ambiguityCases are the readings a server can be switched to that a single
// tokenizer pass cannot tell apart (standard_conforming_strings off,
// NO_BACKSLASH_ESCAPES, ANSI_QUOTES) and the INTO forms of TABLE and VALUES.
func ambiguityCases() []kindCase {
	return []kindCase{
		{"pg backslash hides an INTO", `SELECT 'a\' , ' INTO TEMP x --'`, Postgres, Unknown},
		{"pg backslash hides a file read", `SELECT 'a\', pg_read_file('/etc/passwd') --'`, Postgres, Unknown},
		{"mysql no_backslash_escapes", `SELECT '\' INTO @v -- '`, MySQL, Unknown},
		{"mysql ansi_quotes", `SELECT 1 "\" INTO @v -- "`, MySQL, Unknown},
		{"mysql table into outfile", "TABLE t INTO OUTFILE '/tmp/x'", MySQL, Write},
		{"mysql values into dumpfile", "VALUES ROW('x') INTO DUMPFILE '/tmp/x'", MySQL, Write},
		{"pg table into", "TABLE t INTO u", Postgres, Write},
		{"plain table", "TABLE t", MySQL, Read},
		{"a backslash that every reading agrees on", `SELECT 'a\\b'`, Postgres, Read},
		{"double quotes that every reading agrees on", `SELECT "a b" FROM t`, MySQL, Read},
	}
}

func explainCases() []kindCase {
	return []kindCase{
		{"explain select", "EXPLAIN SELECT 1", Postgres, Read},
		{"explain analyze delete", "EXPLAIN (ANALYZE) DELETE FROM t", Postgres, Write},
		{"explain analyze update", "EXPLAIN ANALYZE UPDATE t SET a = 1", Postgres, Write},
		{"explain insert", "EXPLAIN INSERT INTO t VALUES (1)", MySQL, Write},
		{"explain format delete", "EXPLAIN FORMAT=JSON DELETE FROM t", MySQL, Write},
		{"explain table", "EXPLAIN t", MySQL, Read},
		{"explain nothing in postgres", "EXPLAIN foo", Postgres, Unknown},
		{"explain ddl", "EXPLAIN ANALYZE CREATE VIEW a AS SELECT 1", Postgres, Write},
		{"explain call", "EXPLAIN CALL p()", MySQL, Unknown},
	}
}

// DB-E05: the tables are the contract D3 reuses, so every bypass attempt we know
// of is a row.
func TestClassifyTable(t *testing.T) {
	t.Parallel()
	for _, set := range [][]kindCase{plainCases(), cteAndLockCases(), commentAndQuoteCases(), ambiguityCases(), explainCases()} {
		for _, tc := range set {
			t.Run(tc.name, func(t *testing.T) {
				t.Parallel()
				if got := Classify(tc.sql, tc.d); got != tc.want {
					t.Fatalf("Classify(%q) = %s, want %s", tc.sql, got, tc.want)
				}
			})
		}
	}
}

func TestSplit(t *testing.T) {
	t.Parallel()
	type want struct {
		text string
		kind Kind
	}
	cases := []struct {
		name string
		sql  string
		d    Dialect
		want []want
	}{
		{"two statements", "SELECT 1; DELETE FROM t;", Postgres, []want{{sqlSelect1, Read}, {sqlDelete, Write}}},
		{"semicolon in a string", "SELECT ';'; SELECT 2", Postgres, []want{{"SELECT ';'", Read}, {sqlSelect2, Read}}},
		{"semicolon in a comment", "SELECT 1 -- ;\n; SELECT 2", Postgres, []want{{"SELECT 1 -- ;", Read}, {sqlSelect2, Read}}},
		{"semicolon in dollar quote", "SELECT $$;$$; SELECT 2", Postgres, []want{{"SELECT $$;$$", Read}, {sqlSelect2, Read}}},
		{"empty statements vanish", ";;  ; /* x */ ;", Postgres, nil},
		{"comment kept with its statement", "-- hi\nSELECT 1", Postgres, []want{{"-- hi\nSELECT 1", Read}}},
		{"hidden second statement", "SELECT 1; /* a */ DROP TABLE t", Postgres, []want{{sqlSelect1, Read}, {"/* a */ DROP TABLE t", DDL}}},
		{"backslash is ambiguous in postgres", `SELECT 'a\'; DELETE FROM t`, Postgres, []want{{`SELECT 'a\'`, Unknown}, {sqlDelete, Unknown}}},
		{"smuggled after a comment", "SELECT 1 /* ; */; DROP TABLE t", MySQL, []want{{"SELECT 1 /* ; */", Read}, {"DROP TABLE t", DDL}}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			var got []want
			for _, st := range Split(tc.sql, tc.d) {
				got = append(got, want{st.Text, st.Kind})
				if tc.sql[st.Start:st.End] != st.Text {
					t.Fatalf("offsets %d..%d do not give %q", st.Start, st.End, st.Text)
				}
			}
			if diff := cmp.Diff(tc.want, got, cmp.AllowUnexported(want{})); diff != "" {
				t.Fatalf("(-want +got):\n%s", diff)
			}
		})
	}
}

func TestClassifySeveralIsUnknown(t *testing.T) {
	t.Parallel()
	if got := Classify("SELECT 1; SELECT 2", Postgres); got != Unknown {
		t.Fatalf("two statements = %s, want unknown", got)
	}
}

func TestWarnings(t *testing.T) {
	t.Parallel()
	cases := []struct {
		sql  string
		want []Warning
	}{
		{"UPDATE t SET a = 1", []Warning{WarnNoWhere}},
		{sqlDelete, []Warning{WarnNoWhere}},
		{"DELETE FROM t WHERE a = 1", nil},
		{"UPDATE t SET a = (SELECT b FROM u WHERE u.id = 1)", []Warning{WarnNoWhere}},
		{"WITH x AS (SELECT 1 WHERE true) DELETE FROM t", []Warning{WarnNoWhere}},
		{"WITH x AS (SELECT 1) DELETE FROM t WHERE a IN (SELECT * FROM x)", nil},
		{"SELECT * FROM t", nil},
		{sqlInsert, nil},
		{"update t set a = 1 where true", nil},
		{"SELECT * FROM t FOR UPDATE", nil},
		{"SELECT * FROM t FOR NO KEY UPDATE", nil},
		{"INSERT INTO t VALUES (1) ON DUPLICATE KEY UPDATE a = 2", nil},
		{"INSERT INTO t VALUES (1) ON CONFLICT DO UPDATE SET a = 2", nil},
	}
	for _, tc := range cases {
		st := Split(tc.sql, Postgres)
		if len(st) != 1 {
			t.Fatalf("%q split into %d", tc.sql, len(st))
		}
		if diff := cmp.Diff(tc.want, st[0].Warnings); diff != "" {
			t.Errorf("%q warnings (-want +got):\n%s", tc.sql, diff)
		}
	}
}

func TestMutating(t *testing.T) {
	t.Parallel()
	cases := []struct {
		sql  string
		d    Dialect
		want bool
	}{
		{sqlSelect1, MySQL, false},
		{"BEGIN", MySQL, false},
		{"COMMIT", MySQL, false},
		{"rollback", MySQL, false},
		{"START TRANSACTION", MySQL, false},
		{"SAVEPOINT a", Postgres, false},
		{"RELEASE a", MySQL, false},
		{"USE db", MySQL, false},
		{"SET search_path = x", Postgres, false},
		{"RESET ALL", Postgres, false},
		{"SET x = 1", MySQL, false},
		{"SET @a = 1, NAMES utf8mb4", MySQL, true},
		{"SET NAMES latin1", MySQL, true},
		{"SET CHARACTER SET sjis", MySQL, true},
		{"SET CHARSET sjis", MySQL, true},
		{"SET character_set_client = latin1", MySQL, true},
		{"SET @@session.character_set_client = 'latin1'", MySQL, true},
		{"SET SESSION sql_mode = ''", MySQL, true},
		{"SET @@sql_mode = ''", MySQL, true},
		{"SET @a = 1, @@SESSION.sql_mode = ''", MySQL, true},
		{"SET `sql_mode` = ''", MySQL, true},
		{"SET @a = 1, `character_set_client` = 'latin1'", MySQL, true},
		{"SET STATEMENT max_statement_time = 1 FOR INSERT INTO t VALUES (1)", MySQL, true},
		{"SET autocommit = 0, @a = 1", MySQL, false},
		{sqlInsert, MySQL, true},
		{"CREATE VIEW v AS SELECT 1", MySQL, true},
		{callP, MySQL, true},
		{"SELECT 1 INTO t", MySQL, true},
		{"/*! SET x */ SET y", MySQL, true},
		// server-wide statements are never exempt
		{"SET GLOBAL max_connections = 1", MySQL, true},
		{"SET PERSIST max_connections = 1", MySQL, true},
		{"SET PERSIST_ONLY a = 1", MySQL, true},
		{"SET @@global.sql_mode = ''", MySQL, true},
		{"SET PASSWORD = 'x'", MySQL, true},
		{"SET PASSWORD FOR u = 'x'", MySQL, true},
		{"SET DEFAULT ROLE ALL TO u", MySQL, true},
		{"SET RESOURCE GROUP g", MySQL, true},
		{"RESET MASTER", MySQL, true},
		{"RESET REPLICA", MySQL, true},
		{"START REPLICA", MySQL, true},
		{"START SLAVE", MySQL, true},
		{"START GROUP_REPLICATION", MySQL, true},
		{"COMMIT PREPARED 'x'", Postgres, true},
		{"ROLLBACK PREPARED 'x'", Postgres, true},
		{"START something", Postgres, true},
	}
	for _, tc := range cases {
		st := Split(tc.sql, tc.d)
		if got := st[0].Mutating(); got != tc.want {
			t.Errorf("Mutating(%q) = %v, want %v", tc.sql, got, tc.want)
		}
	}
}

// FUG-310: a distrusted statement is unknown and mutating, whatever it looked
// like, and only an unknown statement that is not session-scoped alters the session.
func TestDistrust(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		sql    string
		alters bool
	}{
		{"SELECT 1", false},
		{"SET @a = 1", false},
		{"SET NAMES latin1", true},
		{callP, true},
	} {
		st := Split(tc.sql, MySQL)[0]
		if got := st.AltersSession(); got != tc.alters {
			t.Errorf("AltersSession(%q) = %v, want %v", tc.sql, got, tc.alters)
		}
		st.Distrust()
		if st.Kind != Unknown || !st.Mutating() || !st.AltersSession() {
			t.Errorf("Distrust(%q) left %+v", tc.sql, st)
		}
	}
}

func TestSplitInvariants(t *testing.T) {
	t.Parallel()
	checkInvariants(t, "SELECT 1; "+strings.Repeat("x;", 100), Postgres)
}

func checkInvariants(t *testing.T, sql string, d Dialect) {
	t.Helper()
	prev := 0
	for _, st := range Split(sql, d) {
		if st.Start < prev || st.End < st.Start || st.End > len(sql) {
			t.Fatalf("bad offsets %d..%d (previous end %d) for %q", st.Start, st.End, prev, sql)
		}
		if st.Text != sql[st.Start:st.End] {
			t.Fatalf("text %q does not match offsets of %q", st.Text, sql)
		}
		if strings.ContainsRune(st.Text, ';') && st.Kind == Read && d == Postgres && !strings.ContainsAny(st.Text, "'\"$-/") {
			t.Fatalf("a bare semicolon survived inside %q", st.Text)
		}
		prev = st.End
	}
}

func FuzzSplit(f *testing.F) {
	for _, seed := range []string{"SELECT 1; DROP t", "/* /* */ */ x", "$a$ ; $a$", "'a\\'' ; \"x\"", "/*! x */", "-- x\n#y", "E'\\''", "WITH a AS (DELETE FROM t) SELECT 1"} {
		f.Add(seed)
	}
	f.Fuzz(func(t *testing.T, sql string) {
		checkInvariants(t, sql, Postgres)
		checkInvariants(t, sql, MySQL)
		Classify(sql, Postgres)
	})
}

const callP = "CALL p()"
