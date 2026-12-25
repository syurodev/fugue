package transcript

// Seeded generators of the parity vectors' inputs: the same seed gives the same inputs on every run.

import (
	"math/big"
	"strconv"
	"strings"
	"time"
)

// rustRand is splitmix64.
type rustRand struct{ state uint64 }

func (r *rustRand) next() uint64 {
	r.state += 0x9e3779b97f4a7c15
	z := r.state
	z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9
	z = (z ^ (z >> 27)) * 0x94d049bb133111eb
	return z ^ (z >> 31)
}

func (r *rustRand) n(limit int) int {
	var rest big.Int
	return int(rest.Mod(new(big.Int).SetUint64(r.next()), big.NewInt(int64(limit))).Int64())
}

// chance is true one time in n.
func (r *rustRand) chance(n int) bool { return r.n(n) == 0 }

func pick[T any](r *rustRand, values ...T) T { return values[r.n(len(values))] }

// join is up to limit pieces run together.
func (r *rustRand) join(limit int, pieces []string) string {
	var out strings.Builder
	for range r.n(limit + 1) {
		out.WriteString(pick(r, pieces...))
	}
	return out.String()
}

// The pieces of message text. No lookalike letters, percent signs or control characters: the Rust port is
// stricter than Go on those in links (ADR 0010), and the urlpolicy vectors cover them.
func rustProse() []string {
	return []string{
		"`", "``", "```", "~~~", "@", "/", "\\", "a", "b.go", "src", "dir/", ".rs", ":12", ":3-9", "#L4", "http://",
		"https://", "example.com", "github.com/o/r/pull/3", "127.0.0.1", "user:pw@", "![", "[", "](", ")", "(",
		"<", ">", "\"", "'", " ", " ", " ", "\n", "\n\n", "\t", "é", "𝕏", "*", "_", "#", "|", "- ", "1. ", ".",
		",", ";", "?", "=", "&", "mailto:", "a@b.co", "file:///tmp/x.png", "data:image/png;base64,AA", "Makefile",
		"README.md", "src/main.rs", "@src/lib.rs", "~/.ssh/key", "../x.py", "C:\\x\\y.ts", "<img src=\"", "](<",
		".png", "![a](https://img.example.com/a.png)", "[t](./p.md)",
	}
}

func rustTerminal() []string {
	return []string{
		"a", "b c", "\n", "\r", "\t", "\x1b", "\x1b[", "\x1b[0m", "\x1b[1m", "\x1b[2;31m", "\x1b[38;5;3m", "\x1b[38;2;1;2;3m",
		"\x1b[38;7;1m", "\x1b[92m", "\x1b[22m", "\x1b[39m", "\x1b[m", "\x1b[?25l", "\x1b[1 q", "\x1b]0;t\x07",
		"\x1b]8;;u\x1b\\", "\x1b]x", "\x07", "\x1b7", "\x1bé", "é", "m", ";", "1", " ",
	}
}

func rustDiff() []string {
	return []string{
		"diff --git a/x b/x\n", "--- a/x\n", "+++ b/x\n", "+++ b/y\t2026\n", "--- /dev/null\n", "+++ /dev/null\n",
		"rename from old\n", "rename to new\n", "index 1..2\n", "new file mode 100644\n", "@@ -1,2 +1,2 @@\n",
		"@@ -0,0 +1 @@ fn x\n", "@@ -99999999999999999999 +3,4 @@\n", "@@ -5 +5 @@\n", "+add\n", "-del\n", " ctx\n",
		"\n", "\\ No newline at end of file\n", "text\n", "+++x\n", "--x\n", "\r\n", "+é\r\n",
	}
}

// jsonValue is a random JSON text, sometimes broken.
func (r *rustRand) jsonValue(depth int) string {
	space := pick(r, "", "", "", " ", "\n ", "\t")
	key := func() string {
		return pick(r, `"a"`, `"b"`, `"a"`, `"columns"`, `"rows"`, `"error"`, `"isError"`, `"message"`, `"code"`,
			`"details"`, `"data"`, `"content"`, `"text"`, `"type"`, `"key"`, `"fields"`, `"summary"`, `"status"`,
			`"name"`, `"statusCategory"`, `""`, `"é\u0041"`, `"<&>"`, `"issueIdOrKey"`, `"command"`, `"file_path"`,
			`"offset"`, `"limit"`, `"start_line"`, `"end_line"`, `"url"`, `"pattern"`)
	}
	kind := r.n(9)
	if depth > 3 && kind > 4 {
		kind = r.n(5)
	}
	switch kind {
	case 0:
		return space + pick(r, "null", "true", "false") + space
	case 1:
		return space + pick(r, "0", "-1", "3", "12.5", "1e400", "9223372036854775807", "1E+2", "123456789012345678901234567890") + space
	case 2, 3, 4:
		return space + pick(r, `""`, `"x"`, `"null"`, `"a,b"`, `"q\"q"`, `"\n"`, `"é"`, `"\ud800"`, `"\ud83d\ude00"`,
			`"<&>\u2028"`, `"text"`, `"done"`, `"new"`, `"indeterminate"`, `"AB-12"`, `"ab-12"`, `"  padded  "`,
			`"{\"key\":\"AB-1\"}"`, `"\u0000"`, `"/"`, `"\/"`) + space
	case 5, 6:
		parts := make([]string, r.n(4))
		for i := range parts {
			parts[i] = r.jsonValue(depth + 1)
		}
		return space + "[" + strings.Join(parts, ",") + space + "]"
	default:
		parts := make([]string, r.n(5))
		for i := range parts {
			parts[i] = key() + space + ":" + r.jsonValue(depth+1)
		}
		return space + "{" + strings.Join(parts, ",") + space + "}"
	}
}

// brokenJSON cuts or patches a JSON text one time in three.
func (r *rustRand) brokenJSON() string {
	text := r.jsonValue(0)
	if !r.chance(3) || text == "" {
		return text
	}
	at := r.n(len(text))
	for at > 0 && text[at]&0xc0 == 0x80 {
		at--
	}
	if r.chance(2) {
		return text[:at]
	}
	return text[:at] + pick(r, "]", "}", ",", ":", " x", `"`, "[") + text[at:]
}

// table is a tabular JSON text in one of the shapes.
func (r *rustRand) table() string {
	names := []string{`"a"`, `"b"`, `"c,d"`, `"é"`, `"a"`}
	var rows []string
	columns := names[:1+r.n(len(names))]
	explicit := r.chance(2)
	array := explicit && r.chance(2)
	for range r.n(5) {
		var cells []string
		for _, column := range columns {
			value := r.jsonValue(2)
			switch {
			case array:
				cells = append(cells, value)
			case !r.chance(9):
				cells = append(cells, column+":"+value)
			}
		}
		if array {
			rows = append(rows, "["+strings.Join(cells, ",")+"]")
		} else {
			rows = append(rows, "{"+strings.Join(cells, ",")+"}")
		}
	}
	list := "[" + strings.Join(rows, ",") + "]"
	if explicit {
		return `{"columns":[` + strings.Join(columns, ",") + `],"rows":` + list + "}"
	}
	return list
}

// rustWords splits a list written one entry per bar.
func rustWords(list string) []string { return strings.Split(list, "|") }

func rustTools() []string {
	return rustWords("Bash|Read|Write|Edit|MultiEdit|Grep|Glob|LS|WebFetch|WebSearch|Task|Agent|" +
		"TodoWrite|delete_file|remove_file|create_file|list_dir|find_by_name|search_web|" +
		"run_command|readFile|HTTPServerFetch|SendMessage|tools|mcp__atlassian__getJiraIssue|" +
		"mcp__Atlassian_Rovo__getjiraissue|mcp__x__list|mcp__|unknown||Ünicode读Tool|view2File")
}

// input is a tool input, mostly the JSON a vendor sends.
func (r *rustRand) input() string {
	switch r.n(8) {
	case 0:
		return ""
	case 1:
		return pick(r, "plain description", "{broken", "  ")
	case 2:
		return r.brokenJSON()
	}
	fields := []string{
		`"file_path":` + pick(r, `"/a/b.go"`, `""`, `"  "`, `"c d.rs"`), `"path":"/p"`, `"command":` + pick(r, `"ls -la"`, `"a \\\n  b\nc"`, `"a\\\r\n\\\n\\\n x"`, `"   "`, `"echo <x> && y"`),
		`"cmd":"make"`, `"pattern":"fo+"`, `"query":"q x"`, `"url":"https://example.com/a"`, `"description":"do it"`,
		`"offset":` + pick(r, "5", "0", "-3", "2.9", "1e30", `"7"`), `"limit":` + pick(r, "10", "0", "1", "1e19"),
		`"start_line":3`, `"end_line":` + pick(r, "3", "9", "1"), `"directory":"/d"`, `"issueIdOrKey":` + pick(r, `"ab-12"`, `"AB-13"`, `"x"`),
	}
	var chosen []string
	for _, field := range fields {
		if r.chance(5) {
			chosen = append(chosen, field)
		}
	}
	return "{" + strings.Join(chosen, ",") + "}"
}

func (r *rustRand) body() string {
	switch r.n(12) {
	case 0, 1:
		return ""
	case 2:
		return pick(r, "compacting", " compacting ", "Unsupported kind ×3", "x ×0", "x × 4", "a\nb ×2",
			"Context compacted (123456 tokens before)\n\nThe summary.", "Context compacted (many tokens before)",
			"The vendor process exited by itself with exit code -9.\n\nlast lines", "one\ntwo\nthree", "/review now",
			"[completed] a\n[done] b\n[in_progress] c\n[pending] d\ne", "src/a.go:12:hit\nb.go:x\nc:9\n\n d ")
	case 3:
		return r.join(20, rustDiff())
	case 4:
		return r.join(20, rustTerminal())
	case 5:
		return r.table()
	case 6:
		return r.brokenJSON()
	case 7:
		return `{"key":"AB-12","fields":{"summary":"S","status":{"name":"Doing","statusCategory":{"key":"indeterminate"}}}}`
	case 8:
		return `[{"type":"text","text":"{\"key\":\"AB-12\",\"fields\":{\"summary\":\"S\",\"status\":{\"name\":\"N\",\"statusCategory\":{\"key\":\"done\"}}}}"}]`
	case 9:
		return pick(r, rustResultTexts()...)
	default:
		return r.join(30, rustProse())
	}
}

func rustKinds() []Kind {
	return []Kind{
		UserMessage, AssistantMessage, AssistantMessage, Reasoning, Reasoning, ToolCall, ToolCall, ToolCall, ToolCall,
		ToolCall, FileChange, Approval, Plan, Subagent, Subagent, Command, TeamProposal, TaskLink, Usage, Quota,
		Notice, Notice, TurnDiff, Kind("mystery"),
	}
}

func rustEpoch() time.Time { return time.Date(2026, 12, 6, 23, 59, 50, 0, time.UTC) }

// rustUint is a count of the generators, never negative, as the unsigned number a row holds.
func rustUint(count int) uint64 {
	var out big.Int
	return out.SetInt64(int64(count)).Uint64()
}

// item is one row item; turn and sequence place it in a window.
func (r *rustRand) item(turn string, sequence int) RowItem {
	item := RowItem{
		ID: "i" + strconv.Itoa(sequence), TurnID: turn, Kind: pick(r, rustKinds()...), Sequence: rustUint(sequence), Revision: 1 + r.next()%3,
		Streaming: r.chance(8), Locked: r.chance(15),
	}
	if r.chance(10) {
		item.TurnOrigin = pick(r, "lead", "fugue", "user")
	}
	if !r.chance(4) {
		item.CreatedAt = rustEpoch().Add(time.Duration(sequence*1700+r.n(900)) * time.Millisecond)
		if !r.chance(4) {
			item.UpdatedAt = item.CreatedAt.Add(time.Duration(r.n(200000)-500) * time.Millisecond)
		}
	}
	meta := &item.Meta
	meta.Tool = pick(r, rustTools()...)
	meta.Status = pick(r, "succeeded", "succeeded", "succeeded", "running", "pending", "waiting", "failed", "denied", "cancelled", "partial", "")
	meta.TaskID = pick(r, "", "", "", "", "", "k1", "k2", "i2", "i5")
	if r.chance(3) {
		meta.DurationMillis = pick[int64](r, 1, 400, 999, 1000, 1499, 59999, 60000, 3601000)
	}
	r.meta(meta, item.Kind)
	r.view(&item.View, item.Kind)
	return item
}

func (r *rustRand) meta(meta *RowMeta, kind Kind) {
	meta.ChangeKind = pick(r, "", "add", "Create", "created", "delete", "REMOVE", "modify")
	if r.chance(8) {
		meta.RequestKind = pick(r, "question", "tool")
	}
	if r.chance(6) {
		meta.Decision = "allow"
	}
	if kind == Notice || r.chance(10) {
		meta.Code = pick(r, "hook", "hook", "compacted", "compact_failed", "status", "vendor_exit", "code_change_published",
			"unsupported_event", "answer_unacknowledged", "timeout", "")
		meta.Level = pick(r, "", "info", "warning", "error")
	}
	meta.ReasoningState = pick(r, "plain", "plain", "plain", "redacted", "")
	meta.Model = pick(r, "", "", "claude-sonnet-4-6", "claude-opus-5-6-20261001", "<synthetic>", "gpt-x", " claude-haiku-5 ")
	if kind == ToolCall && r.chance(12) {
		meta.Resumes = pick(r, "i1", "i3", "i4", "outside", "missing")
	}
	if r.chance(4) {
		code := pick(r, 0, 1, 2, -1, 127)
		meta.ExitCode = &code
	}
	meta.LinesAdded, meta.LinesRemoved = int64(r.n(3)*r.n(40)), int64(r.n(2)*r.n(9))
	if r.chance(4) {
		meta.StepCount = int64(r.n(5))
	}
	if kind == Usage {
		meta.InputTokens = pick[int64](r, 0, 3, 900, 1049, 9950, 10500, 999999, 1000000, 25000000)
		meta.OutputTokens = int64(r.n(2000))
	}
	if kind == TurnDiff {
		meta.FilesAdded, meta.FilesModified, meta.FilesDeleted, meta.FilesRenamed = int64(r.n(2)), int64(r.n(3)), 0, int64(r.n(2)*r.n(2))
		meta.Overlapped = r.chance(4)
	}
	r.origin(meta, kind)
}

// origin is where a row's work came from, and the step of a plan.
func (r *rustRand) origin(meta *RowMeta, kind Kind) {
	meta.Background = r.chance(4)
	meta.Origin = pick(r, "", "", "", "lead", "fugue")
	if r.chance(10) {
		meta.WorkerID = pick(r, "0E9A1B2C-3d4e-5f60-a7b8-c9d0e1f2a3b4", "not-a-uuid")
	}
	if kind == Plan {
		meta.CurrentStep = int64(r.n(6))
	}
}

func (r *rustRand) view(view *RowView, kind Kind) {
	view.Text = r.body()
	if r.chance(3) {
		view.Title = pick(r, "A title", "  ", "src/x.go", "Explore", "a  b\n c")
	}
	view.Input = r.input()
	if r.chance(10) {
		view.Link = pick(r, "https://github.com/o/r/pull/1", "http://github.com/o", "https://127.0.0.1/x")
	}
	if kind == FileChange || kind == TurnDiff {
		if r.chance(2) {
			view.Files = []FileSummary{{Header: pick(r, "", "a.go"), Added: r.n(5), Removed: r.n(5)}}
		}
	}
	if kind == Plan && r.chance(2) {
		view.Steps = []string{" one ", "[done] two", "three", ""}[:r.n(5)]
	}
	if kind == Notice && r.chance(2) {
		view.Hook = &RowHook{
			Name: pick(r, "", "SessionStart:startup", " a : b "), Event: pick(r, "", "SessionStart", "Stop"),
			Outcome: pick(r, "", "success", "error"), ExitCode: r.n(3), Answered: r.chance(2),
		}
	}
	if r.chance(10) {
		code := r.n(3)
		view.ExitCode = &code
	}
	if r.chance(10) {
		view.Truncated, view.OmittedBytes = true, pick[int64](r, 0, 7, -1)
	}
}

// window is a run of items over a few turns.
func (r *rustRand) window(limit int) []RowItem {
	items := make([]RowItem, 0, limit)
	turn := 1
	for i := range 1 + r.n(limit) {
		if r.chance(7) {
			turn++
		}
		items = append(items, r.item("t"+strconv.Itoa(turn), i+1))
		// Neighbours of one verb, so folds happen.
		if last := items[len(items)-1]; last.Kind == ToolCall && r.chance(5) {
			for range r.n(5) {
				copied := last
				copied.ID = last.ID + "c" + strconv.Itoa(len(items))
				copied.Sequence = uint64(len(items) + 1)
				items = append(items, copied)
			}
		}
	}
	return items
}
