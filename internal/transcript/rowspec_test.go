package transcript

import "testing"

func toolItem(tool, input, status string) RowItem {
	return RowItem{
		ID: "t1", TurnID: "t1", Kind: ToolCall, Sequence: 1,
		Meta: RowMeta{Tool: tool, Status: status}, View: RowView{Input: input},
	}
}

func TestCommandTitle(t *testing.T) {
	t.Parallel()
	tests := []struct{ name, in, want string }{
		{"joins a backslash continuation", "git checkout ed945d9f^ -- \\\n  core/A.java \\\n  core/B.java", "git checkout ed945d9f^ -- core/A.java core/B.java"},
		{"joins a CRLF continuation", "git checkout ed945d9f^ -- \\\r\n    core/A.java", "git checkout ed945d9f^ -- core/A.java"},
		{"keeps the first line of plain newlines", "echo   one\necho two", "echo one"},
		{"collapses whitespace", "  ls\t-la  \n", "ls -la"},
		{"leaves one line", cmdGoTest, cmdGoTest},
		{"leaves empty", "", ""},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if got := CommandTitle(tt.in); got != tt.want {
				t.Fatalf("CommandTitle(%q) = %q, want %q", tt.in, got, tt.want)
			}
		})
	}
}

func TestRowTitleIsTheCommandTitleAndGroupHeader(t *testing.T) {
	t.Parallel()
	command := "git checkout ed945d9f^ -- \\\n  core/A.java"
	item := toolItem(toolBash, `{"command":"git checkout ed945d9f^ -- \\\n  core/A.java"}`, statusRunning)
	spec := InspectRow(&item)
	if spec.Query != "git checkout ed945d9f^ -- core/A.java" || spec.Command != command {
		t.Fatalf("query %q command %q", spec.Query, spec.Command)
	}
	specs := map[string]RowSpec{item.ID: spec}
	if got := currentStep([]*RowItem{&item}, specs); got != "Running git checkout ed945d9f^ -- core/A.java" {
		t.Fatalf("header %q", got)
	}
}

func TestVerbOfARunningRow(t *testing.T) {
	t.Parallel()
	tests := []struct{ tool, input, status, label string }{
		{toolBash, cmdLS, statusRunning, labelRunning},
		{toolBash, cmdLS, statusPending, labelRunning},
		{toolBash, cmdLS, statusSucceeded, "Ran"},
		{toolBash, cmdLS, statusFailed, "Ran"},
		{toolRead, inputA, statusRunning, "Reading"},
		{toolRead, inputA, statusSucceeded, toolRead},
		{toolGrep, `{"pattern":"x"}`, statusRunning, "Searching"},
		{"WebFetch", `{"url":"https://a.test"}`, statusRunning, "Fetching"},
		{"Edit", inputA, statusRunning, "Edited"},
	}
	for _, tt := range tests {
		t.Run(tt.tool+"/"+tt.status, func(t *testing.T) {
			t.Parallel()
			item := toolItem(tt.tool, tt.input, tt.status)
			if got := InspectRow(&item).Label; got != tt.label {
				t.Fatalf("label %q, want %q", got, tt.label)
			}
		})
	}
}

func TestIsRunningIsTheTestOfTheGroupHeader(t *testing.T) {
	t.Parallel()
	running, failed, done := toolItem(toolBash, cmdLS, statusRunning), toolItem(toolBash, cmdLS, statusFailed), toolItem(toolBash, cmdLS, statusSucceeded)
	if !running.IsRunning() || failed.IsRunning() {
		t.Fatal("running and failed read wrong")
	}
	for _, tt := range []struct {
		item RowItem
		want string
	}{{running, "Running ls"}, {done, "Ran ls"}} {
		spec := InspectRow(&tt.item)
		if got := currentStep([]*RowItem{&tt.item}, map[string]RowSpec{tt.item.ID: spec}); got != tt.want {
			t.Fatalf("header %q, want %q", got, tt.want)
		}
	}
}

func TestSubagentRow(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name         string
		status       string
		title, input string
		label, query string
	}{
		{"named by its description, not its type", statusSucceeded, typeGeneral, "scan the repo", "Ran subagent", "scan the repo"},
		{"falls back to the type and reads running", statusRunning, typeGeneral, "", "Running subagent", typeGeneral},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			item := RowItem{ID: "s1", Kind: Subagent, Meta: RowMeta{Status: tt.status}, View: RowView{Title: tt.title, Input: tt.input}}
			spec := InspectRow(&item)
			if spec.Verb != VerbSubagent || spec.Label != tt.label || spec.Query != tt.query {
				t.Fatalf("got %+v", spec)
			}
		})
	}
}

func TestClassifyTool(t *testing.T) {
	t.Parallel()
	tests := map[string]string{
		toolBash: VerbRan, "readFile": VerbRead, "ReadFile": VerbRead, "WebFetch": VerbFetched, "web_search": VerbWeb,
		"ls": VerbListed, "tools": VerbCalled, "category": VerbCalled, "create_file": VerbCreated, "TodoWrite": VerbPlan,
		toolTask: VerbSubagent, "mcp__jira__search": VerbCalled, toolGrep: VerbSearched, "HTTPServer": VerbFetched, "": VerbCalled,
	}
	for name, want := range tests {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			if got := classifyTool(name); got != want {
				t.Fatalf("classifyTool(%q) = %q, want %q", name, got, want)
			}
		})
	}
}

func TestResultCell(t *testing.T) {
	t.Parallel()
	one, zero := 1, 0
	tests := []struct {
		name   string
		meta   RowMeta
		stream bool
		want   string
		danger bool
	}{
		{statusRunning, RowMeta{Status: statusRunning}, false, "running…", false},
		{nameStreaming, RowMeta{Status: statusSucceeded}, true, "running…", false},
		{statusDenied, RowMeta{Status: statusDenied}, false, statusDenied, false},
		{"failed with exit", RowMeta{Status: statusFailed, ExitCode: &one}, false, "exit 1", true},
		{"failed with code", RowMeta{Status: statusFailed, Code: outcomeTimeout}, false, outcomeTimeout, true},
		{"failed bare", RowMeta{Status: statusFailed}, false, statusFailed, true},
		{"zero exit shows the duration", RowMeta{Status: statusSucceeded, ExitCode: &zero, DurationMillis: 1500}, false, "2s", false},
		{"non-zero exit of a succeeded call", RowMeta{Status: statusSucceeded, ExitCode: &one}, false, "exit 1", true},
		{"nothing known", RowMeta{Status: statusSucceeded}, false, "", false},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			item := RowItem{Meta: tt.meta, Streaming: tt.stream}
			got, danger := resultText(&item)
			if got != tt.want || danger != tt.danger {
				t.Fatalf("got %q %v, want %q %v", got, danger, tt.want, tt.danger)
			}
		})
	}
}

func TestFormatDurationAndSummaryLabel(t *testing.T) {
	t.Parallel()
	for ms, want := range map[int64]string{0: "1ms", 850: "850ms", 1000: "1s", 12_400: "12s", 59_600: "1m 0s", 125_000: "2m 5s"} {
		if got := FormatDuration(ms); got != want {
			t.Errorf("FormatDuration(%d) = %q, want %q", ms, got, want)
		}
	}
	for verb, want := range map[string]string{
		VerbRead: "Read 4 files", VerbEdited: "Edited 4 files", VerbRan: labelRan4, VerbHook: "Ran 4 hooks",
		VerbWeb: "Searched the web 4 times", VerbCalled: "Used 4 tools", VerbListed: "Listed 4 folders",
	} {
		if got := SummaryLabel(verb, 4); got != want {
			t.Errorf("SummaryLabel(%q) = %q, want %q", verb, got, want)
		}
	}
}

func TestWaitingRows(t *testing.T) {
	t.Parallel()
	ask := RowItem{ID: "q", Kind: ToolCall, Meta: RowMeta{RequestKind: "question", Status: statusWaiting}, View: RowView{Title: "Which one?"}}
	spec := InspectRow(&ask)
	if spec.Verb != VerbQuestion || !spec.Warning || spec.Action != "Answer" || spec.Opens || spec.Query != "Which one?" {
		t.Fatalf("question: %+v", spec)
	}
	approved := RowItem{ID: "a", Kind: Approval, Meta: RowMeta{Decision: "allow"}, View: RowView{Title: "rm"}}
	if got := InspectRow(&approved); got.Label != "Approval (allow)" || got.Warning || got.Action != "" {
		t.Fatalf("decided approval: %+v", got)
	}
}

func TestWhatOpens(t *testing.T) {
	t.Parallel()
	read := toolItem(toolRead, `{"file_path":"a.go","offset":10,"limit":5}`, statusSucceeded)
	if got := InspectRow(&read); got.Lines != "10-14" || got.Path != "a.go" || !got.Opens {
		t.Fatalf("read: %+v", got)
	}
	deleted := RowItem{ID: "d", Kind: FileChange, Meta: RowMeta{ChangeKind: "delete", LinesRemoved: 3}, View: RowView{Title: "x.go", Text: "diff"}}
	if got := InspectRow(&deleted); got.Verb != VerbDeleted || got.Opens || got.Removed != 3 {
		t.Fatalf("deleted: %+v", got)
	}
}
