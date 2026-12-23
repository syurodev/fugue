package transcript

import (
	"encoding/json"
	"math"
	"strings"
	"unicode"
)

// Verbs name how a work item reads as a row (desktop-app §5.4, v0.10 table).
const (
	VerbRead      = "read"
	VerbEdited    = "edited"
	VerbCreated   = "created"
	VerbDeleted   = "deleted"
	VerbSearched  = "searched"
	VerbListed    = "listed"
	VerbRan       = "ran"
	VerbFetched   = "fetched"
	VerbWeb       = "web"
	VerbSubagent  = "subagent"
	VerbPlan      = "plan"
	VerbApproval  = "approval"
	VerbQuestion  = "question"
	VerbHook      = "hook"
	VerbCalled    = "called"
	verbThought   = "thought"
	actionInbox   = "Open inbox"
	actionAnswer  = "Answer"
	runningResult = "running…"
)

// RowSpec is the presentation of one item: what the row says and which controls it has. It is computed from
// the item alone, so it is the same in a page, a group and a live update.
type RowSpec struct {
	Verb, Label                                 string
	Path, Lines, Query, Dir, Command, URL, Tool string
	Added, Removed                              int64
	Warning                                     bool
	Action                                      string
	Object                                      string
	Result                                      string
	ResultDanger, Running, Opens                bool
	StatusLine                                  string
	Tally                                       int64
	Hidden                                      bool
	Detail                                      RowDetail
	// DetailLoading and DetailFailed are the wording of the two states of opening the row (TranscriptItemDetail
	// is a call); set only when the row opens.
	DetailLoading, DetailFailed string
	// Annotations is what the host read in the text of a user or assistant message; nil for other items.
	Annotations *TextAnnotations
	// OriginLabel is the header of a user message from the team lead or from the app; empty otherwise.
	OriginLabel string
	// Chips are the read-only tags of the row.
	Chips []RowChip
	// TaskID, CanStop and CanBackground are the control facts of a running tool or subagent (FUG-548); see
	// applyTaskControl. They are zero on every other row.
	TaskID                 string
	CanStop, CanBackground bool
	// ResumedRunID is the subagent run a SendMessage row brought back (FUG-592); a client opens it on a press.
	// Empty on every other row and when the run cannot be found in the session; see applyResumedRun.
	ResumedRunID string
}

// RowDetail holds the typed summary of the kinds that read as quiet rows; at most one field is set.
type RowDetail struct {
	Hook       *HookSummary
	Compacted  *CompactedSummary
	VendorExit *VendorExitSummary
	CodeChange *CodeChangeSummary
	TurnDiff   *TurnDiffSummary
	Reasoning  *ReasoningSummary
	Plan       *PlanSummary
	Notice     *NoticeSummary
}

type toolInput struct {
	FilePath, Command, Pattern, Directory, URL, Description string
	StartLine, EndLine                                      int64
}

func stringField(object map[string]any, keys ...string) string {
	for _, key := range keys {
		if value, ok := object[key].(string); ok && strings.TrimSpace(value) != "" {
			return value
		}
	}
	return ""
}

func intField(object map[string]any, key string) int64 {
	value, ok := object[key].(float64)
	if !ok || math.IsNaN(value) || math.IsInf(value, 0) || value <= 0 {
		return 0
	}
	return int64(value)
}

// parseToolInput reads the few fields a row shows from the vendor's JSON input. Every value is the
// vendor's text: displayed, never acted on.
func parseToolInput(input string) toolInput {
	var object map[string]any
	if strings.TrimSpace(input) == "" || json.Unmarshal([]byte(input), &object) != nil {
		return toolInput{}
	}
	offset, limit := intField(object, "offset"), intField(object, "limit")
	start := intField(object, "start_line")
	if start == 0 {
		start = offset
	}
	end := intField(object, "end_line")
	if end == 0 && start > 0 && limit > 0 {
		end = start + limit - 1
	}
	return toolInput{
		FilePath:    stringField(object, "file_path", "path", "filePath", "target_file"),
		Command:     stringField(object, "command", "cmd"),
		Pattern:     stringField(object, "pattern", "query", "regex", "q"),
		Directory:   stringField(object, "directory", "dir", "search_path"),
		URL:         stringField(object, "url"),
		Description: stringField(object, "description"),
		StartLine:   start,
		EndLine:     end,
	}
}

// toolWords splits a tool name into lower-case words on `_`, `-`, `.`, whitespace and camelCase.
func toolWords(name string) []string {
	var words []string
	var current []rune
	flush := func() {
		if len(current) > 0 {
			words = append(words, strings.ToLower(string(current)))
			current = current[:0]
		}
	}
	runes := []rune(name)
	for i, r := range runes {
		if r == '_' || r == '-' || r == '.' || unicode.IsSpace(r) {
			flush()
			continue
		}
		if unicode.IsUpper(r) && i > 0 && camelBreak(runes, i) {
			flush()
		}
		current = append(current, r)
	}
	flush()
	return words
}

// camelBreak reports a word boundary before the upper-case rune at i: after a lower-case letter or digit
// ("readFile"), or before the last capital of an acronym run ("HTTPServer").
func camelBreak(runes []rune, i int) bool {
	previous := runes[i-1]
	if unicode.IsLower(previous) || unicode.IsDigit(previous) {
		return true
	}
	return unicode.IsUpper(previous) && i+1 < len(runes) && unicode.IsLower(runes[i+1])
}

func hasWords(words []string, token string) bool {
	want := strings.Split(token, "_")
	for i := 0; i+len(want) <= len(words); i++ {
		matched := true
		for j, word := range want {
			if words[i+j] != word {
				matched = false
				break
			}
		}
		if matched {
			return true
		}
	}
	return false
}

// classifyTool sorts a tool name into a verb. Tokens are word sequences, so `ls` does not match `tools`
// and `cat` does not match `category`. An `mcp__` tool and an unknown one are "called".
func classifyTool(name string) string {
	if strings.HasPrefix(strings.ToLower(name), "mcp__") {
		return VerbCalled
	}
	words := toolWords(name)
	// A local table of constants stays on the stack, so a call allocates nothing.
	table := []struct {
		verb   string
		tokens []string
	}{
		{VerbPlan, []string{"plan", "todo"}},
		{VerbSubagent, []string{"subagent", "agent", "task"}},
		{VerbRead, []string{"read", "view", "cat"}},
		{VerbCreated, []string{"write", "create_file"}},
		{VerbDeleted, []string{"delete", "remove_file"}},
		{VerbEdited, []string{"edit", "patch", "replace"}},
		{VerbListed, []string{"list_dir", "find_by_name", "glob", "ls"}},
		{VerbWeb, []string{"web_search", "search_web"}},
		{VerbSearched, []string{"grep", "search"}},
		{VerbRan, []string{"bash", "shell", "command", "exec", "terminal"}},
		{VerbFetched, []string{"fetch", "http", "web"}},
	}
	for _, entry := range table {
		for _, token := range entry.tokens {
			if hasWords(words, token) {
				return entry.verb
			}
		}
	}
	return VerbCalled
}

// IsRunning is still working: streaming, running, pending or waiting. The row label, the group header and
// the controls all read this one test.
func (i *RowItem) IsRunning() bool {
	switch i.Meta.Status {
	case statusRunning, statusPending, statusWaiting:
		return true
	}
	return i.Streaming
}

// CommandTitle is a command as a row title: lines joined by a `\` continuation read as one, and only the
// first of the remaining lines is kept, with its whitespace collapsed.
func CommandTitle(command string) string {
	joined := command
	for _, continuation := range []string{"\\\r\n", "\\\n"} {
		for {
			at := strings.Index(joined, continuation)
			if at < 0 {
				break
			}
			rest := strings.TrimLeftFunc(joined[at+len(continuation):], unicode.IsSpace)
			joined = joined[:at] + " " + rest
		}
	}
	line, _, _ := strings.Cut(joined, "\n")
	return oneLine(line)
}

func isWaiting(item *RowItem) bool {
	return item.Kind == Approval || (item.Kind == ToolCall && (item.Meta.RequestKind != "" || item.Meta.Status == statusWaiting))
}

func withVerb(verb string, running bool) RowSpec {
	return RowSpec{Verb: verb, Label: verbLabel(verb, running)}
}

// InspectRow reads one work item as a row: the verb, the object, the right-hand cell and whether it opens.
func InspectRow(item *RowItem) RowSpec {
	spec := inspectVerb(item)
	spec.Running = item.IsRunning()
	spec.Object = first(spec.Path, spec.Query, spec.Command, spec.URL, spec.Dir, spec.Tool, item.View.Title)
	spec.Result, spec.ResultDanger = resultText(item)
	if line, danger, ok := subagentStatusLine(item); ok {
		spec.StatusLine, spec.Result, spec.ResultDanger = line, line, danger
	}
	spec.Opens = hasDetails(item, &spec)
	applyTaskControl(item, &spec)
	return spec
}

func inspectVerb(item *RowItem) RowSpec {
	if item.Kind == Notice && item.Meta.Code == codeHook {
		spec := withVerb(VerbHook, false)
		spec.Query = SummarizeHook(item).Name
		return spec
	}
	running := item.IsRunning()
	input := parseToolInput(item.View.Input)
	if isWaiting(item) {
		return inspectWaiting(item, &input)
	}
	switch string(item.Kind) {
	case string(FileChange):
		return inspectFileChange(item, &input, running)
	case string(Subagent):
		// The host sends the subagent's description as the plain input and its type as the title (FUG-238).
		plain := item.View.Input
		if strings.HasPrefix(strings.TrimSpace(plain), "{") {
			plain = ""
		}
		spec := withVerb(VerbSubagent, running)
		spec.Query = first(input.Description, plain, item.View.Title, "subagent")
		return spec
	case string(Plan):
		spec := withVerb(VerbPlan, running)
		spec.Query = item.View.Title
		return spec
	case string(Command):
		return terminalSpec(item, input.Command, item.View.Title, running)
	default:
		return inspectTool(item, &input, running)
	}
}

func inspectWaiting(item *RowItem, input *toolInput) RowSpec {
	question := item.Meta.RequestKind == "question"
	decided := item.Meta.Decision != ""
	verb, label, action := VerbApproval, "Waiting for approval", actionInbox
	if question {
		verb, label, action = VerbQuestion, "Asked you", actionAnswer
	}
	if decided {
		action = ""
		label = "Approval (" + item.Meta.Decision + ")"
		if question {
			label = "Answered"
		}
	}
	return RowSpec{
		Verb: verb, Label: label, Warning: !decided, Action: action,
		Query: first(item.View.Title, input.Command, input.Description, input.Pattern, item.View.Text, item.Meta.RequestKind),
	}
}

func inspectFileChange(item *RowItem, input *toolInput, running bool) RowSpec {
	header := ""
	if len(item.View.Files) > 0 {
		header = item.View.Files[0].Header
	}
	path := first(header, input.FilePath, item.View.Title)
	switch strings.ToLower(item.Meta.ChangeKind) {
	case "add", "create", "created":
		return editSpec(VerbCreated, path, item.Meta.LinesAdded, 0, running)
	case "delete", "deleted", "remove":
		return editSpec(VerbDeleted, path, 0, item.Meta.LinesRemoved, running)
	}
	return editSpec(VerbEdited, path, item.Meta.LinesAdded, item.Meta.LinesRemoved, running)
}

func editSpec(verb, path string, added, removed int64, running bool) RowSpec {
	spec := withVerb(verb, running)
	spec.Path, spec.Added, spec.Removed = path, added, removed
	return spec
}

func inspectTool(item *RowItem, input *toolInput, running bool) RowSpec {
	verb := classifyTool(item.Meta.Tool)
	spec := withVerb(verb, running)
	switch verb {
	case VerbRead:
		spec.Path = first(input.FilePath, item.View.Title)
		spec.Lines = lineRange(input)
	case VerbCreated, VerbDeleted, VerbEdited:
		spec.Path = input.FilePath
		spec.Added, spec.Removed = lineCounts(verb, &item.Meta)
	case VerbRan:
		return terminalSpec(item, input.Command, "", running)
	default:
		fillLookup(&spec, item, input)
	}
	return spec
}

// lineCounts are the lines a file tool added and removed: a created file only adds, a deleted one only removes.
func lineCounts(verb string, meta *RowMeta) (int64, int64) {
	switch verb {
	case VerbCreated:
		return meta.LinesAdded, 0
	case VerbDeleted:
		return 0, meta.LinesRemoved
	}
	return meta.LinesAdded, meta.LinesRemoved
}

// fillLookup fills the object of the tools that look something up: a folder, a query, a page, a task.
func fillLookup(spec *RowSpec, item *RowItem, input *toolInput) {
	switch spec.Verb {
	case VerbListed:
		spec.Dir = first(input.FilePath, input.Directory, ".")
	case VerbWeb:
		spec.Query = input.Pattern
	case VerbSearched:
		spec.Query, spec.Dir = input.Pattern, first(input.Directory, input.FilePath)
	case VerbFetched:
		spec.URL = input.URL
	case VerbSubagent:
		spec.Query = first(input.Description, item.View.Title, "subagent")
	case VerbPlan:
		spec.Query = first(input.Description, item.View.Title, "plan")
	default:
		spec.Tool = first(item.Meta.Tool, item.View.Title, "tool")
	}
}

func lineRange(input *toolInput) string {
	switch {
	case input.StartLine <= 0:
		return ""
	case input.EndLine > input.StartLine:
		return itoa(input.StartLine) + "-" + itoa(input.EndLine)
	default:
		return itoa(input.StartLine)
	}
}

func terminalSpec(item *RowItem, command, fallback string, running bool) RowSpec {
	cmd := first(command, fallback, item.View.Title, item.Meta.Tool)
	spec := withVerb(VerbRan, running)
	spec.Command, spec.Query = cmd, CommandTitle(cmd)
	return spec
}

// resultText is the right-hand cell: "running…" while it runs, a short result when done (the exit code
// only when it is not zero).
func resultText(item *RowItem) (string, bool) {
	meta := &item.Meta
	if meta.Status == statusRunning || meta.Status == statusPending || item.Streaming {
		return runningResult, false
	}
	failedExit := meta.ExitCode != nil && *meta.ExitCode != 0
	switch {
	case meta.Status == statusDenied:
		return statusDenied, false
	case meta.Status == statusFailed && failedExit:
		return "exit " + itoa(int64(*meta.ExitCode)), true
	case meta.Status == statusFailed:
		return first(meta.Code, statusFailed), true
	case failedExit:
		return "exit " + itoa(int64(*meta.ExitCode)), true
	case meta.DurationMillis > 0:
		return FormatDuration(meta.DurationMillis), false
	}
	return "", false
}

// hasDetails is true when the row has something to open.
func hasDetails(item *RowItem, spec *RowSpec) bool {
	if spec.Warning || spec.Verb == VerbDeleted || spec.Verb == VerbPlan {
		return false
	}
	// A subagent opens only to its report; the description it was given is the row itself.
	if spec.Verb == VerbSubagent {
		return item.View.Text != ""
	}
	// A view cut so short that it holds no text (a diff of thousands of lines) still has a body to open.
	return item.View.Text != "" || item.View.Input != "" || spec.Command != "" || item.View.Truncated
}

// SummaryLabel is the line of a fold of four or more neighbours of one verb.
func SummaryLabel(verb string, count int64) string {
	n := itoa(count)
	switch verb {
	case VerbRead:
		return "Read " + n + " files"
	case VerbEdited:
		return "Edited " + n + " files"
	case VerbCreated:
		return "Created " + n + " files"
	case VerbDeleted:
		return "Deleted " + n + " files"
	case VerbSearched:
		return "Searched " + n + " times"
	case VerbListed:
		return "Listed " + n + " folders"
	case VerbRan:
		return "Ran " + n + " commands"
	case VerbFetched:
		return "Fetched " + n + " pages"
	case VerbWeb:
		return "Searched the web " + n + " times"
	case VerbHook:
		return "Ran " + n + " hooks"
	}
	return "Used " + n + " tools"
}
