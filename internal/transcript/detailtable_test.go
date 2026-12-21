package transcript

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestParseTabularShapes(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name    string
		text    string
		columns []string
		rows    int
		ok      bool
	}{
		{"uniform objects keep the key order", `[{"b":1,"a":2},{"a":3,"b":4}]`, []string{"b", "a"}, 2, true},
		{"explicit with array rows", `{"columns":["x","y"],"rows":[[1,2],[3]]}`, []string{"x", "y"}, 2, true},
		{"explicit with object rows", `{"columns":["x"],"rows":[{"x":1,"z":9}]}`, []string{"x"}, 1, true},
		{"explicit with no rows", `{"columns":["x"],"rows":[]}`, []string{"x"}, 0, true},
		{"objects that differ", `[{"a":1},{"b":1}]`, nil, 0, false},
		{"objects of another width", `[{"a":1},{"a":1,"b":2}]`, nil, 0, false},
		{"an empty array", `[]`, nil, 0, false},
		{"an array of numbers", `[1,2]`, nil, 0, false},
		{"mixed rows", `{"columns":["x"],"rows":[[1],{"x":1}]}`, nil, 0, false},
		{"columns that are not text", `{"columns":["x",1],"rows":[]}`, nil, 0, false},
		{"no columns", `{"columns":[],"rows":[]}`, nil, 0, false},
		{"rows missing", `{"columns":["x"]}`, nil, 0, false},
		{"plain object", jsonA1, nil, 0, false},
		{"not json", `a,b\n1,2`, nil, 0, false},
		{"empty", `  `, nil, 0, false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			table, ok := ParseTabular(tc.text, MaxTableRows)
			if ok != tc.ok {
				t.Fatalf("ok = %v, table %+v", ok, table)
			}
			if !ok {
				return
			}
			if strings.Join(table.Columns, ",") != strings.Join(tc.columns, ",") || len(table.Rows) != tc.rows {
				t.Fatalf("table = %+v", table)
			}
		})
	}
}

func TestTableCellsAndCopies(t *testing.T) {
	t.Parallel()
	table, ok := ParseTabular(`[{"id":1,"name":"a,b","note":null,"ok":true,"tags":["x","y"],"q":"say \"hi\""}]`, 10)
	if !ok {
		t.Fatal("not a table")
	}
	kinds := []CellKind{CellNumber, CellString, CellNull, CellBool, CellJSON, CellString}
	texts := []string{"1", "a,b", "NULL", "true", `["x","y"]`, `say "hi"`}
	for i, cell := range table.Rows[0] {
		if cell.Kind != kinds[i] || cell.Text != texts[i] {
			t.Fatalf("cell %d = %+v", i, cell)
		}
	}
	wantCSV := "id,name,note,ok,tags,q\n1,\"a,b\",,true,\"[\"\"x\"\",\"\"y\"\"]\",\"say \"\"hi\"\"\""
	if csv, ok := table.CSV(MaxCopyBytes); !ok || csv != wantCSV {
		t.Fatalf("csv = %q, want %q", csv, wantCSV)
	}
	var records []map[string]any
	copied, _ := table.JSON(MaxCopyBytes)
	if err := json.Unmarshal([]byte(copied), &records); err != nil || len(records) != 1 || records[0]["note"] != nil || records[0]["name"] != "a,b" {
		t.Fatalf("json copy = %q (%v)", copied, err)
	}
}

func TestParseTabularCapsRowsAndCountsAll(t *testing.T) {
	t.Parallel()
	records := make([]string, 0, 12)
	for range 12 {
		records = append(records, jsonA1)
	}
	table, ok := ParseTabular("["+strings.Join(records, ",")+"]", 5)
	if !ok || len(table.Rows) != 5 || table.TotalRows != 12 || !table.Truncated {
		t.Fatalf("table = %+v", table)
	}
	whole, _ := ParseTabular("["+strings.Join(records, ",")+"]", 12)
	if whole.Truncated {
		t.Fatal("twelve of twelve is not cut")
	}
}

func TestParseTabularRepeatedKeyKeepsTheLastValue(t *testing.T) {
	t.Parallel()
	table, ok := ParseTabular(`[{"a":1,"a":2}]`, 10)
	if !ok || len(table.Columns) != 1 || table.Rows[0][0].Text != "2" {
		t.Fatalf("table = %+v", table)
	}
}

func FuzzParseTabular(f *testing.F) {
	for _, seed := range []string{
		"", `[]`, tableOut, `{"columns":["a","b"],"rows":[[1,2],[3,null]]}`, `{"columns":["a"],"rows":[{"a":"x"}]}`,
		`[{"a":{"b":[1,{"c":null}]},"d":"e\u0000\"f"}]`, `{"columns":["a"],"rows":[[1e400,-0.0,true,"é"]]}`, `[{"a":1},{"a":1,"a":2}]`,
	} {
		f.Add(seed)
	}
	f.Fuzz(func(t *testing.T, text string) {
		if len(text) > 1<<16 {
			return
		}
		table, ok := ParseTabular(text, 3)
		if !ok {
			return
		}
		checkTableShape(t, &table)
	})
}

func TestParseMcpError(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name         string
		tool, status string
		text         string
		want         McpError
		ok           bool
	}{
		{"string error", tMCP, statusSucceeded, `{"error":" nope ","code":"E1","details":"because"}`, McpError{Code: "E1", Message: "nope", Details: "because"}, true},
		{"object error", tMCP, statusSucceeded, `{"error":{"message":"bad","code":7,"data":[1]}}`, McpError{Code: "7", Message: "bad", Details: "[\n  1\n]"}, true},
		{"object error without a message", tMCP, statusSucceeded, `{"error":{"x":1}}`, McpError{Message: `{"x":1}`}, true},
		{"empty string error", tMCP, statusSucceeded, `{"error":""}`, McpError{Message: "Tool execution failed"}, true},
		{"other error value reads the message", tMCP, statusSucceeded, `{"error":true,"message":"flagged"}`, McpError{Message: "flagged"}, true},
		{"isError with content", tMCP, statusSucceeded, `{"isError":true,"content":[{"type":"text","text":" first "},{"text":"second"}]}`, McpError{Message: "first\nsecond"}, true},
		{"isError falls to the text", tMCP, statusSucceeded, `{"isError":true}`, McpError{Message: `{"isError":true}`}, true},
		{"false error is not one", tMCP, statusSucceeded, `{"error":false}`, McpError{}, false},
		{"null error is not one", tMCP, statusSucceeded, `{"error":null,"data":1}`, McpError{}, false},
		{"failed status uses the text", tMCP, "failed", "connection refused", McpError{Message: "connection refused"}, true},
		{"failed status with a message field", tMCP, "Denied", `{"message":"no","code":"D"}`, McpError{Code: "D", Message: "no"}, true},
		{"failed status with nothing", tMCP, "timeout", "", McpError{Message: "Tool mcp__db__query timeout"}, true},
		{"fine", tMCP, statusSucceeded, `{"ok":true}`, McpError{}, false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got, ok := ParseMcpError(tc.tool, tc.status, tc.text)
			if ok != tc.ok || got != tc.want {
				t.Fatalf("ParseMcpError = %+v, %v; want %+v, %v", got, ok, tc.want, tc.ok)
			}
		})
	}
}

func TestPrettyJSON(t *testing.T) {
	t.Parallel()
	if got, ok := PrettyJSON(` {"a":[1]} `); !ok || got != "{\n  \"a\": [\n    1\n  ]\n}" {
		t.Fatalf("pretty = %q, %v", got, ok)
	}
	for _, text := range []string{"", "words", `{"a":`, `{"a":1} trailing`} {
		if _, ok := PrettyJSON(text); ok {
			t.Errorf("%q is not JSON", text)
		}
	}
}

// checkTableShape holds what every parsed table keeps: the bounds, whole rows, and copies under their budget.
func checkTableShape(t *testing.T, table *Table) {
	t.Helper()
	if len(table.Columns) > MaxTableColumns || len(table.Rows)*len(table.Columns) > MaxTableCells {
		t.Fatalf("a table past its bounds: %d columns, %d rows", len(table.Columns), len(table.Rows))
	}
	if len(table.Rows) > 3 || table.TotalRows < len(table.Rows) || len(table.Columns) == 0 {
		t.Fatalf("table = %+v", table)
	}
	for _, row := range table.Rows {
		if len(row) != len(table.Columns) {
			t.Fatalf("a row of %d cells for %d columns", len(row), len(table.Columns))
		}
	}
	checkTableCopies(t, table)
}

func checkTableCopies(t *testing.T, table *Table) {
	t.Helper()
	copied, jsonOK := table.JSON(MaxCopyBytes)
	if jsonOK && !json.Valid([]byte(copied)) || len(copied) > MaxCopyBytes {
		t.Fatalf("the JSON copy is not JSON or too large: %q", copied)
	}
	sheet, csvOK := table.CSV(MaxCopyBytes)
	if csvOK && strings.Count(sheet, "\n") < len(table.Rows) || len(sheet) > MaxCopyBytes {
		t.Fatalf("the CSV lost rows or is too large: %q", sheet)
	}
}

func FuzzParseMcpError(f *testing.F) {
	for _, seed := range []string{"", `{"error":"x"}`, `{"error":{"message":"m","code":1}}`, `{"isError":true,"content":[{"text":"t"}]}`, textBoom, `{"message":1}`} {
		f.Add(seed, "failed")
		f.Add(seed, "succeeded")
	}
	f.Fuzz(func(t *testing.T, text, status string) {
		if got, ok := ParseMcpError(tMCP, status, text); ok && got.Message == "" {
			t.Fatalf("an error with no message: %q %q", text, status)
		}
	})
}
