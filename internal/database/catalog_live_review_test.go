package database

import (
	"database/sql"
	"fmt"
	"strings"
	"testing"

	"github.com/go-sql-driver/mysql"
)

// livePG runs fn for the PostgreSQL server of the run, if there is one.
func livePG(t *testing.T, fn func(l *catalogLive)) {
	t.Helper()
	for _, srv := range liveServers(t) {
		if srv.engine == EnginePostgres {
			fn(newCatalogLive(t, srv))
		}
	}
}

func liveMySQL(t *testing.T, fn func(l *catalogLive)) {
	t.Helper()
	for _, srv := range liveServers(t) {
		if srv.engine == EngineMySQL {
			fn(newCatalogLive(t, srv))
		}
	}
}

// A default of 5,000 characters used to be read cut at 4,096 and written into
// the DDL, ending inside its literal, so the next column's default ran as SQL
// and dropped a table. Now the part is read whole and the DDL is complete: it
// recreates the table exactly and the decoy survives.
func TestDDLOfALongDefaultIsCompleteAndRunsNoAttackerSQL(t *testing.T) {
	t.Parallel()
	livePG(t, func(l *catalogLive) {
		schema := quotePG(l.schema("inj"))
		l.cleanup("DROP SCHEMA IF EXISTS " + schema + " CASCADE")
		l.admin.exec("CREATE SCHEMA " + schema)
		l.admin.exec("CREATE TABLE " + schema + ".decoy (id int)")
		l.admin.exec("CREATE TABLE " + schema + ".victim (a text DEFAULT '" + strings.Repeat("a", 5000) + "', b text DEFAULT '); DROP TABLE " + schema + ".decoy; --')")
		id := l.save(itUser)
		d, err := l.f.svc.DescribeTable(t.Context(), id, "", "", l.schema("inj"), "victim")
		if err != nil || !hasWarning(d.Warnings, WarnTruncated, "") {
			t.Fatalf("a default over 4 KiB must be reported cut in the description: %+v, %v", d.Warnings, err)
		}
		ddl, err := l.f.svc.TableDdl(t.Context(), id, "", "", l.schema("inj"), "victim")
		if err != nil || ddl.Text == "" || strings.Count(ddl.Text, strings.Repeat("a", 5000)) != 1 {
			t.Fatalf("the DDL of a 5,000 character default must be whole: %d bytes, %v", len(ddl.Text), err)
		}
		l.admin.exec("DROP TABLE " + schema + ".victim")
		l.admin.exec(ddl.Text)
		l.assertTableListed(id, l.schema("inj"), "decoy")
	})
}

// A part over the DDL budget cannot be written whole: no DDL text comes back,
// only the warning, and nothing a cut literal could free runs.
func TestDDLOverTheBudgetReturnsNoTextAtAll(t *testing.T) {
	t.Parallel()
	livePG(t, func(l *catalogLive) {
		schema := quotePG(l.schema("big"))
		l.cleanup("DROP SCHEMA IF EXISTS " + schema + " CASCADE")
		l.admin.exec("CREATE SCHEMA " + schema)
		l.admin.exec("CREATE TABLE " + schema + ".decoy (id int)")
		l.admin.exec("CREATE TABLE " + schema + ".victim (a text DEFAULT '" + strings.Repeat("a", MaxDDLBytes+1000) + "', b text DEFAULT '); DROP TABLE " + schema + ".decoy; --')")
		id := l.save(itUser)
		ddl, err := l.f.svc.TableDdl(t.Context(), id, "", "", l.schema("big"), "victim")
		if err != nil || ddl.Text != "" || !hasWarning(ddl.Warnings, WarnTruncated, "") {
			t.Fatalf("ddl = %d bytes, warnings %+v, %v: an over-budget DDL must have no text", len(ddl.Text), ddl.Warnings, err)
		}
		l.assertTableListed(id, l.schema("big"), "decoy")
	})
}

// Partitioned and foreign tables have clauses Fugue does not write: no DDL, not
// a DDL that differs from the table.
func TestDDLOfAPartitionedTableIsNotWrittenWrong(t *testing.T) {
	t.Parallel()
	livePG(t, func(l *catalogLive) {
		schema := quotePG(l.schema("part"))
		l.cleanup("DROP SCHEMA IF EXISTS " + schema + " CASCADE")
		l.admin.exec("CREATE SCHEMA " + schema)
		l.admin.exec("CREATE TABLE " + schema + ".parted (id int) PARTITION BY RANGE (id)")
		ddl, err := l.f.svc.TableDdl(t.Context(), l.save(itUser), "", "", l.schema("part"), "parted")
		if err != nil || ddl.Text != "" || !hasWarning(ddl.Warnings, WarnDDLUnsupported, "") {
			t.Fatalf("ddl = %q, warnings %+v, %v", ddl.Text, ddl.Warnings, err)
		}
	})
}

// A MySQL ENUM type of tens of kilobytes is read capped: the description says
// so and the completion snapshot (and its cache) hold at most 4 KiB of it.
func TestMySQLHugeEnumTypeIsCapped(t *testing.T) {
	t.Parallel()
	liveMySQL(t, func(l *catalogLive) {
		table := quoteMy(l.prefix + "enum")
		l.cleanup("DROP TABLE IF EXISTS " + table)
		values := make([]string, 0, 3000)
		for i := range 3000 {
			values = append(values, fmt.Sprintf("'value%05d'", i))
		}
		l.admin.exec("CREATE TABLE " + table + " (e ENUM(" + strings.Join(values, ",") + "))")
		id := l.save(itUser)
		d, err := l.f.svc.DescribeTable(t.Context(), id, "", "", itDatabase, l.prefix+"enum")
		if err != nil || len(d.Columns[0].Type) > MaxCatalogCommentBytes || !hasWarning(d.Warnings, WarnTruncated, "") {
			t.Fatalf("type is %d bytes, warnings %+v, %v", len(d.Columns[0].Type), d.Warnings, err)
		}
		l.assertSnapshotTypesCapped(id)
	})
}

func (l *catalogLive) assertSnapshotTypesCapped(id string) {
	comp, err := l.f.svc.CompletionSnapshot(l.t.Context(), id, "", "", []string{itDatabase})
	if err != nil {
		l.t.Fatal(err)
	}
	for i := range comp.Schemas[0].Tables {
		for _, col := range comp.Schemas[0].Tables[i].Columns {
			if len(col.Type) > MaxCatalogCommentBytes {
				l.t.Fatalf("a %d byte type reached the snapshot", len(col.Type))
			}
		}
	}
}

// The SHOW CREATE statements take no parameters, so the name is quoted with its
// backticks doubled. A table named with a backtick, a double quote and a
// statement must not break it, also on a session with ANSI_QUOTES.
func TestMySQLShowCreateQuotingHoldsOnAnANSIQuotesSession(t *testing.T) {
	t.Parallel()
	liveMySQL(t, func(l *catalogLive) {
		const hostile = "q`\"x;DROP TABLE d;--"
		table, decoy := l.prefix+hostile, l.prefix+"d"
		l.cleanup("DROP TABLE IF EXISTS "+quoteMy(table), "DROP TABLE IF EXISTS "+quoteMy(decoy))
		l.admin.exec("CREATE TABLE " + quoteMy(decoy) + " (id int)")
		l.admin.exec("CREATE TABLE " + quoteMy(table) + " (id int)")
		cfg := mysql.NewConfig()
		cfg.User, cfg.Passwd, cfg.DBName = itUser, itPhrase, itDatabase
		cfg.Net, cfg.Addr = netTCP, fmt.Sprintf("%s:%d", l.srv.host, l.srv.port)
		cfg.TLSConfig = "skip-verify"
		cfg.Params = map[string]string{"sql_mode": "'ANSI_QUOTES'"}
		connector, err := mysql.NewConnector(cfg)
		if err != nil {
			t.Fatal(err)
		}
		db := sql.OpenDB(connector)
		t.Cleanup(func() { closeQuietly(db) })
		h := &myHandle{db: db, spec: &Spec{User: itUser}}
		ddl, err := h.ReadDDL(t.Context(), itDatabase, table)
		if err != nil || !strings.Contains(ddl.Text, "CREATE TABLE") {
			t.Fatalf("ReadDDL on an ANSI_QUOTES session = %+v, %v", ddl, err)
		}
		id := l.save(itUser)
		if viaService, svcErr := l.f.svc.TableDdl(t.Context(), id, "", "", itDatabase, table); svcErr != nil || viaService.Text == "" {
			t.Fatalf("TableDdl = %+v, %v", viaService, svcErr)
		}
		l.assertTableListed(id, itDatabase, decoy)
	})
}

// More check constraints than the cap withhold the DDL text, with a warning.
func TestDDLWithMoreChecksThanTheCapReturnsNoText(t *testing.T) {
	t.Parallel()
	livePG(t, func(l *catalogLive) {
		schema := quotePG(l.schema("checks"))
		l.cleanup("DROP SCHEMA IF EXISTS " + schema + " CASCADE")
		l.admin.exec("CREATE SCHEMA " + schema)
		cols := make([]string, 0, MaxTableIndexes+1)
		for i := range MaxTableIndexes + 1 {
			cols = append(cols, fmt.Sprintf("CONSTRAINT c%03d CHECK (id > %d)", i, i))
		}
		l.admin.exec("CREATE TABLE " + schema + ".many (id int, " + strings.Join(cols, ", ") + ")")
		ddl, err := l.f.svc.TableDdl(t.Context(), l.save(itUser), "", "", l.schema("checks"), "many")
		if err != nil || ddl.Text != "" || !hasWarning(ddl.Warnings, WarnTruncated, "") {
			t.Fatalf("ddl = %d bytes, warnings %+v, %v", len(ddl.Text), ddl.Warnings, err)
		}
	})
}
