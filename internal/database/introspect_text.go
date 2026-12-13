package database

import (
	"errors"
	"fmt"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// hidden reports whether r can change how text lays out or hide what it says:
// a control character, a bidi or other format character, a line or paragraph
// separator, or the replacement character a bad byte becomes.
func hidden(r rune) bool {
	return unicode.IsControl(r) || unicode.Is(unicode.Cf, r) || r == '\u2028' || r == '\u2029' || r == utf8.RuneError
}

// displayName turns a name into text that is safe to show: every hidden
// character becomes a visible \u{XXXX} escape and a backslash is doubled, so
// the escapes cannot be forged by a name that spells one. The result is cut at
// the name limit on whole characters and whole escapes.
func displayName(name string) string {
	var b strings.Builder
	for _, r := range name {
		piece := string(r)
		switch {
		case r == '\\':
			piece = `\\`
		case hidden(r):
			piece = fmt.Sprintf("\\u{%04X}", r)
		}
		if b.Len()+len(piece) > MaxCatalogNameBytes {
			break
		}
		b.WriteString(piece)
	}
	return b.String()
}

// catalogIdent cleans a name a server sent. ok is false when the name cannot be
// kept exactly: empty, longer than the limit has a NUL or is not valid UTF-8 (a cut or
// repaired name could not be looked up again).
func catalogIdent(name string) (Ident, bool) {
	if name == "" || len(name) > MaxCatalogNameBytes || !utf8.ValidString(name) || strings.ContainsRune(name, 0) {
		return Ident{}, false
	}
	return Ident{Name: name, Display: displayName(name)}, true
}

// catalogText cleans free text a server sent (comment, default, type,
// definition): hidden characters go, except a newline and a tab, which a
// comment or a definition legitimately has; the text is cut at max bytes.
func catalogText(s string, limit int) string {
	if !utf8.ValidString(s) {
		s = strings.ToValidUTF8(s, "")
	}
	s = strings.Map(func(r rune) rune {
		if r == '\n' || r == '\t' {
			return r
		}
		if hidden(r) {
			return -1
		}
		return r
	}, s)
	return cutBytes(s, limit)
}

func cutBytes(s string, limit int) string {
	if len(s) <= limit {
		return s
	}
	cut := limit
	for cut > 0 && !utf8.RuneStart(s[cut]) {
		cut--
	}
	return s[:cut]
}

// hasHidden reports whether s holds a hidden character other than a newline or
// a tab.
func hasHidden(s string) bool {
	for _, r := range s {
		if r != '\n' && r != '\t' && hidden(r) {
			return true
		}
	}
	return false
}

// quotePG quotes an identifier for PostgreSQL: double quotes, every embedded
// quote doubled. NUL cannot be in an identifier, so it is refused by the caller.
func quotePG(name string) string {
	return `"` + strings.ReplaceAll(name, `"`, `""`) + `"`
}

// quoteMy quotes an identifier for MySQL: backticks, every embedded backtick
// doubled.
func quoteMy(name string) string {
	return "`" + strings.ReplaceAll(name, "`", "``") + "`"
}

// globMatch matches name against a pattern where '*' stands for any run of
// characters (also none) and every other character stands for itself.
func globMatch(pattern, name string) bool {
	parts := strings.Split(pattern, "*")
	if len(parts) == 1 {
		return pattern == name
	}
	if !strings.HasPrefix(name, parts[0]) {
		return false
	}
	name = name[len(parts[0]):]
	for _, p := range parts[1 : len(parts)-1] {
		i := strings.Index(name, p)
		if i < 0 {
			return false
		}
		name = name[i+len(p):]
	}
	return strings.HasSuffix(name, parts[len(parts)-1])
}

// schemaAllowed applies a connection's schema filter: empty shows everything;
// otherwise a schema shows when an entry matches its name, or "database.schema".
func schemaAllowed(filter []string, database, schema string) bool {
	if len(filter) == 0 {
		return true
	}
	qualified := database + "." + schema
	for _, e := range filter {
		// An entry with a dot names a database too; one without matches the
		// schema name alone, so "a*" does not match every schema of database "app".
		if strings.Contains(e, ".") && (globMatch(e, qualified) || e == schema) || globMatch(e, schema) {
			return true
		}
	}
	return false
}

// columnSensitive reports whether one of the connection's sensitive column
// patterns matches. A pattern is three dot-separated segments, schema.table.column,
// and each segment is matched against its own name, with '*' for any run of
// characters; a pattern of any other shape matches nothing. Segments are matched
// separately so "a*.t.c" cannot match across a dot in a name. MySQL folds case
// (its table and column names are case-insensitive); PostgreSQL does not.
func columnSensitive(patterns []string, fold bool, schema, table, column string) bool {
	for _, p := range patterns {
		seg := strings.Split(p, ".")
		if len(seg) == 3 && segmentMatch(seg[0], schema, fold) && segmentMatch(seg[1], table, fold) && segmentMatch(seg[2], column, fold) {
			return true
		}
	}
	return false
}

func segmentMatch(pattern, name string, fold bool) bool {
	if fold {
		pattern, name = strings.ToLower(pattern), strings.ToLower(name)
	}
	return globMatch(pattern, name)
}

// limitTable cuts a description to the caps and says so. The drivers read one
// row more than a cap, so an overflow is seen.
func limitTable(d *TableDescription) {
	cut := false
	capSlice := func(n int, over bool) int {
		if over {
			cut = true
			return n
		}
		return -1
	}
	if n := capSlice(MaxTableColumns, len(d.Columns) > MaxTableColumns); n >= 0 {
		d.Columns = d.Columns[:n]
	}
	if n := capSlice(MaxTableIndexes, len(d.Indexes) > MaxTableIndexes); n >= 0 {
		d.Indexes = d.Indexes[:n]
	}
	if n := capSlice(MaxTableIndexes, len(d.UniqueKeys) > MaxTableIndexes); n >= 0 {
		d.UniqueKeys = d.UniqueKeys[:n]
	}
	if n := capSlice(MaxTableIndexes, len(d.ForeignKeys) > MaxTableIndexes); n >= 0 {
		d.ForeignKeys = d.ForeignKeys[:n]
	}
	if n := capSlice(MaxTableIndexes, len(d.ReferencedBy) > MaxTableIndexes); n >= 0 {
		d.ReferencedBy = d.ReferencedBy[:n]
	}
	if cut {
		d.Warnings = append(d.Warnings, Warning{Code: WarnTruncated, Schema: d.Schema.Name, Object: d.Name.Name})
	}
}

// scanError marks a catalog row that could not be read into its Go types: a
// problem of shape, not a refusal by the server. Its text is constant, so no
// server data reaches an error through it.
type scanError struct{ err error }

func (*scanError) Error() string { return "read a catalog row" }

func (e *scanError) Unwrap() error { return e.err }

// wrapScan marks err, if any, as a row-shape failure.
func wrapScan(err error) error {
	if err == nil {
		return nil
	}
	return &scanError{err: err}
}

// rowFailure turns a failure while reading rows into the coded error of the
// call, or reports a row-shape failure as an internal one.
func rowFailure(err error, classify func(error) *ConnectError) error {
	var se *scanError
	if errors.As(err, &se) {
		return errcode.Wrap(errcode.Internal, "read catalog rows", se)
	}
	return classify(err)
}

// limitText is catalogText at the comment cap that also reports, through cut, a
// text longer than the cap.
func limitText(s string, cut *bool) string {
	if len(s) > MaxCatalogCommentBytes {
		*cut = true
	}
	return catalogText(s, MaxCatalogCommentBytes)
}
