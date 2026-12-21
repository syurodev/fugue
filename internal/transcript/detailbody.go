package transcript

import (
	"regexp"
	"strconv"
	"strings"
)

// The bodies of a detail and the order that picks one (FUG-547). A tool with a verb of its own reads by that
// verb; any other tool goes through the registry in its order: the Jira card, the MCP error, the data table,
// the JSON tree and last plain text. An item that is not a tool has a text or terminal body.

var entryLine = regexp.MustCompile(`^(.+?):(\d+)(?::|$)`)

func (b *detailBuilder) build() {
	switch b.item.Kind {
	case Notice:
		b.notice()
	case ToolCall, FileChange, Subagent, Command:
		b.tool()
	case UserMessage, AssistantMessage, Reasoning, Approval, Plan, TeamProposal, TaskLink, Usage, Quota, TurnDiff:
		b.plain()
	default:
		b.plain()
	}
}

// plain is every item that is its text: a thought, a message, a decided approval, a proposal.
func (b *detailBuilder) plain() {
	if b.spec.Detail.Reasoning != nil {
		b.d.Title = b.spec.Detail.Reasoning.Label
	}
	b.setText(b.text)
}

func (b *detailBuilder) setText(text string) {
	b.d.Text = &DetailText{Label: labelOutput, Text: b.preview(text)}
}

func (b *detailBuilder) notice() {
	switch {
	case b.spec.Detail.Hook != nil:
		b.d.Title = b.spec.Detail.Hook.Title
		b.setTerminal("", b.text)
	case b.spec.Detail.VendorExit != nil:
		summary := b.spec.Detail.VendorExit
		b.d.Title = summary.Title
		b.setTerminal("", first(summary.Tail, b.text))
	case b.spec.Detail.Compacted != nil:
		summary := b.spec.Detail.Compacted
		b.d.Title = summary.Title
		b.setText(first(summary.Body, b.text))
	default:
		b.setText(b.text)
	}
}

func (b *detailBuilder) tool() {
	if !b.byVerb() {
		b.inputOnly()
	}
}

// byVerb is the body of a tool with a verb of its own; false when the verb has nothing to show and the input
// takes its place.
func (b *detailBuilder) byVerb() bool {
	switch b.spec.Verb {
	case VerbEdited, VerbCreated:
		return b.diff()
	case VerbRan:
		return b.terminal()
	case VerbSearched, VerbListed:
		return b.entries()
	case VerbSubagent:
		return b.report()
	case VerbFetched:
		return b.fetched()
	}
	return b.registry()
}

func (b *detailBuilder) report() bool {
	if b.text == "" {
		return false
	}
	b.d.Report = &DetailText{Label: labelResult, Text: b.preview(b.text)}
	b.d.Title = labelResult
	return true
}

func (b *detailBuilder) fetched() bool {
	if b.spec.URL == "" && b.text == "" {
		return false
	}
	b.d.Fetched = &FetchedBody{URL: b.spec.URL, Output: b.preview(b.text)}
	return true
}

func (b *detailBuilder) diff() bool {
	if b.text == "" {
		return false
	}
	shown, omitted := cutText(b.work, b.byteCap(), b.lineCap())
	files := ParseUnifiedDiff(shown, first(b.spec.Path, b.item.View.Title))
	if len(files) == 0 {
		return false
	}
	b.omitted += uint64(max(omitted, 0))
	// The metadata counted the whole edit; the shown text may be a cut of it.
	if len(files) == 1 && !b.src.Full && b.omitted == 0 && b.item.Meta.LinesAdded+b.item.Meta.LinesRemoved > 0 {
		files[0].Added, files[0].Removed = int(b.item.Meta.LinesAdded), int(b.item.Meta.LinesRemoved)
	}
	b.d.Diff = &DiffBody{Files: files}
	b.d.Title = files[0].Path
	return true
}

func (b *detailBuilder) terminal() bool {
	command := b.spec.Command
	if parsed := parseToolInput(b.input).Command; parsed != "" && command != "" {
		command = parsed
	}
	if command == "" && b.text == "" {
		return false
	}
	b.setTerminal(command, b.text)
	return true
}

func (b *detailBuilder) setTerminal(command, output string) {
	shown := b.preview(output)
	plain, spans := StripANSI(shown)
	b.d.Terminal = &TerminalBody{Command: b.previewQuiet(command), Output: plain, Spans: spans}
	b.d.Title = first(b.d.Title, titleShell)
}

// previewQuiet cuts a short field (a command) to the cap without counting what it left out.
func (b *detailBuilder) previewQuiet(text string) string {
	shown, _ := cutText(text, b.byteCap(), 0)
	return shown
}

func (b *detailBuilder) entries() bool {
	if b.text == "" {
		return false
	}
	withLines := b.spec.Verb == VerbSearched
	var found []DetailEntry
	total := 0
	for line := range strings.SplitSeq(b.work, "\n") {
		entry := strings.TrimSpace(line)
		if entry == "" {
			continue
		}
		total++
		if len(found) < MaxEntries {
			found = append(found, entryOf(entry, withLines))
		}
	}
	if total == 0 {
		return false
	}
	body := &EntriesBody{Entries: found, Total: total}
	if total > len(found) {
		body.Note = "Showing the first " + strconv.Itoa(len(found)) + " of " + formatCount(total) + "."
	}
	b.d.Entries = body
	return true
}

func entryOf(entry string, withLines bool) DetailEntry {
	if withLines {
		if match := entryLine.FindStringSubmatch(entry); match != nil {
			line, err := strconv.ParseInt(match[2], 10, 64)
			if err == nil {
				return DetailEntry{Path: match[1], Line: line}
			}
		}
	}
	return DetailEntry{Path: entry}
}

// registry is the default tool's body: the first reader of the result that takes it. It runs when the tool
// wrote anything or failed, like the renderer registry.
func (b *detailBuilder) registry() bool {
	failed := b.item.Meta.Status == statusFailed
	if b.text == "" && !failed {
		return false
	}
	tool := b.item.Meta.Tool
	b.addInput()
	card, isJira := JiraCardOf(tool, b.item.Meta.Status, b.input, b.work)
	switch {
	case isJira:
		b.d.Jira = &JiraBody{JiraCard: card, ReadAtUnixMillis: readAtMillis(&b.item)}
		return true
	case b.mcpError(tool):
		return true
	case b.table(tool):
		return true
	case b.jsonTree():
		return true
	}
	b.setText(b.text)
	return true
}

func (b *detailBuilder) mcpError(tool string) bool {
	failure, ok := ParseMcpError(tool, b.item.Meta.Status, b.work)
	if !ok {
		return false
	}
	b.d.Title = toolTitle(tool, toolMCPErrorTitle)
	b.d.McpError = &McpErrorBody{
		McpError: failure, Raw: b.preview(first(b.work, failure.Message)),
		ErrorLabel: labelError, ShowDetails: labelShowDetails, HideDetails: labelHideDetails, DetailsLabel: labelDetails, RawLabel: labelRaw,
	}
	return true
}

func (b *detailBuilder) table(tool string) bool {
	table, ok := ParseTabular(b.work, MaxTableRows)
	if !ok {
		return false
	}
	body := &TableBody{
		Table: table, CSV: table.CSV(), JSON: table.JSON(), Raw: b.preview(b.work), EmptyNote: noteNoRows,
		CopyCSV: labelCopyCSV, CopiedCSV: labelCopiedCSV, CopyJSON: labelCopyJSON, CopiedJSON: labelCopiedJSON,
		TableLabel: labelTable, RawLabel: labelRaw,
	}
	if table.Truncated {
		body.Note = "Showing first " + formatCount(len(table.Rows)) + " of " + formatCount(table.TotalRows) + " rows."
	}
	b.d.Title = toolTitle(tool, toolTableTitle)
	b.d.Table = body
	return true
}

func (b *detailBuilder) jsonTree() bool {
	pretty, ok := PrettyJSON(b.work)
	if !ok {
		return false
	}
	b.d.Title = toolTitle(b.item.Meta.Tool, toolJSONTitle)
	b.d.JSON = &DetailText{Label: labelOutput, Text: b.preview(pretty)}
	return true
}

// addInput shows the tool's input above its result.
func (b *detailBuilder) addInput() {
	if b.input == "" {
		return
	}
	text, _ := inputText(b.input)
	b.d.Input = &DetailText{Label: labelInput, Text: b.previewQuiet(text)}
}

// inputOnly is the body of an item that has nothing else to show: its input, as JSON when it is JSON. A
// renamed file says where it came from.
func (b *detailBuilder) inputOnly() {
	b.d.Input = nil
	switch {
	case b.input != "":
		text, isJSON := inputText(b.input)
		body := &DetailText{Label: labelInput, Text: b.preview(text)}
		if isJSON {
			b.d.JSON = body
		} else {
			b.d.Text = body
		}
	case b.item.Kind == FileChange && b.item.View.Input != "":
		b.d.Text = &DetailText{Label: labelOutput, Text: "Renamed from " + b.item.View.Input}
	case b.spec.Command != "":
		b.setTerminal(b.spec.Command, "")
	case b.item.View.Input != "":
		b.d.Text = &DetailText{Label: labelInput, Text: b.preview(b.item.View.Input)}
	default:
		b.setText(b.text)
	}
}

func inputText(input string) (string, bool) {
	if pretty, ok := PrettyJSON(input); ok {
		return pretty, true
	}
	return input, false
}

// toolTitle is "server.tool" for an MCP tool, the tool's name otherwise and fallback for no name.
func toolTitle(tool, fallback string) string {
	if rest, ok := strings.CutPrefix(tool, "mcp__"); ok {
		if server, name, found := strings.Cut(rest, "__"); found && server != "" && name != "" {
			return server + "." + name
		}
	}
	return first(tool, fallback)
}
