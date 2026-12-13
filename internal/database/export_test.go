package database

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func exportRows(vals ...[]Value) *fakeScript {
	return &fakeScript{cols: []ResultColumn{{Name: "id"}, {Name: colNote}}, rows: vals}
}

const testOwner = "conn-1"

// exportTo registers a grant for path the way the main process does and spends
// it in an export on the same connection.
func (f *fixture) exportTo(sessID, path string, in *ExportInput) (ExportOutput, error) {
	f.t.Helper()
	g, err := f.svc.RegisterExportGrant(f.t.Context(), &ExportGrantInput{SessionID: sessID, WorkspaceID: testWS, Owner: testOwner, Path: path, OverwriteAllowed: in.Overwrite})
	if err != nil {
		return ExportOutput{}, err
	}
	in.SessionID, in.WorkspaceID, in.GrantToken, in.Owner = sessID, testWS, g.Token, testOwner
	return f.svc.ExportResult(f.t.Context(), in)
}

func readFile(t *testing.T, path string) string {
	t.Helper()
	b, err := os.ReadFile(filepath.Clean(path))
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

// DB-E09: CSV and TSV prefix a cell a spreadsheet would run as a formula, in the
// header too, and leave numbers alone.
func TestDBE09CSVFormulaInjection(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	text := func(s string) Value { return Value{Kind: KindText, Text: s} }
	f.scripted("SELECT evil", &fakeScript{cols: []ResultColumn{{Name: "=HYPERLINK(1)"}, {Name: colNote}}, rows: [][]Value{
		{{Kind: KindInt, Int: -5}, text("=1+1")},
		{{Kind: KindDecimal, Text: "-1.50"}, text("+cmd|' /C calc'!A0")},
		{{Kind: KindFloat, Text: "-Infinity"}, text("@SUM(A1)")},
		{text("-5"), text("\tx")},
		{text("\rx"), text("a,\"b\"\nc")},
		{{}, text("plain")},
	}})
	dir := t.TempDir()
	csvPath := filepath.Join(dir, "out.csv")
	out, err := f.exportTo(sess.ID, csvPath, &ExportInput{SQL: "SELECT evil", Format: FormatCSV})
	if err != nil || out.Rows != 6 {
		t.Fatalf("export = %+v, %v", out, err)
	}
	want := "'=HYPERLINK(1),note\n" +
		"-5,'=1+1\n" +
		"-1.50,'+cmd|' /C calc'!A0\n" +
		"'-Infinity,'@SUM(A1)\n" +
		"'-5,'\tx\n" +
		"\"'\rx\",\"a,\"\"b\"\"\nc\"\n" +
		",plain\n"
	if got := readFile(t, csvPath); got != want {
		t.Fatalf("csv:\n%q\nwant\n%q", got, want)
	}
	tsvPath := filepath.Join(dir, "out.tsv")
	if _, err := f.exportTo(sess.ID, tsvPath, &ExportInput{SQL: "SELECT evil", Format: FormatTSV}); err != nil {
		t.Fatal(err)
	}
	wantTSV := "'=HYPERLINK(1)\tnote\n-5\t'=1+1\n-1.50\t'+cmd|' /C calc'!A0\n'-Infinity\t'@SUM(A1)\n'-5\t'\\tx\n'\\rx\ta,\"b\"\\nc\n\tplain\n"
	if got := readFile(t, tsvPath); got != wantTSV {
		t.Fatalf("tsv:\n%q\nwant\n%q", got, wantTSV)
	}
}

func TestExportFormats(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlSelectT, &fakeScript{cols: []ResultColumn{{Name: "id"}, {Name: "id"}, {Name: colNote}}, rows: [][]Value{
		{{Kind: KindInt, Int: 1}, {Kind: KindBool, Bool: true}, {Kind: KindText, Text: "it's | a \"q\"\nline <b>&"}},
		{{Kind: KindBigInt, Text: "9007199254740993"}, {}, {Kind: KindText, Text: `back\slash`}},
		{{Kind: KindBinary, Text: "dead"}, {Kind: KindDecimal, Text: textNaN}, {Kind: KindJSON, Text: `{"a":1}`}},
	}})
	dir := t.TempDir()
	cases := []struct {
		format ExportFormat
		want   string
	}{
		{FormatJSON, "[\n{\"id\":1,\"id_2\":true,\"note\":\"it's | a \\\"q\\\"\\nline \\u003cb\\u003e\\u0026\"}," +
			"\n{\"id\":\"9007199254740993\",\"id_2\":null,\"note\":\"back\\\\slash\"}," +
			"\n{\"id\":\"dead\",\"id_2\":\"NaN\",\"note\":\"{\\\"a\\\":1}\"}\n]\n"},
		{FormatMarkdown, "| id | id | note |\n| --- | --- | --- |\n| 1 | true | it's \\| a \"q\"<br>line &lt;b>&amp; |\n| 9007199254740993 | NULL | back\\\\slash |\n| dead | NaN | {\"a\":1} |\n"},
		{FormatSQL, "INSERT INTO \"public\".\"t\"\"x\" (\"id\", \"id\", \"note\") VALUES (1, TRUE, 'it''s | a \"q\"\nline <b>&');\n" +
			"INSERT INTO \"public\".\"t\"\"x\" (\"id\", \"id\", \"note\") VALUES (9007199254740993, NULL, E'back\\\\slash');\n" +
			"INSERT INTO \"public\".\"t\"\"x\" (\"id\", \"id\", \"note\") VALUES (decode('dead', 'hex'), 'NaN', '{\"a\":1}');\n"},
	}
	for _, tc := range cases {
		path := filepath.Join(dir, string(tc.format)+".out")
		out, err := f.exportTo(sess.ID, path, &ExportInput{SQL: sqlSelectT, Format: tc.format, Schema: schemaPublic, Table: `t"x`})
		if err != nil || out.Rows != 3 || out.Bytes != int64(len(tc.want)) {
			t.Fatalf("%s: %+v, %v", tc.format, out, err)
		}
		if got := readFile(t, path); got != tc.want {
			t.Errorf("%s:\n%q\nwant\n%q", tc.format, got, tc.want)
		}
	}
	// An empty result is still a valid JSON file.
	f.scripted("SELECT none", &fakeScript{cols: []ResultColumn{{Name: "a"}}})
	empty := filepath.Join(dir, "empty.json")
	if _, err := f.exportTo(sess.ID, empty, &ExportInput{SQL: "SELECT none", Format: FormatJSON}); err != nil || readFile(t, empty) != "[]\n" {
		t.Fatalf("empty json = %q, %v", readFile(t, empty), err)
	}
}

func TestExportSQLEscapesMySQL(t *testing.T) {
	t.Parallel()
	w := &sqlWriter{engine: EngineMySQL, table: []string{"my`t"}}
	var sb strings.Builder
	w.w = &sb
	if err := w.header([]ResultColumn{{Name: "a`b"}, {Name: "c"}, {Name: "d"}, {Name: "e"}}); err != nil {
		t.Fatal(err)
	}
	if err := w.row([]Value{{Kind: KindText, Text: "x\\y'z\x00\x1a"}, {Kind: KindBool, Bool: true}, {Kind: KindBinary, Text: "ab"}, {Kind: KindFloat, Text: "1.5"}}); err != nil {
		t.Fatal(err)
	}
	want := "SET NAMES utf8mb4;\nINSERT INTO `my``t` (`a``b`, `c`, `d`, `e`) VALUES ('x\\\\y''z\\0\\Z', 1, X'ab', 1.5);\n"
	if sb.String() != want {
		t.Fatalf("got %q, want %q", sb.String(), want)
	}
}

// confinementDir builds the directory of the confinement test: a victim file
// outside it, a directory, an ordinary file, and symlinks that escape, point at
// a directory, stay inside, or dangle.
func confinementDir(t *testing.T) (dir, victim, inner string) {
	t.Helper()
	dir, outside := t.TempDir(), t.TempDir()
	victim, inner = filepath.Join(outside, "victim.txt"), filepath.Join(dir, "inner.csv")
	for path, content := range map[string]string{victim: keepText, inner: "inner"} {
		if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.Mkdir(filepath.Join(dir, "sub"), 0o700); err != nil {
		t.Fatal(err)
	}
	links := map[string]string{"escape.csv": victim, "dirlink.csv": outside, "inside.csv": inner, "dangling.csv": filepath.Join(dir, "nope")}
	for name, target := range links {
		if err := os.Symlink(target, filepath.Join(dir, name)); err != nil {
			t.Fatalf("symlinks are not available: %v", err)
		}
	}
	return dir, victim, inner
}

// DB-E09, DB-E25: a path that is a directory, a device or a symlink pointing
// outside the chosen directory is refused, and nothing is written.
func TestDBE25ExportPathConfinement(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlSelectT, exportRows([]Value{{Kind: KindInt, Int: 1}, {Kind: KindText, Text: "x"}}))
	dir, victim, inner := confinementDir(t)
	refused := map[string]string{
		"a directory":              filepath.Join(dir, "sub"),
		"a symlink outside":        filepath.Join(dir, "escape.csv"),
		"a symlink to a directory": filepath.Join(dir, "dirlink.csv"),
		"a dangling symlink":       filepath.Join(dir, "dangling.csv"),
		"a relative path":          "out.csv",
		"an unclean path":          dir + "/../" + filepath.Base(dir) + "/x.csv",
		"a missing directory":      filepath.Join(dir, "missing", "x.csv"),
		"an empty path":            "",
		"a NUL byte":               filepath.Join(dir, "x\x00.csv"),
		"the root":                 string(filepath.Separator),
		"a device":                 "/dev/null",
	}
	for name, path := range refused {
		_, err := f.exportTo(sess.ID, path, &ExportInput{SQL: sqlSelectT, Format: FormatCSV, Overwrite: true})
		if errcode.CodeOf(err) != errcode.DatabaseExportPathInvalid {
			t.Errorf("%s: %v, want export_path_invalid", name, err)
		}
	}
	if got := readFile(t, victim); got != keepText {
		t.Fatalf("the file behind a symlink was written: %q", got)
	}
	// A symlink that stays inside the directory is replaced, not followed.
	if _, err := f.exportTo(sess.ID, filepath.Join(dir, "inside.csv"), &ExportInput{SQL: sqlSelectT, Format: FormatCSV, Overwrite: true}); err != nil {
		t.Fatalf("an inside symlink: %v", err)
	}
	if readFile(t, inner) != "inner" {
		t.Fatal("the target of an inside symlink was written through the link")
	}
	wantNoTempFiles(t, dir)
}

func wantNoTempFiles(t *testing.T, dir string) {
	t.Helper()
	left, err := filepath.Glob(filepath.Join(dir, ".fugue-export-*"))
	if err != nil || len(left) != 0 {
		t.Fatalf("temporary files left: %v (%v)", left, err)
	}
}

// An export never replaces a file without the caller's confirmation, even when
// the file appears after the check.
func TestExportDoesNotOverwriteWithoutConfirmation(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlSelectT, exportRows([]Value{{Kind: KindInt, Int: 1}, {Kind: KindText, Text: "x"}}))
	path := filepath.Join(t.TempDir(), "out.csv")
	if err := os.WriteFile(path, []byte("mine"), 0o600); err != nil {
		t.Fatal(err)
	}
	_, err := f.exportTo(sess.ID, path, &ExportInput{SQL: sqlSelectT, Format: FormatCSV})
	wantCode(t, err, errcode.DatabaseExportExists)
	if readFile(t, path) != "mine" {
		t.Fatal("the file was replaced without confirmation")
	}
	if len(f.driver.conn(0).executed()) != 0 {
		t.Fatal("the statement ran although the export was refused")
	}
	if _, overErr := f.exportTo(sess.ID, path, &ExportInput{SQL: sqlSelectT, Format: FormatCSV, Overwrite: true}); overErr != nil {
		t.Fatal(overErr)
	}
	if got := readFile(t, path); got != "id,note\n1,x\n" {
		t.Fatalf("overwritten file = %q", got)
	}
	// The place step itself refuses when the file is there and overwrite is off.
	target, err := resolveExportPath(path)
	if err != nil {
		t.Fatal(err)
	}
	defer target.close()
	if err := os.WriteFile(filepath.Join(filepath.Dir(path), "tmp"), []byte("new"), 0o600); err != nil {
		t.Fatal(err)
	}
	wantCode(t, place(target, "tmp", false), errcode.DatabaseExportExists)
}

func TestExportRefusesWhatIsNotOneReadStatement(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	path := filepath.Join(t.TempDir(), "o.csv")
	for _, sql := range []string{"DELETE FROM t", sqlTwo, "SELECT * INTO x FROM t", "", "CALL p()"} {
		_, err := f.exportTo(sess.ID, path, &ExportInput{SQL: sql, Format: FormatCSV})
		wantCode(t, err, errcode.DatabaseExportInvalid)
	}
	_, err := f.exportTo(sess.ID, path, &ExportInput{SQL: sqlSelect1, Format: FormatSQL})
	wantCode(t, err, errcode.DatabaseExportInvalid)
	_, err = f.exportTo(sess.ID, path, &ExportInput{SQL: sqlSelect1, Format: "xml"})
	wantCode(t, err, errcode.DatabaseExportInvalid)
	_, err = f.exportTo(sess.ID, path, &ExportInput{SQL: strings.Repeat("a", MaxSQLBytes+1), Format: FormatCSV})
	wantCode(t, err, errcode.DatabaseSQLTooLarge)
	if len(f.driver.conn(0).executed()) != 0 {
		t.Fatalf("refused exports ran %v", f.driver.conn(0).executed())
	}
	if _, err := os.Stat(path); err == nil {
		t.Fatal("a refused export left a file")
	}
}

// An export that fails midway leaves no file at all, not a partial one.
func TestFailedExportLeavesNoFile(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	dir := t.TempDir()
	path := filepath.Join(dir, "o.csv")
	f.scripted("SELECT bad", &fakeScript{err: newQueryError(errcode.DatabaseQueryFailed, "42P01", "no table", 0, &Spec{})})
	_, err := f.exportTo(sess.ID, path, &ExportInput{SQL: "SELECT bad", Format: FormatCSV})
	wantCode(t, err, errcode.DatabaseQueryFailed)
	cut := Value{Kind: KindText, Text: "x", Truncated: true}
	f.scripted("SELECT cut", exportRows([]Value{{Kind: KindInt, Int: 1}, cut}))
	_, err = f.exportTo(sess.ID, path, &ExportInput{SQL: "SELECT cut", Format: FormatCSV})
	wantCode(t, err, errcode.DatabaseExportTooLarge)
	entries, err := os.ReadDir(dir)
	if err != nil || len(entries) != 0 {
		t.Fatalf("files left behind: %v (%v)", entries, err)
	}
}

// DB-E09: an export is not limited to 50,000 rows.
func TestExportPassesFiftyThousandRows(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	rows := make([][]Value, 60000)
	for i := range rows {
		rows[i] = []Value{{Kind: KindInt, Int: int64(i)}, {Kind: KindText, Text: "x"}}
	}
	f.scripted("SELECT many", exportRows(rows...))
	path := filepath.Join(t.TempDir(), "many.csv")
	out, err := f.exportTo(sess.ID, path, &ExportInput{SQL: "SELECT many", Format: FormatCSV})
	if err != nil || out.Rows != 60000 {
		t.Fatalf("export = %+v, %v", out, err)
	}
	if n := strings.Count(readFile(t, path), "\n"); n != 60001 {
		t.Fatalf("%d lines, want 60001", n)
	}
}

func TestLimitWriterStopsAtTheLimit(t *testing.T) {
	t.Parallel()
	var sb strings.Builder
	l := &limitWriter{w: &sb, left: 4}
	if _, err := l.Write([]byte("abc")); err != nil {
		t.Fatal(err)
	}
	_, err := l.Write([]byte("de"))
	wantCode(t, err, errcode.DatabaseExportTooLarge)
	wantCode(t, ioErr(err), errcode.DatabaseExportTooLarge)
}
