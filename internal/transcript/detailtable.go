package transcript

import (
	"bytes"
	"encoding/json"
	"strings"
)

// Structured tool results (FUG-547): a data table, a JSON tree and an MCP error, read from the text a tool
// wrote. The rules are the renderer registry's, moved to the host. Every reader is total: a text that is not
// the expected shape is simply not that kind, and the next kind in the priority order gets its turn.

// MaxTableRows is the rows of a table a body carries.
const MaxTableRows = 100

// CellKind is the JSON type of a table cell.
type CellKind uint8

// Cell kinds.
const (
	CellNull CellKind = iota + 1
	CellBool
	CellNumber
	CellString
	CellJSON
)

// TableCell is one cell as displayed: a null reads "NULL", a string is itself, a number or a boolean is its
// JSON text and an object or array is its compact JSON.
type TableCell struct {
	Kind CellKind
	Text string
	// raw is the cell as JSON, for the JSON copy.
	raw json.RawMessage
}

// Table is a normalised dataset: columns and at most MaxTableRows rows.
type Table struct {
	Columns []string
	Rows    [][]TableCell
	// TotalColumns and TotalRows count the payload; Columns keeps at most MaxTableColumns and Rows at most the
	// row cap, and Truncated says rows were left out.
	TotalColumns, TotalRows int
	Truncated               bool
}

// jsonObject is an object with its keys in the order the text gave them; a repeated key keeps its first
// place and its last value, as an object does.
type jsonObject struct {
	keys   []string
	values map[string]json.RawMessage
}

func parseJSONObject(raw json.RawMessage) (jsonObject, bool) {
	dec := json.NewDecoder(bytes.NewReader(raw))
	if token, err := dec.Token(); err != nil || token != json.Delim('{') {
		return jsonObject{}, false
	}
	obj := jsonObject{values: map[string]json.RawMessage{}}
	for dec.More() {
		token, err := dec.Token()
		key, isKey := token.(string)
		if err != nil || !isKey {
			return jsonObject{}, false
		}
		var value json.RawMessage
		if err = dec.Decode(&value); err != nil {
			return jsonObject{}, false
		}
		if _, seen := obj.values[key]; !seen {
			obj.keys = append(obj.keys, key)
		}
		obj.values[key] = value
	}
	return obj, true
}

func jsonKind(raw json.RawMessage) byte {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 {
		return 0
	}
	return trimmed[0]
}

// ParseTabular detects the tabular shapes: {"columns": [...], "rows": [[...]] or [{...}]} and a non-empty
// array of objects with the same keys. maxRows caps the rows kept; TotalRows counts them all.
func ParseTabular(text string, maxRows int) (Table, bool) {
	trimmed := strings.TrimSpace(text)
	if trimmed == "" || !jsonDepthWithin(trimmed, MaxNesting) {
		return Table{}, false
	}
	raw := json.RawMessage(trimmed)
	switch trimmed[0] {
	case '[':
		var items []json.RawMessage
		if json.Unmarshal(raw, &items) != nil {
			return Table{}, false
		}
		return tableFromObjects(items, maxRows)
	case '{':
		obj, ok := parseJSONObject(raw)
		if !ok {
			return Table{}, false
		}
		return tableFromExplicit(&obj, maxRows)
	}
	return Table{}, false
}

func tableFromObjects(items []json.RawMessage, maxRows int) (Table, bool) {
	if len(items) == 0 {
		return Table{}, false
	}
	first, ok := parseJSONObject(items[0])
	if !ok || len(first.keys) == 0 {
		return Table{}, false
	}
	kept, ok := uniformObjects(items, &first, maxRows)
	if !ok {
		return Table{}, false
	}
	table := newTable(first.keys, len(items), maxRows)
	for i := range kept {
		row := make([]TableCell, len(table.Columns))
		for c, column := range table.Columns {
			row[c] = cellOf(kept[i].values[column])
		}
		table.Rows = append(table.Rows, row)
	}
	return table, true
}

// uniformObjects checks that every item is an object with the keys of the first and returns the first maxRows.
func uniformObjects(items []json.RawMessage, first *jsonObject, maxRows int) ([]jsonObject, bool) {
	kept := make([]jsonObject, 0, min(len(items), maxRows))
	for i, item := range items {
		obj, ok := parseJSONObject(item)
		if !ok || len(obj.keys) != len(first.keys) {
			return nil, false
		}
		for _, column := range first.keys {
			if _, has := obj.values[column]; !has {
				return nil, false
			}
		}
		if i < maxRows {
			kept = append(kept, obj)
		}
	}
	return kept, true
}

func newTable(columns []string, total, maxRows int) Table {
	return Table{
		Columns: columns[:min(len(columns), MaxTableColumns)], TotalColumns: len(columns),
		TotalRows: total, Truncated: total > max(maxRows, 0),
	}
}

func tableFromExplicit(obj *jsonObject, maxRows int) (Table, bool) {
	columns, totalColumns, ok := explicitColumns(obj.values["columns"])
	if !ok {
		return Table{}, false
	}
	var rows []json.RawMessage
	if jsonKind(obj.values["rows"]) != '[' || json.Unmarshal(obj.values["rows"], &rows) != nil {
		return Table{}, false
	}
	table := newTable(columns, len(rows), maxRows)
	table.TotalColumns = totalColumns
	arrays := kindsAll(rows, '[')
	if len(rows) > 0 && !arrays && !kindsAll(rows, '{') {
		return Table{}, false
	}
	for i := 0; i < len(rows) && i < maxRows; i++ {
		row, ok := explicitRow(rows[i], table.Columns, arrays)
		if !ok {
			return Table{}, false
		}
		table.Rows = append(table.Rows, row)
	}
	return table, true
}

// explicitColumns reads the "columns" array: at least one name, every one a string. It keeps the first
// MaxTableColumns names and only counts the rest, so a huge list costs no more than its text; total is the count.
func explicitColumns(raw json.RawMessage) (columns []string, total int, ok bool) {
	dec := json.NewDecoder(bytes.NewReader(raw))
	if token, err := dec.Token(); err != nil || token != json.Delim('[') {
		return nil, 0, false
	}
	for dec.More() {
		token, err := dec.Token()
		name, isString := token.(string)
		if err != nil || !isString {
			return nil, 0, false
		}
		if total < MaxTableColumns {
			columns = append(columns, name)
		}
		total++
	}
	return columns, total, total > 0
}

// explicitRow normalises one row, an array by position or an object by column name, to the columns.
func explicitRow(raw json.RawMessage, columns []string, array bool) ([]TableCell, bool) {
	row := make([]TableCell, len(columns))
	if array {
		var cells []json.RawMessage
		if json.Unmarshal(raw, &cells) != nil {
			return nil, false
		}
		for c := range columns {
			row[c] = cellOf(at(cells, c))
		}
		return row, true
	}
	record, ok := parseJSONObject(raw)
	if !ok {
		return nil, false
	}
	for c, column := range columns {
		row[c] = cellOf(record.values[column])
	}
	return row, true
}

// kindsAll is true when every raw value starts with the marker (an array or an object).
func kindsAll(rows []json.RawMessage, marker byte) bool {
	for _, row := range rows {
		if jsonKind(row) != marker {
			return false
		}
	}
	return true
}

func at(cells []json.RawMessage, index int) json.RawMessage {
	if index < len(cells) {
		return cells[index]
	}
	return nil
}

// cellOf reads one JSON value; a missing one is null.
func cellOf(raw json.RawMessage) TableCell {
	switch jsonKind(raw) {
	case 0, 'n':
		return TableCell{Kind: CellNull, Text: textNull, raw: json.RawMessage("null")}
	case 't', 'f':
		return TableCell{Kind: CellBool, Text: string(bytes.TrimSpace(raw)), raw: bytes.TrimSpace(raw)}
	case '"':
		var text string
		if json.Unmarshal(raw, &text) != nil {
			return TableCell{Kind: CellNull, Text: textNull, raw: json.RawMessage("null")}
		}
		return TableCell{Kind: CellString, Text: text, raw: bytes.TrimSpace(raw)}
	case '{', '[':
		var compact bytes.Buffer
		if json.Compact(&compact, raw) != nil {
			return TableCell{Kind: CellNull, Text: textNull, raw: json.RawMessage("null")}
		}
		return TableCell{Kind: CellJSON, Text: compact.String(), raw: compact.Bytes()}
	}
	return TableCell{Kind: CellNumber, Text: string(bytes.TrimSpace(raw)), raw: bytes.TrimSpace(raw)}
}

// redact masks the protected values of the decoded names and cells (a JSON string's escapes hide a value from the
// redactor that read the stored text). A cell that changes becomes a string, and its JSON copy follows.
func (t *Table) redact(f func(string) string) {
	for _, row := range t.Rows {
		for c := range row {
			if masked := f(row[c].Text); masked != row[c].Text {
				row[c] = TableCell{Kind: CellString, Text: masked, raw: json.RawMessage(quoteJSON(masked))}
			}
		}
	}
	for i := range t.Columns {
		t.Columns[i] = f(t.Columns[i])
	}
}

// CSV is the table as RFC 4180 text, the header first. A null is an empty field. It is false when the text would
// pass limit bytes.
func (t *Table) CSV(limit int) (string, bool) {
	var out strings.Builder
	writeCSVRow(&out, t.Columns)
	cells := make([]string, len(t.Columns))
	for _, row := range t.Rows {
		if out.Len() > limit {
			return "", false
		}
		out.WriteByte('\n')
		for i := range cells {
			cells[i] = csvText(row[i])
		}
		writeCSVRow(&out, cells)
	}
	return out.String(), out.Len() <= limit
}

func csvText(cell TableCell) string {
	if cell.Kind == CellNull {
		return ""
	}
	return cell.Text
}

func writeCSVRow(out *strings.Builder, fields []string) {
	for i, field := range fields {
		if i > 0 {
			out.WriteByte(',')
		}
		if strings.ContainsAny(field, ",\"\r\n") {
			out.WriteByte('"')
			out.WriteString(strings.ReplaceAll(field, `"`, `""`))
			out.WriteByte('"')
			continue
		}
		out.WriteString(field)
	}
}

// JSON is the rows as an indented array of records, each keyed by column. It is false when the text would pass
// limit bytes.
func (t *Table) JSON(limit int) (string, bool) {
	var compact strings.Builder
	compact.WriteByte('[')
	for r, row := range t.Rows {
		if compact.Len() > limit {
			return "", false
		}
		if r > 0 {
			compact.WriteByte(',')
		}
		compact.WriteByte('{')
		for c, column := range t.Columns {
			if c > 0 {
				compact.WriteByte(',')
			}
			compact.WriteString(quoteJSON(column))
			compact.WriteByte(':')
			compact.Write(row[c].raw)
		}
		compact.WriteByte('}')
	}
	compact.WriteByte(']')
	if compact.Len() > limit {
		return "", false
	}
	return indentJSON(compact.String(), limit)
}

// PrettyJSON is text re-indented when it is one JSON value that nests at most MaxNesting deep and indents to at
// most MaxIndentBytes; false otherwise, and the text then reads as plain text.
func PrettyJSON(text string) (string, bool) {
	trimmed := strings.TrimSpace(text)
	if trimmed == "" || !jsonDepthWithin(trimmed, MaxNesting) || !json.Valid([]byte(trimmed)) {
		return "", false
	}
	return indentJSON(trimmed, MaxIndentBytes)
}
