package database

import (
	"fmt"
	"strings"
)

// buildFixture creates the fixture schema of DB-E11 on the server and registers
// its removal: every object kind the engine has (MySQL's CI user may not create a function while the binary log is on), a foreign key in each
// direction, a table without a primary key, and (PostgreSQL) a foreign key
// across schemas and a schema the restricted role may not use.
func (l *catalogLive) buildFixture() {
	l.t.Helper()
	if l.srv.engine == EnginePostgres {
		l.buildPGFixture()
		return
	}
	l.buildMyFixture()
}

func (l *catalogLive) buildPGFixture() {
	a, b, locked := l.schema("a"), l.schema("b"), l.schema("locked")
	l.cleanup(
		fmt.Sprintf("DROP SCHEMA IF EXISTS %s CASCADE", quotePG(locked)),
		fmt.Sprintf("DROP SCHEMA IF EXISTS %s CASCADE", quotePG(b)),
		fmt.Sprintf("DROP SCHEMA IF EXISTS %s CASCADE", quotePG(a)),
	)
	for _, s := range []string{a, b, locked} {
		l.admin.exec("CREATE SCHEMA " + quotePG(s))
	}
	qa, qb, ql := quotePG(a), quotePG(b), quotePG(locked)
	for _, stmt := range []string{
		`CREATE TABLE ` + qa + `.parent (id int PRIMARY KEY, code text NOT NULL UNIQUE, note text DEFAULT 'x', amount numeric(10,2) CHECK (amount >= 0), full_name text GENERATED ALWAYS AS (code || '!') STORED)`,
		`COMMENT ON TABLE ` + qa + `.parent IS 'the parents'`,
		`COMMENT ON COLUMN ` + qa + `.parent.code IS 'the code'`,
		`CREATE TABLE ` + qa + `.child (id serial PRIMARY KEY, parent_id int NOT NULL REFERENCES ` + qa + `.parent (id) ON DELETE CASCADE, label text, tags text[])`,
		`CREATE INDEX child_label_idx ON ` + qa + `.child (lower(label))`,
		`CREATE TABLE ` + qa + `.nopk (x int, y text)`,
		`CREATE VIEW ` + qa + `.v AS SELECT id, code FROM ` + qa + `.parent`,
		`CREATE MATERIALIZED VIEW ` + qa + `.mv AS SELECT id FROM ` + qa + `.parent`,
		`CREATE SEQUENCE ` + qa + `.seq`,
		`CREATE FUNCTION ` + qa + `.fn(i int) RETURNS int LANGUAGE sql AS 'SELECT i'`,
		`CREATE PROCEDURE ` + qa + `.proc() LANGUAGE sql AS 'SELECT 1'`,
		`CREATE TABLE ` + qb + `.other (id int PRIMARY KEY, parent_id int REFERENCES ` + qa + `.parent (id) ON UPDATE SET NULL)`,
		`CREATE TABLE ` + ql + `.secret (id int PRIMARY KEY, parent_id int REFERENCES ` + qa + `.parent (id))`,
	} {
		l.admin.exec(stmt)
	}
}

func (l *catalogLive) buildMyFixture() {
	p := func(name string) string { return quoteMy(l.prefix + name) }
	l.cleanup(
		"DROP PROCEDURE IF EXISTS "+p("proc"),
		"DROP VIEW IF EXISTS "+p("v"),
		"DROP TABLE IF EXISTS "+p("nopk"),
		"DROP TABLE IF EXISTS "+p("child"),
		"DROP TABLE IF EXISTS "+p("parent"),
	)
	for _, stmt := range []string{
		"CREATE TABLE " + p("parent") + " (id INT PRIMARY KEY, code VARCHAR(40) NOT NULL, note VARCHAR(20) DEFAULT 'x', amount DECIMAL(10,2) COMMENT 'the amount', UNIQUE KEY uq_code (code)) COMMENT='the parents'",
		"CREATE TABLE " + p("child") + " (id INT AUTO_INCREMENT PRIMARY KEY, parent_id INT NOT NULL, label VARCHAR(40), KEY label_idx (label), " +
			"CONSTRAINT " + quoteMy(l.prefix+"fk_parent") + " FOREIGN KEY (parent_id) REFERENCES " + p("parent") + " (id) ON DELETE CASCADE ON UPDATE NO ACTION)",
		"CREATE TABLE " + p("nopk") + " (x INT, y TEXT)",
		"CREATE VIEW " + p("v") + " AS SELECT id, code FROM " + p("parent"),
		"CREATE PROCEDURE " + p("proc") + "() SELECT 1",
	} {
		l.admin.exec(stmt)
	}
}

// fixtureTables are the tables, views and materialized views of the fixture, as
// (schema, table) logical names.
func (l *catalogLive) fixtureTables() [][2]string {
	if l.srv.engine == EngineMySQL {
		return [][2]string{{"a", "parent"}, {"a", "child"}, {"a", "nopk"}, {"a", "v"}}
	}
	return [][2]string{{"a", "parent"}, {"a", "child"}, {"a", "nopk"}, {"a", "v"}, {"a", "mv"}, {"b", "other"}}
}

// render writes the structure of what the service returned in a stable text, so
// a golden file can hold it (DB-E11). Estimated rows are left out: they are the
// server's moving estimate and are checked on their own.
func renderTable(d *TableDescription) string {
	var b strings.Builder
	fmt.Fprintf(&b, "%s.%s kind=%s comment=%q\n", d.Schema.Name, d.Name.Name, d.Kind, d.Comment)
	for i := range d.Columns {
		c := &d.Columns[i]
		fmt.Fprintf(&b, "  col %d %s %s null=%t default=%q has_default=%t generated=%q comment=%q\n",
			c.Ordinal, c.Name.Name, c.Type, c.Nullable, c.Default, c.HasDefault, c.Generated, c.Comment)
	}
	if d.PrimaryKey != nil {
		fmt.Fprintf(&b, "  pk %s (%s)\n", d.PrimaryKey.Name, renderIdents(d.PrimaryKey.Columns))
	}
	for i := range d.UniqueKeys {
		k := &d.UniqueKeys[i]
		fmt.Fprintf(&b, "  unique %s (%s)\n", k.Name, renderIdents(k.Columns))
	}
	for i := range d.Indexes {
		ix := &d.Indexes[i]
		fmt.Fprintf(&b, "  index %s method=%s unique=%t primary=%t constraint=%t cols=%q\n", ix.Name, ix.Method, ix.Unique, ix.Primary, ix.Constraint, ix.Columns)
	}
	for i := range d.ForeignKeys {
		fmt.Fprintf(&b, "  fk-out %s\n", renderFK(&d.ForeignKeys[i]))
	}
	for i := range d.ReferencedBy {
		fmt.Fprintf(&b, "  fk-in %s\n", renderFK(&d.ReferencedBy[i]))
	}
	for _, w := range d.Warnings {
		fmt.Fprintf(&b, "  warning %s %s %s\n", w.Code, w.Schema, w.Object)
	}
	return b.String()
}

func renderIdents(ids []Ident) string {
	names := make([]string, len(ids))
	for i, id := range ids {
		names[i] = id.Name
	}
	return strings.Join(names, ", ")
}

func renderFK(fk *ForeignKey) string {
	return fmt.Sprintf("%s %s.%s(%s) -> %s.%s(%s) update=%s delete=%s", fk.Name, fk.Schema.Name, fk.Table.Name, renderIdents(fk.Columns),
		fk.RefSchema.Name, fk.RefTable.Name, renderIdents(fk.RefColumns), fk.OnUpdate, fk.OnDelete)
}
