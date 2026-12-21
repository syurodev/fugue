package transcript

import (
	"reflect"
	"runtime"
	"strings"
	"testing"
	"time"
	"unicode/utf8"
)

// walkStrings calls fn with every text of a value, exported fields only.
func walkStrings(v reflect.Value, fn func(string)) {
	kind := v.Kind()
	if kind == reflect.String {
		fn(v.String())
		return
	}
	if (kind == reflect.Pointer || kind == reflect.Interface) && !v.IsNil() {
		walkStrings(v.Elem(), fn)
		return
	}
	if kind == reflect.Slice || kind == reflect.Array {
		for i := range v.Len() {
			walkStrings(v.Index(i), fn)
		}
		return
	}
	if kind == reflect.Struct {
		for i := range v.NumField() {
			if v.Type().Field(i).IsExported() {
				walkStrings(v.Field(i), fn)
			}
		}
	}
}

func allStrings(d *Detail) []string {
	var found []string
	walkStrings(reflect.ValueOf(d), func(text string) { found = append(found, text) })
	return found
}

func assertValidUTF8(t *testing.T, d *Detail) {
	t.Helper()
	for _, text := range allStrings(d) {
		if !utf8.ValidString(text) {
			t.Fatalf("a text of the detail is not UTF-8: %q", text)
		}
	}
}

// allocated is the bytes the host allocates while f runs. The tests that call it are not parallel, so nothing
// else of this package allocates meanwhile.
func allocated(f func()) uint64 {
	var before, after runtime.MemStats
	runtime.GC()
	runtime.ReadMemStats(&before)
	f()
	runtime.ReadMemStats(&after)
	return after.TotalAlloc - before.TotalAlloc
}

// allocBound is far above what a 1 MiB result may cost and far below the amplification it used to.
const allocBound = 256 << 20

func nested(depth int, middle string) string {
	return strings.Repeat("[", depth) + middle + strings.Repeat("]", depth)
}

type hostile struct {
	name         string
	tool, status string
	text         string
	want         string
}

func hostileResults() []hostile {
	wide := `{"columns":[` + strings.TrimSuffix(strings.Repeat(`"a",`, 200_000), ",") + `],"rows":[` + strings.TrimSuffix(strings.Repeat("[],", 100), ",") + `]}`
	cells := make([]string, 100)
	for i := range cells {
		cells[i] = `{"c":` + nested(5000, "") + `}`
	}
	fat := `{"a":` + nested(60, strings.Repeat("1,", 300_000)+"1") + `}`
	return []hostile{
		{"200k columns by 100 rows", tMCP, statusSucceeded, wide, kindTable},
		{"100 deeply nested cells", tMCP, statusSucceeded, "[" + strings.Join(cells, ",") + "]", kindText},
		{"9000 nested arrays", tMCP, statusSucceeded, nested(9000, ""), kindText},
		{"error details nested deep", tMCP, statusFailed, `{"error":{"message":"m","details":` + nested(5000, "") + `}}`, kindMcpError},
		{"shallow but wide", tMCP, statusSucceeded, fat, kindText},
	}
}

// A tool result under 1 MiB costs the host a bounded amount, and the response stays under its budget. The cases
// run one after the other inside one test, because the bytes are counted process-wide: the bound leaves room for
// the small tests that run beside it, and is still far under the 4.6 GiB the first case used to cost.
func TestHostileResultsStayBounded(t *testing.T) {
	t.Parallel()
	for _, tc := range hostileResults() {
		if len(tc.text) > FullBytes {
			t.Fatalf("%s: the case is %d bytes, more than a result can be", tc.name, len(tc.text))
		}
		item := detailTool(tc.tool, tc.status, nil)
		var detail Detail
		bytes := allocated(func() { detail = openDetail(t, &item, tc.text, tNone, true) })
		t.Logf("%s: %d bytes in, %.1f MiB allocated, response %d bytes", tc.name, len(tc.text), float64(bytes)/(1<<20), detail.Size())
		if bytes > allocBound {
			t.Fatalf("%s: %d MiB allocated for %d bytes", tc.name, bytes>>20, len(tc.text))
		}
		if got := bodyName(&detail); got != tc.want {
			t.Fatalf("%s: body = %s, want %s", tc.name, got, tc.want)
		}
		if size := detail.Size(); size > MaxResponseBytes {
			t.Fatalf("%s: the response is %d bytes", tc.name, size)
		}
		assertValidUTF8(t, &detail)
	}
}

func TestWideTableIsCappedWithANote(t *testing.T) {
	t.Parallel()
	item := detailTool(tMCP, statusSucceeded, nil)
	table := openDetail(t, &item, hostileResults()[0].text, tNone, false).Table
	if len(table.Columns) != MaxTableColumns || table.TotalColumns != 200_000 || table.ColumnsNote != "Showing the first 200 of 200,000 columns." ||
		table.RowsLabel != "100 rows" || len(table.Rows)*len(table.Columns) > MaxTableCells {
		t.Fatalf("table = %d columns of %d, note %q, rows %q", len(table.Columns), table.TotalColumns, table.ColumnsNote, table.RowsLabel)
	}
}

func TestTableCopiesOverTheBudgetAreEmptyWithANote(t *testing.T) {
	t.Parallel()
	// 200 columns with 2 KB names: the JSON copy repeats every name in each of 100 rows, the CSV prints them once.
	names := make([]string, 200)
	for i := range names {
		names[i] = `"` + strings.Repeat("n", 2000) + string(rune('A'+i%26)) + `"`
	}
	rows := strings.TrimSuffix(strings.Repeat("[1],", 100), ",")
	item := detailTool(tMCP, statusSucceeded, nil)
	table := openDetail(t, &item, `{"columns":[`+strings.Join(names, ",")+`],"rows":[`+rows+`]}`, tNone, true).Table
	if len(table.Rows) != 100 || table.CSV == tNone || table.JSON != tNone || table.CopyNote != "The JSON copy is too large." {
		t.Fatalf("csv %d bytes, json %d bytes, note %q", len(table.CSV), len(table.JSON), table.CopyNote)
	}
	if table.RowsLabel != "100 rows" {
		t.Fatalf("rows label = %q", table.RowsLabel)
	}
}

func TestRowsLabels(t *testing.T) {
	t.Parallel()
	cases := map[string]string{`[{"a":1}]`: "1 row", tableOut: "2 rows"}
	for text, want := range cases {
		item := detailTool(tMCP, statusSucceeded, nil)
		if got := openDetail(t, &item, text, tNone, false).Table.RowsLabel; got != want {
			t.Errorf("rows label of %s = %q, want %q", text, got, want)
		}
	}
	table := Table{Rows: make([][]TableCell, 100), TotalRows: 250, Truncated: true}
	if got := rowsLabel(&table); got != "100 of 250 rows" {
		t.Fatalf("a cut table = %q", got)
	}
}

func TestResponseBackstopDegradesToACutText(t *testing.T) {
	t.Parallel()
	item := detailTool(tMCP, statusSucceeded, nil)
	item.View.Text = tableOut
	detail, ok := BuildDetail(&DetailSource{Item: &item, Text: strings.Repeat(tableOut+"\n", 200), Budget: 100})
	if !ok || detail.Text == nil || detail.Table != nil || detail.Cut == nil || !strings.HasPrefix(detail.Cut.Note, strings.TrimSpace(notePrefixTooBig)) {
		t.Fatalf("detail = %s, cut %+v", digest(&detail), detail.Cut)
	}
}

func TestErrorMessageAndDetailsAreCutAndCounted(t *testing.T) {
	t.Parallel()
	big := strings.Repeat("e", 100_000)
	item := detailTool(tMCP, statusSucceeded, nil)
	detail := openDetail(t, &item, `{"error":{"message":"`+big+`","details":"`+big+`"}}`, tNone, false)
	failure := detail.McpError
	if len(failure.Message) > PreviewBytes || len(failure.Details) > PreviewBytes || detail.Cut == nil || detail.Cut.OmittedBytes < 2*(100_000-PreviewBytes) {
		t.Fatalf("message %d bytes, details %d bytes, cut %+v", len(failure.Message), len(failure.Details), detail.Cut)
	}
}

func TestReasonIsOneShortLine(t *testing.T) {
	t.Parallel()
	got := reasonLine("\n  " + strings.Repeat("é", 2000) + "\nsecond line")
	if utf8.RuneCountInString(got) != MaxReasonRunes+1 || !strings.HasSuffix(got, "…") || strings.Contains(got, "\n") {
		t.Fatalf("reason has %d runes", utf8.RuneCountInString(got))
	}
	if got := reasonLine("brief\nlines"); got != "brief" {
		t.Fatalf("reason = %q", got)
	}
}

func TestCommandAndInputCutsAreCounted(t *testing.T) {
	t.Parallel()
	command := `{"command":"echo ` + strings.Repeat("c", 3*PreviewBytes) + `"}`
	item := detailTool(tBash, statusSucceeded, nil)
	detail := openDetail(t, &item, "out", command, false)
	if len(detail.Terminal.Command) > PreviewBytes || detail.Cut == nil || detail.Terminal.CommandPrefix != "$ " {
		t.Fatalf("command %d bytes, cut %+v, prefix %q", len(detail.Terminal.Command), detail.Cut, detail.Terminal.CommandPrefix)
	}
	read := detailTool(tRead, statusSucceeded, nil)
	withInput := openDetail(t, &read, "text", `{"p":"`+strings.Repeat("i", 3*PreviewBytes)+`"}`, false)
	if len(withInput.Input.Text) > PreviewBytes || withInput.Cut == nil {
		t.Fatalf("input %d bytes, cut %+v", len(withInput.Input.Text), withInput.Cut)
	}
}

func TestEveryBodyHoldsOnlyValidUTF8(t *testing.T) {
	t.Parallel()
	for _, tc := range verbCases() {
		item := tc.item
		for _, text := range []string{tc.text, "a\x1b\u00e9b \xff\xfe\x1b[31m\xc3", strings.ReplaceAll(tc.text, "a", "\xffa")} {
			detail, ok := BuildDetail(&DetailSource{Item: &item, Text: text, Input: tc.input})
			if ok {
				assertValidUTF8(t, &detail)
			}
		}
	}
}

// secretRedactor masks two values: a plain one and one with a quote in it, which a JSON text writes escaped.
type secretRedactor struct{}

func (secretRedactor) Redact(text string) string {
	return strings.NewReplacer("SECRET-TOKEN", "[masked]", `p@ss"word`, "[masked]").Replace(text)
}

func TestRedactorRunsOnDecodedFields(t *testing.T) {
	t.Parallel()
	const secret = "SECRET-TOKEN"
	escaped := `p@ss\"word` // how a JSON text writes the second value
	cases := []struct {
		name         string
		tool, status string
		text, input  string
	}{
		{"jira", tJiraTool, statusSucceeded, strings.Replace(jiraIssueOut, "Open the row", `p@ss\"word`, 1), tNone},
		{"mcp error", tMCP, statusFailed, `{"error":{"message":"` + escaped + `","code":"` + secret + `","details":{"k":"` + escaped + `"}}}`, tNone},
		{"table", tMCP, statusSucceeded, `[{"` + secret + `":"` + escaped + `"}]`, tNone},
		{"terminal", tBash, statusFailed, "\x1b[31mSECRET-\x1b[0mTOKEN", `{"command":"echo p@ss\"word"}`},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			// The caller redacts the stored text before it reaches the builder, so its plain values are masked
			// already; what is left is what only decoding shows.
			text, input := strings.ReplaceAll(tc.text, secret, "[masked]"), strings.ReplaceAll(tc.input, secret, "[masked]")
			item := detailTool(tc.tool, tc.status, nil)
			item.View.Text, item.View.Input = text, input
			detail, ok := BuildDetail(&DetailSource{Item: &item, Text: text, Input: input, Full: true, Redactor: secretRedactor{}})
			if !ok {
				t.Fatalf("the item does not open")
			}
			assertNoSecret(t, &detail)
		})
	}
}

func assertNoSecret(t *testing.T, detail *Detail) {
	t.Helper()
	for _, text := range allStrings(detail) {
		if strings.Contains(text, "SECRET-TOKEN") || strings.Contains(text, `p@ss"word`) {
			t.Fatalf("a secret reached the detail: %q in %s", text, digest(detail))
		}
	}
	if table := detail.Table; table != nil {
		for _, copied := range []string{table.CSV, table.JSON} {
			if strings.Contains(copied, "SECRET-TOKEN") || strings.Contains(copied, `p@ss`) {
				t.Fatalf("a copy leaks: %q", copied)
			}
		}
	}
}

// A known value that the stored text writes with JSON escapes is masked after decoding, before the cut can
// split it: S3cr3t-Value&<x>-12345 straddling the 32 KiB cut of an error message.
func TestEscapedSecretStraddlingTheCutIsMasked(t *testing.T) {
	t.Parallel()
	const stored = `S3cr3t-Value\u0026\u003cx\u003e-12345`
	for _, pad := range []int{PreviewBytes - 14, PreviewBytes - 3, PreviewBytes - 30} {
		text := `{"error":{"message":"` + strings.Repeat("m", pad) + stored + `","details":"` + strings.Repeat("d", pad) + stored + `"}}`
		item := detailTool(tMCP, statusFailed, nil)
		detail, ok := BuildDetail(&DetailSource{Item: &item, Text: text, Redactor: knownRedactor{}})
		if !ok {
			t.Fatal("the item does not open")
		}
		for _, field := range []string{detail.McpError.Message, detail.McpError.Details} {
			if strings.Contains(field, "S3cr3t") {
				t.Fatalf("pad %d: the secret leaks: ...%q", pad, field[max(len(field)-30, 0):])
			}
		}
	}
}

type knownRedactor struct{}

func (knownRedactor) Redact(text string) string {
	return strings.ReplaceAll(text, "S3cr3t-Value&<x>-12345", "[masked]")
}

// countingRedactor counts its calls and the bytes it reads.
type countingRedactor struct{ calls, bytes *int }

func (r countingRedactor) Redact(text string) string {
	*r.calls++
	*r.bytes += len(text)
	return text
}

// A full read of a hostile diff (about half a million lines) does not run the redactor over every line.
func TestFullHostileDiffIsNotRedactedLineByLine(t *testing.T) {
	t.Parallel()
	text := "@@ -1,2 +1,2 @@\n" + strings.Repeat("+\n", FullBytes/2-8)
	item := detailTool(tEdit, statusSucceeded, nil)
	calls, read := 0, 0
	var detail Detail
	bytes := allocated(func() {
		detail = openDetailWith(t, &item, &DetailSource{Text: text, Full: true, Redactor: countingRedactor{&calls, &read}})
	})
	t.Logf("hostile diff: %d bytes in, %d redact calls, %.1f MiB allocated, size %d", len(text), calls, float64(bytes)/(1<<20), detail.Size())
	if calls > 20 || bytes > allocBound || detail.Size() > MaxResponseBytes {
		t.Fatalf("%d redact calls, %d MiB allocated, size %d", calls, bytes>>20, detail.Size())
	}
}

func TestReadLabelIsEmptyWithoutTimes(t *testing.T) {
	t.Parallel()
	now := time.Date(2026, 12, 21, 10, 0, 0, 0, time.UTC)
	if readLabel(time.Time{}, now) != tNone || readLabel(now, time.Time{}) != tNone {
		t.Fatal("an unknown time has no label")
	}
}

func TestIndentJSONMatchesTheStandardLayout(t *testing.T) {
	t.Parallel()
	got, ok := indentJSON(`{"a":[1,{"b":"x,]"}],"c":{},"d":[]}`, 1000)
	want := "{\n  \"a\": [\n    1,\n    {\n      \"b\": \"x,]\"\n    }\n  ],\n  \"c\": {},\n  \"d\": []\n}"
	if !ok || got != want {
		t.Fatalf("indent = %q", got)
	}
	if _, ok := indentJSON(`[1,2,3,4,5,6,7,8,9]`, 10); ok {
		t.Fatal("a result over the limit is refused")
	}
}

// Whatever the text, a detail stays under its bounds and holds only UTF-8.
func FuzzBuildDetailStaysBounded(f *testing.F) {
	for _, seed := range []string{"", tableOut, jsonA1, diffOut, textBoom, "a\x1b\u00e9b", nested(200, ""), `{"error":{"message":"m","details":[1]}}`} {
		f.Add(seed, tMCP, true)
		f.Add(seed, tEdit, false)
	}
	f.Fuzz(func(t *testing.T, text, tool string, failed bool) {
		status := statusSucceeded
		if failed {
			status = statusFailed
		}
		item := detailTool(tool, status, nil)
		detail, ok := BuildDetail(&DetailSource{Item: &item, Text: text, Input: text, Full: true})
		if !ok {
			return
		}
		if size := detail.Size(); size > MaxResponseBytes {
			t.Fatalf("a response of %d bytes", size)
		}
		assertValidUTF8(t, &detail)
	})
}
