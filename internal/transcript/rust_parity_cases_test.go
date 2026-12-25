package transcript

import (
	"encoding/json"
	"math"
	"strings"
	"testing"
	"time"
)

// rustCase is one vector: what a reader is given and what this package makes of it.
type rustCase struct {
	In   map[string]any `json:"in"`
	Want any            `json:"want"`
}

// rustPage is the page of one subagent run, and its transcript.
type rustPage struct {
	More  bool `json:"more"`
	Older bool `json:"older"`
	Want  any  `json:"want,omitempty"`
}

// rustAdd adds a text vector and returns what it is given, so a case can say more.
type rustAdd func(reader, text string, want any) map[string]any

// TestRowVectorsForTheRustPortAreCurrent covers the rows, the groups and the subagent view.
func TestRowVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	r := &rustRand{state: 619}
	windows := rustEdgeWindows()
	for range 80 {
		windows = append(windows, r.window(14))
	}
	cases := make([]any, 0, len(windows))
	for _, items := range windows {
		cases = append(cases, r.rowCase(t, items))
	}
	checkRustVectors(t, "rows.json", cases)
}

func (r *rustRand) rowCase(t *testing.T, items []RowItem) rustCase {
	t.Helper()
	options, zoneSeconds := r.options(items)
	fallback := r.n(3) * r.n(60)
	given := *options
	if zoneSeconds != 0 {
		given.Zone = time.FixedZone("z", zoneSeconds)
	}
	view := ExtractSubagents(items, int64(fallback))
	projection := Project(items, &given)
	// Nil when there is no run, so the vector says null.
	var pages, runs []rustPage
	if count := len(view.Runs); count > 0 {
		pages, runs = make([]rustPage, 0, count), make([]rustPage, 0, count)
	}
	for i := range view.Runs {
		page := rustPage{Older: r.chance(3), More: r.chance(3)}
		transcript, _ := view.SubagentTranscript(view.Runs[i].ID, given.Zone, SubagentPage{Older: page.Older, More: page.More})
		pages = append(pages, page)
		page.Want = transcript
		runs = append(runs, page)
	}
	input := map[string]any{"items": items, "options": options, "zoneSeconds": zoneSeconds, "fallback": fallback, "pages": pages}
	want := map[string]any{"projection": projection, "subagents": view, "transcripts": runs}
	return rustCase{In: input, Want: rustValue(t, want)}
}

func (r *rustRand) options(items []RowItem) (*ProjectOptions, int) {
	options := &ProjectOptions{
		Vendor: pick(r, "claude", "codex", "agy", ""), Running: r.chance(3), NoFooters: r.chance(8),
		PartialTurn: r.chance(5), OpenTailTurn: r.chance(6),
	}
	if r.chance(4) {
		options.MultiAgentCommands = rustWords("review|plan")
	}
	if r.chance(5) {
		options.KnownParents = map[string]string{"k1": "far", "i2": "i99"}
	}
	if r.chance(4) {
		outside := r.item("t0", 900)
		outside.ID = "outside"
		outside.Kind = pick(r, Subagent, Subagent, ToolCall)
		outside.View.Title = pick(r, "Explore the code", strings.Repeat("long title é ", 12), "")
		options.Resumed = map[string]RowItem{"outside": outside}
	}
	if options.PartialTurn && r.chance(2) {
		for i := range r.n(6) {
			older := r.item(items[0].TurnID, 500+i)
			older.ID = "o" + older.ID
			options.Older = append(options.Older, older)
		}
	}
	if r.chance(6) {
		options.TextBudget = pick[int32](r, 1, 40, 200, -5)
	}
	return options, pick(r, 0, 0, 25200, -12600)
}

// TestDetailVectorsForTheRustPortAreCurrent covers the bodies of an opened row.
func TestDetailVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	r := &rustRand{state: 547}
	var cases []any
	for len(cases) < 240 {
		if vector, ok := r.detailCase(t); ok {
			cases = append(cases, vector)
		}
	}
	for _, source := range rustEdgeSources() {
		cases = append(cases, rustEdgeDetailCase(t, source))
	}
	checkRustVectors(t, "detail.json", cases)
}

// detailCase is a random source. Most sources that open nothing are not kept.
func (r *rustRand) detailCase(t *testing.T) (rustCase, bool) {
	t.Helper()
	item := r.item("t1", 1)
	text, input := r.body(), r.input()
	unit, times := "", 0
	if r.chance(20) {
		unit, times = pick(r, "line é\n", "x", "+add\n", "a.go:3:hit\n"), pick(r, 500, 5000, 40000)
		text = ""
	}
	if r.chance(30) {
		text += pick(r, "\xff", "\xc3", "a\xf0\x28\x8c")
	}
	// A long text is written as its unit and count, then what follows it.
	source := r.detailSource(&item, strings.Repeat(unit, times)+text, input)
	if _, ok := BuildDetail(source); !ok && !r.chance(8) {
		return rustCase{}, false
	}
	return rustDetailCase(t, source, text, unit, times), true
}

func (r *rustRand) detailSource(item *RowItem, text, input string) *DetailSource {
	source := &DetailSource{Item: item, Vendor: pick(r, "claude", "codex"), Text: text, Input: input, Full: r.chance(4)}
	if r.chance(3) {
		source.Redactor = rustMask{}
	}
	if r.chance(3) {
		source.Now = rustEpoch().Add(pick[time.Duration](r, 0, time.Second, 90*time.Second, 2*time.Hour, 49*time.Hour))
	}
	if r.chance(25) {
		source.Budget = pick(r, 1100, 3000)
	}
	return source
}

// rustEdgeDetailCase writes a long source of one repeated line as that line and a count.
func rustEdgeDetailCase(t *testing.T, source *DetailSource) rustCase {
	t.Helper()
	text := source.Text
	line, _, found := strings.Cut(text, "\n")
	if times := strings.Count(text, "\n"); len(text) > 500 && found && strings.Repeat(line+"\n", times) == text {
		return rustDetailCase(t, source, "", line+"\n", times)
	}
	return rustDetailCase(t, source, text, "", 0)
}

func rustDetailCase(t *testing.T, source *DetailSource, text, unit string, times int) rustCase {
	t.Helper()
	in := map[string]any{"item": source.Item, "full": source.Full, "budget": source.Budget, "redact": source.Redactor != nil}
	rustText(in, "vendor", source.Vendor)
	rustText(in, "text", text)
	rustText(in, "input", source.Input)
	if times > 0 {
		in["unit"], in["times"] = unit, times
	}
	if !source.Now.IsZero() {
		in["now"] = source.Now
	}
	var want any
	if detail, ok := BuildDetail(source); ok {
		want = map[string]any{"detail": detail, "size": detail.Size()}
	}
	return rustCase{In: in, Want: rustValue(t, want)}
}

// TestTextVectorsForTheRustPortAreCurrent covers the readers of untrusted text one at a time.
func TestTextVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	r := &rustRand{state: 238}
	var cases []any
	add := rustAdd(func(reader, text string, want any) map[string]any {
		in := map[string]any{"reader": reader}
		rustText(in, "text", text)
		cases = append(cases, rustCase{In: in, Want: rustValue(t, want)})
		return in
	})
	r.proseCases(add)
	rustFixedCases(add)
	r.terminalCases(add)
	r.structuredCases(add)
	rustNumberCases(add)
	rustTimeCases(add)
	rustViewCases(r, add)
	checkRustVectors(t, "text.json", cases)
}

func (r *rustRand) proseCases(add rustAdd) {
	for range 160 {
		prose := r.join(40, rustProse())
		user := r.chance(2)
		reader := "annotate"
		if user {
			reader = "annotateUser"
		}
		add(reader, prose, AnnotateText(prose, user))
		code := r.join(6, rustProse())
		if ref, ok := ParseFileRef(code); ok || r.chance(20) {
			add("fileRef", code, map[string]any{"ok": ok, "ref": ref})
		}
		limit := 1 + r.n(5)
		found, more := FindMentions(prose, limit)
		add("mentions"+itoa(int64(limit)), prose, map[string]any{"found": found, "more": more})
	}
}

func rustFixedCases(add rustAdd) {
	for _, prose := range rustEdgeProse() {
		add("annotate", prose, AnnotateText(prose, false))
		add("annotateUser", prose, AnnotateText(prose, true))
		found, more := FindMentions(prose, 2)
		add("mentions2", prose, map[string]any{"found": found, "more": more})
	}
	for _, code := range rustEdgeCodes() {
		ref, ok := ParseFileRef(code)
		add("fileRef", code, map[string]any{"ok": ok, "ref": ref})
	}
	add("wording", "", DefaultSubagentWording())
	add("lockedDetail", "", LockedDetail())
}

func (r *rustRand) terminalCases(add rustAdd) {
	for range 90 {
		terminal := r.join(30, rustTerminal())
		plain, spans := StripANSI(terminal)
		add("ansi", terminal, map[string]any{"text": plain, "spans": spans})
		diff := r.join(25, rustDiff())
		add("diff", diff, ParseUnifiedDiff(diff, "fallback.txt"))
		command := r.join(14, []string{"a", " ", "\\", "\n", "\r\n", "\\\n", "\\\r\n", "\t", "é", "\r"})
		add("command", command, CommandTitle(command))
		name := r.join(4, rustWords("read|File|_|-|.|HTTP|Server|ls|LS|web|Search|2|é|É| |mcp__|MCP__|todo|write|create|file"))
		add("toolVerb", name, classifyTool(name))
	}
}

func (r *rustRand) structuredCases(add rustAdd) {
	for range 160 {
		text := r.brokenJSON()
		if r.chance(2) {
			text = r.table()
		}
		rustJSONCases(text, pick(r, 0, 1, 3, MaxTableRows), add)
		status := pick(r, "failed", " Error ", "succeeded", "timeout", "")
		failure, ok := ParseMcpError("mcp__x__y", status, text)
		add("mcpError:"+status, text, map[string]any{"ok": ok, "error": failure})
		card, isCard := ParseJiraIssue(text)
		add("jira", text, map[string]any{"ok": isCard, "card": card})
		input := parseToolInput(text)
		add("toolInput", text, map[string]any{
			"filePath": input.FilePath, "command": input.Command, "pattern": input.Pattern,
			"directory": input.Directory, "url": input.URL, "description": input.Description,
			"startLine": input.StartLine, "endLine": input.EndLine,
		})
	}
}

func rustNumberCases(add rustAdd) {
	for _, millis := range []int64{math.MinInt64, -1, 0, 1, 999, 1000, 1499, 1500, 59499, 59500, 90000, math.MaxInt64 - 500} {
		add("duration", itoa(millis), FormatDuration(millis))
		add("tokens", itoa(millis), FormatTokenCount(millis))
	}
}

func rustTimeCases(add rustAdd) {
	for _, stamp := range []string{
		"2026-12-06T07:32:00Z", "2026-12-06T07:32:00.5+07:00", "2026-12-06T07:32:00.123456789-03:30", "2026-02-29T00:00:00Z",
		"2024-02-29T23:59:59.000000001Z", "1969-12-31T23:59:59.9Z", "0001-01-01T00:00:01Z", "2026-12-06 07:32:00Z", "2026-12-06T07:32:00",
		"2026-13-01T00:00:00Z", "2026-12-06T24:00:00Z", "", "x",
		// The zero time, which reads as unknown, in two zones, and the instant after it.
		"0001-01-01T00:00:00Z", "0001-01-01T01:00:00+01:00", "0001-01-01T00:00:00.000000001Z",
	} {
		parsed := ParseRowTime(stamp)
		var want any
		if !parsed.IsZero() {
			want = map[string]any{"seconds": parsed.Unix(), "nanos": parsed.Nanosecond()}
		}
		add("time", stamp, want)
	}
}

// rustTable is a table with its copies, at the host's limit and at small ones.
type rustTable struct {
	CSV     string `json:"csv"`
	CSVOK   bool   `json:"csvOK"`
	JSON    string `json:"json"`
	JSONOK  bool   `json:"jsonOK"`
	Short   string `json:"short"`
	ShortOK bool   `json:"shortOK"`
	Small   string `json:"small"`
	SmallOK bool   `json:"smallOK"`
	Table   any    `json:"table"`
}

// rustCopy is a copy, or nothing when it is over its limit: Go still returns the CSV text when only its
// last row crosses the limit.
func rustCopy(text string, ok bool) (string, bool) {
	if !ok {
		return "", false
	}
	return text, true
}

func rustTableCase(text string, rows int) any {
	table, ok := ParseTabular(text, rows)
	if !ok {
		return nil
	}
	want := rustTable{Table: table}
	want.CSV, want.CSVOK = rustCopy(table.CSV(MaxCopyBytes))
	want.JSON, want.JSONOK = rustCopy(table.JSON(MaxCopyBytes))
	want.Short, want.ShortOK = rustCopy(table.CSV(20))
	want.Small, want.SmallOK = rustCopy(table.JSON(40))
	return want
}

func rustJSONCases(text string, rows int, add rustAdd) {
	add("table"+itoa(int64(rows)), text, rustTableCase(text, rows))
	pretty, ok := PrettyJSON(text)
	add("pretty", text, map[string]any{"ok": ok, "text": pretty})
	var decoded string
	// The Go writer of a value the host decoded, numbers as written: sorted keys, its own escapes.
	dec := json.NewDecoder(strings.NewReader(strings.TrimSpace(text)))
	dec.UseNumber()
	var value any
	if _, valid := decodeAny(text); valid && dec.Decode(&value) == nil {
		decoded = compactJSON(value)
	}
	add("compact", text, decoded)
}

type rustMask struct{}

func (rustMask) Redact(text string) string { return strings.ReplaceAll(text, "SECRET", "[redacted]") }

func rustViewCases(r *rustRand, add rustAdd) {
	for _, unit := range []string{"diff --git a b\n+x\n-y\n+++ b\n--- a\n", "+x\n-y\n z\n"} {
		add("view2", unit, BuildView(ViewDiff, strings.Repeat(unit, 600), rustMask{}))["times"] = 600
	}
	pieces := []string{"a", "é", "𝕏", "\t", "\n", "+x\n", "-y\n", "diff --git a b\n", "+++ b\n", "--- a\n", "SECRET"}
	for i := range 18 {
		kind := ViewKind(i % 3)
		unit, times := r.join(12, pieces), 1
		if i%2 == 0 {
			unit += "\n"
			times = min(pick(r, 100, 2001, 20000), 200_000/len(unit))
		}
		text := strings.Repeat(unit, times)
		add("view"+itoa(int64(kind)), unit, BuildView(kind, text, rustMask{}))["times"] = times
		limit := pick(r, 0, 1, 5, 9, 100, 1<<20)
		stored, truncated, size := FitStorage([]byte(text), limit)
		add("fit"+itoa(int64(limit)), unit, map[string]any{"stored": string(stored), "truncated": truncated, "size": size})["times"] = times
	}
}
