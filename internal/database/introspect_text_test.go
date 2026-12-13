package database

import (
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"
)

func TestQuotingDoublesTheQuoteCharacter(t *testing.T) {
	t.Parallel()
	for in, want := range map[string][2]string{
		`simple`:        {`"simple"`, "`simple`"},
		`a"b`:           {`"a""b"`, "`a\"b`"},
		"a`b":           {"\"a`b\"", "`a``b`"},
		`x"; DROP t;--`: {`"x""; DROP t;--"`, "`x\"; DROP t;--`"},
		"a\nb\u202ec":   {"\"a\nb\u202ec\"", "`a\nb\u202ec`"},
	} {
		if got := quotePG(in); got != want[0] {
			t.Errorf("quotePG(%q) = %q, want %q", in, got, want[0])
		}
		if got := quoteMy(in); got != want[1] {
			t.Errorf("quoteMy(%q) = %q, want %q", in, got, want[1])
		}
	}
}

// DB-E11: a PostgreSQL DDL that Fugue builds quotes every identifier, so a name
// with quotes, a semicolon, a newline or a bidi character stays inside its
// quotes (golden).
func TestBuildPGDDLQuotesEveryIdentifier(t *testing.T) {
	t.Parallel()
	evil := Ident{Name: "e\"v;il\n\u202e"}
	d := &TableDescription{
		Schema: Ident{Name: `s"x`}, Name: evil, Kind: KindTable,
		Columns: []Column{
			{Name: evil, Type: "integer"},
			{Name: Ident{Name: "note"}, Type: typeText, Nullable: true, Default: "'x'::text", HasDefault: true},
		},
		PrimaryKey:  &Key{Name: `pk"`, Columns: []Ident{evil}},
		UniqueKeys:  []Key{{Name: "u;", Columns: []Ident{{Name: "note"}}}},
		ForeignKeys: []ForeignKey{{Name: "f\nk", Columns: []Ident{evil}, RefSchema: Ident{Name: `r"s`}, RefTable: Ident{Name: "r;t"}, RefColumns: []Ident{{Name: "id"}}, OnUpdate: "NO ACTION", OnDelete: "CASCADE"}},
	}
	got := buildPGDDL(d, []pgCheck{{name: `c"k`, def: "CHECK ((id > 0))"}}, "")
	want := "CREATE TABLE \"s\"\"x\".\"e\"\"v;il\n\u202e\" (\n" +
		"    \"e\"\"v;il\n\u202e\" integer NOT NULL,\n" +
		"    \"note\" text DEFAULT 'x'::text,\n" +
		"    CONSTRAINT \"pk\"\"\" PRIMARY KEY (\"e\"\"v;il\n\u202e\"),\n" +
		"    CONSTRAINT \"u;\" UNIQUE (\"note\"),\n" +
		"    CONSTRAINT \"c\"\"k\" CHECK ((id > 0)),\n" +
		"    CONSTRAINT \"f\nk\" FOREIGN KEY (\"e\"\"v;il\n\u202e\") REFERENCES \"r\"\"s\".\"r;t\" (\"id\") ON UPDATE NO ACTION ON DELETE CASCADE\n);\n"
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("ddl (-want +got):\n%s", diff)
	}
}

func TestBuildPGDDLForViewsAndIndexes(t *testing.T) {
	t.Parallel()
	d := &TableDescription{
		Schema: Ident{Name: "s"}, Name: Ident{Name: "v"}, Kind: KindMaterializedView,
		Indexes: []Index{{Name: "i", Definition: "CREATE INDEX i ON s.v USING btree (id)"}, {Name: "pk", Constraint: true, Definition: "skipped"}},
	}
	want := "CREATE MATERIALIZED VIEW \"s\".\"v\" AS\nSELECT 1\n\nCREATE INDEX i ON s.v USING btree (id);\n"
	if got := buildPGDDL(d, nil, "SELECT 1;\n"); got != strings.Replace(want, "SELECT 1\n", "SELECT 1;\n", 1) {
		t.Fatalf("ddl = %q", got)
	}
}

func TestDisplayNameEscapesHiddenCharacters(t *testing.T) {
	t.Parallel()
	for in, want := range map[string]string{
		"plain":            "plain",
		"a\u202eb":         `a\u{202E}b`,
		"a\u2066b\u2069":   `a\u{2066}b\u{2069}`,
		"line\nbreak\ttab": `line\u{000A}break\u{0009}tab`,
		"zero\u200bwidth":  `zero\u{200B}width`,
		"sep\u2028x":       `sep\u{2028}x`,
		"tab\x7fdel":       `tab\u{007F}del`,
	} {
		if got := displayName(in); got != want {
			t.Errorf("displayName(%q) = %q, want %q", in, got, want)
		}
	}
	long := displayName(strings.Repeat("\u202e", 500))
	if len(long) > MaxCatalogNameBytes {
		t.Fatalf("display is %d bytes, over the name limit", len(long))
	}
}

const (
	starCenter = "a*c"
	pubSchema  = "pub"
)

func TestGlobMatchAndSchemaFilter(t *testing.T) {
	t.Parallel()
	for _, c := range []struct {
		pattern, name string
		want          bool
	}{
		{"a", "a", true},
		{"a", "ab", false},
		{"a*", "abq", true},
		{"*c", "abd", false},
		{starCenter, "abxc", true},
		{starCenter, "ac", true},
		{starCenter, "ab", false},
		{"*", "", true},
		{"a*b*c", "axxbyyc", true},
		{"a*b*c", "axxcyyb", false},
		{"ab*ab", "ab", false},
	} {
		if got := globMatch(c.pattern, c.name); got != c.want {
			t.Errorf("globMatch(%q, %q) = %t", c.pattern, c.name, got)
		}
	}
	filter := []string{"pub*", "app.audit", "other.x"}
	for schema, want := range map[string]bool{"pubx": true, "audit": true, "x": false, "secret": false} {
		if got := schemaAllowed(filter, "app", schema); got != want {
			t.Errorf("schemaAllowed(%q) = %t, want %t", schema, got, want)
		}
	}
	if !schemaAllowed(nil, "app", "anything") {
		t.Error("an empty filter must show everything")
	}
}

func TestColumnSensitivePatterns(t *testing.T) {
	t.Parallel()
	patterns := []string{"pub.users.password", "*.*.token", "billing.*.*", "two.segments"}
	for _, c := range []struct {
		schema, table, column string
		want                  bool
	}{
		{pubSchema, "users", "password", true},
		{pubSchema, "users", "name", false},
		{"x", "y", "token", true},
		{"billing", "invoices", "amount", true},
		{"two", "segments", "x", false},
		{"a.b", "c", "token", true},
		{pubSchema, "orders", "password", false},
	} {
		if got := columnSensitive(patterns, false, c.schema, c.table, c.column); got != c.want {
			t.Errorf("columnSensitive(%v) = %t", c, got)
		}
	}
}

func TestCatalogTextKeepsNewlinesAndDropsHiddenCharacters(t *testing.T) {
	t.Parallel()
	if got := catalogText("a\nb\tc\u202e\x00d\xff", 100); got != "a\nb\tcd" {
		t.Fatalf("text = %q", got)
	}
	if got := catalogText("héllo", 2); got != "h" {
		t.Fatalf("cut text = %q: a multibyte character must not be cut in two", got)
	}
}
