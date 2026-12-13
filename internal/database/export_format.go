package database

import (
	"encoding/csv"
	"encoding/json"
	"io"
	"strconv"
	"strings"

	"github.com/jackc/pgx/v5"
)

// ExportFormat is a file format of ExportResult.
type ExportFormat string

// The export formats.
const (
	FormatCSV      ExportFormat = "csv"
	FormatTSV      ExportFormat = "tsv"
	FormatJSON     ExportFormat = "json"
	FormatMarkdown ExportFormat = "markdown"
	FormatSQL      ExportFormat = "sql"
)

// rowWriter writes one format. A cell was read whole, so a writer never has to
// cut one.
type rowWriter interface {
	header(cols []ResultColumn) error
	row(vals []Value) error
	footer() error
}

func newRowWriter(f ExportFormat, w io.Writer, engine Engine, table []string, omitHeader bool) (rowWriter, bool) {
	switch f {
	case FormatCSV:
		return &csvWriter{w: csv.NewWriter(w), omitHeader: omitHeader}, true
	case FormatTSV:
		return &tsvWriter{w: w, omitHeader: omitHeader, esc: strings.NewReplacer("\\", "\\\\", "\t", "\\t", "\n", "\\n", "\r", "\\r")}, true
	case FormatJSON:
		return &jsonWriter{w: w}, true
	case FormatMarkdown:
		return &mdWriter{w: w, esc: strings.NewReplacer("\\", "\\\\", "|", "\\|", "<", "&lt;", "&", "&amp;", "[", "\\[", "]", "\\]", "!", "\\!", "`", "\\`", "\r\n", "<br>", "\n", "<br>", "\r", "<br>")}, true
	case FormatSQL:
		return &sqlWriter{w: w, engine: engine, table: table}, true
	}
	return nil, false
}

// sqlNull is NULL in SQL and in Markdown.
const sqlNull = "NULL"

// formulaStart lists the first characters that make a spreadsheet read a cell
// as a formula.
const formulaStart = "=+-@\t\r"

// isDecimal says text is a plain decimal number: an optional sign, digits with
// at most one point, and an optional exponent. Nothing a spreadsheet would read
// as a formula passes (not NaN, not Infinity, not 0x10, not 1_0).
func isDecimal(text string) bool {
	i := skipSign(text, 0)
	n, i := scanDigits(text, i)
	if i < len(text) && text[i] == '.' {
		var frac int
		frac, i = scanDigits(text, i+1)
		n += frac
	}
	if n == 0 {
		return false
	}
	if i < len(text) && (text[i] == 'e' || text[i] == 'E') {
		var exp int
		exp, i = scanDigits(text, skipSign(text, i+1))
		if exp == 0 {
			return false
		}
	}
	return i == len(text)
}

func skipSign(text string, i int) int {
	if i < len(text) && (text[i] == '+' || text[i] == '-') {
		return i + 1
	}
	return i
}

// scanDigits counts the digits from i and returns where they end.
func scanDigits(text string, i int) (count, end int) {
	for end = i; end < len(text) && text[end] >= '0' && text[end] <= '9'; end++ {
		count++
	}
	return count, end
}

func isNumeric(k ValueKind) bool {
	return k == KindInt || k == KindBigInt || k == KindDecimal || k == KindFloat
}

// neutralize prefixes a cell a spreadsheet could run as a formula with a quote.
// A number is left alone: it cannot be a formula, and a quote would turn it into
// text.
func neutralize(k ValueKind, text string) string {
	if text == "" || !strings.ContainsRune(formulaStart, rune(text[0])) {
		return text
	}
	if isNumeric(k) && isDecimal(text) {
		return text
	}
	return "'" + text
}

// cellText is the text of a cell for the text formats: empty for NULL.
func cellText(v *Value) string {
	if v.Kind == KindNull {
		return ""
	}
	if v.Kind == KindBool {
		return strconv.FormatBool(v.Bool)
	}
	if v.Kind == KindInt {
		return strconv.FormatInt(v.Int, 10)
	}
	return v.Text
}

type csvWriter struct {
	w          *csv.Writer
	omitHeader bool
}

func (c *csvWriter) header(cols []ResultColumn) error {
	if c.omitHeader {
		return nil
	}
	rec := make([]string, len(cols))
	for i := range cols {
		rec[i] = neutralize(KindText, cols[i].Name)
	}
	return ioErr(c.w.Write(rec))
}

func (c *csvWriter) row(vals []Value) error {
	rec := make([]string, len(vals))
	for i := range vals {
		rec[i] = neutralize(vals[i].Kind, cellText(&vals[i]))
	}
	return ioErr(c.w.Write(rec))
}

func (c *csvWriter) footer() error {
	c.w.Flush()
	return ioErr(c.w.Error())
}

type tsvWriter struct {
	w          io.Writer
	esc        *strings.Replacer
	omitHeader bool
}

func (t *tsvWriter) line(cells []string) error {
	_, err := io.WriteString(t.w, strings.Join(cells, "\t")+"\n")
	return ioErr(err)
}

func (t *tsvWriter) header(cols []ResultColumn) error {
	if t.omitHeader {
		return nil
	}
	cells := make([]string, len(cols))
	for i := range cols {
		cells[i] = t.esc.Replace(neutralize(KindText, cols[i].Name))
	}
	return t.line(cells)
}

func (t *tsvWriter) row(vals []Value) error {
	cells := make([]string, len(vals))
	for i := range vals {
		cells[i] = t.esc.Replace(neutralize(vals[i].Kind, cellText(&vals[i])))
	}
	return t.line(cells)
}

func (t *tsvWriter) footer() error { return nil }

// jsonWriter writes an array of objects. Every value except null, booleans and
// safe integers is a string, so nothing the server sent can break the file.
type jsonWriter struct {
	w     io.Writer
	keys  []string
	count int
}

func (j *jsonWriter) header(cols []ResultColumn) error {
	used := map[string]bool{}
	for i := range cols {
		used[cols[i].Name] = true
	}
	taken := map[string]bool{}
	for i := range cols {
		name := cols[i].Name
		// A repeated name gets a suffix that no real column and no earlier key uses.
		for n := 2; taken[name]; n++ {
			if cand := cols[i].Name + "_" + strconv.Itoa(n); !taken[cand] && !used[cand] {
				name = cand
			}
		}
		taken[name] = true
		key, err := json.Marshal(name)
		if err != nil {
			return ioErr(err)
		}
		j.keys = append(j.keys, string(key))
	}
	_, err := io.WriteString(j.w, "[")
	return ioErr(err)
}

func (j *jsonWriter) row(vals []Value) error {
	var b strings.Builder
	if j.count > 0 {
		b.WriteString(",")
	}
	b.WriteString("\n{")
	for i := range vals {
		if i > 0 {
			b.WriteString(",")
		}
		b.WriteString(j.keys[i] + ":")
		lit, err := jsonLiteral(&vals[i])
		if err != nil {
			return err
		}
		b.WriteString(lit)
	}
	b.WriteString("}")
	j.count++
	_, err := io.WriteString(j.w, b.String())
	return ioErr(err)
}

func jsonLiteral(v *Value) (string, error) {
	if v.Kind == KindNull {
		return "null", nil
	}
	if v.Kind == KindBool {
		return strconv.FormatBool(v.Bool), nil
	}
	if v.Kind == KindInt {
		return strconv.FormatInt(v.Int, 10), nil
	}
	out, err := json.Marshal(v.Text)
	return string(out), ioErr(err)
}

func (j *jsonWriter) footer() error {
	end := "\n]\n"
	if j.count == 0 {
		end = "]\n"
	}
	_, err := io.WriteString(j.w, end)
	return ioErr(err)
}

type mdWriter struct {
	w   io.Writer
	esc *strings.Replacer
}

func (m *mdWriter) line(cells []string) error {
	_, err := io.WriteString(m.w, "| "+strings.Join(cells, " | ")+" |\n")
	return ioErr(err)
}

func (m *mdWriter) header(cols []ResultColumn) error {
	names, rule := make([]string, len(cols)), make([]string, len(cols))
	for i := range cols {
		names[i], rule[i] = m.esc.Replace(cols[i].Name), "---"
	}
	if err := m.line(names); err != nil {
		return err
	}
	return m.line(rule)
}

func (m *mdWriter) row(vals []Value) error {
	cells := make([]string, len(vals))
	for i := range vals {
		if vals[i].Kind == KindNull {
			cells[i] = sqlNull
			continue
		}
		cells[i] = m.esc.Replace(cellText(&vals[i]))
	}
	return m.line(cells)
}

func (m *mdWriter) footer() error { return nil }

// sqlWriter writes INSERT statements. The names are quoted with each engine's
// own identifier rules; the values are literals in a file the user runs
// themselves, escaped for the engine.
type sqlWriter struct {
	w      io.Writer
	engine Engine
	table  []string
	prefix string
	// noBackslash says a MySQL session runs with NO_BACKSLASH_ESCAPES: a backslash is then an ordinary character, and escaping it would change the text.
	noBackslash bool
}

func (s *sqlWriter) quote(parts ...string) string {
	if s.engine == EnginePostgres {
		return pgx.Identifier(parts).Sanitize()
	}
	out := make([]string, len(parts))
	for i, p := range parts {
		out[i] = "`" + strings.ReplaceAll(p, "`", "``") + "`"
	}
	return strings.Join(out, ".")
}

func (s *sqlWriter) header(cols []ResultColumn) error {
	names := make([]string, len(cols))
	for i := range cols {
		names[i] = s.quote(cols[i].Name)
	}
	if s.engine == EngineMySQL {
		// The file is read back by the mysql client, which must not guess the
		// character set of the text.
		if _, err := io.WriteString(s.w, "SET NAMES utf8mb4;\n"); err != nil {
			return ioErr(err)
		}
	}
	s.prefix = "INSERT INTO " + s.quote(s.table...) + " (" + strings.Join(names, ", ") + ") VALUES ("
	return nil
}

func (s *sqlWriter) row(vals []Value) error {
	lits := make([]string, len(vals))
	for i := range vals {
		lits[i] = s.literal(&vals[i])
	}
	_, err := io.WriteString(s.w, s.prefix+strings.Join(lits, ", ")+");\n")
	return ioErr(err)
}

func (s *sqlWriter) footer() error { return nil }

func (s *sqlWriter) literal(v *Value) string {
	if v.Kind == KindNull {
		return sqlNull
	}
	if v.Kind == KindBool {
		return s.boolLiteral(v.Bool)
	}
	if v.Kind == KindInt {
		return strconv.FormatInt(v.Int, 10)
	}
	if isNumeric(v.Kind) {
		if _, err := strconv.ParseFloat(v.Text, 64); err == nil && !strings.ContainsAny(v.Text, "nNiI") {
			return v.Text
		}
	}
	if v.Kind == KindBinary {
		if s.engine == EnginePostgres {
			return "decode('" + v.Text + "', 'hex')"
		}
		return "X'" + v.Text + "'"
	}
	return s.quoteString(v.Text)
}

func (s *sqlWriter) boolLiteral(b bool) string {
	if s.engine == EnginePostgres {
		return strings.ToUpper(strconv.FormatBool(b))
	}
	if b {
		return "1"
	}
	return "0"
}

func (s *sqlWriter) quoteString(text string) string {
	text = strings.ReplaceAll(text, "'", "''")
	if s.engine == EngineMySQL && s.noBackslash {
		return "'" + text + "'"
	}
	if s.engine == EngineMySQL {
		return "'" + strings.NewReplacer("\\", "\\\\", "\x00", "\\0", "\x1a", "\\Z").Replace(text) + "'"
	}
	if strings.ContainsRune(text, '\\') {
		return "E'" + strings.ReplaceAll(text, "\\", "\\\\") + "'"
	}
	return "'" + text + "'"
}
